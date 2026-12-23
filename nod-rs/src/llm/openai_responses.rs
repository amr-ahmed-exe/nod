use super::*;

const CHATGPT_USAGE_URL: &str = "https://chatgpt.com/settings/usage";
const CHATGPT_WORKSPACE_LIMIT_HINT: &str = "You've reached your ChatGPT workspace's usage limit. Ask your workspace admin to increase it at admin.openai.com → Workspace → Usage limits.";
const PROMPT_CACHE_KEY_CHARS: usize = 64;
const ENDED_EARLY: &str = "OpenAI Responses stream ended before a terminal response event";

pub(crate) const REPLAY_FIELD: &str = "responses_items";

pub(crate) fn chatgpt_choices(data: &Value) -> Vec<ModelChoiceMeta> {
    let mut seen = HashSet::new();
    let choices = data
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| {
            item.get("visibility")
                .and_then(Value::as_str)
                .is_none_or(|visibility| visibility.is_empty() || visibility == "list")
        })
        .filter_map(|item| {
            let id = ["slug", "id"]
                .iter()
                .find_map(|field| item.get(*field).and_then(Value::as_str))?;
            let chat = ["gpt-", "o1", "o3", "o4", "chatgpt"]
                .iter()
                .any(|prefix| id.starts_with(prefix));
            if !chat || excluded(id) || !seen.insert(id.to_string()) {
                return None;
            }
            let facts = crate::model_facts::read(item);
            Some(ModelChoiceMeta {
                id: id.to_string(),
                name: item
                    .get("display_name")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string(),
                efforts: if openai_reasons(id) {
                    vec!["low", "medium", "high"]
                } else {
                    vec!["off"]
                },
                vision: facts.vision,
                purpose: facts.purpose,
                context_window: facts.context.unwrap_or(200_000),
                pricing: None,
            })
        })
        .take(400)
        .collect();
    plain_choices(choices)
}

fn input_content(content: &Value) -> Vec<Value> {
    match content {
        Value::String(text) => vec![json!({ "type": "input_text", "text": text })],
        Value::Array(parts) => parts
            .iter()
            .filter_map(
                |part| match part.pointer("/image_url/url").and_then(Value::as_str) {
                    Some(url) => {
                        Some(json!({ "type": "input_image", "detail": "auto", "image_url": url }))
                    }
                    None => part
                        .get("text")
                        .map(|text| json!({ "type": "input_text", "text": text })),
                },
            )
            .collect(),
        _ => Vec::new(),
    }
}

fn assistant_message(text: &str, id: &str) -> Value {
    json!({
        "type": "message",
        "role": "assistant",
        "content": [{ "type": "output_text", "text": text, "annotations": [] }],
        "status": "completed",
        "id": id
    })
}

pub(crate) fn convert_responses_messages(messages: &[Value]) -> Vec<Value> {
    let mut input = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        match message.get("role").and_then(Value::as_str) {
            Some("system") => {
                let text = message["content"].as_str().unwrap_or_default();
                if !text.is_empty() {
                    input.push(json!({ "role": "developer", "content": text }));
                }
            }
            Some("user") => {
                let content = input_content(&message["content"]);
                if !content.is_empty() {
                    input.push(json!({ "role": "user", "content": content }));
                }
            }
            Some("assistant") => {
                if let Some(items) = message.get(REPLAY_FIELD).and_then(Value::as_array) {
                    input.extend(items.iter().cloned());
                } else if let Some(text) =
                    message["content"].as_str().filter(|text| !text.is_empty())
                {
                    input.push(assistant_message(text, &format!("msg_pi_{index}")));
                }
            }
            Some("tool") => {
                let output = message["content"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or("(no tool output)");
                input.push(json!({
                    "type": "function_call_output",
                    "call_id": message["tool_call_id"],
                    "output": output
                }));
            }
            _ => {}
        }
    }
    input
}

pub(crate) fn convert_responses_tools(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool["function"]["name"],
                "description": tool["function"]["description"],
                "parameters": tool["function"]["parameters"],
                "strict": false
            })
        })
        .collect()
}

fn responses_params(
    openai: &OpenAiRequest<'_>,
    messages: &[Value],
    tools_json: &[Value],
    choice: &str,
) -> Value {
    let mut params = json!({
        "model": openai.model_id,
        "input": convert_responses_messages(messages),
        "stream": true,
        "store": false
    });
    if let Some(cache_key) = openai.cache_key {
        params["prompt_cache_key"] = json!(
            cache_key
                .chars()
                .take(PROMPT_CACHE_KEY_CHARS)
                .collect::<String>()
        );
    }
    if !tools_json.is_empty() {
        params["tools"] = Value::Array(convert_responses_tools(tools_json));
        params["tool_choice"] = json!(choice);
    }
    if openai_reasons(openai.model_id)
        && let Some(effort) = openai.effort
    {
        params["reasoning"] = json!({ "effort": effort, "summary": "auto" });
        params["include"] = json!(["reasoning.encrypted_content"]);
    }
    params
}

fn provider_error(message: String) -> String {
    if message.contains("subscription_sharing_usage_limit_exceeded") {
        format!("{message}\nCheck your ChatGPT usage: {CHATGPT_USAGE_URL}")
    } else if message.contains("subscription_sharing_workplace_individual_usage_limit_exceeded") {
        format!("{message}\n{CHATGPT_WORKSPACE_LIMIT_HINT}")
    } else {
        message
    }
}

#[derive(Clone, Copy, PartialEq)]
enum BlockKind {
    Thinking,
    Text,
    ToolCall,
}

struct Block {
    kind: BlockKind,
    text: String,
    item: Option<Value>,
}

fn block_kind(item: &Value) -> Option<BlockKind> {
    match item.get("type").and_then(Value::as_str)? {
        "reasoning" => Some(BlockKind::Thinking),
        "message" => Some(BlockKind::Text),
        "function_call" => Some(BlockKind::ToolCall),
        _ => None,
    }
}

fn joined(item: &Value, field: &str, separator: &str) -> String {
    item.get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text").or_else(|| part.get("refusal")))
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(separator)
}

#[derive(Default)]
struct ResponsesStream {
    blocks: Vec<Block>,
    slots: BTreeMap<u64, usize>,
    answer: String,
    finished: bool,
    cut: bool,
    usage: RoundUsage,
}

impl ResponsesStream {
    fn create_slot(&mut self, output_index: u64, item: &Value) -> Option<usize> {
        let kind = block_kind(item)?;
        self.blocks.push(Block {
            kind,
            text: if kind == BlockKind::ToolCall {
                item["arguments"].as_str().unwrap_or_default().to_string()
            } else {
                String::new()
            },
            item: (kind == BlockKind::ToolCall).then(|| item.clone()),
        });
        self.slots.insert(output_index, self.blocks.len() - 1);
        Some(self.blocks.len() - 1)
    }

    fn slot(&mut self, event: &Value, kind: BlockKind) -> Option<&mut Block> {
        let index = *self
            .slots
            .get(&event["output_index"].as_u64().unwrap_or(0))?;
        self.blocks
            .get_mut(index)
            .filter(|block| block.kind == kind)
    }

    fn all(&self, kind: BlockKind, separator: &str) -> String {
        self.blocks
            .iter()
            .filter(|block| block.kind == kind && !block.text.is_empty())
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join(separator)
    }

    fn finalize_response(&mut self, response: &Value) -> Result<(), String> {
        self.finished = true;
        for item in response["output"].as_array().into_iter().flatten() {
            let Some(encrypted) = item["encrypted_content"].as_str() else {
                continue;
            };
            if let Some(stored) = self
                .blocks
                .iter_mut()
                .filter_map(|block| block.item.as_mut())
                .find(|stored| stored["type"] == "reasoning" && stored["id"] == item["id"])
                && !stored["encrypted_content"].is_string()
            {
                stored["encrypted_content"] = json!(encrypted);
            }
        }
        let usage = &response["usage"];
        if usage.is_object() {
            let count = |pointer: &str| usage.pointer(pointer).and_then(Value::as_u64).unwrap_or(0);
            let cache_read = count("/input_tokens_details/cached_tokens");
            let cache_write = count("/input_tokens_details/cache_write_tokens");
            self.usage = RoundUsage {
                input: count("/input_tokens").saturating_sub(cache_read + cache_write),
                output: count("/output_tokens"),
                cache_read,
                cache_write,
                ..RoundUsage::default()
            };
        }
        let reason = response.pointer("/incomplete_details/reason");
        match response["status"].as_str() {
            Some("incomplete") => match reason.and_then(Value::as_str) {
                Some("max_output_tokens") => self.cut = true,
                Some(reason) => return Err(format!("Response incomplete: {reason}")),
                None => return Err("Response incomplete without a provider reason".to_string()),
            },
            Some(status @ ("failed" | "cancelled")) => return Err(format!("Response {status}")),
            _ => {}
        }
        Ok(())
    }

    fn process<E: FnMut(StreamEvent<'_>)>(
        &mut self,
        event: &Value,
        live: &mut Live,
        on_event: &mut E,
    ) -> Result<(), String> {
        let delta = event["delta"].as_str().unwrap_or_default();
        match event["type"].as_str().unwrap_or_default() {
            "response.output_item.added" => {
                let index = event["output_index"].as_u64().unwrap_or(0);
                self.create_slot(index, &event["item"]);
                if let Some(name) = event.pointer("/item/name").and_then(Value::as_str) {
                    on_event(StreamEvent::Step(tool_step(name)));
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(block) = self.slot(event, BlockKind::Thinking) {
                    block.text.push_str(delta);
                    live.show("", delta, on_event);
                }
            }
            "response.reasoning_summary_part.done" => {
                if let Some(block) = self.slot(event, BlockKind::Thinking) {
                    block.text.push_str("\n\n");
                    live.show("", "\n\n", on_event);
                }
            }
            "response.output_text.delta" | "response.refusal.delta" => {
                let another = !self.answer.is_empty();
                if let Some(block) = self.slot(event, BlockKind::Text) {
                    let shown = if block.text.is_empty() && another {
                        format!("\n\n{delta}")
                    } else {
                        delta.to_string()
                    };
                    block.text.push_str(delta);
                    self.answer.push_str(&shown);
                    live.show(&shown, "", on_event);
                }
            }
            "response.function_call_arguments.delta" => {
                if let Some(block) = self.slot(event, BlockKind::ToolCall) {
                    block.text.push_str(delta);
                }
            }
            "response.function_call_arguments.done" => {
                if let Some(block) = self.slot(event, BlockKind::ToolCall)
                    && let Some(arguments) = event["arguments"].as_str()
                {
                    block.text = arguments.to_string();
                }
            }
            "response.output_item.done" => {
                let item = &event["item"];
                let index = event["output_index"].as_u64().unwrap_or(0);
                let slot = match self.slots.get(&index) {
                    Some(slot) => Some(*slot),
                    None => self.create_slot(index, item),
                };
                let Some(block) = slot.and_then(|slot| self.blocks.get_mut(slot)) else {
                    return Ok(());
                };
                if block_kind(item) != Some(block.kind) {
                    return Ok(());
                }
                match block.kind {
                    BlockKind::Thinking => {
                        let summary = joined(item, "summary", "\n\n");
                        let content = joined(item, "content", "\n\n");
                        if !summary.is_empty() {
                            block.text = summary;
                        } else if !content.is_empty() {
                            block.text = content;
                        }
                    }
                    BlockKind::Text => block.text = joined(item, "content", ""),
                    BlockKind::ToolCall => {
                        if let Some(arguments) = item["arguments"]
                            .as_str()
                            .filter(|arguments| !arguments.is_empty())
                        {
                            block.text = arguments.to_string();
                        }
                    }
                }
                let mut stored = item.clone();
                stored["done"] = json!(true);
                block.item = Some(stored);
                self.slots.remove(&index);
            }
            "response.completed" | "response.incomplete" => {
                self.finalize_response(&event["response"])?;
            }
            "error" => {
                let error = event.get("error").unwrap_or(event);
                return Err(format!(
                    "Error Code {}: {}",
                    error["code"].as_str().unwrap_or("unknown"),
                    error["message"].as_str().unwrap_or("no message")
                ));
            }
            "response.failed" => {
                self.finished = true;
                let error = &event["response"]["error"];
                if error.is_object() {
                    return Err(format!(
                        "{}: {}",
                        error["code"].as_str().unwrap_or("unknown"),
                        error["message"].as_str().unwrap_or("no message")
                    ));
                }
                let reason = event.pointer("/response/incomplete_details/reason");
                return Err(match reason.and_then(Value::as_str) {
                    Some(reason) => format!("incomplete: {reason}"),
                    None => "Unknown error (no error details in response)".to_string(),
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self) -> Result<OpenAiRoundOutput, String> {
        if !self.finished {
            return Err(ENDED_EARLY.to_string());
        }
        let answer = self.all(BlockKind::Text, "\n\n").trim().to_string();
        let thinking = self.all(BlockKind::Thinking, "\n").trim().to_string();
        let mut tool_calls = Vec::new();
        let mut items = Vec::new();
        for block in self.blocks {
            let Some(mut item) = block.item else {
                continue;
            };
            let done = item
                .as_object_mut()
                .and_then(|object| object.remove("done"))
                .is_some();
            match block.kind {
                BlockKind::Thinking => items.push(item),
                BlockKind::Text => {
                    let id = item["id"].as_str().unwrap_or("msg_pi_0").to_string();
                    let mut message = assistant_message(&block.text, &id);
                    if item["phase"].is_string() {
                        message["phase"] = item["phase"].clone();
                    }
                    items.push(message);
                }
                BlockKind::ToolCall => {
                    let call_id = item["call_id"].as_str().unwrap_or_default().to_string();
                    let name = item["name"].as_str().unwrap_or_default().to_string();
                    if !done && !self.cut {
                        return Err(format!(
                            "OpenAI Responses stream completed with an unfinished tool call: {name} ({call_id})"
                        ));
                    }
                    let call = RawToolCall {
                        id: call_id,
                        name,
                        arguments_raw: block.text,
                    };
                    let mut replay = json!({
                        "type": "function_call",
                        "call_id": call.id,
                        "name": call.name,
                        "arguments": if call.parsed().is_some() {
                            call.arguments_raw.as_str()
                        } else {
                            "{}"
                        }
                    });
                    if item["id"].as_str().is_some_and(|id| id.starts_with("fc_")) {
                        replay["id"] = item["id"].clone();
                    }
                    items.push(replay);
                    tool_calls.push(call);
                }
            }
        }
        Ok(OpenAiRoundOutput {
            cut: self.cut,
            emitted_delta: !answer.is_empty(),
            text: answer,
            thinking,
            tool_calls,
            items,
            usage: self.usage,
        })
    }
}

pub(super) fn complete_responses_round<E: FnMut(StreamEvent<'_>)>(
    openai: &OpenAiRequest<'_>,
    token: &str,
    messages: &[Value],
    tools_json: &[Value],
    choice: &str,
    on_event: &mut E,
    stopped: &dyn Fn() -> bool,
) -> Result<OpenAiRoundOutput, RoundFailure> {
    let url = openai.url;
    let payload = responses_params(openai, messages, tools_json, choice).to_string();
    let bytes = payload.len() as u64;
    let began = Instant::now();
    let mut headers = auth_headers(token);
    headers.push(("Accept", "text/event-stream".to_string()));
    if let Some(cache_key) = openai.cache_key {
        headers.push(("session-id", cache_key.to_string()));
        headers.push(("x-client-request-id", cache_key.to_string()));
    }
    let scrubbed = |mut failure: RoundFailure| {
        failure.message = provider_error(failure.message.replace(token, "[redacted]"));
        failure
    };
    let client = stream_agent_for(url).map_err(|msg| RoundFailure::new(msg, false, false))?;
    let request = apply_headers(client.post(url), url, &headers);
    let response = crate::model_stream::open(request, payload, openai.patience, stopped)
        .map_err(|failure| scrubbed(open_failure(url, openai.patience, failure)))?;
    let headers_ms = began.elapsed().as_millis() as u64;
    let mut first_ms = 0;
    let mut reader = BufReader::new(response);
    let mut line = String::new();
    let mut live = Live {
        base: String::new(),
        thinking: String::new(),
        thought: false,
        wrote: false,
    };
    let mut assembler = ResponsesStream::default();
    let mut stop = StopCheck::new(stopped);
    let mut stuck_answer = StuckCheck::default();
    let mut stuck_thinking = StuckCheck::default();
    while !assembler.finished {
        stop.check()?;
        stuck_answer.check(&assembler.answer, true)?;
        stuck_thinking.check(&live.thinking, live.wrote)?;
        if !assembler.blocks.is_empty() {
            reader.get_mut().talking();
            if first_ms == 0 {
                first_ms = began.elapsed().as_millis() as u64;
            }
        }
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) if stopped() => {
                return Err(RoundFailure::new(TURN_STOPPED.to_string(), false, true));
            }
            Err(error) if crate::model_stream::is_late(&error) => {
                return Err(late_failure(url, openai.patience));
            }
            Err(error) => {
                let message = if is_silence(&error) {
                    silence_message(url)
                } else {
                    format!("Stream interrupted from {url}: {error}")
                };
                return Err(scrubbed(RoundFailure::new(
                    crate::runtime::errors::redact_url_queries(&message),
                    !live.wrote,
                    live.wrote,
                )));
            }
        }
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            if trimmed.starts_with('{')
                && let Ok(value) = serde_json::from_str::<Value>(trimmed)
                && value
                    .pointer("/error/message")
                    .is_some_and(Value::is_string)
            {
                return Err(scrubbed(RoundFailure::reported(
                    &value["error"],
                    !live.wrote,
                    live.wrote,
                )));
            }
            continue;
        };
        let Ok(event) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        assembler
            .process(&event, &mut live, on_event)
            .map_err(|message| {
                scrubbed(RoundFailure::new(message, !live.wrote, live.wrote).worded())
            })?;
    }
    let mut out = assembler.finish().map_err(|message| {
        let mut failure = RoundFailure::new(message, !live.wrote, live.wrote).worded();
        failure.transient = brief_outage(&failure.message) && !live.wrote;
        scrubbed(failure)
    })?;
    if out.text.is_empty() && out.tool_calls.is_empty() {
        return Err(RoundFailure::new(
            "The model returned an empty response.".to_string(),
            true,
            false,
        ));
    }
    out.usage.bytes = bytes;
    out.usage.headers_ms = headers_ms;
    out.usage.first_ms = first_ms;
    out.usage.model_ms = began.elapsed().as_millis() as u64;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chatgpt::fake::{OpenAi, Request};

    fn sse(events: &[Value]) -> String {
        events
            .iter()
            .map(|event| {
                let kind = event["type"].as_str().unwrap_or_default();
                format!("event: {kind}\ndata: {event}\n\n")
            })
            .collect()
    }

    fn added(index: u64, item: Value) -> Value {
        json!({ "type": "response.output_item.added", "output_index": index, "item": item })
    }

    fn done(index: u64, item: Value) -> Value {
        json!({ "type": "response.output_item.done", "output_index": index, "item": item })
    }

    fn delta(kind: &str, index: u64, text: &str) -> Value {
        json!({ "type": kind, "output_index": index, "delta": text })
    }

    fn completed(input: u64, output: u64, cached: u64) -> Value {
        json!({ "type": "response.completed", "response": {
            "status": "completed",
            "usage": {
                "input_tokens": input,
                "output_tokens": output,
                "input_tokens_details": { "cached_tokens": cached }
            }
        } })
    }

    fn recorded(request: &Request) -> (u16, String) {
        let answered = request.body.contains("function_call_output");
        let events = if answered {
            vec![
                added(0, json!({ "type": "message", "id": "msg_2" })),
                delta("response.output_text.delta", 0, "It is noon."),
                done(
                    0,
                    json!({ "type": "message", "id": "msg_2", "content": [
                        { "type": "output_text", "text": "It is noon." }
                    ] }),
                ),
                completed(20, 4, 0),
            ]
        } else {
            let reasoning = json!({
                "type": "reasoning",
                "id": "rs_1",
                "summary": [{ "type": "summary_text", "text": "Check the clock." }],
                "encrypted_content": "sealed"
            });
            let call = json!({
                "type": "function_call",
                "id": "fc_1",
                "call_id": "call_1",
                "name": "clock",
                "arguments": "{\"zone\":\"utc\"}"
            });
            vec![
                json!({ "type": "response.created", "response": { "id": "resp_1" } }),
                added(
                    0,
                    json!({ "type": "reasoning", "id": "rs_1", "summary": [] }),
                ),
                delta(
                    "response.reasoning_summary_text.delta",
                    0,
                    "Check the clock.",
                ),
                done(0, reasoning),
                added(1, json!({ "type": "message", "id": "msg_1" })),
                delta("response.output_text.delta", 1, "Looking. "),
                done(
                    1,
                    json!({ "type": "message", "id": "msg_1", "phase": "commentary", "content": [
                        { "type": "output_text", "text": "Looking. " }
                    ] }),
                ),
                added(
                    2,
                    json!({ "type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "clock", "arguments": "" }),
                ),
                delta("response.function_call_arguments.delta", 2, "{\"zone\":"),
                delta("response.function_call_arguments.delta", 2, "\"utc\"}"),
                done(2, call),
                completed(100, 30, 40),
            ]
        };
        (200, sse(&events))
    }

    fn run(
        openai: &OpenAi,
        effort: Option<&str>,
        spent: &mut Vec<RoundUsage>,
        calls: &mut Vec<String>,
    ) -> CandidateResult {
        let token = || Ok("fixture-access-token".to_string());
        run_openai_tool_loop(
            "openai",
            &openai.service.resource,
            "gpt-6.1-sol",
            "",
            Some("thread-1"),
            Some(&token),
            &[
                ("system".to_string(), "Be brief.".to_string()),
                ("user".to_string(), "What time is it?".to_string()),
            ],
            &[ToolSpec {
                name: "clock".to_string(),
                description: "Reads the time".to_string(),
                parameters: json!({ "type": "object", "properties": {} }),
            }],
            3,
            &mut |_| {},
            &mut |requests: &[ToolCallRequest]| {
                requests
                    .iter()
                    .map(|request| {
                        calls.push(format!("{} {}", request.name, request.arguments));
                        ToolExecResult {
                            content: "12:00".to_string(),
                            is_error: false,
                        }
                    })
                    .collect()
            },
            &|| false,
            RoundLimits {
                effort: effort.unwrap_or_default(),
                window: 0,
                patience: None,
                pause: &|_| None,
                followup: &|_| None,
                added: NO_TOOLS,
            },
            spent,
        )
    }

    #[test]
    fn a_streamed_tool_round_replays_its_items_and_counts_usage() {
        let openai = OpenAi::start(recorded);
        let (mut spent, mut calls) = (Vec::new(), Vec::new());
        let result = run(&openai, Some("medium"), &mut spent, &mut calls)
            .ok()
            .unwrap();
        assert!(result.text.ends_with("It is noon."), "{}", result.text);
        assert_eq!(calls.len(), 1);
        assert!(calls[0].starts_with("clock ") && calls[0].contains("utc"));
        assert_eq!(spent[0].input, 60);
        assert_eq!(spent[0].cache_read, 40);
        assert_eq!(spent[0].output, 30);

        let sent = openai.requests("/v1/responses");
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].authorization, "Bearer fixture-access-token");
        let first: Value = serde_json::from_str(&sent[0].body).unwrap();
        assert_eq!(first["store"], false);
        assert_eq!(first["stream"], true);
        assert_eq!(first["reasoning"]["effort"], "medium");
        assert_eq!(first["include"][0], "reasoning.encrypted_content");
        assert_eq!(first["input"][0]["role"], "developer");
        assert_eq!(first["input"][1]["content"][0]["type"], "input_text");
        assert_eq!(first["tools"][0]["name"], "clock");
        for unsupported in ["max_output_tokens", "temperature", "messages"] {
            assert!(first.get(unsupported).is_none(), "{unsupported}");
        }
        let second: Value = serde_json::from_str(&sent[1].body).unwrap();
        let input = second["input"].as_array().unwrap();
        let kinds: Vec<&str> = input[2..]
            .iter()
            .map(|item| item["type"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(
            kinds,
            [
                "reasoning",
                "message",
                "function_call",
                "function_call_output"
            ]
        );
        assert_eq!(input[2]["encrypted_content"], "sealed");
        assert!(input[2].get("done").is_none());
        assert_eq!(input[3]["phase"], "commentary");
        assert_eq!(input[4]["call_id"], "call_1");
        assert_eq!(input[5]["call_id"], "call_1");
        assert_eq!(input[5]["output"], "12:00");
    }

    #[test]
    fn a_refused_request_keeps_openai_reason_and_hides_the_token() {
        let openai = OpenAi::start(|_| {
            let error = json!({ "error": {
                "message": "Limit reached for fixture-access-token",
                "code": "subscription_sharing_usage_limit_exceeded"
            } });
            (403, error.to_string())
        });
        let error = run(&openai, None, &mut Vec::new(), &mut Vec::new())
            .err()
            .unwrap();
        assert!(error.message.contains("HTTP 403"), "{}", error.message);
        assert!(
            error
                .message
                .contains("subscription_sharing_usage_limit_exceeded")
        );
        assert!(error.message.contains(CHATGPT_USAGE_URL));
        assert!(!error.message.contains("fixture-access-token"));
    }

    #[test]
    fn only_a_completed_response_counts_as_an_answer() {
        for (events, reason) in [
            (
                vec![added(0, json!({ "type": "message", "id": "m" }))],
                ENDED_EARLY,
            ),
            (
                vec![json!({ "type": "response.failed", "response": { "error": {
                    "code": "subscription_sharing_usage_unavailable", "message": "Try later."
                } } })],
                "subscription_sharing_usage_unavailable: Try later.",
            ),
            (
                vec![json!({ "type": "response.incomplete", "response": {
                    "status": "incomplete",
                    "incomplete_details": { "reason": "content_filter" }
                } })],
                "Response incomplete: content_filter",
            ),
        ] {
            let body = sse(&events);
            let openai = OpenAi::start(move |_| (200, body.clone()));
            let error = run(&openai, None, &mut Vec::new(), &mut Vec::new())
                .err()
                .unwrap();
            assert!(error.message.contains(reason), "{}", error.message);
        }
    }
}
