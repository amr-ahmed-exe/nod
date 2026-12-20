use super::{Inbound, channel_text, clip, config, doc_text, main_thread, owner_lang, pointer_text};
use crate::api::chat;
use crate::api::locale::Lang;
use crate::api::owner_language;
use crate::db::Store;
use crate::server::Live;
use serde_json::{Value, json};
use std::sync::Arc;

const MOST_TASKS: usize = 10;
const TASK_TITLE_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Clear,
    Stop,
    Tasks,
    Help,
}

const COMMANDS: [(&str, Command, &str); 4] = [
    ("clear", Command::Clear, "phone.command_clear"),
    ("stop", Command::Stop, "phone.command_stop"),
    ("tasks", Command::Tasks, "phone.command_tasks"),
    ("help", Command::Help, "phone.command_help"),
];

pub(super) fn parse(inbound: &Inbound, handle: &str) -> Option<Command> {
    if inbound.forwarded || !inbound.attachments.is_empty() {
        return None;
    }
    let word = inbound.text.trim().strip_prefix('/')?;
    let (name, suffix) = match word.split_once('@') {
        Some((name, suffix)) => (name, Some(suffix)),
        None => (word, None),
    };
    if let Some(suffix) = suffix
        && !suffix.eq_ignore_ascii_case(handle.trim_start_matches('@'))
    {
        return None;
    }
    COMMANDS
        .iter()
        .find(|(known, _, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, command, _)| *command)
}

pub(super) fn telegram_menu(lang: Lang) -> Value {
    Value::Array(
        COMMANDS
            .iter()
            .map(|(name, _, key)| json!({ "command": name, "description": lang.say(key, &[]) }))
            .collect(),
    )
}

pub(super) fn register_menu(store: &Store) {
    let Some(doc) = config(store, "telegram") else {
        return;
    };
    let Ok(token) = crate::api::vault::decrypt_secret(&doc_text(&doc, "tokenEnc")) else {
        return;
    };
    if token.is_empty() {
        return;
    }
    for (lang, code) in [(Lang::English, None), (Lang::Arabic, Some("ar"))] {
        let mut payload = json!({ "commands": telegram_menu(lang) });
        if let Some(code) = code {
            payload["language_code"] = json!(code);
        }
        if let Err(error) = super::telegram_request(&token, "setMyCommands", &payload) {
            eprintln!("[Channels] Telegram did not accept the command list: {error}");
            return;
        }
    }
}

pub(super) fn register_in_background(store: &Arc<Store>) {
    #[cfg(not(test))]
    {
        let store = Arc::clone(store);
        std::thread::spawn(move || register_menu(&store));
    }
    #[cfg(test)]
    let _ = store;
}

pub(super) fn help(store: &Store) -> String {
    owner_lang(store).say("phone.help", &[])
}

pub(super) fn stop(store: &Arc<Store>, live: &Arc<Live>) -> String {
    let lang = owner_lang(store);
    let Some(thread) = main_thread(store) else {
        return lang.say("phone.nothing_running", &[]);
    };
    let dropped = super::turn::drop_waiting(store);
    let cancelled = chat::stop_work(store, live, &thread);
    if cancelled + dropped == 0 {
        lang.say("phone.nothing_running", &[])
    } else {
        lang.say("phone.stopped", &[])
    }
}

pub(super) fn tasks(store: &Store) -> String {
    let lang = main_thread(store).map_or_else(
        || owner_language::of_owner(store),
        |thread| owner_language::of_thread(store, &thread),
    );
    let mut open: Vec<Value> = store
        .all("tasks")
        .into_iter()
        .filter(|task| {
            pointer_text(task, "/owner").is_empty()
                || pointer_text(task, "/owner") == crate::api::OWNER
        })
        .filter(|task| {
            pointer_text(task, "/state") == "open" && pointer_text(task, "/archivedAt").is_empty()
        })
        .filter(|task| pointer_text(task, "/source") != "schedule")
        .collect();
    open.sort_by_key(|task| std::cmp::Reverse(pointer_text(task, "/updatedAt")));
    if open.is_empty() {
        return lang.say("phone.tasks_none", &[]);
    }
    let mut lines = vec![lang.say("phone.tasks_header", &[])];
    for task in open.iter().take(MOST_TASKS) {
        let title = channel_text(&pointer_text(task, "/title")).text;
        let title = if title.is_empty() {
            lang.say("phone.task_untitled", &[])
        } else {
            clip(&title, TASK_TITLE_CHARS)
        };
        lines.push(format!("\u{2022} {title}"));
    }
    if open.len() > MOST_TASKS {
        lines.push(lang.say(
            "phone.tasks_more",
            &[("count", &(open.len() - MOST_TASKS).to_string())],
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> Inbound {
        Inbound {
            text: text.to_string(),
            ..super::super::tests::queued_target()
        }
    }

    #[test]
    fn only_the_owners_own_plain_text_is_a_command() {
        let handle = "@synthetic_bot";
        assert_eq!(parse(&message("/stop"), handle), Some(Command::Stop));
        assert_eq!(parse(&message("  /CLEAR "), handle), Some(Command::Clear));
        assert_eq!(
            parse(&message("/tasks@Synthetic_Bot"), handle),
            Some(Command::Tasks)
        );
        assert_eq!(parse(&message("/help"), handle), Some(Command::Help));
        for other in ["/stop now", "/stop@other_bot", "stop", "/unknown", "/", ""] {
            assert_eq!(parse(&message(other), handle), None, "{other}");
        }
        let forwarded = Inbound {
            forwarded: true,
            ..message("/clear")
        };
        assert_eq!(parse(&forwarded, handle), None);
        let caption = Inbound {
            attachments: vec![json!({ "name": "a.png" })],
            ..message("/clear")
        };
        assert_eq!(parse(&caption, handle), None);
    }

    #[test]
    fn the_telegram_menu_lists_the_four_commands_in_both_languages() {
        for lang in [Lang::English, Lang::Arabic] {
            let menu = telegram_menu(lang);
            let names: Vec<&str> = menu
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry["command"].as_str().unwrap())
                .collect();
            assert_eq!(names, ["clear", "stop", "tasks", "help"]);
            for entry in menu.as_array().unwrap() {
                let description = entry["description"].as_str().unwrap();
                assert!((3..=256).contains(&description.chars().count()));
                assert!(!description.starts_with("phone."));
            }
        }
        assert_ne!(
            telegram_menu(Lang::English)[0]["description"],
            telegram_menu(Lang::Arabic)[0]["description"]
        );
    }
}
