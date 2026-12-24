use super::text;
use super::{
    Ctx, Reply, configuration, models_view, preferences_state, session_state, session_view,
};
use crate::db::Store;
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
        return Some(Reply::ok(preferences_view(ctx.store)));
    }
    if method == "PATCH" && path == "/api/preferences" {
        return Some(preferences_update(ctx));
    }
    if method == "GET" && path == "/api/configuration" {
        return Some(Reply::ok(configuration(ctx.store)));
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
    if method == "POST" && path == "/api/models/opencode" {
        return Some(opencode_connect(ctx));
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
    if method == "POST" && path == "/api/models/health" {
        return Some(model_health_check(ctx));
    }
    if method == "GET" && path == "/api/models/azure" {
        return Some(Reply::ok(json!({ "models": azure_models() })));
    }
    if method == "POST" && path == "/api/models/oauth" {
        if ctx.body.get("provider").and_then(Value::as_str) == Some("anthropic") {
            return Some(super::claude_plan::start(ctx));
        }
        if ctx.body.get("provider").and_then(Value::as_str) == Some("openai") {
            return Some(super::chatgpt_plan::start(ctx));
        }
        return Some(Reply::error(
            501,
            "Subscription sign-in is not available in the native build. Add an API key instead.",
        ));
    }
    if method == "POST" && path == "/api/models/oauth/complete" {
        return Some(super::chatgpt_plan::complete(ctx));
    }
    if method == "GET"
        && let Some(attempt) = path.strip_prefix("/api/models/oauth/status/")
    {
        return Some(
            super::chatgpt_plan::status(attempt)
                .unwrap_or_else(|| super::claude_plan::status(attempt)),
        );
    }
    if method == "DELETE"
        && let Some(attempt) = path.strip_prefix("/api/models/oauth/")
    {
        return Some(
            super::chatgpt_plan::cancel(ctx, attempt)
                .unwrap_or_else(|| super::claude_plan::cancel(ctx, attempt)),
        );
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
    if patch.get("onboardingCompleted") == Some(&json!(true))
        && !super::onboarding_completed(ctx.store)
        && !selection_works(&models_view(ctx.store))
    {
        return model_required();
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
    model_required()
}

fn model_required() -> Reply {
    Reply::json(
        409,
        json!({ "error": "Connect an AI provider before continuing.", "step": "brain" }),
    )
}

pub(super) fn selection_works(state: &Value) -> bool {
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
    let Some(first) = models
        .iter()
        .find(|model| model.purpose.is_none())
        .filter(|_| !selection_works(state))
    else {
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

    let connection_id = uuid();
    let encrypted = match super::vault::encrypt_secret(
        &super::vault::place(super::vault_key::MODELS, &connection_id, "keyEnc"),
        &key,
    ) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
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
    let connection_id = uuid();
    let encrypted = match super::vault::encrypt_secret(
        &super::vault::place(super::vault_key::MODELS, &connection_id, "keyEnc"),
        &key,
    ) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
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

fn opencode_choices() -> Result<(Vec<crate::llm::ModelChoiceMeta>, Vec<Value>), String> {
    Ok(crate::opencode::models()?
        .into_iter()
        .map(|(model, keeps_data)| {
            let mut choice = model_choice_json(&model);
            if keeps_data {
                choice["keepsData"] = json!(true);
            }
            (model, choice)
        })
        .unzip())
}

fn opencode_connect(ctx: &Ctx) -> Reply {
    let (models, choices) = match opencode_choices() {
        Ok(listed) => listed,
        Err(error) => return Reply::error(502, error),
    };
    let mut state = super::models_state(ctx.store);
    let mut connections = state["connections"].as_array().cloned().unwrap_or_default();
    let existing = connections
        .iter()
        .position(|item| text(item, "provider") == crate::opencode::PROVIDER);
    let connection_id = existing.map_or_else(uuid, |at| text(&connections[at], "id"));
    let connection = json!({
        "id": connection_id,
        "provider": crate::opencode::PROVIDER,
        "method": "program",
        "label": "OpenCode",
        "status": "connected",
        "models": choices,
        "managed": false
    });
    match existing {
        Some(at) => connections[at] = connection,
        None => connections.push(connection),
    }
    state["connections"] = Value::Array(connections);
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
    for key in [
        "quietHoursEnabled",
        "localFilesEnabled",
        "proactivePaused",
        "commandsWithoutAsking",
        "approvalCheck",
    ] {
        if patch.get(key).is_some_and(|value| !value.is_boolean()) {
            return Err(format!("{key} must be true or false."));
        }
    }
    if patch.get("commandsWithoutAsking") == Some(&Value::Bool(true))
        && !super::workspace_command::available()
    {
        return Err("Run commands without asking is not available on a self-hosted server, because a command there can use the internet and always needs a card.".to_string());
    }
    Ok(())
}

fn preferences_view(store: &Store) -> Value {
    let mut view = preferences_state(store);
    let available = super::workspace_command::available();
    view["commandsAvailable"] = Value::Bool(available);
    view["approvalCheckAvailable"] = Value::Bool(super::trust_review::available(store));
    if !available {
        view["commandsWithoutAsking"] = Value::Bool(false);
    }
    view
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
    Reply::ok(preferences_view(ctx.store))
}

fn save_models(ctx: &Ctx, state: &Value) -> Reply {
    ctx.store.set_setting("models", state);
    ctx.refresh();
    Reply::ok(models_view(ctx.store))
}

fn cannot_chat(state: &Value, selection: &Value) -> Option<String> {
    let connection_id = text(selection, "connectionId");
    state
        .get("connections")
        .and_then(Value::as_array)?
        .iter()
        .find(|connection| text(connection, "id") == connection_id)
        .and_then(|connection| super::model_sight::refusal(connection, &text(selection, "modelId")))
}

fn chat_only(state: &Value, selection: &Value) -> Option<String> {
    crate::opencode::chosen(state, selection).then(|| crate::opencode::ONLY_MAIN.to_string())
}

fn unknown_choice(state: &Value, selection: &Value) -> Option<String> {
    let connection_id = text(selection, "connectionId");
    let model_id = text(selection, "modelId");
    if connection_id.trim().is_empty() || model_id.trim().is_empty() {
        return Some("Choose a model.".to_string());
    }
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
        return Some(
            "That connection is not set up. Choose a model from a connected provider.".to_string(),
        );
    };
    let listed = connection
        .get("models")
        .and_then(Value::as_array)
        .is_some_and(|models| models.iter().any(|model| text(model, "id") == model_id));
    if listed {
        None
    } else {
        Some(format!(
            "{model_id} is not a model of {}. Choose a model from its list.",
            text(connection, "label")
        ))
    }
}

fn model_selection(ctx: &Ctx) -> Reply {
    let selection = ctx
        .body
        .get("selection")
        .cloned()
        .unwrap_or_else(|| ctx.body.clone());
    if let Some(reason) = unknown_choice(&super::resolved_models(ctx.store), &selection) {
        return Reply::error(400, reason);
    }
    let mut state = super::models_state(ctx.store);
    if let Some(reason) = cannot_chat(&state, &selection) {
        return Reply::error(400, reason);
    }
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
    if let Some(reason) = cannot_chat(&state, &route).or_else(|| chat_only(&state, &route)) {
        return Reply::error(400, reason);
    }
    state["routes"][lane.as_str()] = route;
    save_models(ctx, &state)
}

pub(super) fn model_choice_json(choice: &crate::llm::ModelChoiceMeta) -> Value {
    let mut item = json!({
        "id": choice.id,
        "name": choice.name,
        "efforts": choice.efforts,
        "contextWindow": choice.context_window
    });
    if let Some(vision) = choice.vision {
        item["vision"] = json!(vision);
    }
    if let Some(purpose) = choice.purpose {
        item["purpose"] = json!(purpose);
    }
    if let Some(pricing) = &choice.pricing {
        item["pricing"] = pricing.clone();
    }
    item
}

fn model_health_check(ctx: &Ctx) -> Reply {
    let connection_id = text(&ctx.body, "connectionId");
    let model_id = text(&ctx.body, "modelId");
    if connection_id.is_empty() || model_id.is_empty() {
        return Reply::error(400, "Choose a model to check.");
    }
    let model = super::model_health::key(&connection_id, &model_id);
    let error = super::model_health::check(ctx.store, ctx.live, &connection_id, &model_id).err();
    if let Some(connection) = super::models_internal(ctx.store)
        .get("connections")
        .and_then(Value::as_array)
        .and_then(|list| list.iter().find(|item| text(item, "id") == connection_id))
    {
        super::model_load::refresh(connection);
    }
    let mut state = models_view(ctx.store);
    state["checked"] = json!({ "key": model, "error": error });
    Reply::ok(state)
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
        if let Some(reason) = cannot_chat(&state, item).or_else(|| chat_only(&state, item)) {
            return Reply::error(400, reason);
        }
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
            super::chatgpt_plan::forget(ctx.store, &id);
            if text(&connection, "provider") == crate::opencode::PROVIDER {
                crate::opencode::remove(ctx.store);
            }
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
        ("PUT", Some("pricing")) => model_pricing(ctx, state, &connection),
        ("POST", Some("refresh")) if text(&connection, "provider") == crate::opencode::PROVIDER => {
            opencode_connect(ctx)
        }
        ("POST", Some("refresh")) if super::claude_plan::is_plan_connection(&connection) => {
            super::claude_plan::refresh(ctx, &id, &connection)
        }
        ("POST", Some("refresh")) if super::chatgpt_plan::is_plan_connection(&connection) => {
            super::chatgpt_plan::refresh(ctx, &id)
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
                    let mut choices: Vec<Value> = models.iter().map(model_choice_json).collect();
                    keep_owner_pricing(&connection, &mut choices);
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

const MOST_RATE: f64 = 1_000_000.0;
const RATE_FIELDS: [&str; 4] = ["input", "output", "cacheRead", "cacheWrite"];

fn parse_owner_pricing(value: Option<&Value>) -> Result<Option<Value>, String> {
    match value {
        Some(Value::Null) => Ok(None),
        Some(Value::String(choice)) if choice == "free" => Ok(Some(json!("free"))),
        Some(Value::Object(map)) if map.len() == RATE_FIELDS.len() => {
            let mut rates = Map::new();
            for field in RATE_FIELDS {
                let rate = map
                    .get(field)
                    .and_then(Value::as_f64)
                    .filter(|rate| (0.0..=MOST_RATE).contains(rate))
                    .ok_or_else(|| {
                        format!("Enter {field} as a number from 0 to {MOST_RATE} USD per million tokens.")
                    })?;
                rates.insert(field.to_string(), json!(rate));
            }
            if rates.values().all(|rate| rate.as_f64() == Some(0.0)) {
                return Err("Enter a positive rate or choose Free / included.".to_string());
            }
            Ok(Some(Value::Object(rates)))
        }
        _ => Err("Choose Automatic, Free / included or Custom pricing.".to_string()),
    }
}

fn apply_owner_pricing(model: &mut Value, owner: Option<&Value>) {
    let Some(object) = model.as_object_mut() else {
        return;
    };
    let Some(owner) = owner else {
        object.remove("ownerPricing");
        object.remove("pricing");
        return;
    };
    let rates = if owner.is_object() {
        owner.clone()
    } else {
        Value::Object(
            RATE_FIELDS
                .iter()
                .map(|field| (field.to_string(), json!(0.0)))
                .collect(),
        )
    };
    object.insert("ownerPricing".to_string(), owner.clone());
    object.insert("pricing".to_string(), rates);
}

const CATALOG_REFRESH_SECONDS: i64 = 24 * 60 * 60;
const CATALOG_RETRY_SECONDS: i64 = 60 * 60;
const CATALOG_WAKE_SECONDS: u64 = 15 * 60;

#[derive(Clone, Copy)]
struct CatalogDue {
    at: chrono::DateTime<chrono::Utc>,
    failures: u32,
}

pub fn start_catalog_refresh(
    store: std::sync::Arc<Store>,
    live: std::sync::Arc<crate::server::Live>,
) {
    std::thread::spawn(move || {
        let mut due = std::collections::HashMap::new();
        loop {
            let now = crate::util::now();
            refresh_catalogs(&store, &live, &mut due, now, crate::llm::list_model_choices);
            std::thread::sleep(std::time::Duration::from_secs(CATALOG_WAKE_SECONDS));
        }
    });
}

fn refreshed_daily(connection: &Value) -> bool {
    let provider = text(connection, "provider");
    text(connection, "status") == "connected"
        && !super::claude_plan::is_plan_connection(connection)
        && !super::chatgpt_plan::is_plan_connection(connection)
        && !matches!(
            provider.as_str(),
            "compatible"
                | "bifrost"
                | "azure"
                | "amazon-bedrock"
                | "google-vertex"
                | "elevenlabs"
                | crate::opencode::PROVIDER
        )
        && (!text(connection, "keyEnc").is_empty() || !text(connection, "key").is_empty())
}

fn refresh_catalogs(
    store: &Store,
    live: &crate::server::Live,
    due: &mut std::collections::HashMap<String, CatalogDue>,
    now: chrono::DateTime<chrono::Utc>,
    list: impl Fn(&str, &str, &Value) -> Result<Vec<crate::llm::ModelChoiceMeta>, String>,
) {
    let connections = super::models_state(store)["connections"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    due.retain(|id, _| connections.iter().any(|row| text(row, "id") == *id));
    for connection in connections.iter().filter(|row| refreshed_daily(row)) {
        let id = text(connection, "id");
        let previous = due.get(&id).copied();
        if previous.is_some_and(|previous| now < previous.at) {
            continue;
        }
        let provider = text(connection, "provider");
        let listed = super::model_connection_key(connection)
            .and_then(|key| list(&provider, &key, connection))
            .and_then(|models| {
                if models.is_empty() {
                    Err("The provider returned no models.".to_string())
                } else {
                    Ok(models)
                }
            });
        let (wait, failures) = match listed {
            Ok(models) => {
                add_listed_models(store, live, connection, &models);
                (CATALOG_REFRESH_SECONDS, 0)
            }
            Err(error) => {
                let failures = previous.map_or(0, |previous| previous.failures) + 1;
                eprintln!(
                    "[Models] The daily model list check for {provider} failed: {}",
                    crate::runtime::errors::Redactor::default().redact(&error, 300)
                );
                let wait = CATALOG_RETRY_SECONDS << (failures - 1).min(5);
                (wait.min(CATALOG_REFRESH_SECONDS), failures)
            }
        };
        let at = now + chrono::Duration::seconds(wait);
        due.insert(id, CatalogDue { at, failures });
    }
}

fn add_listed_models(
    store: &Store,
    live: &crate::server::Live,
    connection: &Value,
    listed: &[crate::llm::ModelChoiceMeta],
) {
    let mut state = super::models_state(store);
    let Some(row) = state["connections"]
        .as_array_mut()
        .and_then(|rows| rows.iter_mut().find(|row| *row == connection))
    else {
        return;
    };
    let old = row["models"].as_array().cloned().unwrap_or_default();
    let mut models: Vec<Value> = listed
        .iter()
        .map(|choice| {
            let fresh = model_choice_json(choice);
            match old.iter().find(|model| model["id"] == fresh["id"]) {
                Some(model) => {
                    let mut kept = model.clone();
                    crate::db::merge(&mut kept, &fresh);
                    kept
                }
                None => fresh,
            }
        })
        .collect();
    let unlisted: Vec<Value> = old
        .iter()
        .filter(|model| !models.iter().any(|fresh| fresh["id"] == model["id"]))
        .cloned()
        .collect();
    models.extend(unlisted);
    let unchanged = models.len() == old.len() && models.iter().all(|model| old.contains(model));
    if unchanged {
        return;
    }
    row["models"] = Value::Array(models);
    store.set_setting("models", &state);
    live.broadcast(&json!({ "type": "refresh" }));
}

fn keep_owner_pricing(previous: &Value, models: &mut [Value]) {
    if previous.get("provider").and_then(Value::as_str) != Some("compatible") {
        return;
    }
    let Some(old) = previous.get("models").and_then(Value::as_array) else {
        return;
    };
    for model in models {
        let kept = old.iter().find_map(|item| {
            let owner = item.get("ownerPricing")?;
            (item.get("id") == model.get("id")).then_some(owner)
        });
        if let Some(owner) = kept {
            apply_owner_pricing(model, Some(owner));
        }
    }
}

fn model_pricing(ctx: &Ctx, mut state: Value, connection: &Value) -> Reply {
    let Some(model_id) = ctx
        .body
        .get("modelId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 200)
    else {
        return Reply::error(400, "Choose a model.");
    };
    let owner = match parse_owner_pricing(ctx.body.get("pricing")) {
        Ok(owner) => owner,
        Err(error) => return Reply::error(400, error),
    };
    let Some(connection_id) = connection.get("id").and_then(Value::as_str) else {
        return Reply::error(404, "Model connection not found.");
    };
    let unavailable = || {
        Reply::error(
            409,
            "This OpenAI-compatible model is unavailable. Refresh its models.",
        )
    };
    if connection.get("provider").and_then(Value::as_str) != Some("compatible")
        || connection.get("status").and_then(Value::as_str) != Some("connected")
    {
        return unavailable();
    }
    let Some(model) = state
        .get_mut("connections")
        .and_then(Value::as_array_mut)
        .and_then(|connections| {
            connections
                .iter_mut()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(connection_id))
        })
        .and_then(|item| item.get_mut("models"))
        .and_then(Value::as_array_mut)
        .and_then(|models| {
            models
                .iter_mut()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(model_id))
        })
    else {
        return unavailable();
    };
    apply_owner_pricing(model, owner.as_ref());
    save_models(ctx, &state)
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
    use crate::db::Store;
    use std::sync::Arc;

    #[test]
    fn the_daily_model_check_only_adds_models_and_backs_off_after_a_failure() {
        let store = Store::open_in_memory().unwrap();
        let live = crate::server::Live::default();
        let row = |id: &str, provider: &str| {
            json!({ "id": id, "provider": provider, "status": "connected", "key": "k",
                "models": [{ "id": "old", "name": "Old" }] })
        };
        let selection = json!({ "connectionId": "a", "modelId": "old", "effort": "low" });
        store.set_setting(
            "models",
            &json!({ "connections": [row("a", "openai"), row("b", "compatible")], "selection": selection }),
        );
        let choice = |id: &str| crate::llm::ModelChoiceMeta {
            id: id.to_string(),
            name: id.to_uppercase(),
            efforts: vec!["off"],
            vision: None,
            purpose: None,
            context_window: 1000,
            pricing: None,
        };
        let ids = |store: &Store| -> Vec<String> {
            super::super::models_state(store)["connections"][0]["models"]
                .as_array()
                .unwrap()
                .iter()
                .map(|model| text(model, "id"))
                .collect()
        };
        let calls = std::cell::Cell::new(0);
        let start = crate::util::now();
        let mut due = std::collections::HashMap::new();
        let mut run = |minutes: i64, listed: Result<&str, &str>| {
            let at = start + chrono::Duration::minutes(minutes);
            refresh_catalogs(&store, &live, &mut due, at, |provider, _, _| {
                assert_eq!(provider, "openai");
                calls.set(calls.get() + 1);
                listed.map(|id| vec![choice(id)]).map_err(str::to_string)
            });
            calls.get()
        };
        assert_eq!(run(0, Err("HTTP 500")), 1);
        assert_eq!(run(30, Ok("new")), 1);
        assert_eq!(run(60, Err("HTTP 500")), 2);
        assert_eq!(run(150, Ok("new")), 2);
        assert_eq!(ids(&store), ["old"]);
        assert_eq!(run(180, Ok("new")), 3);
        assert_eq!(ids(&store), ["new", "old"]);
        assert_eq!(super::super::models_state(&store)["selection"], selection);
        assert_eq!(run(1000, Ok("newer")), 3);
        assert_eq!(run(1620, Ok("newer")), 4);
        assert_eq!(ids(&store), ["newer", "new", "old"]);
        let removed = super::super::models_state(&store)["connections"][0].clone();
        store.set_setting("models", &json!({ "connections": [] }));
        add_listed_models(&store, &live, &removed, &[choice("late")]);
        assert_eq!(super::super::models_state(&store)["connections"], json!([]));
        assert_eq!(run(5000, Ok("late")), 4);
    }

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
        assert!(validate_preferences_patch(&json!({ "commandsWithoutAsking": "yes" })).is_err());
        assert!(validate_preferences_patch(&json!([])).is_err());
        assert!(validate_preferences_patch(&json!({ "rules": "Apply when no luck." })).is_ok());
        assert!(validate_preferences_patch(&json!({ "rules": 5 })).is_err());
        assert!(
            validate_preferences_patch(&json!({ "rules": "a".repeat(MOST_RULE_CHARACTERS + 1) }))
                .is_err()
        );
    }

    fn price_call(store: &Arc<Store>, body: Value) -> Reply {
        let live = Arc::new(crate::server::Live::default());
        let runtime = crate::runtime::RuntimeManager::new(Arc::clone(&live));
        let query = std::collections::HashMap::new();
        let ctx = Ctx {
            method: "PUT",
            path: "/api/models/connections/conn-local/pricing",
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        };
        handle(&ctx).expect("handled")
    }

    fn priced_models(store: &Store) -> (Value, Value) {
        let state = crate::api::models_state(store);
        let connection = |id: &str| {
            state["connections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == id)
                .unwrap()
                .clone()
        };
        (
            connection("conn-local")["models"][0].clone(),
            connection("conn-other")["models"][0].clone(),
        )
    }

    #[test]
    fn an_owner_price_is_validated_stored_on_one_model_and_kept_on_refresh() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let model = json!({ "id": "local", "name": "Local" });
        store.set_setting(
            "models",
            &json!({
                "connections": [
                    { "id": "conn-local", "provider": "compatible", "status": "connected", "models": [model.clone()] },
                    { "id": "conn-other", "provider": "compatible", "status": "connected", "models": [model] }
                ],
                "selection": { "connectionId": "conn-local", "modelId": "local", "effort": "high" },
                "routes": {}
            }),
        );
        for pricing in [
            json!({ "input": -1, "output": 1, "cacheRead": 0, "cacheWrite": 0 }),
            json!({ "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 }),
            json!({ "input": 1_000_001, "output": 1, "cacheRead": 0, "cacheWrite": 0 }),
            json!({ "input": 1, "output": 1, "cacheRead": 0 }),
            json!({ "input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0, "extra": 1 }),
            json!({ "input": "1", "output": 1, "cacheRead": 0, "cacheWrite": 0 }),
            json!("paid"),
        ] {
            let reply = price_call(&store, json!({ "modelId": "local", "pricing": pricing }));
            assert_eq!(reply.status, 400, "{pricing}");
        }
        assert_eq!(
            price_call(&store, json!({ "modelId": "local" })).status,
            400
        );
        assert_eq!(
            price_call(&store, json!({ "modelId": "absent", "pricing": "free" })).status,
            409
        );
        assert!(priced_models(&store).0.get("ownerPricing").is_none());

        let rates = json!({ "input": 2.0, "output": 8.0, "cacheRead": 0.5, "cacheWrite": 3.0 });
        let reply = price_call(&store, json!({ "modelId": "local", "pricing": rates }));
        assert_eq!(reply.status, 200);
        let (priced, untouched) = priced_models(&store);
        assert_eq!(priced["ownerPricing"], rates);
        assert_eq!(priced["pricing"], rates);
        assert!(untouched.get("ownerPricing").is_none() && untouched.get("pricing").is_none());
        let round = crate::prices::RoundUsage {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
            billed: None,
            ..Default::default()
        };
        let costed = crate::prices::price_rounds(Some(&priced["pricing"]), &[round]).unwrap();
        assert_eq!(costed.usd, 13.5);

        let mut refreshed = vec![
            json!({ "id": "local", "name": "Local, renamed" }),
            json!({ "id": "new", "name": "New" }),
        ];
        keep_owner_pricing(
            &crate::api::models_state(&store)["connections"][0],
            &mut refreshed,
        );
        assert_eq!(refreshed[0]["pricing"], rates);
        assert!(refreshed[1].get("ownerPricing").is_none());

        assert_eq!(
            price_call(&store, json!({ "modelId": "local", "pricing": "free" })).status,
            200
        );
        let (free, _) = priced_models(&store);
        assert_eq!(free["ownerPricing"], json!("free"));
        assert_eq!(free["pricing"]["input"], json!(0.0));
        assert_eq!(
            price_call(&store, json!({ "modelId": "local", "pricing": null })).status,
            200
        );
        let (reset, _) = priced_models(&store);
        assert!(reset.get("ownerPricing").is_none() && reset.get("pricing").is_none());
    }

    #[test]
    fn a_new_key_keeps_a_working_model_selection() {
        let models = vec![crate::llm::ModelChoiceMeta {
            id: "new-model".to_string(),
            name: "New".to_string(),
            efforts: vec!["low", "medium"],
            vision: None,
            purpose: None,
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

    #[test]
    fn check_now_sends_one_tiny_request_and_reports_the_providers_reason() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&hits);
        std::thread::spawn(move || {
            while let Ok(Some(mut request)) = server.recv_timeout(std::time::Duration::from_secs(5))
            {
                let mut sink = String::new();
                let _ = std::io::Read::read_to_string(request.as_reader(), &mut sink);
                if !request.url().ends_with("/models/utilization") {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                let _ = request.respond(
                    tiny_http::Response::from_string(
                        r#"{"error":{"message":"The server is overloaded or not ready yet."}}"#,
                    )
                    .with_status_code(tiny_http::StatusCode(503)),
                );
            }
        });
        let store = Arc::new(Store::open_in_memory().expect("store"));
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "conn", "provider": "compatible", "method": "api_key", "label": "Busy",
                    "status": "connected", "url": format!("http://127.0.0.1:{port}/v1"),
                    "models": [{ "id": "m", "name": "M", "efforts": ["off"] }], "key": "sk-test"
                }],
                "selection": { "connectionId": "conn", "modelId": "m", "effort": "off" },
                "routes": {}
            }),
        );
        let live = Arc::new(crate::server::Live::default());
        let runtime = crate::runtime::RuntimeManager::new(Arc::clone(&live));
        let query = std::collections::HashMap::new();
        let ctx = |body: Value| Ctx {
            method: "POST",
            path: "/api/models/health",
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        };
        assert_eq!(handle(&ctx(json!({}))).unwrap().status, 400);
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
        let reply = handle(&ctx(json!({ "connectionId": "conn", "modelId": "m" }))).unwrap();
        assert_eq!(reply.status, 200);
        assert!(hits.load(std::sync::atomic::Ordering::SeqCst) <= 2);
        let health = &reply.body["health"]["conn:m"];
        assert_eq!(health["status"], "capacity");
        assert_eq!(health["kind"], "at_capacity");
        assert!(health["reason"].as_str().unwrap().contains("overloaded"));
        assert!(
            reply.body["checked"]["error"]
                .as_str()
                .unwrap()
                .contains("overloaded")
        );
        assert!(reply.body["connections"][0].get("key").is_none());
    }

    #[test]
    fn a_check_that_succeeds_is_recorded_in_the_usage_ledger() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            if let Ok(Some(mut request)) = server.recv_timeout(std::time::Duration::from_secs(10)) {
                let mut sink = String::new();
                let _ = std::io::Read::read_to_string(request.as_reader(), &mut sink);
                let body = json!({
                    "choices": [{ "message": { "content": "ok" } }],
                    "usage": { "prompt_tokens": 12, "completion_tokens": 2 }
                });
                let header =
                    tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap();
                let _ = request.respond(
                    tiny_http::Response::from_string(body.to_string()).with_header(header),
                );
            }
        });
        let store = Arc::new(Store::open_in_memory().expect("store"));
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "conn", "provider": "compatible", "method": "api_key", "label": "Fine",
                    "status": "connected", "url": format!("http://127.0.0.1:{port}/v1"),
                    "models": [{ "id": "m", "name": "M", "efforts": ["off"] }], "key": "sk-test"
                }],
                "selection": { "connectionId": "conn", "modelId": "m", "effort": "off" },
                "routes": {}
            }),
        );
        let live = Arc::new(crate::server::Live::default());
        crate::api::model_health::check(&store, &live, "conn", "m").unwrap();
        let rows: Vec<Value> = store
            .all("usage_entries")
            .into_iter()
            .filter(|row| row["source"] == "model_check")
            .collect();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["status"], "succeeded");
        assert_eq!(store.health.view_of(&store, "conn:m")["status"], "fast");
    }

    fn models_call(
        store: &Arc<Store>,
        method: &'static str,
        path: &'static str,
        body: Value,
    ) -> Reply {
        let live = Arc::new(crate::server::Live::default());
        let runtime = crate::runtime::RuntimeManager::new(Arc::clone(&live));
        let query = std::collections::HashMap::new();
        let ctx = Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        };
        handle(&ctx).expect("handled")
    }

    #[test]
    fn an_empty_or_unknown_connection_or_model_is_refused_and_the_stored_selection_stays() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let kept = json!({ "connectionId": "conn", "modelId": "chat", "effort": "off" });
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "conn", "provider": "compatible", "method": "api_key", "label": "Provider",
                    "status": "connected", "url": "http://127.0.0.1:9/v1",
                    "models": [{ "id": "chat", "name": "Chat", "efforts": ["off"] }], "key": "sk-test"
                }],
                "selection": kept.clone(),
                "routes": {}
            }),
        );
        for (connection, model) in [
            ("conn", ""),
            ("conn", "  "),
            ("", "chat"),
            ("conn", "missing"),
            ("gone", "chat"),
        ] {
            let body = json!({ "connectionId": connection, "modelId": model, "effort": "off" });
            let refused = models_call(&store, "PUT", "/api/models/selection", body);
            assert_eq!(refused.status, 400, "{connection}/{model}");
            assert!(
                refused.body["error"]
                    .as_str()
                    .is_some_and(|reason| !reason.is_empty())
            );
        }
        let absent = models_call(&store, "PUT", "/api/models/selection", json!({}));
        assert_eq!(absent.status, 400);
        assert_eq!(store.setting("models").unwrap()["selection"], kept);
        let state = crate::api::resolved_models(&store);
        assert!(unknown_choice(&state, &kept).is_none());
        assert!(unknown_choice(&state, &crate::api::demo_selection()).is_none());
    }

    #[test]
    fn a_model_that_cannot_chat_is_refused_as_the_chat_model_a_backup_and_a_route() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "conn", "provider": "compatible", "method": "api_key", "label": "Provider",
                    "status": "connected", "url": "http://127.0.0.1:9/v1",
                    "models": [
                        { "id": "chat", "name": "Chat", "efforts": ["off"] },
                        { "id": "d3", "name": "d3", "efforts": ["off"], "purpose": "decision" }
                    ], "key": "sk-test"
                }],
                "selection": { "connectionId": "conn", "modelId": "chat", "effort": "off" },
                "routes": {}
            }),
        );
        let wrong = json!({ "connectionId": "conn", "modelId": "d3", "effort": "off" });
        let reason = "d3 is a decision or classifier model and cannot chat. Choose a chat model.";
        let chosen = models_call(&store, "PUT", "/api/models/selection", wrong.clone());
        assert_eq!(chosen.status, 400);
        assert_eq!(chosen.body["error"], reason);
        let backup = models_call(
            &store,
            "PUT",
            "/api/models/backups",
            json!({ "backups": [wrong.clone()] }),
        );
        assert_eq!(backup.status, 400);
        let route = models_call(
            &store,
            "PUT",
            "/api/models/routes",
            json!({ "lane": "schedule", "route": wrong }),
        );
        assert_eq!(route.status, 400);
        let fine = json!({ "connectionId": "conn", "modelId": "chat", "effort": "off" });
        assert_eq!(
            models_call(
                &store,
                "PUT",
                "/api/models/backups",
                json!({ "backups": [fine] })
            )
            .status,
            200
        );
        assert_eq!(
            store.setting("models").unwrap()["selection"]["modelId"],
            "chat"
        );
    }

    #[test]
    fn onboarding_cannot_finish_without_a_working_model() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        crate::api::settle_onboarding(&store);
        let live = Arc::new(crate::server::Live::default());
        let runtime = crate::runtime::RuntimeManager::new(Arc::clone(&live));
        let query = std::collections::HashMap::new();
        let finish = || {
            let ctx = Ctx {
                method: "PATCH",
                path: "/api/account",
                query: &query,
                body: json!({ "onboardingCompleted": true }),
                body_bytes: &[],
                content_type: "application/json",
                store: &store,
                live: &live,
                runtime: &runtime,
                owner: crate::api::OWNER,
            };
            handle(&ctx).unwrap()
        };
        let refused = finish();
        assert_eq!(refused.status, 409);
        assert_eq!(refused.body["step"], "brain");
        assert!(!crate::api::onboarding_completed(&store));
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "conn", "provider": "compatible", "method": "api_key", "label": "Mine",
                    "status": "connected", "url": "http://127.0.0.1:9/v1",
                    "models": [{ "id": "m", "name": "M", "efforts": ["off"] }], "key": "sk-test"
                }],
                "selection": { "connectionId": "conn", "modelId": "m", "effort": "off" },
                "routes": {}
            }),
        );
        assert_eq!(finish().status, 200);
        assert!(crate::api::onboarding_completed(&store));
    }
}
