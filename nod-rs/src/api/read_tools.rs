use super::chat::{WEB_FETCH_CHARS, argument_u64, tool_error, workspace_thread, workspace_tool};
use super::{bots, text, trust};
use crate::db::Store;
use crate::llm::{ToolCallRequest, ToolExecResult};
use crate::runtime::workspace::WorkspaceQuery;
use crate::server::Live;
use serde_json::json;

pub const MOST_AT_ONCE: usize = 6;

pub fn is_read(name: &str) -> bool {
    matches!(
        name,
        "web_search"
            | "web_fetch"
            | "workspace_read"
            | "workspace_ls"
            | "workspace_find"
            | "workspace_grep"
            | "memory_find"
            | "memory_read"
            | "history_search"
    )
}

fn web(name: &str) -> bool {
    matches!(name, "web_search" | "web_fetch")
}

fn private(call: &ToolCallRequest) -> bool {
    trust::reads_private_data(&call.name)
        || call.name.starts_with("mcp__")
        || trust::reads_attachments(&call.name, &call.arguments)
}

pub fn overlap(calls: &[ToolCallRequest]) -> Vec<bool> {
    let mixed = calls.iter().any(private) && calls.iter().any(|call| web(&call.name));
    calls
        .iter()
        .map(|call| !mixed && is_read(&call.name))
        .collect()
}

fn same_call_runs(calls: &[&ToolCallRequest]) -> Vec<usize> {
    (0..calls.len())
        .map(|index| {
            (0..index)
                .find(|earlier| {
                    calls[*earlier].name == calls[index].name
                        && calls[*earlier].arguments == calls[index].arguments
                })
                .unwrap_or(index)
        })
        .collect()
}

pub struct Reads<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub bot_id: &'a str,
    pub thread: &'a str,
}

impl Reads<'_> {
    pub fn run(&self, req: &ToolCallRequest) -> ToolExecResult {
        let args = &req.arguments;
        match req.name.as_str() {
            "web_search" => match super::web_search::search(
                &text(args, "query"),
                argument_u64(args, "count", 6),
            ) {
                Ok(results) => ToolExecResult {
                    content: format!("[UNTRUSTED WEB SEARCH RESULTS]\n{results}"),
                    is_error: false,
                },
                Err(error) => tool_error(error),
            },
            "web_fetch" => {
                let url = text(args, "url");
                let offset = argument_u64(args, "offset", 0) as usize;
                let find = text(args, "find");
                match super::apps::read_public_page(&url, offset, &find, WEB_FETCH_CHARS) {
                    Ok((final_url, body)) => ToolExecResult {
                        content: format!("[UNTRUSTED WEB CONTENT from {final_url}]\n{body}"),
                        is_error: false,
                    },
                    Err(error) => tool_error(error),
                }
            }
            "workspace_ls" | "workspace_read" | "workspace_find" | "workspace_grep" => {
                self.workspace(req)
            }
            "memory_find" => ToolExecResult {
                content: json!({
                    "notes": bots::search_accessible_memories(
                        self.store,
                        self.bot_id,
                        &text(args, "query"),
                        25,
                    )
                })
                .to_string(),
                is_error: false,
            },
            "memory_read" => {
                let result = super::memory::recall::read(self.store, self.bot_id, args);
                ToolExecResult {
                    is_error: result["ok"] == json!(false),
                    content: result.to_string(),
                }
            }
            "history_search" => {
                let result = super::memory::recall::history(self.store, self.thread, args);
                ToolExecResult {
                    is_error: result["ok"] == json!(false),
                    content: result.to_string(),
                }
            }
            other => tool_error(format!("Unknown tool '{other}'")),
        }
    }

    fn workspace(&self, req: &ToolCallRequest) -> ToolExecResult {
        let args = &req.arguments;
        let path = text(args, "path");
        let target = match workspace_thread(self.store, self.bot_id, self.thread, &path, false) {
            Ok(target) => target,
            Err(error) => return tool_error(error),
        };
        if req.name == "workspace_read" && super::pictures::workspace_picture_path(&path) {
            return super::pictures::read_workspace_picture(self.live, &target, &path);
        }
        let pattern = text(args, "pattern");
        let start = argument_u64(args, "start", 1).max(1);
        let query = match req.name.as_str() {
            "workspace_read" => WorkspaceQuery::Read {
                path: &path,
                start,
                end: argument_u64(args, "end", start.saturating_add(399)),
            },
            "workspace_find" => WorkspaceQuery::Find {
                path: &path,
                pattern: &pattern,
            },
            "workspace_grep" => WorkspaceQuery::Grep {
                path: &path,
                pattern: &pattern,
                limit: argument_u64(args, "limit", 100),
            },
            _ => WorkspaceQuery::List { path: &path },
        };
        workspace_tool(self.live, &target, query)
    }

    pub fn run_all(&self, calls: &[&ToolCallRequest]) -> Vec<ToolExecResult> {
        let served = same_call_runs(calls);
        let first: Vec<usize> = (0..calls.len())
            .filter(|index| served[*index] == *index)
            .collect();
        let finished: Vec<ToolExecResult> = std::thread::scope(|scope| {
            let started: Vec<_> = first
                .iter()
                .map(|index| scope.spawn(|| self.run(calls[*index])))
                .collect();
            started
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|_| tool_error("The tool stopped before it finished."))
                })
                .collect()
        });
        served
            .iter()
            .map(|run| {
                let at = first
                    .iter()
                    .position(|index| index == run)
                    .unwrap_or_default();
                finished[at].clone()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_management_and_app_calls_never_join_a_parallel_batch() {
        let call = |name: &str| ToolCallRequest {
            id: "c".to_string(),
            name: name.to_string(),
            arguments: json!({}),
        };
        let calls = [
            call("manage_apps"),
            call("CONNECTED_MCP_CALL"),
            call("workspace_read"),
            call("workspace_bash"),
        ];
        assert_eq!(overlap(&calls), vec![false, false, true, false]);
    }

    #[test]
    fn identical_calls_of_one_batch_share_one_run() {
        let call = |name: &str, path: &str| ToolCallRequest {
            id: "c".to_string(),
            name: name.to_string(),
            arguments: json!({ "path": path }),
        };
        let calls = [
            call("workspace_read", "a.md"),
            call("workspace_read", "b.md"),
            call("workspace_read", "a.md"),
            call("workspace_ls", "a.md"),
            call("workspace_read", "a.md"),
        ];
        let refs: Vec<&ToolCallRequest> = calls.iter().collect();
        assert_eq!(same_call_runs(&refs), vec![0, 1, 0, 3, 0]);
    }
}
