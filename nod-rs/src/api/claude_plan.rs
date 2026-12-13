use super::{Ctx, Reply, models_view};
use crate::claude_cli::{self, Account, CliError};
use crate::db::Store;
use crate::server::Live;
use crate::util::uuid;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ATTEMPT_LIFETIME: Duration = Duration::from_secs(600);
const ATTEMPT_LIMIT: usize = 8;
const EXPIRED: &str = "Sign-in expired. Start a new connection.";
const DESKTOP_ONLY: &str = "Claude plan sign-in is available only in the Nod desktop app, on the computer with Claude Code.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Waiting,
    Connected,
    Failed,
}

struct Attempt {
    progress: Progress,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    expires: Instant,
}

static ATTEMPTS: Mutex<Option<HashMap<String, Attempt>>> = Mutex::new(None);

fn with_attempts<T>(apply: impl FnOnce(&mut HashMap<String, Attempt>) -> T) -> T {
    let mut held = ATTEMPTS.lock().unwrap_or_else(|p| p.into_inner());
    apply(held.get_or_insert_with(HashMap::new))
}

fn claude_of(connection: &Value) -> Option<Account> {
    connection.get("claude").and_then(Account::from_json)
}

pub fn is_plan_connection(connection: &Value) -> bool {
    connection.get("provider").and_then(Value::as_str) == Some("anthropic")
        && connection.get("method").and_then(Value::as_str) == Some("subscription")
}

fn model_entry(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "efforts": ["off", "low", "medium", "high"],
        "images": false,
        "contextWindow": 200_000
    })
}

fn plan_models(config_dir: Option<&str>) -> Vec<Value> {
    match claude_cli::picker_models(config_dir) {
        Some(models) => models
            .iter()
            .map(|model| model_entry(&model.id, &model.name))
            .collect(),
        None => [
            ("sonnet", "Claude Sonnet"),
            ("opus", "Claude Opus"),
            ("haiku", "Claude Haiku"),
        ]
        .iter()
        .map(|(id, name)| model_entry(id, name))
        .collect(),
    }
}

pub fn upsert_connection(
    state: &mut Value,
    account: &Account,
    models: Vec<Value>,
    replace: Option<&str>,
) -> String {
    if !state.get("connections").is_some_and(Value::is_array) {
        state["connections"] = json!([]);
    }
    let connections = state["connections"]
        .as_array_mut()
        .expect("connections list");
    let existing = connections.iter_mut().find(|item| {
        is_plan_connection(item)
            && (replace.is_some_and(|id| item.get("id").and_then(Value::as_str) == Some(id))
                || claude_of(item).is_some_and(|saved| {
                    saved.account_id == account.account_id && saved.config_dir == account.config_dir
                }))
    });
    let label = account
        .email
        .clone()
        .unwrap_or_else(|| "Claude account".to_string());
    if let Some(item) = existing {
        item["label"] = json!(label);
        item["status"] = json!("connected");
        item["models"] = Value::Array(models);
        item["claude"] = account.to_json();
        if let Some(object) = item.as_object_mut() {
            object.remove("issue");
        }
        return item["id"].as_str().unwrap_or_default().to_string();
    }
    let id = uuid();
    connections.push(json!({
        "id": id,
        "provider": "anthropic",
        "method": "subscription",
        "label": label,
        "status": "connected",
        "models": models,
        "managed": false,
        "claude": account.to_json()
    }));
    id
}

fn select_when_unset(state: &mut Value, connection_id: &str) {
    let current = state
        .pointer("/selection/connectionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let usable = !current.is_empty()
        && current != super::DEMO_CONNECTION
        && state["connections"].as_array().is_some_and(|list| {
            list.iter()
                .any(|item| item.get("id").and_then(Value::as_str) == Some(current.as_str()))
        });
    if usable {
        return;
    }
    let first = state["connections"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(connection_id))
        })
        .and_then(|item| item.pointer("/models/0/id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if first.is_empty() {
        return;
    }
    state["selection"] = json!({
        "connectionId": connection_id,
        "modelId": first,
        "effort": "high"
    });
}

fn finish_attempt(attempt: &str, progress: Progress, error: Option<String>) {
    with_attempts(|attempts| {
        if let Some(entry) = attempts.get_mut(attempt)
            && !entry.cancel.load(Ordering::SeqCst)
        {
            entry.progress = progress;
            entry.error = error;
        }
    });
}

fn redacted(error: &str) -> String {
    crate::runtime::errors::Redactor::default().redact(error, 400)
}

fn connect(
    store: &Arc<Store>,
    live: &Live,
    attempt: &str,
    result: Result<Account, CliError>,
    replace: Option<&str>,
    cancel: &AtomicBool,
) {
    if cancel.load(Ordering::SeqCst) {
        return;
    }
    let account = match result {
        Ok(account) => account,
        Err(error) => {
            finish_attempt(attempt, Progress::Failed, Some(redacted(&error.message)));
            return;
        }
    };
    let models = plan_models(account.config_dir.as_deref());
    if cancel.load(Ordering::SeqCst) {
        return;
    }
    let mut state = super::models_state(store);
    let id = upsert_connection(&mut state, &account, models, replace);
    select_when_unset(&mut state, &id);
    store.set_setting("models", &state);
    if state
        .pointer("/selection/connectionId")
        .and_then(Value::as_str)
        == Some(id.as_str())
    {
        super::model_check::start(store, &state["selection"]);
    }
    live.broadcast(&json!({ "type": "refresh" }));
    finish_attempt(attempt, Progress::Connected, None);
}

pub fn start(ctx: &Ctx) -> Reply {
    if crate::runtime::mode::server_runtime().is_some() {
        return Reply::error(400, DESKTOP_ONLY);
    }
    let connection_id = ctx
        .body
        .get("connectionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let mut previous = None;
    if let Some(id) = &connection_id {
        let state = super::models_state(ctx.store);
        let found = state["connections"].as_array().and_then(|list| {
            list.iter()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(id.as_str()))
        });
        match found {
            Some(item) if is_plan_connection(item) => previous = claude_of(item),
            _ => return Reply::error(404, "This model connection is unavailable."),
        }
    }
    let attempt = uuid();
    let cancel = Arc::new(AtomicBool::new(false));
    with_attempts(|attempts| {
        attempts.retain(|_, entry| entry.expires > Instant::now());
        for entry in attempts.values() {
            if entry.progress == Progress::Waiting {
                entry.cancel.store(true, Ordering::SeqCst);
            }
        }
        if attempts.len() >= ATTEMPT_LIMIT {
            attempts.clear();
        }
        attempts.insert(
            attempt.clone(),
            Attempt {
                progress: Progress::Waiting,
                error: None,
                cancel: Arc::clone(&cancel),
                expires: Instant::now() + ATTEMPT_LIFETIME,
            },
        );
    });
    let store = Arc::clone(ctx.store);
    let live = Arc::clone(ctx.live);
    let id = attempt.clone();
    std::thread::spawn(move || {
        let result = claude_cli::sign_in(previous.as_ref(), &cancel);
        connect(
            &store,
            &live,
            &id,
            result,
            connection_id.as_deref(),
            &cancel,
        );
    });
    Reply::ok(json!({ "attempt": attempt }))
}

pub fn status(attempt: &str) -> Reply {
    let found = with_attempts(|attempts| {
        attempts
            .get(attempt)
            .filter(|entry| entry.expires > Instant::now())
            .map(|entry| (entry.progress, entry.error.clone()))
    });
    let Some((progress, error)) = found else {
        return Reply::ok(json!({ "status": "failed", "error": EXPIRED }));
    };
    let name = match progress {
        Progress::Waiting => "waiting",
        Progress::Connected => "connected",
        Progress::Failed => "failed",
    };
    let mut body = json!({ "status": name });
    if let Some(error) = error {
        body["error"] = json!(error);
    }
    Reply::ok(body)
}

pub fn cancel(ctx: &Ctx, attempt: &str) -> Reply {
    with_attempts(|attempts| {
        if let Some(entry) = attempts.remove(attempt) {
            entry.cancel.store(true, Ordering::SeqCst);
        }
    });
    Reply::ok(models_view(ctx.store))
}

pub fn mark_reconnect(state: &mut Value, id: &str, reason: &str) {
    if let Some(item) = state["connections"].as_array_mut().and_then(|list| {
        list.iter_mut()
            .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
    }) {
        item["status"] = json!("reconnect");
        item["issue"] = json!({ "reason": reason });
    }
}

pub fn refresh(ctx: &Ctx, id: &str, connection: &Value) -> Reply {
    let mut state = super::models_state(ctx.store);
    let Some(account) = claude_of(connection) else {
        mark_reconnect(
            &mut state,
            id,
            "The Claude plan connection needs to be reconnected.",
        );
        ctx.store.set_setting("models", &state);
        ctx.refresh();
        return Reply::error(
            409,
            "The Claude plan connection needs to be reconnected in Settings > Models.",
        );
    };
    match claude_cli::refresh(&account) {
        Ok(next) => {
            let models = plan_models(next.config_dir.as_deref());
            upsert_connection(&mut state, &next, models, Some(id));
            ctx.store.set_setting("models", &state);
            ctx.refresh();
            Reply::ok(models_view(ctx.store))
        }
        Err(error) => {
            let reason = redacted(&error.message);
            if error.reconnect {
                mark_reconnect(&mut state, id, &reason);
            } else if let Some(item) = state["connections"].as_array_mut().and_then(|list| {
                list.iter_mut()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
            }) {
                item["issue"] = json!({ "reason": reason });
            }
            ctx.store.set_setting("models", &state);
            ctx.refresh();
            Reply::error(if error.reconnect { 409 } else { 502 }, reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(id: &str, email: &str) -> Account {
        Account {
            account_id: id.to_string(),
            email: Some(email.to_string()),
            plan: Some("max".to_string()),
            config_dir: None,
            checked_at: 1,
        }
    }

    #[test]
    fn reconnecting_the_same_account_updates_one_connection() {
        let mut state = json!({ "connections": [] });
        let first = upsert_connection(
            &mut state,
            &account("a", "a@example.test"),
            vec![model_entry("sonnet", "Sonnet")],
            None,
        );
        let again = upsert_connection(
            &mut state,
            &account("a", "a@example.test"),
            vec![model_entry("opus", "Opus")],
            None,
        );
        assert_eq!(first, again);
        assert_eq!(state["connections"].as_array().unwrap().len(), 1);
        assert_eq!(state["connections"][0]["models"][0]["id"], "opus");
        let other = upsert_connection(
            &mut state,
            &account("b", "b@example.test"),
            vec![model_entry("sonnet", "Sonnet")],
            None,
        );
        assert_ne!(first, other);
        assert_eq!(state["connections"].as_array().unwrap().len(), 2);
        assert_eq!(state["connections"][0]["method"], "subscription");
        assert!(state["connections"][0].get("key").is_none());
    }

    #[test]
    fn a_failed_check_flags_the_connection_for_reconnect() {
        let mut state = json!({ "connections": [] });
        let id = upsert_connection(&mut state, &account("a", "a@example.test"), vec![], None);
        mark_reconnect(
            &mut state,
            &id,
            "Claude Code is signed in to a different account.",
        );
        assert_eq!(state["connections"][0]["status"], "reconnect");
        let healed = upsert_connection(
            &mut state,
            &account("a", "a@example.test"),
            vec![],
            Some(&id),
        );
        assert_eq!(healed, id);
        assert_eq!(state["connections"][0]["status"], "connected");
        assert!(state["connections"][0].get("issue").is_none());
    }

    #[test]
    fn an_unknown_or_expired_attempt_reports_failed() {
        let reply = status("missing-attempt");
        assert_eq!(reply.body["status"], "failed");
        assert_eq!(reply.body["error"], EXPIRED);
    }
}
