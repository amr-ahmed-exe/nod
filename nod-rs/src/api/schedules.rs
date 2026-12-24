use super::{Ctx, Reply, bots, selected_model_override, text};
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

pub fn valid_uuid(value: &str) -> bool {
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
    let Some((connection, _)) = selected_model_override(store, Some(&selection)) else {
        return Err("Choose a connected model.".to_string());
    };
    if connection["provider"] == json!(crate::opencode::PROVIDER) {
        return Err(crate::opencode::ONLY_MAIN.to_string());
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

const CRON_RULE: &str = "The cron expression could not be read. Use five fields of numbers, *, ranges, lists and steps: minute, hour, day of month, month, day of week from 0 (Sunday) to 6, such as 0 8 * * 1-5. Names such as MON and shortcuts such as @daily are not supported.";

fn validate_cron(cron: &str, time_zone: &str) -> Result<(), String> {
    let Some(parsed) = Cron::parse(cron) else {
        return Err(CRON_RULE.to_string());
    };
    if parsed
        .next_runs(chrono::Utc::now(), zone(time_zone), 1)
        .is_empty()
    {
        return Err(
            "That cron expression never matches a real date. Check its day and month.".to_string(),
        );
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
    let runs = cost_runs(store, &id).unwrap_or_else(|error| {
        eprintln!("Could not read the run costs of schedule {id}: {error}");
        Vec::new()
    });
    let (run_usd, monthly_usd) = run_costs(&runs, schedule, owner, chrono::Utc::now());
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
            .get("botId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map_or(Value::Null, |id| json!(id)),
        "useBotModel": schedule.get("useBotModel").and_then(Value::as_bool).unwrap_or(false),
        "runUsd": run_usd.map_or(Value::Null, |value| json!(value)),
        "monthlyUsd": monthly_usd.map_or(Value::Null, |value| json!(value))
    })
}

const COST_SAMPLE: usize = 10;
const COST_FETCH: i64 = 40;

pub fn cost_runs(store: &Store, schedule_id: &str) -> Result<Vec<Value>, String> {
    let own = store.try_newest_by_field("schedule-runs", "scheduleId", schedule_id, COST_FETCH)?;
    if !own.is_empty() {
        return Ok(own);
    }
    let any = store.newest_in_collection("schedule-runs", COST_FETCH)?;
    if !any.is_empty() {
        return Ok(any);
    }
    Ok(store
        .newest_by_field_ordered("usage_entries", "source", "chat", "at", COST_FETCH)?
        .into_iter()
        .map(|entry| {
            json!({
                "createdAt": text(&entry, "at"),
                "id": text(&entry, "id"),
                "status": text(&entry, "status"),
                "costUsd": entry.get("costUsd").cloned().unwrap_or(Value::Null)
            })
        })
        .collect())
}

const PROJECTION_CACHE_LIMIT: usize = 512;
type ProjectionKey = (String, String, String);
static PROJECTION_CACHE: std::sync::Mutex<
    Option<std::collections::HashMap<ProjectionKey, Option<f64>>>,
> = std::sync::Mutex::new(None);
const MONTH_SECONDS: f64 = 30.0 * 86_400.0;
const PROJECTION_OCCURRENCES: usize = 200;

fn priced_costs(runs: &[Value], owner: &str, schedule_id: Option<&str>) -> (bool, Vec<f64>) {
    let mut finished: Vec<&Value> = runs
        .iter()
        .filter(|run| owned(run, owner))
        .filter(|run| schedule_id.is_none_or(|id| text(run, "scheduleId") == id))
        .filter(|run| {
            !matches!(
                text(run, "status").as_str(),
                "queued" | "running" | "waiting" | ""
            )
        })
        .collect();
    finished.sort_by(|a, b| {
        text(b, "createdAt")
            .cmp(&text(a, "createdAt"))
            .then_with(|| text(b, "id").cmp(&text(a, "id")))
    });
    finished.truncate(COST_SAMPLE);
    let any = !finished.is_empty();
    let costs = finished
        .iter()
        .filter_map(|run| run.get("costUsd").and_then(Value::as_f64))
        .filter(|cost| cost.is_finite() && *cost > 0.0)
        .collect();
    (any, costs)
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[middle]
    } else {
        (values[middle - 1] + values[middle]) / 2.0
    })
}

fn runs_per_month(cron: &str, time_zone: &str, from: chrono::DateTime<chrono::Utc>) -> Option<f64> {
    let key = (
        cron.to_string(),
        time_zone.to_string(),
        from.format("%Y-%m-%d").to_string(),
    );
    let mut cache = PROJECTION_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = cache.get_or_insert_with(Default::default);
    if let Some(found) = cache.get(&key) {
        return *found;
    }
    let computed = project_runs_per_month(cron, time_zone, from);
    if cache.len() >= PROJECTION_CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, computed);
    computed
}

fn project_runs_per_month(
    cron: &str,
    time_zone: &str,
    from: chrono::DateTime<chrono::Utc>,
) -> Option<f64> {
    let occurrences = Cron::parse(cron)?.next_runs(from, zone(time_zone), PROJECTION_OCCURRENCES);
    let limit = from + chrono::Duration::days(365);
    let within: Vec<_> = occurrences
        .into_iter()
        .take_while(|at| *at <= limit)
        .collect();
    let (first, last) = (within.first()?, within.last()?);
    let span = (*last - *first).num_seconds() as f64;
    (within.len() >= 2 && span > 0.0).then(|| (within.len() - 1) as f64 * MONTH_SECONDS / span)
}

pub fn run_costs(
    runs: &[Value],
    schedule: &Value,
    owner: &str,
    from: chrono::DateTime<chrono::Utc>,
) -> (Option<f64>, Option<f64>) {
    if schedule.get("enabled").and_then(Value::as_bool) != Some(true)
        || text(schedule, "kind") != "recurring"
    {
        return (None, None);
    }
    let (has_own, own) = priced_costs(runs, owner, Some(&text(schedule, "id")));
    let sample = if !own.is_empty() {
        own
    } else if has_own {
        Vec::new()
    } else {
        priced_costs(runs, owner, None).1
    };
    let Some(run) = median(sample) else {
        return (None, None);
    };
    let Some(count) = runs_per_month(&text(schedule, "cron"), &text(schedule, "timeZone"), from)
    else {
        return (None, None);
    };
    (Some(run), Some(run * count))
}

fn latest_run(store: &Store, schedule_id: &str, owner: &str) -> Option<Value> {
    store
        .newest_by_field("schedule-runs", "scheduleId", schedule_id, 1)
        .into_iter()
        .find(|run| owned(run, owner))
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
    let run = store
        .matching_field("schedule-runs", "turnId", &[turn_id.to_string()])
        .into_iter()
        .find(|run| text(run, "scheduleId") == schedule_id && owned(run, owner));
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

fn run_view(store: &Store, run: &Value) -> Value {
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
        "attachmentMessageId": run.get("attachmentMessageId").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "delivery": super::channels::delivery_of(store, &text(run, "messageId")),
        "quiet": text(run, "status") == "succeeded" && message_text.is_none(),
        "seen": run.get("seen").and_then(Value::as_str).filter(|value| !value.is_empty()).map(|value| json!(message_preview(value))),
        "costUsd": run.get("costUsd").and_then(Value::as_f64).map_or(Value::Null, |value| json!(value))
    })
}

fn list(ctx: &Ctx) -> Reply {
    let mut schedules: Vec<Value> = ctx
        .store
        .all("schedules")
        .into_iter()
        .filter(|schedule| owned(schedule, ctx.owner))
        .filter(|schedule| text(schedule, "defaultKey") != "first-brief")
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
        ("PUT", Some("bot"), _, _) => set_bot(ctx, id),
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
    if let Err(error) = ctx.store.save_changes("schedules", id, &previous, &next) {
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
    let before = schedule.clone();
    schedule["model"] = model;
    if let Err(error) = ctx.store.save_changes("schedules", id, &before, &schedule) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(schedule_view(ctx.store, &schedule))
}

fn set_bot(ctx: &Ctx, id: &str) -> Reply {
    if let Err(error) = only_fields(&ctx.body, &["botId", "useBotModel"]) {
        return Reply::error(400, error);
    }
    let bot = match ctx.body.get("botId") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(value)) => value.trim().to_string(),
        Some(_) => return Reply::error(400, "Check the bot."),
    };
    let use_model = match ctx.body.get("useBotModel") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Reply::error(400, "Check whether the schedule uses the bot's model."),
    };
    if !bot.is_empty()
        && bots::get_bot(ctx.store, &bot)
            .is_none_or(|found| bots::is_archived(&found) || text(&found, "role") == "main")
    {
        return Reply::error(404, "Bot not found.");
    }
    let Some(mut schedule) = ctx
        .store
        .get("schedules", id)
        .filter(|schedule| owned(schedule, ctx.owner))
    else {
        return Reply::error(404, "Schedule not found.");
    };
    let before = schedule.clone();
    schedule["botId"] = if bot.is_empty() {
        Value::Null
    } else {
        json!(bot)
    };
    schedule["useBotModel"] = json!(use_model && !bot.is_empty());
    if let Err(error) = ctx.store.save_changes("schedules", id, &before, &schedule) {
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
        .matching_pair(
            "schedule-runs",
            ("jobId", request_id.as_str()),
            ("scheduleId", id),
        )
        .into_iter()
        .find(|run| owned(run, ctx.owner))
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
    let mut page = match ctx.store.schedule_runs_page(
        ctx.owner,
        schedule_id.as_deref(),
        cursor
            .as_ref()
            .map(|(created_at, id)| (created_at.as_str(), id.as_str())),
        limit as i64 + 1,
    ) {
        Ok(page) => page,
        Err(error) => {
            return Reply::error(500, format!("Could not read the run history: {error}"));
        }
    };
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

fn decode_cursor(value: &str) -> Option<(String, String)> {
    if value.is_empty() || value.len() > CURSOR_MAX {
        return None;
    }
    let bytes = crate::util::base64url_decode(value)?;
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
        .matching_field("schedule-runs", "turnId", &[turn_id.to_string()])
        .into_iter()
        .find(|run| text(run, "status") == "running" && owned(run, owner))
        .ok_or_else(|| "This task has no active scheduled run.".to_string())?;
    if run.get("observation").is_some_and(|value| !value.is_null()) {
        return Err("This run already has a saved observation.".to_string());
    }
    let schedule_id = text(&run, "scheduleId");
    let checked_at = iso_now();
    let mut saved = observation;
    saved["checkedAt"] = json!(checked_at);
    let baseline = store
        .get("schedules", &schedule_id)
        .filter(|schedule| owned(schedule, owner))
        .and_then(|schedule| schedule.get("baselineObservation").cloned())
        .filter(|value| !value.is_null());
    let previous = store
        .latest_verified_observation(owner, &schedule_id)?
        .into_iter()
        .chain(baseline)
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

pub struct NewSchedule<'a> {
    pub title: &'a str,
    pub cron: &'a str,
    pub run_at: Option<&'a str>,
    pub prompt: &'a str,
    pub time_zone: Option<&'a str>,
    pub paused: bool,
    pub default_key: Option<&'a str>,
    pub limited: bool,
}

pub struct Created {
    pub view: Value,
    pub reused: bool,
}

#[cfg(test)]
pub fn create_from_chat(
    store: &Store,
    live: &crate::server::Live,
    raw_title: &str,
    raw_cron: &str,
    raw_prompt: &str,
) -> Option<Value> {
    create_scheduled(
        store,
        live,
        &NewSchedule {
            title: raw_title,
            cron: raw_cron,
            run_at: None,
            prompt: raw_prompt,
            time_zone: None,
            paused: false,
            default_key: None,
            limited: false,
        },
    )
    .map(|created| created.view)
}

pub fn create_scheduled(
    store: &Store,
    live: &crate::server::Live,
    input: &NewSchedule<'_>,
) -> Option<Created> {
    let title = input.title.trim();
    let prompt = input.prompt.trim();
    if title.is_empty() || prompt.is_empty() {
        return None;
    }
    let cron_expr = input.cron.trim();
    let tz_name = input
        .time_zone
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| owner_time_zone(store));
    let kind = if input.run_at.is_some() {
        "once"
    } else {
        "recurring"
    };
    let cron = input.run_at.is_none().then_some(cron_expr);
    if validate_timing(kind, cron, input.run_at, &tz_name, !input.paused, false).is_err() {
        return None;
    }
    if let Some(existing) = store.all("schedules").into_iter().find(|schedule| {
        owned(schedule, super::OWNER) && text(schedule, "title").eq_ignore_ascii_case(title)
    }) {
        return Some(Created {
            view: schedule_view(store, &existing),
            reused: true,
        });
    }

    let id = uuid();
    let mut schedule = json!({
        "id": id.clone(),
        "owner": super::OWNER,
        "title": title,
        "prompt": prompt,
        "kind": kind,
        "cron": cron,
        "runAt": input.run_at,
        "timeZone": tz_name,
        "enabled": !input.paused,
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
    if let Some(key) = input.default_key {
        schedule["defaultKey"] = json!(key);
    }
    if input.limited {
        schedule["limited"] = json!(true);
    }
    schedule["nextRun"] = json!(next_occurrence(&schedule, chrono::Utc::now()));
    store.put("schedules", &id, &schedule).ok()?;
    live.broadcast(&json!({ "type": "refresh" }));
    Some(Created {
        view: schedule_view(store, &schedule),
        reused: false,
    })
}

pub fn owner_time_zone(store: &Store) -> String {
    super::preferences_state(store)
        .get("timeZone")
        .and_then(Value::as_str)
        .filter(|name| name.parse::<chrono_tz::Tz>().is_ok())
        .map(str::to_string)
        .unwrap_or_else(|| crate::util::local_zone().name().to_string())
}

const INVISIBLE: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),
    (0x034F, 0x034F),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x0890, 0x0891),
    (0x08E2, 0x08E2),
    (0x115F, 0x1160),
    (0x17B4, 0x17B5),
    (0x180B, 0x180F),
    (0x200B, 0x200F),
    (0x2028, 0x202E),
    (0x2060, 0x206F),
    (0x2800, 0x2800),
    (0x3164, 0x3164),
    (0xFE00, 0xFE0D),
    (0xFEFF, 0xFEFF),
    (0xFFA0, 0xFFA0),
    (0xFFF0, 0xFFFB),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x13430, 0x1343F),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
];

pub(super) fn hidden_character(character: char) -> bool {
    if character.is_control() {
        return !matches!(character, '\n' | '\t' | '\r');
    }
    let code = character as u32;
    !unicode_normalization::char::is_public_assigned(character)
        || (0xE0000..=0xE0FFF).contains(&code)
        || INVISIBLE
            .iter()
            .any(|(first, last)| (*first..=*last).contains(&code))
}

pub(super) fn owner_text(value: &str) -> String {
    let mut plain = String::with_capacity(value.len());
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\u{200C}' | '\u{200E}' | '\u{200F}' | '\u{061C}' => {}
            '\r' => {
                if characters.peek() != Some(&'\n') {
                    plain.push('\n');
                }
            }
            other => plain.push(other),
        }
    }
    plain
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

fn join_words(values: &[String]) -> String {
    match values.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn weekday_words(weekday: &str) -> Option<String> {
    if weekday == "*" {
        return Some("Every day".to_string());
    }
    if weekday == "1-5" {
        return Some("Every weekday".to_string());
    }
    let mut values = Vec::new();
    for part in weekday.split(',') {
        let value: usize = part.parse().ok().filter(|value| *value <= 7)?;
        if !values.contains(&(value % 7)) {
            values.push(value % 7);
        }
    }
    values.sort_by_key(|value| (value + 6) % 7);
    if values.len() == 2 && values.contains(&0) && values.contains(&6) {
        return Some("Every Saturday and Sunday".to_string());
    }
    let names: Vec<String> = values
        .iter()
        .map(|value| WEEKDAYS[*value].to_string())
        .collect();
    Some(format!("Every {}", join_words(&names)))
}

fn clock_words(hour: u32, minute: u32) -> String {
    let twelve = match hour % 12 {
        0 => 12,
        other => other,
    };
    format!(
        "{twelve}:{minute:02} {}",
        if hour < 12 { "AM" } else { "PM" }
    )
}

pub fn timing_words(cron: &str) -> String {
    let fields: Vec<&str> = cron.split_whitespace().collect();
    let [minute, hour, day, month, weekday] = fields[..] else {
        return "On a custom schedule".to_string();
    };
    let minute_value: Option<u32> = minute.parse().ok().filter(|value| *value < 60);
    let hours: Option<Vec<u32>> = hour
        .split(',')
        .map(|part| part.parse::<u32>().ok().filter(|value| *value < 24))
        .collect();
    if month == "*"
        && let (Some(minute), Some(mut hours)) = (minute_value, hours)
    {
        hours.sort_unstable();
        hours.dedup();
        let times: Vec<String> = hours
            .iter()
            .map(|hour| clock_words(*hour, minute))
            .collect();
        if day == "*"
            && let Some(label) = weekday_words(weekday)
        {
            return format!("{label} at {}", join_words(&times));
        }
        if weekday == "*"
            && let Ok(date) = day.parse::<u32>()
            && (1..=31).contains(&date)
        {
            return format!("Day {date} of every month at {}", join_words(&times));
        }
    }
    format!("On the schedule {cron}")
}

struct ScheduleArgs {
    title: String,
    prompt: String,
    cron: String,
    run_at: Option<String>,
    time_zone: Option<String>,
    paused: bool,
}

impl ScheduleArgs {
    fn when(&self) -> String {
        match &self.run_at {
            Some(at) => format!("Once, at {at}"),
            None => timing_words(&self.cron),
        }
    }

    fn timing_error(&self, zone_name: &str) -> Option<String> {
        match &self.run_at {
            Some(at) => {
                validate_timing("once", None, Some(at), zone_name, !self.paused, false).err()
            }
            None => validate_cron(&self.cron, zone_name).err(),
        }
    }

    fn new_schedule<'a>(&'a self, default_key: Option<&'a str>, limited: bool) -> NewSchedule<'a> {
        NewSchedule {
            title: &self.title,
            cron: &self.cron,
            run_at: self.run_at.as_deref(),
            prompt: &self.prompt,
            time_zone: self.time_zone.as_deref(),
            paused: self.paused,
            default_key,
            limited,
        }
    }
}

fn clean_schedule_args(args: &Value) -> Result<ScheduleArgs, String> {
    let title = owner_text(&text(args, "title")).trim().to_string();
    let prompt = owner_text(&text(args, "prompt")).trim().to_string();
    if title.is_empty() || prompt.is_empty() {
        return Err("Provide a non-empty schedule title and prompt.".to_string());
    }
    if title.contains(['\n', '\r']) {
        return Err("A schedule name cannot contain a line break.".to_string());
    }
    if title.chars().any(hidden_character) || prompt.chars().any(hidden_character) {
        return Err(
            "The schedule contains hidden characters. Rewrite it in plain text.".to_string(),
        );
    }
    if title.chars().count() > MAX_TITLE || prompt.chars().count() > MAX_PROMPT {
        return Err("The schedule name or instruction is too long.".to_string());
    }
    let cron = text(args, "cron").trim().to_string();
    let time_zone = match args.get("timeZone") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if name.trim().is_empty() => None,
        Some(Value::String(name)) if name.trim().parse::<chrono_tz::Tz>().is_ok() => {
            Some(name.trim().to_string())
        }
        Some(_) => return Err("Choose a valid time zone.".to_string()),
    };
    let paused = args.get("paused").and_then(Value::as_bool).unwrap_or(false);
    let run_at = parse_run_at(args)?;
    if run_at.is_none() && cron.is_empty() {
        return Err(
            "Give a cron for a repeating schedule or runAt for a one-off. Nothing was saved."
                .to_string(),
        );
    }
    if run_at.is_some() && !cron.is_empty() {
        return Err(
            "Give either a cron for a repeating schedule or runAt for a one-off, not both."
                .to_string(),
        );
    }
    Ok(ScheduleArgs {
        title,
        prompt,
        cron,
        run_at,
        time_zone,
        paused,
    })
}

fn tool_text(value: Value, is_error: bool) -> crate::llm::ToolExecResult {
    crate::llm::ToolExecResult {
        content: value.to_string(),
        is_error,
    }
}

fn created_result(created: Created) -> crate::llm::ToolExecResult {
    let view = &created.view;
    tool_text(
        json!({
            "ok": true,
            "reused": created.reused,
            "schedule": {
                "id": text(view, "id"),
                "title": text(view, "title"),
                "cron": view["cron"],
                "timeZone": text(view, "timeZone"),
                "enabled": view["enabled"],
                "nextRun": view["nextRun"],
                "runUsd": view["runUsd"],
                "monthlyUsd": view["monthlyUsd"]
            },
            "note": if created.reused {
                "A schedule with this name already exists and was left unchanged. Use schedule_update to change it."
            } else {
                "Saved. Confirm it in one short plain-text message."
            }
        }),
        false,
    )
}

struct Card<'a> {
    kind: &'a str,
    title: &'a str,
    summary: &'a str,
    preview: &'a str,
}

fn approval_result(
    store: &Store,
    live: &crate::server::Live,
    thread: &str,
    card: Card<'_>,
    action: Value,
) -> crate::llm::ToolExecResult {
    let title = card.title;
    let requested = super::approvals::request_with_preview(
        store,
        thread,
        card.kind,
        title,
        card.summary,
        action,
        Some(card.preview),
    );
    if requested.is_ok() {
        live.broadcast(&json!({ "type": "refresh" }));
    }
    match requested {
        Ok(view) if text(&view, "status") == "pending" => tool_text(
            json!({
                "ok": false,
                "status": "approval_required",
                "approvalId": text(&view, "id"),
                "title": title,
                "note": "The owner decides on this card. Approving saves the schedule only and grants no outside action. Say in one or two sentences what each run does and its limits, then ask the owner to approve."
            }),
            false,
        ),
        Ok(view) => tool_text(
            json!({
                "ok": false,
                "status": text(&view, "status"),
                "title": title,
                "note": "The owner already decided on this exact schedule. Do not ask again."
            }),
            false,
        ),
        Err(error) => tool_error(error),
    }
}

fn answers_first_brief(store: &Store, thread: &str) -> bool {
    store
        .newest_in_thread("messages", thread, 6)
        .into_iter()
        .find(|message| text(message, "role") == "assistant")
        .is_some_and(|message| text(&message, "scheduleDefaultKey") == "first-brief")
}

pub fn is_affirmative_reply(prompt: &str) -> bool {
    let cleaned: String = prompt
        .trim()
        .to_lowercase()
        .chars()
        .filter(|character| !matches!(character, '.' | '!' | ',' | '?'))
        .collect();
    cleaned.chars().count() <= 60
        && cleaned.split_whitespace().next().is_some_and(|word| {
            matches!(
                word,
                "yes" | "yeah" | "yep" | "yup" | "sure" | "ok" | "okay" | "please" | "definitely"
            )
        })
}

fn is_daily(cron: &str) -> bool {
    let fields: Vec<&str> = cron.split_whitespace().collect();
    matches!(fields[..], [minute, hour, "*", "*", "*"]
        if minute.parse::<u32>().is_ok() && hour.parse::<u32>().is_ok())
}

fn yearly_cron(cron: &str) -> bool {
    let fields: Vec<&str> = cron.split_whitespace().collect();
    let fixed = |field: &str| field.chars().all(|c| c.is_ascii_digit() || c == ',');
    fields.len() == 5
        && fixed(fields[2])
        && fixed(fields[3])
        && !fields[2].is_empty()
        && !fields[3].is_empty()
}

const YEARLY_CRON: &str = "This cron runs once a year on a fixed day and month. For a reminder or task that happens once, send runAt instead of cron: a future ISO 8601 date and time with its UTC offset, such as 2026-12-18T17:00:00+02:00, and no cron. Send cron together with yearly:true only when the owner asked for it every year. Nothing was saved.";

pub fn create_tool(
    store: &Store,
    live: &crate::server::Live,
    thread: &str,
    covered: bool,
    brief_reply: bool,
    limited: bool,
    args: &Value,
) -> crate::llm::ToolExecResult {
    let parsed = match clean_schedule_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return tool_error(error),
    };
    if parsed.run_at.is_none()
        && yearly_cron(&parsed.cron)
        && args.get("yearly").and_then(Value::as_bool) != Some(true)
    {
        return tool_error(YEARLY_CRON);
    }
    let zone_name = parsed
        .time_zone
        .clone()
        .unwrap_or_else(|| owner_time_zone(store));
    if let Some(error) = parsed.timing_error(&zone_name) {
        return tool_error(error);
    }
    let default_key =
        (parsed.run_at.is_none() && is_daily(&parsed.cron) && answers_first_brief(store, thread))
            .then_some("morning-brief");
    let title = parsed.title.clone();
    if covered || (brief_reply && default_key.is_some()) {
        return match create_scheduled(store, live, &parsed.new_schedule(default_key, limited)) {
            Some(created) => created_result(created),
            None => tool_error("The schedule was not saved."),
        };
    }
    let lang = super::owner_language::of_thread(store, thread);
    let owner_zone = owner_time_zone(store);
    let when = parsed.when();
    let mut preview = vec![
        lang.say("approval.schedule.line_name", &[("value", &title)]),
        lang.say("approval.schedule.line_when", &[("value", &when)]),
    ];
    if zone_name != owner_zone {
        preview.push(lang.say("approval.schedule.line_zone", &[("value", &zone_name)]));
    }
    if parsed.paused {
        preview.push(lang.say("approval.schedule.starts_paused", &[]));
    }
    preview.push(lang.say(
        "approval.schedule.line_instruction",
        &[("value", &parsed.prompt)],
    ));
    let summary = lang.say(
        "approval.schedule.create_summary",
        &[("title", &title), ("when", &when)],
    );
    approval_result(
        store,
        live,
        thread,
        Card {
            kind: "schedule_create",
            title: &lang.say("approval.schedule.create_title", &[("title", &title)]),
            summary: &summary,
            preview: &preview.join("\n"),
        },
        json!({
            "title": title,
            "prompt": parsed.prompt,
            "cron": parsed.cron,
            "runAt": parsed.run_at,
            "timeZone": zone_name,
            "paused": parsed.paused,
            "defaultKey": default_key,
            "limited": limited
        }),
    )
}

pub fn create_approved(store: &Store, live: &crate::server::Live, action: &Value) -> Value {
    let parsed = match clean_schedule_args(action) {
        Ok(parsed) => parsed,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    let default_key = (text(action, "defaultKey") == "morning-brief"
        && parsed.run_at.is_none()
        && is_daily(&parsed.cron))
    .then_some("morning-brief");
    let limited = action.get("limited").and_then(Value::as_bool) == Some(true);
    match create_scheduled(store, live, &parsed.new_schedule(default_key, limited)) {
        Some(created) => json!({
            "ok": true,
            "reused": created.reused,
            "schedule": created.view
        }),
        None => json!({ "ok": false, "error": "The schedule was not saved." }),
    }
}

fn find_schedule(store: &Store, requested: &str) -> Result<Value, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("Name the schedule.".to_string());
    }
    let all: Vec<Value> = store
        .all("schedules")
        .into_iter()
        .filter(|schedule| owned(schedule, super::OWNER))
        .collect();
    let mut matches: Vec<Value> = all
        .iter()
        .filter(|schedule| text(schedule, "id").eq_ignore_ascii_case(requested))
        .cloned()
        .collect();
    if matches.is_empty() {
        matches = all
            .into_iter()
            .filter(|schedule| {
                text(schedule, "title")
                    .trim()
                    .eq_ignore_ascii_case(requested)
            })
            .collect();
    }
    match matches.len() {
        0 => Err(format!("No schedule is named \"{requested}\".")),
        1 => Ok(matches.remove(0)),
        _ => Err("More than one schedule has that name. Ask the owner which one.".to_string()),
    }
}

fn toggle_card(
    store: &Store,
    live: &crate::server::Live,
    thread: &str,
    kind: &str,
    schedule: &Value,
    summary: &str,
) -> crate::llm::ToolExecResult {
    let id = text(schedule, "id");
    let title = text(schedule, "title");
    let lang = super::owner_language::of_thread(store, thread);
    approval_result(
        store,
        live,
        thread,
        Card {
            kind,
            title: &lang.say(
                if kind == "schedule_pause" {
                    "approval.schedule.pause_title"
                } else {
                    "approval.schedule.resume_title"
                },
                &[("title", &title)],
            ),
            summary,
            preview: &lang.say("approval.schedule.line_schedule", &[("value", &title)]),
        },
        json!({ "scheduleId": id, "title": title }),
    )
}

pub fn pause_tool(
    store: &Store,
    live: &crate::server::Live,
    thread: &str,
    covered: bool,
    args: &Value,
) -> crate::llm::ToolExecResult {
    let schedule = match find_schedule(store, &text(args, "schedule")) {
        Ok(schedule) => schedule,
        Err(error) => return tool_error(error),
    };
    let id = text(&schedule, "id");
    if text(&schedule, "kind") == "once" && schedule["enabled"] == json!(false) {
        let last = latest_run(store, &id, super::OWNER);
        return tool_text(
            json!({
                "ok": true,
                "paused": false,
                "note": "This one-time schedule already ran. Report its last run instead.",
                "lastRun": last.map(|run| run_view(store, &run)).unwrap_or(Value::Null)
            }),
            false,
        );
    }
    if !covered {
        let title = text(&schedule, "title");
        return toggle_card(
            store,
            live,
            thread,
            "schedule_pause",
            &schedule,
            &super::owner_language::of_thread(store, thread)
                .say("approval.schedule.pause_summary", &[("title", &title)]),
        );
    }
    let result = pause_approved(store, live, &json!({ "scheduleId": id }));
    let failed = result.get("ok").and_then(Value::as_bool) != Some(true);
    tool_text(result, failed)
}

pub fn pause_approved(store: &Store, live: &crate::server::Live, action: &Value) -> Value {
    let id = text(action, "scheduleId");
    let Some(mut schedule) = store
        .get("schedules", &id)
        .filter(|schedule| owned(schedule, super::OWNER))
    else {
        return json!({ "ok": false, "error": "That schedule is no longer there." });
    };
    let before = schedule.clone();
    let revision = schedule
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    schedule["enabled"] = json!(false);
    schedule["nextRun"] = Value::Null;
    schedule["revision"] = json!(revision + 1);
    if let Err(error) = store.save_changes("schedules", &id, &before, &schedule) {
        return json!({ "ok": false, "error": error });
    }
    live.broadcast(&json!({ "type": "refresh" }));
    let view = schedule_view(store, &schedule);
    json!({
        "ok": true,
        "paused": true,
        "schedule": {
            "id": id,
            "title": text(&view, "title"),
            "enabled": view["enabled"],
            "nextRun": view["nextRun"]
        }
    })
}

pub fn resume_tool(
    store: &Store,
    live: &crate::server::Live,
    thread: &str,
    covered: bool,
    args: &Value,
) -> crate::llm::ToolExecResult {
    let schedule = match find_schedule(store, &text(args, "schedule")) {
        Ok(schedule) => schedule,
        Err(error) => return tool_error(error),
    };
    if text(&schedule, "kind") != "recurring" {
        return tool_error("Only a recurring schedule can be resumed.");
    }
    if !covered {
        let title = text(&schedule, "title");
        return toggle_card(
            store,
            live,
            thread,
            "schedule_resume",
            &schedule,
            &super::owner_language::of_thread(store, thread)
                .say("approval.schedule.resume_summary", &[("title", &title)]),
        );
    }
    let result = resume_approved(store, live, &json!({ "scheduleId": text(&schedule, "id") }));
    let failed = result.get("ok").and_then(Value::as_bool) != Some(true);
    tool_text(result, failed)
}

pub fn resume_approved(store: &Store, live: &crate::server::Live, action: &Value) -> Value {
    let id = text(action, "scheduleId");
    let Some(mut schedule) = store
        .get("schedules", &id)
        .filter(|schedule| owned(schedule, super::OWNER))
    else {
        return json!({ "ok": false, "error": "That schedule is no longer there." });
    };
    let before = schedule.clone();
    if text(&schedule, "kind") != "recurring" {
        return json!({ "ok": false, "error": "Only a recurring schedule can be resumed." });
    }
    let revision = schedule
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    schedule["enabled"] = json!(true);
    schedule["revision"] = json!(revision + 1);
    schedule["nextRun"] = json!(next_occurrence(&schedule, chrono::Utc::now()));
    if let Err(error) = store.save_changes("schedules", &id, &before, &schedule) {
        return json!({ "ok": false, "error": error });
    }
    live.broadcast(&json!({ "type": "refresh" }));
    let view = schedule_view(store, &schedule);
    json!({
        "ok": true,
        "schedule": {
            "id": id,
            "title": text(&view, "title"),
            "enabled": view["enabled"],
            "nextRun": view["nextRun"],
            "runUsd": view["runUsd"],
            "monthlyUsd": view["monthlyUsd"]
        }
    })
}

fn update_fields(args: &Value) -> Result<serde_json::Map<String, Value>, String> {
    let mut changes = serde_json::Map::new();
    for key in ["title", "prompt", "cron", "timeZone"] {
        match args.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(value)) if !owner_text(value).trim().is_empty() => {
                changes.insert(key.to_string(), json!(owner_text(value).trim()));
            }
            Some(_) => return Err(format!("Check the {key} you want to change.")),
        }
    }
    if changes.is_empty() {
        return Err("Choose a title, prompt, cron or timeZone to change.".to_string());
    }
    if changes
        .get("title")
        .and_then(Value::as_str)
        .is_some_and(|title| title.chars().count() > MAX_TITLE)
        || changes
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|prompt| prompt.chars().count() > MAX_PROMPT)
    {
        return Err("The schedule name or instruction is too long.".to_string());
    }
    if let Some(title) = changes.get("title").and_then(Value::as_str)
        && (title.contains(['\n', '\r']) || title.chars().any(hidden_character))
    {
        return Err(
            "A schedule name cannot contain a line break or hidden characters.".to_string(),
        );
    }
    if let Some(prompt) = changes.get("prompt").and_then(Value::as_str)
        && prompt.chars().any(hidden_character)
    {
        return Err(
            "The schedule contains hidden characters. Rewrite it in plain text.".to_string(),
        );
    }
    if let Some(zone) = changes.get("timeZone").and_then(Value::as_str)
        && zone.parse::<chrono_tz::Tz>().is_err()
    {
        return Err("Choose a valid time zone.".to_string());
    }
    Ok(changes)
}

fn check_update(
    store: &Store,
    schedule: &Value,
    changes: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    let id = text(schedule, "id");
    if changes.contains_key("cron") && text(schedule, "kind") != "recurring" {
        return Err("A one-time schedule has no cron expression to change.".to_string());
    }
    if let Some(title) = changes.get("title").and_then(Value::as_str) {
        let taken = store.all("schedules").into_iter().any(|other| {
            owned(&other, super::OWNER)
                && text(&other, "id") != id
                && text(&other, "title").trim().eq_ignore_ascii_case(title)
        });
        if taken {
            return Err("Another schedule already has that name.".to_string());
        }
    }
    Ok(())
}

pub fn update_tool(
    store: &Store,
    live: &crate::server::Live,
    thread: &str,
    covered: bool,
    limited: bool,
    args: &Value,
) -> crate::llm::ToolExecResult {
    let schedule = match find_schedule(store, &text(args, "schedule")) {
        Ok(schedule) => schedule,
        Err(error) => return tool_error(error),
    };
    let changes = match update_fields(args) {
        Ok(changes) => changes,
        Err(error) => return tool_error(error),
    };
    if let Err(error) = check_update(store, &schedule, &changes) {
        return tool_error(error);
    }
    let id = text(&schedule, "id");
    let title = text(&schedule, "title");
    let cron = changes
        .get("cron")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| text(&schedule, "cron"));
    let zone_name = changes
        .get("timeZone")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| text(&schedule, "timeZone"));
    if text(&schedule, "kind") == "recurring"
        && let Err(error) = validate_cron(&cron, &zone_name)
    {
        return tool_error(error);
    }
    if covered {
        let result = update_approved(
            store,
            live,
            &json!({ "scheduleId": id, "changes": Value::Object(changes), "limited": limited }),
        );
        let failed = result.get("ok").and_then(Value::as_bool) != Some(true);
        return tool_text(result, failed);
    }
    let lang = super::owner_language::of_thread(store, thread);
    let mut preview = vec![lang.say("approval.schedule.line_schedule", &[("value", &title)])];
    for (key, value) in &changes {
        if key == "prompt" {
            preview.push(lang.say(
                "approval.schedule.line_instruction",
                &[("value", value.as_str().unwrap_or_default())],
            ));
        } else if key == "cron" {
            preview.push(lang.say(
                "approval.schedule.line_when",
                &[("value", &timing_words(&cron))],
            ));
        } else {
            preview.push(format!("{key}: {}", value.as_str().unwrap_or_default()));
        }
    }
    approval_result(
        store,
        live,
        thread,
        Card {
            kind: "schedule_update",
            title: &lang.say("approval.schedule.update_title", &[("title", &title)]),
            summary: &lang.say("approval.schedule.update_summary", &[("title", &title)]),
            preview: &preview.join("\n"),
        },
        json!({ "scheduleId": id, "changes": Value::Object(changes), "limited": limited }),
    )
}

pub fn update_approved(store: &Store, live: &crate::server::Live, action: &Value) -> Value {
    let id = text(action, "scheduleId");
    let Some(mut schedule) = store
        .get("schedules", &id)
        .filter(|schedule| owned(schedule, super::OWNER))
    else {
        return json!({ "ok": false, "error": "That schedule is no longer there." });
    };
    let before = schedule.clone();
    let Some(changes) = action.get("changes").filter(|value| value.is_object()) else {
        return json!({ "ok": false, "error": "The approval is missing the changes." });
    };
    let changes = match update_fields(changes).and_then(|changes| {
        check_update(store, &schedule, &changes)?;
        Ok(changes)
    }) {
        Ok(changes) => changes,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    for (key, value) in &changes {
        schedule[key] = value.clone();
    }
    if action.get("limited").and_then(Value::as_bool) == Some(true) {
        schedule["limited"] = json!(true);
    }
    if text(&schedule, "kind") == "recurring"
        && let Err(error) = validate_cron(&text(&schedule, "cron"), &text(&schedule, "timeZone"))
    {
        return json!({ "ok": false, "error": error });
    }
    let revision = schedule
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    schedule["revision"] = json!(revision + 1);
    schedule["nextRun"] = json!(next_occurrence(&schedule, chrono::Utc::now()));
    if let Err(error) = store.save_changes("schedules", &id, &before, &schedule) {
        return json!({ "ok": false, "error": error });
    }
    live.broadcast(&json!({ "type": "refresh" }));
    json!({ "ok": true, "schedule": schedule_view(store, &schedule) })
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

pub fn redact_failure(error: &str) -> String {
    crate::runtime::errors::Redactor::default().redact(error, 2000)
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
    let lang = super::owner_language::of_thread(store, thread);
    let when = if kind == "once" {
        lang.say(
            "approval.schedule.when_once",
            &[("at", &text(&schedule, "runAt"))],
        )
    } else {
        lang.say(
            "approval.schedule.when_cron",
            &[("cron", &text(&schedule, "cron"))],
        )
    };
    let summary = lang.say(
        "approval.schedule.delete_summary",
        &[("title", &title), ("when", &when)],
    );
    let requested = super::approvals::request(
        store,
        thread,
        "schedule_delete",
        &lang.say("approval.schedule.delete_title", &[("title", &title)]),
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
    fn a_quiet_run_history_shows_its_seen_line_bounded_and_without_a_message() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let run = |id: &str, seen: Value| {
            json!({
                "id": id,
                "owner": "owner-test",
                "scheduleId": "11111111-1111-4111-8111-111111111111",
                "title": "Watch",
                "turnId": id,
                "scheduledFor": "2026-01-01T08:00:00.000Z",
                "timeZone": "UTC",
                "createdAt": "2026-01-01T08:00:00.000Z",
                "status": "succeeded",
                "messageId": null,
                "messageText": null,
                "seen": seen
            })
        };
        let long = format!("Seen: {}", "84.99 EUR ".repeat(60));
        for (id, seen) in [
            (
                "00000001-0000-4000-8000-000000000001",
                json!("Seen: 84.99 EUR"),
            ),
            ("00000002-0000-4000-8000-000000000002", json!(long)),
            ("00000003-0000-4000-8000-000000000003", Value::Null),
        ] {
            store.put("schedule-runs", id, &run(id, seen)).unwrap();
        }
        let page = send(
            &store,
            "GET",
            "/api/schedule-runs?scheduleId=11111111-1111-4111-8111-111111111111",
            Value::Null,
        );
        let runs = page.body["runs"].as_array().unwrap();
        let by = |id: &str| runs.iter().find(|run| run["id"] == id).unwrap();
        let short = by("00000001-0000-4000-8000-000000000001");
        assert_eq!(short["seen"], json!("Seen: 84.99 EUR"));
        assert_eq!(short["quiet"], json!(true));
        assert!(short["messageId"].is_null());
        let bounded = by("00000002-0000-4000-8000-000000000002")["seen"]
            .as_str()
            .unwrap();
        assert!(bounded.chars().count() <= 160, "{bounded}");
        assert!(by("00000003-0000-4000-8000-000000000003")["seen"].is_null());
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

    #[test]
    fn run_cost_is_the_median_of_priced_runs_and_projects_a_month() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let created = create_schedule(
            &store,
            json!({ "title": "Daily", "prompt": "Review", "kind": "recurring", "cron": "0 8 * * *", "timeZone": "UTC" }),
        );
        let id = created["id"].as_str().unwrap().to_string();
        for (index, cost) in [json!(0.1), json!(0.2), json!(3.0), Value::Null]
            .iter()
            .enumerate()
        {
            let run = format!("00000000-0000-4000-8000-00000000000{index}");
            store
                .put(
                    "schedule-runs",
                    &run,
                    &json!({
                        "id": run, "owner": "owner-test", "scheduleId": id, "status": "succeeded",
                        "createdAt": format!("2026-01-0{}T08:00:00.000Z", index + 1), "costUsd": cost
                    }),
                )
                .unwrap();
        }
        let listed = send(&store, "GET", "/api/schedules", Value::Null);
        let view = &listed.body[0];
        assert_eq!(view["runUsd"], json!(0.2));
        let ratio = view["monthlyUsd"].as_f64().unwrap() / 0.2;
        assert!((ratio - 30.0).abs() < 0.5, "{ratio}");

        let patched = send(
            &store,
            "PATCH",
            &format!("/api/schedules/{id}"),
            json!({ "enabled": false }),
        );
        assert_eq!(patched.status, 200, "{:?}", patched.body);
        assert_eq!(patched.body["runUsd"], Value::Null);
        assert_eq!(patched.body["monthlyUsd"], Value::Null);
    }

    #[test]
    fn pause_resume_and_duplicate_titles_report_what_happened() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Live::default();
        let args = json!({ "title": "Morning", "prompt": "Brief me", "cron": "0 8 * * *" });
        let first = create_tool(&store, &live, "t", true, false, false, &args);
        let first: Value = serde_json::from_str(&first.content).unwrap();
        assert_eq!(first["reused"], json!(false));
        let again = create_tool(
            &store,
            &live,
            "t",
            true,
            false,
            false,
            &json!({ "title": "morning", "prompt": "Other", "cron": "0 9 * * *" }),
        );
        let again: Value = serde_json::from_str(&again.content).unwrap();
        assert_eq!(again["reused"], json!(true));
        assert_eq!(store.all("schedules").len(), 1);
        assert_eq!(store.all("schedules")[0]["prompt"], json!("Brief me"));

        let paused = pause_tool(&store, &live, "t", true, &json!({ "schedule": "Morning" }));
        let paused: Value = serde_json::from_str(&paused.content).unwrap();
        assert_eq!(paused["schedule"]["enabled"], json!(false));
        assert_eq!(paused["schedule"]["nextRun"], Value::Null);
        let resumed = resume_tool(&store, &live, "t", true, &json!({ "schedule": "Morning" }));
        let resumed: Value = serde_json::from_str(&resumed.content).unwrap();
        assert_eq!(resumed["schedule"]["enabled"], json!(true));
        assert!(resumed["schedule"]["nextRun"].is_string());
    }

    #[test]
    fn a_tool_schedule_with_run_at_runs_once_and_its_approval_keeps_the_time() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Live::default();
        let at = iso(chrono::Utc::now() + chrono::Duration::days(2));
        let saved = create_tool(
            &store,
            &live,
            "t",
            true,
            false,
            false,
            &json!({ "title": "Invoice check", "prompt": "Check for a reply", "runAt": at }),
        );
        assert!(!saved.is_error, "{}", saved.content);
        let schedule = find_schedule(&store, "Invoice check").unwrap();
        assert_eq!(schedule["kind"], json!("once"));
        assert_eq!(schedule["cron"], Value::Null);
        assert_eq!(schedule["runAt"], json!(at));
        assert_eq!(schedule["nextRun"], json!(at));

        let past = iso(chrono::Utc::now() - chrono::Duration::hours(1));
        for args in [
            json!({ "title": "Late", "prompt": "Check", "runAt": past }),
            json!({ "title": "Both", "prompt": "Check", "runAt": at, "cron": "0 9 * * *" }),
            json!({ "title": "Bad", "prompt": "Check", "runAt": "next tuesday" }),
        ] {
            assert!(create_tool(&store, &live, "t", true, false, false, &args).is_error);
        }

        let asked = create_tool(
            &store,
            &live,
            "t",
            false,
            false,
            false,
            &json!({ "title": "Follow up", "prompt": "Check again", "runAt": at }),
        );
        let asked: Value = serde_json::from_str(&asked.content).unwrap();
        assert_eq!(asked["status"], "approval_required");
        assert!(find_schedule(&store, "Follow up").is_err());
        let action = json!({
            "title": "Follow up",
            "prompt": "Check again",
            "cron": "",
            "runAt": at,
            "paused": false
        });
        let approved = create_approved(&store, &live, &action);
        assert_eq!(approved["ok"], json!(true), "{approved}");
        assert_eq!(
            find_schedule(&store, "Follow up").unwrap()["kind"],
            json!("once")
        );
    }

    #[test]
    fn pause_asks_without_the_owner_words_and_update_keeps_names_unique() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Live::default();
        for title in ["Morning", "Evening"] {
            let args = json!({ "title": title, "prompt": "Brief me", "cron": "0 8 * * *" });
            create_tool(&store, &live, "t", true, false, false, &args);
        }
        let asked = pause_tool(&store, &live, "t", false, &json!({ "schedule": "Morning" }));
        let asked: Value = serde_json::from_str(&asked.content).unwrap();
        assert_eq!(asked["status"], "approval_required");
        let morning = find_schedule(&store, "Morning").unwrap();
        assert_eq!(morning["enabled"], json!(true));

        let duplicate = update_tool(
            &store,
            &live,
            "t",
            true,
            false,
            &json!({ "schedule": "Evening", "title": "morning" }),
        );
        assert!(duplicate.is_error, "{}", duplicate.content);
        let long = update_tool(
            &store,
            &live,
            "t",
            true,
            false,
            &json!({ "schedule": "Evening", "prompt": "x".repeat(MAX_PROMPT + 1) }),
        );
        assert!(long.is_error, "{}", long.content);
    }

    #[test]
    fn a_plain_yes_to_the_first_brief_saves_the_daily_brief() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Live::default();
        store
            .put(
                "messages",
                "m1",
                &json!({
                    "id": "m1", "threadId": "t", "role": "assistant", "text": "Want a brief?",
                    "scheduleDefaultKey": "first-brief", "createdAt": "2026-01-01T00:00:00Z"
                }),
            )
            .unwrap();
        assert!(is_affirmative_reply("Yes please!"));
        assert!(!is_affirmative_reply("Delete everything"));
        let args = json!({ "title": "Morning brief", "prompt": "Brief me", "cron": "0 8 * * *" });
        let saved = create_tool(&store, &live, "t", false, true, false, &args);
        let saved: Value = serde_json::from_str(&saved.content).unwrap();
        assert_eq!(saved["ok"], json!(true), "{saved}");
        assert_eq!(
            store.all("schedules")[0]["defaultKey"],
            json!("morning-brief")
        );
    }

    #[test]
    fn timing_words_read_multi_hour_and_weekend_schedules() {
        assert_eq!(
            timing_words("0 9,17 * * 1-5"),
            "Every weekday at 9:00 AM and 5:00 PM"
        );
        assert_eq!(
            timing_words("30 7 * * 0,6"),
            "Every Saturday and Sunday at 7:30 AM"
        );
        assert_eq!(timing_words("0 0 * * *"), "Every day at 12:00 AM");
        assert_eq!(timing_words("*/5 * * * *"), "On the schedule */5 * * * *");
    }

    #[test]
    fn a_schedule_with_no_runs_is_priced_from_recent_chat_turns() {
        let store = Store::open_in_memory().unwrap();
        for (index, cost) in [0.1, 0.2, 3.0].into_iter().enumerate() {
            store
                .put(
                    "usage_entries",
                    &format!("u{index}"),
                    &json!({ "id": format!("u{index}"), "source": "chat", "status": "succeeded", "costUsd": cost, "at": format!("2026-01-0{}T00:00:00.000Z", index + 1) }),
                )
                .unwrap();
        }
        store
            .put(
                "usage_entries",
                "task",
                &json!({ "id": "task", "source": "task", "status": "succeeded", "costUsd": 50.0, "at": "2026-01-09T00:00:00.000Z" }),
            )
            .unwrap();
        let schedule = json!({ "id": "s1", "kind": "recurring", "enabled": true, "cron": "0 8 * * *", "timeZone": "UTC" });
        let from = chrono::Utc::now();
        let runs = cost_runs(&store, "s1").unwrap();
        let (run, monthly) = run_costs(&runs, &schedule, super::super::OWNER, from);
        assert_eq!(run, Some(0.2));
        let ratio = monthly.unwrap() / 0.2;
        assert!((29.0..=31.0).contains(&ratio), "{ratio}");
        let again = run_costs(&runs, &schedule, super::super::OWNER, from);
        assert_eq!(again.1, monthly);
        let paused = json!({ "id": "s1", "kind": "recurring", "enabled": false, "cron": "0 8 * * *", "timeZone": "UTC" });
        assert_eq!(
            run_costs(&runs, &paused, super::super::OWNER, from),
            (None, None)
        );
    }

    #[test]
    fn invisible_characters_are_caught_by_what_they_are_not_by_a_list() {
        for hidden in [
            '\u{2800}',
            '\u{034f}',
            '\u{17b4}',
            '\u{17b5}',
            '\u{1d173}',
            '\u{fff9}',
            '\u{200b}',
            '\u{202e}',
            '\u{2066}',
            '\u{feff}',
            '\u{e0041}',
            '\u{e000}',
            '\u{0378}',
            '\u{3164}',
            '\u{ffa0}',
            '\u{2028}',
            '\u{7}',
            '\u{85}',
        ] {
            assert!(hidden_character(hidden), "U+{:04X}", hidden as u32);
        }
        for shown in [
            'a',
            ' ',
            '\n',
            '\t',
            '\r',
            'é',
            '\u{627}',
            '\u{64e}',
            '\u{a0}',
            '\u{3000}',
            '\u{1f600}',
            '\u{fe0f}',
            '\u{4e2d}',
        ] {
            assert!(!hidden_character(shown), "U+{:04X}", shown as u32);
        }
    }

    #[test]
    fn direction_marks_and_windows_line_endings_never_refuse_the_owners_own_text() {
        assert_eq!(
            owner_text("\u{200f}تذكير\u{200e} كل\u{61c} يوم\r\nنهاية\rآخر"),
            "تذكير كل يوم\nنهاية\nآخر"
        );
        let parsed = clean_schedule_args(&json!({
            "title": "\u{200f}ملخص",
            "prompt": "\u{200f}أرسل لي ملخصا\r\nكل صباح",
            "cron": "0 8 * * *"
        }))
        .unwrap();
        assert_eq!(parsed.title, "ملخص");
        assert_eq!(parsed.prompt, "أرسل لي ملخصا\nكل صباح");
        let hidden = clean_schedule_args(&json!({
            "title": "Brief", "prompt": "Send\u{2800}it", "cron": "0 8 * * *"
        }));
        assert!(hidden.is_err());
    }
}
