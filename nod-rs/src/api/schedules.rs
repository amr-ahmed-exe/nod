use super::{Ctx, Reply, selected_model_override, text};
use crate::db::Store;
use crate::util::{Cron, base64url_encode, iso, iso_now, parse_iso, uuid, zone};
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_TITLE: usize = 200;
const MAX_PROMPT: usize = 20_000;
const MAX_CRON: usize = 200;
const MAX_TIME_ZONE: usize = 100;
const MAX_URL: usize = 2048;
const MAX_SUMMARY: usize = 4000;
const MAX_OBSERVATION_VALUE: usize = 4000;
const MAX_IDEA_TITLE: usize = 90;
const MAX_IDEA_WHEN: usize = 40;
const RUN_LIMIT_DEFAULT: usize = 20;
const RUN_LIMIT_MAX: usize = 100;
const CURSOR_MAX: usize = 500;
const EFFORTS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
const CREATE_FIELDS: [&str; 9] = [
    "kind",
    "cron",
    "runAt",
    "timeZone",
    "title",
    "prompt",
    "baselineObservation",
    "watch",
    "model",
];
const UPDATE_FIELDS: [&str; 10] = [
    "kind",
    "cron",
    "runAt",
    "timeZone",
    "title",
    "prompt",
    "baselineObservation",
    "watch",
    "enabled",
    "expectedRevision",
];
const OBSERVATION_FIELDS: [&str; 4] = ["status", "sourceUrl", "summary", "value"];
const MODEL_FIELDS: [&str; 3] = ["connectionId", "modelId", "effort"];

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if method == "GET" && path == "/api/schedules" {
        return Some(list(ctx));
    }
    if method == "POST" && path == "/api/schedules" {
        return Some(create(ctx));
    }
    if method == "GET" && path == "/api/schedules/ideas" {
        return Some(ideas(ctx));
    }
    if method == "GET" && path == "/api/schedule-runs" {
        return Some(runs(ctx));
    }
    if let Some(rest) = path.strip_prefix("/api/schedules/") {
        return Some(by_id(ctx, rest));
    }
    None
}

pub fn start_scheduler(store: std::sync::Arc<Store>, live: std::sync::Arc<crate::server::Live>) {
    super::schedule_runner::start_scheduler(store, live);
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

fn owned(value: &Value, owner: &str) -> bool {
    value
        .get("owner")
        .and_then(Value::as_str)
        .is_none_or(|stored| stored == owner)
}

fn object(body: &Value) -> Result<&serde_json::Map<String, Value>, String> {
    body.as_object()
        .ok_or_else(|| "Send the schedule as an object.".to_string())
}

fn only_fields(body: &Value, allowed: &[&str]) -> Result<(), String> {
    let fields = object(body)?;
    if let Some(key) = fields.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("Unknown schedule field '{key}'."));
    }
    Ok(())
}

fn parse_title(body: &Value) -> Result<String, String> {
    let title = text(body, "title").trim().to_string();
    if title.is_empty() || title.chars().count() > MAX_TITLE {
        return Err("Enter a schedule title.".to_string());
    }
    Ok(title)
}

fn parse_prompt(body: &Value) -> Result<String, String> {
    let prompt = text(body, "prompt").trim().to_string();
    if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT {
        return Err("Enter a schedule instruction.".to_string());
    }
    Ok(prompt)
}

fn parse_kind(body: &Value, fallback: &str) -> Result<String, String> {
    let kind = match body.get("kind") {
        None => fallback.to_string(),
        Some(Value::String(value)) => value.trim().to_string(),
        Some(_) => return Err("Choose a schedule kind of once or recurring.".to_string()),
    };
    if kind != "once" && kind != "recurring" {
        return Err("Choose a schedule kind of once or recurring.".to_string());
    }
    Ok(kind)
}

fn parse_time_zone(body: &Value, fallback: Option<&str>) -> Result<String, String> {
    let value = match body.get("timeZone") {
        None => fallback.map(str::to_string),
        Some(Value::String(value)) => Some(value.trim().to_string()),
        Some(_) => None,
    };
    let Some(name) = value.filter(|value| !value.is_empty()) else {
        return Err("Choose a valid time zone.".to_string());
    };
    if name.chars().count() > MAX_TIME_ZONE || name.parse::<chrono_tz::Tz>().is_err() {
        return Err("Choose a valid time zone.".to_string());
    }
    Ok(name)
}

fn parse_cron(body: &Value) -> Result<Option<String>, String> {
    match body.get("cron") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            let cron = value.trim().to_string();
            if cron.is_empty() || cron.len() > MAX_CRON {
                return Err("Check the schedule and time zone.".to_string());
            }
            Ok(Some(cron))
        }
        Some(_) => Err("Check the schedule and time zone.".to_string()),
    }
}

fn parse_run_at(body: &Value) -> Result<Option<String>, String> {
    match body.get("runAt") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => parse_iso(value)
            .map(|value| Some(iso(value)))
            .ok_or_else(|| "Enter a valid date and time for runAt.".to_string()),
        Some(_) => Err("Enter a valid date and time for runAt.".to_string()),
    }
}

fn parse_watch(body: &Value, kind: &str) -> Result<Option<Vec<String>>, String> {
    let watch = match body.get("watch") {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => value,
    };
    if kind == "once" {
        return Err("Only a recurring schedule can watch accounts.".to_string());
    }
    let Some(items) = watch.as_array() else {
        return Err("Watch accepts between 1 and 10 connection IDs.".to_string());
    };
    if items.is_empty() || items.len() > 10 {
        return Err("Watch accepts between 1 and 10 connection IDs.".to_string());
    }
    let mut clean = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.as_str().filter(|value| valid_uuid(value)) else {
            return Err("Watched connections must be valid IDs.".to_string());
        };
        clean.push(id.to_string());
    }
    Ok(Some(clean))
}

fn parse_baseline(body: &Value) -> Result<Option<Value>, String> {
    let Some(value) = body.get("baselineObservation") else {
        return Ok(None);
    };
    if value.is_null() {
        return Err("Check the observation values.".to_string());
    }
    let mut observation = parse_observation(value)?;
    observation["checkedAt"] = json!(iso_now());
    Ok(Some(observation))
}

fn parse_observation(value: &Value) -> Result<Value, String> {
    let fields = object(value)?;
    if let Some(key) = fields
        .keys()
        .find(|key| !OBSERVATION_FIELDS.contains(&key.as_str()))
    {
        return Err(format!("Unknown observation field '{key}'."));
    }
    let status = text(value, "status");
    let source_url = text(value, "sourceUrl").trim().to_string();
    let summary = text(value, "summary").trim().to_string();
    if !matches!(status.as_str(), "verified" | "unavailable")
        || source_url.is_empty()
        || source_url.chars().count() > MAX_URL
        || !(source_url.starts_with("http://") || source_url.starts_with("https://"))
        || source_url
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        || summary.is_empty()
        || summary.chars().count() > MAX_SUMMARY
    {
        return Err("Check the observation values.".to_string());
    }
    let observed = if status == "verified" {
        let value = text(value, "value").trim().to_string();
        if value.is_empty() || value.chars().count() > MAX_OBSERVATION_VALUE {
            return Err("Check the observation values.".to_string());
        }
        json!(value)
    } else {
        if value.get("value").is_some_and(|value| !value.is_null()) {
            return Err("Check the observation values.".to_string());
        }
        Value::Null
    };
    Ok(json!({
        "status": status,
        "sourceUrl": source_url,
        "summary": summary,
        "value": observed
    }))
}

fn parse_model(body: &Value, store: &Store) -> Result<Value, String> {
    let Some(value) = body.get("model") else {
        return Ok(Value::Null);
    };
    if value.is_null() {
        return Ok(Value::Null);
    }
    let fields = object(value)?;
    if let Some(key) = fields
        .keys()
        .find(|key| !MODEL_FIELDS.contains(&key.as_str()))
    {
        return Err(format!("Unknown model field '{key}'."));
    }
    let connection = text(value, "connectionId");
    let model = text(value, "modelId").trim().to_string();
    let effort = text(value, "effort");
    if !valid_uuid(&connection)
        || model.is_empty()
        || model.chars().count() > 200
        || !EFFORTS.contains(&effort.as_str())
    {
        return Err("Choose a valid model.".to_string());
    }
    let selection = json!({ "connectionId": connection, "modelId": model, "effort": effort });
    if selected_model_override(store, Some(&selection)).is_none() {
        return Err("Choose a connected model.".to_string());
    }
    Ok(selection)
}

fn next_occurrence(schedule: &Value, after: chrono::DateTime<chrono::Utc>) -> Option<String> {
    if schedule.get("enabled").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    if text(schedule, "kind") == "once" {
        return schedule
            .get("runAt")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    super::schedule_runner::next_run_at(&text(schedule, "cron"), &text(schedule, "timeZone"), after)
}

fn validate_cron(cron: &str, time_zone: &str) -> Result<(), String> {
    let Some(parsed) = Cron::parse(cron) else {
        return Err("Check the schedule and time zone.".to_string());
    };
    if parsed
        .next_runs(chrono::Utc::now(), zone(time_zone), 1)
        .is_empty()
    {
        return Err("Check the schedule and time zone.".to_string());
    }
    Ok(())
}

fn validate_timing(
    kind: &str,
    cron: Option<&str>,
    run_at: Option<&str>,
    time_zone: &str,
    enabled: bool,
    zone_changed: bool,
) -> Result<(), String> {
    if zone_changed && time_zone.parse::<chrono_tz::Tz>().is_err() {
        return Err("Choose a valid time zone.".to_string());
    }
    if kind == "once" {
        if cron.is_some() {
            return Err(
                "A one-off schedule needs one exact date and time, with its UTC offset."
                    .to_string(),
            );
        }
        let Some(run_at) = run_at else {
            return Err(
                "A one-off schedule needs one exact date and time, with its UTC offset."
                    .to_string(),
            );
        };
        let Some(at) = parse_iso(run_at) else {
            return Err(
                "A one-off schedule needs one exact date and time, with its UTC offset."
                    .to_string(),
            );
        };
        if enabled && at <= chrono::Utc::now() {
            return Err("Choose a future date and time.".to_string());
        }
    } else {
        let Some(cron) = cron else {
            return Err("Use a five-field cron schedule for recurring work.".to_string());
        };
        if run_at.is_some() || cron.split_whitespace().count() != 5 {
            return Err("Use a five-field cron schedule for recurring work.".to_string());
        }
        validate_cron(cron, time_zone)?;
    }
    Ok(())
}

fn schedule_view(store: &Store, schedule: &Value) -> Value {
    let id = text(schedule, "id");
    let owner = schedule
        .get("owner")
        .and_then(Value::as_str)
        .unwrap_or(super::OWNER);
    let watch = schedule
        .get("watch")
        .filter(|value| value.is_array())
        .cloned()
        .unwrap_or(Value::Null);
    let model = schedule
        .get("model")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or(Value::Null);
    let baseline = schedule
        .get("baselineObservation")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or(Value::Null);
    json!({
        "id": id,
        "title": text(schedule, "title"),
        "prompt": text(schedule, "prompt"),
        "kind": text(schedule, "kind"),
        "cron": schedule.get("cron").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "runAt": schedule.get("runAt").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "timeZone": text(schedule, "timeZone"),
        "enabled": schedule.get("enabled").and_then(Value::as_bool).unwrap_or(false),
        "revision": schedule.get("revision").and_then(Value::as_i64).unwrap_or(0),
        "nextRun": schedule.get("nextRun").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "lastRun": latest_run(store, &id, owner).map(|run| run_view(store, &run)).unwrap_or(Value::Null),
        "activeRun": active_run(store, schedule).unwrap_or(Value::Null),
        "baselineObservation": baseline,
        "watch": watch,
        "model": model,
        "botId": schedule
            .get("agentId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map_or(Value::Null, |id| json!(id)),
        "monthlyUsd": Value::Null
    })
}

fn latest_run(store: &Store, schedule_id: &str, owner: &str) -> Option<Value> {
    store
        .all("schedule-runs")
        .into_iter()
        .filter(|run| text(run, "scheduleId") == schedule_id && owned(run, owner))
        .max_by(|a, b| {
            text(a, "createdAt")
                .cmp(&text(b, "createdAt"))
                .then_with(|| text(a, "id").cmp(&text(b, "id")))
        })
}

fn active_run(store: &Store, schedule: &Value) -> Option<Value> {
    let active = schedule.get("activeRun")?.as_object()?;
    let turn_id = active.get("turnId").and_then(Value::as_str)?;
    if turn_id.is_empty() {
        return None;
    }
    let schedule_id = text(schedule, "id");
    let owner = schedule
        .get("owner")
        .and_then(Value::as_str)
        .unwrap_or(super::OWNER);
    let run = store.all("schedule-runs").into_iter().find(|run| {
        text(run, "turnId") == turn_id
            && text(run, "scheduleId") == schedule_id
            && owned(run, owner)
    });
    let status = match run
        .as_ref()
        .and_then(|run| run.get("status"))
        .and_then(Value::as_str)
    {
        Some("queued") => "queued",
        Some("running") => "running",
        Some("waiting") => "waiting",
        Some(_) => return None,
        None => match active.get("status").and_then(Value::as_str) {
            Some("queued") => "queued",
            Some("running") => "running",
            Some("waiting") => "waiting",
            _ => return None,
        },
    };
    Some(json!({
        "turnId": turn_id,
        "status": status,
        "questionMessageId": active.get("questionMessageId").cloned().unwrap_or(Value::Null)
    }))
}

fn message_preview(text: &str) -> String {
    let value: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    if value.len() > 160 {
        let mut preview: String = value.into_iter().take(159).collect();
        preview = preview.trim_end().to_string();
        preview.push('…');
        preview
    } else {
        value.into_iter().collect()
    }
}

fn run_view(_store: &Store, run: &Value) -> Value {
    let message_text = run
        .get("messageText")
        .and_then(Value::as_str)
        .map(|value| value.chars().take(4000).collect::<String>());
    let message_text = message_text.as_deref();
    let observation = match run.get("observation").filter(|value| value.is_object()) {
        Some(observation) => {
            let mut observation = observation.clone();
            if !observation.get("checkedAt").is_some_and(Value::is_string)
                && let Some(observed_at) = run.get("observedAt").and_then(Value::as_str)
            {
                observation["checkedAt"] = json!(observed_at);
            }
            observation
        }
        None => Value::Null,
    };
    json!({
        "id": text(run, "id"),
        "scheduleId": text(run, "scheduleId"),
        "title": text(run, "title"),
        "turnId": text(run, "turnId"),
        "scheduledFor": text(run, "scheduledFor"),
        "timeZone": text(run, "timeZone"),
        "createdAt": text(run, "createdAt"),
        "status": text(run, "status"),
        "error": run.get("error").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "observation": observation,
        "messageId": run.get("messageId").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "messagePreview": message_text.map(message_preview),
        "messageText": message_text.map(|value| json!(value)).unwrap_or(Value::Null),
        "attachmentMessageId": run.get("attachmentMessageId").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null)
    })
}

fn list(ctx: &Ctx) -> Reply {
    let mut schedules: Vec<Value> = ctx
        .store
        .all("schedules")
        .into_iter()
        .filter(|schedule| owned(schedule, ctx.owner))
        .collect();
    schedules.sort_by(|a, b| {
        text(b, "createdAt")
            .cmp(&text(a, "createdAt"))
            .then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
    Reply::ok(Value::Array(
        schedules
            .iter()
            .take(200)
            .map(|schedule| schedule_view(ctx.store, schedule))
            .collect(),
    ))
}

fn create(ctx: &Ctx) -> Reply {
    if let Err(error) = only_fields(&ctx.body, &CREATE_FIELDS) {
        return Reply::error(400, error);
    }
    let title = match parse_title(&ctx.body) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    let prompt = match parse_prompt(&ctx.body) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    let kind = match parse_kind(&ctx.body, "recurring") {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    let zone_default = crate::util::local_zone().name().to_string();
    let time_zone = match parse_time_zone(&ctx.body, Some(&zone_default)) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    let cron = match parse_cron(&ctx.body) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    let run_at = match parse_run_at(&ctx.body) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = validate_timing(
        &kind,
        cron.as_deref(),
        run_at.as_deref(),
        &time_zone,
        true,
        true,
    ) {
        return Reply::error(400, error);
    }
    let watch = match parse_watch(&ctx.body, &kind) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    if let Some(watch) = &watch
        && !super::schedule_runner::watchable(ctx.store, watch)
    {
        return Reply::error(
            400,
            "One of these accounts has no change signal, so this schedule cannot skip unchanged runs. Save it without watch.",
        );
    }
    let baseline = match parse_baseline(&ctx.body) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    let model = match parse_model(&ctx.body, ctx.store) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };

    let id = uuid();
    let now = iso_now();
    let once = kind == "once";
    let mut schedule = json!({
        "id": id.clone(),
        "owner": ctx.owner,
        "title": title,
        "prompt": prompt,
        "kind": json!(kind),
        "cron": if once { Value::Null } else { json!(cron) },
        "runAt": if once { json!(run_at) } else { Value::Null },
        "timeZone": time_zone,
        "enabled": true,
        "revision": 0,
        "nextRun": Value::Null,
        "activeRun": Value::Null,
        "baselineObservation": baseline.unwrap_or(Value::Null),
        "watch": watch.map(|watch| json!(watch)).unwrap_or(Value::Null),
        "watchMarker": Value::Null,
        "model": model,
        "skipped": json!([]),
        "createdAt": now
    });
    schedule["nextRun"] = json!(next_occurrence(&schedule, chrono::Utc::now()));
    if let Err(error) = ctx.store.put("schedules", &id, &schedule) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    let mut view = schedule_view(ctx.store, &schedule);
    if let Some(offer) = super::phone_offer::offer(ctx.store) {
        view["phoneOffer"] = offer;
    }
    Reply::ok(view)
}

fn by_id(ctx: &Ctx, rest: &str) -> Reply {
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    let id = parts.first().copied().unwrap_or("");
    if !valid_uuid(id) {
        return Reply::error(400, "Check the schedule identifier.");
    }
    let action = parts.get(1).copied();
    match (
        ctx.method,
        action,
        parts.get(2).copied(),
        parts.get(3).copied(),
    ) {
        ("GET", None, _, _) => read(ctx, id),
        ("PATCH", None, _, _) => update(ctx, id),
        ("DELETE", None, _, _) => remove(ctx, id),
        ("PUT", Some("model"), _, _) => set_model(ctx, id),
        ("POST" | "GET", Some("preview"), None, _) => preview(ctx, id),
        ("POST", Some("run"), None, _) => start_schedule_run(ctx, id),
        ("POST", Some("runs"), Some(turn_id), Some("stop")) => stop_schedule_run(ctx, id, turn_id),
        _ => Reply::error(404, "Schedule endpoint not found."),
    }
}

fn stored(ctx: &Ctx, id: &str) -> Option<Value> {
    ctx.store
        .get("schedules", id)
        .filter(|schedule| owned(schedule, ctx.owner))
}

fn read(ctx: &Ctx, id: &str) -> Reply {
    match stored(ctx, id) {
        Some(schedule) => Reply::ok(schedule_view(ctx.store, &schedule)),
        None => Reply::error(404, "Schedule not found."),
    }
}

fn update(ctx: &Ctx, id: &str) -> Reply {
    if let Err(error) = only_fields(&ctx.body, &UPDATE_FIELDS) {
        return Reply::error(400, error);
    }
    let Some(previous) = stored(ctx, id) else {
        return Reply::error(404, "Schedule not found.");
    };
    let expected_revision = match ctx.body.get("expectedRevision") {
        None => None,
        Some(value) => match value.as_i64() {
            Some(revision) if revision >= 0 => Some(revision),
            _ => return Reply::error(400, "Check the expected revision."),
        },
    };
    let current_revision = previous
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if let Some(expected) = expected_revision
        && expected != current_revision
    {
        return Reply::error(409, "The schedule changed. Review it before asking again.");
    }

    let mut changed = false;
    let mut next = previous.clone();
    let previous_kind = text(&previous, "kind");
    let kind = match ctx.body.get("kind") {
        None | Some(Value::Null) => previous_kind.clone(),
        Some(_) => match parse_kind(&ctx.body, &previous_kind) {
            Ok(value) => {
                changed = true;
                value
            }
            Err(error) => return Reply::error(400, error),
        },
    };
    if kind != previous_kind {
        next["cron"] = Value::Null;
        next["runAt"] = Value::Null;
    }
    next["kind"] = json!(kind.clone());

    if ctx.body.get("title").is_some() {
        match parse_title(&ctx.body) {
            Ok(value) => {
                next["title"] = json!(value);
                changed = true;
            }
            Err(error) => return Reply::error(400, error),
        }
    }
    if ctx.body.get("prompt").is_some() {
        match parse_prompt(&ctx.body) {
            Ok(value) => {
                next["prompt"] = json!(value);
                changed = true;
            }
            Err(error) => return Reply::error(400, error),
        }
    }
    if ctx.body.get("timeZone").is_some() {
        match parse_time_zone(&ctx.body, Some(&text(&previous, "timeZone"))) {
            Ok(value) => {
                next["timeZone"] = json!(value);
                changed = true;
            }
            Err(error) => return Reply::error(400, error),
        }
    }
    if ctx.body.get("cron").is_some() {
        match parse_cron(&ctx.body) {
            Ok(value) => {
                next["cron"] = value.map(|value| json!(value)).unwrap_or(Value::Null);
                changed = true;
            }
            Err(error) => return Reply::error(400, error),
        }
    }
    if ctx.body.get("runAt").is_some() {
        match parse_run_at(&ctx.body) {
            Ok(value) => {
                next["runAt"] = value.map(|value| json!(value)).unwrap_or(Value::Null);
                changed = true;
            }
            Err(error) => return Reply::error(400, error),
        }
    } else if kind == "recurring" {
        next["runAt"] = Value::Null;
    }
    if ctx.body.get("enabled").is_some() {
        let Some(enabled) = ctx.body.get("enabled").and_then(Value::as_bool) else {
            return Reply::error(400, "Choose whether the schedule is enabled.");
        };
        next["enabled"] = json!(enabled);
        changed = true;
    }
    let watch = if ctx.body.get("watch").is_some() {
        match parse_watch(&ctx.body, &kind) {
            Ok(value) => {
                changed = true;
                value
            }
            Err(error) => return Reply::error(400, error),
        }
    } else if previous_kind == "once" || kind == "once" {
        None
    } else {
        previous
            .get("watch")
            .filter(|value| value.is_array())
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
    };
    if let Some(watch) = &watch
        && !super::schedule_runner::watchable(ctx.store, watch)
    {
        return Reply::error(
            400,
            "One of these accounts has no change signal, so this schedule cannot skip unchanged runs. Save it without watch.",
        );
    }
    next["watch"] = watch.map(|watch| json!(watch)).unwrap_or(Value::Null);
    let baseline = match parse_baseline(&ctx.body) {
        Ok(Some(value)) => {
            changed = true;
            value
        }
        Ok(None) => prior_json(&previous, "baselineObservation"),
        Err(error) => return Reply::error(400, error),
    };
    next["baselineObservation"] = baseline;
    if !changed {
        return Reply::error(400, "Choose a schedule detail to update.");
    }
    if !previous
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && ctx.body.get("enabled").and_then(Value::as_bool) == Some(false)
        && ctx.body.as_object().map(|fields| {
            fields
                .keys()
                .filter(|key| key.as_str() != "expectedRevision")
                .count()
        }) == Some(1)
    {
        return Reply::ok(schedule_view(ctx.store, &previous));
    }

    let enabled = next
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let zone_changed = ctx.body.get("timeZone").is_some();
    let check_future = ctx.body.get("enabled").and_then(Value::as_bool) == Some(true)
        || ctx.body.get("runAt").is_some();
    if let Err(error) = validate_timing(
        &kind,
        next.get("cron").and_then(Value::as_str),
        next.get("runAt").and_then(Value::as_str),
        &text(&next, "timeZone"),
        enabled && check_future,
        zone_changed,
    ) {
        return Reply::error(400, error);
    }

    let timing_changed = ["kind", "cron", "runAt", "timeZone", "enabled"]
        .iter()
        .any(|key| ctx.body.get(*key).is_some());
    if timing_changed {
        next["skipped"] = json!([]);
    }
    next["nextRun"] =
        if !timing_changed && enabled && previous.get("nextRun").is_some_and(Value::is_string) {
            previous["nextRun"].clone()
        } else {
            json!(next_occurrence(&next, chrono::Utc::now()))
        };
    next["revision"] = json!(current_revision + 1);
    if let Err(error) = ctx.store.put("schedules", id, &next) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(schedule_view(ctx.store, &next))
}

fn prior_json(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or(Value::Null)
}

fn preview(ctx: &Ctx, id: &str) -> Reply {
    let previous = match stored(ctx, id) {
        Some(schedule) => schedule,
        None => return Reply::error(404, "Schedule not found."),
    };
    if ctx.method == "POST"
        && let Err(error) = only_fields(&ctx.body, &["cron", "runAt", "timeZone"])
    {
        return Reply::error(400, error);
    }
    let mut next = previous.clone();
    if ctx.body.get("timeZone").is_some() {
        match parse_time_zone(&ctx.body, Some(&text(&previous, "timeZone"))) {
            Ok(value) => next["timeZone"] = json!(value),
            Err(error) => return Reply::error(400, error),
        }
    }
    if ctx.body.get("cron").is_some() {
        match parse_cron(&ctx.body) {
            Ok(value) => next["cron"] = value.map(|value| json!(value)).unwrap_or(Value::Null),
            Err(error) => return Reply::error(400, error),
        }
    }
    if ctx.body.get("runAt").is_some() {
        match parse_run_at(&ctx.body) {
            Ok(value) => next["runAt"] = value.map(|value| json!(value)).unwrap_or(Value::Null),
            Err(error) => return Reply::error(400, error),
        }
    }
    let kind = text(&next, "kind");
    if let Err(error) = validate_timing(
        &kind,
        next.get("cron").and_then(Value::as_str),
        next.get("runAt").and_then(Value::as_str),
        &text(&next, "timeZone"),
        false,
        ctx.body.get("timeZone").is_some(),
    ) {
        return Reply::error(400, error);
    }
    if kind == "once"
        && let Some(run_at) = next.get("runAt").and_then(Value::as_str)
        && parse_iso(run_at).is_some_and(|at| at <= chrono::Utc::now())
    {
        return Reply::ok(json!({ "nextRun": Value::Null }));
    }
    next["enabled"] = json!(true);
    Reply::ok(json!({ "nextRun": next_occurrence(&next, chrono::Utc::now()) }))
}

fn set_model(ctx: &Ctx, id: &str) -> Reply {
    if let Err(error) = only_fields(&ctx.body, &["model"]) {
        return Reply::error(400, error);
    }
    let model = match parse_model(&ctx.body, ctx.store) {
        Ok(value) => value,
        Err(error) => return Reply::error(400, error),
    };
    let Some(mut schedule) = ctx
        .store
        .get("schedules", id)
        .filter(|schedule| owned(schedule, ctx.owner))
    else {
        return Reply::error(404, "Schedule not found.");
    };
    schedule["model"] = model;
    if let Err(error) = ctx.store.put("schedules", id, &schedule) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(schedule_view(ctx.store, &schedule))
}

fn remove(ctx: &Ctx, id: &str) -> Reply {
    if stored(ctx, id).is_none() {
        return Reply::error(404, "Schedule not found.");
    }
    ctx.store.delete("schedules", id);
    ctx.refresh();
    Reply::ok(json!({ "ok": true }))
}

fn start_schedule_run(ctx: &Ctx, id: &str) -> Reply {
    if let Err(error) = only_fields(&ctx.body, &["requestId", "expectedRevision"]) {
        return Reply::error(400, error);
    }
    let request_id = text(&ctx.body, "requestId");
    if !valid_uuid(&request_id) {
        return Reply::error(400, "Check the run request.");
    }
    let expected_revision = match ctx.body.get("expectedRevision").and_then(Value::as_i64) {
        Some(revision) if revision >= 0 => revision,
        _ => return Reply::error(400, "Check the run request."),
    };
    let Some(schedule) = ctx
        .store
        .get("schedules", id)
        .filter(|schedule| owned(schedule, ctx.owner))
    else {
        return Reply::error(404, "Schedule not found.");
    };
    if let Some(previous) = ctx
        .store
        .all("schedule-runs")
        .into_iter()
        .find(|run| text(run, "jobId") == request_id && text(run, "scheduleId") == id)
    {
        return Reply::ok(json!({
            "turnId": text(&previous, "turnId"),
            "activeRun": active_run(ctx.store, &schedule).unwrap_or(Value::Null)
        }));
    }
    let current_revision = schedule
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if expected_revision != current_revision {
        return Reply::error(409, "The schedule changed. Review it before asking again.");
    }
    if active_run(ctx.store, &schedule).is_some() {
        return Reply::error(
            409,
            "This schedule already has a run in progress or waiting for your answer.",
        );
    }
    let Some(active) = super::schedule_runner::begin_now(
        std::sync::Arc::clone(ctx.store),
        std::sync::Arc::clone(ctx.live),
        id,
        schedule.clone(),
        super::schedule_runner::RunInput {
            scheduled_for: Some(&iso_now()),
            note: "\nThe owner started this run with Run now.",
            job_id: Some(&request_id),
            skipped: &[],
        },
    ) else {
        return Reply::error(
            409,
            "This schedule already has a run in progress or waiting for your answer.",
        );
    };
    ctx.refresh();
    let refreshed = ctx.store.get("schedules", id).unwrap_or(schedule);
    Reply::ok(json!({
        "turnId": active.get("turnId").cloned().unwrap_or(Value::Null),
        "activeRun": active_run(ctx.store, &refreshed).unwrap_or(active)
    }))
}

fn stop_schedule_run(ctx: &Ctx, id: &str, turn_id: &str) -> Reply {
    if !valid_uuid(turn_id) {
        return Reply::error(400, "Check the schedule run identifier.");
    }
    match super::schedule_runner::stop(ctx.store, ctx.live, ctx.owner, id, turn_id) {
        Ok(()) => {
            ctx.refresh();
            Reply::ok(json!({ "ok": true }))
        }
        Err(error) => Reply::error(404, error),
    }
}

fn runs(ctx: &Ctx) -> Reply {
    let limit = match ctx.param("limit") {
        None => RUN_LIMIT_DEFAULT,
        Some(value) => match value.parse::<usize>() {
            Ok(limit) if (1..=RUN_LIMIT_MAX).contains(&limit) => limit,
            _ => return Reply::error(400, "Check the run history limit."),
        },
    };
    let schedule_id = match ctx.param("scheduleId") {
        None => None,
        Some(value) if valid_uuid(&value) => Some(value),
        Some(_) => return Reply::error(400, "Check the schedule identifier."),
    };
    let cursor = match ctx.param("cursor") {
        None => None,
        Some(value) => match decode_cursor(&value) {
            Some(cursor) => Some(cursor),
            None => return Reply::error(400, "This history cursor is invalid."),
        },
    };
    let mut page: Vec<Value> = ctx
        .store
        .all("schedule-runs")
        .into_iter()
        .filter(|run| owned(run, ctx.owner))
        .filter(|run| {
            schedule_id
                .as_deref()
                .map(|id| text(run, "scheduleId") == id)
                .unwrap_or(true)
        })
        .filter(|run| {
            cursor.as_ref().is_none_or(|(created_at, id)| {
                (text(run, "createdAt"), text(run, "id")) < (created_at.clone(), id.clone())
            })
        })
        .collect();
    page.sort_by(|a, b| {
        text(b, "createdAt")
            .cmp(&text(a, "createdAt"))
            .then_with(|| text(b, "id").cmp(&text(a, "id")))
    });
    let has_more = page.len() > limit;
    page.truncate(limit);
    let next_cursor = has_more
        .then(|| page.last())
        .flatten()
        .map(|run| encode_cursor(&text(run, "createdAt"), &text(run, "id")));
    Reply::ok(json!({
        "runs": page.iter().map(|run| run_view(ctx.store, run)).collect::<Vec<_>>(),
        "nextCursor": next_cursor
    }))
}

fn encode_cursor(created_at: &str, id: &str) -> String {
    let cursor = json!({ "createdAt": created_at, "id": id });
    base64url_encode(cursor.to_string().as_bytes())
}

fn base64url_decode(value: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(value.len() * 3 / 4);
    let mut accumulator: u32 = 0;
    let mut bits = 0;
    for character in value.chars() {
        let digit = match character {
            'A'..='Z' => character as u32 - 'A' as u32,
            'a'..='z' => character as u32 - 'a' as u32 + 26,
            '0'..='9' => character as u32 - '0' as u32 + 52,
            '-' => 62,
            '_' => 63,
            '=' => continue,
            _ => return None,
        };
        accumulator = (accumulator << 6) | digit;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push(((accumulator >> bits) & 0xff) as u8);
        }
    }
    Some(output)
}

fn decode_cursor(value: &str) -> Option<(String, String)> {
    if value.is_empty() || value.len() > CURSOR_MAX {
        return None;
    }
    let bytes = base64url_decode(value)?;
    let parsed: Value = serde_json::from_slice(&bytes).ok()?;
    let created_at = parsed.get("createdAt")?.as_str()?.to_string();
    let id = parsed.get("id")?.as_str()?.to_string();
    parse_iso(&created_at)?;
    if !valid_uuid(&id) {
        return None;
    }
    Some((created_at, id))
}

fn comparable(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn idea_label(text: &str, limit: usize) -> Option<String> {
    let value = text
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let value = value.trim_end_matches(['.', '!']).to_string();
    if value
        .chars()
        .next()
        .is_some_and(|character| character.is_alphabetic())
        && value.chars().count() <= limit
    {
        Some(value)
    } else {
        None
    }
}

fn stored_ideas(ctx: &Ctx, allow_sensitive: bool) -> Vec<Value> {
    let stored = ctx
        .store
        .setting("schedule_ideas")
        .and_then(|value| value.get("ideas").cloned())
        .or_else(|| ctx.store.setting("schedule_ideas"))
        .unwrap_or_else(|| json!([]));
    let Some(items) = stored.as_array() else {
        return Vec::new();
    };
    let existing: Vec<String> = ctx
        .store
        .all("schedules")
        .iter()
        .map(|schedule| comparable(&text(schedule, "title")))
        .collect();
    let mut seen = HashSet::new();
    let mut ideas = Vec::new();
    for item in items {
        let Some(title) = idea_label(&text(item, "title"), MAX_IDEA_TITLE) else {
            continue;
        };
        let Some(when) = idea_label(&text(item, "when"), MAX_IDEA_WHEN) else {
            continue;
        };
        let sensitive = item.get("sensitive").and_then(Value::as_bool) != Some(false);
        let app = item
            .get("app")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if title.split_whitespace().count() > 10
            || (sensitive && !allow_sensitive)
            || existing.contains(&comparable(&title))
            || !seen.insert(comparable(&title))
        {
            continue;
        }
        let mut idea = json!({ "title": title, "when": when });
        if let Some(app) = app {
            idea["app"] = json!(app);
        }
        if sensitive {
            idea["sensitive"] = json!(true);
        }
        ideas.push(idea);
        if ideas.len() == 3 {
            break;
        }
    }
    ideas
}

fn ideas(ctx: &Ctx) -> Reply {
    let memory = ctx
        .store
        .setting("memory_settings")
        .unwrap_or_else(|| json!({}));
    let saving = memory
        .get("saving")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let allow_sensitive = memory
        .get("sensitive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ideas = if saving {
        stored_ideas(ctx, allow_sensitive)
    } else {
        Vec::new()
    };
    Reply::ok(json!({ "ideas": ideas })).with_header("cache-control", "no-store")
}

#[allow(dead_code)]
pub fn record_observation(
    store: &Store,
    live: &crate::server::Live,
    owner: &str,
    turn_id: &str,
    raw: &Value,
) -> Result<Value, String> {
    if !valid_uuid(turn_id) {
        return Err("Check the run identifier.".to_string());
    }
    let observation = parse_observation(raw)?;
    let mut run = store
        .all("schedule-runs")
        .into_iter()
        .find(|run| {
            text(run, "turnId") == turn_id && text(run, "status") == "running" && owned(run, owner)
        })
        .ok_or_else(|| "This task has no active scheduled run.".to_string())?;
    if run.get("observation").is_some_and(|value| !value.is_null()) {
        return Err("This run already has a saved observation.".to_string());
    }
    let schedule_id = text(&run, "scheduleId");
    let checked_at = iso_now();
    let mut saved = observation;
    saved["checkedAt"] = json!(checked_at);
    let previous = store
        .all("schedule-runs")
        .into_iter()
        .filter(|row| text(row, "scheduleId") == schedule_id && owned(row, owner))
        .filter_map(|row| {
            row.get("observation")
                .filter(|value| text(value, "status") == "verified")
                .cloned()
        })
        .chain(
            store
                .get("schedules", &schedule_id)
                .filter(|schedule| owned(schedule, owner))
                .and_then(|schedule| schedule.get("baselineObservation").cloned())
                .filter(|value| !value.is_null()),
        )
        .max_by(|a, b| text(a, "checkedAt").cmp(&text(b, "checkedAt")));
    run["observation"] = saved.clone();
    run["observedAt"] = json!(checked_at);
    store.put("schedule-runs", &text(&run, "id"), &run)?;
    live.broadcast(&json!({ "type": "refresh" }));
    Ok(json!({
        "observation": saved,
        "previous": previous.unwrap_or(Value::Null)
    }))
}

pub fn create_from_chat(
    store: &Store,
    live: &crate::server::Live,
    raw_title: &str,
    raw_cron: &str,
    raw_prompt: &str,
) -> Option<Value> {
    let title = raw_title.trim();
    let prompt = raw_prompt.trim();
    if title.is_empty() || prompt.is_empty() {
        return None;
    }
    let cron_expr = if Cron::parse(raw_cron.trim()).is_some() {
        raw_cron.trim()
    } else {
        "0 8 * * *"
    };
    let tz_name = crate::util::local_zone().name();

    if let Some(mut existing) = store
        .all("schedules")
        .into_iter()
        .find(|s| text(s, "title").eq_ignore_ascii_case(title))
    {
        let id = text(&existing, "id");
        existing["prompt"] = json!(prompt);
        existing["cron"] = json!(cron_expr);
        existing["timeZone"] = json!(tz_name);
        existing["enabled"] = json!(true);
        existing["nextRun"] = json!(super::schedule_runner::next_run_at(
            cron_expr,
            tz_name,
            chrono::Utc::now()
        ));
        let rev = existing
            .get("revision")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        existing["revision"] = json!(rev + 1);
        let _ = store.put("schedules", &id, &existing);
        live.broadcast(&json!({ "type": "refresh" }));
        return Some(schedule_view(store, &existing));
    }

    let id = uuid();
    let mut schedule = json!({
        "id": id.clone(),
        "owner": super::OWNER,
        "title": title,
        "prompt": prompt,
        "kind": "recurring",
        "cron": cron_expr,
        "runAt": Value::Null,
        "timeZone": tz_name,
        "enabled": true,
        "revision": 0,
        "nextRun": Value::Null,
        "activeRun": Value::Null,
        "baselineObservation": Value::Null,
        "watch": Value::Null,
        "watchMarker": Value::Null,
        "model": Value::Null,
        "skipped": json!([]),
        "createdAt": iso_now()
    });
    schedule["nextRun"] = json!(next_occurrence(&schedule, chrono::Utc::now()));
    let _ = store.put("schedules", &id, &schedule);
    live.broadcast(&json!({ "type": "refresh" }));
    Some(schedule_view(store, &schedule))
}

pub fn delete_by_id(store: &Store, id: &str) -> Value {
    let Some(schedule) = store.get("schedules", id) else {
        return json!({ "ok": false, "error": "That schedule is no longer there." });
    };
    let title = text(&schedule, "title");
    store.delete("schedules", id);
    json!({ "ok": true, "deleted": title, "id": id })
}

fn covers_removal(prompt: &str, title: &str) -> bool {
    let prompt = prompt.to_lowercase();
    let title = title.trim().to_lowercase();
    if title.chars().count() < 3 || !prompt.contains(&title) {
        return false;
    }
    [
        "delete",
        "remove",
        "cancel",
        "stop",
        "trash",
        "discard",
        "get rid of",
        "throw away",
        "clear",
    ]
    .iter()
    .any(|cue| prompt.contains(cue))
}

fn tool_error(message: impl Into<String>) -> crate::llm::ToolExecResult {
    crate::llm::ToolExecResult {
        content: json!({ "ok": false, "error": message.into() }).to_string(),
        is_error: true,
    }
}

pub fn delete_tool(
    store: &Store,
    live: &crate::server::Live,
    thread: &str,
    owner_started: bool,
    owner_prompt: &str,
    args: &Value,
) -> crate::llm::ToolExecResult {
    let requested = text(args, "schedule").trim().to_string();
    if requested.is_empty() {
        return tool_error("Name the schedule to delete.");
    }
    let schedules = store
        .all("schedules")
        .into_iter()
        .filter(|schedule| text(schedule, "id").eq_ignore_ascii_case(&requested))
        .collect::<Vec<_>>();
    let mut matches = if schedules.is_empty() {
        store
            .all("schedules")
            .into_iter()
            .filter(|schedule| {
                text(schedule, "title")
                    .trim()
                    .eq_ignore_ascii_case(&requested)
            })
            .collect::<Vec<_>>()
    } else {
        schedules
    };
    if matches.is_empty() {
        return tool_error(format!("No schedule is named \"{requested}\"."));
    }
    if matches.len() > 1 {
        return tool_error("More than one schedule has that name. Ask the owner which one.");
    }
    let schedule = matches.remove(0);
    if !owner_started {
        return tool_error("Only work the owner started in chat can delete a schedule.");
    }
    let id = text(&schedule, "id");
    let title = text(&schedule, "title");
    if covers_removal(owner_prompt, &title) {
        let result = delete_by_id(store, &id);
        if result.get("ok").and_then(Value::as_bool) == Some(true) {
            live.broadcast(&json!({ "type": "refresh" }));
        }
        return crate::llm::ToolExecResult {
            content: result.to_string(),
            is_error: result.get("ok").and_then(Value::as_bool) != Some(true),
        };
    }
    let kind = text(&schedule, "kind");
    let when = if kind == "once" {
        format!("at {}", text(&schedule, "runAt"))
    } else {
        format!("on the schedule {}", text(&schedule, "cron"))
    };
    let summary =
        format!("Deletes the schedule \"{title}\" ({when}). This cannot be undone from chat.");
    let requested = super::approvals::request(
        store,
        thread,
        "schedule_delete",
        &format!("Delete schedule \"{title}\""),
        &summary,
        json!({ "scheduleId": id, "title": title }),
    );
    if requested.is_ok() {
        live.broadcast(&json!({ "type": "refresh" }));
    }
    match requested {
        Ok(view) if text(&view, "status") == "pending" => crate::llm::ToolExecResult {
            content: json!({
                "ok": false,
                "status": "approval_required",
                "approvalId": text(&view, "id"),
                "title": title,
                "summary": summary
            })
            .to_string(),
            is_error: false,
        },
        Ok(view) => crate::llm::ToolExecResult {
            content: json!({
                "ok": false,
                "status": text(&view, "status"),
                "title": title
            })
            .to_string(),
            is_error: false,
        },
        Err(error) => tool_error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Ctx, dispatch, seed};
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn send(store: &Arc<Store>, method: &str, path: &str, body: Value) -> crate::api::Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let (path, raw_query) = path.split_once('?').unwrap_or((path, ""));
        let query = raw_query
            .split('&')
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect::<HashMap<_, _>>();
        dispatch(&Ctx {
            method,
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

    fn create_schedule(store: &Arc<Store>, body: Value) -> Value {
        let reply = send(store, "POST", "/api/schedules", body);
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        reply.body
    }

    #[test]
    fn create_and_list_use_the_upstream_payload_and_owner_scope() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let created = create_schedule(
            &store,
            json!({
                "title": "Daily review",
                "prompt": "Review the day",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "Europe/London"
            }),
        );
        let id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["revision"], json!(0));
        assert_eq!(created["enabled"], json!(true));
        assert_eq!(created["watch"], Value::Null);
        assert_eq!(created["model"], Value::Null);
        assert_eq!(created["baselineObservation"], Value::Null);
        assert_eq!(created["lastRun"], Value::Null);
        assert_eq!(created["activeRun"], Value::Null);
        assert_eq!(created["monthlyUsd"], Value::Null);
        assert!(created.get("createdAt").is_none());
        assert!(created["nextRun"].as_str().unwrap().ends_with('Z'));

        let list = send(&store, "GET", "/api/schedules", Value::Null);
        assert_eq!(list.status, 200);
        assert_eq!(list.body.as_array().unwrap().len(), 1);
        assert_eq!(list.body[0]["id"], json!(id));

        let foreign = "33333333-3333-4333-8333-333333333333";
        store
            .put(
                "schedules",
                foreign,
                &json!({
                    "id": foreign,
                    "owner": "other-owner",
                    "title": "Foreign",
                    "prompt": "No",
                    "kind": "recurring",
                    "cron": "0 8 * * *",
                    "timeZone": "UTC",
                    "enabled": true,
                    "revision": 0
                }),
            )
            .unwrap();
        let list = send(&store, "GET", "/api/schedules", Value::Null);
        assert_eq!(list.body.as_array().unwrap().len(), 1);
        assert_eq!(
            send(
                &store,
                "GET",
                &format!("/api/schedules/{foreign}"),
                Value::Null
            )
            .status,
            404
        );
        assert_eq!(
            send(&store, "GET", &format!("/api/schedules/{id}"), Value::Null).status,
            200
        );
    }

    #[test]
    fn create_validates_timing_cron_time_zone_and_watch() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        for body in [
            json!({
                "title": "Bad zone",
                "prompt": "Review",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "Mars/Olympus"
            }),
            json!({
                "title": "Bad cron",
                "prompt": "Review",
                "kind": "recurring",
                "cron": "0 8 * *",
                "timeZone": "UTC"
            }),
            json!({
                "title": "Past",
                "prompt": "Review",
                "kind": "once",
                "runAt": "2000-01-01T08:00:00Z",
                "timeZone": "UTC"
            }),
            json!({
                "title": "Watch once",
                "prompt": "Review",
                "kind": "once",
                "runAt": "2999-01-01T08:00:00Z",
                "timeZone": "UTC",
                "watch": ["11111111-1111-4111-8111-111111111111"]
            }),
            json!({
                "title": "Watch missing",
                "prompt": "Review",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "UTC",
                "watch": ["11111111-1111-4111-8111-111111111111"]
            }),
            json!({
                "title": "Watch too many",
                "prompt": "Review",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "UTC",
                "watch": [
                    "11111111-1111-4111-8111-111111111111",
                    "22222222-2222-4222-8222-222222222222",
                    "33333333-3333-4333-8333-333333333333",
                    "44444444-4444-4444-8444-444444444444",
                    "55555555-5555-4555-8555-555555555555",
                    "66666666-6666-4666-8666-666666666666",
                    "77777777-7777-4777-8777-777777777777",
                    "88888888-8888-4888-8888-888888888888",
                    "99999999-9999-4999-8999-999999999999",
                    "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                    "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"
                ]
            }),
            json!({
                "title": "Unknown field",
                "prompt": "Review",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "UTC",
                "extra": true
            }),
            json!({
                "title": "Bad observation",
                "prompt": "Review",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "UTC",
                "baselineObservation": {
                    "status": "verified",
                    "sourceUrl": "ftp://example.com",
                    "summary": "Check",
                    "value": "1"
                }
            }),
        ] {
            let reply = send(&store, "POST", "/api/schedules", body);
            assert_eq!(reply.status, 400, "{:?}", reply.body);
        }

        let app = "11111111-1111-4111-8111-111111111111";
        store
            .put("apps", app, &json!({ "id": app, "status": "connected" }))
            .unwrap();
        let created = create_schedule(
            &store,
            json!({
                "title": "Watch inbox",
                "prompt": "Check the inbox",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "UTC",
                "watch": [app],
                "baselineObservation": {
                    "status": "verified",
                    "sourceUrl": "https://example.com/state",
                    "summary": "One unread",
                    "value": "1"
                }
            }),
        );
        assert_eq!(created["watch"], json!([app]));
        assert!(created["baselineObservation"]["checkedAt"].is_string());
    }

    #[test]
    fn update_checks_the_revision_and_keeps_an_unchanged_next_run() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let created = create_schedule(
            &store,
            json!({
                "title": "Daily review",
                "prompt": "Review the day",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "UTC"
            }),
        );
        let id = created["id"].as_str().unwrap().to_string();
        let next = created["nextRun"].clone();
        let updated = send(
            &store,
            "PATCH",
            &format!("/api/schedules/{id}"),
            json!({ "title": "Renamed", "expectedRevision": 0 }),
        );
        assert_eq!(updated.status, 200, "{:?}", updated.body);
        assert_eq!(updated.body["title"], json!("Renamed"));
        assert_eq!(updated.body["revision"], json!(1));
        assert_eq!(updated.body["nextRun"], next);
        assert_eq!(
            send(
                &store,
                "PATCH",
                &format!("/api/schedules/{id}"),
                json!({ "title": "Stale", "expectedRevision": 0 })
            )
            .status,
            409
        );
        assert_eq!(
            send(&store, "PATCH", &format!("/api/schedules/{id}"), json!({})).status,
            400
        );
        let paused = send(
            &store,
            "PATCH",
            &format!("/api/schedules/{id}"),
            json!({ "enabled": false, "expectedRevision": 1 }),
        );
        assert_eq!(paused.status, 200, "{:?}", paused.body);
        assert_eq!(paused.body["nextRun"], Value::Null);
        assert_eq!(paused.body["revision"], json!(2));
        let resumed = send(
            &store,
            "PATCH",
            &format!("/api/schedules/{id}"),
            json!({ "enabled": true, "expectedRevision": 2 }),
        );
        assert_eq!(resumed.status, 200);
        assert!(resumed.body["nextRun"].is_string());
    }

    #[test]
    fn run_now_is_idempotent_and_refuses_a_stale_revision() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let created = create_schedule(
            &store,
            json!({
                "title": "Daily review",
                "prompt": "Review the day",
                "kind": "recurring",
                "cron": "0 8 * * *",
                "timeZone": "UTC"
            }),
        );
        let id = created["id"].as_str().unwrap().to_string();
        let request = uuid();
        store
            .put(
                "schedule-runs",
                "previous",
                &json!({
                    "id": "previous",
                    "owner": "owner-test",
                    "scheduleId": id,
                    "jobId": request,
                    "turnId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                    "status": "succeeded",
                    "scheduledFor": iso_now(),
                    "createdAt": iso_now()
                }),
            )
            .unwrap();
        let replay = send(
            &store,
            "POST",
            &format!("/api/schedules/{id}/run"),
            json!({ "requestId": request, "expectedRevision": 0 }),
        );
        assert_eq!(replay.status, 200, "{:?}", replay.body);
        assert_eq!(
            replay.body["turnId"],
            json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
        );
        assert_eq!(
            send(
                &store,
                "POST",
                &format!("/api/schedules/{id}/run"),
                json!({ "requestId": uuid(), "expectedRevision": 9 })
            )
            .status,
            409
        );
        let mut active = store.get("schedules", &id).unwrap();
        active["activeRun"] = json!({
            "turnId": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "status": "running",
            "questionMessageId": null
        });
        store.put("schedules", &id, &active).unwrap();
        assert_eq!(
            send(
                &store,
                "POST",
                &format!("/api/schedules/{id}/run"),
                json!({ "requestId": uuid(), "expectedRevision": 0 })
            )
            .status,
            409
        );
    }

    #[test]
    fn run_history_pages_with_a_cursor_and_a_bounded_limit() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        for index in 0..3 {
            let id = format!("0000000{index}-0000-4000-8000-00000000000{index}");
            store
                .put(
                    "schedule-runs",
                    &id,
                    &json!({
                        "id": id,
                        "owner": "owner-test",
                        "scheduleId": "11111111-1111-4111-8111-111111111111",
                        "title": "Run",
                        "turnId": id,
                        "scheduledFor": format!("2026-01-0{}T08:00:00.000Z", index + 1),
                        "timeZone": "UTC",
                        "createdAt": format!("2026-01-0{}T08:00:00.000Z", index + 1),
                        "status": "succeeded",
                        "error": null,
                        "observation": null,
                        "messageId": null,
                        "messageText": null,
                        "attachmentMessageId": null
                    }),
                )
                .unwrap();
        }
        let page = send(
            &store,
            "GET",
            "/api/schedule-runs?limit=2&scheduleId=11111111-1111-4111-8111-111111111111",
            Value::Null,
        );
        assert_eq!(page.status, 200);
        assert_eq!(page.body["runs"].as_array().unwrap().len(), 2);
        assert_eq!(
            page.body["runs"][0]["id"],
            json!("00000002-0000-4000-8000-000000000002")
        );
        let cursor = page.body["nextCursor"].as_str().unwrap().to_string();
        let next = send(
            &store,
            "GET",
            &format!("/api/schedule-runs?limit=2&cursor={cursor}"),
            Value::Null,
        );
        assert_eq!(next.status, 200);
        assert_eq!(next.body["runs"].as_array().unwrap().len(), 1);
        assert_eq!(next.body["nextCursor"], Value::Null);
        assert_eq!(
            send(&store, "GET", "/api/schedule-runs?limit=0", Value::Null).status,
            400
        );
        assert_eq!(
            send(
                &store,
                "GET",
                "/api/schedule-runs?cursor=not-a-cursor",
                Value::Null
            )
            .status,
            400
        );
    }

    #[test]
    fn observations_attach_to_a_running_run_once() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Live::default();
        let turn = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
        store
            .put(
                "schedule-runs",
                "run",
                &json!({
                    "id": "run",
                    "owner": "owner-test",
                    "scheduleId": "11111111-1111-4111-8111-111111111111",
                    "turnId": turn,
                    "status": "running",
                    "observedAt": null,
                    "observation": null
                }),
            )
            .unwrap();
        let saved = record_observation(
            &store,
            &live,
            "owner-test",
            turn,
            &json!({
                "status": "verified",
                "sourceUrl": "https://example.com/state",
                "summary": "Still open",
                "value": "open"
            }),
        )
        .unwrap();
        assert_eq!(saved["observation"]["status"], json!("verified"));
        assert!(saved["observation"]["checkedAt"].is_string());
        let run = store.get("schedule-runs", "run").unwrap();
        assert_eq!(run["observation"]["value"], json!("open"));
        assert!(run["observedAt"].is_string());
        assert!(
            record_observation(
                &store,
                &live,
                "owner-test",
                turn,
                &json!({
                    "status": "unavailable",
                    "sourceUrl": "https://example.com/state",
                    "summary": "Gone",
                    "value": null
                })
            )
            .is_err()
        );
        assert!(
            record_observation(
                &store,
                &live,
                "other-owner",
                turn,
                &json!({
                    "status": "verified",
                    "sourceUrl": "https://example.com/state",
                    "summary": "No",
                    "value": "no"
                })
            )
            .is_err()
        );
    }
}
