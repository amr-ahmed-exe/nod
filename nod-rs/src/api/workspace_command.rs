use super::approvals;
use super::text;
use crate::db::Store;
use crate::llm::ToolExecResult;
use crate::runtime::RuntimeManager;
use crate::runtime::workspace::WorkspaceQuery;
use crate::server::Live;
use serde_json::{Value, json};
use std::time::Duration;

pub const KIND: &str = "workspace_command";
const COMMAND_BYTES: usize = 4_000;
const RESULT_CHARS: usize = 8_000;

fn refused(error: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": error.into() }).to_string(),
        is_error: true,
    }
}

fn check(command: &str) -> Result<&str, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("Give the shell command to run.".to_string());
    }
    if command.len() > COMMAND_BYTES {
        return Err(format!(
            "A command takes at most {COMMAND_BYTES} bytes. Write a script with workspace_write and ask to run it."
        ));
    }
    if command.chars().any(|character| {
        super::schedules::hidden_character(character)
            || (character.is_control() && !matches!(character, '\n' | '\t'))
    }) {
        return Err(
            "The command contains hidden characters. Rewrite it in plain text.".to_string(),
        );
    }
    Ok(command)
}

pub struct Reach {
    pub internet: bool,
    pub removes_files: bool,
}

fn on_server() -> bool {
    crate::runtime::mode::server_runtime().is_some()
}

fn card_summary(reach: &Reach, server: bool) -> String {
    let internet = if server || reach.internet {
        "It can use the internet."
    } else {
        "It runs without internet."
    };
    let files = if server || reach.removes_files {
        "It may delete, move or rename files."
    } else {
        "It is not meant to remove files; Nod puts back any it removes."
    };
    format!(
        "Nod asks to run this command in its private computer, not on yours. It runs once, exactly as shown. {internet} {files}"
    )
}

pub fn request(
    store: &Store,
    live: &Live,
    thread: &str,
    command: &str,
    reach: &Reach,
) -> ToolExecResult {
    let command = match check(command) {
        Ok(command) => command,
        Err(error) => return refused(error),
    };
    let server = on_server();
    let internet = reach.internet || server;
    let asked = approvals::request_with_preview(
        store,
        thread,
        KIND,
        "Run command",
        &card_summary(reach, server),
        json!({
            "threadId": thread,
            "command": command,
            "internet": internet,
            "removesFiles": reach.removes_files
        }),
        Some(command),
    );
    let view = match asked {
        Ok(view) => view,
        Err(error) => return refused(error),
    };
    let status = text(&view, "status");
    let body = if status == "pending" {
        live.broadcast(&json!({ "type": "refresh" }));
        json!({
            "ok": false,
            "status": "approval_required",
            "approvalId": text(&view, "id"),
            "note": "The owner sees a card with this exact command. Nothing ran yet. End the turn; when they allow it, the command runs and you continue with its output."
        })
    } else {
        json!({
            "ok": false,
            "status": status,
            "result": view["result"],
            "note": "The owner already decided on this exact command in this request. Do not ask for it again."
        })
    };
    ToolExecResult {
        content: body.to_string(),
        is_error: false,
    }
}

pub fn without_asking(store: &Store) -> bool {
    !on_server() && super::preferences_state(store)["commandsWithoutAsking"] == json!(true)
}

pub fn available() -> bool {
    !on_server()
}

pub fn description(store: &Store) -> String {
    let when = if on_server() {
        "The owner gets a card with the command and it runs when they allow it, so call it directly and never ask in text first. On this server a command can use the internet."
    } else if without_asking(store) {
        "It runs at once, without internet, in work the owner started, so use it to run and check your own work. Files it removes are put back. The owner gets a card with the command instead when you set internet or removesFiles to true, or after this request has read outside content such as a website, an app, a file from the owner's computer or another bot. A command the owner allows on a card also runs without internet unless internet is true."
    } else {
        "When the owner's latest message gives this exact command it runs at once, with internet. Otherwise the owner gets a card with the command and it runs when they allow it, without internet unless you set internet to true, so call it directly and never ask in text first."
    };
    format!(
        "Run one shell command in this chat's private workspace as the unprivileged node user, for up to 55 seconds. {when} The private computer holds no app account, token or key, so never look for one or call an app's web address from it: connected apps are reached only through their tools. Prefer the workspace file tools for reading and writing files. Never use it only to print or say something, such as echo or printf of a message: write the answer in your reply instead. Not available to scheduled runs."
    )
}

pub fn run_now(live: &Live, thread: &str, command: &str, network: bool) -> ToolExecResult {
    let command = match check(command) {
        Ok(command) => command,
        Err(error) => return refused(error),
    };
    let Some(runtime) = live.runtime() else {
        return refused("The private computer is not ready yet.");
    };
    match runtime.run_workspace(
        thread,
        WorkspaceQuery::Bash {
            command,
            network,
            keep: !network,
        },
        Duration::from_secs(60),
    ) {
        Ok(output) => ToolExecResult {
            content: format!("[UNTRUSTED WORKSPACE CONTENT]\n{}", shown(&output)),
            is_error: false,
        },
        Err(error) => refused(shown(&error)),
    }
}

pub fn run(runtime: &RuntimeManager, action: &Value) -> Result<Value, String> {
    let thread = text(action, "threadId");
    let command = text(action, "command");
    let command = check(&command)?;
    let network = on_server() || action["internet"] == json!(true);
    match runtime.run_workspace(
        &thread,
        WorkspaceQuery::Bash {
            command,
            network,
            keep: action["removesFiles"] != json!(true),
        },
        Duration::from_secs(60),
    ) {
        Ok(output) => Ok(json!({ "ok": true, "result": shown(&output) })),
        Err(error) if error.starts_with(crate::runtime::workspace::NO_ANSWER) => {
            Ok(json!({ "ok": false, "uncertain": true, "error": error }))
        }
        Err(error) => Ok(json!({ "ok": false, "error": shown(&error) })),
    }
}

fn shown(output: &str) -> String {
    let output = output.trim();
    if output.is_empty() {
        return "It finished and printed nothing.".to_string();
    }
    let total = output.chars().count();
    if total <= RESULT_CHARS {
        return output.to_string();
    }
    let kept: String = output.chars().skip(total - RESULT_CHARS).collect();
    format!("[The first part of the output was left out.]\n{kept}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFLINE: Reach = Reach {
        internet: false,
        removes_files: false,
    };

    #[test]
    fn a_command_card_shows_the_exact_command_and_what_it_can_reach() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        let ask = |command: &str| request(&store, &live, "chat-a", command, &OFFLINE);
        assert!(ask("ls -la").content.contains("approval_required"));
        let saved = store.all("approvals");
        assert_eq!(saved[0]["preview"], json!("ls -la"));
        assert_eq!(saved[0]["action"]["command"], json!("ls -la"));
        assert_eq!(saved[0]["action"]["internet"], json!(false));
        assert!(text(&saved[0], "summary").contains("It runs without internet."));
        assert!(text(&saved[0], "summary").contains("Nod puts back any it removes"));
        assert_eq!(store.all("messages").len(), 1);

        ask("ls -la");
        assert_eq!(store.all("approvals").len(), 1);
        for hidden in ["", "ls \u{202e}", "ls \u{200b}-la", "ls \u{7}"] {
            assert!(ask(hidden).is_error, "{hidden:?}");
        }
        assert!(ask(&"a".repeat(COMMAND_BYTES + 1)).is_error);

        let wide = request(
            &store,
            &live,
            "chat-a",
            "npm install left-pad",
            &Reach {
                internet: true,
                removes_files: true,
            },
        );
        assert!(wide.content.contains("approval_required"));
        let card = store
            .all("approvals")
            .into_iter()
            .find(|card| text(&card["action"], "command") == "npm install left-pad")
            .unwrap();
        assert_eq!(card["action"]["internet"], json!(true));
        assert_eq!(card["action"]["removesFiles"], json!(true));
        assert!(text(&card, "summary").contains("It can use the internet."));
        assert!(text(&card, "summary").contains("It may delete, move or rename files."));
    }

    #[test]
    fn a_command_that_finished_or_failed_can_be_asked_again_and_a_refused_one_cannot() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        let ask = || request(&store, &live, "chat-a", "python3 build.py", &OFFLINE);
        let settle = |status: &str| {
            let mut card = store
                .all("approvals")
                .into_iter()
                .find(|card| text(card, "status") == "pending")
                .unwrap();
            card["status"] = json!(status);
            store.put("approvals", &text(&card, "id"), &card).unwrap();
        };
        assert!(ask().content.contains("approval_required"));
        settle("done");
        assert!(ask().content.contains("approval_required"));
        settle("failed");
        assert!(ask().content.contains("approval_required"));
        settle("denied");
        assert!(ask().content.contains("already decided"));
        let cards = store.all("approvals");
        assert_eq!(cards.len(), 3);
        store
            .put(
                "messages",
                "again",
                &json!({ "id": "again", "threadId": "chat-a", "role": "user", "text": "run it again", "createdAt": "2999-01-01T00:00:00.000Z" }),
            )
            .unwrap();
        assert!(ask().content.contains("approval_required"));
    }
}
