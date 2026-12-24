use super::{Ctx, Reply, text};
use crate::db::Store;
use crate::llm::{CompletionOutcome, Pause, StreamEvent};
use crate::server::Live;
use crate::util::{days_in_month, iso, iso_now, now, parse_iso, uuid, zone};
use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
const USAGE: &str = "usage_entries";
const TURNS: &str = "turns";
const MESSAGES: &str = "messages";
const SCHEDULES: &str = "schedules";
const TASKS: &str = "tasks";
const RUNS: &str = "schedule-runs";
const VAULT_ACTIVITY: &str = "vault_activity";
const COMMAND_COLLECTIONS: [&str; 2] = ["workspace_commands", "trust_commands"];
const LIMIT_SETTING: &str = "trust_limit";
const PAGE_SIZE: usize = 30;
const STEP_PAGE: usize = 200;
const WORK_DAYS: i64 = 30;
const EXPORT_ENTRIES: usize = 5_000;
const EXPORT_ROWS: usize = 20_000;
const DEFAULT_TASK_USD: f64 = 5.0;
const DEFAULT_PREPARATION_USD: f64 = 5.0;
const FIELD_ALIASES: [(&str, &str); 27] = [
    ("turnId", "turn_id"),
    ("threadId", "thread_id"),
    ("sessionId", "session_id"),
    ("createdAt", "created_at"),
    ("finishedAt", "finished_at"),
    ("startedAt", "started_at"),
    ("sourceId", "source_id"),
    ("scheduleId", "schedule_id"),
    ("taskId", "task_id"),
    ("parentTurnId", "parent_turn_id"),
    ("parentRunId", "parent_run_id"),
    ("owner", "owner_id"),
    ("costUsd", "cost_usd"),
    ("estimateUsd", "estimate_usd"),
    ("inputTokens", "input_tokens"),
    ("outputTokens", "output_tokens"),
    ("cacheReadTokens", "cache_read_tokens"),
    ("cacheWriteTokens", "cache_write_tokens"),
    ("cacheWrite1hTokens", "cache_write_1h_tokens"),
    ("pricingSignature", "pricing_signature"),
    ("messageId", "message_id"),
    ("hiddenAt", "hidden_at"),
    ("processSteps", "process_steps"),
    ("activityKey", "activity_key"),
    ("exitCode", "exit_code"),
    ("itemId", "item_id"),
    ("itemKind", "item_kind"),
];

fn normalize(mut value: Value) -> Value {
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    for (camel, snake) in FIELD_ALIASES {
        if object.contains_key(camel) {
            continue;
        }
        if let Some(found) = object.get(snake).cloned() {
            object.insert(camel.to_string(), found);
        }
    }
    value
}

pub fn record_check(store: &Store, live: &Live, outcome: &CompletionOutcome, error: Option<&str>) {
    record_usage(
        store,
        live,
        &ModelCall::new("model_check", "Check a model"),
        outcome,
        error,
    );
}

pub fn record_llm_usage(
    store: &Store,
    live: &Live,
    turn_id: Option<&str>,
    source: &str,
    title: &str,
    outcome: &CompletionOutcome,
) {
    let call = ModelCall {
        turn_id,
        ..ModelCall::new(source, title)
    };
    record_usage(store, live, &call, outcome, None);
}

pub fn record_unfinished_usage(
    store: &Store,
    live: &Live,
    turn_id: &str,
    source: &str,
    title: &str,
    outcome: &CompletionOutcome,
    error: &str,
) {
    let call = ModelCall {
        turn_id: Some(turn_id),
        ..ModelCall::new(source, title)
    };
    record_usage(store, live, &call, outcome, Some(error));
}

#[derive(Clone, Copy)]
pub struct ModelCall<'a> {
    pub turn_id: Option<&'a str>,
    pub source: &'a str,
    pub title: &'a str,
    pub channel: &'a str,
    pub light: bool,
}

impl<'a> ModelCall<'a> {
    pub fn new(source: &'a str, title: &'a str) -> Self {
        Self {
            turn_id: None,
            source,
            title,
            channel: "desktop",
            light: false,
        }
    }

    pub fn light(self) -> Self {
        Self {
            light: true,
            ..self
        }
    }
}

fn light_model(store: &Store) -> Option<Value> {
    let state = super::models_state(store);
    let light = state
        .get("light")
        .filter(|light| !light.is_null() && !crate::opencode::chosen(&state, light))?;
    let connection = text(light, "connectionId");
    state
        .get("connections")
        .and_then(Value::as_array)?
        .iter()
        .any(|item| text(item, "id") == connection && text(item, "status") == "connected")
        .then(|| light.clone())
}

pub(crate) fn has_separate_light_model(store: &Store) -> bool {
    let Some(light) = light_model(store) else {
        return false;
    };
    let state = super::models_state(store);
    text(&light, "connectionId") != text(&state["selection"], "connectionId")
}

pub fn recorded_call(
    store: &Store,
    live: &Live,
    call: &ModelCall<'_>,
    system: &str,
    input: &str,
) -> Result<String, String> {
    recorded_call_until(store, live, call, system, input, &|| false, &|| {})
}

fn recorded_call_until(
    store: &Store,
    live: &Live,
    call: &ModelCall<'_>,
    system: &str,
    input: &str,
    stopped: &dyn Fn() -> bool,
    waiting: &dyn Fn(),
) -> Result<String, String> {
    let light = call.light.then(|| light_model(store)).flatten();
    let history = [("user".to_string(), input.to_string())];
    let blind = super::pictures::history_for_blind_chain(store, light.as_ref(), None, &history);
    let history = blind.as_deref().unwrap_or(&history);
    let outcome = crate::llm::complete_with_selection_until(
        store,
        light.as_ref(),
        None,
        Some(system),
        history,
        stopped,
        |event| match event {
            StreamEvent::Unfinished { outcome, error } => {
                record_usage(store, live, call, outcome, Some(error));
            }
            StreamEvent::Waiting { .. } => waiting(),
            _ => {}
        },
    )
    .map_err(|error| {
        if error == crate::opencode::NOT_HERE {
            super::owner_language::of_owner(store).say("opencode.not_here", &[])
        } else {
            error
        }
    })?;
    record_usage(store, live, call, &outcome, None);
    Ok(outcome.text)
}

pub fn background_call(
    store: &Store,
    live: &Live,
    call: &ModelCall<'_>,
    system: &str,
    input: &str,
) -> Result<String, String> {
    background_call_until(store, live, call, system, input, &|| false, &|| {})
}

pub fn background_call_until(
    store: &Store,
    live: &Live,
    call: &ModelCall<'_>,
    system: &str,
    input: &str,
    stopped: &dyn Fn() -> bool,
    waiting: &dyn Fn(),
) -> Result<String, String> {
    stop_at_limit(store)?;
    let ask = || recorded_call_until(store, live, call, system, input, stopped, waiting);
    if call.turn_id.is_some() {
        return ask();
    }
    crate::rate_gate::background(ask)
}

fn record_usage(
    store: &Store,
    live: &Live,
    call: &ModelCall<'_>,
    outcome: &CompletionOutcome,
    error: Option<&str>,
) {
    if write_usage(store, call, outcome, error) {
        live.notify("usage");
    }
}

pub fn write_usage(
    store: &Store,
    call: &ModelCall<'_>,
    outcome: &CompletionOutcome,
    error: Option<&str>,
) -> bool {
    let ModelCall {
        turn_id,
        source,
        title,
        channel,
        ..
    } = *call;
    let CompletionOutcome {
        provider,
        model_id,
        input_tokens,
        output_tokens,
        cost_usd,
        usage: note,
        ..
    } = outcome;
    let (input_tokens, output_tokens, cost_usd) = (*input_tokens, *output_tokens, *cost_usd);
    if outcome.paused.is_some() && input_tokens + output_tokens == 0 {
        return false;
    }
    let (cost, estimate) = charge(outcome);
    let id = uuid();
    let at = iso_now();
    let clean_title: String = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            "Chat message".to_string()
        } else {
            trimmed.chars().take(72).collect()
        }
    };
    let mut doc = serde_json::Map::new();
    doc.insert("id".to_string(), json!(id));
    doc.insert("at".to_string(), json!(at));
    doc.insert("title".to_string(), json!(clean_title));
    doc.insert("source".to_string(), json!(source));
    doc.insert("channel".to_string(), json!(channel));
    doc.insert("provider".to_string(), json!(provider));
    doc.insert("model".to_string(), json!(model_id));
    doc.insert(
        "billing".to_string(),
        json!(if cost_usd > 0.0 || note.pricing == "unpriced" {
            "api"
        } else {
            "plan"
        }),
    );
    doc.insert(
        "status".to_string(),
        json!(if error.is_some() {
            "failed"
        } else {
            "succeeded"
        }),
    );
    doc.insert("category".to_string(), json!("agent"));
    doc.insert("operation".to_string(), json!("request"));
    doc.insert("inputTokens".to_string(), json!(input_tokens));
    doc.insert("outputTokens".to_string(), json!(output_tokens));
    doc.insert("costUsd".to_string(), json!(cost));
    if note.cache_read > 0 {
        doc.insert("cacheReadTokens".to_string(), json!(note.cache_read));
    }
    if note.cache_write > 0 {
        doc.insert("cacheWriteTokens".to_string(), json!(note.cache_write));
    }
    if !note.pricing.is_empty() {
        doc.insert("pricing".to_string(), json!(note.pricing));
    }
    if !outcome.rounds.is_empty() {
        let rounds: Vec<Value> = outcome
            .rounds
            .iter()
            .take(MOST_ROUNDS)
            .map(round_row)
            .collect();
        doc.insert("rounds".to_string(), Value::Array(rounds));
    }
    if estimate > 0.0 {
        doc.insert("estimateUsd".to_string(), json!(estimate));
    }
    doc.insert(
        "error".to_string(),
        error.map(|value| json!(value)).unwrap_or(Value::Null),
    );
    if let Some(turn_id) = turn_id {
        doc.insert("turnId".to_string(), json!(turn_id));
        let (thread_id, schedule_id) = turn_origin(store, turn_id);
        if let Some(thread_id) = thread_id {
            doc.insert("threadId".to_string(), json!(thread_id));
        }
        if let Some(schedule_id) = schedule_id {
            doc.insert("scheduleId".to_string(), json!(schedule_id));
        }
    }
    let doc = Value::Object(doc);
    let _ = store.put(USAGE, &id, &doc);
    true
}

const MOST_ROUNDS: usize = 60;

fn round_row(round: &crate::prices::RoundUsage) -> Value {
    json!({
        "input": round.input,
        "cached": round.cache_read,
        "output": round.output,
        "bytes": round.bytes,
        "headersMs": round.headers_ms,
        "firstMs": round.first_ms,
        "modelMs": round.model_ms,
        "toolMs": round.tool_ms,
        "calls": round.calls
    })
}

fn charge(outcome: &CompletionOutcome) -> (Option<f64>, f64) {
    let cost = outcome.cost_usd;
    if cost.is_nan() && outcome.usage.pricing != "unpriced" {
        let estimate = crate::llm::estimate_cost_usd(
            &outcome.provider,
            &outcome.model_id,
            outcome.input_tokens,
            outcome.output_tokens,
        );
        return (None, estimate);
    }
    (
        Some(cost).filter(|cost| cost.is_finite() && *cost >= 0.0),
        0.0,
    )
}

fn turn_origin(store: &Store, turn_id: &str) -> (Option<String>, Option<String>) {
    if let Some(turn) = store.get(TURNS, turn_id) {
        return (
            non_empty(text(&turn, "threadId")),
            non_empty(text(&turn, "scheduleId")),
        );
    }
    let schedule = store
        .matching_field(RUNS, "turnId", &[turn_id.to_string()])
        .first()
        .and_then(|run| non_empty(text(run, "scheduleId")));
    (schedule.clone(), schedule)
}

const LIMIT_STOP: &str = "You reached your monthly spending limit of ";

pub fn is_limit_stop(error: &str) -> bool {
    error.starts_with(LIMIT_STOP)
}

pub fn stop_at_limit(store: &Store) -> Result<(), String> {
    stop_past_limit(store, 0.0)
}

pub fn run_pause(store: &Store, task: Option<&str>, run: &CompletionOutcome) -> Option<Pause> {
    let (cost, estimate) = charge(run);
    let cost = cost.unwrap_or(0.0);
    if let Err(reason) = stop_past_limit(store, cost) {
        return Some(Pause {
            reason,
            check_in: false,
        });
    }
    let checked = store
        .try_matching_field(TURNS, "taskId", &[task?.to_string()])
        .and_then(|turns| task_check_in(store, &turns, cost, estimate));
    match checked {
        Ok(check_in) => check_in.map(|reason| Pause {
            reason,
            check_in: true,
        }),
        Err(error) => Some(Pause {
            reason: format!(
                "The task's spending could not be read, so the model was not called: {error}"
            ),
            check_in: false,
        }),
    }
}

fn stop_past_limit(store: &Store, unrecorded: f64) -> Result<(), String> {
    match reached_limit(store, unrecorded) {
        Ok(None) => Ok(()),
        Ok(Some(monthly)) => Err(format!(
            "{LIMIT_STOP}{}. Raise or remove it in [Usage](/usage), then try again.",
            dollars(monthly)
        )),
        Err(error) => Err(format!(
            "The monthly spending limit could not be read, so the model was not called: {error}"
        )),
    }
}

pub fn chat_limit_note(store: &Store) -> Result<Option<String>, String> {
    Ok(reached_limit(store, 0.0)?.map(|monthly| {
        format!(
            "\n\n[MONTHLY SPENDING LIMIT REACHED]\nThe owner's monthly spending limit of {} is reached, so you have no tools and can do no work in this reply. Do not claim or promise any work, and output no <nod-page> or schedule directive. Reply briefly: say that the limit is reached and that the owner can raise or remove it in Settings > Usage in the Nod app, then send the request again. You cannot change the limit.",
            dollars(monthly)
        )
    }))
}

pub fn task_check_in(
    store: &Store,
    turns: &[Value],
    unrecorded: f64,
    unrecorded_plan: f64,
) -> Result<Option<String>, String> {
    let limit = match store
        .try_setting(LIMIT_SETTING)?
        .as_ref()
        .and_then(|setting| setting.get("taskUsd"))
    {
        Some(Value::Null) => return Ok(None),
        Some(value) => value.as_f64().unwrap_or(DEFAULT_TASK_USD),
        None => DEFAULT_TASK_USD,
    };
    let Some(since) = turns
        .iter()
        .filter(|turn| !flag_of(turn, "planned"))
        .map(|turn| text(turn, "createdAt"))
        .max()
    else {
        return Ok(None);
    };
    let ids: Vec<String> = turns
        .iter()
        .filter(|turn| text(turn, "createdAt") >= since)
        .map(|turn| text(turn, "id"))
        .collect();
    let usage = store.try_matching_field(USAGE, "turnId", &ids)?;
    let recorded: f64 = usage.iter().map(billed_cost).sum();
    let spent = recorded + unrecorded + unrecorded_plan;
    if spent < limit {
        return Ok(None);
    }
    let recorded: f64 = usage.iter().filter(|doc| is_plan(doc)).map(estimate).sum();
    let plan = recorded + unrecorded_plan;
    let lang = super::owner_language::of_owner(store);
    let plan = if plan > 0.0 {
        lang.say("task.check_in_plan", &[("plan", &dollars(plan))])
    } else {
        String::new()
    };
    Ok(Some(lang.say(
        "task.check_in",
        &[
            ("spent", &dollars(spent)),
            ("plan", &plan),
            ("limit", &dollars(limit)),
        ],
    )))
}

fn dollars(usd: f64) -> String {
    if usd.fract() == 0.0 {
        format!("${usd:.0}")
    } else {
        format!("${usd:.2}")
    }
}

pub fn monthly_limit_reached(store: &Store) -> Result<bool, String> {
    Ok(reached_limit(store, 0.0)?.is_some())
}

fn reached_limit(store: &Store, unrecorded: f64) -> Result<Option<f64>, String> {
    let Some(monthly) = store
        .try_setting(LIMIT_SETTING)?
        .filter(Value::is_object)
        .and_then(|value| number_of(&value, "monthlyUsd"))
    else {
        return Ok(None);
    };
    let start = month_start(store);
    let day = (start - chrono::Duration::days(2))
        .format("%Y-%m-%d")
        .to_string();
    let spent: f64 = store
        .on_or_after_day(USAGE, &["at", "createdAt", "startedAt"], &day)?
        .iter()
        .filter(|doc| time_of(doc).is_some_and(|at| at >= start))
        .map(spent_cost)
        .sum();
    Ok((spent + unrecorded >= monthly).then_some(monthly))
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;
    match (method, path) {
        ("GET", "/api/trust") => Some(trust(ctx)),
        ("GET", "/api/trust/entries") => Some(trust_entries(ctx)),
        ("GET", "/api/trust/limit") => Some(trust_limit_get(ctx)),
        ("PUT", "/api/trust/limit") => Some(trust_limit_put(ctx)),
        ("GET", "/api/trust/export") => Some(trust_export(ctx)),
        ("GET", "/api/usage/work") => Some(work_usage(ctx)),
        _ => {
            if let Some(id) = path
                .strip_prefix("/api/trust/entries/")
                .and_then(|s| s.strip_suffix("/steps"))
                && method == "GET"
            {
                return Some(entry_steps(ctx, id));
            }
            if let Some(id) = path.strip_prefix("/api/trust/commands/")
                && method == "GET"
                && !id.is_empty()
                && !id.contains('/')
            {
                return Some(command_detail(ctx, id));
            }
            None
        }
    }
}
#[derive(Clone)]
struct Cursor {
    at: DateTime<Utc>,
    id: String,
}

struct Entry {
    id: String,
    at: DateTime<Utc>,
    value: Value,
}

struct Data {
    turns: Vec<Value>,
    messages_by_turn: HashMap<String, Vec<Value>>,
    usage: Vec<Value>,
    usage_by_turn: HashMap<String, Vec<Value>>,
    schedules: Vec<Value>,
    tasks: Vec<Value>,
    commands: Vec<Value>,
    runs_by_turn: HashMap<String, Value>,
    turn_index: HashMap<String, usize>,
    foreign_turns: BTreeSet<String>,
}

impl Data {
    fn load(store: &Store, owner: &str) -> Self {
        let mut turns = Vec::new();
        let mut turn_index = HashMap::new();
        let mut foreign_turns = BTreeSet::new();
        for turn in store.all(TURNS) {
            let turn = normalize(turn);
            let turn_owner = text(&turn, "owner");
            let id = text(&turn, "id");
            if id.is_empty() {
                continue;
            }
            if !turn_owner.is_empty() && turn_owner != owner {
                foreign_turns.insert(id);
                continue;
            }
            turn_index.insert(id.clone(), turns.len());
            turns.push(turn);
        }
        let mut messages_by_turn: HashMap<String, Vec<Value>> = HashMap::new();
        for message in store.all(MESSAGES) {
            let message = normalize(message);
            let message_owner = text(&message, "owner");
            if !message_owner.is_empty() && message_owner != owner {
                continue;
            }
            let turn_id = text(&message, "turnId");
            if turn_id.is_empty() || !turn_index.contains_key(&turn_id) {
                continue;
            }
            messages_by_turn.entry(turn_id).or_default().push(message);
        }
        let mut usage = Vec::new();
        let mut usage_by_turn: HashMap<String, Vec<Value>> = HashMap::new();
        for doc in store.all(USAGE) {
            let doc = normalize(doc);
            let usage_owner = text(&doc, "owner");
            if !usage_owner.is_empty() && usage_owner != owner {
                continue;
            }
            let turn_id = text(&doc, "turnId");
            if !turn_id.is_empty() && turn_index.contains_key(&turn_id) {
                usage_by_turn.entry(turn_id).or_default().push(doc.clone());
            }
            usage.push(doc);
        }
        let schedules: Vec<Value> = store
            .all(SCHEDULES)
            .into_iter()
            .map(normalize)
            .filter(|row| owner_ok(row, owner))
            .collect();
        let tasks: Vec<Value> = store
            .all(TASKS)
            .into_iter()
            .map(normalize)
            .filter(|row| owner_ok(row, owner))
            .collect();
        let commands = command_docs(store, owner);
        let runs_by_turn: HashMap<String, Value> = store
            .all(RUNS)
            .into_iter()
            .map(normalize)
            .filter_map(|run| {
                let turn_id = text(&run, "turnId");
                if turn_id.is_empty() {
                    None
                } else {
                    Some((turn_id, run))
                }
            })
            .collect();
        Self {
            turns,
            messages_by_turn,
            usage,
            usage_by_turn,
            schedules,
            tasks,
            commands,
            runs_by_turn,
            turn_index,
            foreign_turns,
        }
    }

    fn turn(&self, id: &str) -> Option<&Value> {
        self.turn_index
            .get(id)
            .and_then(|index| self.turns.get(*index))
    }

    fn schedule(&self, id: &str) -> Option<&Value> {
        self.schedules.iter().find(|row| text(row, "id") == id)
    }

    fn task(&self, id: &str) -> Option<&Value> {
        self.tasks.iter().find(|row| text(row, "id") == id)
    }

    fn entry_rows(
        &self,
        before: Option<&Cursor>,
        session: Option<&str>,
        start: Option<DateTime<Utc>>,
        end: Option<DateTime<Utc>>,
        limit: usize,
    ) -> (Vec<Entry>, Vec<Cursor>) {
        let mut rows = Vec::new();
        for turn in &self.turns {
            let id = text(turn, "id");
            let usage = self
                .usage_by_turn
                .get(&id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let messages = self
                .messages_by_turn
                .get(&id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let actions = actions_of(turn);
            let has_reply = messages
                .iter()
                .any(|message| text(message, "role") == "assistant");
            if usage.is_empty() && !has_reply && actions.is_empty() {
                continue;
            }
            let Some(at) = turn_time(turn, messages) else {
                continue;
            };
            let thread = text(turn, "threadId");
            let session_id = non_empty(text(turn, "sessionId")).unwrap_or_else(|| thread.clone());
            if !session_ok(session, &session_id, &thread) {
                continue;
            }
            if !range_ok(at, start, end) || !older_than(at, &id, before) {
                continue;
            }
            rows.push(self.turn_entry(turn, usage, messages, actions, at));
        }
        let mut groups: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
        for doc in &self.usage {
            let turn_id = text(doc, "turnId");
            if !turn_id.is_empty()
                && (self.turn_index.contains_key(&turn_id) || self.foreign_turns.contains(&turn_id))
            {
                continue;
            }
            let key = if turn_id.is_empty() {
                text(doc, "id")
            } else {
                turn_id
            };
            if key.is_empty() {
                continue;
            }
            groups.entry(key).or_default().push(doc);
        }
        for (id, usage) in groups {
            let Some(at) = self
                .runs_by_turn
                .get(&id)
                .and_then(|run| parse_iso(&text(run, "createdAt")))
                .or_else(|| usage.iter().filter_map(|doc| time_of(doc)).min())
            else {
                continue;
            };
            let thread = usage
                .iter()
                .find_map(|doc| non_empty(text(doc, "threadId")))
                .unwrap_or_default();
            let session_id = usage
                .iter()
                .find_map(|doc| non_empty(text(doc, "sessionId")))
                .or_else(|| non_empty(thread.clone()))
                .unwrap_or_default();
            if !session_ok(session, &session_id, &thread) {
                continue;
            }
            if !range_ok(at, start, end) || !older_than(at, &id, before) {
                continue;
            }
            rows.push(self.usage_entry(&id, &usage, at));
        }
        rows.sort_by(|left, right| right.at.cmp(&left.at).then_with(|| right.id.cmp(&left.id)));
        rows.truncate(limit);
        let cursors = rows
            .iter()
            .map(|entry| Cursor {
                at: entry.at,
                id: entry.id.clone(),
            })
            .collect();
        (rows, cursors)
    }

    fn turn_entry(
        &self,
        turn: &Value,
        usage: &[Value],
        messages: &[Value],
        actions: &[Value],
        at: DateTime<Utc>,
    ) -> Entry {
        let id = text(turn, "id");
        let user = latest_message(messages, "user");
        let assistant = latest_message(messages, "assistant");
        let message_id = assistant
            .map(|message| text(message, "id"))
            .filter(|value| !value.is_empty())
            .or_else(|| {
                user.map(|message| text(message, "id"))
                    .filter(|value| !value.is_empty())
            });
        let request_text = user
            .map(|message| text(message, "text"))
            .or_else(|| assistant.map(|message| text(message, "text")))
            .unwrap_or_default();
        let (source, title) = describe(self, turn, &id, &request_text);
        let status = text(turn, "status");
        let error = if status == "failed" {
            non_empty(text(turn, "error"))
        } else {
            None
        };
        let channel = channel_of(turn, usage);
        let (cost, plan, unpriced, models) = usage_summary(usage);
        let action_views = action_views(actions);
        let mut value = serde_json::Map::new();
        value.insert("id".to_string(), json!(id));
        value.insert(
            "messageId".to_string(),
            message_id.map(|value| json!(value)).unwrap_or(Value::Null),
        );
        value.insert("at".to_string(), json!(iso(at)));
        value.insert("title".to_string(), json!(title));
        value.insert("source".to_string(), json!(source));
        value.insert("channel".to_string(), json!(channel));
        value.insert(
            "error".to_string(),
            error.map(|value| json!(value)).unwrap_or(Value::Null),
        );
        value.insert(
            "costUsd".to_string(),
            if cost > 0.0 { json!(cost) } else { Value::Null },
        );
        value.insert("models".to_string(), Value::Array(models));
        value.insert("actions".to_string(), Value::Array(action_views));
        for (key, pricing) in pricing_field(cost, plan, unpriced) {
            value.insert(key, pricing);
        }
        Entry {
            id: id.clone(),
            at,
            value: Value::Object(value),
        }
    }

    fn usage_entry(&self, id: &str, usage: &[&Value], at: DateTime<Utc>) -> Entry {
        let first = usage.first().copied().unwrap_or(&Value::Null);
        let schedule_id = usage
            .iter()
            .find_map(|doc| non_empty(text(doc, "scheduleId")))
            .unwrap_or_default();
        let schedule = self.schedule(&schedule_id);
        let source_raw = text(first, "source");
        let (source, fallback) = if source_raw == "schedule" || !schedule_id.is_empty() {
            ("schedule", "Scheduled task")
        } else if source_raw == "task" {
            ("task", "Task work")
        } else if source_raw == "user" || source_raw == "chat" || source_raw.is_empty() {
            ("chat", "Your message")
        } else {
            ("event", "Woke for an email or app event")
        };
        let title = schedule
            .map(|row| first_line(&text(row, "title")))
            .filter(|value| !value.is_empty())
            .or_else(|| non_empty(first_line(&text(first, "title"))))
            .unwrap_or_else(|| fallback.to_string());
        let docs: Vec<Value> = usage.iter().map(|doc| (*doc).clone()).collect();
        let (cost, plan, unpriced, models) = usage_summary(&docs);
        let error = usage.iter().find_map(|doc| non_empty(text(doc, "error")));
        let mut value = serde_json::Map::new();
        value.insert("id".to_string(), json!(id));
        value.insert("messageId".to_string(), Value::Null);
        value.insert("at".to_string(), json!(iso(at)));
        value.insert("title".to_string(), json!(title));
        value.insert("source".to_string(), json!(source));
        value.insert("channel".to_string(), json!(channel_of(first, &docs)));
        value.insert(
            "error".to_string(),
            error.map(|value| json!(value)).unwrap_or(Value::Null),
        );
        value.insert(
            "costUsd".to_string(),
            if cost > 0.0 { json!(cost) } else { Value::Null },
        );
        value.insert("models".to_string(), Value::Array(models));
        value.insert("actions".to_string(), json!([]));
        for (key, pricing) in pricing_field(cost, plan, unpriced) {
            value.insert(key, pricing);
        }
        Entry {
            id: id.to_string(),
            at,
            value: Value::Object(value),
        }
    }

    fn steps(&self, id: &str, with_output: bool) -> Vec<Value> {
        let mut collected: Vec<(DateTime<Utc>, String, usize, Value)> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut sequence = 0;
        let mut push = |at: DateTime<Utc>, step_id: String, value: Value| {
            sequence += 1;
            collected.push((at, step_id, sequence, value));
        };
        let mut usage_docs: Vec<&Value> = Vec::new();
        for doc in &self.usage {
            let turn_id = text(doc, "turnId");
            if self.foreign_turns.contains(&turn_id) {
                continue;
            }
            if turn_id == id || (turn_id.is_empty() && text(doc, "id") == id) {
                usage_docs.push(doc);
            }
        }
        for doc in usage_docs {
            let doc_id = text(doc, "id");
            if !seen.insert(doc_id.clone()) {
                continue;
            }
            let Some(at) = time_of(doc) else {
                continue;
            };
            push(at, doc_id, model_step(doc));
        }
        let mut messages: Vec<&Value> = self
            .messages_by_turn
            .get(id)
            .map(|rows| rows.iter().collect())
            .unwrap_or_default();
        messages.sort_by(|left, right| {
            text(left, "createdAt")
                .cmp(&text(right, "createdAt"))
                .then_with(|| text(left, "id").cmp(&text(right, "id")))
        });
        for message in &messages {
            let role = text(message, "role");
            if role != "assistant" {
                continue;
            }
            let message_id = text(message, "id");
            let message_at = time_of(message);
            if let Some(at) = message_at
                && !text(message, "text").is_empty()
            {
                push(at, format!("{message_id}:reply"), reply_step(message));
            }
            let Some(steps) = message.get("processSteps").and_then(Value::as_array) else {
                continue;
            };
            for (index, step) in steps.iter().enumerate() {
                let Some(value) = process_step(step, message) else {
                    continue;
                };
                let step_at = step
                    .get("at")
                    .and_then(Value::as_str)
                    .and_then(parse_iso)
                    .or(message_at);
                let Some(at) = step_at else {
                    continue;
                };
                let step_id = non_empty(text(step, "id"))
                    .unwrap_or_else(|| format!("{message_id}:step-{index}"));
                push(at, step_id, value);
            }
        }
        if let Some(turn) = self.turn(id) {
            let turn_at = parse_iso(&text(turn, "createdAt")).unwrap_or_else(now);
            for (index, action) in actions_of(turn).iter().enumerate() {
                let action_at = action
                    .get("at")
                    .and_then(Value::as_str)
                    .and_then(parse_iso)
                    .unwrap_or(turn_at);
                let recorded = recorded_action(
                    action
                        .get("action")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    action.get("target").and_then(Value::as_str),
                );
                let because = action
                    .get("because")
                    .cloned()
                    .filter(|value| !value.is_null())
                    .or_else(|| {
                        action.get("basis").and_then(|basis| {
                            reason_of(basis, flag_of(action, "said"), flag_of(action, "whole"))
                        })
                    });
                let helper = flag_of(action, "helper") || has_parent(action);
                let mut value = json!({
                    "at": iso(action_at),
                    "kind": "action",
                    "title": recorded.0
                });
                if let Some(target) = recorded.1 {
                    value["detail"] = json!(target);
                }
                if let Some(because) = because {
                    value["because"] = because;
                }
                if helper {
                    value["helper"] = json!(true);
                }
                push(action_at, format!("{id}:action-{index}"), value);
            }
        }
        for command in self.commands.iter().filter(|row| text(row, "turnId") == id) {
            let Some(view) = command_view(command, with_output) else {
                continue;
            };
            let Some(at) = time_of(command) else {
                continue;
            };
            let command_id = text(command, "id");
            let failed = text(command, "state") == "failed"
                || command
                    .get("exitCode")
                    .and_then(Value::as_i64)
                    .or_else(|| command.pointer("/result/exitCode").and_then(Value::as_i64))
                    .is_some_and(|code| code != 0);
            let mut value = json!({
                "at": iso(at),
                "kind": "tool",
                "title": "Workspace command"
            });
            value["command"] = view;
            if failed {
                value["failed"] = json!(true);
            }
            if command
                .get("helper")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                value["helper"] = json!(true);
            }
            push(at, command_id, value);
        }
        collected.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.2.cmp(&right.2))
        });
        collected
            .into_iter()
            .map(|(_, _, _, value)| value)
            .collect()
    }
}

fn trust(ctx: &Ctx) -> Reply {
    let data = Data::load(ctx.store, ctx.owner);
    let current = now();
    let time_zone = preference_zone(ctx.store);
    let tz = zone(&time_zone);
    let local = current.with_timezone(&tz);
    let month_date = NaiveDate::from_ymd_opt(local.year(), local.month(), 1)
        .unwrap_or_else(|| local.date_naive());
    let month_start = local_midnight(tz, month_date);
    let days = days_in_month(month_date.year(), month_date.month());
    let today = local.day();
    let elapsed =
        ((current - month_start).num_seconds() as f64 / 86_400.0).clamp(0.0, f64::from(days));
    let week_cutoff = current - Duration::days(7);
    let mut daily = vec![0.0; today as usize];
    let mut week_things = 0_u64;
    let mut week_actions = 0_u64;
    let mut week_spent = 0.0_f64;
    let mut week_plan = 0.0_f64;
    let mut month_plan = 0.0_f64;
    let mut unpriced = false;
    let mut plan_usage = false;
    let mut background = 0.0_f64;
    let mut outside: BTreeMap<&'static str, f64> = BTreeMap::new();
    for message in data.messages_by_turn.values().flatten() {
        let Some(at) = time_of(message) else {
            continue;
        };
        if at < week_cutoff {
            continue;
        }
        week_things += message
            .get("processSteps")
            .and_then(Value::as_array)
            .map_or(0, |steps| steps.len() as u64);
    }
    for turn in &data.turns {
        let Some(at) = parse_iso(&text(turn, "createdAt")) else {
            continue;
        };
        if at >= week_cutoff {
            week_actions += actions_of(turn).len() as u64;
        }
    }
    for doc in &data.usage {
        let turn_id = text(doc, "turnId");
        if !turn_id.is_empty() && data.foreign_turns.contains(&turn_id) {
            continue;
        }
        let Some(at) = time_of(doc) else {
            continue;
        };
        let cost = spent_cost(doc);
        if at >= week_cutoff {
            week_spent += cost;
            if is_plan(doc) {
                week_plan += estimate(doc);
            }
            if turn_id.is_empty() || data.turn(&turn_id).is_none() {
                week_things += 1;
            }
        }
        if at < month_start {
            continue;
        }
        if is_plan(doc) {
            month_plan += estimate(doc);
            plan_usage = true;
        }
        if is_unpriced(doc) {
            unpriced = true;
        }
        let day = at.with_timezone(&tz).day();
        if day >= 1 && day <= today {
            daily[day as usize - 1] += cost;
        }
        if cost <= 0.0 {
            continue;
        }
        let schedule_id = text(doc, "scheduleId");
        if turn_id.is_empty() {
            if !schedule_id.is_empty() {
                background += cost;
            } else {
                let kind = outside_kind(doc);
                *outside.entry(kind).or_insert(0.0) += cost;
            }
            continue;
        }
        let Some(turn) = data.turn(&turn_id) else {
            continue;
        };
        let thread = text(turn, "threadId");
        let session_id = non_empty(text(turn, "sessionId")).unwrap_or_else(|| thread.clone());
        let source = text(turn, "source");
        if session_id != thread && source != "user" && source != "task" {
            background += cost;
        }
    }
    let month_spent: f64 = daily.iter().sum();
    let forecast = if month_spent > 0.0 {
        month_spent / elapsed.max(1.0) * f64::from(days)
    } else {
        0.0
    };
    let (entries, cursors) = data.entry_rows(None, None, None, None, PAGE_SIZE + 1);
    let page: Vec<Value> = entries
        .iter()
        .take(PAGE_SIZE)
        .map(|entry| entry.value.clone())
        .collect();
    let next = if entries.len() > PAGE_SIZE {
        cursors
            .get(PAGE_SIZE - 1)
            .map(|cursor| json!({ "at": iso(cursor.at), "id": cursor.id }))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let limits = limits_view(ctx.store, month_cost(&data, month_start));
    let outside: Vec<Value> = outside
        .into_iter()
        .map(|(kind, cost)| json!({ "kind": kind, "costUsd": cost }))
        .collect();
    let mut month = serde_json::Map::new();
    month.insert("start".to_string(), json!(iso(month_start)));
    month.insert("days".to_string(), json!(days));
    month.insert("elapsedDays".to_string(), json!(elapsed));
    month.insert("spentUsd".to_string(), json!(month_spent));
    month.insert("forecastUsd".to_string(), json!(forecast));
    month.insert("planUsd".to_string(), json!(month_plan));
    month.insert("daily".to_string(), json!(daily));
    month.insert("unpriced".to_string(), json!(unpriced));
    month.insert("planUsage".to_string(), json!(plan_usage));
    month.insert("backgroundUsd".to_string(), json!(background));
    month.insert("outside".to_string(), Value::Array(outside));
    let mut view = serde_json::Map::new();
    view.insert(
        "week".to_string(),
        json!({
            "things": week_things,
            "actions": week_actions,
            "spentUsd": week_spent,
            "planUsd": week_plan
        }),
    );
    view.insert("month".to_string(), Value::Object(month));
    view.insert("limit".to_string(), limits.0);
    view.insert("taskUsd".to_string(), limits.1);
    view.insert(
        "preparation".to_string(),
        preparation_view(ctx.store, month_start, &data),
    );
    view.insert("entries".to_string(), Value::Array(page));
    view.insert("next".to_string(), next);
    Reply::ok(Value::Object(view))
}

fn trust_entries(ctx: &Ctx) -> Reply {
    let mut allowed = BTreeSet::new();
    allowed.insert("at");
    allowed.insert("id");
    allowed.insert("session");
    if let Err((status, message)) = only_query(ctx, &allowed) {
        return Reply::error(status, message);
    }
    let at = ctx.param("at");
    let id = ctx.param("id");
    if at.is_some() != id.is_some() {
        return Reply::error(400, "Send both at and id, or neither.");
    }
    let before = match (at, id) {
        (Some(at), Some(id)) => {
            let Some(parsed) = parse_iso(&at) else {
                return Reply::error(400, "The activity cursor time is not valid.");
            };
            if !is_uuid(&id) {
                return Reply::error(400, "The activity cursor id is not valid.");
            }
            Some(Cursor { at: parsed, id })
        }
        _ => None,
    };
    let session = match ctx.param("session") {
        Some(value) => {
            if !is_uuid(&value) {
                return Reply::error(400, "The session id is not valid.");
            }
            Some(value)
        }
        None => None,
    };
    let data = Data::load(ctx.store, ctx.owner);
    let (entries, cursors) = data.entry_rows(
        before.as_ref(),
        session.as_deref(),
        None,
        None,
        PAGE_SIZE + 1,
    );
    let page: Vec<Value> = entries
        .iter()
        .take(PAGE_SIZE)
        .map(|entry| entry.value.clone())
        .collect();
    let next = if entries.len() > PAGE_SIZE {
        cursors
            .get(PAGE_SIZE - 1)
            .map(|cursor| json!({ "at": iso(cursor.at), "id": cursor.id }))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    Reply::ok(json!({ "entries": page, "next": next }))
}

fn entry_steps(ctx: &Ctx, id: &str) -> Reply {
    if !is_uuid(id) {
        return Reply::error(400, "The activity entry id is not valid.");
    }
    let mut allowed = BTreeSet::new();
    allowed.insert("offset");
    if let Err((status, message)) = only_query(ctx, &allowed) {
        return Reply::error(status, message);
    }
    let offset = match ctx.param("offset") {
        Some(value) if !value.is_empty() => {
            let parsed = value.parse::<f64>().ok();
            match parsed {
                Some(number)
                    if number.is_finite()
                        && number >= 0.0
                        && number.fract() == 0.0
                        && number <= i64::MAX as f64 =>
                {
                    number as usize
                }
                _ => return Reply::error(400, "The step offset must be zero or more."),
            }
        }
        _ => 0,
    };
    let data = Data::load(ctx.store, ctx.owner);
    let steps = data.steps(id, false);
    let total = steps.len();
    let page: Vec<Value> = steps.into_iter().skip(offset).take(STEP_PAGE).collect();
    Reply::ok(json!({ "steps": page, "total": total }))
}

fn command_detail(ctx: &Ctx, id: &str) -> Reply {
    if !is_uuid(id) {
        return Reply::error(400, "The workspace command id is not valid.");
    }
    let data = Data::load(ctx.store, ctx.owner);
    let Some(row) = data.commands.iter().find(|row| text(row, "id") == id) else {
        return Reply::error(404, "Workspace command not found.");
    };
    let Some(view) = command_view(row, true) else {
        return Reply::error(404, "Workspace command not found.");
    };
    Reply::ok(json!({ "command": view }))
}

fn trust_limit_get(ctx: &Ctx) -> Reply {
    let data = Data::load(ctx.store, ctx.owner);
    let month_start = month_start(ctx.store);
    let spent = month_cost(&data, month_start);
    let (limit, task_usd) = limits_view(ctx.store, spent);
    Reply::ok(json!({ "limit": limit, "taskUsd": task_usd }))
}

fn trust_limit_put(ctx: &Ctx) -> Reply {
    let Some(body) = ctx.body.as_object() else {
        return Reply::error(400, "Choose a limit to change.");
    };
    if body.is_empty() {
        return Reply::error(400, "Choose a limit to change.");
    }
    for key in body.keys() {
        if key != "monthlyUsd" && key != "taskUsd" && key != "preparationUsd" {
            return Reply::error(400, format!("Unknown limit: {key}."));
        }
    }
    for (key, value) in body {
        if key == "preparationUsd" {
            if !valid_limit(value) || value.is_null() {
                return Reply::error(
                    400,
                    "Enter a preparation allowance of at least $1 with at most two decimal places.",
                );
            }
            continue;
        }
        if !valid_limit(value) {
            return Reply::error(
                400,
                "Enter limits of at least $1 with at most two decimal places.",
            );
        }
    }
    let mut setting = ctx
        .store
        .setting(LIMIT_SETTING)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if let Some(object) = setting.as_object_mut() {
        for (key, value) in body {
            object.insert(key.clone(), value.clone());
        }
    }
    let monthly = setting.get("monthlyUsd").and_then(Value::as_f64);
    let task = setting
        .get("taskUsd")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_TASK_USD);
    let preparation = setting
        .get("preparationUsd")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_PREPARATION_USD);
    if monthly.is_none() && task == DEFAULT_TASK_USD && preparation == DEFAULT_PREPARATION_USD {
        setting = json!({});
    }
    ctx.store.set_setting(LIMIT_SETTING, &setting);
    ctx.live.notify("usage");
    ctx.refresh();
    let data = Data::load(ctx.store, ctx.owner);
    let spent = month_cost(&data, month_start(ctx.store));
    let (limit, task_usd) = limits_view(ctx.store, spent);
    Reply::ok(json!({ "limit": limit, "taskUsd": task_usd }))
}

fn trust_export(ctx: &Ctx) -> Reply {
    let range = match activity_range(ctx) {
        Ok(range) => range,
        Err((status, message)) => return Reply::error(status, message),
    };
    let data = Data::load(ctx.store, ctx.owner);
    let bounds = bounds(ctx.store, &range);
    let tz = zone(&bounds.time_zone);
    let (entries, _) = data.entry_rows(
        None,
        bounds.session.as_deref(),
        bounds.start,
        bounds.end,
        EXPORT_ENTRIES,
    );
    let local = now().with_timezone(&tz);
    let day = local.format("%Y-%m-%d").to_string();
    let mut rows: Vec<String> = Vec::new();
    let mut line_count = 0_usize;
    rows.push(csv_line(&[
        format!("Time ({})", bounds.time_zone),
        "Request".to_string(),
        "Source".to_string(),
        "Kind".to_string(),
        "Step".to_string(),
        "Detail".to_string(),
        "Allowed by".to_string(),
        "Cost (USD)".to_string(),
        "Command".to_string(),
        "Exit code".to_string(),
        "State".to_string(),
        "Output".to_string(),
    ]));
    let mut vault: Vec<Value> = if bounds.session.is_some() {
        Vec::new()
    } else {
        store_vault_range(ctx.store, bounds.start, bounds.end)
    };
    vault.sort_by(|left, right| {
        text(right, "at")
            .cmp(&text(left, "at"))
            .then_with(|| text(right, "id").cmp(&text(left, "id")))
    });
    let mut vault_index = 0_usize;
    for entry in &entries {
        while vault_index < vault.len() {
            let at = time_of(&vault[vault_index]);
            if at.is_some_and(|at| at < entry.at) {
                rows.push(vault_line(&vault[vault_index], tz));
                line_count += 1;
                vault_index += 1;
            } else {
                break;
            }
        }
        if line_count >= EXPORT_ROWS {
            break;
        }
        let title = text(&entry.value, "title");
        let source = source_label(&text(&entry.value, "source"));
        let steps = data.steps(&entry.id, true);
        if steps.is_empty() {
            rows.push(csv_line(&[
                format_time(entry.at, tz, true),
                title.clone(),
                source.clone(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                entry
                    .value
                    .get("costUsd")
                    .and_then(Value::as_f64)
                    .map(|cost| format!("{cost:.6}"))
                    .unwrap_or_default(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ]));
            line_count += 1;
        }
        for step in &steps {
            if line_count >= EXPORT_ROWS {
                break;
            }
            rows.push(step_line(&title, &source, step, tz));
            line_count += 1;
        }
        if let Some(error) = entry
            .value
            .get("error")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            && line_count < EXPORT_ROWS
        {
            rows.push(csv_line(&[
                format_time(entry.at, tz, true),
                title,
                source,
                "Error".to_string(),
                error.to_string(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ]));
            line_count += 1;
        }
    }
    while vault_index < vault.len() && line_count < EXPORT_ROWS {
        rows.push(vault_line(&vault[vault_index], tz));
        line_count += 1;
        vault_index += 1;
    }
    let mut body = String::from("\u{feff}");
    for row in rows {
        body.push_str(&row);
    }
    Reply::text(200, body, "text/csv; charset=utf-8")
        .with_header("Cache-Control", "private, no-store")
        .with_header("X-Content-Type-Options", "nosniff")
        .with_header(
            "Content-Disposition",
            format!("attachment; filename=\"nod-activity-{day}.csv\""),
        )
}

fn work_usage(ctx: &Ctx) -> Reply {
    let data = Data::load(ctx.store, ctx.owner);
    let cutoff = now() - Duration::days(WORK_DAYS);
    let mut lanes: BTreeMap<&'static str, WorkUsage> = BTreeMap::new();
    lanes.insert("chat", WorkUsage::default());
    lanes.insert("schedule", WorkUsage::default());
    lanes.insert("background", WorkUsage::default());
    let mut schedules: BTreeMap<String, WorkUsage> = BTreeMap::new();
    let mut tasks: BTreeMap<String, WorkUsage> = BTreeMap::new();
    let mut own: BTreeMap<String, OwnUsage> = BTreeMap::new();
    for doc in &data.usage {
        let turn_id = text(doc, "turnId");
        if !turn_id.is_empty() && data.foreign_turns.contains(&turn_id) {
            continue;
        }
        let Some(at) = time_of(doc) else {
            continue;
        };
        if at < cutoff {
            continue;
        }
        let turn = if turn_id.is_empty() {
            None
        } else {
            data.turn(&turn_id)
        };
        let source = turn
            .map(|row| text(row, "source"))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| text(doc, "source"));
        let thread = turn
            .map(|row| text(row, "threadId"))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| text(doc, "threadId"));
        let session = turn
            .and_then(|row| non_empty(text(row, "sessionId")))
            .or_else(|| non_empty(text(doc, "sessionId")))
            .or_else(|| non_empty(thread.clone()))
            .unwrap_or_default();
        let mut schedule_id = turn
            .and_then(|row| non_empty(text(row, "scheduleId")))
            .or_else(|| non_empty(text(doc, "scheduleId")))
            .unwrap_or_default();
        if schedule_id.is_empty() && source == "schedule" {
            schedule_id = turn
                .and_then(|row| non_empty(text(row, "sourceId")))
                .and_then(|value| value.split_once(':').map(|(_, id)| id.to_string()))
                .unwrap_or_default();
        }
        if schedule_id.is_empty() && data.schedule(&session).is_some() {
            schedule_id = session.clone();
        }
        let mut task_id = turn
            .and_then(|row| non_empty(text(row, "taskId")))
            .or_else(|| non_empty(text(doc, "taskId")))
            .unwrap_or_default();
        if task_id.is_empty() && data.task(&session).is_some() {
            task_id = session.clone();
        }
        let task_model = data
            .task(&task_id)
            .and_then(|row| selection(row.get("model")));
        let schedule_model = data
            .schedule(&schedule_id)
            .and_then(|row| selection(row.get("model")));
        let kind = if source == "schedule" {
            "schedule"
        } else if data.task(&session).is_some_and(activity_started) || source == "event" {
            "background"
        } else {
            "chat"
        };
        let usage = WorkUsage::from_doc(doc);
        if task_model.is_some() || schedule_model.is_some() {
            let key = format!(
                "{kind}|{}|{}",
                selection_key(task_model.as_ref()),
                selection_key(schedule_model.as_ref())
            );
            own.entry(key)
                .or_insert_with(|| OwnUsage {
                    usage: WorkUsage::default(),
                    kind,
                    task: task_model.clone(),
                    schedule: schedule_model.clone(),
                })
                .usage
                .add(&usage);
        } else if let Some(lane) = lanes.get_mut(kind) {
            lane.add(&usage);
        }
        if !schedule_id.is_empty() {
            schedules.entry(schedule_id).or_default().add(&usage);
        }
        if !task_id.is_empty() {
            tasks.entry(task_id).or_default().add(&usage);
        }
    }
    let own: Vec<Value> = own
        .into_values()
        .map(|owned| {
            let mut value = owned.usage.to_json();
            value["kind"] = json!(owned.kind);
            value["task"] = owned.task.unwrap_or(Value::Null);
            value["schedule"] = owned.schedule.unwrap_or(Value::Null);
            value
        })
        .collect();
    let mut lane_map = serde_json::Map::new();
    for kind in ["chat", "schedule", "background"] {
        lane_map.insert(
            kind.to_string(),
            lanes
                .get(kind)
                .map(WorkUsage::to_json)
                .unwrap_or_else(empty_usage),
        );
    }
    let mut view = serde_json::Map::new();
    view.insert("lanes".to_string(), Value::Object(lane_map));
    view.insert(
        "schedules".to_string(),
        Value::Object(
            schedules
                .into_iter()
                .map(|(id, usage)| (id, usage.to_json()))
                .collect(),
        ),
    );
    view.insert(
        "tasks".to_string(),
        Value::Object(
            tasks
                .into_iter()
                .map(|(id, usage)| (id, usage.to_json()))
                .collect(),
        ),
    );
    view.insert("own".to_string(), Value::Array(own));
    Reply::ok(Value::Object(view))
}

struct OwnUsage {
    usage: WorkUsage,
    kind: &'static str,
    task: Option<Value>,
    schedule: Option<Value>,
}
#[derive(Default)]
struct WorkUsage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    cache_write_1h: u64,
    agent_usd: f64,
    other_usd: f64,
    models: BTreeSet<String>,
    pricing_signatures: BTreeSet<String>,
}

impl WorkUsage {
    fn from_doc(doc: &Value) -> Self {
        let mut usage = Self {
            input: doc_token(doc, "inputTokens"),
            output: doc_token(doc, "outputTokens"),
            cache_read: doc_token(doc, "cacheReadTokens"),
            cache_write: doc_token(doc, "cacheWriteTokens"),
            cache_write_1h: doc_token(doc, "cacheWrite1hTokens"),
            ..Self::default()
        };
        let cost = billed_cost(doc);
        if doc_text(doc, "category") == "agent" {
            usage.agent_usd = cost;
        } else {
            usage.other_usd = cost;
        }
        let model = doc_text(doc, "model");
        if !model.is_empty() {
            usage.models.insert(model);
        }
        let signature = doc_text(doc, "pricingSignature");
        if !signature.is_empty()
            && doc_number(doc, "costUsd").is_some()
            && usage.input + usage.cache_read + usage.cache_write > 0
        {
            usage.pricing_signatures.insert(signature);
        }
        usage
    }

    fn add(&mut self, other: &Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.cache_write_1h += other.cache_write_1h;
        self.agent_usd += other.agent_usd;
        self.other_usd += other.other_usd;
        self.models.extend(other.models.iter().cloned());
        self.pricing_signatures
            .extend(other.pricing_signatures.iter().cloned());
    }

    fn to_json(&self) -> Value {
        json!({
            "input": self.input,
            "output": self.output,
            "cacheRead": self.cache_read,
            "cacheWrite": self.cache_write,
            "cacheWrite1h": self.cache_write_1h,
            "agentUsd": self.agent_usd,
            "otherUsd": self.other_usd,
            "models": self.models.iter().cloned().collect::<Vec<String>>(),
            "pricingSignatures": self.pricing_signatures.iter().cloned().collect::<Vec<String>>(),
            "tokensAbove": []
        })
    }
}

fn empty_usage() -> Value {
    WorkUsage::default().to_json()
}

fn model_step(doc: &Value) -> Value {
    let input = doc_token(doc, "inputTokens")
        + doc_token(doc, "cacheReadTokens")
        + doc_token(doc, "cacheWriteTokens");
    let output = doc_token(doc, "outputTokens");
    let plan = is_plan(doc);
    let model = non_empty(doc_text(doc, "model")).unwrap_or_else(|| "Model".to_string());
    let category = doc_text(doc, "category");
    let title = [model_kind(&category), model]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<String>>()
        .join(" · ");
    let mut detail: Vec<String> = Vec::new();
    if input > 0 || output > 0 {
        detail.push(format!(
            "{} in · {} out",
            token_label(input),
            token_label(output)
        ));
    }
    if plan {
        detail.push(
            if doc_text(doc, "provider") == "anthropic" {
                "Claude plan"
            } else {
                "ChatGPT plan"
            }
            .to_string(),
        );
    }
    let cost = doc_number(doc, "costUsd").unwrap_or(0.0);
    let helper = has_parent(doc);
    let mut value = json!({        "at": iso(time_of(doc).unwrap_or_else(now)),        "kind": "model",        "title": title    });
    if !detail.is_empty() {
        value["detail"] = json!(detail.join(" · "));
    }
    if cost > 0.0 {
        value["costUsd"] = json!(cost);
    }
    if doc_text(doc, "status") == "failed" {
        value["failed"] = json!(true);
    }
    if helper {
        value["helper"] = json!(true);
    }
    value
}

fn reply_step(message: &Value) -> Value {
    let text_value = text(message, "text");
    let first = text_value.lines().next().unwrap_or_default();
    let detail = strip_links(first).replace("**", "");
    json!({        "at": iso(time_of(message).unwrap_or_else(now)),        "kind": "reply",        "title": "Replied",        "detail": detail    })
}

fn process_step(step: &Value, message: &Value) -> Option<Value> {
    let summary = text(step, "summary");
    let step_type = text(step, "type");
    let explicit = text(step, "kind");
    let kind = if explicit == "tool" || step_type == "tool_complete" || step_type == "tool_failed" {
        "tool"
    } else if explicit == "note" || step_type == "step" || step_type == "thought" {
        "note"
    } else if explicit == "action" || step_type == "action" {
        "action"
    } else if explicit == "reply" || step_type == "reply" {
        "reply"
    } else {
        "note"
    };
    let at = step
        .get("at")
        .and_then(Value::as_str)
        .and_then(parse_iso)
        .or_else(|| time_of(message))
        .unwrap_or_else(now);
    let helper = flag_of(step, "helper") || has_parent(step);
    let mut value = json!({ "at": iso(at), "kind": kind });
    match kind {
        "tool" => {
            value["title"] = json!(tool_title(&summary));
            if let Some(detail) = non_empty(text(step, "detail")) {
                value["detail"] = json!(detail);
            }
        }
        "action" => {
            let recorded = recorded_action(
                step.get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                step.get("target").and_then(Value::as_str),
            );
            value["title"] = json!(recorded.0);
            if let Some(target) = recorded.1 {
                value["detail"] = json!(target);
            }
        }
        "reply" => {
            value["title"] = json!("Replied");
            value["detail"] = json!(strip_links(summary.lines().next().unwrap_or_default()));
        }
        _ => {
            value["title"] = json!(summary.chars().take(500).collect::<String>());
        }
    }
    if step_type == "tool_failed" || flag_of(step, "failed") {
        value["failed"] = json!(true);
    }
    if helper {
        value["helper"] = json!(true);
    }
    Some(value)
}

fn command_view(doc: &Value, with_output: bool) -> Option<Value> {
    let command = match doc.get("command") {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Object(object)) => object
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    };
    if command.trim().is_empty() {
        return None;
    }
    let state = text(doc, "state");
    let state = if matches!(
        state.as_str(),
        "running" | "finished" | "failed" | "interrupted"
    ) {
        state
    } else {
        "interrupted".to_string()
    };
    let exit_code = doc
        .get("exitCode")
        .and_then(Value::as_i64)
        .or_else(|| doc.pointer("/result/exitCode").and_then(Value::as_i64));
    let mut value = json!({        "id": text(doc, "id"),        "command": command,        "state": state,        "exitCode": exit_code    });
    if with_output {
        value["output"] = json!(
            doc.get("output")
                .and_then(Value::as_str)
                .or_else(|| doc.pointer("/result/output").and_then(Value::as_str))
                .unwrap_or_default()
        );
        value["helper"] = json!(doc.get("helper").and_then(Value::as_bool).unwrap_or(false));
        value["startedAt"] = json!(iso(time_of(doc).unwrap_or_else(now)));
        value["finishedAt"] = json!(
            doc.get("finishedAt")
                .and_then(Value::as_str)
                .and_then(parse_iso)
                .map(iso)
        );
    }
    Some(value)
}

fn command_docs(store: &Store, owner: &str) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for collection in COMMAND_COLLECTIONS {
        for row in store.all(collection) {
            let row = normalize(row);
            if !owner_ok(&row, owner) {
                continue;
            }
            let id = text(&row, "id");
            if id.is_empty() || !seen.insert(id) {
                continue;
            }
            rows.push(row);
        }
    }
    rows
}

fn store_vault_range(
    store: &Store,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
) -> Vec<Value> {
    store
        .all(VAULT_ACTIVITY)
        .into_iter()
        .map(normalize)
        .filter(|row| time_of(row).is_some_and(|at| range_ok(at, start, end)))
        .collect()
}

struct Bounds {
    session: Option<String>,
    time_zone: String,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
}

struct ActivityRange {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    session: Option<String>,
}

fn activity_range(ctx: &Ctx) -> Result<ActivityRange, (u16, String)> {
    let mut allowed = BTreeSet::new();
    allowed.insert("from");
    allowed.insert("to");
    allowed.insert("session");
    only_query(ctx, &allowed)?;
    let from = parse_date_query(ctx.param("from"))?;
    let to = parse_date_query(ctx.param("to"))?;
    let session = match ctx.param("session") {
        Some(value) => {
            if !is_uuid(&value) {
                return Err((400, "The session id is not valid.".to_string()));
            }
            Some(value)
        }
        None => None,
    };
    Ok(ActivityRange { from, to, session })
}

fn parse_date_query(value: Option<String>) -> Result<Option<NaiveDate>, (u16, String)> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.len() != 10 {
        return Err((400, "Choose a date as YYYY-MM-DD.".to_string()));
    }
    NaiveDate::parse_from_str(&value, "%Y-%m-%d")
        .map(Some)
        .map_err(|_| (400, "Choose a date as YYYY-MM-DD.".to_string()))
}

fn bounds(store: &Store, range: &ActivityRange) -> Bounds {
    let time_zone = preference_zone(store);
    let tz = zone(&time_zone);
    let start = range.from.map(|date| local_midnight(tz, date));
    let end = range
        .to
        .or(range.from)
        .and_then(|date| date.succ_opt())
        .map(|date| local_midnight(tz, date));
    Bounds {
        session: range.session.clone(),
        time_zone,
        start,
        end,
    }
}

fn only_query(ctx: &Ctx, allowed: &BTreeSet<&str>) -> Result<(), (u16, String)> {
    for key in ctx.query.keys() {
        if key.starts_with("__") {
            continue;
        }
        if !allowed.contains(key.as_str()) {
            return Err((400, format!("Unknown query parameter: {key}.")));
        }
    }
    Ok(())
}

fn limits_view(store: &Store, month_spent: f64) -> (Value, Value) {
    let setting = store.setting(LIMIT_SETTING).filter(Value::is_object);
    let monthly = setting
        .as_ref()
        .and_then(|value| number_of(value, "monthlyUsd"));
    let task = match setting.as_ref().and_then(|value| value.get("taskUsd")) {
        Some(Value::Null) => Value::Null,
        Some(value) if value.as_f64().is_some() => value.clone(),
        _ => json!(DEFAULT_TASK_USD),
    };
    let limit = match monthly {
        Some(monthly_usd) => {
            json!({
                "monthlyUsd": monthly_usd,
                "reached": month_spent >= monthly_usd
            })
        }
        None => Value::Null,
    };
    (limit, task)
}

fn preparation_view(store: &Store, month_start: DateTime<Utc>, data: &Data) -> Value {
    let maximum = store
        .setting(LIMIT_SETTING)
        .filter(Value::is_object)
        .and_then(|value| number_of(&value, "preparationUsd"))
        .unwrap_or(DEFAULT_PREPARATION_USD);
    let spent = data
        .usage
        .iter()
        .filter(|doc| {
            let turn_id = text(doc, "turnId");
            !data.foreign_turns.contains(&turn_id)
                && time_of(doc).is_some_and(|at| at >= month_start)
                && (flag_of(doc, "preparation")
                    || doc.pointer("/details/preparation").and_then(Value::as_bool) == Some(true))
        })
        .map(billed_cost)
        .sum::<f64>();
    json!({
        "monthlyUsd": maximum,
        "spentUsd": spent,
        "reservedUsd": 0.0,
        "reached": spent >= maximum
    })
}

fn month_cost(data: &Data, month_start: DateTime<Utc>) -> f64 {
    data.usage
        .iter()
        .filter(|doc| {
            let turn_id = text(doc, "turnId");
            !data.foreign_turns.contains(&turn_id)
                && time_of(doc).is_some_and(|at| at >= month_start)
        })
        .map(spent_cost)
        .sum()
}

fn month_start(store: &Store) -> DateTime<Utc> {
    let tz = zone(&preference_zone(store));
    if tz == chrono_tz::UTC {
        return crate::util::start_of_month(now());
    }
    let local = now().with_timezone(&tz);
    let date = NaiveDate::from_ymd_opt(local.year(), local.month(), 1)
        .unwrap_or_else(|| local.date_naive());
    local_midnight(tz, date)
}

fn preference_zone(store: &Store) -> String {
    let preferences = super::preferences_state(store);
    let name = text(&preferences, "timeZone");
    if name.is_empty() {
        crate::util::local_zone().name().to_string()
    } else {
        name
    }
}

fn local_midnight(tz: Tz, date: NaiveDate) -> DateTime<Utc> {
    let naive = date.and_hms_opt(0, 0, 0).unwrap_or_default();
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(value) => value.with_timezone(&Utc),
        LocalResult::Ambiguous(first, _) => first.with_timezone(&Utc),
        LocalResult::None => Utc.from_utc_datetime(&naive),
    }
}

fn describe(data: &Data, turn: &Value, id: &str, request_text: &str) -> (String, String) {
    let source = text(turn, "source");
    if source == "user" {
        let title =
            non_empty(message_title(request_text)).unwrap_or_else(|| "Your message".to_string());
        return ("chat".to_string(), title);
    }
    if source == "task" {
        let title =
            non_empty(message_title(request_text)).unwrap_or_else(|| "Task work".to_string());
        return ("task".to_string(), title);
    }
    if source == "schedule" {
        let mut schedule_id = non_empty(text(turn, "scheduleId"))
            .or_else(|| non_empty(text(turn, "sourceId")))
            .unwrap_or_default();
        if let Some((_, tail)) = schedule_id.clone().split_once(':') {
            schedule_id = tail.to_string();
        }
        let title = data
            .schedule(&schedule_id)
            .map(|row| first_line(&text(row, "title")))
            .filter(|value| !value.is_empty())
            .or_else(|| non_empty(first_line(&text(turn, "title"))))
            .unwrap_or_else(|| "Scheduled task".to_string());
        return ("schedule".to_string(), title);
    }
    if id.starts_with("task-check:") {
        let session = text(turn, "sessionId");
        let title = data
            .task(&session)
            .map(|row| first_line(&text(row, "title")))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "a task".to_string());
        let started = data.task(&session).is_some_and(activity_started);
        return (
            if started { "started" } else { "task" }.to_string(),
            format!("Checked on {title}"),
        );
    }
    if source == "resume" {
        return (
            "resume".to_string(),
            if id.starts_with("confirmation:") {
                "Ran an action you approved".to_string()
            } else {
                "Continued a task".to_string()
            },
        );
    }
    if id.starts_with("proactivity:") {
        let screened = flag_of(turn, "screened");
        return (
            "check".to_string(),
            if screened {
                "Checked source changes".to_string()
            } else {
                "Assessed source changes".to_string()
            },
        );
    }
    if id.starts_with("activity-check:") {
        return ("check".to_string(), "Checked a connected app".to_string());
    }
    if id.starts_with("reaction:") {
        return ("chat".to_string(), "Your reaction".to_string());
    }
    let session = text(turn, "sessionId");
    if data.task(&session).is_some_and(activity_started) {
        let title = data
            .task(&session)
            .map(|row| first_line(&text(row, "title")))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "Task work".to_string());
        return ("started".to_string(), title);
    }
    if id.starts_with("job-apply:") {
        let title = data
            .task(&session)
            .map(|row| first_line(&text(row, "title")))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "Job application".to_string());
        return ("started".to_string(), title);
    }
    (
        "event".to_string(),
        "Woke for an email or app event".to_string(),
    )
}

fn turn_time(turn: &Value, messages: &[Value]) -> Option<DateTime<Utc>> {
    parse_iso(&text(turn, "createdAt")).or_else(|| messages.iter().filter_map(time_of).min())
}

fn latest_message<'a>(messages: &'a [Value], role: &str) -> Option<&'a Value> {
    messages
        .iter()
        .filter(|message| text(message, "role") == role)
        .max_by(|left, right| {
            text(left, "createdAt")
                .cmp(&text(right, "createdAt"))
                .then_with(|| text(left, "id").cmp(&text(right, "id")))
        })
}

fn usage_summary(usage: &[Value]) -> (f64, bool, bool, Vec<Value>) {
    let mut cost = 0.0_f64;
    let mut plan = false;
    let mut unpriced = false;
    let mut models: BTreeMap<String, Value> = BTreeMap::new();
    for doc in usage {
        let value = spent_cost(doc);
        cost += value;
        if is_plan(doc) {
            plan = true;
        }
        if is_unpriced(doc) {
            unpriced = true;
        }
        let provider = non_empty(doc_text(doc, "provider"));
        let model = non_empty(doc_text(doc, "model"));
        let billing = if doc_number(doc, "costUsd").is_none()
            && doc_value(doc, "estimateUsd").is_some_and(|value| !value.is_null())
        {
            "plan"
        } else {
            "api"
        };
        let key = format!(
            "{}:{}:{}",
            provider.as_deref().unwrap_or_default(),
            model.as_deref().unwrap_or_default(),
            billing
        );
        models.entry(key).or_insert_with(|| {
            json!({
                "provider": provider,
                "model": model,
                "billing": billing
            })
        });
    }
    (cost, plan, unpriced, models.into_values().collect())
}

fn pricing_field(cost: f64, plan: bool, unpriced: bool) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    if cost <= 0.0 {
        if plan {
            map.insert("pricing".to_string(), json!("plan"));
        } else if unpriced {
            map.insert("pricing".to_string(), json!("unpriced"));
        }
    }
    map
}

fn actions_of(turn: &Value) -> &[Value] {
    turn.get("actions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn action_views(actions: &[Value]) -> Vec<Value> {
    actions
        .iter()
        .filter_map(|action| {
            let label = non_empty(text(action, "label")).or_else(|| {
                let action_name = text(action, "action");
                if action_name.is_empty() {
                    None
                } else {
                    Some(recorded_action(&action_name, None).0)
                }
            })?;
            let target = non_empty(text(action, "target"));
            let because = action
                .get("because")
                .cloned()
                .filter(|value| !value.is_null())
                .or_else(|| {
                    action.get("basis").and_then(|basis| {
                        reason_of(basis, flag_of(action, "said"), flag_of(action, "whole"))
                    })
                });
            let mut value = json!({ "label": label });
            if let Some(target) = target {
                value["target"] = json!(target);
            }
            if let Some(because) = because {
                value["because"] = because;
            }
            if action.pointer("/basis/kind").and_then(Value::as_str) == Some("read") {
                value["read"] = json!(true);
            }
            Some(value)
        })
        .collect()
}

fn reason_of(basis: &Value, said: bool, whole: bool) -> Option<Value> {
    let kind = basis.get("kind").and_then(Value::as_str)?;
    if kind == "read" {
        return None;
    }
    if kind == "approved" {
        return Some(json!({ "kind": "approved" }));
    }
    if kind == "scheduleApproval" {
        return Some(json!({ "kind": "scheduleApproval" }));
    }
    if (kind == "message"
        || (kind == "schedule" && basis.get("messageId").is_some_and(|value| !value.is_null())))
        && !said
    {
        return None;
    }
    let text_value = text(basis, "quote");
    let mut value = json!({ "kind": kind, "text": text_value });
    if kind == "message" && whole {
        value["whole"] = json!(true);
    }
    Some(value)
}

fn outside_kind(doc: &Value) -> &'static str {
    let category = doc_text(doc, "category");
    let operation = doc_text(doc, "operation");
    match (category.as_str(), operation.as_str()) {
        ("review", "access") => "email",
        ("memory", "style") => "style",
        ("memory", _) => "memory",
        ("tasks", _) => "ideas",
        _ => "other",
    }
}

fn channel_of(turn: &Value, usage: &[Value]) -> String {
    let channel = non_empty(text(turn, "channel"))
        .or_else(|| {
            usage
                .iter()
                .find_map(|doc| non_empty(doc_text(doc, "channel")))
        })
        .unwrap_or_else(|| "desktop".to_string());
    channel.split(':').next().unwrap_or("desktop").to_string()
}

fn session_ok(session: Option<&str>, session_id: &str, thread: &str) -> bool {
    let Some(session) = session else {
        return true;
    };
    session_id == session || thread == session
}

fn range_ok(at: DateTime<Utc>, start: Option<DateTime<Utc>>, end: Option<DateTime<Utc>>) -> bool {
    start.is_none_or(|start| at >= start) && end.is_none_or(|end| at < end)
}

fn older_than(at: DateTime<Utc>, id: &str, before: Option<&Cursor>) -> bool {
    let Some(before) = before else {
        return true;
    };
    at < before.at || (at == before.at && id < before.id.as_str())
}

fn owner_ok(value: &Value, owner: &str) -> bool {
    let value_owner = text(value, "owner");
    value_owner.is_empty() || value_owner == owner
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn valid_limit(value: &Value) -> bool {
    if value.is_null() {
        return true;
    }
    let Some(number) = value.as_f64() else {
        return false;
    };
    if !number.is_finite() || number < 1.0 {
        return false;
    }
    let cents = (number * 100.0).round();
    cents.is_finite() && cents.abs() < 9_007_199_254_740_992.0 && cents / 100.0 == number
}

fn number_of(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
}

fn doc_value<'a>(doc: &'a Value, key: &str) -> Option<&'a Value> {
    doc.get(key)
        .or_else(|| doc.get("details").and_then(|details| details.get(key)))
}

fn doc_text(doc: &Value, key: &str) -> String {
    doc_value(doc, key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn doc_number(doc: &Value, key: &str) -> Option<f64> {
    doc_value(doc, key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
}

fn doc_token(doc: &Value, key: &str) -> u64 {
    doc_value(doc, key).and_then(Value::as_u64).unwrap_or(0)
}

fn spent_cost(doc: &Value) -> f64 {
    doc_number(doc, "costUsd")
        .filter(|value| *value >= 0.0)
        .unwrap_or(0.0)
}

fn billed_cost(doc: &Value) -> f64 {
    doc_number(doc, "costUsd")
        .or_else(|| doc_number(doc, "estimateUsd"))
        .filter(|value| *value >= 0.0)
        .unwrap_or(0.0)
}

fn estimate(doc: &Value) -> f64 {
    doc_number(doc, "estimateUsd")
        .filter(|value| *value >= 0.0)
        .unwrap_or(0.0)
}

fn is_plan(doc: &Value) -> bool {
    estimate(doc) > 0.0 && spent_cost(doc) <= 0.0
}

fn is_unpriced(doc: &Value) -> bool {
    let status = doc_text(doc, "status");
    let status = if status.is_empty() {
        "succeeded"
    } else {
        status.as_str()
    };
    status == "succeeded"
        && spent_cost(doc) <= 0.0
        && estimate(doc) <= 0.0
        && !matches!(doc_text(doc, "pricing").as_str(), "reported" | "catalog")
}

fn time_of(value: &Value) -> Option<DateTime<Utc>> {
    parse_iso(&text(value, "at"))
        .or_else(|| parse_iso(&text(value, "createdAt")))
        .or_else(|| parse_iso(&text(value, "startedAt")))
}

fn flag_of(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn has_parent(value: &Value) -> bool {
    non_empty(text(value, "parentRunId")).is_some()
        || non_empty(text(value, "parentTurnId")).is_some()
}

fn activity_started(task: &Value) -> bool {
    task.get("activityKey")
        .is_some_and(|value| !value.is_null())
        || task
            .get("started")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

fn selection(value: Option<&Value>) -> Option<Value> {
    let value = value?.as_object()?;
    let connection = value.get("connectionId").and_then(Value::as_str)?;
    let model = value.get("modelId").and_then(Value::as_str)?;
    let effort = value.get("effort").and_then(Value::as_str)?;
    Some(
        json!({        "connectionId": connection,        "modelId": model,        "effort": effort    }),
    )
}

fn selection_key(value: Option<&Value>) -> String {
    value
        .map(|value| {
            format!(
                "{}:{}:{}",
                text(value, "connectionId"),
                text(value, "modelId"),
                text(value, "effort")
            )
        })
        .unwrap_or_default()
}

fn non_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

fn first_line(value: &str) -> String {
    value
        .trim()
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .chars()
        .take(120)
        .collect()
}

fn message_title(value: &str) -> String {
    let excerpt: String = value.trim().chars().take(2_000).collect();
    if excerpt.is_empty() {
        return String::new();
    }
    let visible = strip_markdown(&excerpt);
    visible
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(120)
        .collect()
}

fn strip_markdown(value: &str) -> String {
    let mut text = strip_links(value);
    text = text.replace("**", "").replace("__", "").replace('`', "");
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for character in text.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if in_tag => {}
            _ => out.push(character),
        }
    }
    out.lines()
        .map(|line| {
            let trimmed = line.trim_start();
            let trimmed = trimmed
                .strip_prefix('#')
                .map(str::trim_start)
                .unwrap_or(trimmed);
            let trimmed = trimmed
                .strip_prefix('>')
                .map(str::trim_start)
                .unwrap_or(trimmed);
            let trimmed = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .unwrap_or(trimmed);
            let mut marker = String::new();
            for character in trimmed.chars() {
                if character.is_ascii_digit() {
                    marker.push(character);
                } else {
                    break;
                }
            }
            if !marker.is_empty()
                && let Some(rest) = trimmed[marker.len()..].strip_prefix(". ")
            {
                return rest.to_string();
            }
            trimmed.to_string()
        })
        .collect::<Vec<String>>()
        .join("\n")
}

fn strip_links(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '!' && chars.get(index + 1) == Some(&'[') {
            index += 1;
            continue;
        }
        if chars[index] == '[' {
            let mut close = index + 1;
            while close < chars.len() && chars[close] != ']' {
                close += 1;
            }
            if close + 1 < chars.len() && chars[close] == ']' && chars[close + 1] == '(' {
                let mut end = close + 2;
                while end < chars.len() && chars[end] != ')' {
                    end += 1;
                }
                if end < chars.len() {
                    out.extend(&chars[index + 1..close]);
                    index = end + 1;
                    continue;
                }
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn model_kind(category: &str) -> String {
    match category {
        "review" => "Check",
        "memory" => "Memory",
        "task_classification" => "Sorting",
        "tasks" => "Planning",
        _ => "",
    }
    .to_string()
}

fn token_label(value: u64) -> String {
    if value >= 1_000 {
        let formatted = format!("{:.1}", value as f64 / 1_000.0);
        format!("{}k", formatted.strip_suffix(".0").unwrap_or(&formatted))
    } else {
        value.to_string()
    }
}

fn tool_title(summary: &str) -> String {
    let known = match summary {
        "codemode" => Some("Ran code"),
        "bash" => Some("Ran a command"),
        "read" => Some("Read a file"),
        "write" => Some("Wrote a file"),
        "edit" => Some("Edited a file"),
        "find" => Some("Looked for files"),
        "ls" => Some("Listed files"),
        "web search" => Some("Searched the web"),
        "fetch content" => Some("Read a web page"),
        "get search content" => Some("Read search results"),
        "source check" => Some("Checked a source"),
        "read source" => Some("Read a source"),
        "flights" => Some("Searched flights"),
        "browser" => Some("Used the browser"),
        "sign in" => Some("Signed in"),
        "pay" => Some("Entered a card"),
        "browser session" => Some("Opened a saved session"),
        "apps" => Some("Used a connected app"),
        "files" => Some("Handled local files"),
        "computer" => Some("Used an app"),
        "manage apps" => Some("Checked connected apps"),
        "manage personal context" => Some("Checked schedules or memory"),
        "skills" => Some("Used a skill"),
        "send message" => Some("Sent you a message"),
        "follow up" => Some("Queued a follow-up"),
        "delegate" => Some("Started a helper"),
        "ask user" => Some("Asked you"),
        "react to message" => Some("Reacted to a message"),
        "task" => Some("Updated the task"),
        "share file" => Some("Shared a file"),
        "create audio" => Some("Made audio"),
        _ => None,
    };
    if let Some(title) = known {
        return title.to_string();
    }
    if let Some(step) = summary.strip_prefix("browser ") {
        return format!("Browser: {}", step.replace('_', " "));
    }
    if let Some(step) = summary.strip_prefix("computer ") {
        return match step {
            "apps" => "Checked open apps",
            "open" => "Opened the app",
            "snapshot" => "Read the window",
            "find" => "Looked for a control",
            "screenshot" => "Looked at the window",
            "press" => "Pressed a control",
            "set_value" => "Filled in a field",
            "type" => "Typed text",
            "select" => "Chose an option",
            "focus" => "Selected a field",
            "key" => "Used a shortcut",
            "keep_out" => "Kept an app out",
            _ => "Used an app",
        }
        .to_string();
    }
    if let Some(rest) = summary.strip_prefix("mcp  ")
        && let Some(server) = rest.split("  ").next()
    {
        return format!("Used {server}");
    }
    summary.to_string()
}

fn recorded_action(action: &str, target: Option<&str>) -> (String, Option<String>) {
    if action == "NOD_browser"
        && let Some(target) = target.filter(|value| !value.is_empty())
    {
        return (format!("Browser: {target}"), None);
    }
    let label = match action {
        "NOD_browser" => "Browser".to_string(),
        "NOD_workspace_command" => "Run a workspace command".to_string(),
        "NOD_notification_preferences_update" => "Change settings".to_string(),
        value if value.starts_with("NOD_") => "Change a Nod setting".to_string(),
        "" => "Run an action".to_string(),
        value => value.to_string(),
    };
    let target = target.filter(|value| !value.is_empty()).map(str::to_string);
    (label, target)
}

fn because_text(because: &Value) -> String {
    let kind = text(because, "kind");
    if kind == "approved" {
        return "You approved it".to_string();
    }
    if kind == "scheduleApproval" {
        return "You approved this schedule".to_string();
    }
    let quoted = text(because, "text");
    if kind == "message" && flag_of(because, "whole") {
        return "You asked for it".to_string();
    }
    match kind.as_str() {
        "message" => format!("You said “{quoted}”"),
        "schedule" => format!("Your schedule says “{quoted}”"),
        "standing" => format!("Your standing instruction says “{quoted}”"),
        "rule" => format!("Your rule says “{quoted}”"),
        _ => String::new(),
    }
}

fn source_label(source: &str) -> String {
    match source {
        "chat" => "Chat",
        "task" => "Task",
        "started" => "Task Nod started",
        "schedule" => "Schedule",
        "event" => "App event",
        "check" => "Activity check",
        "resume" => "Continued work",
        _ => "Activity",
    }
    .to_string()
}

fn kind_label(kind: &str) -> String {
    match kind {
        "model" => "Model",
        "action" => "Action",
        "tool" => "Tool",
        "note" => "Note",
        "reply" => "Reply",
        _ => "Step",
    }
    .to_string()
}

fn format_time(at: DateTime<Utc>, tz: Tz, seconds: bool) -> String {
    if seconds {
        at.with_timezone(&tz)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    } else {
        at.with_timezone(&tz).format("%Y-%m-%d %H:%M").to_string()
    }
}

fn step_line(title: &str, source: &str, step: &Value, tz: Tz) -> String {
    let command = step.get("command");
    let at = step
        .get("at")
        .and_then(Value::as_str)
        .and_then(parse_iso)
        .map(|at| format_time(at, tz, true))
        .unwrap_or_default();
    let failed = flag_of(step, "failed");
    let because = step
        .get("because")
        .filter(|value| !value.is_null())
        .map(because_text)
        .unwrap_or_default();
    csv_line(&[
        at,
        title.to_string(),
        source.to_string(),
        kind_label(&text(step, "kind")),
        format!(
            "{}{}",
            text(step, "title"),
            if failed { " (failed)" } else { "" }
        ),
        text(step, "detail"),
        because,
        step.get("costUsd")
            .and_then(Value::as_f64)
            .map(|cost| format!("{cost:.6}"))
            .unwrap_or_default(),
        command
            .and_then(|value| value.get("command"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        command
            .and_then(|value| value.get("exitCode"))
            .and_then(Value::as_i64)
            .map(|code| code.to_string())
            .unwrap_or_default(),
        command
            .and_then(|value| value.get("state"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        command
            .and_then(|value| value.get("output"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    ])
}

fn vault_line(row: &Value, tz: Tz) -> String {
    let at = time_of(row)
        .map(|at| format_time(at, tz, true))
        .unwrap_or_default();
    let task = text(row, "task");
    let reason = vault_reason(row);
    let title = vault_activity_title(row);
    csv_line(&[
        at,
        task,
        "Vault".to_string(),
        "Vault".to_string(),
        title,
        String::new(),
        reason,
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    ])
}

fn vault_reason(row: &Value) -> String {
    if let Some(because) = row.get("because").filter(|value| !value.is_null()) {
        return because_text(because);
    }
    match text(row, "reason").as_str() {
        "owner" => "You requested it",
        "asked" => "You asked",
        "schedule" => "Schedule",
        "always" => "Always for this site",
        "allowed" => "You allowed it",
        "revoked" => "You removed access",
        "entered" => "You entered it",
        "picked" => "You chose it",
        "mailbox" => "From your email",
        "readonly" => "Read-only work",
        "background" => "Background work",
        "injection" => "A page had instructions",
        "unrequested" => "You didn’t mention it",
        "rule" => "Your rule",
        "payment" => "You approved",
        "code_typed" => "You approved",
        "said_yes" => "You approved",
        _ => "",
    }
    .to_string()
}

fn vault_activity_title(row: &Value) -> String {
    let where_at = origin_host(&text(row, "origin"));
    let amount = row
        .get("amount")
        .filter(|value| value.is_object())
        .map(format_money)
        .map(|value| format!("{value} "))
        .unwrap_or_default();
    let card = text(row, "itemKind") == "card";
    match text(row, "action").as_str() {
        "card" => format!("Submitted card for {amount}at {where_at}"),
        "uncertain" => format!("Result unknown at {where_at}"),
        "permission" => {
            if card {
                "Changed payment permission".to_string()
            } else {
                format!("Changed access to {where_at}")
            }
        }
        "reveal" => {
            if card {
                "Revealed a saved card value".to_string()
            } else {
                format!("Revealed a saved value for {where_at}")
            }
        }
        "session" => format!("Opened a saved session on {where_at}"),
        "code" => format!("Entered a code on {where_at}"),
        "held" => {
            if card {
                format!("Didn’t pay at {where_at}")
            } else {
                format!("Didn’t sign in to {where_at}")
            }
        }
        "asked" => {
            if card {
                format!("Asked to pay {amount}at {where_at}")
            } else {
                format!("Asked to sign in to {where_at}")
            }
        }
        _ => format!("Submitted a login to {where_at}"),
    }
}

fn origin_host(origin: &str) -> String {
    let rest = origin
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(origin);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host).trim();
    if host.is_empty() {
        "Website".to_string()
    } else {
        host.to_string()
    }
}

fn format_money(amount: &Value) -> String {
    let minor = amount.get("minor").and_then(Value::as_f64).unwrap_or(0.0);
    let currency = text(amount, "currency");
    let value = format!("{:.2}", minor / 100.0);
    match currency.as_str() {
        "USD" => format!("${value}"),
        "" => value,
        other => format!("{other} {value}"),
    }
}

fn csv_line(cells: &[String]) -> String {
    let row: Vec<String> = cells.iter().map(|cell| csv_cell(cell)).collect();
    format!("{}\r\n", row.join(","))
}

fn csv_cell(value: &str) -> String {
    let safe = if value.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

#[cfg(test)]
pub(super) mod test_support {
    use super::*;
    use std::sync::{Arc, Mutex};

    pub fn priced_model(store: &Store) -> Arc<Mutex<Vec<String>>> {
        working_model(store, 0)
    }

    pub fn working_model(store: &Store, tool_rounds: usize) -> Arc<Mutex<Vec<String>>> {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "conn", "provider": "compatible", "method": "api_key", "label": "Mock",
                    "status": "connected", "url": format!("http://127.0.0.1:{port}/v1"),
                    "models": [{
                        "id": "m", "name": "M", "contextWindow": 10_000_000,
                        "pricing": { "input": 1.0, "output": 2.0 }
                    }],
                    "key": "sk-mock"
                }],
                "selection": { "connectionId": "conn", "modelId": "m", "effort": "high" },
                "routes": {}
            }),
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            while let Ok(mut request) = server.recv() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                let round = {
                    let mut seen = seen.lock().unwrap();
                    seen.push(body);
                    seen.len()
                };
                let chunk = if round <= tool_rounds {
                    json!({
                        "choices": [{ "delta": {
                            "content": format!("Found part {round}."),
                            "tool_calls": [{
                                "index": 0, "id": format!("c{round}"), "type": "function",
                                "function": { "name": "schedule_list", "arguments": "{}" }
                            }]
                        } }],
                        "usage": { "prompt_tokens": 2_000_000, "completion_tokens": 0 }
                    })
                } else {
                    json!({
                        "choices": [{ "delta": { "content": "A short answer." } }],
                        "usage": { "prompt_tokens": 1000, "completion_tokens": 100 }
                    })
                };
                let mut response =
                    tiny_http::Response::from_string(format!("data: {chunk}\n\ndata: [DONE]\n\n"));
                response.add_header(
                    tiny_http::Header::from_bytes("Content-Type", "text/event-stream").unwrap(),
                );
                let _ = request.respond(response);
            }
        });
        requests
    }

    pub fn reach_limit(store: &Store) {
        store.set_setting(LIMIT_SETTING, &json!({ "monthlyUsd": 25 }));
        store
            .put(
                USAGE,
                "spent",
                &json!({ "id": "spent", "at": iso_now(), "source": "chat", "costUsd": 30.0 }),
            )
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    const THREAD: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER_THREAD: &str = "22222222-2222-4222-8222-222222222222";
    const TURN: &str = "33333333-3333-4333-8333-333333333333";
    const MESSAGE: &str = "44444444-4444-4444-8444-444444444444";
    const ASSISTANT: &str = "55555555-5555-4555-8555-555555555555";
    const USAGE_ID: &str = "66666666-6666-4666-8666-666666666666";
    const COMMAND: &str = "77777777-7777-4777-8777-777777777777";

    fn context<'a>(
        method: &'a str,
        path: &'a str,
        query: &'a HashMap<String, String>,
        body: Value,
        store: &'a Arc<Store>,
        live: &'a Arc<Live>,
        runtime: &'a Arc<RuntimeManager>,
    ) -> Ctx<'a> {
        Ctx {
            method,
            path,
            query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner: crate::api::OWNER,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_doc(
        store: &Store,
        id: &str,
        at: &str,
        source: &str,
        thread: &str,
        cost: f64,
        input: u64,
        output: u64,
    ) {
        store
            .put(
                USAGE,
                id,
                &json!({
                    "id": id,
                    "at": at,
                    "title": "A request",
                    "source": source,
                    "channel": "desktop",
                    "threadId": thread,
                    "provider": "openai",
                    "model": "gpt",
                    "billing": if cost > 0.0 { "api" } else { "plan" },
                    "status": "succeeded",
                    "category": "agent",
                    "inputTokens": input,
                    "outputTokens": output,
                    "costUsd": cost
                }),
            )
            .unwrap();
    }

    fn seed_turn(store: &Store) {
        store
            .put(
                TURNS,
                TURN,
                &json!({
                    "id": TURN,
                    "threadId": THREAD,
                    "sessionId": THREAD,
                    "status": "succeeded",
                    "source": "user",
                    "createdAt": iso(now() - Duration::minutes(2))
                }),
            )
            .unwrap();
        store
            .put(
                MESSAGES,
                MESSAGE,
                &json!({
                    "id": MESSAGE,
                    "threadId": THREAD,
                    "role": "user",
                    "text": "=SUM(A1) hello, world",
                    "turnId": TURN,
                    "createdAt": iso(now() - Duration::minutes(2))
                }),
            )
            .unwrap();
        store
            .put(
                MESSAGES,
                ASSISTANT,
                &json!({
                    "id": ASSISTANT,
                    "threadId": THREAD,
                    "role": "assistant",
                    "text": "**Done** [the page](https://example.test/page)",
                    "turnId": TURN,
                    "createdAt": iso(now() - Duration::seconds(20)),
                    "processSteps": [{
                        "id": "step-1",
                        "summary": "Used the browser",
                        "site": null
                    }]
                }),
            )
            .unwrap();
        store
            .put(
                USAGE,
                USAGE_ID,
                &json!({
                    "id": USAGE_ID,
                    "at": iso(now() - Duration::seconds(40)),
                    "turnId": TURN,
                    "threadId": THREAD,
                    "source": "chat",
                    "channel": "desktop",
                    "provider": "openai",
                    "model": "gpt",
                    "billing": "api",
                    "status": "succeeded",
                    "category": "agent",
                    "inputTokens": 1500,
                    "outputTokens": 20,
                    "cacheReadTokens": 100,
                    "costUsd": 0.5
                }),
            )
            .unwrap();
        store
            .put(
                COMMAND_COLLECTIONS[1],
                COMMAND,
                &json!({
                    "id": COMMAND,
                    "turnId": TURN,
                    "command": "ls -la",
                    "state": "finished",
                    "exitCode": 0,
                    "output": "file.txt",
                    "helper": false,
                    "startedAt": iso(now() - Duration::seconds(30)),
                    "finishedAt": iso(now() - Duration::seconds(10))
                }),
            )
            .unwrap();
    }

    #[test]
    fn a_turn_keeps_the_numbers_of_each_model_call_and_nothing_else() {
        let store = Store::open_in_memory().unwrap();
        let round = crate::prices::RoundUsage {
            input: 500,
            output: 40,
            cache_read: 9_000,
            bytes: 61_000,
            headers_ms: 700,
            first_ms: 6_100,
            model_ms: 9_300,
            tool_ms: 2_500,
            calls: 3,
            ..Default::default()
        };
        let outcome = CompletionOutcome {
            text: String::new(),
            thinking: String::new(),
            provider: "compatible".to_string(),
            model_id: "m".to_string(),
            switched_from: None,
            route: Default::default(),
            paused: None,
            input_tokens: 500,
            output_tokens: 40,
            cost_usd: 0.0,
            usage: crate::llm::UsageNote::default(),
            rounds: vec![round; 2],
        };
        assert!(write_usage(
            &store,
            &ModelCall::new("chat", "Say hello"),
            &outcome,
            None
        ));
        let doc = store.all(USAGE).pop().unwrap();
        let rounds = doc["rounds"].as_array().unwrap();
        assert_eq!(rounds.len(), 2);
        assert_eq!(rounds[0]["cached"], json!(9_000));
        assert_eq!(rounds[0]["firstMs"], json!(6_100));
        assert_eq!(rounds[0]["calls"], json!(3));
        assert!(
            rounds[0]
                .as_object()
                .unwrap()
                .values()
                .all(Value::is_number)
        );
    }

    #[test]
    fn usage_records_accumulate_across_trust_export_and_lanes() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));

        record_llm_usage(
            store.as_ref(),
            live.as_ref(),
            None,
            "chat",
            "Say hello",
            &CompletionOutcome {
                text: String::new(),
                thinking: String::new(),
                provider: "openai".to_string(),
                model_id: "gpt-4o-mini".to_string(),
                switched_from: None,
                route: Default::default(),
                paused: None,
                input_tokens: 120,
                output_tokens: 45,
                cost_usd: 0.0025,
                usage: crate::llm::UsageNote::default(),
                rounds: Vec::new(),
            },
        );

        let query = HashMap::new();
        let ctx = context(
            "GET",
            "/api/trust",
            &query,
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        let reply = handle(&ctx).expect("handled");
        assert_eq!(reply.body["week"]["things"], 1);
        assert_eq!(reply.body["entries"].as_array().unwrap().len(), 1);
        assert_eq!(reply.body["taskUsd"], 5.0);
        assert!(reply.body["preparation"].is_object());

        let work_ctx = Ctx {
            path: "/api/usage/work",
            ..ctx
        };
        let work = handle(&work_ctx).expect("handled");
        assert_eq!(work.body["lanes"]["chat"]["input"], 120);
        assert_eq!(work.body["lanes"]["chat"]["output"], 45);
        assert_eq!(work.body["lanes"]["chat"]["models"], json!(["gpt-4o-mini"]));
    }

    #[test]
    fn trust_entries_page_by_cursor_and_session_without_losing_owner_scope() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));
        let at = iso_now();
        for index in 0..35 {
            let id = uuid();
            usage_doc(&store, &id, &at, "chat", THREAD, 0.01, 10, 1);
            let _ = index;
        }
        usage_doc(&store, &uuid(), &at, "chat", OTHER_THREAD, 0.5, 10, 1);

        let query = HashMap::new();
        let ctx = context(
            "GET",
            "/api/trust/entries",
            &query,
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        let first = handle(&ctx).expect("handled");
        assert_eq!(first.status, 200);
        let entries = first.body["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 30);
        let next = first.body["next"].clone();
        assert!(next.is_object());

        let mut cursor = HashMap::new();
        cursor.insert("at".to_string(), text(&next, "at"));
        cursor.insert("id".to_string(), text(&next, "id"));
        let second = handle(&context(
            "GET",
            "/api/trust/entries",
            &cursor,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(second.body["entries"].as_array().unwrap().len(), 6);
        assert_eq!(second.body["next"], Value::Null);

        let mut session = HashMap::new();
        session.insert("session".to_string(), THREAD.to_string());
        let filtered = handle(&context(
            "GET",
            "/api/trust/entries",
            &session,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(filtered.body["entries"].as_array().unwrap().len(), 30);

        let mut other = HashMap::new();
        other.insert("session".to_string(), OTHER_THREAD.to_string());
        let other_page = handle(&context(
            "GET",
            "/api/trust/entries",
            &other,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(other_page.body["entries"].as_array().unwrap().len(), 1);

        let mut partial = HashMap::new();
        partial.insert("at".to_string(), at.clone());
        let bad = handle(&context(
            "GET",
            "/api/trust/entries",
            &partial,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(bad.status, 400);

        let mut unknown = HashMap::new();
        unknown.insert("limit".to_string(), "10".to_string());
        let bad = handle(&context(
            "GET",
            "/api/trust/entries",
            &unknown,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(bad.status, 400);

        let view = handle(&context(
            "GET",
            "/api/trust",
            &query,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(view.body["week"]["things"], 36);
        assert_eq!(view.body["entries"].as_array().unwrap().len(), 30);
        assert!(view.body["next"].is_object());
        assert_eq!(view.body["limit"], Value::Null);
        assert_eq!(view.body["taskUsd"], 5.0);
        let daily = view.body["month"]["daily"].as_array().unwrap();
        let today = now().with_timezone(&crate::util::local_zone()).day() as usize;
        assert_eq!(daily.len(), today);
        assert!(view.body["month"]["spentUsd"].as_f64().unwrap() >= 0.35);
    }

    #[test]
    fn entry_steps_and_command_detail_match_upstream_shapes() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));
        seed_turn(&store);

        let mut query = HashMap::new();
        query.insert("offset".to_string(), "0".to_string());
        let path = format!("/api/trust/entries/{TURN}/steps");
        let reply = handle(&context(
            "GET",
            &path,
            &query,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(reply.body["total"], 4);
        let steps = reply.body["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 4);
        let kinds: BTreeSet<String> = steps.iter().map(|step| text(step, "kind")).collect();
        assert!(kinds.contains("model"));
        assert!(kinds.contains("reply"));
        assert!(kinds.contains("note"));
        assert!(kinds.contains("tool"));
        let model = steps
            .iter()
            .find(|step| text(step, "kind") == "model")
            .unwrap();
        assert_eq!(model["title"], "gpt");
        assert_eq!(model["detail"], "1.6k in · 20 out");
        assert_eq!(model["costUsd"], 0.5);
        let reply_step = steps
            .iter()
            .find(|step| text(step, "kind") == "reply")
            .unwrap();
        let detail = text(reply_step, "detail");
        assert!(!detail.contains("**"));
        assert!(!detail.contains("]("));
        let command_step = steps
            .iter()
            .find(|step| text(step, "kind") == "tool")
            .unwrap();
        assert_eq!(command_step["command"]["command"], "ls -la");
        assert!(command_step["command"].get("output").is_none());

        let mut offset = HashMap::new();
        offset.insert("offset".to_string(), "3".to_string());
        let tail = handle(&context(
            "GET",
            &path,
            &offset,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(tail.body["total"], 4);
        assert_eq!(tail.body["steps"].as_array().unwrap().len(), 1);

        let command_path = format!("/api/trust/commands/{COMMAND}");
        let detail = handle(&context(
            "GET",
            &command_path,
            &HashMap::new(),
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(detail.status, 200, "{:?}", detail.body);
        assert_eq!(detail.body["command"]["command"], "ls -la");
        assert_eq!(detail.body["command"]["state"], "finished");
        assert_eq!(detail.body["command"]["exitCode"], 0);
        assert_eq!(detail.body["command"]["output"], "file.txt");
        assert_eq!(detail.body["command"]["helper"], false);
        assert!(detail.body["command"]["finishedAt"].is_string());

        let missing = format!("/api/trust/entries/{}/steps", uuid());
        let none = handle(&context(
            "GET",
            &missing,
            &HashMap::new(),
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(none.status, 200);
        assert_eq!(none.body["steps"], json!([]));
        assert_eq!(none.body["total"], 0);

        let missing_command = format!("/api/trust/commands/{}", uuid());
        let none = handle(&context(
            "GET",
            &missing_command,
            &HashMap::new(),
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(none.status, 404);

        let foreign = "88888888-8888-4888-8888-888888888888";
        store
            .put(
                TURNS,
                foreign,
                &json!({
                    "id": foreign,
                    "owner": "another-owner",
                    "threadId": OTHER_THREAD,
                    "status": "succeeded",
                    "source": "user",
                    "createdAt": iso_now()
                }),
            )
            .unwrap();
        store
            .put(
                USAGE,
                &uuid(),
                &json!({
                    "id": uuid(),
                    "at": iso_now(),
                    "turnId": foreign,
                    "source": "chat",
                    "provider": "openai",
                    "model": "gpt",
                    "costUsd": 9.0,
                    "status": "succeeded"
                }),
            )
            .unwrap();
        let entries = handle(&context(
            "GET",
            "/api/trust/entries",
            &HashMap::new(),
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(entries.body["entries"].as_array().unwrap().len(), 1);
        assert_eq!(entries.body["entries"][0]["id"], TURN);
    }

    #[test]
    fn work_usage_reports_lanes_models_and_own_model_overrides() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));
        let schedule = "99999999-9999-4999-8999-999999999999";
        let task = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let schedule_model = json!({
            "connectionId": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "modelId": "schedule-model",
            "effort": "high"
        });
        let task_model = json!({
            "connectionId": "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            "modelId": "task-model",
            "effort": "off"
        });
        store
            .put(
                SCHEDULES,
                schedule,
                &json!({ "id": schedule, "title": "Morning", "model": schedule_model }),
            )
            .unwrap();
        store
            .put(
                TASKS,
                task,
                &json!({ "id": task, "title": "Job", "activityKey": "job", "model": task_model }),
            )
            .unwrap();

        let chat_turn = uuid();
        let schedule_turn = uuid();
        let task_turn = uuid();
        store
            .put(
                TURNS,
                &chat_turn,
                &json!({
                    "id": chat_turn,
                    "threadId": THREAD,
                    "sessionId": THREAD,
                    "status": "succeeded",
                    "source": "user",
                    "createdAt": iso(now() - Duration::minutes(3))
                }),
            )
            .unwrap();
        store
            .put(
                TURNS,
                &schedule_turn,
                &json!({
                    "id": schedule_turn,
                    "threadId": schedule,
                    "sessionId": schedule,
                    "scheduleId": schedule,
                    "status": "succeeded",
                    "source": "schedule",
                    "createdAt": iso(now() - Duration::minutes(2))
                }),
            )
            .unwrap();
        store
            .put(
                TURNS,
                &task_turn,
                &json!({
                    "id": task_turn,
                    "threadId": task,
                    "sessionId": task,
                    "taskId": task,
                    "status": "succeeded",
                    "source": "task",
                    "createdAt": iso(now() - Duration::minutes(1))
                }),
            )
            .unwrap();
        for (turn, model, cost, input) in [
            (&chat_turn, "chat-model", 0.1, 100_u64),
            (&schedule_turn, "scheduled", 0.2, 200),
            (&task_turn, "tasked", 0.3, 300),
        ] {
            store
                .put(
                    USAGE,
                    &uuid(),
                    &json!({
                        "id": uuid(),
                        "at": iso_now(),
                        "turnId": turn,
                        "threadId": if turn == &chat_turn { THREAD } else { turn },
                        "source": if turn == &schedule_turn { "schedule" } else { "chat" },
                        "provider": "openai",
                        "model": model,
                        "costUsd": cost,
                        "category": "agent",
                        "inputTokens": input,
                        "outputTokens": 5,
                        "status": "succeeded"
                    }),
                )
                .unwrap();
        }

        let work = handle(&context(
            "GET",
            "/api/usage/work",
            &HashMap::new(),
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(work.status, 200, "{:?}", work.body);
        assert_eq!(work.body["lanes"]["chat"]["input"], 100);
        assert_eq!(work.body["lanes"]["chat"]["agentUsd"], 0.1);
        assert_eq!(work.body["lanes"]["schedule"]["input"], 0);
        assert_eq!(work.body["lanes"]["background"]["input"], 0);
        assert_eq!(work.body["schedules"][schedule]["input"], 200);
        assert_eq!(work.body["tasks"][task]["input"], 300);
        let own = work.body["own"].as_array().unwrap();
        assert_eq!(own.len(), 2);
        let scheduled = own
            .iter()
            .find(|row| text(row, "kind") == "schedule")
            .unwrap();
        assert_eq!(scheduled["schedule"]["modelId"], "schedule-model");
        assert_eq!(scheduled["task"], Value::Null);
        let background = own
            .iter()
            .find(|row| text(row, "kind") == "background")
            .unwrap();
        assert_eq!(background["task"]["modelId"], "task-model");
        for lane in ["chat", "schedule", "background"] {
            assert!(work.body["lanes"][lane]["models"].is_array());
            assert_eq!(work.body["lanes"][lane]["tokensAbove"], json!([]));
            assert!(work.body["lanes"][lane].get("cacheWrite1h").is_some());
        }
    }

    #[test]
    fn limits_validate_input_and_return_the_upstream_payload() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));
        usage_doc(&store, &uuid(), &iso_now(), "chat", THREAD, 30.0, 10, 1);

        let saved = handle(&context(
            "PUT",
            "/api/trust/limit",
            &HashMap::new(),
            json!({ "monthlyUsd": 25 }),
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        assert_eq!(saved.body["limit"]["monthlyUsd"], 25.0);
        assert_eq!(saved.body["limit"]["reached"], true);
        assert_eq!(saved.body["taskUsd"], 5.0);

        let read = handle(&context(
            "GET",
            "/api/trust/limit",
            &HashMap::new(),
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(read.body, saved.body);

        let task = handle(&context(
            "PUT",
            "/api/trust/limit",
            &HashMap::new(),
            json!({ "taskUsd": 2.5 }),
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(task.status, 200);
        assert_eq!(task.body["taskUsd"], 2.5);

        for body in [
            json!({}),
            json!({ "other": 3 }),
            json!({ "monthlyUsd": 0 }),
            json!({ "monthlyUsd": 1.005 }),
            json!({ "preparationUsd": null }),
        ] {
            let rejected = handle(&context(
                "PUT",
                "/api/trust/limit",
                &HashMap::new(),
                body.clone(),
                &store,
                &live,
                &runtime,
            ))
            .expect("handled");
            assert_eq!(rejected.status, 400, "{body}");
        }

        let removed = handle(&context(
            "PUT",
            "/api/trust/limit",
            &HashMap::new(),
            json!({ "monthlyUsd": null }),
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(removed.status, 200);
        assert_eq!(removed.body["limit"], Value::Null);
        assert_eq!(removed.body["taskUsd"], 2.5);
    }

    #[test]
    fn export_streams_csv_with_guardable_cells_and_vault_rows() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));
        seed_turn(&store);
        store
            .put(
                VAULT_ACTIVITY,
                &uuid(),
                &json!({
                    "id": uuid(),
                    "at": iso(now() - Duration::seconds(5)),
                    "action": "session",
                    "origin": "https://www.example.com/inbox",
                    "itemKind": "session",
                    "task": "Open the site",
                    "reason": "owner"
                }),
            )
            .unwrap();

        let mut query = HashMap::new();
        query.insert("session".to_string(), THREAD.to_string());
        let reply = handle(&context(
            "GET",
            "/api/trust/export",
            &query,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(reply.status, 200);
        let (bytes, content_type) = reply.raw.expect("csv");
        assert_eq!(content_type, "text/csv; charset=utf-8");
        let body = String::from_utf8(bytes).unwrap();
        assert!(body.starts_with("\u{feff}Time ("));
        assert!(body.contains(
            "Request,Source,Kind,Step,Detail,Allowed by,Cost (USD),Command,Exit code,State,Output"
        ));
        assert!(body.contains("\"'=SUM(A1) hello, world\""));
        assert!(body.contains("ls -la"));
        assert!(body.contains("file.txt"));
        assert!(!body.contains("Opened a saved session"));
        assert!(body.contains("\r\n"));

        let all = handle(&context(
            "GET",
            "/api/trust/export",
            &HashMap::new(),
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        let (bytes, _) = all.raw.expect("csv");
        let body = String::from_utf8(bytes).unwrap();
        assert!(body.contains("Opened a saved session on example.com"));
        assert!(body.contains("You requested it"));

        let mut bad_date = HashMap::new();
        bad_date.insert("from".to_string(), "2026-1-1".to_string());
        let rejected = handle(&context(
            "GET",
            "/api/trust/export",
            &bad_date,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(rejected.status, 400);

        let mut unknown = HashMap::new();
        unknown.insert("limit".to_string(), "10".to_string());
        let rejected = handle(&context(
            "GET",
            "/api/trust/export",
            &unknown,
            Value::Null,
            &store,
            &live,
            &runtime,
        ))
        .expect("handled");
        assert_eq!(rejected.status, 400);
    }

    #[test]
    fn plan_usage_never_reaches_the_monthly_limit_and_paid_usage_does() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting(LIMIT_SETTING, &json!({ "monthlyUsd": 25 }));
        store
            .put(
                USAGE,
                "plan",
                &json!({ "id": "plan", "at": iso_now(), "costUsd": null, "estimateUsd": 90.0 }),
            )
            .unwrap();
        assert_eq!(monthly_limit_reached(&store), Ok(false));
        test_support::reach_limit(&store);
        assert_eq!(monthly_limit_reached(&store), Ok(true));
    }

    #[test]
    fn a_light_model_counts_as_separate_only_on_another_connection() {
        let store = Store::open_in_memory().unwrap();
        let connection = |id: &str| {
            json!({
                "id": id, "provider": "compatible", "method": "api_key", "label": id,
                "status": "connected", "url": "http://127.0.0.1:9/v1",
                "models": [{ "id": id, "name": id }], "key": "sk-test"
            })
        };
        let models = |light: &str| {
            json!({
                "connections": [connection("chat"), connection("other")],
                "selection": { "connectionId": "chat", "modelId": "chat", "effort": "high" },
                "light": { "connectionId": light, "modelId": light, "effort": "high" },
                "routes": {}
            })
        };
        store.set_setting("models", &models("chat"));
        assert!(!has_separate_light_model(&store));
        store.set_setting("models", &models("other"));
        assert!(has_separate_light_model(&store));
        store.set_setting(
            "models",
            &json!({ "connections": [connection("chat")], "selection": { "connectionId": "chat", "modelId": "chat" }, "routes": {} }),
        );
        assert!(!has_separate_light_model(&store));
    }

    #[test]
    fn a_side_call_uses_the_light_model_when_the_owner_set_one_and_the_chat_model_otherwise() {
        let answering = |text: &'static str| {
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let port = server.server_addr().to_ip().unwrap().port();
            let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = Arc::clone(&hits);
            std::thread::spawn(move || {
                while let Ok(Some(mut request)) =
                    server.recv_timeout(std::time::Duration::from_secs(5))
                {
                    let mut sink = String::new();
                    let _ = std::io::Read::read_to_string(request.as_reader(), &mut sink);
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let reply = json!({ "choices": [{ "message": { "content": text } }] });
                    let header =
                        tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap();
                    let _ = request.respond(
                        tiny_http::Response::from_string(reply.to_string()).with_header(header),
                    );
                }
            });
            (port, hits)
        };
        let (chat_port, chat_hits) = answering("From chat.");
        let (light_port, light_hits) = answering("From light.");
        let store = Arc::new(Store::open_in_memory().unwrap());
        let connection = |id: &str, port: u16| {
            json!({
                "id": id, "provider": "compatible", "method": "api_key", "label": id,
                "status": "connected", "url": format!("http://127.0.0.1:{port}/v1"),
                "models": [{ "id": id, "name": id }], "key": "sk-test"
            })
        };
        store.set_setting(
            "models",
            &json!({
                "connections": [connection("chat", chat_port), connection("light", light_port)],
                "selection": { "connectionId": "chat", "modelId": "chat", "effort": "high" },
                "light": { "connectionId": "light", "modelId": "light", "effort": "high" },
                "routes": {}
            }),
        );
        let live = Arc::new(Live::default());
        let plain = ModelCall::new("memory", "Plain");
        assert_eq!(
            recorded_call(&store, &live, &plain, "s", "i").unwrap(),
            "From chat."
        );
        let side = ModelCall::new("mail_check", "Side").light();
        assert_eq!(
            recorded_call(&store, &live, &side, "s", "i").unwrap(),
            "From light."
        );
        assert_eq!(
            (
                chat_hits.load(std::sync::atomic::Ordering::SeqCst),
                light_hits.load(std::sync::atomic::Ordering::SeqCst)
            ),
            (1, 1)
        );
        let mut state = store.setting("models").unwrap();
        state["light"] = Value::Null;
        store.set_setting("models", &state);
        assert_eq!(
            recorded_call(&store, &live, &side, "s", "i").unwrap(),
            "From chat."
        );

        let program = json!({ "connectionId": "program", "modelId": "kept", "effort": "off" });
        state["connections"].as_array_mut().unwrap().push(json!({
            "id": "program", "provider": crate::opencode::PROVIDER, "method": "program",
            "label": "OpenCode", "status": "connected",
            "models": [{ "id": "kept", "name": "Kept", "keepsData": true }]
        }));
        state["light"] = program.clone();
        state["backups"] = json!([program]);
        store.set_setting("models", &state);
        assert_eq!(
            recorded_call(&store, &live, &side, "s", "i").unwrap(),
            "From chat."
        );
        state["selection"] = program;
        store.set_setting("models", &state);
        assert_eq!(
            recorded_call(&store, &live, &side, "s", "i").unwrap_err(),
            crate::opencode::NOT_HERE
        );
        assert!(store.all("opencode_sessions").is_empty());
    }

    #[test]
    fn a_provider_that_echoes_the_key_back_does_not_put_it_in_the_error() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            while let Ok(Some(request)) = server.recv_timeout(std::time::Duration::from_secs(20)) {
                let sent = request
                    .headers()
                    .iter()
                    .find(|header| {
                        header
                            .field
                            .as_str()
                            .as_str()
                            .eq_ignore_ascii_case("authorization")
                    })
                    .map(|header| header.value.as_str().to_string())
                    .unwrap_or_default();
                let body = json!({ "error": { "message": format!("Invalid API key: {}", sent.trim_start_matches("Bearer ")) } });
                let _ = request.respond(
                    tiny_http::Response::from_string(body.to_string()).with_status_code(401),
                );
            }
        });
        let key = "hk_live_9f8e7d6c5b4a39281706f5e4d3c2b1a0";
        let store = Store::open_in_memory().unwrap();
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "echo", "provider": "compatible", "method": "api_key", "label": "echo",
                    "status": "connected", "url": format!("http://127.0.0.1:{port}/v1"),
                    "models": [{ "id": "echo", "name": "echo" }], "key": key
                }],
                "selection": { "connectionId": "echo", "modelId": "echo", "effort": "high" },
                "routes": {}
            }),
        );
        let live = Live::default();
        let call = ModelCall::new("memory", "Plain");
        let error = recorded_call(&store, &live, &call, "s", "i").unwrap_err();
        assert!(
            !error.contains(key),
            "the provider key is in the error: {error}"
        );
        assert!(error.contains("Invalid API key"), "{error}");
    }

    #[test]
    fn background_work_with_opencode_chosen_and_no_backup_calls_no_other_saved_model() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let store = Store::open_in_memory().unwrap();
        store.set_setting(
            "models",
            &json!({
                "connections": [
                    {
                        "id": "program", "provider": crate::opencode::PROVIDER, "method": "program",
                        "label": "OpenCode", "status": "connected",
                        "models": [{ "id": "opencode/one", "name": "One" }]
                    },
                    {
                        "id": "saved", "provider": "compatible", "method": "api_key", "label": "Saved",
                        "status": "connected", "url": format!("http://127.0.0.1:{port}/v1"),
                        "models": [{ "id": "m", "name": "M" }], "key": "sk-saved"
                    }
                ],
                "selection": { "connectionId": "program", "modelId": "opencode/one", "effort": "off" },
                "backups": [],
                "routes": {}
            }),
        );
        let call = ModelCall::new("memory", "Learn from your messages");
        let error = background_call(&store, &Live::default(), &call, "s", "i").unwrap_err();
        assert_eq!(error, crate::opencode::NOT_HERE);
        assert!(server.try_recv().unwrap().is_none());
    }
}
