use super::{Ctx, Reply};
use crate::db::Store;
use crate::util::iso_now;
use serde_json::{Value, json};

const COLLECTION: &str = "card_interactions";

fn view(record: &Value) -> Value {
    json!({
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
    })
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn failure(status: u16, code: &str, error: &str) -> (u16, Value) {
    (status, json!({ "code": code, "error": error }))
}

fn load(store: &Store, owner: &str, id: &str) -> Result<Value, (u16, Value)> {
    store
        .get(COLLECTION, id)
        .filter(|record| text_of(record, "owner") == owner)
        .ok_or_else(|| {
            failure(
                404,
                "interaction_not_found",
                "That choice is no longer in this chat.",
            )
        })
}

fn expired(record: &Value) -> bool {
    record
        .get("validUntil")
        .and_then(Value::as_str)
        .is_some_and(|until| until <= iso_now().as_str())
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

fn requested(body: &Value) -> Result<Vec<String>, (u16, Value)> {
    let Some(items) = body.get("optionIds").and_then(Value::as_array) else {
        return Err(failure(400, "invalid_request", "Send the chosen option ids."));
    };
    let mut ids = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.as_str().map(str::trim).filter(|id| !id.is_empty()) else {
            return Err(failure(400, "invalid_request", "A chosen option id is not valid."));
        };
        if ids.iter().any(|known| known == id) {
            return Err(failure(400, "invalid_request", "Choose each option once."));
        }
        ids.push(id.to_string());
    }
    Ok(ids)
}

fn select(store: &Store, owner: &str, id: &str, body: &Value) -> Result<Value,(u16, Value)> {
    let mut record = load(store, owner, id)?;
    let chosen = requested(body)?;
    if expired(&record) {
        record["status"] = json!("expired");
        record["updatedAt"] = json!(iso_now());
        let _ = store.put(COLLECTION, id, &record);
        return Err(failure(409, "interaction_expired", "That choice has expired."));
    }
    let options = option_ids(&record);
    let saved: Vec<String> = record
        .get("selectedOptionIds")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let status = text_of(&record, "status");
    if status == "selected" {
        if saved.len() == chosen.len() && chosen.iter().all(|id| saved.contains(id)) {
            return Ok(json!({
                "ok": true,
                "alreadySelected": true,
                "selected": selected(&record, &chosen),
                "interaction": view(&record),
            }));
        }
        return Err(failure(409, "interaction_closed", "That choice is already closed."));
    }
    if status != "open" {
        return Err(failure(409, "interaction_closed", "That choice is already closed."));
    }
    let multiple = record.get("multiple").and_then(Value::as_bool).unwrap_or(false);
    if chosen.is_empty() || (!multiple && chosen.len() != 1) {
        return Err(failure(
            400,
            "interaction_invalid_option",
            if multiple {
                "Choose at least one option."
            } else {
                "Choose one option."
            },
        ));
    }
    if chosen.iter().any(|id| !options.contains(id)) {
        return Err(failure(
            400,
            "interaction_invalid_option",
            "One of those options is not on this card.",
        ));
    }
    record["status"] = json!("selected");
    record["selectedOptionIds"] = json!(chosen);
    record["updatedAt"] = json!(iso_now());
    store
        .put(COLLECTION, id, &record)
        .map_err(|error| failure(500, "interaction_failed", &error))?;
    sync(store, &record);
    Ok(json!({
        "ok": true,
        "alreadySelected": false,
        "selected": selected(&record, &chosen),
        "interaction": view(&record),
    }))
}

fn selected(record: &Value, chosen: &[String]) -> Value {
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

fn dismiss(store: &Store, owner: &str, id: &str) -> Result<Value, (u16, Value)> {
    let mut record = load(store, owner, id)?;
    let status = text_of(&record, "status");
    if status == "cancelled" {
        return Ok(json!({
            "ok": true,
            "alreadyCancelled": true,
            "interaction": view(&record),
        }));
    }
    if status != "open" {
        return Err(failure(409, "interaction_closed", "That choice is already closed."));
    }
    record["status"] = json!("cancelled");
    record["updatedAt"] = json!(iso_now());
    store
        .put(COLLECTION, id, &record)
        .map_err(|error| failure(500, "interaction_failed", &error))?;
    sync(store, &record);
    Ok(json!({
        "ok": true,
        "alreadyCancelled": false,
        "interaction": view(&record),
    }))
}

fn sync(store: &Store, record: &Value) {
    let message_id = text_of(record, "messageId");
    let Some(mut message) = store.get("messages", &message_id) else {
        return;
    };
    message["interaction"] = view(record);
    if text_of(record, "status") == "selected" {
        message["choiceAnswer"] = json!({
            "choiceIds": record.get("selectedOptionIds").cloned().unwrap_or_else(|| json!([])),
        });
        message["answerChoicesPending"] = json!(false);
    }
    let _ = store.put("messages", &message_id, &message);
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
        "select" => select(ctx.store, ctx.owner, id, &ctx.body),
        "dismiss" => dismiss(ctx.store, ctx.owner, id),
        _ => return None,
    };
    Some(match result {
        Ok(body) => Reply::ok(body),
        Err((status, body)) => Reply::json(status, body),
    })
}

#[cfg(test)]
mod tests {
    use super::{COLLECTION, dismiss, select};
    use crate::db::Store;
    use serde_json::json;

    fn card(store: &Store, multiple: bool) {
        store
            .put(
                COLLECTION,
                "i1",
                &json!({
                    "id": "i1",
                    "owner": "owner",
                    "messageId": "m1",
                    "sessionId": "s1",
                    "options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}],
                    "multiple": multiple,
                    "status": "open",
                    "selectedOptionIds": []
                }),
            )
            .unwrap();
    }

    #[test]
    fn select_checks_the_card_and_is_idempotent() {
        let store = Store::open_in_memory().unwrap();
        card(&store, false);
        assert!(select(&store, "owner", "i1", &json!({ "optionIds": ["a", "b"] })).is_err());
        let first = select(&store, "owner", "i1", &json!({ "optionIds": ["a"] })).unwrap();
        assert_eq!(first["alreadySelected"], json!(false));
        let again = select(&store, "owner", "i1", &json!({ "optionIds": ["a"] })).unwrap();
        assert_eq!(again["alreadySelected"], json!(true));
        assert_eq!(again["interaction"]["status"], json!("selected"));
        assert!(select(&store, "owner", "i1", &json!({ "optionIds": ["b"] })).is_err());
        assert!(select(&store, "other", "i1", &json!({ "optionIds": ["a"] })).is_err());
    }

    #[test]
    fn dismiss_is_idempotent_and_closes_the_card() {
        let store = Store::open_in_memory().unwrap();
        card(&store, false);
        let first = dismiss(&store, "owner", "i1").unwrap();
        assert_eq!(first["alreadyCancelled"], json!(false));
        let again = dismiss(&store, "owner", "i1").unwrap();
        assert_eq!(again["alreadyCancelled"], json!(true));
        assert!(dismiss(&store, "other", "i1").is_err());
    }
}