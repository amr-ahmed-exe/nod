use super::{Ctx, Reply, text};
use crate::db::Store;
use crate::runtime::errors::Redactor;
use crate::util::{iso_now, parse_iso};
use serde_json::{Value, json};

const COLLECTION: &str = "turn_traces";
const LIST_LIMIT: usize = 40;
const KEEP_DAYS: i64 = 14;
const HISTORY_LIMIT: usize = 16;
const TOOL_LIMIT: usize = 40;
pub const CALL_LIMIT: usize = 24;
const PROMPT_CHARS: usize = 2_000;
const MESSAGE_CHARS: usize = 2_000;
const SYSTEM_CHARS: usize = 16_000;
const REPLY_CHARS: usize = 8_000;
const ARGUMENT_CHARS: usize = 4_000;
const RESULT_CHARS: usize = 4_000;
const TOOL_NAME_CHARS: usize = 120;
const TOOL_DESCRIPTION_CHARS: usize = 400;

pub fn enabled(store: &Store) -> bool {
    std::env::var_os("NOD_DEVTOOLS").is_some() && traces_setting(store)
}

fn traces_setting(store: &Store) -> bool {
    store
        .setting("session")
        .and_then(|session| session.get("traces").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if !enabled(ctx.store) {
        return None;
    }
    match (ctx.method, ctx.path) {
        ("GET", "/api/traces") => Some(Reply::ok(json!({ "turns": list(ctx.store) }))),
        ("DELETE", "/api/traces") => {
            ctx.store.clear(COLLECTION);
            ctx.refresh();
            Some(Reply::ok(json!({ "ok": true })))
        }
        ("GET", _) => {
            let id = ctx
                .path
                .strip_prefix("/api/turns/")?
                .strip_suffix("/trace")?;
            if !valid_id(id) {
                return None;
            }
            Some(match read(ctx.store, id) {
                Some(trace) => Reply::ok(trace),
                None => Reply::error(404, "Turn not found."),
            })
        }
        _ => None,
    }
}

fn valid_id(value: &str) -> bool {
    value.len() == 36
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

pub struct TraceIds<'a> {
    pub turn: &'a str,
    pub thread: &'a str,
    pub bot: &'a str,
    pub source: &'a str,
}

pub struct TraceRequest<'a> {
    pub prompt: &'a str,
    pub system: Option<&'a str>,
    pub history: &'a [(String, String)],
    pub tools: &'a [crate::llm::ToolSpec],
}

impl<'a> TraceResult<'a> {
    pub fn completed(
        outcome: &crate::llm::CompletionOutcome,
        started_at: &'a str,
        calls: &'a [Value],
    ) -> Self {
        Self {
            calls,
            started_at,
            reply: Some(outcome.text.clone()),
            thinking: Some(outcome.thinking.clone()),
            provider: Some(outcome.provider.clone()),
            model: Some(outcome.model_id.clone()),
            switched_from: outcome.switched_from.clone(),
            input_tokens: outcome.input_tokens,
            output_tokens: outcome.output_tokens,
            cost_usd: outcome.cost_usd,
            error: None,
        }
    }

    pub fn failed(error: &str, started_at: &'a str, calls: &'a [Value]) -> Self {
        Self {
            calls,
            started_at,
            reply: None,
            thinking: None,
            provider: None,
            model: None,
            switched_from: None,
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: 0.0,
            error: Some(error.to_string()),
        }
    }
}
pub struct TraceResult<'a> {
    pub calls: &'a [Value],
    pub started_at: &'a str,
    pub reply: Option<String>,
    pub thinking: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub switched_from: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub error: Option<String>,
}

pub fn capture(
    store: &Store,
    ids: TraceIds<'_>,
    request: TraceRequest<'_>,
    result: TraceResult<'_>,
) {
    if enabled(store) {
        record(store, ids, request, result);
    }
}

pub fn record(
    store: &Store,
    ids: TraceIds<'_>,
    request: TraceRequest<'_>,
    result: TraceResult<'_>,
) {
    if !valid_id(ids.turn) {
        return;
    }
    let redactor = redactor(store);
    let finished_at = iso_now();
    let duration_ms = parse_iso(result.started_at)
        .map(|start| (crate::util::now() - start).num_milliseconds().max(0))
        .unwrap_or(0);

    let mut history: Vec<&(String, String)> = request.history.iter().collect();
    if let Some((role, body)) = history.last()
        && role == "user"
        && body.trim() == request.prompt.trim()
    {
        history.pop();
    }
    if history.len() > HISTORY_LIMIT {
        history = history.split_off(history.len() - HISTORY_LIMIT);
    }
    let messages: Vec<Value> = history
        .into_iter()
        .map(|(role, body)| {
            json!({
                "role": role,
                "text": clip(&redactor, body, MESSAGE_CHARS)
            })
        })
        .collect();
    let tools: Vec<Value> = request
        .tools
        .iter()
        .take(TOOL_LIMIT)
        .map(|tool| {
            json!({
                "name": clip(&redactor, &tool.name, TOOL_NAME_CHARS),
                "description": clip(&redactor, &tool.description, TOOL_DESCRIPTION_CHARS)
            })
        })
        .collect();
    let calls: Vec<Value> = result
        .calls
        .iter()
        .take(CALL_LIMIT)
        .map(|call| {
            json!({
                "tool": clip(&redactor,
                    call.get("tool").and_then(Value::as_str).unwrap_or_default(),
                    TOOL_NAME_CHARS
                ),
                "arguments": clip(&redactor,
                    &call.get("arguments").cloned().unwrap_or(Value::Null).to_string(),
                    ARGUMENT_CHARS
                ),
                "result": clip(&redactor,
                    call.get("result").and_then(Value::as_str).unwrap_or_default(),
                    RESULT_CHARS
                ),
                "isError": call
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            })
        })
        .collect();
    let status = if result.error.is_some() {
        "failed"
    } else {
        "succeeded"
    };
    let call = json!({
        "id": format!("{}:1", ids.turn),
        "provider": result.provider,
        "model": result.model,
        "switchedFrom": result.switched_from,
        "startedAt": result.started_at,
        "endedAt": finished_at,
        "systemPrompt": clip(&redactor, request.system.unwrap_or_default(), SYSTEM_CHARS),
        "tools": tools,
        "messages": messages,
        "calls": calls,
        "output": {
            "text": result.reply.map(|text| clip(&redactor, &text, REPLY_CHARS)),
            "thinking": result.thinking.map(|text| clip(&redactor, &text, REPLY_CHARS))
        },
        "usage": {
            "inputTokens": result.input_tokens,
            "outputTokens": result.output_tokens,
            "totalTokens": result.input_tokens + result.output_tokens,
            "costUsd": result.cost_usd
        },
        "stopReason": status,
        "error": result.error.map(|text| clip(&redactor, &text, MESSAGE_CHARS))
    });
    let trace = json!({
        "turn": {
            "id": ids.turn,
            "threadId": ids.thread,
            "botId": ids.bot,
            "source": ids.source,
            "status": status,
            "prompt": clip(&redactor, request.prompt, PROMPT_CHARS),
            "createdAt": result.started_at,
            "startedAt": result.started_at,
            "finishedAt": finished_at,
            "durationMs": duration_ms >= 0
        },
        "calls": [call],
        "steps": []
    });
    if store.put(COLLECTION, ids.turn, &trace).is_ok() {
        prune(store);
    }
}

fn clip(redactor: &Redactor, value: &str, limit: usize) -> String {
    redactor
        .redact(value, limit.saturating_mul(4).max(16))
        .chars()
        .take(limit)
        .collect()
}

fn prune(store: &Store) {
    let cutoff = crate::util::now() - chrono::Duration::days(KEEP_DAYS);
    let cutoff = crate::util::iso(cutoff);
    for (id, trace) in store.pairs(COLLECTION) {
        let finished = trace
            .get("turn")
            .and_then(|turn| turn.get("finishedAt"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if finished.is_empty() || finished < cutoff.as_str() {
            store.delete(COLLECTION, &id);
        }
    }
}

pub fn list(store: &Store) -> Vec<Value> {
    let mut turns: Vec<Value> = store
        .pairs(COLLECTION)
        .into_iter()
        .map(|(_, trace)| trace.get("turn").cloned().unwrap_or(Value::Null))
        .filter(|turn| turn.is_object())
        .collect();
    turns.sort_by_key(|turn| std::cmp::Reverse(text(turn, "startedAt")));
    turns.truncate(LIST_LIMIT);
    turns
}

pub fn read(store: &Store, turn: &str) -> Option<Value> {
    if !valid_id(turn) {
        return None;
    }
    store.get(COLLECTION, turn)
}

pub(crate) fn redactor(store: &Store) -> Redactor {
    let mut redactor = Redactor::default();
    if let Some(connections) = super::models_internal(store)
        .get("connections")
        .and_then(Value::as_array)
    {
        for connection in connections {
            if let Some(key) = connection.get("key").and_then(Value::as_str) {
                redactor = redactor.secret(key);
            }
        }
    }
    for name in [
        "NOD_VAULT_KEY",
        "NOD_NEW_VAULT_KEY",
        "NOD_AUTH_TOKEN",
        "NOD_TRACES_TOKEN",
    ] {
        if let Ok(value) = std::env::var(name) {
            redactor = redactor.secret(value);
        }
    }
    for name in ["USERPROFILE", "HOME"] {
        if let Ok(value) = std::env::var(name) {
            redactor = redactor.with_path(value, "~");
        }
    }
    redactor
}

#[cfg(test)]
mod tests {
    use super::{TraceIds, TraceRequest, TraceResult, list, read, record};
    use crate::db::Store;
    use serde_json::{Value, json};

    #[test]
    fn traces_are_bounded_and_strip_known_secrets() {
        let store = Store::open_in_memory().unwrap();
        let secret = "correct-horse-battery-staple";
        store.set_setting(
            "models",
            &json!({
                "connections": [{ "id": "c1", "key": secret }],
                "selection": { "connectionId": "c1", "modelId": "m1", "effort": "off" }
            }),
        );

        let long = "x".repeat(20_000);
        let history: Vec<(String, String)> = (0..60)
            .map(|index| ("user".to_string(), format!("message {index} {long}")))
            .collect();
        let tools = vec![crate::llm::ToolSpec {
            name: "workspace_read".to_string(),
            description: long.clone(),
            parameters: json!({ "type": "object" }),
        }];
        let calls: Vec<Value> = (0..60)
            .map(|index| {
                json!({
                    "tool": format!("tool_{index}"),
                    "arguments": { "path": format!("notes/{index}"), "secret": secret },
                    "result": long,
                    "isError": false
                })
            })
            .collect();

        record(
            &store,
            TraceIds {
                turn: "11111111-1111-4111-8111-111111111111",
                thread: "thread-1",
                bot: "main",
                source: "chat",
            },
            TraceRequest {
                prompt: &format!("Read {secret} then {long}"),
                system: Some(&format!("You are Nod. {secret} {long}")),
                history: &history,
                tools: &tools,
            },
            TraceResult {
                calls: &calls,
                started_at: "2026-11-29T10:00:00.000Z",
                reply: Some(format!("Answer {secret} {long}")),
                thinking: Some(long.clone()),
                provider: Some("openai".to_string()),
                model: Some("gpt-5".to_string()),
                switched_from: None,
                input_tokens: 10,
                output_tokens: 20,
                cost_usd: 0.01,
                error: None,
            },
        );

        let stored = store
            .get("turn_traces", "11111111-1111-4111-8111-111111111111")
            .unwrap();
        let serialized = stored.to_string();
        assert!(serialized.len() < 200_000);
        assert!(!serialized.contains(secret));
        assert!(serialized.contains("sk-[redacted]") || serialized.contains("[redacted]"));
        assert_eq!(stored["turn"]["status"], json!("succeeded"));
        assert_eq!(stored["turn"]["botId"], json!("main"));
        assert_eq!(stored["turn"]["threadId"], json!("thread-1"));
        assert!(stored["calls"][0]["messages"].as_array().unwrap().len() <= 16);
        assert!(stored["calls"][0]["tools"].as_array().unwrap().len() <= 40);
        assert!(
            stored["calls"][0]["output"]["text"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                <= 8_000
        );
        assert!(stored["calls"][0]["calls"].as_array().unwrap().len() <= 24);
        assert_eq!(stored["calls"][0]["usage"]["totalTokens"], json!(30));
    }

    #[test]
    fn trace_list_is_newest_first_and_rejects_bad_ids() {
        let store = Store::open_in_memory().unwrap();
        for (id, started) in [
            ("a", "2026-01-01T00:00:00.000Z"),
            ("b", "2026-03-01T00:00:00.000Z"),
            ("c", "2026-02-01T00:00:00.000Z"),
        ] {
            record(
                &store,
                TraceIds {
                    turn: &format!("{id:0>36}"),
                    thread: "thread",
                    bot: "main",
                    source: "chat",
                },
                TraceRequest {
                    prompt: &format!("prompt {id}"),
                    system: None,
                    history: &[],
                    tools: &[],
                },
                TraceResult {
                    calls: &[],
                    started_at: started,
                    reply: Some(format!("reply {id}")),
                    thinking: None,
                    provider: None,
                    model: None,
                    switched_from: None,
                    input_tokens: 1,
                    output_tokens: 1,
                    cost_usd: 0.0,
                    error: None,
                },
            );
        }

        let turns = list(&store);
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[0]["startedAt"], json!("2026-03-01T00:00:00.000Z"));
        assert_eq!(turns[2]["startedAt"], json!("2026-01-01T00:00:00.000Z"));
        assert!(read(&store, "00000000-0000-0000-0000-000000000000").is_none());
        assert!(read(&store, "../models").is_none());
        assert!(read(&store, "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa").is_none());
    }

    #[test]
    fn a_chat_turn_records_a_redacted_trace_and_serves_it_only_in_dev() {
        use crate::api::{Ctx, bots, chat, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;
        use tiny_http::{Header, Response, Server, StatusCode};

        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            let request = match server.recv() {
                Ok(request) => request,
                Err(_) => return,
            };
            let mut response = Response::from_string(
                json!({
                    "choices": [{
                        "message": { "content": "Short answer." },
                        "finish_reason": "stop"
                    }],
                    "usage": { "prompt_tokens": 9, "completion_tokens": 4 }
                })
                .to_string(),
            )
            .with_status_code(StatusCode(200));
            if let Ok(header) = Header::from_bytes("Content-Type", "application/json") {
                response.add_header(header);
            }
            let _ = request.respond(response);
        });

        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let key = "stub-secret-key-987654";
        store.set_setting("session", &json!({ "traces": true }));
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "trace-connection",
                    "provider": "compatible",
                    "method": "api_key",
                    "label": "Stub",
                    "status": "connected",
                    "url": format!("http://127.0.0.1:{port}"),
                    "models": [{ "id": "stub-1", "name": "Stub" }],
                    "key": key
                }],
                "selection": {
                    "connectionId": "trace-connection",
                    "modelId": "stub-1",
                    "effort": "off"
                },
                "routes": {}
            }),
        );

        unsafe {
            std::env::set_var("NOD_DEVTOOLS", "1");
        }
        let turn = "22222222-2222-4222-8222-222222222222";
        let prompt = format!("Use my key {key} briefly.");
        let result = chat::run_agent_with_tools(
            store.as_ref(),
            live.as_ref(),
            turn,
            "trace-thread",
            bots::MAIN_BOT_ID,
            false,
            None,
            true,
            false,
            &prompt,
            None,
            None,
            Some("Answer in one line."),
            &[("user".to_string(), "hello".to_string())],
            |_| {},
        );
        assert!(result.is_ok(), "{}", result.err().unwrap_or_default());
        handle.join().unwrap();

        let query = HashMap::new();
        let trace_path = format!("/api/turns/{turn}/trace");
        let trace = dispatch(&Ctx {
            method: "GET",
            path: &trace_path,
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        });
        assert_eq!(trace.status, 200, "{:?}", trace.body);
        let serialized = trace.body.to_string();
        assert!(serialized.contains("Short answer."));
        assert!(serialized.contains("Answer in one line."));
        assert!(!serialized.contains(key));
        assert!(!serialized.contains("stub-secret-key"));
        assert_eq!(trace.body["turn"]["source"], json!("chat"));
        assert_eq!(trace.body["turn"]["status"], json!("succeeded"));
        assert_eq!(trace.body["calls"][0]["usage"]["inputTokens"], json!(9));
        assert_eq!(trace.body["calls"][0]["usage"]["outputTokens"], json!(4));
        assert_eq!(
            trace.body["calls"][0]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["text"] == json!("hello"))
                .count(),
            1
        );
        assert!(
            trace.body["calls"][0]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == json!("workspace_read"))
        );
        assert_eq!(list(&store).len(), 1);

        let listing = dispatch(&Ctx {
            method: "GET",
            path: "/api/traces",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        });
        assert_eq!(listing.status, 200);
        assert_eq!(listing.body["turns"].as_array().unwrap().len(), 1);
        assert_eq!(listing.body["turns"][0]["id"], json!(turn));

        let blocked_server = Server::http("127.0.0.1:0").unwrap();
        let blocked_port = blocked_server.server_addr().to_ip().unwrap().port();
        let blocked_handle = std::thread::spawn(move || {
            let request = match blocked_server.recv() {
                Ok(request) => request,
                Err(_) => return,
            };
            let header = Header::from_bytes("Content-Type", "application/json").unwrap();
            let _ = request.respond(
                Response::from_string(
                    json!({
                        "choices": [{ "message": { "content": "Not recorded." } }],
                        "usage": { "prompt_tokens": 1, "completion_tokens": 2 }
                    })
                    .to_string(),
                )
                .with_header(header),
            );
        });
        let mut models = store.setting("models").unwrap();
        models["connections"][0]["url"] = json!(format!("http://127.0.0.1:{blocked_port}"));
        store.set_setting("models", &models);
        store.set_setting("session", &json!({ "traces": false }));
        let blocked_turn = "33333333-3333-4333-8333-333333333333";
        let blocked = chat::run_agent_with_tools(
            store.as_ref(),
            live.as_ref(),
            blocked_turn,
            "trace-thread",
            bots::MAIN_BOT_ID,
            false,
            None,
            true,
            false,
            "Second turn",
            None,
            None,
            Some("Answer in one line."),
            &[],
            |_| {},
        );
        assert!(blocked.is_ok(), "{}", blocked.err().unwrap_or_default());
        blocked_handle.join().unwrap();
        assert!(read(&store, blocked_turn).is_none());

        unsafe {
            std::env::remove_var("NOD_DEVTOOLS");
        }
        let hidden = dispatch(&Ctx {
            method: "GET",
            path: "/api/traces",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        });
        assert_eq!(hidden.status, 404);
    }
}
