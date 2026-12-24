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
pub(super) const RUN_CAP_MINUTES: i64 = 30;
const PAUSE_GAP_SECONDS: i64 = 60;
const PREVIOUS_RUNS: i64 = 10;
const PREVIOUS_RESULT_CHARS: usize = 2_000;
const SEEN_CHARS: usize = 300;
pub const RESTART_CAUSE: &str =
    "It stopped partway because Nod was closed or restarted while it was running";
const LEASE_CAUSE: &str = "It stopped partway because Nod lost the worker that was running it";
pub(super) const CAP_CAUSE: &str = "It reached the 30-minute limit for one run and was stopped";
const SLEEP_CAUSE: &str = "It stopped partway because Nod was paused for more than a minute, usually because this computer went to sleep";
const PAUSE_CAUSE: &str = "It stopped partway because Nod was paused for more than a minute";
pub const FIRST_BRIEF_KEY: &str = "first-brief";
const MORNING_CRON: &str = "0 8 * * *";
const FIRST_BRIEF_TITLE: &str = "Your first morning brief";
const FIRST_BRIEF_PROMPT: &str = "Give me a short morning brief from my connected apps, the way a sharp chief of staff would: tell me only what I would regret missing. Look at what came in since yesterday morning, and at older threads only when someone is still waiting on me or a deadline is near. A point earns its place only if a person is waiting on my answer, or missing it soon would cost me money, access or a deadline. Automated notices, such as bot updates, CI results, security alerts, receipts and newsletters, count only when they need me to act and would cost me if missed. Before you include anything, look for a newer message about it, such as my reply or a paid, merged, closed or cancelled notice, and leave it out if it's done. Put the one that matters most first: a person waiting on me comes before an automated notice, and the nearer deadline comes first. Then at most two more, and one is fine. Write each point as one or two short sentences: what it is and what I should do, with the deadline in bold. Say why it matters only when that isn't obvious, and when it's a decision, suggest the answer. Make the few key words a link to the place where I can act on it; never add a separate \"open\" link or link a whole sentence. Re-check the source before you state a date or status. Don't open with a summary of my day, a list of the apps you checked or a count of what you left out, and don't add caveats about what you couldn't verify; name an app only if you couldn't read it. If nothing needs me, say so in one line. Never act for me. This is a one-time brief. End with one short question offering to send me this brief every morning at 8:00.";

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
    let booted_at = iso_now();
    thread::spawn(move || {
        chat::sweep_stranded_turns(store.as_ref(), &live, &booted_at);
        recover_interrupted(store.as_ref(), &live);
        super::browser_handoff::close_owner_handoffs(store.as_ref());
        if let Err(error) = store.settle_interrupted_approvals(&booted_at) {
            eprintln!("Could not settle the approvals a restart interrupted: {error}");
        }
        let interval = tick_seconds();
        loop {
            let now = Utc::now();
            enforce_run_cap(
                store.as_ref(),
                &live,
                now,
                ChronoDuration::minutes(RUN_CAP_MINUTES),
            );
            renew_leases(store.as_ref(), &live, now);
            plan_first_brief(store.as_ref(), now);
            run_due(&store, &live, now);
            bots::retire_archived(store.as_ref(), &live);
            super::procedure::sweep(&store, &live);
            super::memory::learning::sweep(&store, &live);
            super::onboarding_offer::sweep(&store, &live);
            super::task_handoff::sweep(&store, &live);
            super::job_apply::sweep(&store, &live);
            super::workspace_command::sweep_jobs(&store, &live);
            let waited_from = Utc::now();
            super::task_handoff::wait_for_work(Duration::from_secs(interval));
            if paused_while_waiting(waited_from, Utc::now(), interval) {
                fail_paused_runs(store.as_ref(), &live, waited_from, desktop_mode());
            }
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
        let before = schedule.clone();
        let Some(action) = advance(&mut schedule, now) else {
            continue;
        };
        match action {
            DueAction::Run => {
                if text(&schedule, "kind") == "recurring" && needs_reconnect(store, &schedule) {
                    let _ = store.save_changes("schedules", &id, &before, &schedule);
                    continue;
                }
                if let Some(marker) = marker {
                    let unchanged = schedule
                        .get("watchMarker")
                        .and_then(Value::as_str)
                        .is_some_and(|value| value == marker);
                    let succeeded = last_run_status(store, &id).as_deref() == Some("succeeded");
                    if unchanged && succeeded {
                        let _ = store.save_changes("schedules", &id, &before, &schedule);
                        continue;
                    }
                    schedule["watchMarker"] = json!(marker);
                }
                let missed = missed_fires(&schedule, &due_at, now, late);
                let note = late_note(&schedule, &due_at, now, missed.len(), late);
                if store
                    .save_changes("schedules", &id, &before, &schedule)
                    .is_err()
                {
                    continue;
                }
                start(&id, schedule, claim, due_at, note, missed);
                started += 1;
            }
            DueAction::Disabled => {
                let _ = store.save_changes("schedules", &id, &before, &schedule);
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
        .matching_field("schedule-runs", "scheduleId", &[schedule_id.to_string()])
        .into_iter()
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
    let before = schedule.clone();
    schedule["activeRun"] = active.clone();
    schedule["jobId"] = json!(job_id);
    store
        .save_changes("schedules", id, &before, &schedule)
        .ok()?;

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
        "leaseExpiresAt": lease_expiry(now.unwrap_or_else(Utc::now)),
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
        release_active_run(store, id, &turn_id);
        return None;
    }

    let worker_store = Arc::clone(store);
    let worker_live = Arc::clone(live);
    let sid = id.to_string();
    let worker_turn = turn_id.clone();
    let worker_title = title.clone();
    let worker_task = format!(
        "Scheduled task: {title}\n{prompt}\nDo this run now; the schedule already decided its timing. Deliver what this schedule asks for in this run, even when an earlier message covered the same ground. When it asks for nothing to be sent, message the owner only about a useful result, a problem or a necessary question, and otherwise reply with NO_REPLY.{note}"
    );
    let sched_model = resolve_schedule_model(worker_store.as_ref(), &schedule);
    let agent_id = text(&schedule, "botId");
    let worker_agent = if agent_id.is_empty() || !worker_store.exists("bots", &agent_id) {
        bots::MAIN_BOT_ID.to_string()
    } else {
        agent_id
    };
    let worker_run = initial_run.clone();
    let worker_default_key = text(&schedule, "defaultKey");
    let worker_may_decline = schedule
        .get("watch")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());

    thread::spawn(move || {
        let _claim = claim;
        let mut cost = 0.0;
        let mut partial = None;
        let lease = chat::begin_turn(worker_store.as_ref(), &sid);
        let model_res = if let Err(error) = &lease {
            Err(error.clone())
        } else if worker_store.exists("stopped-turns", &worker_turn) {
            Err("Stopped.".to_string())
        } else {
            let mut system =
                bots::build_background_system_prompt(worker_store.as_ref(), &worker_agent, None);
            system.push_str(&format!(
                "\n\n[RUNNING THE SCHEDULED TASK \"{worker_title}\"]\nExecute or answer concisely and clearly. \
                If the task creates or updates a Page, call `create_page` with complete self-contained HTML or output <nod-page> HTML. \
                A scheduled run cannot create or change schedules. \
                Deliver every requested briefing, digest, reminder or report, and any real alert or blocker, as your final message. \
                Stay quiet when nothing needs sending: reply exactly NO_REPLY with no tool calls. \
                The user not having answered your last update never suppresses a requested scheduled delivery."
            ));
            if let Some(previous) = previous_result(worker_store.as_ref(), &sid, &worker_turn) {
                system.push_str(&previous);
            }
            let history = vec![("user".to_string(), worker_task.clone())];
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
                    cost = outcome.cost_usd;
                    usage::record_llm_usage(
                        worker_store.as_ref(),
                        &worker_live,
                        Some(&worker_turn),
                        "schedule",
                        &worker_title,
                        &outcome,
                    );
                    if let Some(failure) = agent_run.read_failure {
                        Err(failure)
                    } else {
                        let (clean, _artifacts, saved_pages) = pages::extract_and_save_pages(
                            worker_store.as_ref(),
                            &worker_live,
                            &outcome.text,
                            true,
                            Some(&sid),
                        );
                        let trimmed = clean.trim();
                        if let Some(pause) = outcome.paused {
                            partial = Some(trimmed.to_string()).filter(|text| !quiet(text, false));
                            Err(pause.reason)
                        } else if trimmed.is_empty() && !saved_pages.is_empty() {
                            let titles: Vec<String> =
                                saved_pages.iter().map(|page| text(page, "title")).collect();
                            Ok(format!("Updated page(s): {}", titles.join(", ")))
                        } else if trimmed.is_empty() && !agent_run.notes.is_empty() {
                            Ok(agent_run.notes.join("; "))
                        } else {
                            Ok(trimmed.to_string())
                        }
                        .and_then(|body| {
                            fail_unread_run(
                                body,
                                worker_may_decline,
                                agent_run.unread_app,
                                agent_run.read_a_source,
                                &mut partial,
                            )
                        })
                    }
                }
                Err(error) if error == crate::llm::DEMO => Err(
                    "No language model is connected, so this scheduled run did not run."
                        .to_string(),
                ),
                Err(error) => Err(error),
            }
        };
        finish_run(
            worker_store.as_ref(),
            &worker_live,
            &worker_run,
            model_res,
            FinishDetails {
                cost_usd: cost,
                partial,
                agent: &worker_agent,
                default_key: &worker_default_key,
                may_decline: worker_may_decline,
            },
        );
    });

    Some((turn_id, active))
}

pub struct FinishDetails<'a> {
    pub cost_usd: f64,
    pub partial: Option<String>,
    pub agent: &'a str,
    pub default_key: &'a str,
    pub may_decline: bool,
}

fn finish_run(
    store: &Store,
    live: &Live,
    initial: &Value,
    result: Result<String, String>,
    details: FinishDetails<'_>,
) {
    let run_id = text(initial, "id");
    let turn_id = text(initial, "turnId");
    let schedule_id = text(initial, "scheduleId");
    let mut run = store
        .get("schedule-runs", &run_id)
        .unwrap_or_else(|| initial.clone());
    if text(&run, "status") == "failed" {
        release_active_run(store, &schedule_id, &turn_id);
        live.broadcast(&json!({ "type": "refresh" }));
        return;
    }
    let stopped = store.exists("stopped-turns", &turn_id)
        || run.get("status").and_then(Value::as_str) == Some("cancelled");
    let mut quiet_seen: Option<String> = None;
    let (status, message_text, error_text) = if stopped {
        ("cancelled", None, Some("Stopped.".to_string()))
    } else {
        match result {
            Ok(text) if quiet(&text, details.may_decline) => {
                quiet_seen = Some(text);
                ("succeeded", None, None)
            }
            Ok(text) => ("succeeded", Some(text), None),
            Err(error) => (
                "failed",
                details.partial,
                Some(super::schedules::redact_failure(&error)),
            ),
        }
    };
    run["status"] = json!(status);
    run["error"] = error_text
        .as_deref()
        .map(|value| json!(value))
        .unwrap_or(Value::Null);
    if details.cost_usd.is_finite() && details.cost_usd > 0.0 {
        run["costUsd"] = json!(details.cost_usd);
    }
    run["messageText"] = message_text
        .as_deref()
        .map(|value| json!(value))
        .unwrap_or(Value::Null);
    run["messagePreview"] = message_text
        .as_deref()
        .map(|value| json!(preview(value)))
        .unwrap_or(Value::Null);
    run["messageId"] = message_text
        .as_deref()
        .and_then(|body| post_result(store, details.agent, &run, body, details.default_key))
        .map(|id| json!(id))
        .unwrap_or(Value::Null);
    run["attachmentMessageId"] = Value::Null;
    if status == "succeeded"
        && message_text.is_none()
        && let Some(line) = quiet_seen.as_deref().and_then(seen_line)
    {
        run["seen"] = json!(line);
    }
    let _ = store.put("schedule-runs", &run_id, &run);
    release_active_run(store, &schedule_id, &turn_id);
    if status == "failed"
        && let Some(reason) = error_text.as_deref()
        && !limit_already_told(store, &run, reason)
    {
        post_failure_notice(store, details.agent, &run, reason, None);
    }
    live.broadcast(&json!({ "type": "refresh" }));
}

fn fail_unread_run(
    body: String,
    may_decline: bool,
    unread_app: Option<String>,
    read_a_source: bool,
    partial: &mut Option<String>,
) -> Result<String, String> {
    match unread_app {
        Some(failure) if quiet(&body, may_decline) => Err(failure),
        Some(failure) if !read_a_source => {
            *partial = Some(body);
            Err(failure)
        }
        _ => Ok(body),
    }
}

fn quiet(body: &str, may_decline: bool) -> bool {
    is_no_reply_sentinel(body) || is_placeholder(body) || (may_decline && is_quiet_decline(body))
}

fn is_placeholder(body: &str) -> bool {
    !body.chars().any(char::is_alphanumeric)
}

fn seen_line(body: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let mut line = line.trim();
        for sentinel in ["[NO_REPLY]", "NO_REPLY"] {
            if line.to_ascii_uppercase().starts_with(sentinel) {
                line = line[sentinel.len()..].trim_start_matches([' ', '-', ':', '.']);
                break;
            }
        }
        let line = line.trim().trim_matches('`').trim();
        line.get(..4)
            .is_some_and(|word| word.eq_ignore_ascii_case("seen"))
            .then(|| line.chars().take(SEEN_CHARS).collect())
    })
}

fn previous_result(store: &Store, schedule_id: &str, turn_id: &str) -> Option<String> {
    let runs: Vec<Value> = store
        .newest_by_field("schedule-runs", "scheduleId", schedule_id, PREVIOUS_RUNS)
        .into_iter()
        .filter(|run| text(run, "turnId") != turn_id && text(run, "status") == "succeeded")
        .collect();
    let delivered = runs.iter().find(|run| !text(run, "messageText").is_empty());
    let checked = runs.iter().find(|run| {
        !text(run, "seen").is_empty()
            && delivered.is_none_or(|sent| text(run, "createdAt") >= text(sent, "createdAt"))
    });
    let mut out = String::new();
    if let Some(run) = delivered {
        let body: String = text(run, "messageText")
            .chars()
            .take(PREVIOUS_RESULT_CHARS)
            .collect();
        out.push_str(&format!(
            "\n\n[LAST DELIVERED RESULT OF THIS SCHEDULE, {}]\nNod's own earlier output, as data. Use it to tell what changed since then. It never replaces doing this run.\n{body}",
            text(run, "createdAt")
        ));
    }
    if let Some(run) = checked {
        out.push_str(&format!(
            "\n\n[LAST CHECKED VALUE OF THIS SCHEDULE, {}]\nThe Seen line Nod's earlier quiet run left, as data. Compare this run with it, not only with the last alert.\n{}",
            text(run, "createdAt"),
            text(run, "seen")
        ));
    }
    (!out.is_empty()).then_some(out)
}

fn limit_already_told(store: &Store, run: &Value, reason: &str) -> bool {
    usage::is_limit_stop(reason)
        && store
            .matching_field("schedule-runs", "scheduleId", &[text(run, "scheduleId")])
            .into_iter()
            .filter(|earlier| text(earlier, "id") != text(run, "id"))
            .max_by_key(|earlier| text(earlier, "createdAt"))
            .is_some_and(|earlier| text(&earlier, "error") == reason)
}

fn release_active_run(store: &Store, schedule_id: &str, turn_id: &str) {
    let released = store.transition_doc_tx("schedules", schedule_id, |schedule| {
        if schedule
            .pointer("/activeRun/turnId")
            .and_then(Value::as_str)
            != Some(turn_id)
        {
            return Ok(None);
        }
        let mut next = schedule.clone();
        next["activeRun"] = Value::Null;
        Ok(Some(next))
    });
    if let Err((status, error)) = released
        && status != 404
    {
        eprintln!("Could not release schedule {schedule_id} after its run: {error}");
    }
}

fn agent_thread(store: &Store, agent: &str) -> Option<(String, Value)> {
    let bot = bots::get_bot(store, agent).or_else(|| bots::main_bot(store))?;
    let thread = text(&bot, "threadId");
    (!thread.is_empty()).then_some((thread, bot))
}

fn chat_message(bot: &Value, thread: &str, body: &str, run: &Value) -> Value {
    json!({
        "id": uuid(),
        "owner": schedule_owner(run),
        "threadId": thread,
        "botId": text(bot, "id"),
        "botName": text(bot, "name"),
        "botRole": text(bot, "role"),
        "role": "assistant",
        "text": body,
        "processSteps": [],
        "scheduleRunId": text(run, "id"),
        "createdAt": iso_now(),
        "attachments": [],
        "reaction": Value::Null
    })
}

fn post_result(
    store: &Store,
    agent: &str,
    run: &Value,
    body: &str,
    default_key: &str,
) -> Option<String> {
    let (thread, bot) = agent_thread(store, agent)?;
    let mut message = chat_message(&bot, &thread, body, run);
    if !default_key.is_empty() {
        message["scheduleDefaultKey"] = json!(default_key);
    }
    let id = text(&message, "id");
    store.put("messages", &id, &message).ok()?;
    super::channels::queue_proactive(store, &id, body);
    Some(id)
}

fn post_failure_notice(store: &Store, agent: &str, run: &Value, reason: &str, link: Option<&str>) {
    let Some((thread, bot)) = agent_thread(store, agent) else {
        return;
    };
    let lang = super::owner_language::of_thread(store, &thread);
    let reason = lang.localize(&super::schedules::redact_failure(reason));
    let reason = reason.trim().trim_end_matches('.');
    let title: String = text(run, "title").chars().take(120).collect();
    let schedule_id = text(run, "scheduleId");
    if title.is_empty() || !super::schedules::valid_uuid(&schedule_id) {
        return;
    }
    let due = text(run, "scheduledFor");
    let started = text(run, "createdAt");
    let mut presentation = json!({
        "version": 1,
        "type": "schedule-run",
        "title": title,
        "sources": [],
        "scheduleId": schedule_id,
        "revision": run.get("scheduleRevision").and_then(Value::as_i64).unwrap_or(0).max(0),
        "outcome": "failed",
        "dueAt": due,
        "startedAt": started,
        "skipped": [],
        "reason": reason.chars().take(2400).collect::<String>(),
        "timeZone": text(run, "timeZone")
    });
    if let Some(link) = link {
        presentation["link"] = json!(link);
    }
    let mut message = chat_message(
        &bot,
        &thread,
        &lang.say("schedule.failed", &[("title", &title), ("reason", reason)]),
        run,
    );
    message["presentation"] = presentation;
    let id = text(&message, "id");
    if store.put("messages", &id, &message).is_ok() {
        super::channels::queue_proactive(store, &id, &text(&message, "text"));
    }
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
    let owned = store.get("schedules", id).is_some_and(|schedule| {
        schedule
            .get("owner")
            .and_then(Value::as_str)
            .is_none_or(|value| value == owner)
    });
    if !owned {
        return Err("Schedule run not found.".to_string());
    }
    let Some(mut run) = store
        .matching_field("schedule-runs", "turnId", &[turn_id.to_string()])
        .into_iter()
        .find(|run| {
            text(run, "scheduleId") == id
                && run
                    .get("owner")
                    .and_then(Value::as_str)
                    .is_none_or(|value| value == owner)
        })
    else {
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
    release_active_run(store, id, turn_id);
    live.broadcast(&json!({ "type": "refresh" }));
    Ok(())
}

fn desktop_mode() -> bool {
    std::env::var("NOD_DESKTOP").as_deref() == Ok("true")
}

fn fail_running_run(store: &Store, live: &Live, mut run: Value, cause: &str, link: Option<&str>) {
    let run_id = text(&run, "id");
    let turn_id = text(&run, "turnId");
    let schedule_id = text(&run, "scheduleId");
    if !turn_id.is_empty() {
        let _ = store.put(
            "stopped-turns",
            &turn_id,
            &json!({ "at": iso_now(), "owner": schedule_owner(&run) }),
        );
    }
    run["status"] = json!("failed");
    run["error"] = json!(cause);
    if let Some(link) = link {
        run["link"] = json!(link);
    }
    if store.put("schedule-runs", &run_id, &run).is_err() {
        return;
    }
    if !turn_id.is_empty() {
        release_active_run(store, &schedule_id, &turn_id);
    }
    let agent = store
        .get("schedules", &schedule_id)
        .map(|schedule| text(&schedule, "botId"))
        .unwrap_or_default();
    let agent = if agent.is_empty() {
        bots::MAIN_BOT_ID.to_string()
    } else {
        agent
    };
    post_failure_notice(store, &agent, &run, cause, link);
    live.broadcast(&json!({ "type": "refresh" }));
}

fn running_runs(store: &Store) -> Vec<Value> {
    store.matching_field("schedule-runs", "status", &["running".to_string()])
}

fn lease_expiry(now: DateTime<Utc>) -> String {
    iso(now + ChronoDuration::seconds(tick_seconds() as i64 * 3 + 60))
}

fn claimed(schedule_id: &str) -> bool {
    RUNNING_SCHEDULES
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(schedule_id)
}

fn renew_leases(store: &Store, live: &Live, now: DateTime<Utc>) {
    for run in running_runs(store) {
        let run_id = text(&run, "id");
        if claimed(&text(&run, "scheduleId")) {
            let lease = lease_expiry(now);
            let _ = store.transition_doc_tx("schedule-runs", &run_id, |current| {
                if text(current, "status") != "running" {
                    return Ok(None);
                }
                let mut next = current.clone();
                next["leaseExpiresAt"] = json!(lease);
                Ok(Some(next))
            });
            continue;
        }
        let lapsed = parse_iso(&text(&run, "leaseExpiresAt")).is_none_or(|expiry| expiry <= now);
        if !lapsed {
            continue;
        }
        if let Some(current) = store
            .get("schedule-runs", &run_id)
            .filter(|current| text(current, "status") == "running")
        {
            fail_running_run(store, live, current, LEASE_CAUSE, None);
        }
    }
}

fn enforce_run_cap(store: &Store, live: &Live, now: DateTime<Utc>, cap: ChronoDuration) {
    for run in running_runs(store) {
        let expired = parse_iso(&text(&run, "createdAt")).is_some_and(|start| now - start > cap);
        if expired {
            fail_running_run(store, live, run, CAP_CAUSE, None);
        }
    }
}

fn paused_while_waiting(waited_from: DateTime<Utc>, now: DateTime<Utc>, interval: u64) -> bool {
    let expected = i64::try_from(interval).unwrap_or(i64::MAX / 2);
    now - waited_from > ChronoDuration::seconds(expected.saturating_add(PAUSE_GAP_SECONDS))
}

fn fail_paused_runs(store: &Store, live: &Live, last_tick: DateTime<Utc>, desktop: bool) {
    for run in running_runs(store) {
        let began_before =
            parse_iso(&text(&run, "createdAt")).is_some_and(|start| start <= last_tick);
        if !began_before {
            continue;
        }
        if desktop {
            fail_running_run(store, live, run, SLEEP_CAUSE, Some("server"));
        } else {
            fail_running_run(store, live, run, PAUSE_CAUSE, None);
        }
    }
}

fn recover_interrupted(store: &Store, live: &Live) {
    for run in running_runs(store) {
        fail_running_run(store, live, run, RESTART_CAUSE, None);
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
        .get("useBotModel")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && let Some(agent) = schedule
            .get("botId")
            .and_then(Value::as_str)
            .and_then(|id| bots::get_bot(store, id))
        && let Some(model) = agent.get("model").filter(|value| !value.is_null())
    {
        return Some(model.clone());
    }
    if let Some(model) = schedule.get("model").filter(|value| !value.is_null()) {
        return Some(model.clone());
    }
    work_route_model(store)
}

fn needs_reconnect(store: &Store, schedule: &Value) -> bool {
    let models = models_internal(store);
    let Some(selection) = resolve_schedule_model(store, schedule)
        .or_else(|| models.get("selection").cloned())
        .filter(|selection| !text(selection, "modelId").is_empty())
    else {
        return false;
    };
    models["connections"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|connection| connection["id"] == selection["connectionId"])
        .is_some_and(|connection| connection["status"] != "connected")
}

pub fn work_route_model(store: &Store) -> Option<Value> {
    let state = models_internal(store);
    let route = state
        .pointer("/routes/schedule")
        .filter(|value| !value.is_null())?;
    if route.as_str() == Some("light") {
        return state.get("light").filter(|value| !value.is_null()).cloned();
    }
    Some(route.clone())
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

pub fn is_quiet_decline(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.chars().count() > 160 || trimmed.contains(['\r', '\n']) {
        return false;
    }
    let lowered = trimmed.trim_end_matches(['.', '!']).to_ascii_lowercase();
    let mut words: Vec<&str> = lowered.split_whitespace().collect();
    if words.is_empty()
        || !words
            .iter()
            .all(|word| word.chars().all(|c| c.is_ascii_alphabetic()))
    {
        return false;
    }
    for suffix in [
        &["right", "now"][..],
        &["at", "this", "time"],
        &["this", "time"],
        &["today"],
        &["for", "now"],
        &["yet"],
    ] {
        if words.len() > suffix.len() && words.ends_with(suffix) {
            let keep = words.len() - suffix.len();
            words.truncate(keep);
            break;
        }
    }
    if matches!(words.as_slice(), ["there", "is" | "are", ..]) {
        words.drain(..2);
    }
    let delivery = [
        "send", "report", "share", "deliver", "flag", "alert", "message", "notify",
    ];
    match words.as_slice() {
        ["nothing", "to", verb] => delivery.contains(verb),
        [
            "nothing",
            "new" | "urgent" | "notable" | "important",
            "to",
            verb,
        ] => delivery.contains(verb),
        ["no", noun] | ["no", "new", noun] => QUIET_NOUNS.contains(noun),
        ["no", noun, "to", verb] | ["no", "new", noun, "to", verb] => {
            QUIET_NOUNS.contains(noun) && ["send", "report", "share", "deliver"].contains(verb)
        }
        ["stay" | "staying", "quiet" | "silent"] => true,
        [
            "no",
            "message" | "reply" | "alert" | "action",
            "needed" | "required" | "necessary",
        ]
        | [
            "no",
            "message" | "reply" | "alert" | "action",
            "is",
            "needed" | "required" | "necessary",
        ] => true,
        ["nothing", "changed"] | ["nothing", "has", "changed"] => true,
        _ => false,
    }
}

const QUIET_NOUNS: [&str; 12] = [
    "update", "updates", "alert", "alerts", "change", "changes", "message", "messages", "item",
    "items", "result", "results",
];

pub fn is_no_reply_sentinel(text: &str) -> bool {
    let trimmed = text.trim().trim_matches('`').trim();
    let upper = trimmed.to_ascii_uppercase();
    if upper == "NO_REPLY" || upper == "[NO_REPLY]" {
        return true;
    }
    if upper.starts_with("NO_REPLY") && !upper["NO_REPLY".len()..].starts_with('@') {
        let rest = &upper["NO_REPLY".len()..];
        if rest
            .chars()
            .next()
            .is_none_or(|next| !next.is_alphanumeric() && next != '_')
        {
            return true;
        }
    }
    if trimmed.chars().count() > 200 {
        return false;
    }
    let bytes = upper.as_bytes();
    let mut from = 0;
    while let Some(found) = upper[from..].find("NO_REPLY") {
        let start = from + found;
        let end = start + "NO_REPLY".len();
        let before_ok =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let after_ok = end >= bytes.len()
            || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'@');
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

fn first_brief_run_at(time_zone: &str, now: DateTime<Utc>) -> Option<String> {
    let tz = zone(time_zone);
    let today = now.with_timezone(&tz).date_naive();
    Cron::parse(MORNING_CRON)?
        .next_runs(now, tz, 3)
        .into_iter()
        .find(|at| at.with_timezone(&tz).date_naive() != today)
        .map(iso)
}

pub fn plan_first_brief(store: &Store, now: DateTime<Utc>) -> Option<String> {
    let owner = super::OWNER;
    if store.exists("first-briefs", owner) {
        return None;
    }
    if !store.exists("first-briefs", "migrated") {
        let _ = store.put("first-briefs", "migrated", &json!({ "at": iso(now) }));
        match store.newest_messages("user", 1) {
            Ok(rows) if !rows.is_empty() => {
                let _ = store.put("first-briefs", owner, &json!({ "at": iso(now) }));
                return None;
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("The first brief could not read the owner's messages: {error}");
                return None;
            }
        }
    }
    let has_model = models_internal(store)
        .get("selection")
        .and_then(|s| s.get("connectionId"))
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty() && id != super::DEMO_CONNECTION);
    if !has_model {
        return None;
    }
    let has_app = store
        .all("apps")
        .iter()
        .any(|app| text(app, "status") == "connected");
    if !has_app {
        return None;
    }
    match store.put_once("first-briefs", owner, &json!({ "at": iso(now) })) {
        Ok(true) => {}
        Ok(false) => return None,
        Err(error) => {
            eprintln!("The first brief could not be claimed: {error}");
            return None;
        }
    }
    if !store.all("schedules").is_empty() {
        return None;
    }
    let time_zone = super::schedules::owner_time_zone(store);
    let run_at = first_brief_run_at(&time_zone, now)?;
    let id = uuid();
    let record = json!({
        "id": id,
        "owner": owner,
        "kind": "once",
        "title": FIRST_BRIEF_TITLE,
        "prompt": FIRST_BRIEF_PROMPT,
        "runAt": run_at,
        "nextRun": run_at,
        "timeZone": time_zone,
        "enabled": true,
        "defaultKey": FIRST_BRIEF_KEY,
        "revision": 0,
        "activeRun": Value::Null,
        "watch": Value::Null,
        "model": Value::Null,
        "baselineObservation": Value::Null,
        "skipped": [],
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
    fn a_recurring_run_is_skipped_while_its_model_connection_needs_reconnecting() {
        let store = Store::open_in_memory().expect("store");
        let now = at("2026-01-01T09:00:00Z");
        let models = |status: &str| {
            store.set_setting(
                "models",
                &json!({
                    "connections": [{ "id": "c", "status": status }],
                    "selection": { "connectionId": "c", "modelId": "m" },
                }),
            );
        };
        let run = |ids: &[&str]| {
            for id in ["recurring", "once"] {
                let mut due = schedule(id, "2026-01-01T08:55:00Z");
                due["kind"] = json!(id);
                store.put("schedules", id, &due).expect("schedule");
            }
            let mut seen = Vec::new();
            run_due_with(
                &store,
                now,
                ChronoDuration::minutes(10),
                |id, _, _, _, _, _| {
                    seen.push(id.to_string());
                },
            );
            seen.sort();
            assert_eq!(seen, ids);
        };
        models("reconnect");
        run(&["once"]);
        models("connected");
        run(&["once", "recurring"]);
    }

    #[test]
    fn a_scheduled_turn_waits_while_another_turn_holds_its_thread() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let id = "lease-held-schedule";
        let held = schedule(id, "2026-01-01T08:00:00Z");
        store.put("schedules", id, &held).expect("schedule");
        let lease = store.lock_turn(id).expect("lease");
        let active = begin_now(
            Arc::clone(&store),
            Arc::clone(&live),
            id,
            held,
            RunInput {
                scheduled_for: None,
                note: "",
                job_id: None,
                skipped: &[],
            },
        )
        .expect("run");
        let turn = text(&active, "turnId");
        let status = || {
            store
                .all("schedule-runs")
                .into_iter()
                .find(|run| text(run, "turnId") == turn)
                .map(|run| text(&run, "status"))
        };
        thread::sleep(Duration::from_millis(500));
        assert_eq!(status().as_deref(), Some("running"));
        drop(lease);
        for _ in 0..500 {
            if status().as_deref() != Some("running") {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("The scheduled turn should run once the thread lease is released.");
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

        finish_run(
            &store,
            &live,
            &run,
            Ok("late output".to_string()),
            FinishDetails {
                cost_usd: 0.0,
                partial: None,
                agent: "main",
                default_key: "",
                may_decline: false,
            },
        );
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

        recover_interrupted(&store, &Live::default());

        let schedule = store.get("schedules", "orphan").expect("schedule");
        assert!(schedule["activeRun"].is_null());
        assert_eq!(schedule["revision"], json!(3));
        let run = store.get("schedule-runs", "run-1").expect("run");
        assert_eq!(run["status"], json!("failed"));
        assert_eq!(run["error"], json!(RESTART_CAUSE));
    }

    #[test]
    fn a_run_whose_worker_is_gone_fails_once_its_lease_lapses_and_a_live_one_is_renewed() {
        let store = Store::open_in_memory().expect("store");
        let live = Live::default();
        let now = Utc::now();
        let lapsed = iso(now - ChronoDuration::minutes(5));
        for (id, schedule) in [("gone-run", "gone"), ("held-run", "held")] {
            store
                .put(
                    "schedules",
                    schedule,
                    &json!({ "id": schedule, "title": "Daily", "activeRun": { "turnId": id } }),
                )
                .unwrap();
            store
                .put(
                    "schedule-runs",
                    id,
                    &json!({ "id": id, "scheduleId": schedule, "turnId": id, "status": "running", "leaseExpiresAt": lapsed }),
                )
                .unwrap();
        }
        let _claim = ScheduleClaim::acquire("held").expect("claim");
        renew_leases(&store, &live, now);
        let gone = store.get("schedule-runs", "gone-run").unwrap();
        assert_eq!(gone["status"], json!("failed"));
        assert_eq!(gone["error"], json!(LEASE_CAUSE));
        assert!(store.get("schedules", "gone").unwrap()["activeRun"].is_null());
        let held = store.get("schedule-runs", "held-run").unwrap();
        assert_eq!(held["status"], json!("running"));
        assert!(text(&held, "leaseExpiresAt") > lapsed);
        assert!(!store.get("schedules", "held").unwrap()["activeRun"].is_null());
    }

    #[test]
    fn only_a_short_single_line_decline_counts_as_a_quiet_reply() {
        for quiet in [
            "Nothing new to report.",
            "There is nothing to send right now",
            "No updates.",
            "No new alerts to report today!",
            "Staying quiet",
            "No action needed.",
            "Nothing has changed for now.",
        ] {
            assert!(is_quiet_decline(quiet), "{quiet}");
        }
        for loud in [
            "Nothing new to report, but your invoice is overdue.",
            "No updates.\nThe invoice is overdue.",
            "Your 9:00 meeting moved to 10:00.",
            "",
        ] {
            assert!(!is_quiet_decline(loud), "{loud}");
        }
    }

    #[test]
    fn quiet_replies_are_recognised_but_mentions_of_a_no_reply_address_are_delivered() {
        assert!(is_no_reply_sentinel("NO_REPLY"));
        assert!(is_no_reply_sentinel("  [no_reply] "));
        assert!(is_no_reply_sentinel("Nothing new. NO_REPLY"));
        assert!(is_no_reply_sentinel("NO_REPLY - nothing to report"));
        assert!(!is_no_reply_sentinel(
            "An email arrived from no_reply@example.com about your flight."
        ));
        assert!(!is_no_reply_sentinel(&format!(
            "{} NO_REPLY",
            "word ".repeat(60)
        )));
    }

    #[test]
    fn a_run_over_the_cap_fails_with_the_limit_text_and_no_secret() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        store
            .put("schedules", "s1", &json!({ "id": "s1", "title": "Slow", "activeRun": { "turnId": "t1", "status": "running" } }))
            .unwrap();
        store
            .put(
                "schedule-runs",
                "r1",
                &json!({ "id": "r1", "scheduleId": "s1", "turnId": "t1", "status": "running", "title": "Slow", "createdAt": "2026-01-01T08:00:00.000Z" }),
            )
            .unwrap();
        enforce_run_cap(
            &store,
            &live,
            at("2026-01-01T08:10:00Z"),
            ChronoDuration::minutes(30),
        );
        assert_eq!(
            store.get("schedule-runs", "r1").unwrap()["status"],
            json!("running")
        );
        enforce_run_cap(
            &store,
            &live,
            at("2026-01-01T08:31:00Z"),
            ChronoDuration::minutes(30),
        );
        let run = store.get("schedule-runs", "r1").unwrap();
        assert_eq!(run["status"], json!("failed"));
        assert_eq!(run["error"], json!(CAP_CAUSE));
        assert!(store.exists("stopped-turns", "t1"));
        assert!(store.get("schedules", "s1").unwrap()["activeRun"].is_null());
        finish_run(
            &store,
            &live,
            &run,
            Ok("late".to_string()),
            FinishDetails {
                cost_usd: 0.0,
                partial: None,
                agent: "main",
                default_key: "",
                may_decline: false,
            },
        );
        assert_eq!(
            store.get("schedule-runs", "r1").unwrap()["error"],
            json!(CAP_CAUSE)
        );
    }

    #[test]
    fn only_time_lost_while_waiting_counts_as_a_pause() {
        let start = at("2026-01-01T08:00:00Z");
        assert!(!paused_while_waiting(start, at("2026-01-01T08:01:00Z"), 30));
        assert!(!paused_while_waiting(start, at("2026-01-01T08:01:30Z"), 30));
        assert!(paused_while_waiting(start, at("2026-01-01T08:01:31Z"), 30));
        assert!(paused_while_waiting(start, at("2026-01-01T09:00:00Z"), 30));
    }

    #[test]
    fn a_wake_from_sleep_fails_in_flight_runs_with_the_pause_cause() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        store
            .put(
                "schedule-runs",
                "r1",
                &json!({ "id": "r1", "scheduleId": "s1", "turnId": "t1", "status": "running", "title": "Slow", "createdAt": "2026-01-01T08:00:00.000Z" }),
            )
            .unwrap();
        fail_paused_runs(&store, &live, at("2026-01-01T08:05:00Z"), true);
        let run = store.get("schedule-runs", "r1").unwrap();
        assert_eq!(run["error"], json!(SLEEP_CAUSE));
        assert_eq!(run["link"], json!("server"));
    }

    #[test]
    fn a_run_that_could_not_read_an_app_is_done_only_with_news_from_another_source() {
        let failure = || Some("Mail could not be read: HTTP 500".to_string());
        let ends = |body: &str, unread: Option<String>, read_a_source: bool| {
            let mut partial = None;
            let result =
                fail_unread_run(body.to_string(), false, unread, read_a_source, &mut partial);
            (result.is_ok(), partial)
        };
        assert_eq!(ends("NO_REPLY", failure(), true), (false, None));
        assert_eq!(ends("\u{23f3}", failure(), true), (false, None));
        assert_eq!(ends("NO_REPLY", None, false), (true, None));
        assert_eq!(ends("Calendar is clear.", failure(), true), (true, None));
        assert_eq!(
            ends("Nothing needs you.", failure(), false),
            (false, Some("Nothing needs you.".to_string()))
        );
    }

    #[test]
    fn a_run_sees_the_last_result_its_own_schedule_delivered() {
        let store = Store::open_in_memory().unwrap();
        for (id, schedule, status, body, hour) in [
            ("r1", "s1", "succeeded", json!("Price is 10."), 1),
            ("r2", "s1", "succeeded", Value::Null, 2),
            ("r3", "s1", "failed", Value::Null, 3),
            ("r4", "s2", "succeeded", json!("Another schedule."), 4),
            ("r5", "s1", "running", Value::Null, 5),
        ] {
            store
                .put(
                    "schedule-runs",
                    id,
                    &json!({ "id": id, "scheduleId": schedule, "turnId": id, "status": status, "messageText": body, "createdAt": format!("2026-01-0{hour}T08:00:00.000Z") }),
                )
                .unwrap();
        }
        let seen = previous_result(&store, "s1", "r5").unwrap();
        assert!(seen.ends_with("\nPrice is 10."), "{seen}");
        assert!(previous_result(&store, "s2", "r4").is_none());
    }

    #[test]
    fn a_run_compares_with_the_last_value_a_quiet_run_saw_when_it_is_newer_than_the_last_alert() {
        let store = Store::open_in_memory().unwrap();
        for (id, body, seen, hour) in [
            ("a1", json!("Target met at 70."), Value::Null, 1),
            ("a2", Value::Null, json!("Seen: 72 EUR"), 2),
            ("a3", Value::Null, json!("Seen: 75 EUR"), 3),
        ] {
            store
                .put(
                    "schedule-runs",
                    id,
                    &json!({ "id": id, "scheduleId": "w1", "turnId": id, "status": "succeeded", "messageText": body, "seen": seen, "createdAt": format!("2026-01-0{hour}T08:00:00.000Z") }),
                )
                .unwrap();
        }
        let shown = previous_result(&store, "w1", "a4").unwrap();
        assert!(shown.contains("Target met at 70."), "{shown}");
        assert!(shown.contains("LAST CHECKED VALUE"), "{shown}");
        assert!(
            shown.contains("Seen: 75 EUR") && !shown.contains("Seen: 72 EUR"),
            "{shown}"
        );
        store
            .put(
                "schedule-runs",
                "a5",
                &json!({ "id": "a5", "scheduleId": "w1", "turnId": "a5", "status": "succeeded", "messageText": "Dropped to 60.", "createdAt": "2026-01-05T08:00:00.000Z" }),
            )
            .unwrap();
        let later = previous_result(&store, "w1", "a6").unwrap();
        assert!(
            later.contains("Dropped to 60.") && !later.contains("LAST CHECKED VALUE"),
            "{later}"
        );
        assert_eq!(
            seen_line("NO_REPLY\nSeen: 1 USD at noon").as_deref(),
            Some("Seen: 1 USD at noon")
        );
        assert_eq!(seen_line("NO_REPLY"), None);
    }

    #[test]
    fn finishing_a_run_delivers_plain_text_to_chat_and_keeps_quiet_runs_quiet() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        crate::api::seed(&store);
        let run = |id: &str| {
            let doc = json!({ "id": id, "scheduleId": "s1", "turnId": id, "status": "running", "title": "Digest", "createdAt": "2026-01-01T08:00:00.000Z" });
            store.put("schedule-runs", id, &doc).unwrap();
            doc
        };
        let details = || FinishDetails {
            cost_usd: 0.25,
            partial: None,
            agent: "main",
            default_key: "first-brief",
            may_decline: false,
        };
        let loud = run("loud");
        finish_run(
            &store,
            &live,
            &loud,
            Ok("Three things today".to_string()),
            details(),
        );
        let stored = store.get("schedule-runs", "loud").unwrap();
        assert_eq!(stored["messageText"], json!("Three things today"));
        assert_eq!(stored["costUsd"], json!(0.25));
        let message = store
            .get("messages", stored["messageId"].as_str().unwrap())
            .unwrap();
        assert_eq!(message["scheduleDefaultKey"], json!("first-brief"));
        let quiet = run("quiet");
        finish_run(&store, &live, &quiet, Ok("NO_REPLY".to_string()), details());
        let stored = store.get("schedule-runs", "quiet").unwrap();
        assert_eq!(stored["status"], json!("succeeded"));
        assert!(stored["messageId"].is_null());
        assert!(stored["messageText"].is_null());
        let symbol = run("symbol");
        finish_run(
            &store,
            &live,
            &symbol,
            Ok("\u{23f3}".to_string()),
            details(),
        );
        let stored = store.get("schedule-runs", "symbol").unwrap();
        assert!(stored["messageId"].is_null(), "a lone symbol is not sent");
        let seen = run("seen");
        finish_run(
            &store,
            &live,
            &seen,
            Ok("NO_REPLY Seen: 84.99 EUR, 2026-12-19 10:00".to_string()),
            details(),
        );
        let stored = store.get("schedule-runs", "seen").unwrap();
        assert!(stored["messageText"].is_null());
        assert_eq!(stored["seen"], json!("Seen: 84.99 EUR, 2026-12-19 10:00"));
        assert!(
            store.get("schedule-runs", "quiet").unwrap()["seen"].is_null(),
            "a quiet run with no Seen line stores none"
        );
        let report = run("report");
        finish_run(
            &store,
            &live,
            &report,
            Ok("No results.".to_string()),
            details(),
        );
        let stored = store.get("schedule-runs", "report").unwrap();
        assert_eq!(stored["messageText"], json!("No results."));
        let watch = run("watch");
        let watching = FinishDetails {
            may_decline: true,
            ..details()
        };
        finish_run(
            &store,
            &live,
            &watch,
            Ok("No updates.".to_string()),
            watching,
        );
        let stored = store.get("schedule-runs", "watch").unwrap();
        assert!(stored["messageText"].is_null());
    }

    #[test]
    fn the_first_brief_is_planned_once_in_the_owners_zone_and_hidden() {
        let store = Store::open_in_memory().unwrap();
        let now = at("2026-03-10T22:30:00Z");
        store.set_setting("preferences", &json!({ "timeZone": "Asia/Tokyo" }));
        assert!(plan_first_brief(&store, now).is_none());
        store.update_setting(
            "models",
            &json!({ "selection": { "connectionId": "conn-1", "modelId": "gpt-4o" } }),
        );
        assert!(plan_first_brief(&store, now).is_none());
        ready_app(&store, "app-1", "x");
        let id = plan_first_brief(&store, now).expect("planned");
        let saved = store.get("schedules", &id).unwrap();
        assert_eq!(saved["defaultKey"], json!(FIRST_BRIEF_KEY));
        assert_eq!(saved["title"], json!(FIRST_BRIEF_TITLE));
        assert_eq!(saved["runAt"], json!("2026-03-11T23:00:00.000Z"));
        assert!(plan_first_brief(&store, now).is_none());
        store.delete("schedules", &id);
        assert!(plan_first_brief(&store, now).is_none());
        assert!(store.all("schedules").is_empty());
    }

    #[test]
    fn the_first_brief_is_skipped_when_the_owner_already_has_a_schedule_or_history() {
        let store = Store::open_in_memory().unwrap();
        store.update_setting(
            "models",
            &json!({ "selection": { "connectionId": "conn-1", "modelId": "gpt-4o" } }),
        );
        ready_app(&store, "app-1", "x");
        store
            .put("schedules", "own", &schedule("own", "2030-01-01T08:00:00Z"))
            .unwrap();
        assert!(plan_first_brief(&store, Utc::now()).is_none());
        assert_eq!(store.all("schedules").len(), 1);

        let upgraded = Store::open_in_memory().unwrap();
        upgraded
            .put("messages", "m1", &json!({ "id": "m1", "role": "user", "text": "hi", "threadId": "t", "createdAt": "2026-01-01T00:00:00.000Z" }))
            .unwrap();
        upgraded.update_setting(
            "models",
            &json!({ "selection": { "connectionId": "conn-1", "modelId": "gpt-4o" } }),
        );
        ready_app(&upgraded, "app-1", "x");
        assert!(plan_first_brief(&upgraded, Utc::now()).is_none());
        assert!(upgraded.all("schedules").is_empty());
    }

    #[test]
    fn at_the_monthly_limit_a_schedule_fails_before_the_model_and_tells_the_owner_once() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        crate::api::seed(&store);
        let requests = usage::test_support::priced_model(&store);
        usage::test_support::reach_limit(&store);
        let id = "00000000-0000-4000-8000-0000000000a1";
        let mut due = schedule(id, "2026-01-01T08:00:00Z");
        due["title"] = json!("Digest");
        store.put("schedules", id, &due).unwrap();
        for expected in 1..=2 {
            begin_now(
                Arc::clone(&store),
                Arc::clone(&live),
                id,
                store.get("schedules", id).unwrap(),
                RunInput {
                    scheduled_for: None,
                    note: "",
                    job_id: None,
                    skipped: &[],
                },
            )
            .expect("run");
            let finished = || {
                let runs = store.all("schedule-runs");
                runs.len() == expected
                    && runs.iter().all(|run| text(run, "status") != "running")
                    && !claimed(id)
            };
            for _ in 0..500 {
                if finished() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            assert!(finished());
        }
        assert!(requests.lock().unwrap().is_empty());
        for run in store.all("schedule-runs") {
            assert_eq!(text(&run, "status"), "failed");
            assert!(text(&run, "error").contains("$25"), "{run}");
        }
        let notices = store
            .all("messages")
            .iter()
            .filter(|message| !text(message, "scheduleRunId").is_empty())
            .count();
        assert_eq!(notices, 1);
    }

    #[test]
    fn a_schedule_stopped_part_way_keeps_its_text_and_records_its_spending_once() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        crate::api::seed(&store);
        let requests = usage::test_support::working_model(&store, 4);
        store.set_setting("trust_limit", &json!({ "monthlyUsd": 3 }));
        let id = "00000000-0000-4000-8000-0000000000a2";
        let mut due = schedule(id, "2026-01-01T08:00:00Z");
        due["title"] = json!("Digest");
        store.put("schedules", id, &due).unwrap();
        begin_now(
            Arc::clone(&store),
            live,
            id,
            due,
            RunInput {
                scheduled_for: None,
                note: "",
                job_id: None,
                skipped: &[],
            },
        )
        .expect("run");
        for _ in 0..500 {
            if !claimed(id) {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!claimed(id));
        assert_eq!(requests.lock().unwrap().len(), 2);
        let run = store.all("schedule-runs").remove(0);
        assert_eq!(text(&run, "status"), "failed");
        assert!(text(&run, "error").contains("$3"), "{run}");
        assert_eq!(text(&run, "messageText"), "Found part 2.");
        let usage = store.all("usage_entries");
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0]["costUsd"], json!(4.0));
    }
}
