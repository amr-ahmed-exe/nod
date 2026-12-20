use super::text;
use crate::db::Store;
use crate::llm::ToolSpec;
use serde_json::Value;

static PROVIDERS: [(&str, &str); 2] = [("telegram", "Telegram"), ("whatsapp", "WhatsApp")];
const NOT_OFFERED: [&str; 4] = ["workspace_bash", "workspace_job", "chrome", "sign_in"];

pub(super) const UPLOAD_REFUSED: &str = "Uploading a file to a page is not offered in a message from a phone chat. Tell the owner to open Nod for it.";

pub(super) const NOTE: &str = "\n\n[Nod: this request comes from the owner's phone chat. It is the same conversation as in the Nod app. Commands in the private computer, the owner's local files, the owner's own Chrome, signing in with a saved login, handing the browser to the owner, uploading a file to a page and connecting an app are not available from a phone. When the owner needs one of them, say plainly that they need to open Nod for it. Keep replies short and in plain text, and never write a link to a Nod page.]";

fn entry(channel: &str) -> Option<&'static (&'static str, &'static str)> {
    let name = channel.split(':').next().unwrap_or_default();
    PROVIDERS.iter().find(|(provider, _)| *provider == name)
}

pub(super) fn provider_of(channel: &str) -> Option<&'static str> {
    entry(channel).map(|(provider, _)| *provider)
}

pub(super) fn label(channel: &str) -> Option<&'static str> {
    entry(channel).map(|(_, label)| *label)
}

pub(super) fn is_phone(store: &Store, turn_id: &str) -> bool {
    store
        .get("turns", turn_id)
        .is_some_and(|turn| !text(&turn, "channel").is_empty())
}

const ANCESTOR_DEPTH: usize = 8;

fn allows(name: &str) -> bool {
    !NOT_OFFERED.contains(&name) && !name.starts_with("local_files_")
}

pub(super) fn limited(store: &Store, turn_id: &str, schedule_id: Option<&str>) -> bool {
    let flagged = |collection: &str, id: &str| {
        !id.is_empty()
            && store
                .get(collection, id)
                .is_some_and(|doc| doc.get("limited").and_then(Value::as_bool) == Some(true))
    };
    if flagged("schedules", schedule_id.unwrap_or_default()) {
        return true;
    }
    let mut next = turn_id.to_string();
    for _ in 0..ANCESTOR_DEPTH {
        let Some(turn) = store.get("turns", &next) else {
            return false;
        };
        if !text(&turn, "channel").is_empty()
            || turn.get("limited").and_then(Value::as_bool) == Some(true)
            || flagged("tasks", &text(&turn, "taskId"))
        {
            return true;
        }
        next = text(&turn, "parentTurnId");
        if next.is_empty() {
            return false;
        }
    }
    false
}

pub(super) fn limit(tools: &mut Vec<ToolSpec>) {
    tools.retain(|tool| allows(&tool.name));
}

pub(super) fn refusal(name: &str, arguments: &Value) -> Option<String> {
    if !allows(name) {
        return Some(format!(
            "'{name}' is not available in a phone chat, or in work started from one. It did not run. Tell the owner to open Nod for it."
        ));
    }
    (name == "browser" && arguments["action"] == "upload").then(|| UPLOAD_REFUSED.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(name: &str) -> ToolSpec {
        ToolSpec {
            name: name.to_string(),
            description: String::new(),
            parameters: json!({}),
        }
    }

    #[test]
    fn a_phone_turn_keeps_reading_tools_and_loses_the_ones_that_need_the_app() {
        let mut tools: Vec<ToolSpec> = [
            "workspace_bash",
            "workspace_job",
            "chrome",
            "sign_in",
            "local_files_read",
            "local_files_trash",
            "web_search",
            "workspace_read",
            "memory_find",
            "browser",
            "CONNECTED_MCP_CALL",
            "schedule_create",
        ]
        .iter()
        .map(|name| spec(name))
        .collect();
        limit(&mut tools);
        let kept: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(
            kept,
            [
                "web_search",
                "workspace_read",
                "memory_find",
                "browser",
                "CONNECTED_MCP_CALL",
                "schedule_create"
            ]
        );
        assert!(refusal("browser", &json!({ "action": "upload" })).is_some());
        assert!(refusal("browser", &json!({ "action": "snapshot" })).is_none());
        for name in [
            "workspace_bash",
            "workspace_job",
            "chrome",
            "sign_in",
            "local_files_read",
        ] {
            assert!(
                refusal(name, &json!({})).unwrap().contains("open Nod"),
                "{name}"
            );
        }
        assert!(refusal("web_search", &json!({})).is_none());
    }

    #[test]
    fn only_the_two_chat_apps_count_as_a_phone() {
        assert_eq!(provider_of("telegram"), Some("telegram"));
        assert_eq!(provider_of("whatsapp:0123"), Some("whatsapp"));
        assert_eq!(provider_of("desktop"), None);
        assert_eq!(provider_of(""), None);
        assert_eq!(label("telegram:42"), Some("Telegram"));
        assert_eq!(label("web"), None);
    }

    #[test]
    fn work_that_descends_from_a_phone_turn_stays_limited() {
        let store = Store::open_in_memory().unwrap();
        store
            .put(
                "turns",
                "phone",
                &json!({ "id": "phone", "channel": "telegram" }),
            )
            .unwrap();
        store
            .put("turns", "app", &json!({ "id": "app", "channel": "" }))
            .unwrap();
        store
            .put(
                "turns",
                "child",
                &json!({ "id": "child", "parentTurnId": "phone" }),
            )
            .unwrap();
        store
            .put(
                "turns",
                "grandchild",
                &json!({ "id": "grandchild", "parentTurnId": "child" }),
            )
            .unwrap();
        store
            .put(
                "turns",
                "app-child",
                &json!({ "id": "app-child", "parentTurnId": "app" }),
            )
            .unwrap();
        store
            .put(
                "tasks",
                "task-limited",
                &json!({ "id": "task-limited", "limited": true }),
            )
            .unwrap();
        store
            .put("tasks", "task-plain", &json!({ "id": "task-plain" }))
            .unwrap();
        store
            .put(
                "turns",
                "task-turn",
                &json!({ "id": "task-turn", "taskId": "task-limited" }),
            )
            .unwrap();
        store
            .put(
                "turns",
                "plain-task-turn",
                &json!({ "id": "plain-task-turn", "taskId": "task-plain" }),
            )
            .unwrap();
        store
            .put(
                "schedules",
                "schedule-limited",
                &json!({ "id": "schedule-limited", "limited": true }),
            )
            .unwrap();
        store
            .put(
                "schedules",
                "schedule-plain",
                &json!({ "id": "schedule-plain" }),
            )
            .unwrap();
        for turn in ["phone", "child", "grandchild", "task-turn"] {
            assert!(limited(&store, turn, None), "{turn}");
        }
        for turn in ["app", "app-child", "plain-task-turn", "missing"] {
            assert!(!limited(&store, turn, None), "{turn}");
        }
        assert!(limited(&store, "app", Some("schedule-limited")));
        assert!(!limited(&store, "app", Some("schedule-plain")));
    }
}
