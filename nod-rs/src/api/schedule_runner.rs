use super::{bots, chat, models_internal, pages, text, usage};
use crate::db::Store;
use crate::server::Live;
use crate::util::{Cron, iso, iso_now, parse_iso, uuid, zone};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

const DEFAULT_TICK_SECONDS: u64 = 20;
const MIN_TICK_SECONDS: u64 = 5;
const MAX_TICK_SECONDS: u64 = 300;
const DEFAULT_LATE_SECONDS: u64 = 15 * 60;
const MIN_LATE_SECONDS: u64 = 60;
const MAX_LATE_SECONDS: u64 = 6 * 60 * 60;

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
    Missed,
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
            thread::sleep(Duration::from_secs(interval));
        }
    });
}

pub fn begin_now(store: Arc<Store>, live: Arc<Live>, id: &str, schedule: Value) -> Option<Value> {
    let claim = ScheduleClaim::acquire(id)?;
    begin_run(&store, &live, id, schedule, claim, None).map(|(_, active)| active)
}

fn run_due(store: &Arc<Store>, live: &Arc<Live>, now: DateTime<Utc>) -> usize {
    run_due_with(
        store.as_ref(),
        now,
        late_window(),
        |id, schedule, claim, due| {
            begin_run(store, live, id, schedule, claim, Some(due));
        },
    )
}

fn run_due_with(
    store: &Store,
    now: DateTime<Utc>,
    late: ChronoDuration,
    mut start: impl FnMut(&str, Value, ScheduleClaim, String),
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
        let Some(action) = advance(&mut schedule, now, late) else {
            continue;
        };
        match action {
            DueAction::Run => {
                if store.put("schedules", &id, &schedule).is_err() {
                    continue;
                }
                start(&id, schedule, claim, due_at);
                started += 1;
            }
            DueAction::Missed => record_skipped(store, &id, &mut schedule, &due_at),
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

fn advance(schedule: &mut Value, now: DateTime<Utc>, late: ChronoDuration) -> Option<DueAction> {
    let object = schedule.as_object_mut()?;
    let kind = object.get("kind").and_then(Value::as_str)?.to_string();
    let due_at = object
        .get("nextRun")
        .and_then(Value::as_str)
        .and_then(parse_iso)?;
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
            Some(if now.signed_duration_since(due_at) <= late {
                DueAction::Run
            } else {
                DueAction::Missed
            })
        }
        None => {
            object.insert("enabled".to_string(), json!(false));
            object.insert("nextRun".to_string(), Value::Null);
            Some(DueAction::Disabled)
        }
    }
}

fn record_skipped(store: &Store, id: &str, schedule: &mut Value, due_at: &str) {
    let Some(object) = schedule.as_object_mut() else {
        return;
    };
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let time_zone = object
        .get("timeZone")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("UTC")
        .to_string();
    let run_id = uuid();
    let run = json!({
        "id": run_id,
        "scheduleId": id,
        "title": title,
        "turnId": uuid(),
        "scheduledFor": due_at,
        "timeZone": time_zone,
        "createdAt": iso_now(),
        "status": "skipped",
        "error": "Missed while Nod was not running.",
        "observation": null,
        "messageId": null,
        "messagePreview": null,
        "messageText": null,
        "attachmentMessageId": null,
        "costUsd": null
    });
    if store.put("schedule-runs", &run_id, &run).is_err() {
        return;
    }
    object.insert("activeRun".to_string(), Value::Null);
    object.insert("lastRun".to_string(), run);
    let revision = object.get("revision").and_then(Value::as_i64).unwrap_or(0);
    object.insert("revision".to_string(), json!(revision + 1));
    let _ = store.put("schedules", id, &*schedule);
}

fn begin_run(
    store: &Arc<Store>,
    live: &Arc<Live>,
    id: &str,
    mut schedule: Value,
    claim: ScheduleClaim,
    scheduled_for: Option<String>,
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
    let created_at = iso_now();
    let scheduled_for = scheduled_for
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| created_at.clone());
    let active = json!({
        "turnId": turn_id,
        "status": "running",
        "questionMessageId": null
    });
    if let Some(object) = schedule.as_object_mut() {
        object.insert("activeRun".to_string(), active.clone());
    }
    store.put("schedules", id, &schedule).ok()?;

    let initial_run = json!({
        "id": run_id,
        "scheduleId": id,
        "title": title,
        "turnId": turn_id,
        "scheduledFor": scheduled_for,
        "timeZone": time_zone,
        "createdAt": created_at,
        "status": "running",
        "error": null,
        "observation": null,
        "messageId": null,
        "messagePreview": null,
        "messageText": null,
        "attachmentMessageId": null,
        "costUsd": null
    });
    if store.put("schedule-runs", &run_id, &initial_run).is_err() {
        if let Some(object) = schedule.as_object_mut() {
            object.insert("activeRun".to_string(), Value::Null);
        }
        let _ = store.put("schedules", id, &schedule);
        return None;
    }

    let worker_store = Arc::clone(store);
    let worker_live = Arc::clone(live);
    let sid = id.to_string();
    let worker_turn = turn_id.clone();
    let worker_title = title.clone();
    let worker_prompt = prompt.clone();
    let worker_time_zone = time_zone.clone();
    let worker_scheduled_for = scheduled_for.clone();
    let sched_model = resolve_schedule_model(worker_store.as_ref(), &schedule);
    let agent_id = text(&schedule, "agentId");
    let worker_agent = if agent_id.is_empty() || !worker_store.exists("bots", &agent_id) {
        bots::MAIN_BOT_ID.to_string()
    } else {
        agent_id
    };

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
            let history = vec![("user".to_string(), worker_prompt.clone())];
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
                &worker_prompt,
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
                    if trimmed.is_empty() && !saved_pages.is_empty() {
                        let titles: Vec<String> =
                            saved_pages.iter().map(|page| text(page, "title")).collect();
                        Ok(format!("Updated page(s): {}", titles.join(", ")))
                    } else if trimmed.is_empty() && !agent_run.notes.is_empty() {
                        Ok(agent_run.notes.join("; "))
                    } else {
                        Ok(trimmed.to_string())
                    }
                }
                Err(error) if error == crate::llm::DEMO => Err(
                    "No language model is connected, so this scheduled run did not run."
                        .to_string(),
                ),
                Err(error) => Err(error),
            }
        };

        let cancelled = worker_store.exists("stopped-turns", &worker_turn);
        let status = if cancelled {
            "cancelled"
        } else if model_res.is_ok() {
            "succeeded"
        } else {
            "failed"
        };
        let (message_text, error_text) = match model_res {
            Ok(value) if !cancelled => (Some(value), None),
            Ok(_) => (None, Some("Stopped.".to_string())),
            Err(error) => (None, Some(error)),
        };
        let preview = message_text
            .as_ref()
            .map(|value| value.chars().take(160).collect::<String>());
        let final_run = json!({
            "id": run_id,
            "scheduleId": sid,
            "title": worker_title,
            "turnId": worker_turn,
            "scheduledFor": worker_scheduled_for,
            "timeZone": worker_time_zone,
            "createdAt": created_at,
            "status": status,
            "error": error_text,
            "observation": null,
            "messageId": null,
            "messagePreview": preview,
            "messageText": message_text,
            "attachmentMessageId": null,
            "costUsd": null
        });
        let _ = worker_store.put("schedule-runs", &run_id, &final_run);
        if let Some(mut updated) = worker_store.get("schedules", &sid) {
            if let Some(object) = updated.as_object_mut() {
                object.insert("activeRun".to_string(), Value::Null);
                object.insert("lastRun".to_string(), final_run);
                let revision = object.get("revision").and_then(Value::as_i64).unwrap_or(0);
                object.insert("revision".to_string(), json!(revision + 1));
            }
            let _ = worker_store.put("schedules", &sid, &updated);
        }
        worker_live.broadcast(&json!({ "type": "refresh" }));
    });

    Some((turn_id, active))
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
        if let Some(object) = schedule.as_object_mut() {
            object.insert("activeRun".to_string(), Value::Null);
            let revision = object.get("revision").and_then(Value::as_i64).unwrap_or(0);
            object.insert("revision".to_string(), json!(revision + 1));
        }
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
            "revision": 1,
            "nextRun": next,
            "activeRun": null
        })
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
        let late = ChronoDuration::minutes(15);

        let mut once = schedule("schedule-1", "2026-01-01T08:00:00Z");
        once["kind"] = json!("once");
        assert_eq!(advance(&mut once, now, late), Some(DueAction::Run));
        assert_eq!(once["enabled"], json!(false));
        assert!(once["nextRun"].is_null());

        let mut recent = schedule("schedule-1", "2026-01-01T08:55:00Z");
        assert_eq!(advance(&mut recent, now, late), Some(DueAction::Run));
        assert_eq!(recent["enabled"], json!(true));
        assert_eq!(recent["nextRun"], json!("2026-01-02T08:00:00.000Z"));

        let mut stale = schedule("schedule-1", "2026-01-01T08:00:00Z");
        assert_eq!(advance(&mut stale, now, late), Some(DueAction::Missed));
        assert_eq!(stale["enabled"], json!(true));
        assert_eq!(stale["nextRun"], json!("2026-01-02T08:00:00.000Z"));
    }

    #[test]
    fn missed_recurring_run_is_recorded_in_history() {
        let store = Store::open_in_memory().expect("store");
        store
            .put(
                "schedules",
                "daily",
                &schedule("daily", "2026-01-01T08:00:00Z"),
            )
            .expect("schedule");

        let mut starts = 0;
        let started = run_due_with(
            &store,
            at("2026-01-01T09:00:00Z"),
            ChronoDuration::minutes(15),
            |_, _, _, _| starts += 1,
        );
        assert_eq!(started, 0);
        assert_eq!(starts, 0);

        let runs = store.all("schedule-runs");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0]["status"], json!("skipped"));
        assert_eq!(runs[0]["scheduledFor"], json!("2026-01-01T08:00:00Z"));
        assert_eq!(runs[0]["error"], json!("Missed while Nod was not running."));

        let updated = store.get("schedules", "daily").expect("schedule");
        assert_eq!(updated["lastRun"]["status"], json!("skipped"));
        assert_eq!(updated["nextRun"], json!("2026-01-02T08:00:00.000Z"));
        assert_eq!(updated["enabled"], json!(true));
    }

    #[test]
    fn invalid_cron_disables_instead_of_spinning() {
        let mut invalid = schedule("schedule-1", "2026-01-01T08:00:00Z");
        invalid["cron"] = json!("not a cron");
        assert_eq!(
            advance(
                &mut invalid,
                at("2026-01-01T09:00:00Z"),
                ChronoDuration::minutes(15)
            ),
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
            ChronoDuration::minutes(15),
            |id, _, claim, due| {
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
            run_due_with(&store, now, ChronoDuration::minutes(15), |_, _, _, _| {}),
            0
        );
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
        assert_eq!(schedule["revision"], json!(4));
        let run = store.get("schedule-runs", "run-1").expect("run");
        assert_eq!(run["status"], json!("failed"));
        assert_eq!(
            run["error"],
            json!("Nod restarted before this run finished.")
        );
    }
}
