use super::schedule_runner::{CAP_CAUSE, RUN_CAP_MINUTES};
use super::{bots, chat, delegation, pages, text, usage};
use crate::db::Store;
use crate::llm::{Pause, ToolExecResult, ToolSpec};
use crate::server::Live;
use crate::util::{iso_now, parse_iso, sha256_hex, uuid};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;

pub(super) const TITLE_CHARS: usize = 120;
pub(super) const TEXT_CHARS: usize = 600;
pub(super) const BRIEF_CHARS: usize = 8_000;
const BRIEF_GAP: &str = "\n[Part of this brief was left out to make room for newer replies.]\n";
const RESULT_CHARS: usize = 12_000;
pub(super) const OPEN_LIMIT: usize = 12;
const MAX_WORKERS: usize = 3;
const ALLOWED_AFTER_HANDOFF: [&str; 6] = [
    "task",
    "ask_user",
    "memory_find",
    "memory_read",
    "skills",
    "SEARCH_TOOLS",
];
pub const WAITING_ON_BROWSER: &str = "This task is waiting on an open browser handoff. Point the owner to the Browser panel or Open browser on the task card instead of sending a task reply.";
pub const HANDED_OFF: &str = "Not run: this request is already handed to a task, which does this work. Do not repeat it in chat; answer the owner in one short line.";
const PLANNED_CHECK: &str =
    "This task's planned check is due. Check what changed, then update or finish the task.";
const RETRY_WINDOW_HOURS: i64 = 24;
const REQUEST_IDS: usize = 24;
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
        description: "Hand long read-only work to a task with its own session: start, update, finish, list, reply or stop. A task can read and draft only; anything that changes an app, sends or books stays in chat, and after a start you do not repeat the work in chat. start needs title, doneWhen and message (one short acknowledgement for the owner, never the brief); brief is optional. To give bots work the owner asked for, add botId, or assignments for several: each reports here, then you sum up all results. nextCheck (an ISO time with offset) wakes the task once. reply with retry true reopens the task whose result is the latest message, only when the owner asked to try again. stop with botId stops every open task of that bot. None of it grants permission.".to_string(),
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
                "waitingFor": { "type": "array", "items": { "type": "object", "properties": { "who": { "type": "string" }, "via": { "type": "string" } }, "required": ["who", "via"] } },
                "nextCheck": { "type": "string", "description": "ISO time with offset for one planned check; an empty string clears it" },
                "request": { "type": "string" },
                "retry": { "type": "boolean" },
                "botId": { "type": "string", "description": "A bot id, name or handle, for start or stop" },
                "assignments": {
                    "type": "array",
                    "maxItems": super::mentions::MAX_BOTS,
                    "items": {
                        "type": "object",
                        "properties": { "botId": { "type": "string" }, "title": { "type": "string" }, "doneWhen": { "type": "string" }, "brief": { "type": "string" } },
                        "required": ["botId", "title", "doneWhen"]
                    }
                },
                "result": { "type": "string" }
            },
            "required": ["action"]
        }),
    }
}

pub fn session_spec() -> ToolSpec {
    ToolSpec {
        name: "task".to_string(),
        description: "Update or finish this task. update records steps, the current line, waitingFor ({who, via}) and nextCheck (an ISO time with offset for one planned check; an empty string clears it). finish closes the task with its short result. Neither grants permission.".to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["update", "finish"] },
                "title": { "type": "string" },
                "now": { "type": "string" },
                "steps": { "type": "array", "items": { "type": "string" } },
                "stepIndex": { "type": "integer" },
                "waitingFor": { "type": "array", "items": { "type": "object", "properties": { "who": { "type": "string" }, "via": { "type": "string" } }, "required": ["who", "via"] } },
                "nextCheck": { "type": "string" },
                "result": { "type": "string" }
            },
            "required": ["action"]
        }),
    }
}

pub fn is_task_session(store: &Store, thread: &str) -> bool {
    store.get("tasks", thread).is_some_and(|task| {
        owned(&task) && text(&task, "state") == "open" && text(&task, "sessionId") == thread
    })
}

pub fn call_in_session(call: &Call<'_>) -> ToolExecResult {
    let action = text(call.args, "action");
    if !matches!(action.as_str(), "update" | "finish") {
        return error("A task session can only update or finish its own task.");
    }
    let mut args = call.args.clone();
    args["id"] = json!(call.thread);
    self::call(&Call {
        args: &args,
        ..*call
    })
}

pub(super) fn error(message: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": message.into() }).to_string(),
        is_error: true,
    }
}

pub(super) fn reply(value: Value) -> ToolExecResult {
    ToolExecResult {
        content: value.to_string(),
        is_error: false,
    }
}

pub(super) fn clip(value: &str, limit: usize) -> String {
    value.trim().chars().take(limit).collect()
}

fn with_note(brief: &str, note: &str) -> String {
    let note = clip(note, BRIEF_CHARS / 2);
    let room = BRIEF_CHARS.saturating_sub(note.chars().count() + BRIEF_GAP.chars().count() + 2);
    let total = brief.chars().count();
    if total <= room {
        return format!("{brief}\n\n{note}");
    }
    let head: String = brief.chars().take(room / 2).collect();
    let tail: String = brief.chars().skip(total - room / 2).collect();
    format!("{head}{BRIEF_GAP}{tail}\n\n{note}")
}

pub(super) fn owned(task: &Value) -> bool {
    task.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|owner| owner == super::OWNER)
}

pub(super) fn open_tasks(store: &Store) -> Vec<Value> {
    store
        .matching_field("tasks", "state", &["open".to_string()])
        .into_iter()
        .filter(owned)
        .collect()
}

fn waits(args: &Value) -> Option<Vec<Value>> {
    let items = args.get("waitingFor")?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(|item| {
                let who = clip(&text(item, "who"), 120);
                let via = clip(&text(item, "via"), 120);
                (!who.is_empty() && !via.is_empty()).then(|| json!({ "who": who, "via": via }))
            })
            .take(6)
            .collect(),
    )
}

fn check_time(args: &Value) -> Result<Option<Value>, String> {
    let Some(raw) = args.get("nextCheck").and_then(Value::as_str) else {
        return Ok(None);
    };
    if raw.trim().is_empty() {
        return Ok(Some(Value::Null));
    }
    parse_iso(raw.trim())
        .map(|at| Some(json!(crate::util::iso(at))))
        .ok_or_else(|| {
            "nextCheck must be an ISO time with an offset, such as 2026-01-02T09:00:00Z."
                .to_string()
        })
}

fn handoff_open(store: &Store, task: &Value) -> bool {
    let flagged = ["browserHandoff", "handoff"]
        .iter()
        .any(|key| task.get(*key).and_then(Value::as_bool) == Some(true));
    let turn = text(task, "turnId");
    flagged
        || (!turn.is_empty()
            && store
                .get("browser_handoffs", &turn)
                .is_some_and(|doc| text(&doc, "status") == "pending"))
}

pub(super) fn latest_owner_message(store: &Store, thread: &str) -> Option<String> {
    store
        .newest_in_thread("messages", thread, 12)
        .into_iter()
        .find(|message| {
            text(message, "role") == "user"
                && message.get("fromAgent").and_then(Value::as_bool) != Some(true)
                && message.get("cardAnswer").and_then(Value::as_bool) != Some(true)
                && message.get("hiddenAt").is_none_or(Value::is_null)
        })
        .map(|message| text(&message, "id"))
}

fn remember_request(task: &mut Value, ids: &[String]) {
    let mut kept: Vec<String> = task
        .get("requestMessageIds")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for id in ids.iter().filter(|id| !id.is_empty()) {
        if !kept.contains(id) {
            kept.push(id.clone());
        }
    }
    let excess = kept.len().saturating_sub(REQUEST_IDS);
    task["requestMessageIds"] = json!(kept.split_off(excess));
}

fn has_active_turn(store: &Store, task_id: &str) -> bool {
    store
        .matching_field("turns", "taskId", &[task_id.to_string()])
        .iter()
        .any(|turn| matches!(text(turn, "status").as_str(), "queued" | "running"))
}

fn last_turn_failed(store: &Store, task_id: &str) -> bool {
    store
        .newest_by_field("turns", "taskId", task_id, 1)
        .first()
        .is_some_and(|turn| text(turn, "status") == "failed")
}

pub(super) fn parts(task: &Value) -> Vec<String> {
    task.get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

pub(super) fn awaits_parts(store: &Store, task: &Value) -> bool {
    !parts(task).is_empty()
        && store
            .newest_by_field("turns", "taskId", &text(task, "id"), 1)
            .is_empty()
}

fn settled(store: &Store, id: &str) -> bool {
    store.get("tasks", id).is_none_or(|task| {
        text(&task, "state") != "open"
            || (!has_active_turn(store, id)
                && store
                    .newest_by_field("turns", "taskId", id, 1)
                    .first()
                    .is_some_and(|turn| {
                        matches!(text(turn, "status").as_str(), "failed" | "cancelled")
                    }))
    })
}

pub(super) fn derived_id(seed: &str) -> String {
    let digest = sha256_hex(seed.as_bytes());
    format!(
        "{}-{}-{}-{}-{}",
        &digest[0..8],
        &digest[8..12],
        &digest[12..16],
        &digest[16..20],
        &digest[20..32]
    )
}

pub(super) fn release_joined(store: &Store) {
    for task in open_tasks(store) {
        if !awaits_parts(store, &task) || !parts(&task).iter().all(|part| settled(store, part)) {
            continue;
        }
        let id = text(&task, "id");
        if let Err(error) = queue_turn(store, &id, false, &derived_id(&format!("task-joined:{id}")))
        {
            eprintln!("Could not queue the summary of task {id}: {error}");
        }
    }
}

fn stop_overdue(store: &Store, now: chrono::DateTime<chrono::Utc>) -> bool {
    let cap = chrono::Duration::minutes(RUN_CAP_MINUTES);
    let mut stopped = false;
    for turn in store.matching_field("turns", "status", &["running".to_string()]) {
        if text(&turn, "source") != "task"
            || parse_iso(&text(&turn, "startedAt")).is_none_or(|started| now - started <= cap)
        {
            continue;
        }
        let Some(task) = store
            .get("tasks", &text(&turn, "taskId"))
            .filter(|task| delegation::is_delegated(task) || !parts(task).is_empty())
        else {
            continue;
        };
        let _ = store.put(
            "stopped-turns",
            &text(&turn, "id"),
            &json!({ "at": iso_now() }),
        );
        fail_turn(store, &task, &turn, CAP_CAUSE);
        stopped = true;
    }
    stopped
}

pub fn hidden_from_background(store: &Store, except_task: Option<&str>) -> HashSet<String> {
    let mut hidden = HashSet::new();
    for task in open_tasks(store) {
        let id = text(&task, "id");
        if except_task == Some(id.as_str()) || !has_active_turn(store, &id) {
            continue;
        }
        let request = task
            .get("requestMessageIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string);
        hidden.extend(request);
        hidden.insert(text(&task, "messageId"));
    }
    hidden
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

#[derive(Clone, Copy)]
pub struct Call<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub thread: &'a str,
    pub turn_id: &'a str,
    pub bot_id: &'a str,
    pub owner_prompt: &'a str,
    pub limited: bool,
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
    if !text(call.args, "botId").trim().is_empty()
        || call
            .args
            .get("assignments")
            .is_some_and(|value| !value.is_null())
    {
        return delegation::start(call, &title, &done_when, &message);
    }
    let key = clip(&text(call.args, "key"), 80);
    let open = open_tasks(call.store);
    if !key.is_empty()
        && let Some(existing) = open.iter().find(|task| text(task, "key") == key)
    {
        let id = text(existing, "id");
        let resumed = last_turn_failed(call.store, &id);
        if resumed {
            if let Err(failure) = queue_turn(call.store, &id, false, &uuid()) {
                return error(format!(
                    "The open task could not be started again: {failure}"
                ));
            }
            wake();
            call.live.broadcast(&json!({ "type": "refresh" }));
        }
        return reply(json!({
            "ok": true,
            "started": true,
            "reused": true,
            "id": id,
            "note": if resumed {
                "An open task already covers this. Its last turn had failed, so it is running again now."
            } else {
                "An open task already covers this. It was reused, not started again."
            }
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
    let next_check = match check_time(call.args) {
        Ok(value) => value.unwrap_or(Value::Null),
        Err(failure) => return error(failure),
    };
    let id = uuid();
    let turn_id = uuid();
    let message_id = uuid();
    let now = iso_now();
    let source = latest_owner_message(call.store, call.thread).unwrap_or_default();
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
        "waitingFor": waits(call.args).unwrap_or_default(),
        "nextCheck": next_check,
        "key": key,
        "brief": brief,
        "messageId": message_id,
        "sourceMessageId": source,
        "requestMessageIds": [source],
        "revision": 1,
        "appliedRevision": 0,
        "result": "",
        "source": "chat",
        "createdAt": now,
        "updatedAt": now
    });
    let mut task = task;
    if call.limited {
        task["limited"] = json!(true);
    }
    let mut turn = json!({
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
    super::turn_state::hand_over_reads(call.store, call.thread, call.turn_id, &id, Some(&mut turn));
    if let Err(failure) = super::phone_turn::create_turn(
        call.store,
        turn,
        super::phone_turn::Origin::Work {
            limited: call.limited,
        },
    ) {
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

pub struct SessionWork<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub done_when: &'a str,
    pub brief: &'a str,
}

pub fn start_session(store: &Store, live: &Live, work: &SessionWork<'_>) -> Result<(), String> {
    let now = iso_now();
    let id = work.id;
    store.put(
        "tasks",
        id,
        &json!({
            "id": id,
            "owner": super::OWNER,
            "sessionId": id,
            "threadId": id,
            "botId": bots::MAIN_BOT_ID,
            "state": "open",
            "title": clip(work.title, TITLE_CHARS),
            "doneWhen": clip(work.done_when, TEXT_CHARS),
            "now": "",
            "steps": [],
            "stepIndex": 0,
            "waitingFor": [],
            "nextCheck": Value::Null,
            "key": "",
            "brief": clip(work.brief, BRIEF_CHARS),
            "revision": 1,
            "appliedRevision": 0,
            "result": "",
            "source": "chat",
            "createdAt": now,
            "updatedAt": now
        }),
    )?;
    if let Err(failure) = queue_turn(store, id, false, &uuid()) {
        store.delete("tasks", id);
        return Err(failure);
    }
    live.broadcast(&json!({ "type": "refresh" }));
    wake();
    Ok(())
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
    let before = task.clone();
    for (key, limit) in [("title", TITLE_CHARS), ("now", TEXT_CHARS)] {
        if let Some(value) = call.args.get(key).and_then(Value::as_str) {
            task[key] = json!(clip(value, limit));
        }
    }
    if let Some(steps) = strings(call.args, "steps", 12, TEXT_CHARS) {
        task["steps"] = json!(steps);
    }
    if let Some(waiting) = waits(call.args) {
        task["waitingFor"] = json!(waiting);
    }
    match check_time(call.args) {
        Ok(Some(value))
            if !value.is_null()
                && (task.get("coordinatorId").is_some() || !parts(&task).is_empty()) =>
        {
            return error("Work shared between bots cannot plan a later check.");
        }
        Ok(Some(value)) => task["nextCheck"] = value,
        Ok(None) => {}
        Err(failure) => return error(failure),
    }
    if let Some(index) = call.args.get("stepIndex").and_then(Value::as_i64) {
        task["stepIndex"] = json!(index.max(0));
    }
    let revision = task.get("revision").and_then(Value::as_i64).unwrap_or(1);
    task["revision"] = json!(revision + 1);
    task["updatedAt"] = json!(iso_now());
    let id = text(&task, "id");
    if let Err(failure) = call.store.save_changes("tasks", &id, &before, &task) {
        return error(failure);
    }
    call.live.broadcast(&json!({ "type": "refresh" }));
    reply(json!({ "ok": true, "id": id }))
}

const LANGUAGE_SAMPLE_CHARS: usize = 60;

fn language_notice(store: &Store, task: &Value) -> Option<String> {
    let since = text(task, "createdAt");
    let seen = text(task, "languageSeen");
    let recent = store.newest_messages("user", 5).ok()?;
    let latest = recent.into_iter().find(|message| {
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
    store
        .patch(
            "tasks",
            &text(task, "id"),
            &json!({ "languageSeen": text(&latest, "id") }),
        )
        .ok()??;
    Some(format!(
        "The owner wrote again since this task started, so this task is not finished yet. Language sample of their latest message: \"{sample}{cut}\". Owner-facing text follows the language of their latest message. If your result is not in that language, call finish again with the result in it; otherwise call finish again unchanged."
    ))
}

const PENDING_REPLY: &str = "pendingReply";

fn take_pending_reply(store: &Store, id: &str) -> Option<String> {
    let mut request = None;
    store
        .transition_doc_tx("tasks", id, |task| {
            let pending = text(task, PENDING_REPLY);
            if pending.is_empty() {
                return Ok(None);
            }
            request = Some(pending);
            let mut next = task.clone();
            next[PENDING_REPLY] = Value::Null;
            Ok(Some(next))
        })
        .ok()?;
    request
}

fn finish(call: &Call<'_>) -> ToolExecResult {
    let id = text(call.args, "id");
    let result = clip(&text(call.args, "result"), RESULT_CHARS);
    if result.is_empty() {
        return error("Finish a task with a short result.");
    }
    if let Some(request) = take_pending_reply(call.store, &id) {
        return error(format!(
            "The owner replied while this task was running, so it is not finished yet: \"{request}\". Take the reply into account, then call finish again."
        ));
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
    let message_id = uuid();
    let main_result = delegation::is_delegated(&task).then(uuid);
    let now = iso_now();
    let open = task.clone();
    task["state"] = json!("done");
    task["nextCheck"] = Value::Null;
    task["result"] = json!(clip(result, TEXT_CHARS));
    task["finishMessageId"] = json!(message_id);
    if let Some(copy) = &main_result {
        task["mainResultId"] = json!(copy);
    }
    task["closedAt"] = json!(now);
    task["updatedAt"] = json!(now);
    store.save_changes("tasks", id, &open, &task)?;
    if let Err(failure) = write_task_message(
        store,
        &task,
        &message_id,
        main_result.as_deref(),
        result,
        &now,
    ) {
        let _ = store.save_changes("tasks", id, &task, &open);
        return Err(failure);
    }
    super::channels::queue_proactive(store, &message_id, result);
    live.broadcast(&json!({ "type": "refresh" }));
    Ok(())
}

fn write_task_message(
    store: &Store,
    task: &Value,
    message_id: &str,
    main_copy: Option<&str>,
    body: &str,
    now: &str,
) -> Result<(), String> {
    let bot = bots::get_bot(store, &text(task, "botId"));
    let mut message = json!({
        "id": message_id,
        "owner": super::OWNER,
        "threadId": text(task, "threadId"),
        "botId": text(task, "botId"),
        "botName": bot.as_ref().map(|bot| text(bot, "name")).unwrap_or_default(),
        "botRole": bot.as_ref().map(|bot| text(bot, "role")).unwrap_or_default(),
        "role": "assistant",
        "text": body,
        "processSteps": [],
        "taskId": text(task, "id"),
        "createdAt": now,
        "attachments": [],
        "reaction": Value::Null
    });
    let Some(copy) = main_copy else {
        if !parts(task).is_empty() {
            super::turn_state::carry_reads(store, &text(task, "id"), &text(task, "threadId"));
        }
        return store.put("messages", message_id, &message);
    };
    message["quiet"] = json!(true);
    store.put("messages", message_id, &message)?;
    delegation::mirror(store, task, copy, body, now).inspect_err(|_| {
        store.delete("messages", message_id);
    })
}

pub(super) fn post_task_message(store: &Store, task: &Value, body: &str) {
    let id = uuid();
    let body = clip(body, RESULT_CHARS);
    let copy = delegation::is_delegated(task).then(uuid);
    if write_task_message(store, task, &id, copy.as_deref(), &body, &iso_now()).is_ok() {
        super::channels::queue_proactive(store, &id, &body);
    }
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
                "key": text(task, "key"),
                "status": if has_active_turn(store, &text(task, "id")) {
                    "working"
                } else if last_turn_failed(store, &text(task, "id")) {
                    "failed"
                } else {
                    "waiting"
                }
            })
        })
        .collect();
    reply(json!({ "tasks": rows }))
}

const MAX_PLANNED_WAKES: u64 = 20;

fn queue_turn(store: &Store, id: &str, planned: bool, turn_id: &str) -> Result<bool, String> {
    store.put_once(
        "turns",
        turn_id,
        &json!({
            "id": turn_id, "owner": super::OWNER, "taskId": id, "threadId": id,
            "status": "queued", "source": "task", "planned": planned,
            "createdAt": iso_now(), "finishedAt": Value::Null, "error": Value::Null
        }),
    )
}

fn reopen(call: &Call<'_>, id: &str, request: &str) -> Result<(Value, Value), String> {
    let task = call
        .store
        .get("tasks", id.trim())
        .filter(owned)
        .ok_or_else(|| "No task has that id.".to_string())?;
    let closed_recently = parse_iso(&text(&task, "closedAt"))
        .is_some_and(|at| crate::util::now() - at <= chrono::Duration::hours(RETRY_WINDOW_HOURS));
    let latest_result = call
        .store
        .newest_in_thread("messages", call.thread, 12)
        .into_iter()
        .filter(|message| {
            text(message, "role") == "assistant"
                && message.get("hiddenAt").is_none_or(Value::is_null)
        })
        .map(|message| text(&message, "id"))
        .next();
    let finish = text(&task, "finishMessageId");
    if text(&task, "state") != "done"
        || text(&task, "source") != "chat"
        || text(&task, "sessionId") != text(&task, "id")
        || !closed_recently
        || finish.is_empty()
        || latest_result.as_deref() != Some(finish.as_str())
        || super::schedules::is_affirmative_reply(request)
    {
        return Err("That task is closed. A retry reopens only the task whose result is the latest message, started by the owner within a day. To continue another task, ask the owner to reply to one of its messages.".to_string());
    }
    let mut reopened = task.clone();
    reopened["state"] = json!("open");
    reopened["closedAt"] = Value::Null;
    reopened["nextCheck"] = Value::Null;
    reopened["updatedAt"] = json!(iso_now());
    reopened["revision"] = json!(
        reopened
            .get("revision")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            + 1
    );
    Ok((task, reopened))
}

fn reply_to(call: &Call<'_>) -> ToolExecResult {
    let ids = strings(call.args, "ids", OPEN_LIMIT, 64).unwrap_or_default();
    if ids.is_empty() {
        return error("Name the open tasks to reply to in ids.");
    }
    let retry = call.args.get("retry").and_then(Value::as_bool) == Some(true);
    if retry && ids.len() != 1 {
        return error("A retry must name one task.");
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
    if ids.iter().any(|id| {
        call.store
            .get("tasks", id)
            .is_some_and(|task| text(&task, "state") == "open" && handoff_open(call.store, &task))
    }) {
        return error(WAITING_ON_BROWSER);
    }
    let owner_message = latest_owner_message(call.store, call.thread).unwrap_or_default();
    let mut forwarded = Vec::new();
    for id in ids {
        let (before, mut task) = if retry {
            match reopen(call, &id, &request) {
                Ok(found) => found,
                Err(failure) => return error(failure),
            }
        } else {
            match find_open(call.store, &id) {
                Ok(task) => (task.clone(), task),
                Err(_) => continue,
            }
        };
        let busy = has_active_turn(call.store, &id);
        let note = if retry {
            format!("The owner asked to try this again: {request}")
        } else {
            format!("The owner replied: {request}")
        };
        task["brief"] = json!(with_note(&text(&task, "brief"), &note));
        task["updatedAt"] = json!(iso_now());
        if call.limited {
            task["limited"] = json!(true);
        }
        if busy {
            let earlier = text(&task, PENDING_REPLY);
            task[PENDING_REPLY] = json!(format!("{earlier}\n{request}").trim());
        }
        remember_request(&mut task, std::slice::from_ref(&owner_message));
        if call
            .store
            .save_changes("tasks", &id, &before, &task)
            .is_err()
        {
            continue;
        }
        super::turn_state::hand_over_reads(call.store, call.thread, call.turn_id, &id, None);
        if !busy
            && !awaits_parts(call.store, &task)
            && let Err(error) = queue_turn(call.store, &id, false, &uuid())
        {
            eprintln!("Could not queue a turn for task {id}: {error}");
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
    stop_for(store, id, "nod_stopped");
}

pub(super) fn stop_for(store: &Store, id: &str, reason: &str) {
    cancel_turns(store, id);
    if let Some(mut task) = store.get("tasks", id).filter(owned)
        && text(&task, "state") == "open"
    {
        let before = task.clone();
        task["state"] = json!("cancelled");
        task["cancelReason"] = json!(reason);
        task["nextCheck"] = Value::Null;
        task["closedAt"] = json!(iso_now());
        task["updatedAt"] = json!(iso_now());
        let _ = store.save_changes("tasks", id, &before, &task);
        stop_parts(store, &before, reason);
    }
    wake();
}

pub(super) fn stop_parts(store: &Store, task: &Value, reason: &str) {
    for part in parts(task) {
        stop_for(store, &part, reason);
    }
}

fn from_chat(task: &Value, thread: &str) -> bool {
    let source = text(task, "source");
    (text(task, "threadId") == thread || text(task, "mainThreadId") == thread)
        && source != "schedule"
        && source != "event"
        && text(task, "activityKey").is_empty()
}

pub(super) fn stop_chat(store: &Store, live: &Live, thread: &str) {
    let mut targets = open_tasks(store);
    targets.retain(|task| from_chat(task, thread));
    targets.sort_by_key(|task| parts(task).is_empty());
    for task in targets {
        let id = text(&task, "id");
        chat::stop_work(store, live, &id);
        stop_for(store, &id, "owner_stopped");
    }
}

fn stop_bot(call: &Call<'_>, who: &str) -> ToolExecResult {
    if !text(call.args, "id").trim().is_empty() {
        return error("Stop a task by its id or a bot's tasks by botId, not both.");
    }
    if call.bot_id != bots::MAIN_BOT_ID {
        return error("Only the main chat can stop a bot's tasks by botId.");
    }
    let Some(bot) = delegation::bot_named(call.store, who) else {
        return error(format!(
            "No bot has the id, name or handle {}.",
            clip(who, 80)
        ));
    };
    let stopped = delegation::stop_bot(call.store, call.live, &text(&bot, "id"));
    reply(json!({ "ok": true, "stopped": stopped }))
}

fn stop(call: &Call<'_>) -> ToolExecResult {
    let who = text(call.args, "botId");
    if !who.trim().is_empty() {
        return stop_bot(call, &who);
    }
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

fn resume_due(store: &Store, now: chrono::DateTime<chrono::Utc>) -> bool {
    let mut woke = false;
    for task in open_tasks(store) {
        let Some(check) = task
            .get("nextCheck")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        if parse_iso(&check).is_none_or(|at| at > now) || has_active_turn(store, &text(&task, "id"))
        {
            continue;
        }
        let id = text(&task, "id");
        let turn_id = derived_id(&format!("task-check:{id}:{check}"));
        let wakes = task
            .get("plannedWakes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let capped = wakes >= MAX_PLANNED_WAKES;
        let check_in = match store
            .try_matching_field("turns", "taskId", std::slice::from_ref(&id))
            .and_then(|turns| usage::task_check_in(store, &turns, 0.0, 0.0))
        {
            Ok(check_in) => check_in,
            Err(error) => {
                eprintln!("Could not read what task {id} spent, so its check waits: {error}");
                continue;
            }
        };
        let stopped = if capped {
            Some(
                super::owner_language::of_task(store, &task)
                    .say("task.capped", &[("count", &MAX_PLANNED_WAKES.to_string())]),
            )
        } else {
            check_in
        };
        let queued = stopped.is_none()
            && queue_turn(store, &id, true, &turn_id).unwrap_or_else(|error| {
                eprintln!("Could not queue the planned check of task {id}: {error}");
                false
            });
        let cleared = store
            .transition_doc_tx("tasks", &id, |current| {
                if text(current, "nextCheck") != check {
                    return Ok(None);
                }
                let mut next = current.clone();
                next["nextCheck"] = Value::Null;
                next["plannedWakes"] = json!(wakes + 1);
                next["updatedAt"] = json!(iso_now());
                Ok(Some(next))
            })
            .is_ok();
        if let Some(reason) = stopped.filter(|_| cleared) {
            post_task_message(
                store,
                &task,
                &format!("\u{201c}{}\u{201d} {reason}", text(&task, "title")),
            );
            woke = true;
        }
        woke |= queued && cleared;
    }
    woke
}

pub fn sweep(store: &Arc<Store>, live: &Arc<Live>) {
    let resumed = resume_due(store, crate::util::now());
    if stop_overdue(store, crate::util::now()) || resumed {
        live.broadcast(&json!({ "type": "refresh" }));
    }
    release_joined(store);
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
        running["startedAt"] = json!(iso_now());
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

fn fail_turn(store: &Store, task: &Value, turn: &Value, failure: &str) {
    settle_turn(store, turn, "failed", Some(failure));
    let lang = super::owner_language::of_task(store, task);
    let reason = lang.localize(&super::schedules::redact_failure(failure));
    let body = lang.say(
        "task.failed",
        &[("title", &text(task, "title")), ("reason", reason.trim())],
    );
    post_task_message(store, task, &body);
}

fn pause_at_check_in(store: &Store, task: &Value, turn: &Value, reason: &str) {
    let cleared = store.transition_doc_tx("tasks", &text(task, "id"), |current| {
        let mut next = current.clone();
        next["nextCheck"] = Value::Null;
        Ok(Some(next))
    });
    if let Err((_, error)) = cleared {
        eprintln!("Could not clear the next check of a paused task: {error}");
    }
    let body = format!("\u{201c}{}\u{201d} {reason}", text(task, "title"));
    post_task_message(store, task, &body);
    settle_turn(store, turn, "succeeded", None);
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

enum Halt {
    Failed(String),
    Paused { pause: Pause, partial: String },
}

fn run_once(
    store: &Store,
    live: &Live,
    task: &Value,
    turn_id: &str,
    history: &[(String, String)],
    prompt: &str,
    system: &str,
) -> Result<String, Halt> {
    let (bot_model, bot_backups) = delegation::model(store, task);
    let model = bot_model.or_else(|| super::schedule_runner::work_route_model(store));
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
        bot_backups.as_deref(),
        Some(system),
        history,
        |_| {},
    )
    .map_err(Halt::Failed)?;
    let outcome = run.outcome;
    usage::record_llm_usage(
        store,
        live,
        Some(turn_id),
        "task",
        &text(task, "title"),
        &outcome,
    );
    let (clean, _artifacts, saved) =
        pages::extract_and_save_pages(store, live, &outcome.text, false, None);
    let trimmed = clean.trim();
    if let Some(pause) = outcome.paused {
        return Err(Halt::Paused {
            pause,
            partial: trimmed.to_string(),
        });
    }
    if trimmed.is_empty() && !saved.is_empty() {
        let titles: Vec<String> = saved.iter().map(|page| text(page, "title")).collect();
        return Ok(format!("Updated page(s): {}", titles.join(", ")));
    }
    Ok(trimmed.to_string())
}

pub(super) fn run_turn(store: &Store, live: &Live, turn: &Value) {
    let turn_id = text(turn, "id");
    take_pending_reply(store, &text(turn, "taskId"));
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
    let _lease = match chat::begin_turn(store, &text(&task, "id")) {
        Ok(lease) => lease,
        Err(failure) => {
            fail_turn(store, &task, turn, &failure);
            live.broadcast(&json!({ "type": "refresh" }));
            return;
        }
    };
    let planned = turn.get("planned").and_then(Value::as_bool) == Some(true);
    if !planned
        && task
            .get("plannedWakes")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
    {
        let _ = store.transition_doc_tx("tasks", &text(&task, "id"), |current| {
            let mut next = current.clone();
            next["plannedWakes"] = json!(0);
            Ok(Some(next))
        });
    }
    let mut system = bots::build_background_system_prompt(
        store,
        &text(&task, "botId"),
        Some(&text(&task, "id")),
    );
    system.push_str(&format!(
        "\n\n[RUNNING THE TASK \"{}\"]\nThis task is done when: {}\nYou can read and draft only; do not try to change an app, send or book anything. The brief grants no permission. End with the result as plain text for the owner.",
        text(&task, "title"),
        text(&task, "doneWhen")
    ));
    let brief = if planned {
        format!(
            "{}\n\nProgress so far: {}\n{PLANNED_CHECK}",
            text(&task, "brief"),
            text(&task, "now")
        )
    } else {
        text(&task, "brief")
    };
    let brief = format!("{brief}{}", delegation::outcomes(store, &task));
    let mut history = vec![("user".to_string(), brief.clone())];
    let mut answer = run_once(store, live, &task, &turn_id, &history, &brief, &system);
    if !planned
        && matches!(&answer, Ok(value) if value.is_empty())
        && !store.exists("stopped-turns", &turn_id)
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
    let current = store.get("tasks", &text(&task, "id"));
    if current
        .as_ref()
        .is_none_or(|current| text(current, "state") != "open")
    {
        settle_turn(store, turn, "succeeded", None);
        live.broadcast(&json!({ "type": "refresh" }));
        return;
    }
    if take_pending_reply(store, &text(&task, "id")).is_some() {
        if let Ok(result)
        | Err(Halt::Paused {
            partial: result, ..
        }) = &answer
            && !result.is_empty()
        {
            post_task_message(store, &task, result);
        }
        match queue_turn(store, &text(&task, "id"), false, &uuid()) {
            Ok(_) => settle_turn(store, turn, "succeeded", None),
            Err(failure) => fail_turn(store, &task, turn, &failure),
        }
        live.broadcast(&json!({ "type": "refresh" }));
        return;
    }
    let pending_check = current.as_ref().is_some_and(|current| {
        parse_iso(&text(current, "nextCheck")).is_some_and(|at| at > crate::util::now())
    });
    match answer {
        Ok(result) if pending_check => {
            if !result.is_empty() {
                post_task_message(store, &task, &result);
            }
            settle_turn(store, turn, "succeeded", None);
        }
        Ok(result) if planned && result.is_empty() => {
            post_task_message(
                store,
                &task,
                &super::owner_language::of_task(store, &task)
                    .say("task.no_result", &[("title", &text(&task, "title"))]),
            );
            settle_turn(store, turn, "succeeded", None);
        }
        Ok(result) if !result.is_empty() => {
            match close_task(store, live, &text(&task, "id"), &result) {
                Ok(()) => settle_turn(store, turn, "succeeded", None),
                Err(failure) => fail_turn(store, &task, turn, &failure),
            }
        }
        Ok(_) => fail_turn(
            store,
            &task,
            turn,
            "The task ended without a result, even after being asked once.",
        ),
        Err(Halt::Failed(failure)) => fail_turn(store, &task, turn, &failure),
        Err(Halt::Paused { pause, partial }) => {
            if !partial.is_empty() {
                post_task_message(store, &task, &partial);
            }
            if pause.check_in {
                pause_at_check_in(store, &task, turn, &pause.reason);
            } else {
                fail_turn(store, &task, turn, &pause.reason);
            }
        }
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
            turn_id: "chat-turn",
            bot_id: bots::MAIN_BOT_ID,
            owner_prompt: "Research the flight options",
            limited: false,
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
        let again = call_with(&store, args.clone());
        assert!(started(&again));
        assert_eq!(store.all("tasks").len(), 1);
        assert_eq!(store.all("turns").len(), 1);

        let turn = store.all("turns")[0].clone();
        settle_turn(&store, &turn, "failed", Some("The model is overloaded."));
        let listed = call_with(&store, json!({ "action": "list" }));
        assert!(listed.content.contains("\"status\":\"failed\""));
        assert!(started(&call_with(&store, args)));
        let queued = store.matching_field("turns", "status", &["queued".to_string()]);
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0]["taskId"], store.all("tasks")[0]["id"]);
        let missing = call_with(&store, json!({ "action": "start", "title": "x" }));
        assert!(missing.is_error);
    }

    #[test]
    fn a_long_brief_keeps_its_start_and_the_newest_reply() {
        let brief = format!("Find flights. {}", "detail ".repeat(BRIEF_CHARS));
        let first = with_note(&brief, "The owner replied: only mornings");
        let second = with_note(&first, "The owner replied: window seat");
        assert!(second.chars().count() <= BRIEF_CHARS);
        assert!(second.starts_with("Find flights."));
        assert!(second.contains("only mornings"));
        assert!(second.ends_with("The owner replied: window seat"));
        assert!(second.contains(BRIEF_GAP));
        assert_eq!(with_note("Short.", "More."), "Short.\n\nMore.");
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
    fn the_stop_control_ends_the_chats_tasks_and_leaves_other_chats_and_schedules() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = crate::runtime::RuntimeManager::new(live.clone());
        crate::api::seed(&store);
        let main = text(&bots::main_bot(&store).unwrap(), "threadId");
        let bot = "11111111-1111-4111-8111-111111111111";
        store
            .put(
                "bots",
                bot,
                &json!({ "id": bot, "name": "Scout", "role": "secondary", "threadId": "bot-thread" }),
            )
            .unwrap();
        for (id, extra) in [
            (
                "lead",
                json!({ "threadId": main, "source": "chat", "parts": ["part"] }),
            ),
            (
                "part",
                json!({ "threadId": "bot-thread", "mainThreadId": main, "source": "chat" }),
            ),
            (
                "asked-there",
                json!({ "threadId": "bot-thread", "source": "chat" }),
            ),
            ("planned", json!({ "threadId": main, "source": "schedule" })),
            (
                "room-task",
                json!({ "threadId": "room-thread", "source": "chat" }),
            ),
        ] {
            let mut task = json!({ "id": id, "state": "open", "title": id });
            crate::db::merge(&mut task, &extra);
            store.put("tasks", id, &task).unwrap();
        }
        for (turn, thread, task) in [
            ("reply", main.as_str(), ""),
            ("part-turn", "part", "part"),
            ("there-turn", "asked-there", "asked-there"),
            ("planned-turn", "planned", "planned"),
        ] {
            store
                .put(
                    "turns",
                    turn,
                    &json!({ "id": turn, "threadId": thread, "taskId": task, "status": "running" }),
                )
                .unwrap();
        }
        let stop = |body: Value| {
            let reply = crate::api::dispatch(&crate::api::Ctx {
                method: "POST",
                path: "/api/thread/stop",
                query: &std::collections::HashMap::new(),
                body,
                body_bytes: &[],
                content_type: "application/json",
                store: &store,
                live: &live,
                runtime: &runtime,
                owner: crate::api::OWNER,
            });
            assert_eq!(reply.status, 200, "{:?}", reply.body);
        };
        let state = |id: &str| text(&store.get("tasks", id).unwrap(), "state");

        stop(json!({}));
        release_joined(&store);
        for id in ["lead", "part"] {
            assert_eq!(state(id), "cancelled", "{id}");
            assert_eq!(
                store.get("tasks", id).unwrap()["cancelReason"],
                json!("owner_stopped")
            );
        }
        for id in ["asked-there", "planned", "room-task"] {
            assert_eq!(state(id), "open", "{id}");
        }
        assert!(store.exists("stopped-turns", "reply"));
        assert!(store.exists("stopped-turns", "part-turn"));
        assert!(!store.exists("stopped-turns", "there-turn"));
        assert!(!store.exists("stopped-turns", "planned-turn"));
        assert_eq!(store.all("turns").len(), 4);

        stop(json!({ "botId": bot }));
        assert_eq!(state("asked-there"), "cancelled");
        assert!(store.exists("stopped-turns", "there-turn"));
        assert_eq!(state("planned"), "open");
        assert_eq!(state("room-task"), "open");
    }

    fn settle_all(store: &Store) {
        for mut turn in store.all("turns") {
            turn["status"] = json!("succeeded");
            store.put("turns", &text(&turn, "id"), &turn).unwrap();
        }
    }

    fn owner_says(store: &Store, id: &str, body: &str, at: &str) {
        store
            .put(
                "messages",
                id,
                &json!({ "id": id, "threadId": "chat-thread", "role": "user", "text": body, "createdAt": at }),
            )
            .unwrap();
    }

    #[test]
    fn a_planned_check_wakes_an_idle_task_once_and_never_while_it_is_working() {
        let store = Store::open_in_memory().unwrap();
        call_with(
            &store,
            json!({ "action": "start", "title": "Watch", "doneWhen": "d", "message": "ok", "key": "w" }),
        );
        let id = text(&store.all("tasks")[0], "id");
        let bad = call_with(
            &store,
            json!({ "action": "update", "id": id, "nextCheck": "tomorrow morning" }),
        );
        assert!(
            bad.is_error && bad.content.contains("ISO time"),
            "{}",
            bad.content
        );
        let due = "2020-01-01T00:00:00.000Z";
        let set = call_with(
            &store,
            json!({ "action": "update", "id": id, "nextCheck": due, "waitingFor": [{ "who": "Sam", "via": "email" }] }),
        );
        assert!(!set.is_error, "{}", set.content);
        let task = store.get("tasks", &id).unwrap();
        assert_eq!(
            task["waitingFor"],
            json!([{ "who": "Sam", "via": "email" }])
        );
        let now = crate::util::now();
        assert!(!resume_due(&store, now));
        assert_eq!(store.all("turns").len(), 1);
        settle_all(&store);
        assert!(resume_due(&store, now));
        let turns = store.all("turns");
        assert_eq!(turns.len(), 2);
        let planned: Vec<&Value> = turns
            .iter()
            .filter(|turn| turn["planned"] == json!(true))
            .collect();
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0]["status"], json!("queued"));
        assert_eq!(planned[0]["threadId"], json!(id));
        assert!(store.get("tasks", &id).unwrap()["nextCheck"].is_null());
        assert!(!resume_due(&store, now));
        settle_all(&store);
        call_with(
            &store,
            json!({ "action": "update", "id": id, "nextCheck": due }),
        );
        assert!(!resume_due(&store, now));
        assert_eq!(store.all("turns").len(), 2);
        assert!(store.get("tasks", &id).unwrap()["nextCheck"].is_null());
        call_with(
            &store,
            json!({ "action": "update", "id": id, "nextCheck": "2999-01-01T00:00:00Z" }),
        );
        assert!(!resume_due(&store, now));
    }

    #[test]
    fn planned_checks_stop_waking_a_task_after_the_cap_and_tell_the_owner() {
        let store = Store::open_in_memory().unwrap();
        let started = call_with(
            &store,
            json!({ "action": "start", "title": "Flights", "doneWhen": "Options listed", "message": "On it." }),
        );
        assert!(!started.is_error, "{}", started.content);
        let id = text(&store.all("tasks")[0], "id");
        settle_all(&store);
        call_with(
            &store,
            json!({ "action": "update", "id": id, "nextCheck": "2020-01-01T00:00:00.000Z" }),
        );
        let mut task = store.get("tasks", &id).unwrap();
        task["plannedWakes"] = json!(MAX_PLANNED_WAKES);
        store.put("tasks", &id, &task).unwrap();
        let turns = store.all("turns").len();
        let messages = store.all("messages").len();
        assert!(resume_due(&store, crate::util::now()));
        assert_eq!(store.all("turns").len(), turns);
        assert_eq!(store.all("messages").len(), messages + 1);
        assert!(store.get("tasks", &id).unwrap()["nextCheck"].is_null());
    }

    #[test]
    fn the_chat_request_stays_hidden_from_background_work_only_while_its_task_has_a_turn() {
        let store = Store::open_in_memory().unwrap();
        owner_says(
            &store,
            "u0",
            "Earlier question about invoices",
            "2026-01-01T00:00:00.000Z",
        );
        owner_says(
            &store,
            "u1",
            "Research the flight options",
            "2026-01-02T00:00:00.000Z",
        );
        call_with(
            &store,
            json!({ "action": "start", "title": "Flights", "doneWhen": "d", "message": "On it.", "key": "f" }),
        );
        let task = store.all("tasks")[0].clone();
        let ack = text(&task, "messageId");
        let hidden = hidden_from_background(&store, None);
        assert!(hidden.contains("u1") && hidden.contains(&ack));
        let section = bots::conversation_section(&store, None, &hidden);
        assert!(section.contains("Earlier question about invoices"));
        assert!(!section.contains("Research the flight options"));
        assert!(!section.contains("On it."));
        assert!(!hidden_from_background(&store, Some(&text(&task, "id"))).contains("u1"));
        settle_all(&store);
        assert!(hidden_from_background(&store, None).is_empty());
        let visible =
            bots::conversation_section(&store, None, &hidden_from_background(&store, None));
        assert!(visible.contains("Research the flight options"));
    }

    #[test]
    fn a_reply_is_refused_while_the_task_waits_on_a_browser_handoff() {
        let store = Store::open_in_memory().unwrap();
        owner_says(
            &store,
            "u1",
            "Sign in and check",
            "2026-01-02T00:00:00.000Z",
        );
        call_with(
            &store,
            json!({ "action": "start", "title": "Check", "doneWhen": "d", "message": "On it.", "key": "c" }),
        );
        let id = text(&store.all("tasks")[0], "id");
        let mut task = store.get("tasks", &id).unwrap();
        task["browserHandoff"] = json!(true);
        store.put("tasks", &id, &task).unwrap();
        let refused = call_with(
            &store,
            json!({ "action": "reply", "ids": [id], "request": "Go on" }),
        );
        assert!(refused.is_error);
        assert!(refused.content.contains("open browser handoff"));
        task["browserHandoff"] = json!(false);
        store.put("tasks", &id, &task).unwrap();
        let accepted = call_with(
            &store,
            json!({ "action": "reply", "ids": [id], "request": "Go on" }),
        );
        assert!(!accepted.is_error);
    }

    #[test]
    fn a_retry_reopens_only_the_finished_task_whose_result_is_the_latest_message() {
        let store = Store::open_in_memory().unwrap();
        owner_says(
            &store,
            "u1",
            "Research the flight options",
            "2026-01-02T00:00:00.000Z",
        );
        call_with(
            &store,
            json!({ "action": "start", "title": "Flights", "doneWhen": "d", "message": "On it.", "key": "f" }),
        );
        let id = text(&store.all("tasks")[0], "id");
        let retry = |request: &str| {
            call_with(
                &store,
                json!({ "action": "reply", "ids": [id], "retry": true, "request": request }),
            )
        };
        let open = retry("Try again with cheaper flights");
        assert!(open.is_error);
        settle_all(&store);
        call_with(&store, json!({ "action": "stop" }));
        assert!(retry("Try again with cheaper flights").is_error);
        let stopped = store.get("tasks", &id).unwrap();
        assert_eq!(text(&stopped, "state"), "cancelled");
        assert_eq!(text(&stopped, "cancelReason"), "nod_stopped");

        call_with(
            &store,
            json!({ "action": "start", "title": "Hotels", "doneWhen": "d", "message": "Looking.", "key": "h" }),
        );
        let hotels = store
            .all("tasks")
            .into_iter()
            .find(|task| text(task, "key") == "h")
            .unwrap();
        let hotel_id = text(&hotels, "id");
        settle_all(&store);
        call_with(
            &store,
            json!({ "action": "finish", "id": hotel_id, "result": "Two hotels fit." }),
        );
        let turns_before = store.all("turns").len();
        let ask = |request: &str| {
            call_with(
                &store,
                json!({ "action": "reply", "ids": [hotel_id], "retry": true, "request": request }),
            )
        };
        assert!(ask("yes").is_error);
        let reopened = ask("Find ones near the station instead");
        assert!(!reopened.is_error, "{}", reopened.content);
        let task = store.get("tasks", &hotel_id).unwrap();
        assert_eq!(text(&task, "state"), "open");
        assert!(text(&task, "brief").contains("near the station"));
        assert_eq!(store.all("turns").len(), turns_before + 1);
        call_with(
            &store,
            json!({ "action": "finish", "id": hotel_id, "result": "Found one." }),
        );
        store
            .put(
                "messages",
                "later",
                &json!({ "id": "later", "threadId": "chat-thread", "role": "assistant", "text": "Anything else?", "createdAt": "2999-01-01T00:00:00.000Z" }),
            )
            .unwrap();
        assert!(ask("Find ones near the station instead").is_error);
        let many = call_with(
            &store,
            json!({ "action": "reply", "ids": [hotel_id, id], "retry": true }),
        );
        assert!(many.is_error);
    }

    #[test]
    fn only_conversational_tools_pass_the_hand_off_guard() {
        assert!(allowed_after_handoff("task"));
        assert!(allowed_after_handoff("SEARCH_TOOLS"));
        assert!(!allowed_after_handoff("web_fetch"));
        assert!(!allowed_after_handoff("CONNECTED_MCP_CALL"));
    }

    #[test]
    fn a_reply_to_a_running_task_holds_the_finish_until_it_is_read() {
        let store = Store::open_in_memory().unwrap();
        let started = call_with(
            &store,
            json!({
                "action": "start", "title": "Flights", "doneWhen": "Options listed",
                "message": "On it.", "key": "flights"
            }),
        );
        assert!(!started.is_error, "{}", started.content);
        let id = text(&store.all("tasks")[0], "id");
        let mut turn = store.all("turns")[0].clone();
        turn["status"] = json!("running");
        store.put("turns", &text(&turn, "id"), &turn).unwrap();
        let forwarded = call_with(
            &store,
            json!({ "action": "reply", "ids": [id], "request": "Only direct flights" }),
        );
        assert!(!forwarded.is_error, "{}", forwarded.content);
        let finish = json!({ "action": "finish", "id": id, "result": "Two options" });
        let held = call_with(&store, finish.clone());
        assert!(held.is_error);
        assert!(
            held.content.contains("Only direct flights"),
            "{}",
            held.content
        );
        assert_eq!(store.get("tasks", &id).unwrap()["state"], json!("open"));
        let closed = call_with(&store, finish);
        assert!(!closed.is_error, "{}", closed.content);
        assert_eq!(store.get("tasks", &id).unwrap()["state"], json!("done"));
    }

    fn started_task(store: &Store) -> String {
        let started = call_with(
            store,
            json!({ "action": "start", "title": "Flights", "doneWhen": "Options listed", "message": "On it." }),
        );
        assert!(!started.is_error, "{}", started.content);
        text(&store.all("tasks")[0], "id")
    }

    #[test]
    fn at_the_monthly_limit_a_task_makes_no_model_call_and_stays_open() {
        let store = Store::open_in_memory().unwrap();
        let requests = usage::test_support::priced_model(&store);
        usage::test_support::reach_limit(&store);
        let id = started_task(&store);
        let turn = store.all("turns")[0].clone();
        run_turn(&store, &Live::default(), &turn);
        assert!(requests.lock().unwrap().is_empty());
        let turn = store.get("turns", &text(&turn, "id")).unwrap();
        assert_eq!(text(&turn, "status"), "failed");
        assert!(text(&turn, "error").contains("$25"), "{turn}");
        assert_eq!(text(&store.get("tasks", &id).unwrap(), "state"), "open");
    }

    #[test]
    fn a_task_past_its_check_in_asks_once_and_a_reply_starts_the_count_again() {
        let store = Store::open_in_memory().unwrap();
        let id = started_task(&store);
        let spend = |turn: &str, cost: Value, estimate: f64| {
            let entry = uuid();
            store
                .put(
                    "usage_entries",
                    &entry,
                    &json!({ "id": entry, "at": iso_now(), "turnId": turn, "costUsd": cost, "estimateUsd": estimate }),
                )
                .unwrap();
        };
        let day = std::cell::Cell::new(0);
        let plan_check = || {
            settle_all(&store);
            day.set(day.get() + 1);
            call_with(
                &store,
                json!({ "action": "update", "id": id, "nextCheck": format!("2020-01-0{}T00:00:00.000Z", day.get()) }),
            );
            assert!(resume_due(&store, crate::util::now()));
        };
        let counts = || (store.all("turns").len(), store.all("messages").len());
        let first = text(&store.all("turns")[0], "id");
        spend(&first, json!(3.0), 0.0);
        spend("another-turn", json!(50.0), 0.0);
        let (turns, messages) = counts();
        plan_check();
        assert_eq!(counts(), (turns + 1, messages));

        spend(&first, Value::Null, 2.5);
        plan_check();
        assert_eq!(counts(), (turns + 1, messages + 1));
        assert!(store.get("tasks", &id).unwrap()["nextCheck"].is_null());
        assert!(!resume_due(&store, crate::util::now()));

        std::thread::sleep(std::time::Duration::from_millis(5));
        call_with(
            &store,
            json!({ "action": "reply", "ids": [id], "request": "Keep going" }),
        );
        assert_eq!(counts().0, turns + 2);
        plan_check();
        assert_eq!(counts(), (turns + 3, messages + 1));

        let latest = store
            .all("turns")
            .into_iter()
            .max_by_key(|turn| text(turn, "createdAt"))
            .unwrap();
        spend(&text(&latest, "id"), json!(50.0), 0.0);
        store.set_setting("trust_limit", &json!({ "taskUsd": null }));
        plan_check();
        assert_eq!(counts(), (turns + 4, messages + 1));
    }

    #[test]
    fn a_task_past_its_check_in_pauses_inside_a_run_and_continues_on_a_reply() {
        let store = Store::open_in_memory().unwrap();
        crate::api::seed(&store);
        let requests = usage::test_support::working_model(&store, 5);
        let id = started_task(&store);
        let messages = || {
            store
                .all("messages")
                .into_iter()
                .filter(|message| text(message, "taskId") == id)
                .map(|message| text(&message, "text"))
                .collect::<Vec<String>>()
        };
        let before = messages().len();
        let turn = store.all("turns").remove(0);
        run_turn(&store, &Live::default(), &turn);
        assert_eq!(requests.lock().unwrap().len(), 3);
        let after = messages();
        assert_eq!(after.len(), before + 2, "{after:?}");
        assert!(after.iter().any(|body| body == "Found part 3."));
        assert!(
            after
                .iter()
                .any(|body| body.contains("$6") && body.contains("$5")),
            "{after:?}"
        );
        let settled = store.get("turns", &text(&turn, "id")).unwrap();
        assert_eq!(text(&settled, "status"), "succeeded");
        let task = store.get("tasks", &id).unwrap();
        assert_eq!(text(&task, "state"), "open");
        assert!(task["nextCheck"].is_null());
        assert_eq!(store.all("usage_entries").len(), 1);

        std::thread::sleep(std::time::Duration::from_millis(5));
        call_with(
            &store,
            json!({ "action": "reply", "ids": [id], "request": "Keep going" }),
        );
        let next = store
            .all("turns")
            .into_iter()
            .find(|turn| text(turn, "status") == "queued")
            .unwrap();
        run_turn(&store, &Live::default(), &next);
        assert_eq!(requests.lock().unwrap().len(), 6);
        assert_eq!(text(&store.get("tasks", &id).unwrap(), "state"), "done");
    }
}
