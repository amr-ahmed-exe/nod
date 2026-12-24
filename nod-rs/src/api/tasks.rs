use super::{Ctx, Reply, models_internal, text};
use crate::db::Store;
use crate::util::{iso_now, parse_iso};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

const EFFORTS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
const LIST_LIMIT: usize = 100;
const COMMAND_LIMIT: usize = 200;
const UNREAD_LIMIT: usize = 100;

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.method == "GET" && ctx.path == "/api/tasks" {
        return Some(list(ctx));
    }
    let rest = ctx.path.strip_prefix("/api/tasks/")?;
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    let id = *parts.first()?;
    if parts.len() > 2 {
        return None;
    }
    match (ctx.method, parts.get(1).copied()) {
        ("GET", None) => Some(detail(ctx, id)),
        ("PATCH", None) => Some(update(ctx, id)),
        ("POST", Some("read")) => Some(mark_read(ctx, id)),
        ("PUT", Some("model")) => Some(set_model(ctx, id)),
        ("GET", Some("commands")) => Some(commands(ctx, id)),
        ("GET", Some("schedule-draft")) => Some(schedule_draft(ctx, id)),
        ("POST", Some("stop")) => Some(stop(ctx, id)),
        _ => None,
    }
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.as_bytes()[8] == b'-'
        && value.as_bytes()[13] == b'-'
        && value.as_bytes()[18] == b'-'
        && value.as_bytes()[23] == b'-'
        && value
            .chars()
            .all(|character| character == '-' || character.is_ascii_hexdigit())
}

fn invalid_values() -> Reply {
    Reply::error(400, "Check the supplied values.")
}

fn owned(value: &Value, owner: &str) -> bool {
    value
        .get("owner")
        .and_then(Value::as_str)
        .is_none_or(|stored| stored == owner)
}

fn stored_task(ctx: &Ctx, id: &str) -> Option<Value> {
    ctx.store
        .get("tasks", id)
        .filter(|task| owned(task, ctx.owner))
}

fn array_field(value: &Value, key: &str) -> Vec<Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn number_field(value: &Value, key: &str, fallback: i64) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(fallback)
}

fn hidden(value: &Value) -> bool {
    value.get("hiddenAt").is_some_and(|at| !at.is_null())
}

fn closed_key(task: &Value) -> String {
    for key in ["closedAt", "updatedAt", "createdAt"] {
        if let Some(value) = task.get(key).and_then(Value::as_str)
            && !value.is_empty()
        {
            return value.to_string();
        }
    }
    String::new()
}

fn is_archived(task: &Value) -> bool {
    task.get("archivedAt").is_some_and(|at| !at.is_null())
}

fn ranked(a: &Value, b: &Value) -> Ordering {
    let a_open = text(a, "state") == "open";
    let b_open = text(b, "state") == "open";
    b_open
        .cmp(&a_open)
        .then_with(|| is_archived(a).cmp(&is_archived(b)))
        .then_with(|| closed_key(b).cmp(&closed_key(a)))
        .then_with(|| text(a, "id").cmp(&text(b, "id")))
}

fn ordered(a: &Value, b: &Value) -> Ordering {
    let a_open = text(a, "state") == "open";
    let b_open = text(b, "state") == "open";
    b_open
        .cmp(&a_open)
        .then_with(|| closed_key(b).cmp(&closed_key(a)))
        .then_with(|| text(a, "id").cmp(&text(b, "id")))
}

fn select_rows(tasks: Vec<Value>) -> Vec<Value> {
    let mut rows = tasks;
    rows.sort_by(ranked);
    rows.truncate(LIST_LIMIT);
    rows.sort_by(ordered);
    rows
}

struct Snapshot<'a> {
    store: &'a Store,
    turns: Vec<Value>,
    messages: Vec<Value>,
    bot_threads: HashMap<String, String>,
}

impl<'a> Snapshot<'a> {
    fn load(store: &'a Store, tasks: &[Value]) -> Result<Self, String> {
        let ids: Vec<String> = tasks.iter().map(|task| text(task, "id")).collect();
        let turn_ids: Vec<String> = tasks
            .iter()
            .map(|task| text(task, "turnId"))
            .filter(|id| !id.is_empty())
            .collect();
        let sessions: Vec<String> = tasks
            .iter()
            .map(|task| text(task, "sessionId"))
            .filter(|id| !id.is_empty())
            .collect();
        let turns = store.try_matching_any(
            "turns",
            &[
                ("taskId", &ids),
                ("id", &turn_ids),
                ("sessionId", &sessions),
            ],
        )?;
        let mut linked_turns: Vec<String> = turns.iter().map(|turn| text(turn, "id")).collect();
        linked_turns.sort();
        linked_turns.dedup();
        let messages =
            store.try_matching_any("messages", &[("taskId", &ids), ("turnId", &linked_turns)])?;
        Ok(Self {
            store,
            turns,
            messages,
            bot_threads: super::bot_view::thread_bot_map(store),
        })
    }

    fn turns_for(&self, task: &Value) -> Vec<&Value> {
        let id = text(task, "id");
        let session = text(task, "sessionId");
        let turn_id = text(task, "turnId");
        let mut rows: Vec<&Value> = self
            .turns
            .iter()
            .filter(|turn| {
                let linked = text(turn, "taskId");
                if !linked.is_empty() {
                    return linked == id;
                }
                if !turn_id.is_empty() && text(turn, "id") == turn_id {
                    return true;
                }
                !session.is_empty() && session == id && text(turn, "sessionId") == session
            })
            .collect();
        rows.sort_by_key(|turn| (text(turn, "createdAt"), text(turn, "id")));
        rows
    }

    fn messages_for(&self, task: &Value) -> Vec<&Value> {
        let id = text(task, "id");
        let turn_ids: HashSet<String> = self
            .turns_for(task)
            .iter()
            .map(|turn| text(turn, "id"))
            .collect();
        self.messages
            .iter()
            .filter(|message| {
                text(message, "taskId") == id || turn_ids.contains(&text(message, "turnId"))
            })
            .collect()
    }

    fn question(&self, task: &Value, latest: Option<&Value>) -> (Value, Value) {
        let Some(turn) = latest else {
            return (Value::Null, Value::Null);
        };
        let turn_status = text(turn, "status");
        let turn_id = text(turn, "id");
        if turn_status == "cancelled" {
            let continuation = text(task, "continuationMessageId");
            if continuation.is_empty() {
                return (Value::Null, Value::Null);
            }
            let Some(message) = self.messages.iter().find(|message| {
                text(message, "id") == continuation
                    && text(message, "turnId") == turn_id
                    && text(message, "role") == "assistant"
                    && !hidden(message)
            }) else {
                return (Value::Null, Value::Null);
            };
            return (json!(text(message, "text")), json!(text(message, "id")));
        }
        if turn_status != "waiting" {
            return (Value::Null, Value::Null);
        }
        let message = self
            .messages_for(task)
            .into_iter()
            .filter(|message| {
                text(message, "turnId") == turn_id
                    && text(message, "role") == "assistant"
                    && !hidden(message)
                    && !text(message, "text").is_empty()
            })
            .max_by_key(|message| (text(message, "createdAt"), text(message, "id")));
        match message {
            Some(message) => (json!(text(message, "text")), json!(text(message, "id"))),
            None => (Value::Null, Value::Null),
        }
    }

    fn unread(&self, task: &Value) -> usize {
        if is_archived(task) {
            return 0;
        }
        let read_at = task
            .get("readAt")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                task.get("createdAt")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let reaction_replies: HashSet<String> = self
            .turns
            .iter()
            .filter(|turn| text(turn, "sourceId").starts_with("reaction-reply:"))
            .map(|turn| text(turn, "messageId"))
            .filter(|id| !id.is_empty())
            .collect();
        self.messages_for(task)
            .into_iter()
            .filter(|message| {
                text(message, "role") == "assistant"
                    && !hidden(message)
                    && text(message, "createdAt") > read_at
                    && !reaction_replies.contains(&text(message, "id"))
            })
            .take(UNREAD_LIMIT)
            .count()
    }

    fn schedule_model(&self, task: &Value) -> Option<Value> {
        if let Some(model) = task.get("scheduleModel").filter(|model| model.is_object()) {
            return Some(model.clone());
        }
        let schedule_id = task.get("scheduleId").and_then(Value::as_str)?;
        self.store
            .get("schedules", schedule_id)
            .and_then(|schedule| schedule.get("model").cloned())
            .filter(|model| model.is_object())
    }

    fn work(&self, task: &Value) -> Option<&'static str> {
        let id = text(task, "id");
        if text(task, "sessionId") != id {
            return None;
        }
        let source = text(task, "source");
        if source == "schedule" {
            Some("schedule")
        } else if !text(task, "activityKey").is_empty() || source == "event" {
            Some("background")
        } else {
            Some("chat")
        }
    }

    fn task_view(&self, task: &Value) -> Value {
        let id = text(task, "id");
        let state = text(task, "state");
        let open = state == "open";
        let waiting_for = array_field(task, "waitingFor");
        let turns = self.turns_for(task);
        let latest = turns.last().copied();
        let latest_id = latest.map(|turn| text(turn, "id")).unwrap_or_default();
        let turn_status = latest.map(|turn| text(turn, "status")).unwrap_or_default();
        let answered = !latest_id.is_empty()
            && self
                .turns
                .iter()
                .any(|turn| text(turn, "taskId") == id && text(turn, "parentTurnId") == latest_id);
        let status = if !open {
            state
        } else if turn_status == "queued" {
            "queued".to_string()
        } else if turn_status == "running" {
            "working".to_string()
        } else if turn_status == "failed" {
            "failed".to_string()
        } else if turn_status == "waiting" && !answered {
            "needs_you".to_string()
        } else if turns.is_empty() && !super::task_handoff::parts(task).is_empty() {
            "queued".to_string()
        } else if !waiting_for.is_empty() {
            "waiting".to_string()
        } else if task.get("nextCheck").and_then(Value::as_str).is_some() {
            "scheduled".to_string()
        } else {
            "needs_you".to_string()
        };
        let needs_you = status == "needs_you";
        let (question, question_message_id) = if needs_you {
            self.question(task, latest)
        } else {
            (Value::Null, Value::Null)
        };
        let next_check = task
            .get("nextCheck")
            .and_then(Value::as_str)
            .filter(|value| parse_iso(value).is_some_and(|at| at > crate::util::now()))
            .map(|value| json!(value))
            .unwrap_or(Value::Null);
        let mut view = json!({
            "id": id,
            "messageId": task.get("messageId").cloned().unwrap_or(Value::Null),
            "steps": array_field(task, "steps"),
            "stepIndex": number_field(task, "stepIndex", 0),
            "revision": number_field(task, "revision", 1),
            "appliedRevision": number_field(task, "appliedRevision", 0),
            "title": text(task, "title"),
            "doneWhen": text(task, "doneWhen"),
            "now": text(task, "now"),
            "result": text(task, "result"),
            "status": status,
            "question": question,
            "questionMessageId": question_message_id,
            "waitingFor": if open { json!(waiting_for) } else { json!([]) },
            "nextCheck": if open { next_check } else { Value::Null },
            "createdAt": text(task, "createdAt"),
            "updatedAt": text(task, "updatedAt"),
            "closedAt": task.get("closedAt").cloned().unwrap_or(Value::Null),
            "cancelReason": task.get("cancelReason").cloned().unwrap_or(Value::Null)
        });
        let handoff = task
            .get("browserHandoff")
            .or_else(|| task.get("handoff"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if needs_you && handoff {
            view["browserHandoff"] = json!(true);
        }
        if let Some(at) = task.get("archivedAt").filter(|at| !at.is_null()) {
            view["archivedAt"] = at.clone();
        }
        let bot_id = self.bot_threads.get(&text(task, "threadId")).or_else(|| {
            self.turns_for(task)
                .iter()
                .find_map(|turn| self.bot_threads.get(&text(turn, "threadId")))
        });
        view["botId"] = bot_id.map_or(Value::Null, |id| json!(id));
        let finish_message_id = task
            .get("finishMessageId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .or_else(|| {
                if text(task, "state") == "open" {
                    return None;
                }
                self.messages_for(task)
                    .into_iter()
                    .rev()
                    .find(|msg| text(msg, "role") == "assistant" && !hidden(msg))
                    .map(|msg| text(msg, "id"))
                    .filter(|id| !id.is_empty())
            });
        if let Some(finish_id) = finish_message_id {
            view["finishMessageId"] = json!(finish_id);
        }
        if let Some(delegation) = super::delegation::view(self.store, task) {
            view["delegation"] = delegation;
        }
        let unread = self.unread(task);
        if unread > 0 {
            view["unread"] = json!(unread);
        }
        if let Some(work) = self.work(task) {
            view["model"] = task.get("model").cloned().unwrap_or(Value::Null);
            view["work"] = json!(work);
            if work == "schedule"
                && let Some(model) = self.schedule_model(task)
            {
                view["scheduleModel"] = model;
            }
        }
        view
    }

    fn events(&self, task: &Value) -> Vec<Value> {
        let id = text(task, "id");
        let turn_ids: HashSet<String> = self
            .turns_for(task)
            .iter()
            .map(|turn| text(turn, "id"))
            .collect();
        let mut events = Vec::new();
        for message in &self.messages {
            let linked =
                text(message, "taskId") == id || turn_ids.contains(&text(message, "turnId"));
            if !linked || hidden(message) {
                continue;
            }
            if text(message, "role") != "assistant" {
                continue;
            }
            let message_id = text(message, "id");
            let created_at = text(message, "createdAt");
            let body = text(message, "text");
            if !body.is_empty() {
                events.push(json!({
                    "id": message_id,
                    "type": "message",
                    "summary": body,
                    "site": Value::Null,
                    "runId": Value::Null,
                    "parentRunId": Value::Null,
                    "createdAt": created_at
                }));
            }
            let steps = array_field(message, "processSteps");
            for (index, step) in steps.iter().enumerate() {
                let summary = text(step, "summary");
                if summary.is_empty() {
                    continue;
                }
                let step_id = text(step, "id");
                let event_id = if step_id.is_empty() {
                    format!("{message_id}:step-{index}")
                } else {
                    format!("{message_id}:{step_id}")
                };
                let at = step
                    .get("createdAt")
                    .and_then(Value::as_str)
                    .unwrap_or(&created_at);
                events.push(json!({
                    "id": event_id,
                    "type": "step",
                    "summary": summary,
                    "site": step.get("site").cloned().unwrap_or(Value::Null),
                    "runId": Value::Null,
                    "parentRunId": Value::Null,
                    "createdAt": at
                }));
            }
        }
        events.sort_by_key(|event| (text(event, "createdAt"), text(event, "id")));
        events
    }
}

fn list(ctx: &Ctx) -> Reply {
    let tasks: Vec<Value> = ctx
        .store
        .all("tasks")
        .into_iter()
        .filter(|task| owned(task, ctx.owner))
        .collect();
    let snapshot = match Snapshot::load(ctx.store, &tasks) {
        Ok(snapshot) => snapshot,
        Err(error) => return Reply::error(500, error),
    };
    let views: Vec<Value> = select_rows(tasks)
        .iter()
        .map(|task| snapshot.task_view(task))
        .collect();
    Reply::ok(Value::Array(views))
}

pub fn threads_tasks(store: &Store, threads: &[&str]) -> Result<Vec<Value>, String> {
    let wanted: Vec<String> = threads.iter().map(|thread| thread.to_string()).collect();
    let mut tasks = store.try_matching_any("tasks", &[("threadId", &wanted), ("id", &wanted)])?;
    let linked: Vec<String> = store
        .try_matching_any("turns", &[("threadId", &wanted)])?
        .iter()
        .map(|turn| text(turn, "taskId"))
        .filter(|id| !id.is_empty())
        .collect();
    if !linked.is_empty() {
        tasks.extend(store.try_matching_any("tasks", &[("id", &linked)])?);
    }
    let mut seen = std::collections::HashSet::new();
    tasks.retain(|task| owned(task, crate::api::OWNER) && seen.insert(text(task, "id")));
    let snapshot = Snapshot::load(store, &tasks)?;
    Ok(select_rows(tasks)
        .iter()
        .map(|task| snapshot.task_view(task))
        .collect())
}

fn detail(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return invalid_values();
    }
    let Some(task) = stored_task(ctx, id) else {
        return Reply::error(404, "Task not found.");
    };
    let snapshot = match Snapshot::load(ctx.store, std::slice::from_ref(&task)) {
        Ok(snapshot) => snapshot,
        Err(error) => return Reply::error(500, error),
    };
    Reply::ok(json!({
        "task": snapshot.task_view(&task),
        "events": snapshot.events(&task)
    }))
}

fn update(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return invalid_values();
    }
    let Some(body) = ctx.body.as_object() else {
        return invalid_values();
    };
    if body.keys().any(|key| key != "title" && key != "archived") {
        return invalid_values();
    }
    let title = match body.get("title") {
        Some(value) => {
            let Some(title) = value.as_str() else {
                return invalid_values();
            };
            let title = title.trim();
            if title.is_empty() || title.chars().count() > 160 {
                return invalid_values();
            }
            Some(title.to_string())
        }
        None => None,
    };
    let archived_flag = match body.get("archived") {
        Some(value) => {
            let Some(flag) = value.as_bool() else {
                return invalid_values();
            };
            Some(flag)
        }
        None => None,
    };
    if title.is_none() && archived_flag.is_none() {
        return invalid_values();
    }
    let Some(mut task) = stored_task(ctx, id) else {
        return Reply::error(404, "Task not found.");
    };
    if archived_flag == Some(true) && text(&task, "state") == "open" {
        return Reply::error(
            409,
            "This task is still open. Stop it or let it finish before closing its chat.",
        );
    }
    let before = task.clone();
    let now = iso_now();
    if let Some(title) = title {
        task["title"] = json!(title);
        task["titleBy"] = json!("owner");
    }
    match archived_flag {
        Some(true) => {
            if !is_archived(&task) {
                task["archivedAt"] = json!(now);
            }
        }
        Some(false) => task["archivedAt"] = Value::Null,
        None => {}
    }
    task["updatedAt"] = json!(now);
    if let Err(error) = ctx.store.save_changes("tasks", id, &before, &task) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(json!({ "ok": true }))
}

fn mark_read(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return invalid_values();
    }
    let Some(mut task) = stored_task(ctx, id) else {
        return Reply::error(404, "Task not found.");
    };
    let before = task.clone();
    let now = crate::util::now();
    let current = parse_iso(&text(&task, "readAt"));
    if current.is_none_or(|at| at < now) {
        task["readAt"] = json!(crate::util::iso(now));
    }
    if let Err(error) = ctx.store.save_changes("tasks", id, &before, &task) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(json!({ "ok": true }))
}

fn selection(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    if object.len() != 3
        || !["connectionId", "modelId", "effort"]
            .iter()
            .all(|key| object.contains_key(*key))
    {
        return None;
    }
    let connection = object.get("connectionId")?.as_str()?;
    if !valid_uuid(connection) {
        return None;
    }
    let model = object.get("modelId")?.as_str()?;
    if model.is_empty() || model.chars().count() > 200 {
        return None;
    }
    let effort = object.get("effort")?.as_str()?;
    if !EFFORTS.contains(&effort) {
        return None;
    }
    Some(json!({
        "connectionId": connection,
        "modelId": model,
        "effort": effort
    }))
}

fn available(store: &Store, choice: &Value) -> bool {
    let state = models_internal(store);
    let connection_id = text(choice, "connectionId");
    let Some(connection) =
        state
            .get("connections")
            .and_then(Value::as_array)
            .and_then(|connections| {
                connections
                    .iter()
                    .find(|connection| text(connection, "id") == connection_id)
            })
    else {
        return false;
    };
    if text(connection, "status") != "connected"
        || text(connection, "provider") == crate::opencode::PROVIDER
    {
        return false;
    }
    let model_id = text(choice, "modelId");
    let effort = text(choice, "effort");
    let Some(model) = connection
        .get("models")
        .and_then(Value::as_array)
        .and_then(|models| models.iter().find(|model| text(model, "id") == model_id))
    else {
        return false;
    };
    if model.get("audio").and_then(Value::as_bool).unwrap_or(false) {
        return false;
    }
    let efforts = array_field(model, "efforts");
    efforts.is_empty()
        || efforts
            .iter()
            .filter_map(Value::as_str)
            .any(|level| level == effort)
}

fn set_model(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return invalid_values();
    }
    let Some(body) = ctx.body.as_object() else {
        return invalid_values();
    };
    if body.len() != 1 {
        return invalid_values();
    }
    let Some(raw) = body.get("model") else {
        return invalid_values();
    };
    let choice = if raw.is_null() {
        Value::Null
    } else {
        let Some(choice) = selection(raw) else {
            return invalid_values();
        };
        if !available(ctx.store, &choice) {
            return Reply::error(400, "Choose an available text model and effort.");
        }
        choice
    };
    let Some(mut task) = stored_task(ctx, id) else {
        return Reply::error(404, "This task has no model of its own to change.");
    };
    if text(&task, "sessionId") != id {
        return Reply::error(404, "This task has no model of its own to change.");
    }
    let current = task.get("model").cloned().unwrap_or(Value::Null);
    if current != choice {
        let before = task.clone();
        task["model"] = choice;
        task["updatedAt"] = json!(iso_now());
        if let Err(error) = ctx.store.save_changes("tasks", id, &before, &task) {
            return Reply::error(500, error);
        }
        ctx.refresh();
    }
    let snapshot = match Snapshot::load(ctx.store, std::slice::from_ref(&task)) {
        Ok(snapshot) => snapshot,
        Err(error) => return Reply::error(500, error),
    };
    Reply::ok(snapshot.task_view(&task))
}

fn schedule_draft(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return invalid_values();
    }
    let Some(task) = stored_task(ctx, id) else {
        return Reply::error(404, "Completed task not found.");
    };
    if text(&task, "state") != "done" {
        return Reply::error(404, "Completed task not found.");
    }
    let snapshot = match Snapshot::load(ctx.store, std::slice::from_ref(&task)) {
        Ok(snapshot) => snapshot,
        Err(error) => return Reply::error(500, error),
    };
    let mut linked: Vec<&Value> = snapshot
        .messages_for(&task)
        .into_iter()
        .filter(|message| {
            text(message, "role") == "user"
                && !hidden(message)
                && !text(message, "text").trim().is_empty()
        })
        .collect();
    linked.sort_by_key(|message| (text(message, "createdAt"), text(message, "id")));
    let has_attachments = linked.iter().any(|message| {
        message
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    });
    let mut requests: Vec<String> = Vec::new();
    for message in &linked {
        let body = text(message, "text");
        if body.trim() == "/clear"
            || message
                .get("cardAnswer")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || super::memory::personal_secret(&body)
        {
            continue;
        }
        requests.push(body);
    }
    let omitted_sensitive = requests.len() != linked.len();
    Reply::ok(json!({
        "title": text(&task, "title"),
        "prompt": requests.join("\n\n"),
        "omittedSensitive": omitted_sensitive,
        "hasAttachments": has_attachments
    }))
}

fn commands(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return invalid_values();
    }
    if stored_task(ctx, id).is_none() {
        return Reply::error(404, "Task not found.");
    }
    let mut rows: Vec<Value> = ctx
        .store
        .all("workspace_commands")
        .into_iter()
        .filter(|command| {
            text(command, "taskId") == id
                && owned(command, ctx.owner)
                && command.get("command").and_then(Value::as_str).is_some()
        })
        .collect();
    rows.sort_by(|a, b| {
        text(b, "startedAt")
            .cmp(&text(a, "startedAt"))
            .then_with(|| text(b, "id").cmp(&text(a, "id")))
    });
    rows.truncate(COMMAND_LIMIT);
    rows.sort_by(|a, b| {
        text(a, "startedAt")
            .cmp(&text(b, "startedAt"))
            .then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
    let views: Vec<Value> = rows.iter().map(command_view).collect();
    Reply::ok(json!({ "commands": views }))
}

fn command_view(command: &Value) -> Value {
    let result = command.get("result");
    let exit_code = result
        .and_then(|result| result.get("exitCode"))
        .and_then(Value::as_i64)
        .or_else(|| command.get("exitCode").and_then(Value::as_i64));
    let output = result
        .and_then(|result| result.get("output"))
        .and_then(Value::as_str)
        .or_else(|| command.get("output").and_then(Value::as_str))
        .unwrap_or_default();
    let state = text(command, "state");
    let state = if matches!(
        state.as_str(),
        "running" | "finished" | "failed" | "interrupted"
    ) {
        state
    } else if command.get("finishedAt").is_some_and(|at| !at.is_null()) {
        "finished".to_string()
    } else {
        "running".to_string()
    };
    json!({
        "id": text(command, "id"),
        "command": text(command, "command"),
        "state": state,
        "exitCode": exit_code.map(|code| json!(code)).unwrap_or(Value::Null),
        "output": output,
        "helper": command.get("helper").and_then(Value::as_bool).unwrap_or(false),
        "startedAt": text(command, "startedAt"),
        "finishedAt": command.get("finishedAt").filter(|at| !at.is_null()).cloned().unwrap_or(Value::Null)
    })
}

fn stop(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return invalid_values();
    }
    let Some(mut task) = stored_task(ctx, id) else {
        return Reply::error(404, "Task not found.");
    };
    let snapshot = match Snapshot::load(ctx.store, std::slice::from_ref(&task)) {
        Ok(snapshot) => snapshot,
        Err(error) => return Reply::error(500, error),
    };
    let now = iso_now();
    let turns: Vec<Value> = snapshot
        .turns_for(&task)
        .iter()
        .filter(|turn| matches!(text(turn, "status").as_str(), "queued" | "running"))
        .map(|turn| (*turn).clone())
        .collect();
    for turn in turns {
        let turn_id = text(&turn, "id");
        if turn_id.is_empty() {
            continue;
        }
        let _ = ctx
            .store
            .put("stopped-turns", &turn_id, &json!({ "at": now }));
        let mut cancelled = turn;
        cancelled["status"] = json!("cancelled");
        cancelled["finishedAt"] = json!(now);
        cancelled["error"] = json!("Stopped.");
        let _ = ctx.store.put("turns", &turn_id, &cancelled);
    }
    let before = task.clone();
    if text(&task, "state") == "open" {
        task["state"] = json!("cancelled");
        task["cancelReason"] = json!("owner_stopped");
        task["closedAt"] = json!(now);
    }
    task["updatedAt"] = json!(now);
    if let Err(error) = ctx.store.save_changes("tasks", id, &before, &task) {
        return Reply::error(500, error);
    }
    super::task_handoff::stop_parts(ctx.store, &before, "owner_stopped");
    super::task_handoff::wake();
    ctx.refresh();
    Reply::ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn test_env() -> (Arc<Store>, Arc<Live>, Arc<RuntimeManager>) {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        (store, live, runtime)
    }

    fn call(
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
        method: &str,
        path: &str,
        body: Value,
    ) -> Reply {
        let query = HashMap::new();
        let ctx = Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner: crate::api::OWNER,
        };
        handle(&ctx).expect("handled")
    }

    fn put_task(store: &Arc<Store>, id: &str, mut task: Value) {
        task["id"] = json!(id);
        task["owner"] = json!(crate::api::OWNER);
        store.put("tasks", id, &task).expect("task");
    }

    #[test]
    fn list_orders_open_then_closed_and_keeps_archived_tasks() {
        let (store, live, runtime) = test_env();
        put_task(
            &store,
            "a",
            json!({
                "title": "Open",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-02T00:00:00.000Z"
            }),
        );
        put_task(
            &store,
            "b",
            json!({
                "title": "Done",
                "state": "done",
                "waitingFor": [],
                "steps": [],
                "result": "Shipped",
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-04T00:00:00.000Z",
                "closedAt": "2026-01-04T00:00:00.000Z"
            }),
        );
        put_task(
            &store,
            "c",
            json!({
                "title": "Archived open",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-03T00:00:00.000Z",
                "archivedAt": "2026-01-05T00:00:00.000Z"
            }),
        );
        store
            .put(
                "tasks",
                "foreign",
                &json!({ "id": "foreign", "owner": "another-owner", "title": "Other", "state": "open" }),
            )
            .expect("foreign");

        let reply = call(&store, &live, &runtime, "GET", "/api/tasks", Value::Null);
        assert_eq!(reply.status, 200);
        let rows = reply.body.as_array().expect("array");
        let ids: Vec<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
        assert_eq!(ids, vec!["c", "a", "b"]);
        assert_eq!(rows[0]["status"], json!("needs_you"));
        assert_eq!(rows[0]["archivedAt"], json!("2026-01-05T00:00:00.000Z"));
        assert_eq!(rows[1]["status"], json!("needs_you"));
        assert_eq!(rows[1]["waitingFor"], json!([]));
        assert_eq!(rows[2]["status"], json!("done"));
        assert_eq!(rows[2]["result"], json!("Shipped"));
    }

    #[test]
    fn detail_merges_steps_and_messages_and_computes_question_and_unread() {
        let (store, live, runtime) = test_env();
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000001",
            json!({
                "title": "Reply to Sam",
                "state": "open",
                "sessionId": "10000000-0000-4000-8000-000000000001",
                "turnId": "turn-2",
                "steps": ["Open mail", "Send reply"],
                "stepIndex": 1,
                "revision": 2,
                "appliedRevision": 1,
                "waitingFor": [],
                "readAt": "2026-01-01T00:30:00.000Z",
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T01:00:00.000Z"
            }),
        );
        store
            .put(
                "turns",
                "turn-1",
                &json!({
                    "id": "turn-1",
                    "threadId": "main",
                    "taskId": "10000000-0000-4000-8000-000000000001",
                    "sessionId": "10000000-0000-4000-8000-000000000001",
                    "status": "succeeded",
                    "createdAt": "2026-01-01T00:10:00.000Z"
                }),
            )
            .expect("turn one");
        store
            .put(
                "turns",
                "turn-2",
                &json!({
                    "id": "turn-2",
                    "threadId": "10000000-0000-4000-8000-000000000001",
                    "taskId": "10000000-0000-4000-8000-000000000001",
                    "sessionId": "10000000-0000-4000-8000-000000000001",
                    "status": "waiting",
                    "createdAt": "2026-01-01T00:40:00.000Z"
                }),
            )
            .expect("turn two");
        store
            .put(
                "messages",
                "m1",
                &json!({
                    "id": "m1",
                    "threadId": "10000000-0000-4000-8000-000000000001",
                    "taskId": "10000000-0000-4000-8000-000000000001",
                    "turnId": "turn-1",
                    "role": "assistant",
                    "text": "Opened the thread",
                    "processSteps": [{ "id": "s1", "summary": "Read the email", "site": Value::Null }],
                    "createdAt": "2026-01-01T00:11:00.000Z"
                }),
            )
            .expect("message one");
        store
            .put(
                "messages",
                "m2",
                &json!({
                    "id": "m2",
                    "threadId": "10000000-0000-4000-8000-000000000001",
                    "taskId": "10000000-0000-4000-8000-000000000001",
                    "turnId": "turn-2",
                    "role": "assistant",
                    "text": "Which tone should I use?",
                    "createdAt": "2026-01-01T00:41:00.000Z"
                }),
            )
            .expect("message two");
        store
            .put(
                "messages",
                "m3",
                &json!({
                    "id": "m3",
                    "threadId": "10000000-0000-4000-8000-000000000001",
                    "taskId": "10000000-0000-4000-8000-000000000001",
                    "turnId": "turn-2",
                    "role": "assistant",
                    "text": "Hidden",
                    "hiddenAt": "2026-01-01T00:42:00.000Z",
                    "createdAt": "2026-01-01T00:42:00.000Z"
                }),
            )
            .expect("hidden");
        store
            .put(
                "messages",
                "m4",
                &json!({
                    "id": "m4",
                    "threadId": "10000000-0000-4000-8000-000000000001",
                    "taskId": "10000000-0000-4000-8000-000000000001",
                    "turnId": "turn-2",
                    "role": "user",
                    "text": "Use a friendly tone",
                    "createdAt": "2026-01-01T00:43:00.000Z"
                }),
            )
            .expect("user message");

        let list = call(&store, &live, &runtime, "GET", "/api/tasks", Value::Null);
        assert_eq!(list.body[0]["status"], json!("needs_you"));
        assert_eq!(list.body[0]["question"], json!("Which tone should I use?"));
        assert_eq!(list.body[0]["questionMessageId"], json!("m2"));
        assert_eq!(list.body[0]["unread"], json!(1));

        let detail = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/tasks/10000000-0000-4000-8000-000000000001",
            Value::Null,
        );
        assert_eq!(detail.status, 200);
        assert_eq!(detail.body["task"]["stepIndex"], json!(1));
        assert_eq!(detail.body["task"]["revision"], json!(2));
        let events = detail.body["events"].as_array().expect("events");
        let summaries: Vec<&str> = events
            .iter()
            .filter_map(|event| event["summary"].as_str())
            .collect();
        assert_eq!(
            summaries,
            vec![
                "Opened the thread",
                "Read the email",
                "Which tone should I use?"
            ]
        );
        assert_eq!(events[1]["type"], json!("step"));
        assert_eq!(events[2]["type"], json!("message"));
    }

    #[test]
    fn patch_validates_strictly_and_refuses_archiving_an_open_task() {
        let (store, live, runtime) = test_env();
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000001",
            json!({
                "title": "Open",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000002",
            json!({
                "title": "Done",
                "state": "done",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z",
                "closedAt": "2026-01-02T00:00:00.000Z"
            }),
        );

        let conflict = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/tasks/10000000-0000-4000-8000-000000000001",
            json!({ "archived": true }),
        );
        assert_eq!(conflict.status, 409);
        assert_eq!(
            conflict.body["error"],
            json!("This task is still open. Stop it or let it finish before closing its chat.")
        );

        for body in [
            json!({}),
            json!({ "title": "Renamed", "extra": true }),
            json!({ "title": "   " }),
            json!({ "title": "x".repeat(161) }),
            json!({ "archived": "yes" }),
        ] {
            let reply = call(
                &store,
                &live,
                &runtime,
                "PATCH",
                "/api/tasks/10000000-0000-4000-8000-000000000001",
                body,
            );
            assert_eq!(reply.status, 400);
            assert_eq!(reply.body["error"], json!("Check the supplied values."));
        }

        let missing = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/tasks/00000000-0000-4000-8000-000000000000",
            json!({ "title": "Gone" }),
        );
        assert_eq!(missing.status, 404);

        let renamed = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/tasks/10000000-0000-4000-8000-000000000002",
            json!({ "title": "  Renamed  ", "archived": true }),
        );
        assert_eq!(renamed.status, 200);
        let task = store
            .get("tasks", "10000000-0000-4000-8000-000000000002")
            .expect("task");
        assert_eq!(task["title"], json!("Renamed"));
        assert_eq!(task["titleBy"], json!("owner"));
        assert!(task["archivedAt"].as_str().is_some());

        let restored = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/tasks/10000000-0000-4000-8000-000000000002",
            json!({ "archived": false }),
        );
        assert_eq!(restored.status, 200);
        assert!(
            store
                .get("tasks", "10000000-0000-4000-8000-000000000002")
                .expect("task")["archivedAt"]
                .is_null()
        );
    }

    #[test]
    fn read_and_stop_update_the_task_and_fence_running_turns() {
        let (store, live, runtime) = test_env();
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000001",
            json!({
                "title": "Run",
                "state": "open",
                "readAt": "2026-01-01T00:00:00.000Z",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        for (id, status) in [
            ("turn-running", "running"),
            ("turn-queued", "queued"),
            ("turn-done", "succeeded"),
        ] {
            store
                .put(
                    "turns",
                    id,
                    &json!({
                        "id": id,
                        "threadId": "10000000-0000-4000-8000-000000000001",
                        "taskId": "10000000-0000-4000-8000-000000000001",
                        "sessionId": "10000000-0000-4000-8000-000000000001",
                        "status": status,
                        "createdAt": "2026-01-01T00:10:00.000Z"
                    }),
                )
                .expect("turn");
        }

        let read = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/tasks/10000000-0000-4000-8000-000000000001/read",
            Value::Null,
        );
        assert_eq!(read.status, 200);
        let after = store
            .get("tasks", "10000000-0000-4000-8000-000000000001")
            .expect("task");
        assert!(after["readAt"].as_str().expect("readAt") > "2026-01-01T00:00:00.000Z");

        let stopped = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/tasks/10000000-0000-4000-8000-000000000001/stop",
            Value::Null,
        );
        assert_eq!(stopped.status, 200);
        assert_eq!(stopped.body, json!({ "ok": true }));
        let task = store
            .get("tasks", "10000000-0000-4000-8000-000000000001")
            .expect("task");
        assert_eq!(task["state"], json!("cancelled"));
        assert_eq!(task["cancelReason"], json!("owner_stopped"));
        assert!(task["closedAt"].as_str().is_some());
        for id in ["turn-running", "turn-queued"] {
            assert!(store.exists("stopped-turns", id));
            let turn = store.get("turns", id).expect("turn");
            assert_eq!(turn["status"], json!("cancelled"));
            assert_eq!(turn["error"], json!("Stopped."));
        }
        assert!(!store.exists("stopped-turns", "turn-done"));
        assert_eq!(
            store.get("turns", "turn-done").expect("turn")["status"],
            json!("succeeded")
        );

        let missing = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/tasks/00000000-0000-4000-8000-000000000000/stop",
            Value::Null,
        );
        assert_eq!(missing.status, 404);
    }

    #[test]
    fn model_route_validates_and_stores_a_per_task_override() {
        let (store, live, runtime) = test_env();
        let connection = crate::util::uuid();
        let model = json!({
            "connections": [{
                "id": connection,
                "provider": "openai",
                "status": "connected",
                "models": [{ "id": "gpt-test", "name": "GPT Test", "efforts": ["off", "high"] }]
            }],
            "selection": { "connectionId": connection, "modelId": "gpt-test", "effort": "high" },
            "routes": {}
        });
        store.set_setting("models", &model);
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000001",
            json!({
                "title": "Own model",
                "state": "open",
                "sessionId": "10000000-0000-4000-8000-000000000001",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000002",
            json!({
                "title": "Shared session",
                "state": "open",
                "sessionId": "session-1",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );

        let chosen = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/tasks/10000000-0000-4000-8000-000000000001/model",
            json!({
                "model": { "connectionId": connection, "modelId": "gpt-test", "effort": "off" }
            }),
        );
        assert_eq!(chosen.status, 200);
        assert_eq!(chosen.body["work"], json!("chat"));
        assert_eq!(
            chosen.body["model"],
            json!({ "connectionId": connection, "modelId": "gpt-test", "effort": "off" })
        );
        assert_eq!(
            store
                .get("tasks", "10000000-0000-4000-8000-000000000001")
                .expect("task")["model"]["effort"],
            json!("off")
        );

        let unavailable = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/tasks/10000000-0000-4000-8000-000000000001/model",
            json!({
                "model": { "connectionId": connection, "modelId": "gpt-test", "effort": "max" }
            }),
        );
        assert_eq!(unavailable.status, 400);
        assert_eq!(
            unavailable.body["error"],
            json!("Choose an available text model and effort.")
        );

        let unknown = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/tasks/10000000-0000-4000-8000-000000000001/model",
            json!({
                "model": { "connectionId": connection, "modelId": "missing", "effort": "high" }
            }),
        );
        assert_eq!(unknown.status, 400);

        let extra = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/tasks/10000000-0000-4000-8000-000000000001/model",
            json!({
                "model": { "connectionId": connection, "modelId": "gpt-test", "effort": "high", "extra": true }
            }),
        );
        assert_eq!(extra.status, 400);

        let shared = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/tasks/10000000-0000-4000-8000-000000000002/model",
            json!({
                "model": { "connectionId": connection, "modelId": "gpt-test", "effort": "high" }
            }),
        );
        assert_eq!(shared.status, 404);
        assert_eq!(
            shared.body["error"],
            json!("This task has no model of its own to change.")
        );

        let cleared = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/tasks/10000000-0000-4000-8000-000000000001/model",
            json!({ "model": Value::Null }),
        );
        assert_eq!(cleared.status, 200);
        assert!(cleared.body["model"].is_null());
    }

    #[test]
    fn status_reports_turn_waits_and_scheduled_checks() {
        let (store, live, runtime) = test_env();
        let cases = [
            ("10000000-0000-4000-8000-000000000011", "queued"),
            ("10000000-0000-4000-8000-000000000012", "running"),
            ("10000000-0000-4000-8000-000000000013", "failed"),
        ];
        for (id, turn_status) in cases {
            put_task(
                &store,
                id,
                json!({
                    "title": id,
                    "state": "open",
                    "waitingFor": [],
                    "steps": [],
                    "createdAt": "2026-01-01T00:00:00.000Z",
                    "updatedAt": "2026-01-01T00:00:00.000Z"
                }),
            );
            store
                .put(
                    "turns",
                    &format!("turn-{id}"),
                    &json!({
                        "id": format!("turn-{id}"),
                        "threadId": id,
                        "taskId": id,
                        "sessionId": id,
                        "status": turn_status,
                        "createdAt": "2026-01-01T00:10:00.000Z"
                    }),
                )
                .expect("turn");
        }
        let waiting = "10000000-0000-4000-8000-000000000014";
        put_task(
            &store,
            waiting,
            json!({
                "title": "Waiting",
                "state": "open",
                "waitingFor": [{ "who": "Sam", "via": "email" }],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        let scheduled = "10000000-0000-4000-8000-000000000015";
        put_task(
            &store,
            scheduled,
            json!({
                "title": "Scheduled",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "nextCheck": "2999-01-01T00:00:00.000Z",
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        let stale = "10000000-0000-4000-8000-000000000016";
        put_task(
            &store,
            stale,
            json!({
                "title": "Stale",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "nextCheck": "2000-01-01T00:00:00.000Z",
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );

        let reply = call(&store, &live, &runtime, "GET", "/api/tasks", Value::Null);
        let rows = reply.body.as_array().expect("array");
        let find = |id: &str| {
            rows.iter()
                .find(|row| row["id"].as_str() == Some(id))
                .expect("task")
        };
        assert_eq!(find(cases[0].0)["status"], json!("queued"));
        assert_eq!(find(cases[1].0)["status"], json!("working"));
        assert_eq!(find(cases[2].0)["status"], json!("failed"));
        assert_eq!(find(waiting)["status"], json!("waiting"));
        assert_eq!(find(waiting)["waitingFor"][0]["who"], json!("Sam"));
        assert_eq!(find(scheduled)["status"], json!("scheduled"));
        assert_eq!(
            find(scheduled)["nextCheck"],
            json!("2999-01-01T00:00:00.000Z")
        );
        assert_eq!(find(stale)["status"], json!("scheduled"));
        assert!(find(stale)["nextCheck"].is_null());
    }

    #[test]
    fn commands_keep_the_newest_two_hundred_in_chronological_order() {
        let (store, live, runtime) = test_env();
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000001",
            json!({
                "title": "Shell",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        for index in 0..205 {
            let id = format!("command-{index:03}");
            let started = format!("2026-01-01T00:{:02}:{:02}.000Z", index / 60, index % 60);
            store
                .put(
                    "workspace_commands",
                    &id,
                    &json!({
                        "id": id,
                        "owner": crate::api::OWNER,
                        "taskId": "10000000-0000-4000-8000-000000000001",
                        "command": format!("echo {index}"),
                        "state": "finished",
                        "result": { "exitCode": 0, "output": format!("{index}") },
                        "startedAt": started,
                        "finishedAt": started
                    }),
                )
                .expect("command");
        }
        store
            .put(
                "workspace_commands",
                "other-task",
                &json!({
                    "id": "other-task",
                    "owner": crate::api::OWNER,
                    "taskId": "10000000-0000-4000-8000-000000000002",
                    "command": "echo other",
                    "startedAt": "2026-01-01T00:05:00.000Z"
                }),
            )
            .expect("other");

        let reply = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/tasks/10000000-0000-4000-8000-000000000001/commands",
            Value::Null,
        );
        assert_eq!(reply.status, 200);
        let rows = reply.body["commands"].as_array().expect("commands");
        assert_eq!(rows.len(), COMMAND_LIMIT);
        assert_eq!(rows[0]["command"], json!("echo 5"));
        assert_eq!(rows[COMMAND_LIMIT - 1]["command"], json!("echo 204"));
        assert_eq!(rows[0]["exitCode"], json!(0));
        assert_eq!(rows[0]["output"], json!("5"));

        let missing = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/tasks/00000000-0000-4000-8000-000000000000/commands",
            Value::Null,
        );
        assert_eq!(missing.status, 404);
    }

    #[test]
    fn absent_routes_and_malformed_ids_do_not_touch_tasks() {
        let (store, live, runtime) = test_env();
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000001",
            json!({
                "title": "Keep",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );

        let query = HashMap::new();
        let ctx = Ctx {
            method: "DELETE",
            path: "/api/tasks/10000000-0000-4000-8000-000000000001",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        };
        assert!(handle(&ctx).is_none());
        assert!(store.exists("tasks", "10000000-0000-4000-8000-000000000001"));

        let malformed = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/tasks/not-a-uuid",
            Value::Null,
        );
        assert_eq!(malformed.status, 400);
        assert_eq!(malformed.body["error"], json!("Check the supplied values."));

        let missing = "00000000-0000-4000-8000-000000000000";
        let unknown = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/tasks/{missing}"),
            Value::Null,
        );
        assert_eq!(unknown.status, 404);
        let unread = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/tasks/{missing}/read"),
            Value::Null,
        );
        assert_eq!(unread.status, 404);
    }

    #[test]
    fn thread_tasks_only_returns_tasks_linked_to_the_thread() {
        let (store, _live, _runtime) = test_env();
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000001",
            json!({
                "id": "10000000-0000-4000-8000-000000000001",
                "title": "Linked",
                "state": "open",
                "sessionId": "10000000-0000-4000-8000-000000000001",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        put_task(
            &store,
            "10000000-0000-4000-8000-000000000002",
            json!({
                "id": "10000000-0000-4000-8000-000000000002",
                "title": "Elsewhere",
                "state": "open",
                "sessionId": "10000000-0000-4000-8000-000000000002",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        store
            .put(
                "turns",
                "turn-1",
                &json!({
                    "id": "turn-1",
                    "threadId": "main",
                    "taskId": "10000000-0000-4000-8000-000000000001",
                    "sessionId": "10000000-0000-4000-8000-000000000001",
                    "status": "succeeded",
                    "createdAt": "2026-01-01T00:10:00.000Z"
                }),
            )
            .expect("turn");

        let rows = threads_tasks(&store, &["main"]).expect("tasks");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], json!("10000000-0000-4000-8000-000000000001"));
    }

    #[test]
    fn schedule_draft_collects_owner_requests_and_omits_sensitive_text() {
        let (store, live, runtime) = test_env();
        let id = "10000000-0000-4000-8000-000000000009";
        put_task(
            &store,
            id,
            json!({
                "title": "Book a table",
                "state": "done",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-02T00:00:00.000Z"
            }),
        );
        for (message_id, body, attachments, at) in [
            (
                "draft-1",
                "Book a table for two.",
                json!([]),
                "2026-01-02T00:00:00.000Z",
            ),
            (
                "draft-2",
                "Log in at https://ada:secret@example.com/booking",
                json!([]),
                "2026-01-02T00:01:00.000Z",
            ),
            ("draft-3", "/clear", json!([]), "2026-01-02T00:02:00.000Z"),
            (
                "draft-4",
                "Use the menu.",
                json!([{ "id": "artifact-1", "name": "menu.pdf" }]),
                "2026-01-02T00:03:00.000Z",
            ),
        ] {
            store
                .put(
                    "messages",
                    message_id,
                    &json!({
                        "id": message_id,
                        "threadId": "main",
                        "taskId": id,
                        "role": "user",
                        "text": body,
                        "createdAt": at,
                        "attachments": attachments
                    }),
                )
                .expect("message");
        }
        let reply = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/tasks/{id}/schedule-draft"),
            Value::Null,
        );
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(reply.body["title"], json!("Book a table"));
        assert_eq!(
            reply.body["prompt"],
            json!("Book a table for two.\n\nUse the menu.")
        );
        assert_eq!(reply.body["omittedSensitive"], json!(true));
        assert_eq!(reply.body["hasAttachments"], json!(true));

        put_task(
            &store,
            "10000000-0000-4000-8000-000000000010",
            json!({
                "title": "Still running",
                "state": "open",
                "waitingFor": [],
                "steps": [],
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-01T00:00:00.000Z"
            }),
        );
        let open = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/tasks/10000000-0000-4000-8000-000000000010/schedule-draft",
            Value::Null,
        );
        assert_eq!(open.status, 404);
        assert_eq!(open.body["error"], json!("Completed task not found."));
    }
}
