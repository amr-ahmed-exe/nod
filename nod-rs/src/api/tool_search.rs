use super::chat::{set_thread_meta, thread_meta};
use crate::db::Store;
use crate::llm::ToolSpec;
use serde_json::{Value, json};
use std::sync::Mutex;

pub const NAME: &str = "tool_search";

const CORE: &[&str] = &[
    "present",
    "ask_user",
    "web_search",
    "web_fetch",
    "memory_find",
    "memory_read",
    "skills",
    "task",
    "plan",
    "jobs",
    "sign_in",
    NAME,
];
const MOST_FOUND: usize = 8;
const MOST_KEPT: usize = 12;
const SUMMARY_CHARS: usize = 110;

fn is_app_tool(name: &str) -> bool {
    name == "SEARCH_TOOLS" || name == "CONNECTED_MCP_CALL" || name.starts_with("mcp__")
}

pub struct Lean {
    deferred: Vec<ToolSpec>,
    loaded: Mutex<Vec<ToolSpec>>,
}

pub fn split(tools: Vec<ToolSpec>, kept: &[String]) -> (Vec<ToolSpec>, Lean) {
    let apps_in_reach = tools.iter().any(|tool| tool.name.starts_with("mcp__"));
    let mut core = Vec::new();
    let mut remembered: Vec<(usize, ToolSpec)> = Vec::new();
    let mut apps = Vec::new();
    let mut deferred = Vec::new();
    for tool in tools {
        if CORE.contains(&tool.name.as_str()) {
            core.push(tool);
        } else if let Some(at) = kept.iter().position(|name| *name == tool.name) {
            remembered.push((at, tool));
        } else if apps_in_reach && is_app_tool(&tool.name) {
            apps.push(tool);
        } else {
            deferred.push(tool);
        }
    }
    if !deferred.is_empty() {
        core.push(spec(&deferred));
    }
    remembered.sort_by_key(|(at, _)| *at);
    core.extend(remembered.into_iter().map(|(_, tool)| tool));
    core.extend(apps);
    (
        core,
        Lean {
            deferred,
            loaded: Mutex::new(Vec::new()),
        },
    )
}

fn spec(deferred: &[ToolSpec]) -> ToolSpec {
    let names: Vec<&str> = deferred
        .iter()
        .filter(|tool| !tool.name.starts_with("mcp__"))
        .map(|tool| tool.name.as_str())
        .collect();
    ToolSpec {
        name: NAME.to_string(),
        description: format!(
            "Load tools you do not have yet. Only loaded tools can be called; a loaded tool is ready in your next step and stays for this chat. Pass words for the job in query, or exact names in names. Not loaded: {}.",
            names.join(", ")
        ),
        parameters: json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Words for what you need to do, such as browser, schedule or workspace files." },
                "names": { "type": "array", "items": { "type": "string" }, "description": "Exact tool names to load." }
            }
        }),
    }
}

fn words(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
        .map(str::to_string)
        .collect()
}

fn score(tool: &ToolSpec, words: &[String]) -> usize {
    let name = tool.name.to_lowercase().replace('_', " ");
    let description = tool.description.to_lowercase();
    words
        .iter()
        .map(|word| {
            usize::from(name.contains(word.as_str())) * 3
                + usize::from(description.contains(word.as_str()))
        })
        .sum()
}

fn summary(tool: &ToolSpec) -> String {
    let first = tool.description.split(". ").next().unwrap_or_default();
    first.chars().take(SUMMARY_CHARS).collect()
}

impl Lean {
    pub fn added(&self) -> Vec<ToolSpec> {
        self.loaded
            .lock()
            .map(|loaded| loaded.clone())
            .unwrap_or_default()
    }

    pub fn is_loaded(&self, name: &str) -> bool {
        self.loaded
            .lock()
            .is_ok_and(|loaded| loaded.iter().any(|tool| tool.name == name))
    }

    pub fn is_known(&self, name: &str) -> bool {
        self.deferred.iter().any(|tool| tool.name == name)
    }

    pub fn names(&self) -> Vec<String> {
        self.added().into_iter().map(|tool| tool.name).collect()
    }

    pub fn load(&self, args: &Value) -> (String, bool) {
        let asked: Vec<String> = args["names"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_lowercase)
            .collect();
        let words = words(args["query"].as_str().unwrap_or_default());
        if asked.is_empty() && words.is_empty() {
            return (
                json!({ "ok": false, "error": "Give words for the job in query or exact tool names in names." }).to_string(),
                true,
            );
        }
        let Ok(mut loaded) = self.loaded.lock() else {
            return (
                json!({ "ok": false, "error": "The tool list could not be read." }).to_string(),
                true,
            );
        };
        let mut found: Vec<(usize, &ToolSpec)> = self
            .deferred
            .iter()
            .filter_map(|tool| {
                let named = asked.contains(&tool.name.to_lowercase());
                let points = score(tool, &words);
                (named || points > 0).then_some((if named { usize::MAX } else { points }, tool))
            })
            .collect();
        found.sort_by_key(|(points, _)| std::cmp::Reverse(*points));
        found.truncate(MOST_FOUND);
        let mut ready = Vec::new();
        for (_, tool) in found {
            if !loaded.iter().any(|have| have.name == tool.name) {
                loaded.push(tool.clone());
            }
            ready.push(json!({ "name": tool.name, "does": summary(tool) }));
        }
        if ready.is_empty() {
            let available: Vec<&str> = self
                .deferred
                .iter()
                .filter(|tool| !loaded.iter().any(|have| have.name == tool.name))
                .map(|tool| tool.name.as_str())
                .collect();
            return (
                json!({
                    "ok": false,
                    "error": "No tool matches that.",
                    "notLoaded": available
                })
                .to_string(),
                true,
            );
        }
        (
            json!({
                "ok": true,
                "loaded": ready,
                "note": "These tools are ready to call in your next step."
            })
            .to_string(),
            false,
        )
    }
}

pub fn kept(store: &Store, thread: &str) -> Vec<String> {
    let meta = thread_meta(store, thread);
    let at = |key: &str| meta[key].as_str().unwrap_or_default().to_string();
    if at("loadedToolsAt") < at("chatRestartedAt") {
        return Vec::new();
    }
    meta["loadedTools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect()
}

pub fn keep(store: &Store, thread: &str, before: &[String], loaded: &[String]) {
    let mut names: Vec<String> = before.to_vec();
    for name in loaded {
        names.retain(|have| have != name);
        names.push(name.clone());
    }
    let surplus = names.len().saturating_sub(MOST_KEPT);
    names.drain(..surplus);
    if names != before {
        set_thread_meta(
            store,
            thread,
            json!({ "loadedTools": names, "loadedToolsAt": crate::util::iso_now() }),
        );
    }
}

#[cfg(test)]
pub fn keep_everything(store: &Store, thread: &str) {
    let (catalog, _) = super::chat::build_turn_tools_focused(
        store,
        true,
        true,
        super::bots::MAIN_BOT_ID,
        None,
        &[],
    );
    let names: Vec<String> = catalog
        .into_iter()
        .map(|tool| tool.name)
        .filter(|name| !name.starts_with("mcp__"))
        .collect();
    set_thread_meta(
        store,
        thread,
        json!({ "loadedTools": names, "loadedToolsAt": crate::util::iso_now() }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, description: &str) -> ToolSpec {
        ToolSpec {
            name: name.to_string(),
            description: description.to_string(),
            parameters: json!({ "type": "object" }),
        }
    }

    fn catalog() -> Vec<ToolSpec> {
        vec![
            tool("present", "Show a card."),
            tool("web_search", "Search the web."),
            tool(
                "browser",
                "Use Nod's private browser. Click and fill pages.",
            ),
            tool("workspace_read", "Read a file from this chat's workspace."),
            tool("schedule_create", "Create a schedule that runs later."),
            tool("SEARCH_TOOLS", "Search connected apps."),
        ]
    }

    #[test]
    fn only_the_core_and_a_loader_start_the_turn() {
        let (core, lean) = split(catalog(), &[]);
        let names: Vec<&str> = core.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, ["present", "web_search", NAME]);
        assert!(lean.is_known("browser"));
        assert!(!lean.is_loaded("browser"));
        assert!(core[2].description.contains("browser"));
    }

    #[test]
    fn a_found_tool_is_added_once_and_a_miss_adds_nothing() {
        let (_, lean) = split(catalog(), &[]);
        let (found, failed) = lean.load(&json!({ "query": "open a page in the browser" }));
        assert!(!failed, "{found}");
        assert!(lean.is_loaded("browser"));
        lean.load(&json!({ "names": ["browser"] }));
        assert_eq!(lean.names(), ["browser"]);
        let (miss, failed) = lean.load(&json!({ "query": "zzzz qqqq" }));
        assert!(failed, "{miss}");
        assert_eq!(lean.names(), ["browser"]);
        let (empty, failed) = lean.load(&json!({}));
        assert!(failed, "{empty}");
    }

    #[test]
    fn tools_kept_from_earlier_turns_start_loaded_and_apps_follow_their_tools() {
        let (core, _) = split(catalog(), &["schedule_create".to_string()]);
        assert!(core.iter().any(|tool| tool.name == "schedule_create"));
        assert!(!core.iter().any(|tool| tool.name == "SEARCH_TOOLS"));
        let mut with_apps = catalog();
        with_apps.push(tool("mcp__gmail__search", "Search mail."));
        let (core, _) = split(with_apps, &[]);
        assert!(core.iter().any(|tool| tool.name == "SEARCH_TOOLS"));
        assert!(core.iter().any(|tool| tool.name == "mcp__gmail__search"));
    }
}
