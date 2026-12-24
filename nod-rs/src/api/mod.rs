pub mod account;
mod action_ledger;
mod app_card;
pub mod app_files;
mod approval_reply;
pub mod approvals;
pub mod apps;
pub mod artifacts;
mod avatar;
#[cfg(any(feature = "desktop", test))]
mod backups;
mod bot_migration;
mod bot_pass;
mod bot_themes;
pub mod bot_tool;
mod bot_view;
pub mod bots;
pub mod browser;
mod browser_files;
mod browser_handoff;
mod browser_run;
mod browser_texts;
mod card_text;
pub mod channels;
pub mod chat;
pub mod chatgpt_plan;
pub mod chrome_browser;
mod chrome_redact;
pub mod chrome_tool;
pub mod claude_plan;
pub mod cli_delegate;
mod compaction;
pub mod computer_command;
pub mod computer_use;
mod delegation;
pub mod devices;
mod document_format;
pub mod ego_browser;
pub mod feedback;
#[cfg(feature = "desktop")]
pub mod file_save;
pub mod interactions;
pub mod job_accepts;
pub mod job_apply;
pub mod job_companies;
pub mod job_events;
pub mod job_helper;
pub mod job_import;
pub mod job_mail;
pub mod job_mail_scan;
pub mod job_openings;
pub mod job_postings;
pub mod job_records;
pub mod job_report;
pub mod job_scan_filters;
pub mod job_sources;
pub mod job_status;
pub mod job_text;
pub mod job_tool;
pub mod jobs;
pub mod local_files;
pub mod locale;
mod mail_hint;
mod mail_patience;
pub mod mail_screen;
mod mail_verdicts;
pub mod manage_apps;
pub mod memory;
mod mentions;
pub mod misc;
mod model_check;
pub mod model_health;
pub mod model_load;
pub mod model_sight;
pub mod onboarding;
pub mod onboarding_ideas;
pub mod onboarding_offer;
pub mod opencode_step;
pub mod owner_language;
pub mod pages;
pub mod payments;
pub mod phone_offer;
mod phone_turn;
mod pictures;
mod plan;
mod presentation;
mod presentation_schema;
pub mod procedure;
pub mod read_tools;
mod reading_budget;
mod receipt;
mod result_bounds;
mod rooms;
mod schedule_runner;
pub mod schedules;
mod screen_point;
#[cfg(test)]
mod script_model;
mod secret_words;
mod sheet_guard;
mod sign_in;
pub mod sleep_notice;
pub mod speech;
pub mod task_handoff;
pub mod tasks;
mod tool_guard;
mod tool_search;
mod totp;
pub mod traces;
pub mod trust;
mod trust_review;
mod turn_pause;
pub(crate) mod turn_state;
pub mod usage;
pub mod vault;
pub mod vault_key;
mod web_search;
mod workspace_command;

use crate::db::Store;
use crate::runtime::RuntimeManager;
use crate::server::Live;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

pub struct Ctx<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a HashMap<String, String>,
    pub body: Value,
    #[allow(dead_code)]
    pub body_bytes: &'a [u8],
    #[allow(dead_code)]
    pub content_type: &'a str,
    pub store: &'a Arc<Store>,
    pub live: &'a Arc<Live>,
    pub runtime: &'a Arc<RuntimeManager>,
    pub owner: &'a str,
}

pub struct Reply {
    pub status: u16,
    pub body: Value,
    pub raw: Option<(Vec<u8>, String)>,
    pub stream: Option<(Box<dyn std::io::Read + Send>, String)>,
    pub location: Option<String>,
    pub extra_headers: Vec<(String, String)>,
}

impl Reply {
    pub fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            body,
            raw: None,
            stream: None,
            location: None,
            extra_headers: Vec::new(),
        }
    }

    pub fn ok(body: Value) -> Self {
        Self::json(200, body)
    }

    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, json!({ "error": message.into() }))
    }

    pub fn coded(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self::json(status, json!({ "error": message.into(), "code": code }))
    }

    pub fn text(status: u16, body: String, content_type: &'static str) -> Self {
        Self {
            status,
            body: Value::Null,
            raw: Some((body.into_bytes(), content_type.to_string())),
            stream: None,
            location: None,
            extra_headers: Vec::new(),
        }
    }

    pub fn bytes(status: u16, body: Vec<u8>, content_type: String) -> Self {
        Self {
            status,
            body: Value::Null,
            raw: Some((body, content_type)),
            stream: None,
            location: None,
            extra_headers: Vec::new(),
        }
    }

    pub fn stream(status: u16, reader: Box<dyn std::io::Read + Send>, content_type: &str) -> Self {
        Self {
            status,
            body: Value::Null,
            raw: None,
            stream: Some((reader, content_type.to_string())),
            location: None,
            extra_headers: Vec::new(),
        }
    }

    pub fn redirect(location: impl Into<String>) -> Self {
        Self {
            status: 302,
            body: Value::Null,
            raw: Some((Vec::new(), "text/html; charset=utf-8".to_string())),
            stream: None,
            location: Some(location.into()),
            extra_headers: Vec::new(),
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_headers.push((name.into(), value.into()));
        self
    }
}

impl Ctx<'_> {
    pub fn refresh(&self) {
        self.live.broadcast(&json!({ "type": "refresh" }));
    }

    pub fn param(&self, name: &str) -> Option<String> {
        self.query.get(name).cloned()
    }
}

pub fn dispatch(ctx: &Ctx) -> Reply {
    if ctx.method == "GET" && ctx.path == "/api/desktop/status" {
        return Reply::ok(ctx.runtime.status_json());
    }
    account::handle(ctx)
        .or_else(|| rooms::handle(ctx))
        .or_else(|| bots::handle(ctx))
        .or_else(|| bot_pass::handle(ctx))
        .or_else(|| chat::handle(ctx))
        .or_else(|| browser::handle(ctx))
        .or_else(|| computer_use::handle(ctx))
        .or_else(|| {
            #[cfg(any(feature = "desktop", test))]
            return backups::handle(ctx);
            #[cfg(not(any(feature = "desktop", test)))]
            None
        })
        .or_else(|| devices::handle(ctx))
        .or_else(|| chrome_browser::handle(ctx))
        .or_else(|| cli_delegate::handle(ctx))
        .or_else(|| ego_browser::handle(ctx))
        .or_else(|| local_files::handle(ctx))
        .or_else(|| schedules::handle(ctx))
        .or_else(|| tasks::handle(ctx))
        .or_else(|| usage::handle(ctx))
        .or_else(|| memory::handle(ctx))
        .or_else(|| approvals::handle(ctx))
        .or_else(|| traces::handle(ctx))
        .or_else(|| interactions::handle(ctx))
        .or_else(|| job_accepts::handle(ctx))
        .or_else(|| job_mail::handle(ctx))
        .or_else(|| onboarding::handle(ctx))
        .or_else(|| job_helper::handle(ctx))
        .or_else(|| job_records::handle(ctx))
        .or_else(|| job_companies::handle(ctx))
        .or_else(|| jobs::handle(ctx))
        .or_else(|| pages::handle(ctx))
        .or_else(|| payments::handle(ctx))
        .or_else(|| phone_offer::handle(ctx))
        .or_else(|| sleep_notice::handle(ctx))
        .or_else(|| vault::handle(ctx))
        .or_else(|| channels::handle(ctx))
        .or_else(|| speech::handle(ctx))
        .or_else(|| apps::handle(ctx))
        .or_else(|| feedback::handle(ctx))
        .or_else(|| misc::handle(ctx))
        .unwrap_or_else(|| fallback(ctx))
}

pub fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub fn flag(value: &Value, key: &str, fallback: bool) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

#[allow(dead_code)]
pub fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

pub fn provider_name(provider: &str) -> String {
    match provider {
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "google" => "Google",
        "openrouter" => "OpenRouter",
        "hostinger" => "Hostinger AI Router",
        "ollama" => "Ollama",
        "compatible" => "OpenAI-compatible server",
        "bifrost" => "Bifrost",
        other => other,
    }
    .to_string()
}

pub fn session_state(store: &Store) -> Value {
    store.setting("session").unwrap_or_else(default_session)
}

pub fn settle_onboarding(store: &Store) {
    let session = store.setting("session");
    if session
        .as_ref()
        .is_some_and(|session| session.get("onboardingCompleted").is_some())
    {
        return;
    }
    let used = session.is_some()
        || store.setting("models").is_some()
        || store.has_documents().unwrap_or(true);
    if session.is_some() {
        store.update_setting("session", &json!({ "onboardingCompleted": used }));
        return;
    }
    let mut fresh = default_session();
    fresh["onboardingCompleted"] = json!(used);
    store.set_setting("session", &fresh);
}

#[cfg(feature = "desktop")]
pub use browser_handoff::{computer_in_use, reply_running};

pub fn onboarding_completed(store: &Store) -> bool {
    flag(&session_state(store), "onboardingCompleted", true)
}

fn default_session() -> Value {
    let name = std::env::var("NOD_OWNER_NAME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "You".to_string());
    json!({
        "name": name,
        "email": Value::Null,
        "avatarUrl": Value::Null,
        "theme": "dark",
        "onboardingCompleted": false,
        "botsIntroSeen": true,
        "usageData": false,
        "traces": false
    })
}

fn optional_text(value: &Value, key: &str) -> Value {
    match value.get(key).and_then(Value::as_str) {
        Some(text) if !text.is_empty() => json!(text),
        _ => Value::Null,
    }
}

pub const THEME_IDS: [&str; 5] = ["light", "dark", "amoled", "semi-amoled", "cmlk"];

pub fn normalize_theme(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed == "system" {
        return Some("system");
    }
    if trimmed == "catppuccin-mocha" {
        return Some("cmlk");
    }
    THEME_IDS.iter().find(|id| **id == trimmed).copied()
}

pub fn session_view(store: &Store) -> Value {
    let session = session_state(store);
    let theme = text(&session, "theme");
    let theme = normalize_theme(&theme).unwrap_or("dark").to_string();
    json!({
        "user": {
            "id": OWNER,
            "name": text(&session, "name"),
            "email": optional_text(&session, "email"),
            "avatarUrl": optional_text(&session, "avatarUrl")
        },
        "settings": {
            "theme": theme,
            "onboardingCompleted": flag(&session, "onboardingCompleted", true),
            "usageData": flag(&session, "usageData", false),
            "traces": flag(&session, "traces", false),
            "teamBotsNotified": flag(&session, "teamBotsNotified", false),
            "teamBotsDismissed": flag(&session, "teamBotsDismissed", false),
            "botsIntroSeen": flag(&session, "botsIntroSeen", false),
            "usageDataRevision": "1"
        },
        "capabilities": {
            "developer": std::env::var_os("NOD_DEVTOOLS").is_some(),
            "server": crate::runtime::mode::server_runtime().is_some(),
            "traces": std::env::var_os("NOD_DEVTOOLS").is_some(),
            "updatesEmail": false
        }
    })
}

pub fn preferences_state(store: &Store) -> Value {
    let mut preferences = store.setting("preferences").unwrap_or_else(|| {
        json!({
            "speechVoice": Value::Null,
            "speechReply": "auto",
            "notificationRule": "",
            "rules": "",
            "timeZone": crate::util::local_zone().name(),
            "locale": "en-US",
            "hourCycle": "auto",
            "quietHoursEnabled": false,
            "quietStart": "22:00",
            "quietEnd": "07:00",
            "proactivePaused": false,
            "localFilesEnabled": true,
            "commandsWithoutAsking": false,
            "approvalCheck": false
        })
    });
    if preferences
        .get("timeZone")
        .and_then(Value::as_str)
        .is_none()
    {
        preferences["timeZone"] = json!(crate::util::local_zone().name());
    }
    preferences
}

pub fn models_state(store: &Store) -> Value {
    store.setting("models").unwrap_or_else(empty_models)
}

pub const OWNER: &str = "d0000001-0000-4000-8000-000000000001";
pub const DEMO_CONNECTION: &str = "m0000001-0000-4000-8000-000000000001";

pub fn demo_connection() -> Value {
    json!({
        "id": DEMO_CONNECTION,
        "provider": "compatible",
        "method": "api_key",
        "label": "Nod demo engine",
        "status": "connected",
        "models": [{
            "id": "nod-demo",
            "name": "Nod Demo",
            "efforts": ["off"],
            "vision": false,
            "contextWindow": 128000
        }],
        "managed": false,
        "demo": true
    })
}

pub fn demo_selection() -> Value {
    json!({
        "connectionId": DEMO_CONNECTION,
        "modelId": "nod-demo",
        "effort": "off"
    })
}

pub fn empty_models() -> Value {
    json!({
        "connections": [],
        "selection": Value::Null,
        "routes": {},
        "backups": [],
        "light": Value::Null
    })
}

fn resolved_models(store: &Store) -> Value {
    let mut state = models_state(store);
    let mut connections = state
        .get("connections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !connections
        .iter()
        .any(|connection| connection.get("id").and_then(Value::as_str) == Some(DEMO_CONNECTION))
    {
        connections.push(demo_connection());
    }
    state["connections"] = Value::Array(connections);
    if state.get("selection").map(Value::is_null).unwrap_or(true) {
        state["selection"] = demo_selection();
    }
    if !state.get("routes").map(Value::is_object).unwrap_or(false) {
        state["routes"] = json!({});
    }
    state
}

fn redact_models(state: &mut Value) {
    let Some(connections) = state.get_mut("connections").and_then(Value::as_array_mut) else {
        return;
    };
    for connection in connections {
        let Some(object) = connection.as_object_mut() else {
            continue;
        };
        object.remove("key");
        object.remove("keyEnc");
        object.remove("apiKey");
    }
}

pub fn models_view(store: &Store) -> Value {
    let mut state = resolved_models(store);
    redact_models(&mut state);
    model_check::overlay(&mut state);
    model_health::overlay(store, &mut state);
    state["openCode"] = json!(crate::opencode::available());
    if let Some(note) = shared_limit_note(store) {
        state["limitNote"] = Value::String(note);
    }
    state
}

fn shared_limit_note(store: &Store) -> Option<String> {
    let state = models_internal(store);
    let connections = state.get("connections")?.as_array()?;
    let of = |selection: &Value| -> Option<String> {
        let id = selection.get("connectionId")?.as_str()?;
        let connection = connections
            .iter()
            .find(|item| item.get("id").and_then(Value::as_str) == Some(id))?;
        Some(crate::rate_gate::connection_key(
            &text(connection, "url"),
            &text(connection, "key"),
        ))
    };
    let own = of(state.get("selection")?)?;
    let backups = state.get("backups")?.as_array()?;
    if backups.is_empty()
        || backups
            .iter()
            .any(|backup| of(backup).as_deref() != Some(own.as_str()))
    {
        return None;
    }
    let limit = crate::rate_gate::limit_of(&own)?;
    let count = limit.map_or(String::new(), |count| {
        format!(" ({count} requests a minute)")
    });
    Some(format!(
        "Your backup uses the same provider key as your chat model, so it shares the limit{count}. A backup on another provider avoids waiting."
    ))
}

pub fn model_connection_key(connection: &Value) -> Result<String, String> {
    let encrypted = text(connection, "keyEnc");
    if encrypted.is_empty() {
        return Ok(text(connection, "key"));
    }
    vault::decrypt_secret(
        &vault::place(vault_key::MODELS, &text(connection, "id"), "keyEnc"),
        &encrypted,
    )
}

pub(crate) fn hidden_character(character: char) -> bool {
    schedules::hidden_character(character)
}

pub fn models_internal(store: &Store) -> Value {
    let mut state = resolved_models(store);
    let Some(connections) = state.get_mut("connections").and_then(Value::as_array_mut) else {
        return state;
    };
    for connection in connections {
        crate::runtime::errors::remember_key(&text(connection, "key"));
        let encrypted = text(connection, "keyEnc");
        if encrypted.is_empty() {
            continue;
        }
        match vault::decrypt_secret(
            &vault::place(vault_key::MODELS, &text(connection, "id"), "keyEnc"),
            &encrypted,
        ) {
            Ok(key) => {
                crate::runtime::errors::remember_key(&key);
                connection["key"] = Value::String(key);
            }
            Err(_) => {
                connection["status"] = Value::String("reconnect".to_string());
            }
        }
        if let Some(object) = connection.as_object_mut() {
            object.remove("keyEnc");
        }
    }
    state
}

pub fn selected_model_override(
    store: &Store,
    override_sel: Option<&Value>,
) -> Option<(Value, Value)> {
    let state = models_internal(store);
    let selection = override_sel
        .filter(|v| !v.is_null())
        .or_else(|| state.get("selection"))?;
    let connection_id = selection.get("connectionId")?.as_str()?;
    let model_id = selection.get("modelId")?.as_str()?;
    let connections = state.get("connections")?.as_array()?;
    let connection = connections
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(connection_id))?
        .clone();
    let model = connection
        .get("models")?
        .as_array()?
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(model_id))?
        .clone();
    Some((connection, model))
}

pub fn configuration(store: &Store) -> Value {
    configuration_for_bot(store, None)
}

pub fn configuration_for_bot(store: &Store, bot_id: Option<&str>) -> Value {
    let integrations_ready = apps::connection_service_available();
    let (model_ov, backups_ov) = bot_id
        .and_then(|id| bots::get_bot(store, id))
        .map(|bot| bots::bot_model_override(&bot))
        .unwrap_or((None, None));
    let Some((connection, model)) = selected_model_override(store, model_ov.as_ref()) else {
        return json!({
            "provider": "compatible",
            "model": "Nod Demo",
            "llmReady": false,
            "integrationsReady": integrations_ready,
            "modelReconnect": false,
            "modelIssue": { "reason": "Choose a model in Settings." },
            "conversationResetEnabled": true
        });
    };
    let status = connection
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("reconnect");
    let mut value = json!({
        "provider": text(&connection, "provider"),
        "model": text(&model, "name"),
        "llmReady": status == "connected",
        "integrationsReady": integrations_ready,
        "modelReconnect": status != "connected",
        "conversationResetEnabled": true
    });
    if status != "connected" {
        value["modelIssue"] = json!({
            "reason": "Reconnect the model in Settings to keep chatting."
        });
        let state = models_internal(store);
        if let Some(alt) = first_connected_backup(&state, backups_ov.as_deref()) {
            value["modelAlternative"] = alt;
        }
    }
    value
}

fn first_connected_backup(state: &Value, backups_override: Option<&[Value]>) -> Option<Value> {
    let connections = state.get("connections")?.as_array()?;
    let owned: Vec<Value>;
    let backups: &[Value] = match backups_override {
        Some(items) => items,
        None => {
            owned = state.get("backups")?.as_array()?.clone();
            &owned
        }
    };
    for item in backups {
        let conn_id = item.get("connectionId")?.as_str()?;
        let model_id = item.get("modelId")?.as_str()?;
        let effort = item.get("effort").and_then(Value::as_str).unwrap_or("high");
        let conn = connections
            .iter()
            .find(|c| c.get("id").and_then(Value::as_str) == Some(conn_id))?;
        if conn.get("status").and_then(Value::as_str) != Some("connected") {
            continue;
        }
        let model_name = conn
            .get("models")?
            .as_array()?
            .iter()
            .find(|m| m.get("id").and_then(Value::as_str) == Some(model_id))
            .and_then(|m| m.get("name").and_then(Value::as_str))
            .unwrap_or(model_id);
        return Some(json!({
            "connectionId": conn_id,
            "modelId": model_id,
            "effort": effort,
            "label": model_name
        }));
    }
    None
}

fn migrate_model_routes(store: &Store) {
    let Some(mut state) = store.setting("models") else {
        return;
    };
    let Some(routes) = state.get_mut("routes").and_then(Value::as_object_mut) else {
        return;
    };
    let Some(background) = routes.remove("background") else {
        return;
    };
    if routes.get("schedule").is_none_or(Value::is_null) && !background.is_null() {
        routes.insert("schedule".to_string(), background);
    }
    store.set_setting("models", &state);
}

fn migrate_model_keys(store: &Store) {
    let Some(mut state) = store.setting("models") else {
        return;
    };
    let Some(connections) = state.get_mut("connections").and_then(Value::as_array_mut) else {
        return;
    };
    let mut migrated = false;
    for connection in connections {
        let Some(object) = connection.as_object_mut() else {
            continue;
        };
        if object.contains_key("keyEnc") {
            continue;
        }
        let Some(key) = object.get("key").and_then(Value::as_str) else {
            continue;
        };
        let own = object
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let Ok(encrypted) =
            vault::encrypt_secret(&vault::place(vault_key::MODELS, &own, "keyEnc"), key)
        else {
            return;
        };
        object.insert("keyEnc".to_string(), Value::String(encrypted));
        object.remove("key");
        migrated = true;
    }
    if migrated {
        store.set_setting("models", &state);
        store.compact();
    }
}

pub fn seed(store: &Store) {
    store.delete_setting("composio_key");
    migrate_model_keys(store);
    migrate_model_routes(store);
    if store.setting("session").is_none() {
        store.set_setting("session", &default_session());
    }
    if store.setting("preferences").is_none() {
        let defaults = preferences_state(store);
        store.set_setting("preferences", &defaults);
    }
    if store.setting("memory_settings").is_none() {
        store.set_setting(
            "memory_settings",
            &json!({ "saving": true, "sensitive": false }),
        );
    }
    if store.setting("models").is_none() {
        store.set_setting("models", &empty_models());
    }
    if store.setting("thread").is_none() {
        chat::new_thread(store);
    }
    bots::seed(store);
}

fn fallback(_ctx: &Ctx) -> Reply {
    Reply::error(404, "Unknown API endpoint.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fresh_data_root_starts_onboarding() {
        let fresh = Store::open_in_memory().unwrap();
        settle_onboarding(&fresh);
        seed(&fresh);
        assert!(!onboarding_completed(&fresh));
        assert_eq!(
            session_view(&fresh)["settings"]["onboardingCompleted"],
            json!(false)
        );
        fresh.update_setting("session", &json!({ "name": "Sam" }));
        settle_onboarding(&fresh);
        assert!(!onboarding_completed(&fresh));

        let with_models = Store::open_in_memory().unwrap();
        with_models.set_setting("models", &json!({ "connections": [], "selection": null }));
        settle_onboarding(&with_models);
        assert!(onboarding_completed(&with_models));

        let with_chats = Store::open_in_memory().unwrap();
        with_chats
            .put("threads", "t1", &json!({ "title": "Old" }))
            .unwrap();
        settle_onboarding(&with_chats);
        assert!(onboarding_completed(&with_chats));

        let legacy = Store::open_in_memory().unwrap();
        legacy.set_setting("session", &json!({ "name": "Old", "theme": "dark" }));
        settle_onboarding(&legacy);
        assert!(onboarding_completed(&legacy));
        assert_eq!(
            session_view(&legacy)["settings"]["onboardingCompleted"],
            json!(true)
        );

        let finished = Store::open_in_memory().unwrap();
        finished.set_setting("session", &json!({ "onboardingCompleted": true }));
        settle_onboarding(&finished);
        assert!(onboarding_completed(&finished));
    }

    #[test]
    fn the_background_route_moves_into_the_schedule_route_once() {
        let store = Store::open_in_memory().unwrap();
        let pick = json!({ "connectionId": "c1", "modelId": "m1", "effort": "off" });
        store.set_setting("models", &json!({ "routes": { "background": pick } }));
        migrate_model_routes(&store);
        let routes = models_state(&store)["routes"].clone();
        assert_eq!(routes["schedule"], pick);
        assert!(routes.get("background").is_none());
        let own = json!({ "connectionId": "c2", "modelId": "m2", "effort": "off" });
        store.set_setting(
            "models",
            &json!({ "routes": { "schedule": own, "background": pick } }),
        );
        migrate_model_routes(&store);
        let routes = models_state(&store)["routes"].clone();
        assert_eq!(routes["schedule"], own);
        assert!(routes.get("background").is_none());
    }

    #[test]
    fn theme_contract_matches_shared_theme_source() {
        let shared: Value =
            serde_json::from_str(include_str!("../../../src/shared/themes.json")).unwrap();
        let entries = shared["themes"].as_array().unwrap();
        let ids: Vec<&str> = entries
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, THEME_IDS);
        assert_eq!(entries[4]["label"], json!("Catppuccin Mocha"));
        assert_eq!(shared["legacy"]["catppuccin-mocha"], json!("cmlk"));
        for id in THEME_IDS {
            assert_eq!(normalize_theme(id), Some(id));
        }
        assert_eq!(normalize_theme("catppuccin-mocha"), Some("cmlk"));
        assert_eq!(normalize_theme("system"), Some("system"));
        assert_eq!(normalize_theme("sepia"), None);
    }

    fn contract_call_as(
        owner: &str,
        method: &str,
        path: &str,
        body: Value,
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
    ) -> Reply {
        dispatch(&Ctx {
            method,
            path,
            query: &HashMap::new(),
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner,
        })
    }

    fn contract_call(
        method: &str,
        path: &str,
        body: Value,
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
    ) -> Reply {
        contract_call_as(OWNER, method, path, body, store, live, runtime)
    }

    #[test]
    fn contract_session_preferences_and_themes_keep_status_and_shape() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let session = contract_call("GET", "/api/session", Value::Null, &store, &live, &runtime);
        assert_eq!(session.status, 200);
        assert_eq!(session.body["user"]["id"], json!(OWNER));
        assert_eq!(session.body["settings"]["theme"], json!("dark"));

        let updated = contract_call(
            "PATCH",
            "/api/account",
            json!({ "theme": "cmlk" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(updated.status, 200);
        assert_eq!(updated.body["settings"]["theme"], json!("cmlk"));

        let legacy = contract_call(
            "PATCH",
            "/api/account",
            json!({ "theme": "catppuccin-mocha" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(legacy.status, 200);
        assert_eq!(legacy.body["settings"]["theme"], json!("cmlk"));

        let invalid = contract_call(
            "PATCH",
            "/api/account",
            json!({ "theme": "sepia" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(invalid.status, 400);
        assert_eq!(
            invalid.body["error"],
            json!("Unsupported theme preference.")
        );
    }

    #[test]
    fn contract_bots_and_memory_reject_malformed_writes_and_persist_valid_ones() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let missing_name = contract_call(
            "POST",
            "/api/bots",
            json!({ "name": "x".repeat(500) }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(missing_name.status, 400);

        let created = contract_call(
            "POST",
            "/api/bots",
            json!({ "name": "Contract Bot" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(created.status, 200);
        let id = created.body["id"].as_str().unwrap().to_string();
        let read = contract_call(
            "GET",
            &format!("/api/bots/{id}"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(read.status, 200);
        assert_eq!(read.body["name"], json!("Contract Bot"));

        let malformed_note = contract_call(
            "POST",
            "/api/memory/notes",
            json!({ "area": "about", "text": "" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(malformed_note.status, 400);

        let note = contract_call(
            "POST",
            "/api/memory/notes",
            json!({ "area": "about", "text": "Synthetic contract note" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(note.status, 200);
        let memory = contract_call("GET", "/api/memory", Value::Null, &store, &live, &runtime);
        assert_eq!(memory.status, 200);
        assert!(memory.body.to_string().contains("Synthetic contract note"));

        let unknown = contract_call(
            "POST",
            "/api/approvals/missing/decision",
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(unknown.status, 404);

        let missing_route = contract_call(
            "GET",
            "/api/does-not-exist",
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(missing_route.status, 404);
        assert_eq!(missing_route.body["error"], json!("Unknown API endpoint."));
    }

    #[test]
    fn contract_dynamic_dispatch_routes_are_wired_and_reject_missing_records() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let routes = [
            ("DELETE", "/api/schedules/missing-id", Value::Null),
            ("GET", "/api/jobs/companies/missing-id", Value::Null),
            ("GET", "/api/pages/missing-id", Value::Null),
            (
                "PATCH",
                "/api/apps/mcp/missing-id",
                json!({ "name": "Updated" }),
            ),
            (
                "PATCH",
                "/api/jobs/people/missing-id",
                json!({ "name": "Updated" }),
            ),
            (
                "PATCH",
                "/api/jobs/postings/missing-id",
                json!({ "status": "saved" }),
            ),
            (
                "PATCH",
                "/api/jobs/sources/telegram/missing-id",
                json!({ "enabled": false }),
            ),
            ("PATCH", "/api/rooms/missing-id", json!({ "name": "Room" })),
            (
                "PATCH",
                "/api/tasks/missing-id",
                json!({ "status": "done" }),
            ),
        ];
        for (method, path, body) in routes {
            let reply = contract_call(method, path, body, &store, &live, &runtime);
            assert_ne!(
                reply.body["error"],
                json!("Unknown API endpoint."),
                "{method} {path} was not routed"
            );
            assert!(
                matches!(reply.status, 400 | 404),
                "{method} {path} returned unexpected status {}",
                reply.status
            );
        }
    }

    #[test]
    fn contract_owner_isolation_separates_cross_owner_preferences_and_memory() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let updated = contract_call_as(
            OWNER,
            "PATCH",
            "/api/account",
            json!({ "theme": "amoled" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(updated.status, 200);
        assert_eq!(updated.body["settings"]["theme"], json!("amoled"));

        let other_update = contract_call_as(
            "other-owner",
            "PATCH",
            "/api/account",
            json!({ "theme": "light" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(other_update.status, 403);

        let owner_session = contract_call_as(
            OWNER,
            "GET",
            "/api/session",
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(owner_session.status, 200);
        assert_eq!(owner_session.body["settings"]["theme"], json!("amoled"));

        let owner_note = contract_call_as(
            OWNER,
            "POST",
            "/api/memory/notes",
            json!({ "area": "about", "text": "Owner private contract note" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(owner_note.status, 200);

        let other_memory = contract_call_as(
            "other-owner",
            "GET",
            "/api/memory",
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(other_memory.status, 200);
        assert!(
            !other_memory
                .body
                .to_string()
                .contains("Owner private contract note")
        );
    }

    #[test]
    fn contract_concurrent_and_repeated_writes_persist_deterministically() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let barrier = Arc::new(std::sync::Barrier::new(4));
        let mut handles = Vec::new();
        for idx in 0..4 {
            let store = store.clone();
            let live = live.clone();
            let runtime = runtime.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let reply = contract_call(
                    "POST",
                    "/api/memory/notes",
                    json!({ "area": "about", "text": format!("Concurrent note {idx}") }),
                    &store,
                    &live,
                    &runtime,
                );
                assert_eq!(reply.status, 200);
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let memory = contract_call("GET", "/api/memory", Value::Null, &store, &live, &runtime);
        assert_eq!(memory.status, 200);
        let serialized = memory.body.to_string();
        for idx in 0..4 {
            assert!(serialized.contains(&format!("Concurrent note {idx}")));
        }

        for _ in 0..3 {
            let rep = contract_call(
                "PATCH",
                "/api/account",
                json!({ "theme": "semi-amoled" }),
                &store,
                &live,
                &runtime,
            );
            assert_eq!(rep.status, 200);
            assert_eq!(rep.body["settings"]["theme"], json!("semi-amoled"));
        }
    }
}
