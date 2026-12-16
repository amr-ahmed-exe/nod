use crate::llm::{ToolCallRequest, ToolExecResult};
use serde_json::{Value, json};
use std::collections::HashMap;

const MOST_FAILURES: usize = 5;
const SAME_RESULTS: usize = 3;
const REASON_CHARS: usize = 300;

#[derive(Default)]
pub struct ToolGuard {
    failures: HashMap<String, (usize, String)>,
    repeated: Option<(String, String, usize)>,
}

fn tool_key(request: &ToolCallRequest) -> String {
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
    pub fn refusal(&self, request: &ToolCallRequest) -> Option<String> {
        let (count, last) = self.failures.get(&tool_key(request))?;
        (*count >= MOST_FAILURES).then(|| {
            format!(
                "Not run: this tool failed {count} times in a row in this turn. The last error was: {last} Do not call it again. Use another way, or tell the owner what failed and why."
            )
        })
    }

    pub fn settle(&mut self, request: &ToolCallRequest, result: &mut ToolExecResult) {
        let key = tool_key(request);
        if result.is_error {
            let failure = self.failures.entry(key).or_default();
            failure.0 += 1;
            failure.1 = reason(&result.content);
            self.repeated = None;
            return;
        }
        self.failures.remove(&key);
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
            guard.settle(&browser, &mut failed);
        }
        assert!(guard.refusal(&browser).is_none());
        guard.settle(&browser, &mut outcome("page", false));
        for _ in 0..MOST_FAILURES {
            assert!(guard.refusal(&browser).is_none());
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
    fn one_failing_app_tool_does_not_block_another() {
        let mut guard = ToolGuard::default();
        let app = |tool: &str| {
            call(
                "CONNECTED_MCP_CALL",
                json!({ "connectionId": "app-1", "tool": tool }),
            )
        };
        for _ in 0..MOST_FAILURES {
            guard.settle(&app("list_items"), &mut outcome("failed", true));
        }
        assert!(guard.refusal(&app("list_items")).is_some());
        assert!(guard.refusal(&app("read_item")).is_none());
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
