use crate::llm::{ToolCallRequest, ToolExecResult};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const MOST_FAILURES: usize = 5;
const SAME_RESULTS: usize = 3;
const REASON_CHARS: usize = 300;
const READS_BEFORE_HINT: usize = 4;
const MOST_READS: usize = 6;
const NEXT_STEP: &str = "Use the ids, addresses and fields already in the results you have. For a change that needs an id from a read, call SEARCH_TOOLS with the exact name of the tool that makes the change, read its schema and call it with those ids. If something is really missing, tell the owner what.";

#[derive(Default)]
pub struct ToolGuard {
    failures: HashMap<String, (usize, String)>,
    repeated: Option<(String, String, usize)>,
    batch: HashSet<String>,
    reads: HashMap<String, usize>,
}

fn site(request: &ToolCallRequest) -> Option<String> {
    let opens = request.name == "web_fetch"
        || (request.name == "browser" && request.arguments["action"] == json!("open"));
    if !opens {
        return None;
    }
    let addresses = super::trust::addresses(&request.name, &request.arguments);
    let host = url::Url::parse(addresses.first()?)
        .ok()?
        .host_str()?
        .to_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

fn tool_key(request: &ToolCallRequest) -> String {
    if let Some(site) = site(request) {
        return json!([request.name, "open", site]).to_string();
    }
    if request.name != "CONNECTED_MCP_CALL" {
        return request.name.clone();
    }
    json!([
        request.name,
        request.arguments["connectionId"],
        request.arguments["tool"]
    ])
    .to_string()
}

fn unknown_actions_key(request: &ToolCallRequest) -> Option<String> {
    (request.name == "CONNECTED_MCP_CALL")
        .then(|| json!([request.name, request.arguments["connectionId"]]).to_string())
}

fn counts_as_read(request: &ToolCallRequest) -> bool {
    request.name == "CONNECTED_MCP_CALL" || request.name.starts_with("mcp__")
}

fn reason(content: &str) -> String {
    let parsed = serde_json::from_str::<Value>(content).ok();
    parsed
        .as_ref()
        .and_then(|body| body["error"].as_str())
        .unwrap_or(content)
        .chars()
        .take(REASON_CHARS)
        .collect()
}

impl ToolGuard {
    pub fn begin_batch(&mut self) {
        self.batch.clear();
    }

    pub fn refusal(&self, request: &ToolCallRequest) -> Option<String> {
        let key = tool_key(request);
        if counts_as_read(request)
            && self
                .reads
                .get(&key)
                .is_some_and(|count| *count >= MOST_READS)
        {
            return Some(format!(
                "Not run: this read already ran {MOST_READS} times in this turn and each result is above. {NEXT_STEP}"
            ));
        }
        let (count, last) = [Some(key), unknown_actions_key(request)]
            .into_iter()
            .flatten()
            .filter_map(|key| self.failures.get(&key))
            .find(|(count, _)| *count >= MOST_FAILURES)?;
        Some(format!(
            "Not run: this tool failed {count} times in a row in this turn. The last error was: {last} Do not call it again. Use another way, or tell the owner what failed and why."
        ))
    }

    pub fn settle(&mut self, request: &ToolCallRequest, result: &mut ToolExecResult) {
        let key = tool_key(request);
        if result.is_error {
            let first_in_batch = self
                .batch
                .insert(json!([request.name, request.arguments]).to_string());
            let unknown = unknown_actions_key(request)
                .filter(|_| result.content.contains(super::apps::UNKNOWN_ACTION));
            for key in [Some(key), unknown].into_iter().flatten() {
                let failure = self.failures.entry(key).or_default();
                if first_in_batch {
                    failure.0 += 1;
                }
                failure.1 = reason(&result.content);
            }
            self.repeated = None;
            return;
        }
        self.failures.remove(&key);
        if let Some(key) = unknown_actions_key(request) {
            self.failures.remove(&key);
        }
        if counts_as_read(request) && !result.content.contains("approval_required") {
            let reads = self.reads.entry(key).or_default();
            *reads += 1;
            if *reads >= READS_BEFORE_HINT {
                result.content.push_str(&format!(
                    "\n[This read has now run {reads} times in this turn. Reading again rarely adds anything. {NEXT_STEP}]"
                ));
            }
        }
        let call = json!([request.name, request.arguments]).to_string();
        let count = match self.repeated.take() {
            Some((last_call, last_result, count))
                if last_call == call && last_result == result.content =>
            {
                count + 1
            }
            _ => 1,
        };
        self.repeated = Some((call, result.content.clone(), count));
        if count >= SAME_RESULTS {
            result.content.push_str(&format!(
                "\n[This exact call returned the same result {count} times in a row. Use the result you have instead of repeating it.]"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, arguments: Value) -> ToolCallRequest {
        ToolCallRequest {
            id: "call".to_string(),
            name: name.to_string(),
            arguments,
        }
    }

    fn outcome(content: &str, is_error: bool) -> ToolExecResult {
        ToolExecResult {
            content: content.to_string(),
            is_error,
        }
    }

    #[test]
    fn a_tool_that_keeps_failing_is_refused_with_its_last_error() {
        let mut guard = ToolGuard::default();
        let browser = call("browser", json!({ "action": "click", "selector": "@e1" }));
        let mut failed = outcome(r#"{"ok":false,"error":"The control is covered."}"#, true);
        for _ in 0..MOST_FAILURES - 1 {
            guard.begin_batch();
            guard.settle(&browser, &mut failed);
        }
        assert!(guard.refusal(&browser).is_none());
        guard.settle(&browser, &mut outcome("page", false));
        for _ in 0..MOST_FAILURES {
            assert!(guard.refusal(&browser).is_none());
            guard.begin_batch();
            guard.settle(&browser, &mut failed);
        }
        assert!(
            guard
                .refusal(&browser)
                .unwrap()
                .contains("The control is covered.")
        );
        assert!(guard.refusal(&call("web_fetch", json!({}))).is_none());
    }

    #[test]
    fn failures_of_web_pages_count_per_site_and_an_identical_batch_counts_once() {
        let mut guard = ToolGuard::default();
        let fetch = |url: &str| call("web_fetch", json!({ "url": url }));
        let open = |url: &str| call("browser", json!({ "action": "open", "url": url }));
        for site in 0..MOST_FAILURES {
            guard.settle(
                &fetch(&format!("https://site-{site}.test/a")),
                &mut outcome("down", true),
            );
        }
        assert!(guard.refusal(&fetch("https://other.test/a")).is_none());
        guard.begin_batch();
        let same = fetch("https://flaky.test/page");
        for _ in 0..MOST_FAILURES + 2 {
            guard.settle(&same, &mut outcome("down", true));
        }
        assert!(guard.refusal(&same).is_none());
        for round in 1..MOST_FAILURES {
            guard.begin_batch();
            guard.settle(&same, &mut outcome("down", true));
            assert_eq!(guard.refusal(&same).is_some(), round + 1 >= MOST_FAILURES);
        }
        assert!(
            guard
                .refusal(&fetch("https://www.flaky.test/other"))
                .is_some()
        );
        assert!(guard.refusal(&open("https://flaky.test/page")).is_none());
        assert!(
            guard
                .refusal(&call("browser", json!({ "action": "click" })))
                .is_none()
        );
        for _ in 0..MOST_FAILURES {
            guard.begin_batch();
            guard.settle(&open("https://flaky.test/x"), &mut outcome("down", true));
        }
        assert!(guard.refusal(&open("https://flaky.test/y")).is_some());
        assert!(guard.refusal(&open("https://fine.test/y")).is_none());
    }

    #[test]
    fn one_failing_app_tool_does_not_block_another() {
        let mut guard = ToolGuard::default();
        let app = |tool: &str| {
            call(
                "CONNECTED_MCP_CALL",
                json!({ "connectionId": "app-1", "tool": tool }),
            )
        };
        for _ in 0..MOST_FAILURES {
            guard.begin_batch();
            guard.settle(&app("list_items"), &mut outcome("failed", true));
        }
        assert!(guard.refusal(&app("list_items")).is_some());
        assert!(guard.refusal(&app("read_item")).is_none());
    }

    #[test]
    fn five_unknown_app_actions_under_new_names_stop_the_app_for_the_turn() {
        let mut guard = ToolGuard::default();
        let app = |connection: &str, tool: &str| {
            call(
                "CONNECTED_MCP_CALL",
                json!({ "connectionId": connection, "tool": tool }),
            )
        };
        let unknown = format!("{} THAT_ACTION.", super::super::apps::UNKNOWN_ACTION);
        for round in 0..MOST_FAILURES {
            assert!(guard.refusal(&app("app-1", "MAIL_NEXT")).is_none());
            guard.begin_batch();
            guard.settle(
                &app("app-1", &format!("MAIL_GUESS_{round}")),
                &mut outcome(&unknown, true),
            );
        }
        assert!(guard.refusal(&app("app-1", "MAIL_NEXT")).is_some());
        assert!(guard.refusal(&app("app-2", "MAIL_NEXT")).is_none());
    }

    #[test]
    fn a_read_repeated_with_new_arguments_gets_a_hint_then_a_refusal() {
        let mut guard = ToolGuard::default();
        let fetch = |query: &str| {
            call(
                "CONNECTED_MCP_CALL",
                json!({ "connectionId": "mail", "tool": "FETCH", "input": { "query": query } }),
            )
        };
        for round in 1..=MOST_READS {
            assert!(guard.refusal(&fetch("x")).is_none());
            let mut result = outcome(&format!("page {round}"), false);
            guard.settle(&fetch(&round.to_string()), &mut result);
            assert_eq!(
                result.content.contains("times in this turn"),
                round >= READS_BEFORE_HINT
            );
        }
        assert!(guard.refusal(&fetch("y")).unwrap().contains("SEARCH_TOOLS"));
        let other = call(
            "CONNECTED_MCP_CALL",
            json!({ "connectionId": "mail", "tool": "REPLY" }),
        );
        assert!(guard.refusal(&other).is_none());
    }

    #[test]
    fn only_an_identical_repeat_gets_the_note() {
        let mut guard = ToolGuard::default();
        let read = call("workspace_read", json!({ "path": "notes.md" }));
        for _ in 0..SAME_RESULTS - 1 {
            let mut same = outcome("text", false);
            guard.settle(&read, &mut same);
            assert_eq!(same.content, "text");
        }
        let mut changed = outcome("new text", false);
        guard.settle(&read, &mut changed);
        assert_eq!(changed.content, "new text");
        for _ in 0..SAME_RESULTS - 2 {
            guard.settle(&read, &mut outcome("new text", false));
        }
        let mut repeated = outcome("new text", false);
        guard.settle(&read, &mut repeated);
        assert!(repeated.content.starts_with("new text\n["));
    }
}
