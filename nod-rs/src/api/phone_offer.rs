use super::{Ctx, Reply};
use crate::db::Store;
use crate::util::iso_now;
use serde_json::{Value, json};

const SETTING: &str = "phone_offer";

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.method == "POST" && ctx.path == "/api/phone-offer" {
        return Some(answer(ctx));
    }
    None
}

fn state(store: &Store) -> Value {
    store
        .setting(SETTING)
        .unwrap_or_else(|| json!({ "dismissed": false, "turnId": Value::Null }))
}

fn enabled(store: &Store, key: &str) -> Option<Value> {
    let document = store.setting(key)?;
    if document.get("enabled").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    Some(document)
}

fn linked(document: &Value, key: &str) -> bool {
    document
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

fn telegram_connected(store: &Store) -> Option<bool> {
    let document = enabled(store, "channel_telegram")?;
    let linked = linked(&document, "allowedUserId") || linked(&document, "pairedUser");
    let mode = document
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("polling");
    let available = mode != "webhook"
        || document
            .get("webhookStatus")
            .and_then(Value::as_str)
            .is_some_and(|value| value == "registered");
    Some(available && linked)
}

fn whatsapp_connected(store: &Store) -> Option<bool> {
    let document = enabled(store, "channel_whatsapp")?;
    let linked = linked(&document, "allowedNumber");
    let available = document
        .get("connectionState")
        .and_then(Value::as_str)
        .is_none_or(|value| value == "connected");
    Some(available && linked)
}

pub fn offer(store: &Store) -> Option<Value> {
    let saved = state(store);
    if saved
        .get("dismissed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        clear_turn(store);
        return None;
    }
    let telegram = telegram_connected(store);
    let whatsapp = whatsapp_connected(store);
    if telegram.is_none() && whatsapp.is_none() {
        clear_turn(store);
        return None;
    }
    if telegram == Some(true) || whatsapp == Some(true) {
        clear_turn(store);
        return None;
    }
    let mut channels = Vec::new();
    if telegram == Some(false) {
        channels.push(json!("telegram"));
    }
    if whatsapp == Some(false) {
        channels.push(json!("whatsapp"));
    }
    if channels.is_empty() {
        clear_turn(store);
        return None;
    }
    Some(json!({ "channels": channels }))
}

fn clear_turn(store: &Store) {
    let mut saved = state(store);
    if saved.get("turnId").is_some_and(|turn| !turn.is_null()) {
        saved["turnId"] = Value::Null;
        saved["updatedAt"] = json!(iso_now());
        store.set_setting(SETTING, &saved);
    }
}

pub fn pending(store: &Store) -> Option<Value> {
    let mut pending = offer(store)?;
    let saved = state(store);
    let turn_id = saved
        .get("turnId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if turn_id.is_empty() || !store.exists("turns", &turn_id) {
        return None;
    }
    pending["turnId"] = json!(turn_id);
    Some(pending)
}

fn started_by_owner(store: &Store, turn_id: &str) -> bool {
    let mut current = turn_id.to_string();
    for _ in 0..200 {
        let Some(turn) = store.get("turns", &current) else {
            return false;
        };
        let parent = turn
            .get("parentTurnId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if parent.is_empty() {
            return turn.get("source").and_then(Value::as_str) == Some("user");
        }
        current = parent;
    }
    false
}

pub fn remember(store: &Store, turn_id: &str) {
    if turn_id.is_empty() || offer(store).is_none() || !started_by_owner(store, turn_id) {
        return;
    }
    let mut saved = state(store);
    saved["turnId"] = json!(turn_id);
    saved["updatedAt"] = json!(iso_now());
    store.set_setting(SETTING, &saved);
}

fn answer(ctx: &Ctx) -> Reply {
    let choice = ctx
        .body
        .get("choice")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if !matches!(choice, "telegram" | "whatsapp" | "not_now") {
        return Reply::error(400, "Choose Telegram, WhatsApp or not now.");
    }
    let mut saved = state(ctx.store);
    let dismissed = saved
        .get("dismissed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || choice == "not_now";
    saved["dismissed"] = json!(dismissed);
    saved["turnId"] = Value::Null;
    saved["updatedAt"] = json!(iso_now());
    ctx.store.set_setting(SETTING, &saved);
    ctx.refresh();
    Reply::ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::{offer, pending, remember, state};
    use crate::api::{Ctx, Reply, dispatch, seed};
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use crate::util::iso_now;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn channel(store: &Store, provider: &str, linked: bool) {
        let document = match provider {
            "telegram" => json!({
                "provider": "telegram",
                "enabled": true,
                "mode": "polling",
                "allowedUserId": if linked { json!("owner") } else { Value::Null }
            }),
            _ => json!({
                "provider": "whatsapp",
                "enabled": true,
                "connectionState": "connected",
                "allowedNumber": if linked { json!("20100000000") } else { Value::Null }
            }),
        };
        store.set_setting(&format!("channel_{provider}"), &document);
    }

    fn turn(store: &Store, id: &str, source: &str, parent: Option<&str>) {
        store
            .put(
                "turns",
                id,
                &json!({
                    "id": id,
                    "threadId": "thread-1",
                    "status": "succeeded",
                    "source": source,
                    "parentTurnId": parent,
                    "createdAt": iso_now()
                }),
            )
            .unwrap();
    }

    fn post(store: &Arc<Store>, path: &str, body: Value) -> Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        dispatch(&Ctx {
            method: "POST",
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        })
    }

    #[test]
    fn an_enabled_channel_that_is_not_linked_is_offered() {
        let store = Store::open_in_memory().unwrap();
        assert!(offer(&store).is_none());
        channel(&store, "telegram", false);
        assert_eq!(offer(&store).unwrap()["channels"], json!(["telegram"]));
        channel(&store, "whatsapp", false);
        assert_eq!(
            offer(&store).unwrap()["channels"],
            json!(["telegram", "whatsapp"])
        );
        channel(&store, "telegram", true);
        assert!(offer(&store).is_none());
        channel(&store, "telegram", false);
        channel(&store, "whatsapp", true);
        assert!(offer(&store).is_none());
    }

    #[test]
    fn not_now_dismisses_every_later_offer() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        channel(&store, "telegram", false);
        turn(&store, "turn-1", "user", None);
        remember(&store, "turn-1");
        assert_eq!(pending(&store).unwrap()["turnId"], json!("turn-1"));
        let reply = post(&store, "/api/phone-offer", json!({ "choice": "not_now" }));
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(reply.body, json!({ "ok": true }));
        assert!(offer(&store).is_none());
        assert!(pending(&store).is_none());
        assert_eq!(state(&store)["dismissed"], json!(true));
    }

    #[test]
    fn choosing_a_channel_keeps_the_offer_for_later() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        channel(&store, "telegram", false);
        turn(&store, "turn-1", "user", None);
        remember(&store, "turn-1");
        let reply = post(&store, "/api/phone-offer", json!({ "choice": "telegram" }));
        assert_eq!(reply.status, 200);
        assert!(pending(&store).is_none());
        assert_eq!(offer(&store).unwrap()["channels"], json!(["telegram"]));
    }

    #[test]
    fn a_schedule_that_started_itself_is_not_remembered() {
        let store = Store::open_in_memory().unwrap();
        channel(&store, "telegram", false);
        turn(&store, "schedule-turn", "schedule", None);
        remember(&store, "schedule-turn");
        assert!(pending(&store).is_none());
        turn(&store, "user-turn", "user", Some("schedule-turn"));
        remember(&store, "user-turn");
        assert!(pending(&store).is_none());
    }

    #[test]
    fn a_new_schedule_response_carries_the_phone_offer() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        channel(&store, "telegram", false);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        let reply = dispatch(&Ctx {
            method: "POST",
            path: "/api/schedules",
            query: &query,
            body: json!({
                "title": "Daily",
                "prompt": "Summarize the day",
                "kind": "recurring",
                "cron": "0 8 * * *"
            }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        });
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(reply.body["phoneOffer"]["channels"], json!(["telegram"]));
    }

    #[test]
    fn linking_the_channel_clears_a_saved_offer() {
        let store = Store::open_in_memory().unwrap();
        channel(&store, "telegram", false);
        turn(&store, "turn-1", "user", None);
        remember(&store, "turn-1");
        assert!(pending(&store).is_some());
        channel(&store, "telegram", true);
        assert!(offer(&store).is_none());
        assert!(state(&store)["turnId"].is_null());
        assert!(pending(&store).is_none());
    }

    #[test]
    fn an_invalid_choice_is_refused() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let reply = post(&store, "/api/phone-offer", json!({ "choice": "signal" }));
        assert_eq!(reply.status, 400);
        assert!(pending(&store).is_none());
    }
}
