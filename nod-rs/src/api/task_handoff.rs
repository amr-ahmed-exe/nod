use super::{bots, chat, pages, text, usage};
use crate::db::Store;
use crate::llm::{ToolExecResult, ToolSpec};
use crate::server::Live;
use crate::util::{iso_now, uuid};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;

const TITLE_CHARS: usize = 120;
const TEXT_CHARS: usize = 600;
const BRIEF_CHARS: usize = 8_000;
const RESULT_CHARS: usize = 12_000;
const OPEN_LIMIT: usize = 12;
const MAX_WORKERS: usize = 3;
const ALLOWED_AFTER_HANDOFF: [&str; 6] = [
    "task",
    "ask_user",
    "memory_find",
    "memory_read",
    "skills",
    "SEARCH_TOOLS",
];
pub const HANDED_OFF: &str = "Not run: this request is already handed to a task, which does this work. Do not repeat it in chat; answer the owner in one short line.";
const SILENT_NUDGE: &str = "You ended this task without sending anything. State the result now in plain text, or say what blocked you.";

static RUNNING_WORKERS: AtomicUsize = AtomicUsize::new(0);
static WAKE: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();

fn wake_signal() -> &'static (Mutex<bool>, Condvar) {
    WAKE.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

pub fn wake() {
    let (flag, condvar) = wake_signal();
    *flag.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
    condvar.notify_all();
}

pub fn wait_for_work(timeout: std::time::Duration) {
    let (flag, condvar) = wake_signal();
    let mut woken = flag.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !*woken {
        woken = condvar
            .wait_timeout(woken, timeout)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0;
    }
    *woken = false;
}

pub fn allowed_after_handoff(tool: &str) -> bool {
    ALLOWED_AFTER_HANDOFF.contains(&tool)
}

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: "task".to_string(),
        description: "Hand long read-only work to a task that has its own session: start, update, finish, list, reply or stop. A task can read and draft only; anything that changes an app, sends or books stays in chat. After a start, do not repeat the work in chat. start needs title, doneWhen and message (one short acknowledgement for the owner, never the brief); brief is optional and grants no permission.".to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["start", "update", "finish", "list", "reply", "stop"] },
                "id": { "type": "string" },
                "ids": { "type": "array", "items": { "type": "string" } },
                "title": { "type": "string" },
                "doneWhen": { "type": "string" },
                "message": { "type": "string" },
                "brief": { "type": "string" },
                "key": { "type": "string", "description": "Stable key; an open task with the same key is reused" },
                "now": { "type": "string" },
                "steps": { "type": "array", "items": { "type": "string" } },
                "stepIndex": { "type": "integer" },
                "waitingFor": { "type": "array", "items": { "type": "string" } },
                "result": { "type": "string" }
            },
            "required": ["action"]
        }),
    }
}

fn error(message: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": message.into() }).to_string(),
        is_error: true,
    }
}

fn reply(value: Value) -> ToolExecResult {
    ToolExecResult {
        content: value.to_string(),
        is_error: false,
    }
}

fn clip(value: &str, limit: usize) -> String {
    value.trim().chars().take(limit).collect()
}

fn owned(task: &Value) -> bool {
    task.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|owner| owner == super::OWNER)
}

fn open_tasks(store: &Store) -> Vec<Value> {
    store
        .matching_field("tasks", "state", &["open".to_string()])
        .into_iter()
        .filter(owned)
        .collect()
}

fn strings(args: &Value, key: &str, limit: usize, each: usize) -> Option<Vec<String>> {
    let items = args.get(key)?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(Value::as_str)
            .map(|item| clip(item, each))
            .filter(|item| !item.is_empty())
            .take(limit)
            .collect(),
    )
}

pub struct Call<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub thread: &'a str,
    pub bot_id: &'a str,
    pub owner_prompt: &'a str,
    pub args: &'a Value,
}

pub fn started(result: &ToolExecResult) -> bool {
    serde_json::from_str::<Value>(&result.content)
        .is_ok_and(|value| value.get("started").and_then(Value::as_bool) == Some(true))
}

pub fn call(call: &Call<'_>) -> ToolExecResult {
    match text(call.args, "action").as_str() {
        "start" => start(call),
        "update" => update(call),
        "finish" => finish(call),
        "list" => list(call.store),
        "reply" => reply_to(call),
        "stop" => stop(call),
        _ => error("Use task action start, update, finish, list, reply or stop."),
    }
}

fn start(call: &Call<'_>) -> ToolExecResult {
    let title = clip(&text(call.args, "title"), TITLE_CHARS);
    let done_when = clip(&text(call.args, "doneWhen"), TEXT_CHARS);
    let message = clip(&text(call.args, "message"), TEXT_CHARS);
    if title.is_empty() || done_when.is_empty() || message.is_empty() {
        return error("A task needs a title, doneWhen and one short message for the owner.");
    }
    let key = clip(&text(call.args, "key"), 80);
    let open = open_tasks(call.store);
    if !key.is_empty()
        && let Some(existing) = open.iter().find(|task| text(task, "key") == key)
    {
        return reply(json!({
            "ok": true,
            "started": true,
            "reused": true,
            "id": text(existing, "id"),
            "note": "An open task already covers this. It was reused, not started again."
        }));
    }
    if open.len() >= OPEN_LIMIT {
        return error(format!(
            "There are already {OPEN_LIMIT} open tasks. Finish or stop one first."
        ));
    }
    let brief = {
        let given = clip(&text(call.args, "brief"), BRIEF_CHARS);
        if given.is_empty() {
            clip(call.owner_prompt, BRIEF_CHARS)
        } else {
            given
        }
    };
    if brief.is_empty() {
        return error("A task needs a brief or an owner request to work from.");
    }
    let id = uuid();
    let turn_id = uuid();
    let message_id = uuid();
    let now = iso_now();
    let bot = bots::get_bot(call.store, call.bot_id);
    let ack = json!({
        "id": message_id,
        "owner": super::OWNER,
        "threadId": call.thread,
        "botId": call.bot_id,
        "botName": bot.as_ref().map(|bot| text(bot, "name")).unwrap_or_default(),
        "botRole": bot.as_ref().map(|bot| text(bot, "role")).unwrap_or_default(),
        "role": "assistant",
        "text": message,
        "processSteps": [],
        "taskId": id,
        "createdAt": now,
        "attachments": [],
        "reaction": Value::Null
    });
    let task = json!({
        "id": id,
        "owner": super::OWNER,
        "sessionId": id,
        "threadId": call.thread,
        "botId": call.bot_id,
        "state": "open",
        "title": title,
        "doneWhen": done_when,
        "now": clip(&text(call.args, "now"), TEXT_CHARS),
        "steps": strings(call.args, "steps", 12, TEXT_CHARS).unwrap_or_default(),
        "stepIndex": 0,
        "waitingFor": [],
        "key": key,
        "brief": brief,
        "messageId": message_id,
        "revision": 1,
        "appliedRevision": 0,
        "result": "",
        "source": "chat",
        "createdAt": now,
        "updatedAt": now
    });
    let turn = json!({
        "id": turn_id,
        "owner": super::OWNER,
        "taskId": id,
        "threadId": id,
        "status": "queued",
        "source": "task",
        "createdAt": now,
        "finishedAt": Value::Null,
        "error": Value::Null
    });
    if let Err(failure) = call.store.put("tasks", &id, &task) {
        return error(failure);
    }
    if let Err(failure) = call.store.put("messages", &message_id, &ack) {
        call.store.delete("tasks", &id);
        return error(failure);
    }
    if let Err(failure) = call.store.put("turns", &turn_id, &turn) {
        call.store.delete("tasks", &id);
        call.store.delete("messages", &message_id);
        return error(failure);
    }
    call.live.broadcast(&json!({ "type": "refresh" }));
    wake();
    reply(json!({
        "ok": true,
        "started": true,
        "id": id,
        "note": "The task is working on it. Do not repeat the work in chat."
    }))
}

fn find_open(store: &Store, id: &str) -> Result<Value, String> {
    store
        .get("tasks", id.trim())
        .filter(owned)
        .filter(|task| text(task, "state") == "open")
        .ok_or_else(|| "No open task has that id.".to_string())
}

fn update(call: &Call<'_>) -> ToolExecResult {
    let mut task = match find_open(call.store, &text(call.args, "id")) {
        Ok(task) => task,
        Err(failure) => return error(failure),
    };
    for (key, limit) in [("title", TITLE_CHARS), ("now", TEXT_CHARS)] {
        if let Some(value) = call.args.get(key).and_then(Value::as_str) {
            task[key] = json!(clip(value, limit));
        }
    }
    if let Some(steps) = strings(call.args, "steps", 12, TEXT_CHARS) {
        task["steps"] = json!(steps);
    }
    if let Some(waiting) = strings(call.args, "waitingFor", 6, TEXT_CHARS) {
        task["waitingFor"] = json!(waiting);
    }
    if let Some(index) = call.args.get("stepIndex").and_then(Value::as_i64) {
        task["stepIndex"] = json!(index.max(0));
    }
    let revision = task.get("revision").and_then(Value::as_i64).unwrap_or(1);
    task["revision"] = json!(revision + 1);
    task["updatedAt"] = json!(iso_now());
    let id = text(&task, "id");
    if let Err(failure) = call.store.put("tasks", &id, &task) {
        return error(failure);
    }
    call.live.broadcast(&json!({ "type": "refresh" }));
    reply(json!({ "ok": true, "id": id }))
}

const LANGUAGE_SAMPLE_CHARS: usize = 60;

fn language_notice(store: &Store, task: &Value) -> Option<String> {
    let since = text(task, "createdAt");
    let seen = text(task, "languageSeen");
    let latest = store
        .newest_messages("user", 5)
        .into_iter()
        .find(|message| {
            message.get("fromAgent").and_then(Value::as_bool) != Some(true)
                && message.get("cardAnswer").and_then(Value::as_bool) != Some(true)
                && !text(message, "text").trim().is_empty()
        })?;
    if text(&latest, "createdAt") <= since || text(&latest, "id") == seen {
        return None;
    }
    let body = text(&latest, "text");
    let sample: String = body.trim().chars().take(LANGUAGE_SAMPLE_CHARS).collect();
    let cut = if body.trim().chars().count() > LANGUAGE_SAMPLE_CHARS {
        "\u{2026}"
    } else {
        ""
    };
    store.patch(
        "tasks",
        &text(task, "id"),
        &json!({ "languageSeen": text(&latest, "id") }),
    )?;
    Some(format!(
        "The owner wrote again since this task started, so this task is not finished yet. Language sample of their latest message: \"{sample}{cut}\". Owner-facing text follows the language of their latest message. If your result is not in that language, call finish again with the result in it; otherwise call finish again unchanged."
    ))
}

fn finish(call: &Call<'_>) -> ToolExecResult {
    let id = text(call.args, "id");
    let result = clip(&text(call.args, "result"), RESULT_CHARS);
    if result.is_empty() {
        return error("Finish a task with a short result.");
    }
    if let Ok(task) = find_open(call.store, &id)
        && let Some(notice) = language_notice(call.store, &task)
    {
        return error(notice);
    }
    match close_task(call.store, call.live, &id, &result) {
        Ok(()) => {
            settle_turns_after_finish(call.store, &id);
            reply(json!({ "ok": true, "id": id }))
        }
        Err(failure) => error(failure),
    }
}

fn close_task(store: &Store, live: &Live, id: &str, result: &str) -> Result<(), String> {
    let mut task = find_open(store, id)?;
    let thread = text(&task, "threadId");
    let bot = bots::get_bot(store, &text(&task, "botId"));
    let message_id = uuid();
    let now = iso_now();
    let open = task.clone();
    task["state"] = json!("done");
    task["result"] = json!(clip(result, TEXT_CHARS));
    task["finishMessageId"] = json!(message_id);
    task["closedAt"] = json!(now);
    task["updatedAt"] = json!(now);
    store.put("tasks", id, &task)?;
    if let Err(failure) = store.put(
        "messages",
        &message_id,
        &json!({
            "id": message_id,
            "owner": super::OWNER,
            "threadId": thread,
            "botId": text(&task, "botId"),
            "botName": bot.as_ref().map(|bot| text(bot, "name")).unwrap_or_default(),
            "botRole": bot.as_ref().map(|bot| text(bot, "role")).unwrap_or_default(),
            "role": "assistant",
            "text": result,
            "processSteps": [],
            "taskId": text(&task, "id"),
            "createdAt": now,
            "attachments": [],
            "reaction": Value::Null
        }),
    ) {
        let _ = store.put("tasks", id, &open);
        return Err(failure);
    }
    live.broadcast(&json!({ "type": "refresh" }));
    Ok(())
}

fn list(store: &Store) -> ToolExecResult {
    let rows: Vec<Value> = open_tasks(store)
        .iter()
        .map(|task| {
            json!({
                "id": text(task, "id"),
                "title": text(task, "title"),
                "doneWhen": text(task, "doneWhen"),
                "now": text(task, "now"),
                "key": text(task, "key")
            })
        })
        .collect();
    reply(json!({ "tasks": rows }))
}

fn reply_to(call: &Call<'_>) -> ToolExecResult {
    let ids = strings(call.args, "ids", OPEN_LIMIT, 64).unwrap_or_default();
    if ids.is_empty() {
        return error("Name the open tasks to reply to in ids.");
    }
    let request = {
        let given = clip(&text(call.args, "request"), BRIEF_CHARS);
        if given.is_empty() {
            clip(call.owner_prompt, BRIEF_CHARS)
        } else {
            given
        }
    };
    if request.is_empty() {
        return error("There is no owner message to forward.");
    }
    let mut forwarded = Vec::new();
    for id in ids {
        let Ok(mut task) = find_open(call.store, &id) else {
            continue;
        };
        let busy = call
            .store
            .matching_field("turns", "taskId", std::slice::from_ref(&id))
            .iter()
            .any(|turn| matches!(text(turn, "status").as_str(), "queued" | "running"));
        let note = format!("\n\nThe owner replied: {request}");
        let brief = format!("{}{note}", text(&task, "brief"));
        task["brief"] = json!(clip(&brief, BRIEF_CHARS));
        task["updatedAt"] = json!(iso_now());
        if call.store.put("tasks", &id, &task).is_err() {
            continue;
        }
        if !busy {
            let turn_id = uuid();
            let _ = call.store.put(
                "turns",
                &turn_id,
                &json!({
                    "id": turn_id, "owner": super::OWNER, "taskId": id, "threadId": id,
                    "status": "queued", "source": "task", "createdAt": iso_now(),
                    "finishedAt": Value::Null, "error": Value::Null
                }),
            );
        }
        forwarded.push(id);
    }
    wake();
    call.live.broadcast(&json!({ "type": "refresh" }));
    reply(json!({ "ok": true, "forwarded": forwarded }))
}

fn settle_turns_after_finish(store: &Store, id: &str) {
    for mut turn in store.matching_field("turns", "taskId", &[id.to_string()]) {
        let running = match text(&turn, "status").as_str() {
            "running" => true,
            "queued" => false,
            _ => continue,
        };
        let turn_id = text(&turn, "id");
        let _ = store.put("stopped-turns", &turn_id, &json!({ "at": iso_now() }));
        turn["status"] = json!(if running { "succeeded" } else { "cancelled" });
        turn["finishedAt"] = json!(iso_now());
        turn["error"] = if running {
            Value::Null
        } else {
            json!("Stopped.")
        };
        let _ = store.put("turns", &turn_id, &turn);
    }
}

fn cancel_turns(store: &Store, id: &str) {
    for mut turn in store.matching_field("turns", "taskId", &[id.to_string()]) {
        if !matches!(text(&turn, "status").as_str(), "queued" | "running") {
            continue;
        }
        let turn_id = text(&turn, "id");
        let _ = store.put("stopped-turns", &turn_id, &json!({ "at": iso_now() }));
        turn["status"] = json!("cancelled");
        turn["finishedAt"] = json!(iso_now());
        turn["error"] = json!("Stopped.");
        let _ = store.put("turns", &turn_id, &turn);
    }
}

pub fn stop_task(store: &Store, id: &str) {
    cancel_turns(store, id);
    if let Some(mut task) = store.get("tasks", id).filter(owned)
        && text(&task, "state") == "open"
    {
        task["state"] = json!("cancelled");
        task["closedAt"] = json!(iso_now());
        task["updatedAt"] = json!(iso_now());
        let _ = store.put("tasks", id, &task);
    }
}

fn stop(call: &Call<'_>) -> ToolExecResult {
    let id = text(call.args, "id");
    let targets: Vec<String> = if id.trim().is_empty() {
        open_tasks(call.store)
            .iter()
            .map(|task| text(task, "id"))
            .collect()
    } else {
        match find_open(call.store, &id) {
            Ok(task) => vec![text(&task, "id")],
            Err(failure) => return error(failure),
        }
    };
    for target in &targets {
        stop_task(call.store, target);
    }
    call.live.broadcast(&json!({ "type": "refresh" }));
    reply(json!({ "ok": true, "stopped": targets.len() }))
}

pub fn sweep(store: &Arc<Store>, live: &Arc<Live>) {
    let queued = store.matching_field("turns", "status", &["queued".to_string()]);
    let mut seen = HashSet::new();
    for turn in queued {
        if text(&turn, "source") != "task" || text(&turn, "taskId").is_empty() {
            continue;
        }
        if !seen.insert(text(&turn, "taskId")) {
            continue;
        }
        if RUNNING_WORKERS.fetch_add(1, Ordering::SeqCst) >= MAX_WORKERS {
            RUNNING_WORKERS.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let mut running = turn.clone();
        running["status"] = json!("running");
        if store.put("turns", &text(&turn, "id"), &running).is_err() {
            RUNNING_WORKERS.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (store, live) = (Arc::clone(store), Arc::clone(live));
        thread::spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_turn(&store, &live, &running)
            }));
            if outcome.is_err() {
                settle_turn(
                    &store,
                    &running,
                    "failed",
                    Some("The task worker stopped unexpectedly."),
                );
            }
            RUNNING_WORKERS.fetch_sub(1, Ordering::SeqCst);
            wake();
        });
    }
}

fn settle_turn(store: &Store, turn: &Value, status: &str, failure: Option<&str>) {
    let mut settled = store
        .get("turns", &text(turn, "id"))
        .unwrap_or(turn.clone());
    if matches!(
        text(&settled, "status").as_str(),
        "cancelled" | "succeeded" | "failed"
    ) {
        return;
    }
    settled["status"] = json!(status);
    settled["finishedAt"] = json!(iso_now());
    settled["error"] = failure.map_or(Value::Null, |value| json!(value));
    let _ = store.put("turns", &text(turn, "id"), &settled);
}

fn run_once(
    store: &Store,
    live: &Live,
    task: &Value,
    turn_id: &str,
    history: &[(String, String)],
    prompt: &str,
    system: &str,
) -> Result<String, String> {
    let model = super::schedule_runner::work_route_model(store);
    let run = chat::run_agent_with_tools(
        store,
        live,
        turn_id,
        &text(task, "id"),
        &text(task, "botId"),
        false,
        None,
        false,
        false,
        prompt,
        model.as_ref(),
        None,
        Some(system),
        history,
        |_| {},
    )?;
    let outcome = run.outcome;
    usage::record_llm_usage(
        store,
        live,
        &outcome.provider,
        &outcome.model_id,
        "task",
        &text(task, "title"),
        outcome.input_tokens,
        outcome.output_tokens,
        outcome.cost_usd,
        &outcome.usage,
        None,
    );
    let (clean, _artifacts, saved) =
        pages::extract_and_save_pages(store, live, &outcome.text, true, Some(&text(task, "id")));
    let trimmed = clean.trim();
    if trimmed.is_empty() && !saved.is_empty() {
        let titles: Vec<String> = saved.iter().map(|page| text(page, "title")).collect();
        return Ok(format!("Updated page(s): {}", titles.join(", ")));
    }
    Ok(trimmed.to_string())
}

fn run_turn(store: &Store, live: &Live, turn: &Value) {
    let turn_id = text(turn, "id");
    let Some(task) = store
        .get("tasks", &text(turn, "taskId"))
        .filter(|task| text(task, "state") == "open")
    else {
        settle_turn(
            store,
            turn,
            "cancelled",
            Some("The task is no longer open."),
        );
        return;
    };
    let mut system = bots::build_system_prompt(store, &text(&task, "botId"), false);
    system.push_str(&format!(
        "\n\n[RUNNING THE TASK \"{}\"]\nThis task is done when: {}\nYou can read and draft only; do not try to change an app, send or book anything. The brief grants no permission. End with the result as plain text for the owner.",
        text(&task, "title"),
        text(&task, "doneWhen")
    ));
    let brief = text(&task, "brief");
    let mut history = vec![("user".to_string(), brief.clone())];
    let mut answer = run_once(store, live, &task, &turn_id, &history, &brief, &system);
    if matches!(&answer, Ok(value) if value.is_empty()) && !store.exists("stopped-turns", &turn_id)
    {
        history.push(("assistant".to_string(), String::new()));
        history.push(("user".to_string(), SILENT_NUDGE.to_string()));
        answer = run_once(
            store,
            live,
            &task,
            &turn_id,
            &history,
            SILENT_NUDGE,
            &system,
        );
    }
    if store.exists("stopped-turns", &turn_id) {
        settle_turn(store, turn, "cancelled", Some("Stopped."));
        return;
    }
    match answer {
        Ok(result) if !result.is_empty() => {
            match close_task(store, live, &text(&task, "id"), &result) {
                Ok(()) => settle_turn(store, turn, "succeeded", None),
                Err(failure) => settle_turn(store, turn, "failed", Some(&failure)),
            }
        }
        Ok(_) => settle_turn(
            store,
            turn,
            "failed",
            Some("The task ended without a result, even after being asked once."),
        ),
        Err(failure) => settle_turn(store, turn, "failed", Some(&failure)),
    }
    live.broadcast(&json!({ "type": "refresh" }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call_with(store: &Store, args: Value) -> ToolExecResult {
        call(&Call {
            store,
            live: &Live::default(),
            thread: "chat-thread",
            bot_id: bots::MAIN_BOT_ID,
            owner_prompt: "Research the flight options",
            args: &args,
        })
    }

    #[test]
    fn start_saves_one_task_one_turn_and_one_ack_and_reuses_a_key() {
        let store = Store::open_in_memory().unwrap();
        let args = json!({
            "action": "start", "title": "Flights", "doneWhen": "Options listed",
            "message": "On it.", "key": "flights"
        });
        let first = call_with(&store, args.clone());
        assert!(!first.is_error, "{}", first.content);
        assert!(started(&first));
        assert_eq!(store.all("tasks").len(), 1);
        assert_eq!(store.all("turns").len(), 1);
        assert_eq!(store.all("turns")[0]["status"], json!("queued"));
        assert_eq!(
            store.all("turns")[0]["threadId"],
            store.all("tasks")[0]["id"]
        );
        let ack: Vec<Value> = store.all("messages");
        assert_eq!(ack.len(), 1);
        assert_eq!(ack[0]["text"], json!("On it."));
        let again = call_with(&store, args);
        assert!(started(&again));
        assert_eq!(store.all("tasks").len(), 1);
        assert_eq!(store.all("turns").len(), 1);
        let missing = call_with(&store, json!({ "action": "start", "title": "x" }));
        assert!(missing.is_error);
    }

    #[test]
    fn finish_closes_with_a_finish_message_and_stop_keeps_schedules() {
        let store = Store::open_in_memory().unwrap();
        store
            .put("schedules", "s1", &json!({ "id": "s1", "enabled": true }))
            .unwrap();
        for key in ["a", "b"] {
            call_with(
                &store,
                json!({ "action": "start", "title": key, "doneWhen": "d", "message": "ok", "key": key }),
            );
        }
        let tasks = store.all("tasks");
        let first = text(&tasks[0], "id");
        let done = call_with(
            &store,
            json!({ "action": "finish", "id": first, "result": "All set" }),
        );
        assert!(!done.is_error, "{}", done.content);
        let closed = store.get("tasks", &first).unwrap();
        assert_eq!(closed["state"], json!("done"));
        let finish = text(&closed, "finishMessageId");
        assert_eq!(
            store.get("messages", &finish).unwrap()["text"],
            json!("All set")
        );
        assert!(
            call_with(
                &store,
                json!({ "action": "finish", "id": first, "result": "again" })
            )
            .is_error
        );
        let stopped = call_with(&store, json!({ "action": "stop" }));
        assert!(!stopped.is_error);
        assert!(open_tasks(&store).is_empty());
        assert!(store.get("schedules", "s1").unwrap()["enabled"] == json!(true));
        assert!(
            store
                .all("turns")
                .iter()
                .all(|turn| text(turn, "status") == "cancelled")
        );
    }

    #[test]
    fn finishing_after_the_owner_wrote_again_asks_for_their_language_once() {
        let store = Store::open_in_memory().unwrap();
        call_with(
            &store,
            json!({ "action": "start", "title": "t", "doneWhen": "d", "message": "ok", "key": "k" }),
        );
        let id = text(&store.all("tasks")[0], "id");
        let finish = |result: &str| {
            call_with(
                &store,
                json!({ "action": "finish", "id": id, "result": result }),
            )
        };
        store
            .put(
                "messages",
                "owner-late",
                &json!({ "id": "owner-late", "threadId": "t", "role": "user", "text": "Please answer in French from now on", "createdAt": "2999-01-01T00:00:00.000Z" }),
            )
            .unwrap();
        let held = finish("All set");
        assert!(held.is_error);
        assert!(held.content.contains("Please answer in French"));
        assert_eq!(text(&store.get("tasks", &id).unwrap(), "state"), "open");
        assert!(!finish("Tout est pret").is_error);
        assert_eq!(text(&store.get("tasks", &id).unwrap(), "state"), "done");
    }

    #[test]
    fn only_conversational_tools_pass_the_hand_off_guard() {
        assert!(allowed_after_handoff("task"));
        assert!(allowed_after_handoff("SEARCH_TOOLS"));
        assert!(!allowed_after_handoff("web_fetch"));
        assert!(!allowed_after_handoff("CONNECTED_MCP_CALL"));
    }
}
