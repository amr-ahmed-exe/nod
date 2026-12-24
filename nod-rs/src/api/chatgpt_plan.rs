use super::{Ctx, Reply, models_view};
use crate::chatgpt::{
    self, ChatGptCredential, ModelAuthError, RECONNECT_CHATGPT, Service, chatgpt_credential,
};
use crate::db::Store;
use crate::server::Live;
use crate::util::uuid;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use url::Url;

const EXPIRED: &str = "Sign-in expired. Start a new connection.";
const REQUEST_EXPIRED: &str = "This sign-in request has expired. Start a new connection.";
const UNAVAILABLE: &str = "This model connection is unavailable.";
const ATTEMPT_LIFETIME: Duration = Duration::from_secs(600);
const SETTLE_LIMIT: Duration = Duration::from_secs(60);
const CANCEL_LIMIT: Duration = Duration::from_secs(5);
const REFRESH_MARGIN_MS: u64 = 300_000;
const MOST_CONNECTIONS: usize = 80;
const SIGN_INS_SETTING: &str = "model_sign_ins";

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Waiting,
    Completing,
    Connected,
    Failed,
}

type Complete = Box<dyn Fn(&Url) -> Result<(), ModelAuthError> + Send>;

struct Attempt {
    store: usize,
    status: Status,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    complete: Complete,
    expires: Instant,
}

static ATTEMPTS: Mutex<Option<HashMap<String, Attempt>>> = Mutex::new(None);
static STARTING: Mutex<()> = Mutex::new(());
static SIGN_INS: Mutex<()> = Mutex::new(());

fn locked(lock: &'static Mutex<()>) -> MutexGuard<'static, ()> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_attempts<T>(apply: impl FnOnce(&mut HashMap<String, Attempt>) -> T) -> T {
    let mut held = ATTEMPTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    apply(held.get_or_insert_with(HashMap::new))
}

fn store_key(store: &Arc<Store>) -> usize {
    Arc::as_ptr(store) as usize
}

pub fn is_plan_connection(connection: &Value) -> bool {
    connection.get("provider").and_then(Value::as_str) == Some("openai")
        && connection.get("method").and_then(Value::as_str) == Some("subscription")
}

fn id_of(connection: &Value) -> &str {
    connection
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn connection_of(state: &Value, id: &str) -> Option<Value> {
    state["connections"]
        .as_array()?
        .iter()
        .find(|connection| id_of(connection) == id)
        .cloned()
}

fn sign_ins(store: &Store) -> Value {
    let mut saved = store.setting(SIGN_INS_SETTING).unwrap_or_else(|| json!({}));
    if !saved["connections"].is_array() {
        saved["connections"] = json!([]);
    }
    saved
}

fn place(id: &str) -> String {
    super::vault::place(super::vault_key::SIGN_INS, id, "oauthEnc")
}

fn read_credential(store: &Store, id: &str) -> Result<ChatGptCredential, ModelAuthError> {
    let saved = sign_ins(store);
    let plain = saved["connections"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| id_of(entry) == id))
        .and_then(|entry| entry["oauthEnc"].as_str())
        .and_then(|sealed| super::vault::decrypt_secret(&place(id), sealed).ok())
        .unwrap_or_default();
    let credential = chatgpt_credential(&serde_json::from_str(&plain).unwrap_or(Value::Null))?;
    credential.remember();
    Ok(credential)
}

fn write_credential(store: &Store, id: &str, credential: &ChatGptCredential) -> Result<(), String> {
    credential.remember();
    let sealed = super::vault::encrypt_secret(&place(id), &credential.to_json().to_string())?;
    let mut saved = sign_ins(store);
    let entries = saved["connections"].as_array_mut().expect("sign-in list");
    entries.retain(|entry| id_of(entry) != id);
    entries.push(json!({ "id": id, "oauthEnc": sealed }));
    store
        .try_set_setting(SIGN_INS_SETTING, &saved)
        .map_err(|_| "Nod could not save the ChatGPT sign-in.".to_string())
}

fn remove_credential(store: &Store, id: &str) {
    let mut saved = sign_ins(store);
    let entries = saved["connections"].as_array_mut().expect("sign-in list");
    entries.retain(|entry| id_of(entry) != id);
    store.set_setting(SIGN_INS_SETTING, &saved);
}

pub fn forget(store: &Store, id: &str) {
    let _held = locked(&SIGN_INS);
    remove_credential(store, id);
}

fn host_id(store: &Store) -> String {
    let _held = locked(&SIGN_INS);
    let mut saved = sign_ins(store);
    if let Some(host) = saved["hostId"].as_str().filter(|host| !host.is_empty()) {
        return host.to_string();
    }
    let host = uuid();
    saved["hostId"] = json!(host);
    store.set_setting(SIGN_INS_SETTING, &saved);
    host
}

fn redacted(error: &str) -> String {
    crate::runtime::errors::Redactor::default().redact(error, 600)
}

fn flag_reconnect(store: &Store, id: &str, reason: &str) {
    let mut state = super::models_state(store);
    super::claude_plan::mark_reconnect(&mut state, id, reason);
    store.set_setting("models", &state);
}

pub fn access(store: &Store, id: &str) -> Result<String, ModelAuthError> {
    let _held = locked(&SIGN_INS);
    let attention = || ModelAuthError::new(RECONNECT_CHATGPT, true);
    let connection = connection_of(&super::models_state(store), id).ok_or_else(attention)?;
    if connection["status"] == "reconnect" {
        return Err(attention());
    }
    let current = read_credential(store, id).inspect_err(|error| {
        flag_reconnect(store, id, &error.message);
    })?;
    if current.expires > chatgpt::now_ms() + REFRESH_MARGIN_MS {
        return Ok(current.access);
    }
    match chatgpt::refresh(&chatgpt::service(), &current) {
        Ok(next) => {
            write_credential(store, id, &next)
                .map_err(|error| ModelAuthError::new(error, false))?;
            Ok(next.access)
        }
        Err(error) => {
            if error.requires_reconnect {
                flag_reconnect(store, id, &redacted(&error.message));
            }
            Err(error)
        }
    }
}

fn lightest(efforts: &[Value]) -> Option<Value> {
    efforts.first().cloned()
}

fn default_model(models: &[Value]) -> Option<&Value> {
    ["gpt-6.2-sol", "gpt-6-sol", "gpt-6.1-sol"]
        .iter()
        .find_map(|wanted| models.iter().find(|model| model["id"] == *wanted))
        .or_else(|| models.first())
}

fn default_effort(model: &Value) -> Value {
    let efforts = model["efforts"].as_array().cloned().unwrap_or_default();
    ["medium", "high"]
        .iter()
        .find(|wanted| efforts.iter().any(|effort| effort == *wanted))
        .map(|wanted| json!(wanted))
        .or_else(|| lightest(&efforts))
        .unwrap_or_else(|| json!("off"))
}

fn fit_effort(route: &mut Value, id: &str, models: &[Value]) {
    if route["connectionId"] != id {
        return;
    }
    let Some(efforts) = models
        .iter()
        .find(|model| model["id"] == route["modelId"])
        .and_then(|model| model["efforts"].as_array())
    else {
        return;
    };
    if !efforts.contains(&route["effort"])
        && let Some(effort) = lightest(efforts)
    {
        route["effort"] = effort;
    }
}

fn select_default(state: &mut Value, id: &str) -> bool {
    let Some(row) = connection_of(state, id) else {
        return false;
    };
    let models = row["models"].as_array().cloned().unwrap_or_default();
    if let Some(selection) = state.get_mut("selection") {
        fit_effort(selection, id, &models);
    }
    if let Some(routes) = state.get_mut("routes").and_then(Value::as_object_mut) {
        for route in routes.values_mut() {
            fit_effort(route, id, &models);
        }
    }
    let Some(preferred) = default_model(&models) else {
        return false;
    };
    if row["status"] != "connected" || super::account::selection_works(state) {
        return false;
    }
    state["selection"] = json!({
        "connectionId": id,
        "modelId": preferred["id"],
        "effort": default_effort(preferred)
    });
    true
}

fn label_of(credential: &ChatGptCredential) -> String {
    credential
        .email
        .clone()
        .unwrap_or_else(|| "ChatGPT account".to_string())
}

fn save(
    store: &Store,
    credential: &ChatGptCredential,
    replace: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let _held = locked(&SIGN_INS);
    if cancel.load(Ordering::SeqCst) {
        return Err(REQUEST_EXPIRED.to_string());
    }
    let mut state = super::models_state(store);
    if !state["connections"].is_array() {
        state["connections"] = json!([]);
    }
    let rows = state["connections"].as_array().cloned().unwrap_or_default();
    let same_account = |row: &Value| {
        is_plan_connection(row)
            && read_credential(store, id_of(row))
                .is_ok_and(|saved| saved.account_id == credential.account_id)
    };
    let previous = rows
        .iter()
        .find(|row| match replace {
            Some(id) => id_of(row) == id,
            None => same_account(row),
        })
        .cloned();
    if replace.is_some() && previous.is_none() {
        return Err("This model connection was removed. Start a new connection.".to_string());
    }
    let id = previous
        .as_ref()
        .map_or_else(uuid, |row| id_of(row).to_string());
    let duplicates: Vec<String> = rows
        .iter()
        .filter(|row| id_of(row) != id && same_account(row))
        .map(|row| id_of(row).to_string())
        .collect();
    if previous.is_none() && rows.len() - duplicates.len() >= MOST_CONNECTIONS {
        return Err("Remove an unused model connection before adding another.".to_string());
    }
    let working = previous
        .as_ref()
        .is_some_and(|row| row["status"] == "connected");
    let row = json!({
        "id": id,
        "provider": "openai",
        "method": "subscription",
        "label": label_of(credential),
        "models": match &previous {
            Some(previous) if working => previous["models"].clone(),
            _ => json!([]),
        },
        "managed": false,
        "status": if working { "connected" } else { "loading" }
    });
    write_credential(store, &id, credential)?;
    let connections = state["connections"]
        .as_array_mut()
        .expect("connections list");
    connections.retain(|item| !duplicates.iter().any(|duplicate| duplicate == id_of(item)));
    match connections.iter_mut().find(|item| id_of(item) == id) {
        Some(item) => *item = row,
        None => connections.push(row),
    }
    if let Some(selected) = state["selection"]["connectionId"].as_str()
        && duplicates.iter().any(|duplicate| duplicate == selected)
    {
        state["selection"]["connectionId"] = json!(id);
    }
    for duplicate in &duplicates {
        remove_credential(store, duplicate);
    }
    store.set_setting("models", &state);
    Ok(id)
}

fn update_catalog(
    store: &Arc<Store>,
    service: &Service,
    id: &str,
    cancel: &AtomicBool,
) -> Result<(), ModelAuthError> {
    let changed = || {
        ModelAuthError::new(
            "This model connection changed. Refresh its models again.",
            false,
        )
    };
    let snapshot = connection_of(&super::models_state(store), id)
        .ok_or_else(|| ModelAuthError::new(UNAVAILABLE, false))?;
    let credential = read_credential(store, id)?;
    let models = match chatgpt::catalog(service, &credential) {
        Ok(models) if !models.is_empty() => models,
        Ok(_) => {
            return Err(ModelAuthError::new(
                "This connection has no supported models.",
                false,
            ));
        }
        Err(error) => {
            if error.requires_reconnect {
                flag_reconnect(store, id, &error.message);
            }
            return Err(error);
        }
    };
    let _held = locked(&SIGN_INS);
    let mut state = super::models_state(store);
    if cancel.load(Ordering::SeqCst) || connection_of(&state, id) != Some(snapshot) {
        return Err(changed());
    }
    let choices: Vec<Value> = models
        .iter()
        .map(super::account::model_choice_json)
        .collect();
    if let Some(row) = state["connections"]
        .as_array_mut()
        .and_then(|rows| rows.iter_mut().find(|row| id_of(row) == id))
    {
        row["models"] = Value::Array(choices);
        row["status"] = json!("connected");
        row["label"] = json!(label_of(&credential));
        if let Some(object) = row.as_object_mut() {
            object.remove("issue");
        }
    }
    let selected = select_default(&mut state, id);
    store.set_setting("models", &state);
    if selected {
        super::model_check::start(store, &state["selection"]);
    }
    Ok(())
}

fn settle(attempt: &str, status: Status, error: Option<String>) {
    with_attempts(|attempts| {
        if let Some(entry) = attempts.get_mut(attempt)
            && !entry.cancel.load(Ordering::SeqCst)
        {
            entry.status = status;
            entry.error = error;
        }
    });
}

struct Finish {
    store: Arc<Store>,
    live: Arc<Live>,
    service: Service,
    attempt: String,
    connection_id: Option<String>,
    cancel: Arc<AtomicBool>,
}

impl Finish {
    fn run(&self, result: Result<ChatGptCredential, ModelAuthError>) {
        let saved = result
            .map_err(|error| error.message)
            .and_then(|credential| {
                save(
                    &self.store,
                    &credential,
                    self.connection_id.as_deref(),
                    &self.cancel,
                )
            });
        match saved {
            Ok(id) => {
                let error = update_catalog(&self.store, &self.service, &id, &self.cancel)
                    .err()
                    .map(|error| redacted(&error.message));
                settle(&self.attempt, Status::Connected, error);
                self.live.broadcast(&json!({ "type": "refresh" }));
            }
            Err(error) => settle(&self.attempt, Status::Failed, Some(redacted(&error))),
        }
    }
}

fn wait_for(done: &AtomicBool, limit: Duration) {
    let began = Instant::now();
    while !done.load(Ordering::SeqCst) && began.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn cancel_attempt(attempt: &str) -> bool {
    let Some(entry) = with_attempts(|attempts| attempts.remove(attempt)) else {
        return false;
    };
    entry.cancel.store(true, Ordering::SeqCst);
    wait_for(&entry.done, CANCEL_LIMIT);
    true
}

pub fn start(ctx: &Ctx) -> Reply {
    let _starting = locked(&STARTING);
    let connection_id = ctx
        .body
        .get("connectionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let mut previous = None;
    if let Some(id) = &connection_id {
        match connection_of(&super::models_state(ctx.store), id) {
            Some(connection) if is_plan_connection(&connection) => {
                previous = read_credential(ctx.store, id).ok();
            }
            _ => return Reply::error(404, UNAVAILABLE),
        }
    }
    let store_key = store_key(ctx.store);
    let superseded: Vec<String> = with_attempts(|attempts| {
        attempts.retain(|_, entry| entry.expires > Instant::now());
        attempts
            .iter()
            .filter(|(_, entry)| {
                entry.store == store_key
                    && matches!(entry.status, Status::Waiting | Status::Completing)
            })
            .map(|(attempt, _)| attempt.clone())
            .collect()
    });
    for attempt in superseded {
        cancel_attempt(&attempt);
    }
    let service = chatgpt::service();
    let cancel = Arc::new(AtomicBool::new(false));
    let flow = match chatgpt::sign_in(
        service.clone(),
        Arc::clone(&cancel),
        &host_id(ctx.store),
        previous.as_ref(),
    ) {
        Ok(flow) => flow,
        Err(error) => return Reply::error(500, error.message),
    };
    let done = Arc::new(AtomicBool::new(false));
    let attempt = flow.state.clone();
    with_attempts(|attempts| {
        attempts.insert(
            attempt.clone(),
            Attempt {
                store: store_key,
                status: Status::Waiting,
                error: None,
                cancel: Arc::clone(&cancel),
                done: Arc::clone(&done),
                complete: Box::new(flow.completer()),
                expires: Instant::now() + ATTEMPT_LIFETIME,
            },
        );
    });
    let finish = Finish {
        store: Arc::clone(ctx.store),
        live: Arc::clone(ctx.live),
        service,
        attempt: attempt.clone(),
        connection_id,
        cancel,
    };
    let url = flow.url;
    let result = flow.result;
    std::thread::spawn(move || {
        if let Ok(result) = result.recv() {
            finish.run(result);
        }
        done.store(true, Ordering::SeqCst);
    });
    Reply::ok(json!({ "url": url, "attempt": attempt }))
}

pub fn status(attempt: &str) -> Option<Reply> {
    let (status, error, expires) = with_attempts(|attempts| {
        attempts
            .get(attempt)
            .map(|entry| (entry.status, entry.error.clone(), entry.expires))
    })?;
    if expires < Instant::now() {
        return Some(Reply::ok(json!({ "status": "failed", "error": EXPIRED })));
    }
    let name = match status {
        Status::Waiting | Status::Completing => "waiting",
        Status::Connected => "connected",
        Status::Failed => "failed",
    };
    let mut body = json!({ "status": name });
    if let Some(error) = error {
        body["error"] = json!(error);
    }
    Some(Reply::ok(body))
}

pub fn cancel(ctx: &Ctx, attempt: &str) -> Option<Reply> {
    cancel_attempt(attempt).then(|| Reply::ok(models_view(ctx.store)))
}

pub fn complete(ctx: &Ctx) -> Reply {
    let Some(callback) = ctx
        .body
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| url.len() <= 64_000)
        .and_then(|url| Url::parse(url.trim()).ok())
    else {
        return Reply::error(400, "Paste the whole address your browser ended up on.");
    };
    let attempt = callback
        .query_pairs()
        .find(|(name, _)| name == "state")
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default();
    let store = store_key(ctx.store);
    let claimed = with_attempts(|attempts| {
        let entry = attempts.get_mut(&attempt).filter(|entry| {
            entry.store == store
                && entry.status == Status::Waiting
                && entry.expires > Instant::now()
        })?;
        entry.status = Status::Completing;
        Some(((entry.complete)(&callback), Arc::clone(&entry.done)))
    });
    let Some((accepted, done)) = claimed else {
        return Reply::error(400, REQUEST_EXPIRED);
    };
    if let Err(error) = accepted {
        cancel_attempt(&attempt);
        return Reply::error(400, error.message);
    }
    wait_for(&done, SETTLE_LIMIT);
    let failure = with_attempts(|attempts| match attempts.get(&attempt) {
        Some(entry) if entry.status == Status::Connected => None,
        Some(entry) => Some(entry.error.clone()),
        None => Some(None),
    });
    match failure {
        None => Reply::ok(models_view(ctx.store)),
        Some(error) => Reply::error(
            400,
            error.unwrap_or_else(|| "Sign-in failed. Start a new connection.".to_string()),
        ),
    }
}

pub fn refresh(ctx: &Ctx, id: &str) -> Reply {
    let outcome = access(ctx.store, id)
        .and_then(|_| update_catalog(ctx.store, &chatgpt::service(), id, &AtomicBool::new(false)));
    let reply = match outcome {
        Ok(()) => Reply::ok(models_view(ctx.store)),
        Err(error) => {
            let reason = redacted(&error.message);
            if !error.requires_reconnect {
                let mut state = super::models_state(ctx.store);
                if let Some(row) = state["connections"]
                    .as_array_mut()
                    .and_then(|rows| rows.iter_mut().find(|row| id_of(row) == id))
                {
                    row["issue"] = json!({ "reason": reason });
                    ctx.store.set_setting("models", &state);
                }
            }
            Reply::error(if error.requires_reconnect { 409 } else { 502 }, reason)
        }
    };
    ctx.refresh();
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chatgpt::fake::{OpenAi, token};

    const TOKEN_PATH: &str = "/api/accounts/oauth/token";

    struct Nod {
        store: Arc<Store>,
        live: Arc<Live>,
        runtime: Arc<crate::runtime::RuntimeManager>,
    }

    impl Nod {
        fn new() -> Self {
            let live = Arc::new(Live::default());
            let store = Arc::new(Store::open_in_memory().unwrap());
            store.set_setting(
                "models",
                &json!({
                    "connections": [{
                        "id": "local",
                        "provider": "compatible",
                        "status": "connected",
                        "models": [{ "id": "m", "efforts": ["off"] }]
                    }],
                    "selection": { "connectionId": "local", "modelId": "m", "effort": "off" }
                }),
            );
            Self {
                store,
                runtime: crate::runtime::RuntimeManager::new(Arc::clone(&live)),
                live,
            }
        }

        fn call(&self, method: &'static str, path: &str, body: Value) -> Reply {
            crate::api::account::handle(&Ctx {
                method,
                path,
                query: &HashMap::new(),
                body_bytes: &[],
                body,
                content_type: "application/json",
                store: &self.store,
                live: &self.live,
                runtime: &self.runtime,
                owner: crate::api::OWNER,
            })
            .unwrap()
        }

        fn sign_in(&self, body: Value) -> (String, url::Url) {
            let reply = self.call("POST", "/api/models/oauth", body);
            assert_eq!(reply.status, 200, "{}", reply.body);
            let url = Url::parse(reply.body["url"].as_str().unwrap()).unwrap();
            let redirect = url
                .query_pairs()
                .find(|(name, _)| name == "redirect_uri")
                .unwrap()
                .1
                .into_owned();
            (
                reply.body["attempt"].as_str().unwrap().to_string(),
                Url::parse(&redirect).unwrap(),
            )
        }

        fn status_of(&self, attempt: &str) -> Value {
            let path = format!("/api/models/oauth/status/{attempt}");
            self.call("GET", &path, Value::Null).body
        }

        fn connect(&self) -> String {
            let (attempt, redirect) = self.sign_in(json!({ "provider": "openai" }));
            let pasted = format!("{redirect}?state={attempt}&code=c&client_id=fixture-client");
            let reply = self.call(
                "POST",
                "/api/models/oauth/complete",
                json!({ "url": pasted }),
            );
            assert_eq!(reply.status, 200, "{}", reply.body);
            assert_eq!(self.status_of(&attempt)["status"], "connected");
            std::net::TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).unwrap_err();
            self.plan()["id"].as_str().unwrap().to_string()
        }

        fn plan(&self) -> Value {
            crate::api::models_state(&self.store)["connections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|connection| is_plan_connection(connection))
                .cloned()
                .unwrap_or(Value::Null)
        }

        fn expire(&self, id: &str) {
            let mut credential = read_credential(&self.store, id).unwrap();
            credential.expires = 1;
            write_credential(&self.store, id, &credential).unwrap();
        }
    }

    fn openai(refresh: (u16, &'static str)) -> OpenAi {
        let openai = OpenAi::start(move |request| {
            if request.path == "/v1/models" {
                let models = json!({ "models": [{ "slug": "gpt-6.1-sol" }] });
                return (200, models.to_string());
            }
            if request.form("grant_type") == "refresh_token" {
                std::thread::sleep(Duration::from_millis(200));
                return match refresh {
                    (200, access) => (200, token(access, "rotated-refresh", None)),
                    (status, body) => (status, body.to_string()),
                };
            }
            (
                200,
                token("fixture-access-token", "fixture-refresh", Some("valid")),
            )
        });
        chatgpt::use_service(openai.service.clone());
        openai
    }

    #[test]
    fn a_pasted_callback_connects_the_plan_and_no_token_leaves_the_server() {
        let _openai = openai((200, "unused"));
        let nod = Nod::new();
        let id = nod.connect();
        let plan = nod.plan();
        assert_eq!(plan["status"], "connected");
        assert_eq!(plan["label"], "owner@example.test");
        assert_eq!(plan["models"][0]["id"], "gpt-6.1-sol");
        let id_token = crate::chatgpt::fake::fixtures()["valid"]
            .as_str()
            .unwrap()
            .to_string();
        let mut seen = format!(
            "{}{}",
            nod.store.setting("models").unwrap(),
            models_view(&nod.store)
        );
        let sign_ins = nod.store.setting(SIGN_INS_SETTING).unwrap().to_string();
        if cfg!(windows) {
            seen.push_str(&sign_ins);
        }
        for secret in ["fixture-access-token", "fixture-refresh", id_token.as_str()] {
            assert!(!seen.contains(secret), "{secret}");
        }
        assert_eq!(nod.connect(), id);

        let path = format!("/api/models/connections/{id}");
        assert_eq!(nod.call("DELETE", &path, Value::Null).status, 200);
        assert!(read_credential(&nod.store, &id).is_err());
    }

    #[test]
    fn two_requests_refresh_an_expired_token_once() {
        let openai = openai((200, "next-access"));
        let nod = Nod::new();
        let id = nod.connect();
        nod.expire(&id);
        std::thread::scope(|scope| {
            let service = openai.service.clone();
            let other = scope.spawn(|| {
                chatgpt::use_service(service);
                access(&nod.store, &id)
            });
            assert_eq!(access(&nod.store, &id).unwrap(), "next-access");
            assert_eq!(other.join().unwrap().unwrap(), "next-access");
        });
        let refreshes = openai
            .requests(TOKEN_PATH)
            .iter()
            .filter(|request| request.form("grant_type") == "refresh_token")
            .count();
        assert_eq!(refreshes, 1);
        assert_eq!(
            read_credential(&nod.store, &id).unwrap().refresh,
            "rotated-refresh"
        );
    }

    #[test]
    fn a_refused_refresh_marks_the_connection_until_the_owner_signs_in_again() {
        let openai = openai((401, r#"{"error":"invalid_grant"}"#));
        let nod = Nod::new();
        let id = nod.connect();
        nod.expire(&id);
        assert!(access(&nod.store, &id).unwrap_err().requires_reconnect);
        assert_eq!(nod.plan()["status"], "reconnect");
        assert_eq!(nod.plan()["issue"]["reason"], RECONNECT_CHATGPT);
        let asked = openai.requests(TOKEN_PATH).len();
        assert!(access(&nod.store, &id).unwrap_err().requires_reconnect);
        assert_eq!(openai.requests(TOKEN_PATH).len(), asked);
        nod.sign_in(json!({ "provider": "openai", "connectionId": id }));
    }

    #[test]
    fn a_new_or_canceled_sign_in_closes_the_pending_one() {
        let _openai = openai((200, "unused"));
        let nod = Nod::new();
        let closed = |redirect: &Url| {
            std::net::TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).is_err()
        };
        let (first, first_redirect) = nod.sign_in(json!({ "provider": "openai" }));
        let (second, second_redirect) = nod.sign_in(json!({ "provider": "openai" }));
        assert!(closed(&first_redirect));
        assert_eq!(nod.status_of(&first)["status"], "failed");
        assert_eq!(nod.status_of(&second)["status"], "waiting");
        let stale = format!("{first_redirect}?state={first}&code=c&client_id=fixture-client");
        let reply = nod.call(
            "POST",
            "/api/models/oauth/complete",
            json!({ "url": stale }),
        );
        assert_eq!(reply.status, 400);
        let path = format!("/api/models/oauth/{second}");
        assert_eq!(nod.call("DELETE", &path, Value::Null).status, 200);
        assert!(closed(&second_redirect));
        assert!(nod.plan().is_null());
    }
}
