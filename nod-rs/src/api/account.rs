use super::{
    Ctx, Reply, configuration, models_view, preferences_state, session_state, session_view,
};
use crate::runtime::state::Phase;
use crate::util::{local_zone, uuid};
use serde_json::{Map, Value, json};

pub const INITIAL_STATE_QUERY: &str = "__initial_state";

fn session_with_chat(ctx: &Ctx) -> Reply {
    let mut session = session_view(ctx.store);
    let onboarded = session
        .pointer("/settings/onboardingCompleted")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if onboarded && ctx.query.get(INITIAL_STATE_QUERY).map(String::as_str) == Some("chat") {
        let state = super::chat::main_state(ctx);
        if state.status == 200
            && let Some(object) = session.as_object_mut()
        {
            object.insert("initialState".to_string(), state.body);
        }
    }
    Reply::ok(session)
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if method == "GET" && path == "/api/session" {
        return Some(session_with_chat(ctx));
    }
    if path == "/api/health" && method == "GET" {
        return Some(Reply::ok(json!({
            "ok": true,
            "runtimeReady": ctx.runtime.is_ready(),
            "runtime": ctx.runtime.status_json()["state"]
        })));
    }
    if method == "GET" && path == "/api/account" {
        return Some(Reply::ok(session_view(ctx.store)));
    }
    if method == "PATCH" && path == "/api/account" {
        return Some(account_update(ctx));
    }
    if method == "POST" && path == "/api/account/prepare" {
        let retry = ctx
            .body
            .get("retry")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let status = ctx.runtime.prepare(retry);
        let ready = status.state == Phase::Ready;
        let http = if ready { 200 } else { 503 };
        return Some(Reply::json(
            http,
            json!({
                "ok": ready,
                "ready": ready,
                "status": if ready { Value::String("ready".into()) } else { Value::String("setup_required".into()) },
                "runtime": status.to_json()
            }),
        ));
    }
    if method == "POST" && path == "/api/account/model-setup" {
        return Some(model_setup(ctx));
    }
    if method == "POST" && path == "/api/account/survey-seen" {
        let mut session = session_state(ctx.store);
        if let Some(obj) = session.as_object_mut() {
            obj.insert("surveySeen".to_string(), json!(true));
        }
        ctx.store.set_setting("session", &session);
        return Some(Reply::ok(json!({ "ok": true })));
    }
    if method == "POST" && path == "/api/account/welcome" {
        let mut session = session_state(ctx.store);
        if let Some(obj) = session.as_object_mut() {
            obj.insert("welcomeSeen".to_string(), json!(true));
        }
        ctx.store.set_setting("session", &session);
        return Some(Reply::ok(json!({ "ok": true })));
    }
    if method == "GET" && path == "/api/preferences" {
        return Some(Reply::ok(preferences_state(ctx.store)));
    }
    if method == "PATCH" && path == "/api/preferences" {
        return Some(preferences_update(ctx));
    }
    if method == "GET" && path == "/api/configuration" {
        return Some(Reply::ok(configuration(ctx.store, ctx.runtime.is_ready())));
    }
    if method == "GET" && path == "/api/privacy" {
        return Some(Reply::ok(json!({ "content": Value::Null })));
    }
    if method == "GET" && path == "/api/models" {
        return Some(Reply::ok(models_view(ctx.store)));
    }
    if method == "POST" && path == "/api/models/keys" {
        return Some(model_key(ctx));
    }
    if method == "POST" && path == "/api/models/endpoints" {
        return Some(model_endpoint(ctx));
    }
    if method == "PUT" && path == "/api/models/selection" {
        return Some(model_selection(ctx));
    }
    if method == "PUT" && path == "/api/models/routes" {
        return Some(model_routes(ctx));
    }
    if method == "PUT" && path == "/api/models/backups" {
        return Some(model_backups(ctx));
    }
    if method == "GET" && path == "/api/models/azure" {
        return Some(Reply::ok(json!({ "models": azure_models() })));
    }
    if method == "POST" && path == "/api/models/oauth" {
        if ctx.body.get("provider").and_then(Value::as_str) == Some("anthropic") {
            return Some(super::claude_plan::start(ctx));
        }
        return Some(Reply::error(
            501,
            "Subscription sign-in is not available in the native build. Add an API key instead.",
        ));
    }
    if method == "POST" && path == "/api/models/oauth/complete" {
        return Some(Reply::error(
            501,
            "This sign-in finishes in the Claude Code window, not with a pasted link.",
        ));
    }
    if method == "GET"
        && let Some(attempt) = path.strip_prefix("/api/models/oauth/status/")
    {
        return Some(super::claude_plan::status(attempt));
    }
    if method == "DELETE"
        && let Some(attempt) = path.strip_prefix("/api/models/oauth/")
    {
        return Some(super::claude_plan::cancel(ctx, attempt));
    }
    if let Some(rest) = path.strip_prefix("/api/models/connections/") {
        return Some(connection_action(ctx, rest));
    }

    None
}

fn account_update(ctx: &Ctx) -> Reply {
    if ctx.owner != super::OWNER {
        return Reply::error(403, "Forbidden.");
    }
    let mut patch = Map::new();
    for key in [
        "name",
        "email",
        "avatarUrl",
        "usageData",
        "traces",
        "onboardingCompleted",
    ] {
        if let Some(value) = ctx.body.get(key) {
            patch.insert(key.to_string(), value.clone());
        }
    }
    for key in ["teamBotsNotified", "teamBotsDismissed", "botsIntroSeen"] {
        match ctx.body.get(key) {
            None => {}
            Some(Value::Bool(true)) => {
                patch.insert(key.to_string(), json!(true));
            }
            Some(_) => return Reply::error(400, format!("{key} can only be set to true.")),
        }
    }
    if let Some(theme_val) = ctx.body.get("theme") {
        let Some(raw) = theme_val.as_str() else {
            return Reply::error(400, "Unsupported theme preference.");
        };
        let Some(canonical) = super::normalize_theme(raw) else {
            return Reply::error(400, "Unsupported theme preference.");
        };
        patch.insert("theme".to_string(), json!(canonical));
    }
    ctx.store.update_setting("session", &Value::Object(patch));
    ctx.refresh();
    Reply::ok(session_view(ctx.store))
}

fn model_setup(ctx: &Ctx) -> Reply {
    let state = models_view(ctx.store);
    let selected = state
        .get("selection")
        .and_then(|selection| selection.get("connectionId"))
        .and_then(Value::as_str);
    if selected.is_some() && selected != Some(super::DEMO_CONNECTION) {
        return Reply::ok(json!({ "ok": true }));
    }
    Reply::error(409, "Connect an AI provider before continuing.")
}

fn selection_works(state: &Value) -> bool {
    let Some(selected) = state
        .pointer("/selection/connectionId")
        .and_then(Value::as_str)
        .filter(|id| *id != super::DEMO_CONNECTION)
    else {
        return false;
    };
    state["connections"].as_array().is_some_and(|connections| {
        connections.iter().any(|connection| {
            connection["id"].as_str() == Some(selected)
                && connection["status"].as_str() == Some("connected")
        })
    })
}

fn select_if_needed(
    state: &mut Value,
    connection_id: &str,
    models: &[crate::llm::ModelChoiceMeta],
) -> bool {
    let Some(first) = models.first().filter(|_| !selection_works(state)) else {
        return false;
    };
    let effort = if first.efforts.is_empty() || first.efforts.contains(&"high") {
        "high"
    } else {
        first.efforts[0]
    };
    state["selection"] = json!({
        "connectionId": connection_id,
        "modelId": first.id,
        "effort": effort
    });
    true
}

fn save_connected(
    ctx: &Ctx,
    state: &mut Value,
    connection_id: &str,
    models: &[crate::llm::ModelChoiceMeta],
) {
    let selected = select_if_needed(state, connection_id, models);
    ctx.store.set_setting("models", state);
    if selected {
        super::model_check::start(ctx.store, &state["selection"]);
    }
}

fn model_key(ctx: &Ctx) -> Reply {
    let provider = ctx
        .body
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let key = ctx
        .body
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if provider.is_empty() {
        return Reply::error(400, "Choose a provider.");
    }
    if key.is_empty() {
        return Reply::error(400, "Enter the API key.");
    }

    let listed = if provider == "elevenlabs" {
        crate::speech::check_elevenlabs_key(&key).map(|()| Vec::new())
    } else {
        crate::llm::list_model_choices(&provider, &key, &ctx.body)
    };
    let models = match listed {
        Ok(models) if !models.is_empty() || provider == "elevenlabs" => models,
        Ok(_) => {
            return Reply::error(
                502,
                format!(
                    "{} returned no models for this key.",
                    provider_name(&provider)
                ),
            );
        }
        Err(error) => return Reply::error(502, error),
    };

    let choices: Vec<Value> = models.iter().map(model_choice_json).collect();

    let encrypted = match super::vault::encrypt_secret(&key) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let connection_id = uuid();
    let mut state = super::models_state(ctx.store);
    let connection = json!({
        "id": connection_id,
        "provider": provider,
        "method": "api_key",
        "label": format!("{} API", provider_name(&provider)),
        "status": "connected",
        "models": choices,
        "managed": false,
        "keyEnding": key.chars().rev().take(4).collect::<String>().chars().rev().collect::<String>(),
        "keyEnc": encrypted
    });
    let connections = state["connections"].as_array_mut();
    if let Some(connections) = connections {
        connections.push(connection);
    } else {
        state["connections"] = json!([connection]);
    }
    save_connected(ctx, &mut state, &connection_id, &models);
    ctx.refresh();
    Reply::ok(models_view(ctx.store))
}

fn model_endpoint(ctx: &Ctx) -> Reply {
    let url = ctx
        .body
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .trim_end_matches('/')
        .to_string();
    let key = ctx
        .body
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if url.is_empty() {
        return Reply::error(400, "Enter the server address.");
    }
    let provider = match ctx.body.get("provider").and_then(Value::as_str) {
        Some("bifrost") => "bifrost",
        _ => "compatible",
    };
    let models = match crate::llm::list_model_choices(provider, &key, &json!({ "url": url })) {
        Ok(models) if !models.is_empty() => models,
        Ok(_) => return Reply::error(502, "The server returned no models."),
        Err(error) => return Reply::error(502, error),
    };
    let choices: Vec<Value> = models.iter().map(model_choice_json).collect();
    let encrypted = match super::vault::encrypt_secret(&key) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let connection_id = uuid();
    let label = url
        .split("//")
        .nth(1)
        .unwrap_or(&url)
        .split('/')
        .next()
        .unwrap_or(&url)
        .to_string();
    let connection = json!({
        "id": connection_id,
        "provider": provider,
        "method": "api_key",
        "label": label,
        "status": "connected",
        "models": choices,
        "managed": false,
        "url": url,
        "keyEnc": encrypted
    });
    let mut state = super::models_state(ctx.store);
    let connections = state["connections"].as_array_mut();
    if let Some(connections) = connections {
        connections.push(connection);
    } else {
        state["connections"] = json!([connection]);
    }
    save_connected(ctx, &mut state, &connection_id, &models);
    ctx.refresh();
    Reply::ok(models_view(ctx.store))
}

fn valid_clock_time(value: &str) -> bool {
    let mut parts = value.split(':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(hours), Some(minutes), None) => {
            hours.len() == 2
                && minutes.len() == 2
                && hours.parse::<u32>().is_ok_and(|h| h < 24)
                && minutes.parse::<u32>().is_ok_and(|m| m < 60)
        }
        _ => false,
    }
}

const MOST_RULE_CHARACTERS: usize = 8000;

fn validate_preferences_patch(patch: &Value) -> Result<(), String> {
    let Some(patch) = patch.as_object() else {
        return Err("Preferences update must be an object.".to_string());
    };
    if let Some(zone) = patch.get("timeZone") {
        let valid = zone
            .as_str()
            .is_some_and(|value| value.parse::<chrono_tz::Tz>().is_ok());
        if !valid {
            return Err("Choose a valid IANA time zone, such as Europe/Berlin.".to_string());
        }
    }
    for key in ["quietStart", "quietEnd"] {
        if let Some(value) = patch.get(key)
            && !value.as_str().is_some_and(valid_clock_time)
        {
            return Err("Quiet hours use a 24-hour time such as 22:00.".to_string());
        }
    }
    for key in ["rules", "notificationRule"] {
        if let Some(value) = patch.get(key)
            && !value
                .as_str()
                .is_some_and(|text| text.chars().count() <= MOST_RULE_CHARACTERS)
        {
            return Err(format!(
                "{key} must be text of at most {MOST_RULE_CHARACTERS} characters."
            ));
        }
    }
    for key in ["quietHoursEnabled", "localFilesEnabled", "proactivePaused"] {
        if patch.get(key).is_some_and(|value| !value.is_boolean()) {
            return Err(format!("{key} must be true or false."));
        }
    }
    Ok(())
}

fn preferences_update(ctx: &Ctx) -> Reply {
    if let Err(message) = validate_preferences_patch(&ctx.body) {
        return Reply::error(400, message);
    }
    let mut current = preferences_state(ctx.store);
    if let (Some(target), Some(patch)) = (current.as_object_mut(), ctx.body.as_object()) {
        for (key, value) in patch {
            target.insert(key.clone(), value.clone());
        }
    }
    if current.get("timeZone").and_then(Value::as_str).is_none() {
        current["timeZone"] = Value::String(local_zone().name().to_string());
    }
    ctx.store.set_setting("preferences", &current);
    ctx.refresh();
    Reply::ok(current)
}

fn save_models(ctx: &Ctx, state: &Value) -> Reply {
    ctx.store.set_setting("models", state);
    ctx.refresh();
    Reply::ok(models_view(ctx.store))
}

fn model_selection(ctx: &Ctx) -> Reply {
    let selection = ctx
        .body
        .get("selection")
        .cloned()
        .unwrap_or_else(|| ctx.body.clone());
    if selection
        .get("connectionId")
        .and_then(Value::as_str)
        .is_none()
        || selection.get("modelId").and_then(Value::as_str).is_none()
    {
        return Reply::error(400, "Choose a model.");
    }
    let mut state = super::models_state(ctx.store);
    state["selection"] = selection.clone();
    ctx.store.set_setting("models", &state);
    super::model_check::start(ctx.store, &selection);
    ctx.refresh();
    Reply::ok(models_view(ctx.store))
}

fn model_routes(ctx: &Ctx) -> Reply {
    let lane = ctx
        .body
        .get("lane")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if lane != "schedule" {
        return Reply::error(400, "Choose the schedule lane.");
    }
    let mut state = super::models_state(ctx.store);
    if !state.get("routes").map(Value::is_object).unwrap_or(false) {
        state["routes"] = json!({});
    }
    let route = ctx.body.get("route").cloned().unwrap_or(Value::Null);
    state["routes"][lane.as_str()] = route;
    save_models(ctx, &state)
}

fn model_choice_json(choice: &crate::llm::ModelChoiceMeta) -> Value {
    let mut item = json!({
        "id": choice.id,
        "name": choice.name,
        "efforts": choice.efforts,
        "images": choice.images,
        "contextWindow": choice.context_window
    });
    if let Some(pricing) = &choice.pricing {
        item["pricing"] = pricing.clone();
    }
    item
}

fn model_backups(ctx: &Ctx) -> Reply {
    let backups = ctx
        .body
        .get("backups")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let Some(items) = backups.as_array() else {
        return Reply::error(400, "Backups must be a list.");
    };
    if items.len() > 3 {
        return Reply::error(400, "Choose at most 3 backup models.");
    }
    let mut state = super::models_state(ctx.store);
    let mut seen = std::collections::HashSet::new();
    let mut cleaned = Vec::new();
    for item in items {
        let Some(conn_id) = item.get("connectionId").and_then(Value::as_str) else {
            continue;
        };
        let Some(model_id) = item.get("modelId").and_then(Value::as_str) else {
            continue;
        };
        if seen.insert(format!("{conn_id}:{model_id}")) {
            cleaned.push(item.clone());
        }
    }
    state["backups"] = Value::Array(cleaned);
    save_models(ctx, &state)
}

fn connection_action(ctx: &Ctx, rest: &str) -> Reply {
    let mut parts = rest.split('/');
    let id = parts.next().unwrap_or_default().to_string();
    let action = parts.next();
    if id.is_empty() {
        return Reply::error(404, "Model connection not found.");
    }
    if id == super::DEMO_CONNECTION {
        return Reply::error(400, "The demo engine cannot be changed.");
    }
    let mut state = super::models_state(ctx.store);
    let connections = state
        .get("connections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(connection) = connections
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .cloned()
    else {
        return Reply::error(404, "Model connection not found.");
    };

    match (ctx.method, action) {
        ("DELETE", None) => {
            let kept: Vec<Value> = connections
                .into_iter()
                .filter(|item| item.get("id").and_then(Value::as_str) != Some(id.as_str()))
                .collect();
            state["connections"] = Value::Array(kept);
            if state
                .get("selection")
                .and_then(|selection| selection.get("connectionId"))
                .and_then(Value::as_str)
                == Some(id.as_str())
            {
                state["selection"] = super::demo_selection();
            }
            if let Some(backups) = state.get_mut("backups").and_then(Value::as_array_mut) {
                backups.retain(|item| {
                    item.get("connectionId").and_then(Value::as_str) != Some(id.as_str())
                });
            }
            if let Some(routes) = state.get_mut("routes").and_then(Value::as_object_mut) {
                routes.retain(|_, route| {
                    route.get("connectionId").and_then(Value::as_str) != Some(id.as_str())
                });
            }
            save_models(ctx, &state)
        }
        ("POST", Some("refresh")) if super::claude_plan::is_plan_connection(&connection) => {
            super::claude_plan::refresh(ctx, &id, &connection)
        }
        ("POST", Some("refresh")) => {
            let provider = crate::api::text(&connection, "provider");
            let key = match super::model_connection_key(&connection) {
                Ok(value) => value,
                Err(error) => return Reply::error(500, error),
            };
            if let Ok(true) = crate::llm::is_refresh_rate_limited(&provider, &key, &connection) {
                return Reply::ok(models_view(ctx.store));
            }
            match crate::llm::list_model_choices(&provider, &key, &connection) {
                Ok(models) if !models.is_empty() => {
                    let choices: Vec<Value> = models.iter().map(model_choice_json).collect();
                    let rebuilt = connections
                        .into_iter()
                        .map(|item| {
                            if item.get("id").and_then(Value::as_str) == Some(id.as_str()) {
                                let mut item = item;
                                item["models"] = Value::Array(choices.clone());
                                item["status"] = Value::String("connected".to_string());
                                if let Some(object) = item.as_object_mut() {
                                    object.remove("issue");
                                }
                                item
                            } else {
                                item
                            }
                        })
                        .collect();
                    state["connections"] = Value::Array(rebuilt);
                    save_models(ctx, &state)
                }
                Ok(_) => refresh_failed(ctx, state, &id, "This provider returned no models."),
                Err(error) => refresh_failed(ctx, state, &id, &error),
            }
        }
        _ => Reply::error(404, "Model connection not found."),
    }
}

fn refresh_failed(ctx: &Ctx, mut state: Value, id: &str, error: &str) -> Reply {
    let reason = crate::runtime::errors::Redactor::default().redact(error, 300);
    if let Some(connections) = state.get_mut("connections").and_then(Value::as_array_mut)
        && let Some(connection) = connections
            .iter_mut()
            .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
    {
        connection["issue"] = json!({ "reason": reason });
        ctx.store.set_setting("models", &state);
        ctx.refresh();
    }
    Reply::error(502, error)
}

fn azure_models() -> Vec<Value> {
    [
        "gpt-4o",
        "gpt-4o-mini",
        "gpt-4.1",
        "gpt-4.1-mini",
        "gpt-4.1-nano",
        "o3",
        "o4-mini",
    ]
    .into_iter()
    .map(|id| json!({ "id": id, "name": id }))
    .collect()
}

pub fn provider_name(provider: &str) -> String {
    match provider {
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "google" => "Google Gemini",
        "openrouter" => "OpenRouter",
        "hostinger" => "Hostinger AI Router",
        "deepseek" => "DeepSeek",
        "groq" => "Groq",
        "mistral" => "Mistral",
        "xai" => "xAI",
        "together" => "Together AI",
        "fireworks" => "Fireworks AI",
        "cerebras" => "Cerebras",
        "nvidia" => "NVIDIA",
        "moonshotai" => "Moonshot AI",
        "moonshotai-cn" => "Moonshot AI China",
        "zai" => "Z.AI",
        "zai-coding-cn" => "Z.AI Coding China",
        "minimax" => "MiniMax",
        "minimax-cn" => "MiniMax China",
        "huggingface" => "Hugging Face",
        "baseten" => "Baseten",
        "vercel-ai-gateway" => "Vercel AI Gateway",
        "amazon-bedrock" => "Amazon Bedrock",
        "azure" => "Azure OpenAI",
        "elevenlabs" => "ElevenLabs",
        "opencode" => "OpenCode Zen",
        "opencode-go" => "OpenCode Go",
        "kimi-coding" => "Kimi Coding",
        "compatible" => "OpenAI-compatible",
        "bifrost" => "Bifrost",
        other => other,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_patch_rejects_invalid_zone_and_clock_values() {
        assert!(validate_preferences_patch(&json!({ "timeZone": "Europe/Berlin" })).is_ok());
        assert!(validate_preferences_patch(&json!({ "timeZone": "Africa/Cairo" })).is_ok());
        assert!(validate_preferences_patch(&json!({ "timeZone": "Not/AZone" })).is_err());
        assert!(validate_preferences_patch(&json!({ "timeZone": 42 })).is_err());
        assert!(
            validate_preferences_patch(&json!({ "quietStart": "22:00", "quietEnd": "07:00" }))
                .is_ok()
        );
        assert!(validate_preferences_patch(&json!({ "quietStart": "25:99" })).is_err());
        assert!(validate_preferences_patch(&json!({ "quietEnd": "7:00" })).is_err());
        assert!(validate_preferences_patch(&json!({ "quietHoursEnabled": true })).is_ok());
        assert!(validate_preferences_patch(&json!({ "quietHoursEnabled": "yes" })).is_err());
        assert!(validate_preferences_patch(&json!({ "localFilesEnabled": false })).is_ok());
        assert!(validate_preferences_patch(&json!({ "localFilesEnabled": 0 })).is_err());
        assert!(validate_preferences_patch(&json!([])).is_err());
        assert!(validate_preferences_patch(&json!({ "rules": "Apply when no luck." })).is_ok());
        assert!(validate_preferences_patch(&json!({ "rules": 5 })).is_err());
        assert!(
            validate_preferences_patch(&json!({ "rules": "a".repeat(MOST_RULE_CHARACTERS + 1) }))
                .is_err()
        );
    }

    #[test]
    fn a_new_key_keeps_a_working_model_selection() {
        let models = vec![crate::llm::ModelChoiceMeta {
            id: "new-model".to_string(),
            name: "New".to_string(),
            efforts: vec!["low", "medium"],
            images: false,
            context_window: 1000,
            pricing: None,
        }];
        let mut state = json!({
            "connections": [{ "id": "chat", "status": "connected" }, { "id": "new", "status": "connected" }],
            "selection": { "connectionId": "chat", "modelId": "kept", "effort": "high" }
        });
        assert!(!select_if_needed(&mut state, "new", &models));
        assert_eq!(state["selection"]["modelId"], json!("kept"));
        state["connections"][0]["status"] = json!("reconnect");
        assert!(!select_if_needed(&mut state, "new", &[]));
        assert!(select_if_needed(&mut state, "new", &models));
        assert_eq!(
            state["selection"],
            json!({ "connectionId": "new", "modelId": "new-model", "effort": "low" })
        );
    }
}
