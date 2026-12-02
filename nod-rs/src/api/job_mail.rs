use super::{Ctx, Reply};
use crate::db::Store;
use crate::util::iso_now;
use serde_json::{Value, json};

const SETTING: &str = "job_mail";

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    match (ctx.method, ctx.path) {
        ("GET", "/api/jobs/mail") => Some(Reply::ok(view(ctx.store))),
        ("PUT", "/api/jobs/mail") => Some(put(ctx)),
        _ => None,
    }
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn state(store: &Store) -> Value {
    store.setting(SETTING).unwrap_or_else(|| {
        json!({
            "account": Value::Null,
            "scheduleId": Value::Null,
            "revision": 0,
            "offeredAt": Value::Null,
            "reportOfferedAt": Value::Null,
            "run": Value::Null
        })
    })
}

fn accounts(store: &Store) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for app in store.all("apps") {
        if text_of(&app, "slug") != "gmail" || text_of(&app, "status") != "connected" {
            continue;
        }
        let id = text_of(&app, "connectionId");
        if id.is_empty() || out.iter().any(|entry| text_of(entry, "id") == id) {
            continue;
        }
        let address = [text_of(&app, "accountEmail"), text_of(&app, "accountName")]
            .into_iter()
            .find(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "Gmail".to_string());
        out.push(json!({ "id": id, "address": address }));
    }
    out
}

fn find_account(accounts: &[Value], id: &str) -> Option<Value> {
    accounts
        .iter()
        .find(|entry| text_of(entry, "id") == id)
        .cloned()
}

fn schedule(store: &Store, id: &str) -> Value {
    if id.is_empty() {
        return Value::Null;
    }
    let Some(row) = store.get("schedules", id) else {
        return Value::Null;
    };
    json!({
        "id": text_of(&row, "id"),
        "title": text_of(&row, "title"),
        "enabled": row.get("enabled").and_then(Value::as_bool).unwrap_or(false)
    })
}

fn last_run(state: &Value) -> Value {
    let Some(run) = state.get("run").filter(|value| value.is_object()) else {
        return Value::Null;
    };
    let at = text_of(run, "at");
    if at.is_empty() {
        return Value::Null;
    }
    let counts = run
        .get("counts")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let reasons = run
        .get("reasons")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    json!({ "at": at, "counts": counts, "reasons": reasons })
}

fn view(store: &Store) -> Value {
    let saved = state(store);
    let accounts = accounts(store);
    let chosen_id = text_of(&saved, "account");
    let chosen = if chosen_id.is_empty() {
        None
    } else {
        find_account(&accounts, &chosen_id)
    };
    let schedule = schedule(store, &text_of(&saved, "scheduleId"));
    let account_gone = !chosen_id.is_empty() && chosen.is_none();
    json!({
        "accounts": accounts,
        "account": chosen.unwrap_or(Value::Null),
        "accountGone": account_gone,
        "schedule": schedule,
        "revision": saved.get("revision").and_then(Value::as_i64).unwrap_or(0),
        "lastRun": last_run(&saved)
    })
}

fn put(ctx: &Ctx) -> Reply {
    let Some(object) = ctx.body.as_object() else {
        return Reply::error(400, "Send the job mail settings as an object.");
    };
    const KEYS: [&str; 2] = ["account", "revision"];
    if let Some(key) = object.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Reply::error(400, format!("Unknown job mail field '{key}'."));
    }
    let account = match object.get("account") {
        Some(Value::Null) => None,
        Some(Value::String(value)) => {
            let value = value.trim();
            if value.is_empty() || value.chars().count() > 200 {
                return Reply::error(400, "Choose one of the connected Gmail accounts.");
            }
            Some(value.to_string())
        }
        _ => return Reply::error(400, "Choose one of the connected Gmail accounts."),
    };
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "Send the job mail revision.");
    };
    if revision < 0 {
        return Reply::error(400, "Choose one of the connected Gmail accounts.");
    }
    let mut saved = state(ctx.store);
    let current = saved.get("revision").and_then(Value::as_i64).unwrap_or(0);
    if revision != current {
        return Reply::error(
            409,
            "The job mail settings changed since you loaded them. Reload them, then choose again.",
        );
    }
    if let Some(id) = account.as_deref()
        && find_account(&accounts(ctx.store), id).is_none()
    {
        return Reply::error(
            404,
            "That isn't one of the owner's connected Gmail accounts. Use an id from mail_status accounts.",
        );
    }
    saved["account"] = account.map(|value| json!(value)).unwrap_or(Value::Null);
    saved["revision"] = json!(current + 1);
    saved["updatedAt"] = json!(iso_now());
    ctx.store.set_setting(SETTING, &saved);
    ctx.live.notify("jobs");
    ctx.refresh();
    Reply::ok(view(ctx.store))
}

#[cfg(test)]
mod tests {
    use super::SETTING;
    use crate::api::{Ctx, Reply, dispatch, seed};
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use crate::util::iso_now;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn app(store: &Store, id: &str, slug: &str, status: &str, name: &str) {
        store
            .put(
                "apps",
                id,
                &json!({
                    "id": id,
                    "connectionId": id,
                    "slug": slug,
                    "status": status,
                    "accountName": name
                }),
            )
            .unwrap();
    }

    fn send(store: &Arc<Store>, method: &str, body: Value) -> Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        dispatch(&Ctx {
            method,
            path: "/api/jobs/mail",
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
    fn the_mail_page_starts_with_no_account_or_schedule() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let reply = send(&store, "GET", Value::Null);
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(
            reply.body,
            json!({
                "accounts": [],
                "account": null,
                "accountGone": false,
                "schedule": null,
                "revision": 0,
                "lastRun": null
            })
        );
    }

    #[test]
    fn only_connected_gmail_accounts_are_listed() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        app(&store, "g1", "gmail", "connected", "owner@example.com");
        app(&store, "g2", "gmail", "disconnected", "old@example.com");
        app(&store, "o1", "outlook", "connected", "owner@outlook.com");
        let reply = send(&store, "GET", Value::Null);
        assert_eq!(
            reply.body["accounts"],
            json!([{ "id": "g1", "address": "owner@example.com" }])
        );
        assert_eq!(reply.body["account"], Value::Null);
        assert_eq!(reply.body["accountGone"], json!(false));
    }

    #[test]
    fn choosing_an_account_is_revision_checked() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        app(&store, "g1", "gmail", "connected", "one@example.com");
        app(&store, "g2", "gmail", "connected", "two@example.com");
        let first = send(&store, "PUT", json!({ "account": "g2", "revision": 0 }));
        assert_eq!(first.status, 200, "{:?}", first.body);
        assert_eq!(first.body["account"]["id"], json!("g2"));
        assert_eq!(first.body["revision"], json!(1));
        let shown = send(&store, "GET", Value::Null);
        assert_eq!(shown.body["account"]["address"], json!("two@example.com"));

        let stale = send(&store, "PUT", json!({ "account": "g1", "revision": 0 }));
        assert_eq!(stale.status, 409);
        let missing = send(&store, "PUT", json!({ "account": "gone", "revision": 1 }));
        assert_eq!(missing.status, 404);
        let cleared = send(&store, "PUT", json!({ "account": null, "revision": 1 }));
        assert_eq!(cleared.status, 200);
        assert_eq!(cleared.body["account"], Value::Null);
        assert_eq!(cleared.body["revision"], json!(2));
    }

    #[test]
    fn malformed_account_changes_are_refused() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        for body in [
            json!({ "account": "", "revision": 0 }),
            json!({ "account": "g1" }),
            json!({ "account": "g1", "revision": -1 }),
            json!({ "account": "g1", "revision": 0, "extra": true }),
            json!([]),
        ] {
            assert_eq!(send(&store, "PUT", body).status, 400);
        }
    }

    #[test]
    fn the_mail_page_reports_the_schedule_and_the_last_run() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        store
            .put(
                "schedules",
                "s1",
                &json!({
                    "id": "s1",
                    "title": "Job mail",
                    "kind": "recurring",
                    "enabled": true
                }),
            )
            .unwrap();
        store.set_setting(
            SETTING,
            &json!({
                "account": "gone",
                "scheduleId": "s1",
                "revision": 4,
                "run": {
                    "at": iso_now(),
                    "counts": { "emails": 2, "accepted": 1 },
                    "reasons": ["Two LinkedIn accept emails."]
                }
            }),
        );
        let reply = send(&store, "GET", Value::Null);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body["account"], Value::Null);
        assert_eq!(reply.body["accountGone"], json!(true));
        assert_eq!(reply.body["revision"], json!(4));
        assert_eq!(
            reply.body["schedule"],
            json!({ "id": "s1", "title": "Job mail", "enabled": true })
        );
        assert_eq!(reply.body["lastRun"]["counts"]["accepted"], json!(1));
        assert_eq!(
            reply.body["lastRun"]["reasons"],
            json!(["Two LinkedIn accept emails."])
        );
    }
}
