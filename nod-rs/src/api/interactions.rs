use super::{Ctx, Reply};
use crate::db::Store;
use crate::util::{iso, iso_now, parse_iso, uuid};
use chrono::{Duration, Utc};
use serde_json::{Value, json};

const COLLECTION: &str = "card_interactions";
const QUESTION_HOURS: i64 = 24;

#[derive(Debug)]
pub struct Accepted {
    pub id: String,
    pub message_id: String,
    pub turn_id: Option<String>,
    pub session_id: Option<String>,
    pub text: String,
    pub chosen: Vec<String>,
    pub already_selected: bool,
}

pub struct Dismissed {
    pub already_cancelled: bool,
    pub interaction: Value,
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn view(record: &Value) -> Value {
    let mut view = json!({
        "id": text_of(record, "id"),
        "messageId": text_of(record, "messageId"),
        "turnId": record.get("turnId").cloned().unwrap_or(Value::Null),
        "sessionId": text_of(record, "sessionId"),
        "taskId": record.get("taskId").cloned().unwrap_or(Value::Null),
        "options": record.get("options").cloned().unwrap_or_else(|| json!([])),
        "multiple": record.get("multiple").and_then(Value::as_bool).unwrap_or(false),
        "status": text_of(record, "status"),
        "selectedOptionIds": record
            .get("selectedOptionIds")
            .cloned()
            .unwrap_or_else(|| json!([])),
    });
    if let Some(valid_until) = record.get("validUntil").filter(|value| value.is_string()) {
        view["validUntil"] = valid_until.clone();
    }
    view
}

fn fail(status: u16, code: &str, error: &str) -> (u16, Value) {
    (status, json!({ "code": code, "error": error }))
}

fn load(store: &Store, owner: &str, id: &str) -> Result<Value, (u16, Value)> {
    store
        .get(COLLECTION, id)
        .filter(|record| text_of(record, "owner") == owner)
        .ok_or_else(|| {
            fail(
                404,
                "interaction_not_found",
                "That choice is no longer in this chat.",
            )
        })
}

fn expired_at(record: &Value, now: &str) -> bool {
    record
        .get("validUntil")
        .and_then(Value::as_str)
        .is_some_and(|until| until <= now)
}

fn option_ids(record: &Value) -> Vec<String> {
    record
        .get("options")
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(|option| option.get("id").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn selected_ids(record: &Value) -> Vec<String> {
    record
        .get("selectedOptionIds")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn same_selection(left: &[String], right: &[String]) -> bool {
    left.len() == right.len() && left.iter().all(|id| right.iter().any(|other| other == id))
}

fn normalize(ids: &[String]) -> Result<Vec<String>, (u16, Value)> {
    let mut out: Vec<String> = Vec::with_capacity(ids.len());
    for item in ids {
        let id = item.trim();
        if id.is_empty() {
            return Err(fail(
                400,
                "invalid_request",
                "A chosen option id is not valid.",
            ));
        }
        if out.iter().any(|known| known == id) {
            return Err(fail(400, "invalid_request", "Choose each option once."));
        }
        out.push(id.to_string());
    }
    Ok(out)
}

fn requested(body: &Value) -> Result<Vec<String>, (u16, Value)> {
    let Some(items) = body.get("optionIds").and_then(Value::as_array) else {
        return Err(fail(400, "invalid_request", "Send the chosen option ids."));
    };
    let mut ids = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.as_str() else {
            return Err(fail(
                400,
                "invalid_request",
                "A chosen option id is not valid.",
            ));
        };
        ids.push(id.to_string());
    }
    normalize(&ids)
}

fn option_line(record: &Value, id: &str) -> Option<String> {
    let option = record
        .get("options")
        .and_then(Value::as_array)?
        .iter()
        .find(|option| option.get("id").and_then(Value::as_str) == Some(id))?;
    let label = text_of(option, "label").trim().to_string();
    if label.is_empty() {
        return None;
    }
    let description = text_of(option, "description").trim().to_string();
    if description.is_empty() || description.eq_ignore_ascii_case(&label) {
        Some(label)
    } else {
        Some(format!("{label}: {description}"))
    }
}

fn choice_text(record: &Value, chosen: &[String]) -> String {
    let mut lines: Vec<String> = Vec::with_capacity(chosen.len());
    for id in chosen {
        if let Some(line) = option_line(record, id) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

fn resolution(record: &Value, already_selected: bool) -> Accepted {
    let chosen = selected_ids(record);
    Accepted {
        id: text_of(record, "id"),
        message_id: text_of(record, "messageId"),
        turn_id: record
            .get("turnId")
            .and_then(Value::as_str)
            .map(str::to_string),
        session_id: Some(text_of(record, "sessionId")).filter(|value| !value.is_empty()),
        text: choice_text(record, &chosen),
        chosen,
        already_selected,
    }
}

fn closed_error(status: &str) -> (u16, Value) {
    match status {
        "expired" => fail(409, "interaction_expired", "That choice has expired."),
        "superseded" => fail(
            409,
            "interaction_closed",
            "That choice was superseded by a newer turn.",
        ),
        "cancelled" => fail(409, "interaction_closed", "That choice was dismissed."),
        _ => fail(409, "interaction_closed", "That choice is already closed."),
    }
}

fn task_revision_moved(store: &Store, record: &Value) -> bool {
    let Some(task_id) = record.get("taskId").and_then(Value::as_str) else {
        return false;
    };
    let Some(stored) = record.get("taskRevision").and_then(Value::as_i64) else {
        return false;
    };
    store
        .get("tasks", task_id)
        .and_then(|task| task.get("revision").and_then(Value::as_i64))
        .is_some_and(|current| current != stored)
}

fn later_turn_exists(store: &Store, record: &Value) -> bool {
    let turn_id = text_of(record, "turnId");
    if turn_id.is_empty() {
        return false;
    }
    let Some(turn) = store.get("turns", &turn_id) else {
        return false;
    };
    let created = text_of(&turn, "createdAt");
    if created.is_empty() {
        return false;
    }
    let thread_id = text_of(record, "threadId");
    let session_id = text_of(record, "sessionId");
    store.all("turns").iter().any(|other| {
        if text_of(other, "id") == turn_id || text_of(other, "threadId") != thread_id {
            return false;
        }
        let other_session = text_of(other, "sessionId");
        if !session_id.is_empty() && !other_session.is_empty() && other_session != session_id {
            return false;
        }
        text_of(other, "createdAt") > created
    })
}

fn sync(store: &Store, record: &Value) {
    let message_id = text_of(record, "messageId");
    let Some(mut message) = store.get("messages", &message_id) else {
        return;
    };
    let status = text_of(record, "status");
    message["interaction"] = view(record);
    message["answerChoicesPending"] = json!(status == "open");
    let chosen = selected_ids(record);
    if !chosen.is_empty() {
        message["choiceAnswer"] = json!({ "choiceIds": chosen });
    }
    let _ = store.put("messages", &message_id, &message);
}

fn set_status(store: &Store, record: Value, status: &str) -> Value {
    let id = text_of(&record, "id");
    let next_status = status.to_string();
    match store.transition_doc_tx(COLLECTION, &id, |current| {
        if text_of(current, "status") != "open" {
            return Ok(None);
        }
        let mut updated = current.clone();
        updated["status"] = json!(next_status);
        updated["updatedAt"] = json!(iso_now());
        Ok(Some(updated))
    }) {
        Ok(updated) => {
            sync(store, &updated);
            updated
        }
        Err(_) => record,
    }
}

pub fn default_valid_until() -> String {
    iso(Utc::now() + Duration::hours(QUESTION_HOURS))
}

fn validate_choices(choices: &Value) -> Result<(), String> {
    let options = choices
        .get("options")
        .and_then(Value::as_array)
        .ok_or_else(|| "A question needs a list of options.".to_string())?;
    if options.is_empty() || options.len() > 6 {
        return Err("A question needs between 1 and 6 options.".to_string());
    }
    if !choices.get("multiple").is_some_and(Value::is_boolean) {
        return Err("Say whether the owner can choose more than one option.".to_string());
    }
    let mut ids: Vec<&str> = Vec::with_capacity(options.len());
    for option in options {
        let id = option
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "An option needs an id.".to_string())?;
        if ids.contains(&id) {
            return Err("Option ids must be unique.".to_string());
        }
        ids.push(id);
        let label = option
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if label.is_empty() || label.chars().count() > 120 {
            return Err("An option label needs 1 to 120 characters.".to_string());
        }
        if let Some(description) = option.get("description").and_then(Value::as_str)
            && description.trim().chars().count() > 400
        {
            return Err("An option description needs at most 400 characters.".to_string());
        }
    }
    Ok(())
}

pub fn open(
    store: &Store,
    owner: &str,
    message: &Value,
    valid_until: &str,
) -> Result<String, String> {
    let message_id = text_of(message, "id");
    let thread_id = text_of(message, "threadId");
    let turn_id = text_of(message, "turnId");
    let question = text_of(message, "text");
    if message_id.is_empty() || thread_id.is_empty() || turn_id.is_empty() {
        return Err("The waiting message needs a thread and a turn.".to_string());
    }
    if question.trim().is_empty() {
        return Err("A waiting question needs text.".to_string());
    }
    if parse_iso(valid_until).is_none() {
        return Err("The question needs a valid deadline.".to_string());
    }
    let choices = message
        .get("answerChoices")
        .cloned()
        .ok_or_else(|| "The waiting message needs answer choices.".to_string())?;
    validate_choices(&choices)?;
    let turn = store
        .get("turns", &turn_id)
        .ok_or_else(|| "The turn for this question is unavailable.".to_string())?;
    let session_id = turn
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(&thread_id)
        .to_string();
    let id = uuid();
    let now = iso_now();
    let record = json!({
        "id": id,
        "owner": owner,
        "threadId": thread_id,
        "messageId": message_id,
        "turnId": turn_id,
        "sessionId": session_id,
        "taskId": turn.get("taskId").cloned().unwrap_or(Value::Null),
        "taskRevision": turn.get("taskRevision").cloned().unwrap_or(Value::Null),
        "options": choices.get("options").cloned().unwrap_or_else(|| json!([])),
        "multiple": choices.get("multiple").and_then(Value::as_bool).unwrap_or(false),
        "status": "open",
        "selectedOptionIds": [],
        "validUntil": valid_until,
        "createdAt": now,
        "updatedAt": now
    });
    store.put(COLLECTION, &id, &record)?;

    let mut stored = message.clone();
    stored["interaction"] = view(&record);
    stored["answerChoicesPending"] = json!(true);
    if let Err(error) = store.put("messages", &message_id, &stored) {
        let _ = store.delete(COLLECTION, &id);
        return Err(error);
    }

    let mut updated = turn;
    if let Some(object) = updated.as_object_mut() {
        object.insert("status".to_string(), json!("waiting"));
        object.insert("waitingReason".to_string(), json!("question"));
        object.insert("answerChoices".to_string(), choices);
        object.insert("validUntil".to_string(), json!(valid_until));
        object.insert("finishedAt".to_string(), Value::Null);
        object.insert("error".to_string(), Value::Null);
    }
    if let Err(error) = store.put("turns", &turn_id, &updated) {
        let _ = store.delete(COLLECTION, &id);
        let _ = store.delete("messages", &message_id);
        return Err(error);
    }
    Ok(id)
}

pub fn accept(
    store: &Store,
    owner: &str,
    thread_id: &str,
    interaction_id: Option<&str>,
    message_id: Option<&str>,
    ids: &[String],
) -> Result<Accepted, (u16, Value)> {
    let target_id = if let Some(id) = interaction_id {
        id.to_string()
    } else {
        let Some(message_id) = message_id else {
            return Err(fail(
                400,
                "question_unavailable",
                "Send the question and the chosen options.",
            ));
        };
        let found: Vec<Value> = store
            .all(COLLECTION)
            .into_iter()
            .filter(|record| {
                text_of(record, "owner") == owner
                    && text_of(record, "threadId") == thread_id
                    && text_of(record, "messageId") == message_id
            })
            .collect();
        let last = found.into_iter().last().ok_or_else(|| {
            fail(
                409,
                "question_unavailable",
                "That question is no longer waiting for an answer.",
            )
        })?;
        text_of(&last, "id")
    };
    let chosen = normalize(ids)?;
    let mut err_payload: Option<(u16, Value)> = None;
    let mut already_selected = false;
    let tx_result = store.transition_doc_tx(COLLECTION, &target_id, |current| {
        if text_of(current, "owner") != owner {
            err_payload = Some(fail(
                404,
                "interaction_not_found",
                "That choice is no longer in this chat.",
            ));
            return Err((404, "not_found".to_string()));
        }
        if text_of(current, "threadId") != thread_id {
            err_payload = Some(fail(
                409,
                "question_unavailable",
                "That question is no longer waiting for an answer.",
            ));
            return Err((409, "wrong_thread".to_string()));
        }
        let status = text_of(current, "status");
        if status == "selected" || status == "fulfilled" {
            if same_selection(&selected_ids(current), &chosen) {
                already_selected = true;
                return Ok(None);
            }
            err_payload = Some(fail(
                409,
                "interaction_closed",
                "That choice is already closed.",
            ));
            return Err((409, "closed".to_string()));
        }
        if status != "open" {
            err_payload = Some(closed_error(&status));
            return Err((409, "closed".to_string()));
        }
        let now = iso_now();
        if expired_at(current, &now) {
            let mut expired = current.clone();
            expired["status"] = json!("expired");
            expired["updatedAt"] = json!(now);
            err_payload = Some(fail(409, "interaction_expired", "That choice has expired."));
            return Ok(Some(expired));
        }
        if task_revision_moved(store, current) {
            let mut superseded = current.clone();
            superseded["status"] = json!("superseded");
            superseded["updatedAt"] = json!(now);
            err_payload = Some(fail(
                409,
                "interaction_closed",
                "That choice was superseded by a newer task revision.",
            ));
            return Ok(Some(superseded));
        }
        let multiple = current
            .get("multiple")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if chosen.is_empty() || (!multiple && chosen.len() != 1) {
            err_payload = Some(fail(
                400,
                "interaction_invalid_option",
                if multiple {
                    "Choose at least one option."
                } else {
                    "Choose one option."
                },
            ));
            return Err((400, "invalid_option".to_string()));
        }
        let options = option_ids(current);
        if chosen.iter().any(|id| !options.contains(id)) {
            err_payload = Some(fail(
                400,
                "interaction_invalid_option",
                "One of those options is not on this card.",
            ));
            return Err((400, "invalid_option".to_string()));
        }
        let mut next = current.clone();
        next["status"] = json!("selected");
        next["selectedOptionIds"] = json!(chosen);
        next["updatedAt"] = json!(now);
        Ok(Some(next))
    });
    match tx_result {
        Ok(record) => {
            if let Some(err) = err_payload {
                sync(store, &record);
                return Err(err);
            }
            if !already_selected {
                sync(store, &record);
            }
            Ok(resolution(&record, already_selected))
        }
        Err((status, msg)) => {
            if let Some(err) = err_payload {
                Err(err)
            } else if status == 404 {
                Err(fail(
                    404,
                    "interaction_not_found",
                    "That choice is no longer in this chat.",
                ))
            } else {
                Err(fail(status, "interaction_failed", &msg))
            }
        }
    }
}

pub fn fulfill(store: &Store, owner: &str, id: &str) -> Result<(), (u16, Value)> {
    let mut err_payload: Option<(u16, Value)> = None;
    let tx_result = store.transition_doc_tx(COLLECTION, id, |current| {
        if text_of(current, "owner") != owner {
            err_payload = Some(fail(
                404,
                "interaction_not_found",
                "That choice is no longer in this chat.",
            ));
            return Err((404, "not_found".to_string()));
        }
        let status = text_of(current, "status");
        if status == "fulfilled" {
            return Ok(None);
        }
        if status != "selected" {
            err_payload = Some(closed_error(&status));
            return Err((409, "closed".to_string()));
        }
        let mut next = current.clone();
        next["status"] = json!("fulfilled");
        next["updatedAt"] = json!(iso_now());
        Ok(Some(next))
    });
    match tx_result {
        Ok(record) => {
            sync(store, &record);
            Ok(())
        }
        Err((status, msg)) => {
            if let Some(err) = err_payload {
                Err(err)
            } else if status == 404 {
                Err(fail(
                    404,
                    "interaction_not_found",
                    "That choice is no longer in this chat.",
                ))
            } else {
                Err(fail(status, "interaction_failed", &msg))
            }
        }
    }
}

pub fn open_for_message(store: &Store, owner: &str, message_id: &str) -> Option<String> {
    store
        .all(COLLECTION)
        .into_iter()
        .rev()
        .find(|record| {
            text_of(record, "owner") == owner
                && text_of(record, "messageId") == message_id
                && text_of(record, "status") == "open"
        })
        .map(|record| text_of(&record, "id"))
}

pub fn dismiss(store: &Store, owner: &str, id: &str) -> Result<Dismissed, (u16, Value)> {
    let mut err_payload: Option<(u16, Value)> = None;
    let mut already_cancelled = false;
    let tx_result = store.transition_doc_tx(COLLECTION, id, |current| {
        if text_of(current, "owner") != owner {
            err_payload = Some(fail(
                404,
                "interaction_not_found",
                "That choice is no longer in this chat.",
            ));
            return Err((404, "not_found".to_string()));
        }
        let status = text_of(current, "status");
        if status == "cancelled" {
            already_cancelled = true;
            return Ok(None);
        }
        if status != "open" {
            err_payload = Some(closed_error(&status));
            return Err((409, "closed".to_string()));
        }
        let mut next = current.clone();
        next["status"] = json!("cancelled");
        next["updatedAt"] = json!(iso_now());
        Ok(Some(next))
    });
    match tx_result {
        Ok(record) => {
            if !already_cancelled {
                sync(store, &record);
            }
            Ok(Dismissed {
                already_cancelled,
                interaction: view(&record),
            })
        }
        Err((status, msg)) => {
            if let Some(err) = err_payload {
                Err(err)
            } else if status == 404 {
                Err(fail(
                    404,
                    "interaction_not_found",
                    "That choice is no longer in this chat.",
                ))
            } else {
                Err(fail(status, "interaction_failed", &msg))
            }
        }
    }
}

fn records_for(store: &Store, owner: &str, thread_id: &str) -> Vec<Value> {
    store
        .all(COLLECTION)
        .into_iter()
        .filter(|record| {
            text_of(record, "owner") == owner && text_of(record, "threadId") == thread_id
        })
        .collect()
}

pub fn expire_thread(store: &Store, owner: &str, thread_id: &str) {
    let now = iso_now();
    if let Ok(updated) = store.expire_open_interactions_tx(owner, thread_id, &now) {
        for record in updated {
            sync(store, &record);
        }
    }
}

pub fn supersede_thread(store: &Store, owner: &str, thread_id: &str, except: Option<&str>) {
    let now = iso_now();
    if let Ok(updated) = store.supersede_open_interactions_tx(owner, thread_id, except, &now) {
        for record in updated {
            sync(store, &record);
        }
    }
}

pub fn match_reply(store: &Store, owner: &str, thread_id: &str, reply: &str) -> Option<Accepted> {
    let reply = reply.trim();
    if reply.is_empty() {
        return None;
    }
    let records: Vec<Value> = records_for(store, owner, thread_id)
        .into_iter()
        .filter(|record| text_of(record, "status") == "open")
        .collect();
    for record in records.iter().rev() {
        let id = text_of(record, "id");
        let options = record
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let Some(index) = reply
            .parse::<usize>()
            .ok()
            .filter(|value| *value >= 1 && *value <= options.len())
            .map(|value| value - 1)
            .or_else(|| {
                options
                    .iter()
                    .position(|option| text_of(option, "label").eq_ignore_ascii_case(reply))
            })
            .or_else(|| {
                options
                    .iter()
                    .position(|option| text_of(option, "id") == reply)
            })
        else {
            continue;
        };
        let Some(option_id) = options.get(index).map(|option| text_of(option, "id")) else {
            continue;
        };
        if let Ok(accepted) = accept(store, owner, thread_id, Some(&id), None, &[option_id]) {
            return Some(accepted);
        }
    }
    None
}

pub fn pending_message_ids(store: &Store, owner: &str, thread_id: &str) -> Vec<String> {
    expire_thread(store, owner, thread_id);
    let mut ids = Vec::new();
    for record in records_for(store, owner, thread_id) {
        if text_of(&record, "status") != "open" {
            continue;
        }
        let turn_id = text_of(&record, "turnId");
        if task_revision_moved(store, &record) || later_turn_exists(store, &record) {
            set_status(store, record, "superseded");
            continue;
        }
        let Some(turn) = store.get("turns", &turn_id) else {
            continue;
        };
        if text_of(&turn, "status") != "waiting"
            || turn
                .get("answerChoices")
                .map(Value::is_null)
                .unwrap_or(true)
        {
            continue;
        }
        let message_id = text_of(&record, "messageId");
        let Some(message) = store.get("messages", &message_id) else {
            continue;
        };
        if !message.get("hiddenAt").map(Value::is_null).unwrap_or(true)
            || message
                .get("answerChoices")
                .map(Value::is_null)
                .unwrap_or(true)
            || message.get("answerChoicesPending").and_then(Value::as_bool) == Some(false)
        {
            continue;
        }
        let latest = store
            .all("messages")
            .into_iter()
            .filter(|item| {
                text_of(item, "threadId") == thread_id
                    && text_of(item, "turnId") == turn_id
                    && text_of(item, "role") == "assistant"
                    && item.get("hiddenAt").map(Value::is_null).unwrap_or(true)
            })
            .max_by_key(|item| (text_of(item, "createdAt"), text_of(item, "id")));
        if latest
            .map(|item| text_of(&item, "id"))
            .is_some_and(|id| id == message_id)
        {
            ids.push(message_id);
        }
    }
    ids
}

fn select(store: &Store, owner: &str, id: &str, body: &Value) -> Result<Value, (u16, Value)> {
    let record = load(store, owner, id)?;
    let chosen = requested(body)?;
    let accepted = accept(
        store,
        owner,
        &text_of(&record, "threadId"),
        Some(id),
        None,
        &chosen,
    )?;
    let updated = load(store, owner, id)?;
    Ok(json!({
        "ok": true,
        "alreadySelected": accepted.already_selected,
        "selected": selected_options(&updated, &chosen),
        "interaction": view(&updated),
    }))
}

fn selected_options(record: &Value, chosen: &[String]) -> Value {
    let options = record
        .get("options")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Value::Array(
        options
            .into_iter()
            .filter(|option| {
                option
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| chosen.iter().any(|chosen| chosen == id))
            })
            .collect(),
    )
}

fn submit_choice(ctx: &Ctx, id: &str, mut selected: Value) -> Result<Value, (u16, Value)> {
    let record = load(ctx.store, ctx.owner, id)?;
    let thread = text_of(&record, "threadId");
    let mut body = json!({
        "text": "",
        "optionIds": requested(&ctx.body)?,
        "interactionId": id,
        "replyToMessageId": text_of(&record, "messageId"),
        "threadId": thread,
        "clientMessageId": crate::util::derived_uuid("choice", id),
    });
    if let Some(bot) = super::bot_view::thread_bot_map(ctx.store).get(&thread) {
        body["botId"] = json!(bot);
    }
    let sent = super::chat::send_for_room(&Ctx { body, ..*ctx }, false);
    if sent.status != 200 {
        return Err((sent.status, sent.body));
    }
    selected["submitted"] = json!({
        "threadId": text_of(&sent.body, "threadId"),
        "turnId": text_of(&sent.body, "turnId"),
        "messageId": text_of(&sent.body, "messageId"),
    });
    Ok(selected)
}

fn model_ready_for(ctx: &Ctx, id: &str) -> Result<(), (u16, Value)> {
    let record = load(ctx.store, ctx.owner, id)?;
    let thread = text_of(&record, "threadId");
    let bots = super::bot_view::thread_bot_map(ctx.store);
    let ready = super::configuration_for_bot(
        ctx.store,
        ctx.runtime.is_ready(),
        bots.get(&thread).map(String::as_str),
    );
    if ready.get("llmReady").and_then(Value::as_bool) == Some(true) {
        Ok(())
    } else {
        Err((
            503,
            json!({
                "error": "Choose a model in Models before sending a message.",
                "code": "model_required"
            }),
        ))
    }
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.method != "POST" {
        return None;
    }
    let rest = ctx.path.strip_prefix("/api/interactions/")?;
    let (id, action) = rest.split_once('/')?;
    if id.is_empty() {
        return None;
    }
    let result = match action {
        "select" => model_ready_for(ctx, id)
            .and_then(|()| select(ctx.store, ctx.owner, id, &ctx.body))
            .and_then(|selected| submit_choice(ctx, id, selected)),
        "dismiss" => dismiss(ctx.store, ctx.owner, id).map(|dismissed| {
            json!({
                "ok": true,
                "alreadyCancelled": dismissed.already_cancelled,
                "interaction": dismissed.interaction
            })
        }),
        _ => return None,
    };
    Some(match result {
        Ok(body) => Reply::ok(body),
        Err((status, body)) => Reply::json(status, body),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        COLLECTION, accept, dismiss, fulfill, match_reply, open, pending_message_ids, select,
        supersede_thread,
    };
    use crate::db::Store;
    use crate::util::iso_now;
    use serde_json::{Value, json};

    const OWNER: &str = "owner";

    fn choices(multiple: bool) -> Value {
        json!({
            "options": [
                { "id": "a", "label": "Alpha", "description": "First" },
                { "id": "b", "label": "Beta" }
            ],
            "multiple": multiple
        })
    }

    fn seed(store: &Store, turn_id: &str, thread: &str) -> Value {
        let turn = json!({
            "id": turn_id,
            "threadId": thread,
            "botId": "bot",
            "status": "running",
            "source": "user",
            "sessionId": thread,
            "createdAt": iso_now(),
            "finishedAt": Value::Null,
            "error": Value::Null
        });
        store.put("turns", turn_id, &turn).unwrap();
        turn
    }

    fn message(id: &str, turn_id: &str, thread: &str, multiple: bool) -> Value {
        json!({
            "id": id,
            "threadId": thread,
            "turnId": turn_id,
            "botId": "bot",
            "botName": "Bot",
            "botRole": "main",
            "role": "assistant",
            "text": "Which one?",
            "answerChoices": choices(multiple),
            "createdAt": iso_now(),
            "attachments": []
        })
    }

    fn card(
        store: &Store,
        message_id: &str,
        turn_id: &str,
        thread: &str,
        multiple: bool,
    ) -> String {
        seed(store, turn_id, thread);
        open(
            store,
            OWNER,
            &message(message_id, turn_id, thread, multiple),
            &super::default_valid_until(),
        )
        .unwrap()
    }

    #[test]
    fn open_select_is_idempotent_then_fulfilled() {
        let store = Store::open_in_memory().unwrap();
        let card_id = card(&store, "m1", "t1", "th1", false);
        assert_eq!(pending_message_ids(&store, OWNER, "th1"), vec!["m1"]);
        let turn = store.get("turns", "t1").unwrap();
        assert_eq!(turn["status"], json!("waiting"));
        assert_eq!(turn["waitingReason"], json!("question"));
        assert_eq!(turn["answerChoices"]["multiple"], json!(false));
        assert!(turn["answerChoices"]["options"].is_array());
        assert!(turn["validUntil"].is_string());
        let shown = store.get("messages", "m1").unwrap();
        assert_eq!(shown["answerChoicesPending"], json!(true));
        assert_eq!(shown["interaction"]["id"], json!(card_id));
        assert_eq!(shown["interaction"]["status"], json!("open"));
        assert_eq!(shown["interaction"]["options"][0]["label"], json!("Alpha"));

        let first = accept(&store, OWNER, "th1", None, Some("m1"), &["a".into()]).unwrap();
        assert!(!first.already_selected);
        assert_eq!(first.text, "Alpha: First");
        let again = accept(&store, OWNER, "th1", None, Some("m1"), &["a".into()]).unwrap();
        assert!(again.already_selected);
        let selected = store.get(COLLECTION, &card_id).unwrap();
        assert_eq!(selected["status"], json!("selected"));

        fulfill(&store, OWNER, &card_id).unwrap();
        let done = store.get(COLLECTION, &card_id).unwrap();
        assert_eq!(done["status"], json!("fulfilled"));
        assert!(pending_message_ids(&store, OWNER, "th1").is_empty());
    }

    #[test]
    fn dismiss_is_idempotent_and_clears_the_card() {
        let store = Store::open_in_memory().unwrap();
        let card_id = card(&store, "m1", "t1", "th1", false);
        let first = dismiss(&store, OWNER, &card_id).unwrap();
        assert!(!first.already_cancelled);
        let again = dismiss(&store, OWNER, &card_id).unwrap();
        assert!(again.already_cancelled);
        let record = store.get(COLLECTION, &card_id).unwrap();
        assert_eq!(record["status"], json!("cancelled"));
        let shown = store.get("messages", "m1").unwrap();
        assert_eq!(shown["answerChoicesPending"], json!(false));
        assert!(pending_message_ids(&store, OWNER, "th1").is_empty());
        assert!(accept(&store, OWNER, "th1", None, Some("m1"), &["a".into()]).is_err());
    }

    #[test]
    fn expired_card_is_marked_and_rejected() {
        let store = Store::open_in_memory().unwrap();
        seed(&store, "t1", "th1");
        let card_id = open(
            &store,
            OWNER,
            &message("m1", "t1", "th1", false),
            "2000-01-01T00:00:00.000Z",
        )
        .unwrap();
        assert!(pending_message_ids(&store, OWNER, "th1").is_empty());
        let record = store.get(COLLECTION, &card_id).unwrap();
        assert_eq!(record["status"], json!("expired"));
        let shown = store.get("messages", "m1").unwrap();
        assert_eq!(shown["answerChoicesPending"], json!(false));
        let error = accept(&store, OWNER, "th1", None, Some("m1"), &["a".into()]).unwrap_err();
        assert_eq!(error.1["code"], json!("interaction_expired"));
    }

    #[test]
    fn a_new_turn_supersedes_the_older_card() {
        let store = Store::open_in_memory().unwrap();
        let card_id = card(&store, "m1", "t1", "th1", false);
        store
            .put(
                "turns",
                "t2",
                &json!({
                    "id": "t2",
                    "threadId": "th1",
                    "sessionId": "th1",
                    "status": "succeeded",
                    "createdAt": "2099-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        assert!(pending_message_ids(&store, OWNER, "th1").is_empty());
        let record = store.get(COLLECTION, &card_id).unwrap();
        assert_eq!(record["status"], json!("superseded"));
    }

    #[test]
    fn a_changed_task_revision_supersedes_the_card() {
        let store = Store::open_in_memory().unwrap();
        store
            .put("tasks", "task-1", &json!({ "id": "task-1", "revision": 1 }))
            .unwrap();
        let mut turn = seed(&store, "t1", "th1");
        turn["taskId"] = json!("task-1");
        turn["taskRevision"] = json!(1);
        store.put("turns", "t1", &turn).unwrap();
        let card_id = open(
            &store,
            OWNER,
            &message("m1", "t1", "th1", false),
            &super::default_valid_until(),
        )
        .unwrap();
        store
            .put("tasks", "task-1", &json!({ "id": "task-1", "revision": 2 }))
            .unwrap();
        assert!(pending_message_ids(&store, OWNER, "th1").is_empty());
        let error = accept(&store, OWNER, "th1", None, Some("m1"), &["a".into()]).unwrap_err();
        assert_eq!(error.0, 409);
        assert_eq!(error.1["code"], json!("interaction_closed"));
        assert_eq!(
            store.get(COLLECTION, &card_id).unwrap()["status"],
            json!("superseded")
        );
    }

    #[test]
    fn another_owner_cannot_see_or_select_the_card() {
        let store = Store::open_in_memory().unwrap();
        let card_id = card(&store, "m1", "t1", "th1", false);
        assert!(pending_message_ids(&store, "other", "th1").is_empty());
        assert!(accept(&store, "other", "th1", None, Some("m1"), &["a".into()]).is_err());
        assert!(dismiss(&store, "other", &card_id).is_err());
    }

    #[test]
    fn a_single_choice_card_refuses_two_options() {
        let store = Store::open_in_memory().unwrap();
        let card_id = card(&store, "m1", "t1", "th1", false);
        let error = accept(
            &store,
            OWNER,
            "th1",
            None,
            Some("m1"),
            &["a".into(), "b".into()],
        )
        .unwrap_err();
        assert_eq!(error.0, 400);
        assert_eq!(error.1["code"], json!("interaction_invalid_option"));
        assert_eq!(
            store.get(COLLECTION, &card_id).unwrap()["status"],
            json!("open")
        );
        assert!(pending_message_ids(&store, OWNER, "th1").contains(&"m1".to_string()));
    }

    #[test]
    fn choosing_mirrors_the_card_onto_its_message() {
        let store = Store::open_in_memory().unwrap();
        let card_id = card(&store, "m1", "t1", "th1", false);
        let body = select(&store, OWNER, &card_id, &json!({ "optionIds": ["a"] })).unwrap();
        assert_eq!(body["alreadySelected"], json!(false));
        assert_eq!(body["interaction"]["status"], json!("selected"));
        assert_eq!(body["interaction"]["selectedOptionIds"], json!(["a"]));
        assert_eq!(body["selected"][0]["label"], json!("Alpha"));
        let shown = store.get("messages", "m1").unwrap();
        assert_eq!(shown["answerChoices"]["multiple"], json!(false));
        assert_eq!(
            shown["answerChoices"]["options"].as_array().unwrap().len(),
            2
        );
        assert_eq!(shown["interaction"]["id"], json!(card_id));
        assert_eq!(shown["interaction"]["status"], json!("selected"));
        assert_eq!(shown["choiceAnswer"]["choiceIds"], json!(["a"]));
        assert_eq!(shown["answerChoicesPending"], json!(false));
        fulfill(&store, OWNER, &card_id).unwrap();
        let shown = store.get("messages", "m1").unwrap();
        assert_eq!(shown["interaction"]["status"], json!("fulfilled"));
        assert_eq!(shown["choiceAnswer"]["choiceIds"], json!(["a"]));
    }

    #[test]
    fn a_channel_reply_selects_an_open_option() {
        let store = Store::open_in_memory().unwrap();
        let card_id = card(&store, "m1", "t1", "th1", false);
        let matched = match_reply(&store, OWNER, "th1", " 2 ").unwrap();
        assert_eq!(matched.chosen, vec!["b".to_string()]);
        assert_eq!(matched.text, "Beta");
        assert_eq!(
            store.get(COLLECTION, &card_id).unwrap()["status"],
            json!("selected")
        );
        assert!(match_reply(&store, OWNER, "th1", "Beta").is_none());

        let second = card(&store, "m2", "t2", "th2", false);
        let by_label = match_reply(&store, OWNER, "th2", " beta ").unwrap();
        assert_eq!(by_label.chosen, vec!["b".to_string()]);
        assert_eq!(
            store.get(COLLECTION, &second).unwrap()["status"],
            json!("selected")
        );
        assert!(match_reply(&store, OWNER, "th2", "1").is_none());
    }

    #[test]
    fn superseding_clears_only_the_named_thread_cards() {
        let store = Store::open_in_memory().unwrap();
        let first = card(&store, "m1", "t1", "th1", false);
        let second = card(&store, "m2", "t2", "th2", false);
        supersede_thread(&store, OWNER, "th1", None);
        assert_eq!(
            store.get(COLLECTION, &first).unwrap()["status"],
            json!("superseded")
        );
        assert_eq!(
            store.get(COLLECTION, &second).unwrap()["status"],
            json!("open")
        );
        assert_eq!(
            store.get("messages", "m1").unwrap()["answerChoicesPending"],
            json!(false)
        );
        assert_eq!(
            store.get("messages", "m2").unwrap()["answerChoicesPending"],
            json!(true)
        );
    }
}
