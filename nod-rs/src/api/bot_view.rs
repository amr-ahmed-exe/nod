use super::{bots, chat, text};
use crate::db::Store;
use serde_json::{Value, json};
use std::collections::HashMap;

const QUESTION_CHARS: usize = 400;
const LINE_CHARS: usize = 200;
const RECENT_MESSAGES: i64 = 12;
const RECENT_TURNS: i64 = 20;

fn one_line(value: &str, limit: usize) -> String {
    let flat = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > limit {
        let cut: String = flat.chars().take(limit.saturating_sub(1)).collect();
        format!("{cut}...")
    } else {
        flat
    }
}

pub fn thread_bot_map(store: &Store) -> HashMap<String, String> {
    bots::list_all_bots(store)
        .iter()
        .filter(|bot| text(bot, "role") != "main")
        .filter_map(|bot| {
            let thread = text(bot, "threadId");
            (!thread.is_empty()).then(|| (thread, text(bot, "id")))
        })
        .collect()
}

pub fn effective_model(store: &Store, bot: &Value) -> Value {
    bot.get("model")
        .filter(|model| model.is_object())
        .cloned()
        .or_else(|| {
            super::resolved_models(store)
                .get("selection")
                .cloned()
                .filter(|selection| selection.is_object())
        })
        .unwrap_or(Value::Null)
}

fn visible_after(message: &Value, cleared: &str) -> bool {
    let hidden = message
        .get("hiddenAt")
        .is_some_and(|value| !value.is_null());
    !hidden && (cleared.is_empty() || text(message, "createdAt").as_str() >= cleared)
}

fn same_session(newer: &Value, turn: &Value) -> bool {
    let (newer, turn) = (text(newer, "sessionId"), text(turn, "sessionId"));
    newer.is_empty() || turn.is_empty() || newer == turn
}

fn current_turn(turns: &[Value]) -> Option<&Value> {
    let open_question = turns.iter().enumerate().find(|(index, turn)| {
        text(turn, "status") == "waiting"
            && !turns[..*index]
                .iter()
                .any(|newer| same_session(newer, turn))
    });
    open_question
        .map(|(_, turn)| turn)
        .or_else(|| turns.iter().find(|turn| text(turn, "status") == "running"))
        .or_else(|| turns.first())
}

fn status_and_question(store: &Store, thread: &str) -> (&'static str, Value) {
    let turns = store.newest_in_thread("turns", thread, RECENT_TURNS);
    let Some(turn) = current_turn(&turns) else {
        return ("idle", Value::Null);
    };
    match text(turn, "status").as_str() {
        "queued" | "running" => ("working", Value::Null),
        "failed" => ("failed", Value::Null),
        "waiting" => {
            let question = store
                .newest_by_field("messages", "turnId", &text(turn, "id"), RECENT_MESSAGES)
                .into_iter()
                .find(|message| {
                    text(message, "role") == "assistant"
                        && visible_after(message, "")
                        && !text(message, "text").trim().is_empty()
                })
                .map(|message| json!(one_line(&text(&message, "text"), QUESTION_CHARS)))
                .unwrap_or(Value::Null);
            ("needs_you", question)
        }
        _ => ("idle", Value::Null),
    }
}

pub struct Work {
    tasks: HashMap<String, Vec<Value>>,
    schedules: HashMap<String, Vec<Value>>,
}

impl Work {
    pub fn load(store: &Store) -> Self {
        let by_thread = thread_bot_map(store);
        let threads: Vec<String> = by_thread.keys().cloned().collect();
        let bot_ids: Vec<String> = by_thread.values().cloned().collect();
        let mut tasks: HashMap<String, Vec<Value>> = HashMap::new();
        for task in store.matching_field("tasks", "threadId", &threads) {
            if text(&task, "state") != "open" {
                continue;
            }
            if let Some(bot) = by_thread.get(&text(&task, "threadId")) {
                tasks.entry(bot.clone()).or_default().push(json!({
                    "id": text(&task, "id"),
                    "title": text(&task, "title"),
                }));
            }
        }
        let mut schedules: HashMap<String, Vec<Value>> = HashMap::new();
        for schedule in store.matching_field("schedules", "botId", &bot_ids) {
            let bot = text(&schedule, "botId");
            let enabled = schedule
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if bot.is_empty() || !enabled {
                continue;
            }
            schedules.entry(bot).or_default().push(json!({
                "id": text(&schedule, "id"),
                "title": text(&schedule, "title"),
                "nextRun": schedule.get("nextRun").cloned().unwrap_or(Value::Null),
            }));
        }
        Self { tasks, schedules }
    }

    pub fn for_bot(&self, bot_id: &str) -> Value {
        let tasks = self.tasks.get(bot_id).cloned().unwrap_or_default();
        let schedules = self.schedules.get(bot_id).cloned().unwrap_or_default();
        let next = schedules
            .iter()
            .filter_map(|item| item.get("nextRun").and_then(Value::as_str))
            .min()
            .map(|value| json!(value))
            .unwrap_or(Value::Null);
        json!({ "openTasks": tasks, "schedules": schedules, "nextRun": next })
    }
}

pub fn summary(store: &Store, bot: &Value, work: &Work) -> Value {
    let id = text(bot, "id");
    let thread = text(bot, "threadId");
    let cleared = if thread.is_empty() {
        String::new()
    } else {
        text(&chat::thread_meta(store, &thread), "chatClearedAt")
    };
    let recent: Vec<Value> = if thread.is_empty() {
        Vec::new()
    } else {
        store
            .newest_in_thread("messages", &thread, RECENT_MESSAGES)
            .into_iter()
            .filter(|message| {
                visible_after(message, &cleared)
                    && message.get("quiet").and_then(Value::as_bool) != Some(true)
            })
            .collect()
    };
    let (status, question) = if thread.is_empty() {
        ("idle", Value::Null)
    } else {
        status_and_question(store, &thread)
    };
    let last_message = recent
        .iter()
        .find(|message| !text(message, "text").trim().is_empty())
        .map(|message| {
            json!({
                "from": if text(message, "role") == "user" { "owner" } else { "bot" },
                "text": one_line(&text(message, "text"), LINE_CHARS),
                "at": text(message, "createdAt"),
            })
        })
        .unwrap_or(Value::Null);
    let latest_reply = recent
        .iter()
        .find(|message| text(message, "role") == "assistant")
        .map(|message| json!({ "id": text(message, "id"), "at": text(message, "createdAt") }))
        .unwrap_or(Value::Null);
    let job = {
        let job = text(bot, "job");
        if job.is_empty() {
            text(bot, "description")
        } else {
            job
        }
    };
    json!({
        "id": id,
        "name": text(bot, "name"),
        "handle": text(bot, "handle"),
        "job": job,
        "instructions": text(bot, "instructions"),
        "avatar": text(bot, "avatar"),
        "accent": text(bot, "accent"),
        "model": effective_model(store, bot),
        "memoryMode": bots::memory_mode(bot),
        "apps": bot.get("apps").cloned().unwrap_or_else(|| json!([])),
        "skills": bot.get("skills").cloned().unwrap_or_else(|| json!([])),
        "revision": bot.get("revision").cloned().unwrap_or(json!(1)),
        "createdAt": text(bot, "createdAt"),
        "status": status,
        "question": if status == "needs_you" { question } else { Value::Null },
        "lastMessage": last_message,
        "latestReply": latest_reply,
        "work": work.for_bot(&id),
    })
}

pub fn summaries(store: &Store) -> Vec<Value> {
    let work = Work::load(store);
    let mut rows: Vec<Value> = bots::list_all_bots(store)
        .iter()
        .filter(|bot| text(bot, "role") != "main")
        .map(|bot| summary(store, bot, &work))
        .collect();
    rows.sort_by(|a, b| {
        let key = |row: &Value| {
            row.pointer("/lastMessage/at")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| text(row, "createdAt"))
        };
        key(b)
            .cmp(&key(a))
            .then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(store: &Store, id: &str, session: &str, status: &str, at: &str) {
        store
            .put(
                "turns",
                id,
                &json!({ "id": id, "threadId": "bot-thread", "sessionId": session, "status": status, "createdAt": at }),
            )
            .unwrap();
    }

    #[test]
    fn an_open_question_outranks_newer_work_until_its_own_session_moves_on() {
        let store = Store::open_in_memory().unwrap();
        turn(&store, "asked", "chat", "waiting", "2026-01-01T00:00:01Z");
        store
            .put(
                "messages",
                "question",
                &json!({ "id": "question", "threadId": "bot-thread", "turnId": "asked", "role": "assistant", "text": "Which  day?", "createdAt": "2026-01-01T00:00:02Z" }),
            )
            .unwrap();
        turn(&store, "task", "task", "running", "2026-01-01T00:00:03Z");
        turn(&store, "done", "other", "succeeded", "2026-01-01T00:00:04Z");
        assert_eq!(
            status_and_question(&store, "bot-thread"),
            ("needs_you", json!("Which day?"))
        );
        turn(
            &store,
            "answered",
            "chat",
            "succeeded",
            "2026-01-01T00:00:05Z",
        );
        assert_eq!(
            status_and_question(&store, "bot-thread"),
            ("working", Value::Null)
        );
        turn(&store, "task", "task", "succeeded", "2026-01-01T00:00:03Z");
        assert_eq!(
            status_and_question(&store, "bot-thread"),
            ("idle", Value::Null)
        );
    }
}
