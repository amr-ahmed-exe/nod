use super::{bots, chat, models_internal, pages, text, usage};
use crate::db::Store;
use crate::server::Live;
use crate::util::{Cron, iso, iso_now, parse_iso, sha256_hex, uuid, zone};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

const DEFAULT_TICK_SECONDS: u64 = 20;
const MIN_TICK_SECONDS: u64 = 5;
const MAX_TICK_SECONDS: u64 = 300;
const DEFAULT_LATE_SECONDS: u64 = 10 * 60;
const MIN_LATE_SECONDS: u64 = 60;
const MAX_LATE_SECONDS: u64 = 6 * 60 * 60;
const SKIPPED_LIMIT: usize = 100;

static SCHEDULER_STARTED: OnceLock<()> = OnceLock::new();
static RUNNING_SCHEDULES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

struct ScheduleClaim {
    id: String,
}

impl ScheduleClaim {
    fn acquire(id: &str) -> Option<Self> {
        let mut running = RUNNING_SCHEDULES
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        running
            .insert(id.to_string())
            .then(|| Self { id: id.to_string() })
    }
}

impl Drop for ScheduleClaim {
    fn drop(&mut self) {
        let mut running = RUNNING_SCHEDULES
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        running.remove(&self.id);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DueAction {
    Run,
    Disabled,
}

pub fn start_scheduler(store: Arc<Store>, live: Arc<Live>) {
    if SCHEDULER_STARTED.set(()).is_err() {
        return;
    }
    eprintln!("Nod scheduler started.");
    thread::spawn(move || {
        recover_interrupted(store.as_ref());
        let interval = tick_seconds();
        loop {
            run_due(&store, &live, Utc::now());
            super::procedure::sweep(&store, &live);
            super::memory::learning::sweep(&store, &live);
            super::onboarding_offer::sweep(&store, &live);
            thread::sleep(Duration::from_secs(interval));
        }
    });
}

pub struct RunInput<'a> {
    pub scheduled_for: Option<&'a str>,
    pub note: &'a str,
    pub job_id: Option<&'a str>,
    pub skipped: &'a [String],
}

pub fn begin_now(
    store: Arc<Store>,
    live: Arc<Live>,
    id: &str,
    schedule: Value,
    input: RunInput<'_>,
) -> Option<Value> {
    let claim = ScheduleClaim::acquire(id)?;
    begin_run(&store, &live, id, schedule, claim, input, None).map(|(_, active)| active)
}

fn run_due(store: &Arc<Store>, live: &Arc<Live>, now: DateTime<Utc>) -> usize {
    run_due_with(
        store.as_ref(),
        now,
        late_window(),
        |id, schedule, claim, due, note, skipped| {
            begin_run(
                store,
                live,
                id,
                schedule,
                claim,
                RunInput {
                    scheduled_for: Some(&due),
                    note: &note,
                    job_id: None,
                    skipped: &skipped,
                },
                Some(now),
            );
        },
    )
}

fn run_due_with(
    store: &Store,
    now: DateTime<Utc>,
    late: ChronoDuration,
    mut start: impl FnMut(&str, Value, ScheduleClaim, String, String, Vec<String>),
) -> usize {
    let mut started = 0;
    for mut schedule in store.all("schedules") {
        if !due(&schedule, now) {
            continue;
        }
        let id = text(&schedule, "id");
        if id.is_empty() {
            continue;
        }
        let Some(claim) = ScheduleClaim::acquire(&id) else {
            continue;
        };
        let Some(due_at) = schedule
            .get("nextRun")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        let marker = watch_marker(store, &schedule);
        let Some(action) = advance(&mut schedule, now) else {
            continue;
        };
        match action {
            DueAction::Run => {
                if let Some(marker) = marker {
                    let unchanged = schedule
                        .get("watchMarker")
                        .and_then(Value::as_str)
                        .is_some_and(|value| value == marker);
                    let succeeded = last_run_status(store, &id).as_deref() == Some("succeeded");
                    if unchanged && succeeded {
                        let _ = store.put("schedules", &id, &schedule);
                        continue;
                    }
                    schedule["watchMarker"] = json!(marker);
                }
                let missed = missed_fires(&schedule, &due_at, now, late);
                let note = late_note(&schedule, &due_at, now, missed.len(), late);
                if store.put("schedules", &id, &schedule).is_err() {
                    continue;
                }
                start(&id, schedule, claim, due_at, note, missed);
                started += 1;
            }
            DueAction::Disabled => {
                let _ = store.put("schedules", &id, &schedule);
            }
        }
    }
    started
}

fn due(schedule: &Value, now: DateTime<Utc>) -> bool {
    schedule.get("enabled").and_then(Value::as_bool) == Some(true)
        && matches!(
            schedule.get("kind").and_then(Value::as_str),
            Some("once") | Some("recurring")
        )
        && schedule
            .get("activeRun")
            .and_then(Value::as_object)
            .is_none()
        && !text(schedule, "prompt").trim().is_empty()
        && schedule
            .get("nextRun")
            .and_then(Value::as_str)
            .and_then(parse_iso)
            .is_some_and(|next| next <= now)
}

fn advance(schedule: &mut Value, now: DateTime<Utc>) -> Option<DueAction> {
    let object = schedule.as_object_mut()?;
    let kind = object.get("kind").and_then(Value::as_str)?.to_string();
    if kind == "once" {
        object.insert("enabled".to_string(), json!(false));
        object.insert("nextRun".to_string(), Value::Null);
        return Some(DueAction::Run);
    }
    if kind != "recurring" {
        return None;
    }
    let cron = object
        .get("cron")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let time_zone = object
        .get("timeZone")
        .and_then(Value::as_str)
        .unwrap_or("UTC")
        .to_string();
    match next_run_at(&cron, &time_zone, now) {
        Some(next) => {
            object.insert("nextRun".to_string(), json!(next));
            Some(DueAction::Run)
        }
        None => {
            object.insert("enabled".to_string(), json!(false));
            object.insert("nextRun".to_string(), Value::Null);
            Some(DueAction::Disabled)
        }
    }
}

fn last_run_status(store: &Store, schedule_id: &str) -> Option<String> {
    store
        .all("schedule-runs")
        .into_iter()
        .filter(|run| text(run, "scheduleId") == schedule_id)
        .max_by(|a, b| {
            text(a, "scheduledFor")
                .cmp(&text(b, "scheduledFor"))
                .then_with(|| text(a, "createdAt").cmp(&text(b, "createdAt")))
                .then_with(|| text(a, "id").cmp(&text(b, "id")))
        })
        .map(|run| text(&run, "status"))
}

fn watch_marker(store: &Store, schedule: &Value) -> Option<String> {
    if text(schedule, "kind") != "recurring" {
        return None;
    }
    let ids = schedule
        .get("watch")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect::<Vec<_>>();
    watch_state(store, &ids).map(|state| {
        format!(
            "{}:{}",
            schedule
                .get("revision")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            state
        )
    })
}

pub fn watchable(store: &Store, ids: &[String]) -> bool {
    !ids.is_empty()
        && ids.iter().all(|id| {
            store
                .get("apps", id)
                .is_some_and(|app| text(&app, "status") == "connected")
        })
}

pub fn watch_state(store: &Store, ids: &[String]) -> Option<String> {
    if !watchable(store, ids) {
        return None;
    }
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for id in ids {
        if !seen.insert(id) {
            continue;
        }
        let app = store.get("apps", id)?;
        rows.push(json!([
            id,
            text(&app, "status"),
            field(&app, "revision"),
            field(&app, "updatedAt"),
            field(&app, "watchRevision"),
            field(&app, "lastActivityAt"),
            field(&app, "lastEventAt"),
            field(&app, "lastMessageAt"),
            field(&app, "lastSyncAt"),
            field(&app, "inboxCursor"),
            field(&app, "activityToken"),
            field(&app, "changeToken")
        ]));
    }
    Some(sha256_hex(Value::Array(rows).to_string().as_bytes()))
}

fn field(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or(Value::Null)
}

fn missed_fires(
    schedule: &Value,
    due: &str,
    started: DateTime<Utc>,
    late: ChronoDuration,
) -> Vec<String> {
    let mut fires = Vec::new();
    let Some(due) = parse_iso(due) else {
        return fires;
    };
    if text(schedule, "kind") != "recurring" || started.signed_duration_since(due) <= late {
        return fires;
    }
    let cron = text(schedule, "cron");
    let time_zone = text(schedule, "timeZone");
    let mut cursor = due;
    while fires.len() < SKIPPED_LIMIT {
        let Some(next) = next_run_at(&cron, &time_zone, cursor) else {
            break;
        };
        let Some(parsed) = parse_iso(&next) else {
            break;
        };
        if parsed > started {
            break;
        }
        fires.push(next);
        cursor = parsed;
    }
    fires
}

fn late_note(
    schedule: &Value,
    due: &str,
    started: DateTime<Utc>,
    skipped: usize,
    late: ChronoDuration,
) -> String {
    let Some(due) = parse_iso(due) else {
        return String::new();
    };
    if started.signed_duration_since(due) <= late {
        return String::new();
    }
    let time_zone = zone(&text(schedule, "timeZone"));
    let format = |value: DateTime<Utc>| {
        value
            .with_timezone(&time_zone)
            .format("%a, %-d %b %Y, %H:%M %Z")
            .to_string()
    };
    let gap = if skipped == 0 {
        String::new()
    } else {
        let count = if skipped >= SKIPPED_LIMIT {
            format!("{SKIPPED_LIMIT} or more")
        } else {
            skipped.to_string()
        };
        let plural = if skipped == 1 { "run was" } else { "runs were" };
        format!(" {count} later {plural} skipped.")
    };
    format!(
        "\nThis run was due at {} and started at {}.{gap}",
        format(due),
        format(started)
    )
}

fn schedule_owner(schedule: &Value) -> String {
    schedule
        .get("owner")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(super::OWNER)
        .to_string()
}

fn begin_run(
    store: &Arc<Store>,
    live: &Arc<Live>,
    id: &str,
    mut schedule: Value,
    claim: ScheduleClaim,
    input: RunInput<'_>,
    now: Option<DateTime<Utc>>,
) -> Option<(String, Value)> {
    if schedule
        .get("activeRun")
        .and_then(Value::as_object)
        .is_some()
    {
        return None;
    }
    let prompt = text(&schedule, "prompt");
    if prompt.trim().is_empty() {
        return None;
    }
    let title = text(&schedule, "title");
    let time_zone = schedule
        .get("timeZone")
        .and_then(Value::as_str)
        .unwrap_or("UTC")
        .to_string();
    let turn_id = uuid();
    let run_id = uuid();
    let job_id = input.job_id.map(str::to_string).unwrap_or_else(uuid);
    let created_at = iso(now.unwrap_or_else(Utc::now));
    let scheduled_for = input
        .scheduled_for
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(&created_at)
        .to_string();
    let note = input.note;
    let skipped = input.skipped;
    let owner = schedule_owner(&schedule);
    let active = json!({
        "turnId": turn_id,
        "status": "running",
        "questionMessageId": null
    });
    schedule["activeRun"] = active.clone();
    schedule["jobId"] = json!(job_id);
    store.put("schedules", id, &schedule).ok()?;

    let initial_run = json!({
        "id": run_id,
        "owner": owner,
        "scheduleId": id,
        "scheduleRevision": schedule.get("revision").cloned().unwrap_or(json!(0)),
        "jobId": job_id,
        "title": title,
        "turnId": turn_id,
        "scheduledFor": scheduled_for,
        "timeZone": time_zone,
        "createdAt": created_at,
        "status": "running",
        "error": null,
        "observation": null,
        "observedAt": null,
        "messageId": null,
        "messagePreview": null,
        "messageText": null,
        "attachmentMessageId": null,
        "skipped": skipped
    });
    if store.put("schedule-runs", &run_id, &initial_run).is_err() {
        schedule["activeRun"] = Value::Null;
        let _ = store.put("schedules", id, &schedule);
        return None;
    }

    let worker_store = Arc::clone(store);
    let worker_live = Arc::clone(live);
    let sid = id.to_string();
    let worker_turn = turn_id.clone();
    let worker_title = title.clone();
    let worker_task = format!(
        "Scheduled task: {title}\n{prompt}\nDo this run now; the schedule already decided its timing. Deliver what this schedule asks for in this run, even when an earlier message covered the same ground. When it asks for nothing to be sent, message the owner only about a useful result, a problem or a necessary question.{note}"
    );
    let sched_model = resolve_schedule_model(worker_store.as_ref(), &schedule);
    let agent_id = text(&schedule, "agentId");
    let worker_agent = if agent_id.is_empty() || !worker_store.exists("bots", &agent_id) {
        bots::MAIN_BOT_ID.to_string()
    } else {
        agent_id
    };
    let worker_run = initial_run.clone();

    thread::spawn(move || {
        let _claim = claim;
        let model_res = if worker_store.exists("stopped-turns", &worker_turn) {
            Err("Stopped.".to_string())
        } else {
            let mut system = bots::build_system_prompt(worker_store.as_ref(), &worker_agent, false);
            system.push_str(&format!(
                "\n\n[RUNNING THE SCHEDULED TASK \"{worker_title}\"]\nExecute or answer concisely and clearly. \
                If the task creates or updates a Page, call `create_page` with complete self-contained HTML or output <nod-page> HTML. \
                A scheduled run cannot create schedules."
            ));
            let history = vec![("user".to_string(), worker_task.clone())];
            let is_read_only = text(&schedule, "kind") == "watch";
            let mut attempt = 0u8;
            loop {
                match chat::run_agent_with_tools(
                    worker_store.as_ref(),
                    &worker_live,
                    &worker_turn,
                    &sid,
                    &worker_agent,
                    true,
                    Some(&sid),
                    false,
                    false,
                    &worker_task,
                    sched_model.as_ref(),
                    None,
                    Some(&system),
                    &history,
                    |_| {},
                ) {
                    Ok(agent_run) => {
                        let outcome = agent_run.outcome;
                        usage::record_llm_usage(
                            worker_store.as_ref(),
                            &worker_live,
                            &outcome.provider,
                            &outcome.model_id,
                            "schedule",
                            &worker_title,
                            outcome.input_tokens,
                            outcome.output_tokens,
                            outcome.cost_usd,
                            None,
                        );
                        let (clean, _artifacts, saved_pages) = pages::extract_and_save_pages(
                            worker_store.as_ref(),
                            &worker_live,
                            &outcome.text,
                            true,
                            Some(&sid),
                        );
                        let trimmed = clean.trim();
                        break if trimmed.is_empty() && !saved_pages.is_empty() {
                            let titles: Vec<String> =
                                saved_pages.iter().map(|page| text(page, "title")).collect();
                            Ok(format!("Updated page(s): {}", titles.join(", ")))
                        } else if trimmed.is_empty() && !agent_run.notes.is_empty() {
                            Ok(agent_run.notes.join("; "))
                        } else {
                            Ok(trimmed.to_string())
                        };
                    }
                    Err(error) if error == crate::llm::DEMO => {
                        break Err(
                            "No language model is connected, so this scheduled run did not run."
                                .to_string(),
                        );
                    }
                    Err(error) => {
                        let status_code = extract_transient_status(&error);
                        if should_retry_scheduled_read(is_read_only, status_code, attempt) {
                            attempt += 1;
                            thread::sleep(Duration::from_secs(2));
                            continue;
                        }
                        break Err(error);
                    }
                }
            }
        };
        finish_run(worker_store.as_ref(), &worker_live, &worker_run, model_res);
    });

    Some((turn_id, active))
}

fn finish_run(store: &Store, live: &Live, initial: &Value, result: Result<String, String>) {
    let run_id = text(initial, "id");
    let turn_id = text(initial, "turnId");
    let schedule_id = text(initial, "scheduleId");
    let mut run = store
        .get("schedule-runs", &run_id)
        .unwrap_or_else(|| initial.clone());
    let stopped = store.exists("stopped-turns", &turn_id)
        || run.get("status").and_then(Value::as_str) == Some("cancelled");
    let (status, message_text, error_text) = if stopped {
        ("cancelled", None, Some("Stopped.".to_string()))
    } else {
        match result {
            Ok(text) if is_no_reply_sentinel(&text) => ("succeeded", None, None),
            Ok(text) => ("succeeded", Some(text), None),
            Err(error) => ("failed", None, Some(error)),
        }
    };
    run["status"] = json!(status);
    run["error"] = error_text.map(|value| json!(value)).unwrap_or(Value::Null);
    run["messageId"] = Value::Null;
    run["messageText"] = message_text
        .as_deref()
        .map(|value| json!(value))
        .unwrap_or(Value::Null);
    run["messagePreview"] = message_text
        .as_deref()
        .map(|value| json!(preview(value)))
        .unwrap_or(Value::Null);
    run["attachmentMessageId"] = Value::Null;
    let _ = store.put("schedule-runs", &run_id, &run);
    if let Some(mut schedule) = store.get("schedules", &schedule_id)
        && schedule
            .get("activeRun")
            .and_then(|active| active.get("turnId"))
            .and_then(Value::as_str)
            == Some(turn_id.as_str())
    {
        schedule["activeRun"] = Value::Null;
        let _ = store.put("schedules", &schedule_id, &schedule);
    }
    live.broadcast(&json!({ "type": "refresh" }));
}

fn preview(value: &str) -> String {
    let characters: Vec<char> = value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    if characters.len() > 160 {
        let mut preview: String = characters.into_iter().take(159).collect();
        preview = preview.trim_end().to_string();
        preview.push('…');
        preview
    } else {
        characters.into_iter().collect()
    }
}

pub fn stop(
    store: &Arc<Store>,
    live: &Arc<Live>,
    owner: &str,
    id: &str,
    turn_id: &str,
) -> Result<(), String> {
    let Some(schedule) = store.get("schedules", id).filter(|schedule| {
        schedule
            .get("owner")
            .and_then(Value::as_str)
            .is_none_or(|value| value == owner)
    }) else {
        return Err("Schedule run not found.".to_string());
    };
    let Some(mut run) = store.all("schedule-runs").into_iter().find(|run| {
        text(run, "scheduleId") == id
            && text(run, "turnId") == turn_id
            && run
                .get("owner")
                .and_then(Value::as_str)
                .is_none_or(|value| value == owner)
    }) else {
        return Err("Schedule run not found.".to_string());
    };
    let status = text(&run, "status");
    if matches!(
        status.as_str(),
        "succeeded" | "failed" | "cancelled" | "skipped"
    ) {
        return Ok(());
    }
    let _ = store.put(
        "stopped-turns",
        turn_id,
        &json!({ "at": iso_now(), "owner": owner }),
    );
    run["status"] = json!("cancelled");
    run["error"] = json!("Stopped.");
    let _ = store.put("schedule-runs", &text(&run, "id"), &run);
    let mut schedule = schedule;
    if schedule
        .get("activeRun")
        .and_then(|active| active.get("turnId"))
        .and_then(Value::as_str)
        == Some(turn_id)
    {
        schedule["activeRun"] = Value::Null;
        let _ = store.put("schedules", id, &schedule);
    }
    live.broadcast(&json!({ "type": "refresh" }));
    Ok(())
}

fn recover_interrupted(store: &Store) {
    for mut run in store.all("schedule-runs") {
        if run.get("status").and_then(Value::as_str) != Some("running") {
            continue;
        }
        let Some(id) = run.get("id").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        if let Some(object) = run.as_object_mut() {
            object.insert("status".to_string(), json!("failed"));
            object.insert(
                "error".to_string(),
                json!("Nod restarted before this run finished."),
            );
        }
        let _ = store.put("schedule-runs", &id, &run);
    }
    for mut schedule in store.all("schedules") {
        if schedule
            .get("activeRun")
            .and_then(Value::as_object)
            .is_none()
        {
            continue;
        }
        let Some(id) = schedule
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        schedule["activeRun"] = Value::Null;
        let _ = store.put("schedules", &id, &schedule);
    }
}

fn resolve_schedule_model(store: &Store, schedule: &Value) -> Option<Value> {
    if schedule
        .get("useAgentModel")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && let Some(agent) = schedule
            .get("agentId")
            .and_then(Value::as_str)
            .and_then(|id| bots::get_bot(store, id))
        && let Some(model) = agent.get("model").filter(|value| !value.is_null())
    {
        return Some(model.clone());
    }
    if let Some(model) = schedule.get("model").filter(|value| !value.is_null()) {
        return Some(model.clone());
    }
    let state = models_internal(store);
    if let Some(route) = state
        .pointer("/routes/schedule")
        .filter(|value| !value.is_null())
    {
        if route.as_str() == Some("light") {
            if let Some(light) = state.get("light").filter(|value| !value.is_null()) {
                return Some(light.clone());
            }
        } else {
            return Some(route.clone());
        }
    }
    None
}

pub fn next_run_at(cron_expr: &str, time_zone: &str, after: DateTime<Utc>) -> Option<String> {
    let cron = Cron::parse(cron_expr)?;
    let time_zone = zone(time_zone);
    cron.next_runs(after, time_zone, 1)
        .first()
        .map(|value| iso(*value))
}

fn tick_seconds() -> u64 {
    env_seconds(
        "NOD_SCHEDULE_TICK_SECONDS",
        DEFAULT_TICK_SECONDS,
        MIN_TICK_SECONDS,
        MAX_TICK_SECONDS,
    )
}

fn late_window() -> ChronoDuration {
    ChronoDuration::seconds(env_seconds(
        "NOD_SCHEDULE_LATE_SECONDS",
        DEFAULT_LATE_SECONDS,
        MIN_LATE_SECONDS,
        MAX_LATE_SECONDS,
    ) as i64)
}

fn env_seconds(key: &str, fallback: u64, min: u64, max: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .filter(|value: &u64| (min..=max).contains(value))
        .unwrap_or(fallback)
}

fn extract_transient_status(error: &str) -> Option<u16> {
    [429u16, 502, 503, 504]
        .into_iter()
        .find(|&code| error.contains(&code.to_string()))
}

pub fn is_no_reply_sentinel(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.eq_ignore_ascii_case("NO_REPLY") || trimmed.eq_ignore_ascii_case("[NO_REPLY]")
}

pub fn should_retry_scheduled_read(
    is_read_only: bool,
    status_code: Option<u16>,
    attempt: u8,
) -> bool {
    is_read_only && attempt == 0 && matches!(status_code, Some(429 | 502 | 503 | 504))
}

pub fn schedule_first_morning_brief_if_eligible(
    store: &Store,
    owner: &str,
    now: DateTime<Utc>,
) -> Option<String> {
    let has_model = models_internal(store)
        .get("selection")
        .and_then(|s| s.get("connectionId"))
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty() && id != super::DEMO_CONNECTION);
    if !has_model {
        return None;
    }
    let already_created = store.all("schedules").into_iter().any(|s| {
        s.get("owner")
            .and_then(Value::as_str)
            .is_none_or(|o| o == owner)
            && s.get("firstMorningBrief").and_then(Value::as_bool) == Some(true)
    });
    if already_created {
        return None;
    }
    let id = uuid();
    let run_at = iso(now + ChronoDuration::hours(24));
    let record = json!({
        "id": id,
        "owner": owner,
        "kind": "once",
        "title": "Morning brief",
        "prompt": "Prepare a concise morning brief from connected apps.",
        "runAt": run_at,
        "nextRun": run_at,
        "timeZone": "UTC",
        "enabled": true,
        "firstMorningBrief": true,
        "revision": 1,
        "createdAt": iso(now),
        "updatedAt": iso(now)
    });
    store.put("schedules", &id, &record).ok()?;
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .expect("timestamp")
            .with_timezone(&Utc)
    }

    fn schedule(id: &str, next: &str) -> Value {
        json!({
            "id": id,
            "title": "Daily",
            "prompt": "Summarize the day",
            "kind": "recurring",
            "cron": "0 8 * * *",
            "timeZone": "UTC",
            "enabled": true,
            "revision": 0,
            "nextRun": next,
            "activeRun": null
        })
    }

    fn ready_app(store: &Store, id: &str, activity: &str) {
        store
            .put(
                "apps",
                id,
                &json!({
                    "id": id,
                    "status": "connected",
                    "lastActivityAt": activity
                }),
            )
            .unwrap();
    }

    #[test]
    fn due_requires_enabled_idle_past_and_an_instruction() {
        let now = at("2026-01-01T09:00:00Z");
        assert!(due(&schedule("schedule-1", "2026-01-01T08:00:00Z"), now));

        let mut future = schedule("schedule-1", "2026-01-02T08:00:00Z");
        assert!(!due(&future, now));

        future["nextRun"] = json!("2026-01-01T08:00:00Z");
        future["enabled"] = json!(false);
        assert!(!due(&future, now));

        future["enabled"] = json!(true);
        future["activeRun"] = json!({ "turnId": "turn", "status": "running" });
        assert!(!due(&future, now));

        future["activeRun"] = Value::Null;
        future["prompt"] = json!(" ");
        assert!(!due(&future, now));

        future["prompt"] = json!("Summarize");
        future["kind"] = json!("watch");
        assert!(!due(&future, now));

        future["kind"] = json!("once");
        assert!(due(&future, now));
    }

    #[test]
    fn once_disables_itself_and_recurring_moves_past_now() {
        let now = at("2026-01-01T09:00:00Z");

        let mut once = schedule("schedule-1", "2026-01-01T08:00:00Z");
        once["kind"] = json!("once");
        assert_eq!(advance(&mut once, now), Some(DueAction::Run));
        assert_eq!(once["enabled"], json!(false));
        assert!(once["nextRun"].is_null());

        let mut recurring = schedule("schedule-1", "2026-01-01T08:55:00Z");
        assert_eq!(advance(&mut recurring, now), Some(DueAction::Run));
        assert_eq!(recurring["enabled"], json!(true));
        assert_eq!(recurring["nextRun"], json!("2026-01-02T08:00:00.000Z"));
    }

    #[test]
    fn late_recurring_run_fires_once_and_reports_the_skipped_occurrences() {
        let store = Store::open_in_memory().expect("store");
        store
            .put(
                "schedules",
                "daily",
                &schedule("daily", "2026-01-01T08:00:00Z"),
            )
            .expect("schedule");

        let mut starts = Vec::new();
        let started = run_due_with(
            &store,
            at("2026-01-03T09:00:00Z"),
            ChronoDuration::minutes(10),
            |_, _, claim, due, note, skipped| {
                starts.push((due, note, skipped));
                drop(claim);
            },
        );
        assert_eq!(started, 1);
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].0, "2026-01-01T08:00:00Z");
        assert!(starts[0].1.contains("This run was due at"));
        assert_eq!(starts[0].2.len(), 2);
        assert_eq!(starts[0].2[0], "2026-01-02T08:00:00.000Z");
        assert_eq!(starts[0].2[1], "2026-01-03T08:00:00.000Z");
        assert!(store.all("schedule-runs").is_empty());

        let updated = store.get("schedules", "daily").expect("schedule");
        assert_eq!(updated["nextRun"], json!("2026-01-04T08:00:00.000Z"));
        assert_eq!(updated["enabled"], json!(true));
    }

    #[test]
    fn watch_schedule_runs_once_and_skips_until_the_signal_changes() {
        let store = Store::open_in_memory().expect("store");
        let app = "11111111-1111-4111-8111-111111111111";
        ready_app(&store, app, "2026-01-01T07:00:00.000Z");
        let mut watched = schedule("watch", "2026-01-01T08:00:00Z");
        watched["watch"] = json!([app]);
        store.put("schedules", "watch", &watched).expect("watch");

        let now = at("2026-01-01T08:01:00Z");
        let mut starts = 0;
        let started = run_due_with(
            &store,
            now,
            ChronoDuration::minutes(10),
            |_, _, claim, _, _, _| {
                starts += 1;
                drop(claim);
            },
        );
        assert_eq!(started, 1);
        assert_eq!(starts, 1);
        let marker = store.get("schedules", "watch").expect("watch")["watchMarker"].clone();
        assert!(marker.is_string());
        store
            .put(
                "schedule-runs",
                "first",
                &json!({
                    "id": "first",
                    "scheduleId": "watch",
                    "status": "succeeded",
                    "scheduledFor": "2026-01-01T08:00:00.000Z",
                    "createdAt": "2026-01-01T08:01:00.000Z"
                }),
            )
            .unwrap();

        let mut due_again = store.get("schedules", "watch").expect("watch");
        due_again["nextRun"] = json!("2026-01-02T08:00:00.000Z");
        store.put("schedules", "watch", &due_again).unwrap();
        let started = run_due_with(
            &store,
            at("2026-01-02T08:01:00Z"),
            ChronoDuration::minutes(10),
            |_, _, claim, _, _, _| {
                starts += 1;
                drop(claim);
            },
        );
        assert_eq!(started, 0);
        assert_eq!(starts, 1);
        assert_eq!(
            store.get("schedules", "watch").expect("watch")["watchMarker"],
            marker
        );

        ready_app(&store, app, "2026-01-02T08:30:00.000Z");
        let mut due_changed = store.get("schedules", "watch").expect("watch");
        due_changed["nextRun"] = json!("2026-01-03T08:00:00.000Z");
        store.put("schedules", "watch", &due_changed).unwrap();
        let started = run_due_with(
            &store,
            at("2026-01-03T08:01:00Z"),
            ChronoDuration::minutes(10),
            |_, _, claim, _, _, _| {
                starts += 1;
                drop(claim);
            },
        );
        assert_eq!(started, 1);
        assert_eq!(starts, 2);
        assert_eq!(store.all("schedule-runs").len(), 1);
    }

    #[test]
    fn invalid_cron_disables_instead_of_spinning() {
        let mut invalid = schedule("schedule-1", "2026-01-01T08:00:00Z");
        invalid["cron"] = json!("not a cron");
        assert_eq!(
            advance(&mut invalid, at("2026-01-01T09:00:00Z")),
            Some(DueAction::Disabled)
        );
        assert_eq!(invalid["enabled"], json!(false));
        assert!(invalid["nextRun"].is_null());
    }

    #[test]
    fn claim_allows_one_runner_per_schedule() {
        let id = uuid();
        let first = ScheduleClaim::acquire(&id).expect("first claim");
        assert!(ScheduleClaim::acquire(&id).is_none());
        drop(first);
        assert!(ScheduleClaim::acquire(&id).is_some());
    }

    #[test]
    fn tick_starts_due_schedules_only_once() {
        let store = Store::open_in_memory().expect("store");
        let now = at("2026-01-01T09:00:00Z");
        store
            .put("schedules", "due", &schedule("due", "2026-01-01T08:55:00Z"))
            .expect("due");
        store
            .put(
                "schedules",
                "future",
                &schedule("future", "2026-01-02T08:00:00Z"),
            )
            .expect("future");
        let mut paused = schedule("paused", "2026-01-01T08:00:00Z");
        paused["enabled"] = json!(false);
        store.put("schedules", "paused", &paused).expect("paused");

        let mut seen: Vec<String> = Vec::new();
        let started = run_due_with(
            &store,
            now,
            ChronoDuration::minutes(10),
            |id, _, claim, due, _, _| {
                seen.push(format!("{id}@{due}"));
                drop(claim);
            },
        );
        assert_eq!(started, 1);
        assert_eq!(seen, vec!["due@2026-01-01T08:55:00Z".to_string()]);
        assert_eq!(
            store.get("schedules", "due").expect("due")["nextRun"],
            json!("2026-01-02T08:00:00.000Z")
        );
        assert_eq!(
            run_due_with(
                &store,
                now,
                ChronoDuration::minutes(10),
                |_, _, _, _, _, _| {}
            ),
            0
        );
    }

    #[test]
    fn stop_fences_a_running_run_and_clears_the_active_run() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        store
            .put(
                "schedules",
                "orphan",
                &json!({
                    "id": "orphan",
                    "owner": "owner-test",
                    "title": "Daily",
                    "prompt": "Summarize",
                    "kind": "recurring",
                    "enabled": true,
                    "revision": 0,
                    "nextRun": "2026-01-02T08:00:00.000Z",
                    "activeRun": { "turnId": "turn-1", "status": "running" }
                }),
            )
            .unwrap();
        store
            .put(
                "schedule-runs",
                "run-1",
                &json!({
                    "id": "run-1",
                    "owner": "owner-test",
                    "scheduleId": "orphan",
                    "turnId": "turn-1",
                    "status": "running",
                    "error": null
                }),
            )
            .unwrap();

        stop(&store, &live, "owner-test", "orphan", "turn-1").expect("stop");
        let schedule = store.get("schedules", "orphan").expect("schedule");
        assert!(schedule["activeRun"].is_null());
        let run = store.get("schedule-runs", "run-1").expect("run");
        assert_eq!(run["status"], json!("cancelled"));
        assert_eq!(run["error"], json!("Stopped."));

        finish_run(&store, &live, &run, Ok("late output".to_string()));
        let run = store.get("schedule-runs", "run-1").expect("run");
        assert_eq!(run["status"], json!("cancelled"));
        assert!(run["messageText"].is_null());
        assert!(stop(&store, &live, "other-owner", "orphan", "turn-1").is_err());
    }

    #[test]
    fn restart_marks_orphan_runs_failed_and_clears_active_run() {
        let store = Store::open_in_memory().expect("store");
        store
            .put(
                "schedules",
                "orphan",
                &json!({
                    "id": "orphan",
                    "title": "Daily",
                    "prompt": "Summarize",
                    "kind": "recurring",
                    "enabled": true,
                    "revision": 3,
                    "nextRun": "2026-01-02T08:00:00.000Z",
                    "activeRun": { "turnId": "turn-1", "status": "running" }
                }),
            )
            .expect("schedule");
        store
            .put(
                "schedule-runs",
                "run-1",
                &json!({
                    "id": "run-1",
                    "scheduleId": "orphan",
                    "turnId": "turn-1",
                    "status": "running",
                    "error": null
                }),
            )
            .expect("run");

        recover_interrupted(&store);

        let schedule = store.get("schedules", "orphan").expect("schedule");
        assert!(schedule["activeRun"].is_null());
        assert_eq!(schedule["revision"], json!(3));
        let run = store.get("schedule-runs", "run-1").expect("run");
        assert_eq!(run["status"], json!("failed"));
        assert_eq!(
            run["error"],
            json!("Nod restarted before this run finished.")
        );
    }

    #[test]
    fn no_reply_sentinel_delivers_messages_mentioning_no_reply_email() {
        assert!(is_no_reply_sentinel("NO_REPLY"));
        assert!(is_no_reply_sentinel("  [no_reply] "));
        assert!(!is_no_reply_sentinel(
            "An email arrived from no_reply@example.com about your flight."
        ));
    }

    #[test]
    fn scheduled_read_retry_never_retries_writes_or_second_attempt() {
        assert!(should_retry_scheduled_read(true, Some(503), 0));
        assert!(should_retry_scheduled_read(true, Some(429), 0));
        assert!(!should_retry_scheduled_read(true, Some(503), 1));
        assert!(!should_retry_scheduled_read(false, Some(503), 0));
        assert!(!should_retry_scheduled_read(true, Some(400), 0));
    }

    #[test]
    fn first_morning_brief_requires_model_and_schedules_once() {
        let store = Store::open_in_memory().unwrap();
        let now = Utc::now();
        assert!(
            schedule_first_morning_brief_if_eligible(&store, super::super::OWNER, now).is_none()
        );
        store.update_setting(
            "models",
            &json!({ "selection": { "connectionId": "conn-1", "modelId": "gpt-4o" } }),
        );
        let first = schedule_first_morning_brief_if_eligible(&store, super::super::OWNER, now);
        assert!(first.is_some());
        let second = schedule_first_morning_brief_if_eligible(&store, super::super::OWNER, now);
        assert!(second.is_none());
    }
}
