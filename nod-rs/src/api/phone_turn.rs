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

pub(super) fn limit(tools: &mut Vec<ToolSpec>) {
    tools.retain(|tool| {
        !NOT_OFFERED.contains(&tool.name.as_str()) && !tool.name.starts_with("local_files_")
    });
}

pub(super) fn refuses_action(arguments: &Value) -> bool {
    arguments["action"] == "upload"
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
        assert!(refuses_action(&json!({ "action": "upload" })));
        assert!(!refuses_action(&json!({ "action": "snapshot" })));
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
}
