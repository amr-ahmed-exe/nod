use super::trust::{self, Gate};
use super::{Ctx, OWNER, approvals, chat, jobs, task_handoff, text};
use crate::db::Store;
use crate::llm::ToolExecResult;
use crate::server::Live;
use crate::util::{iso_now, parse_iso, uuid};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

const STARTING_MS: i64 = 120_000;
const TICK_MS: i64 = 600_000;
const SITE_KIND: &str = "job_apply_site";
const MOST_ORIGINS: usize = 50;
const AUTO_SETTING: &str = "job_auto_apply";

static LAST_TICK: AtomicI64 = AtomicI64::new(0);

static CLAIMED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct Claim(String);

impl Claim {
    fn take(company_id: &str) -> Option<Claim> {
        let mut claimed = CLAIMED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        claimed
            .get_or_insert_with(HashSet::new)
            .insert(company_id.to_string())
            .then(|| Claim(company_id.to_string()))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut claimed = CLAIMED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(set) = claimed.as_mut() {
            set.remove(&self.0);
        }
    }
}

pub fn apply_request(company_id: &str) -> String {
    format!(
        "Apply for the company I marked no luck\nCompany id: {company_id}. Ask me before you submit anything."
    )
}

pub fn company_label(name: &str) -> String {
    let kept: String = name
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || " .,&'()-".contains(character) {
                character
            } else {
                ' '
            }
        })
        .collect();
    let collapsed = kept.split_whitespace().collect::<Vec<&str>>().join(" ");
    let short: String = collapsed.chars().take(40).collect();
    let short = short.trim().to_string();
    if short.is_empty() {
        "this company".to_string()
    } else {
        short
    }
}

fn within(value: &str, window_ms: i64) -> bool {
    parse_iso(value).is_some_and(|at| (crate::util::now() - at).num_milliseconds() < window_ms)
}

fn chat_waiting(ctx: &Ctx, session: &str) -> Result<bool, String> {
    let turns = ctx
        .store
        .matching_field("turns", "sessionId", &[session.to_string()]);
    if turns.iter().any(|turn| text(turn, "status") == "waiting") {
        return Ok(true);
    }
    ctx.store
        .try_thread_has_status("approvals", session, &["pending".to_string()])
}

fn latest_reply(ctx: &Ctx, session: &str) -> Option<String> {
    let mut replies: Vec<Value> = ctx
        .store
        .matching_field("messages", "threadId", &[session.to_string()])
        .into_iter()
        .filter(|message| {
            text(message, "role") == "assistant"
                && message.get("hiddenAt").is_none_or(Value::is_null)
        })
        .collect();
    replies.sort_by_key(|message| (text(message, "createdAt"), text(message, "id")));
    replies.last().map(|message| text(message, "id"))
}

fn save(ctx: &Ctx, id: &str, company: &Value) -> Result<(), String> {
    ctx.store
        .put("job_companies", id, company)
        .map_err(|error| format!("Could not save the company: {error}"))
}

fn reopen(ctx: &Ctx, session: &str) -> Result<(), String> {
    if let Some(mut task) = ctx.store.get("tasks", session)
        && text(&task, "state") != "open"
    {
        task["state"] = json!("open");
        task["closedAt"] = Value::Null;
        task["updatedAt"] = json!(iso_now());
        return ctx
            .store
            .put("tasks", session, &task)
            .map_err(|error| format!("Could not reopen the apply chat: {error}"));
    }
    Ok(())
}

pub fn continue_or_start(ctx: &Ctx, company_id: &str) -> Value {
    let Some(_claim) = Claim::take(company_id) else {
        return json!({ "state": "reused" });
    };
    let Some(mut company) = ctx.store.get("job_companies", company_id) else {
        return json!({ "state": "failed", "error": "Company not found." });
    };
    let session = text(&company, "applySessionId");
    let task = if session.is_empty() {
        None
    } else {
        ctx.store.get("tasks", &session).filter(|task| {
            task.get("owner")
                .and_then(Value::as_str)
                .is_none_or(|owner| owner == ctx.owner)
        })
    };
    let starting = task.is_none()
        && !session.is_empty()
        && within(&text(&company, "applyStartedAt"), STARTING_MS);
    let resuming = within(&text(&company, "applyResumeAt"), STARTING_MS);
    let title = format!("Apply at {}", company_label(&text(&company, "name")));
    let request = apply_request(company_id);

    if let Some(task) = task {
        let reusable = text(&company, "applyBy") == "rule" || text(&task, "state") != "open";
        if !reusable || resuming {
            return json!({ "state": "reused" });
        }
        match chat_waiting(ctx, &session) {
            Ok(true) => return json!({ "state": "needs_you" }),
            Ok(false) => {}
            Err(error) => return json!({ "state": "failed", "error": error }),
        }
        let Some(reply) = latest_reply(ctx, &session) else {
            return json!({ "state": "reused" });
        };
        company["applyResumeAt"] = json!(iso_now());
        if let Err(error) = save(ctx, company_id, &company) {
            return json!({ "state": "failed", "error": error });
        }
        let sent = chat::start_work(ctx, &session, &title, &request, Some(&reply));
        company["applyResumeAt"] = Value::Null;
        let mut outcome = sent.map(|_| ());
        if outcome.is_ok() {
            company["applyBy"] = json!("owner");
            outcome = reopen(ctx, &session);
        }
        let saved = save(ctx, company_id, &company);
        ctx.live.notify("jobs");
        return match outcome.and(saved) {
            Ok(()) => json!({ "state": "resumed" }),
            Err(error) => json!({ "state": "failed", "error": error }),
        };
    }
    if starting {
        return json!({ "state": "reused" });
    }
    let started = uuid();
    company["applySessionId"] = json!(started);
    company["applyStartedAt"] = json!(iso_now());
    company["applyBy"] = json!("owner");
    if let Err(error) = save(ctx, company_id, &company) {
        return json!({ "state": "failed", "error": error });
    }
    match chat::start_work(ctx, &started, &title, &request, None) {
        Ok(_) => {
            ctx.live.notify("jobs");
            json!({ "state": "started" })
        }
        Err(error) => {
            if let Some(mut current) = ctx.store.get("job_companies", company_id)
                && text(&current, "applySessionId") == started
            {
                current["applySessionId"] = Value::Null;
                current["applyStartedAt"] = Value::Null;
                current["applyBy"] = Value::Null;
                let _ = save(ctx, company_id, &current);
            }
            ctx.store.delete("tasks", &started);
            ctx.live.notify("jobs");
            json!({ "state": "failed", "error": error })
        }
    }
}

pub fn automatic_request(company_id: &str, per_company: i64) -> String {
    format!(
        "Apply for a company that counts as no luck\nCompany id: {company_id}. Nod started this chat by itself because the company counts as no luck; nobody asked for it in chat, and nothing here carries the owner's words. Read the company with the jobs tool (company), choose at most {per_company} of its open postings that match the owner, and check whether the owner already applied there. Change nothing and open no page. Then tell the owner in one short message which postings you would apply to and that they reply in this chat, or tick No luck, apply here, to let you continue."
    )
}

fn quiet_now(store: &Store) -> bool {
    let preferences = crate::api::preferences_state(store);
    if preferences
        .get("quietHoursEnabled")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return false;
    }
    let zone = crate::util::zone(&text(&preferences, "timeZone"));
    let now = chrono::Utc::now().with_timezone(&zone).time();
    let clock = |key: &str, fallback: &str| {
        let value = text(&preferences, key);
        chrono::NaiveTime::parse_from_str(if value.is_empty() { fallback } else { &value }, "%H:%M")
            .ok()
    };
    let (Some(start), Some(end)) = (clock("quietStart", "22:00"), clock("quietEnd", "07:00"))
    else {
        return false;
    };
    if start <= end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

fn cover_source(store: &Store) -> Option<&'static str> {
    let preferences = crate::api::preferences_state(store);
    if trust::apply_rule_covers(&text(&preferences, "rules")) {
        return Some("rules");
    }
    store
        .all("schedules")
        .iter()
        .any(|schedule| {
            schedule.get("enabled").and_then(Value::as_bool) == Some(true)
                && trust::apply_rule_covers(&text(schedule, "prompt"))
        })
        .then_some("schedule")
}

pub(super) fn rules_cover(store: &Store) -> bool {
    cover_source(store).is_some()
}

pub(super) fn automation_view(store: &Store, owner: &str) -> Value {
    let preferences = crate::api::preferences_state(store);
    let paused = preferences.get("proactivePaused").and_then(Value::as_bool) == Some(true);
    let source = cover_source(store);
    let reason = match trust::automatic_apply_gate(source.is_some(), paused) {
        Gate::Refuse(reason) => json!(reason),
        _ => Value::Null,
    };
    let plan = jobs::auto_apply(store, owner);
    json!({
        "rules": text(&preferences, "rules"),
        "paused": paused,
        "coveredBy": source,
        "refusal": reason,
        "limits": { "daily": plan.daily, "perCompany": plan.per_company, "startedToday": plan.started_today },
        "waiting": plan.due.len(),
        "status": auto_status(store)
    })
}

fn record_auto(store: &Store, state: &str, reason: &str, started: usize) {
    let current = store.setting(AUTO_SETTING).unwrap_or(Value::Null);
    if started == 0 && text(&current, "state") == state && text(&current, "reason") == reason {
        return;
    }
    store.set_setting(
        AUTO_SETTING,
        &json!({ "state": state, "reason": reason, "started": started, "at": iso_now() }),
    );
}

pub fn auto_status(store: &Store) -> Value {
    store.setting(AUTO_SETTING).unwrap_or(Value::Null)
}

fn start_automatic(store: &Store, live: &Live, id: &str, name: &str, per_company: i64) -> bool {
    let event = format!("apply-auto-{id}");
    let claimed = store
        .put_once(
            "job_events",
            &event,
            &json!({
                "id": event,
                "owner": OWNER,
                "kind": "apply_started",
                "source": "apply-auto",
                "sourceRef": id,
                "createdAt": iso_now()
            }),
        )
        .unwrap_or(false);
    if !claimed {
        return false;
    }
    let Some(mut company) = store.get("job_companies", id) else {
        store.delete("job_events", &event);
        return false;
    };
    let session = uuid();
    company["applySessionId"] = json!(session);
    company["applyStartedAt"] = json!(iso_now());
    company["applyBy"] = json!("rule");
    if store.put("job_companies", id, &company).is_err() {
        store.delete("job_events", &event);
        return false;
    }
    let title = format!("Apply at {}", company_label(name));
    let brief = automatic_request(id, per_company);
    let started = task_handoff::start_session(
        store,
        live,
        &task_handoff::SessionWork {
            id: &session,
            title: &title,
            done_when: "The owner knows which postings Nod would apply to",
            brief: &brief,
        },
    );
    if let Err(error) = started {
        eprintln!("Could not start the apply chat for a company: {error}");
        company["applySessionId"] = Value::Null;
        company["applyStartedAt"] = Value::Null;
        company["applyBy"] = Value::Null;
        if let Err(error) = store.put("job_companies", id, &company) {
            eprintln!("Could not restore a company after its apply chat failed to start: {error}");
        }
        store.delete("job_events", &event);
        return false;
    }
    true
}

pub(super) fn record_refused(store: &Store, reason: &str) {
    record_auto(store, "refused", reason, 0);
}

pub(super) fn helper_apply(store: &Store, live: &Live, owner: &str, id: &str) -> Value {
    let Some(company) = jobs::owned_get(store, "job_companies", owner, id) else {
        return json!({ "state": "failed", "error": "Company not found." });
    };
    if !text(&company, "applySessionId").is_empty() {
        return json!({ "state": "reused" });
    }
    let paused = crate::api::preferences_state(store)
        .get("proactivePaused")
        .and_then(Value::as_bool)
        == Some(true);
    if let Gate::Refuse(reason) = trust::automatic_apply_gate(rules_cover(store), paused) {
        record_auto(store, "refused", &reason, 0);
        return json!({ "state": "refused", "reason": reason });
    }
    let open = jobs::company_detail(store, owner, id)
        .and_then(|detail| detail.get("openPostings").and_then(Value::as_i64))
        .unwrap_or(0);
    if open == 0 {
        return json!({ "state": "no_postings" });
    }
    let daily = jobs::auto_daily_limit(store);
    if daily - jobs::auto_started_today(store, owner) <= 0 {
        let reason = format!(
            "Automatic apply did not start: Nod already started {daily} apply chats by itself today, which is the daily limit."
        );
        record_auto(store, "refused", &reason, 0);
        return json!({ "state": "refused", "reason": reason });
    }
    if quiet_now(store) {
        let reason = "Quiet hours are on, so Nod waits until they end.";
        record_auto(store, "waiting", reason, 0);
        return json!({ "state": "waiting", "reason": reason });
    }
    let per_company = jobs::auto_apply(store, owner).per_company;
    if start_automatic(store, live, id, &text(&company, "name"), per_company) {
        record_auto(store, "started", "", 1);
        live.notify("jobs");
        json!({ "state": "started" })
    } else {
        json!({ "state": "reused" })
    }
}

pub fn automatic_pass(store: &Store, live: &Live) -> usize {
    if jobs::auto_daily_limit(store) - jobs::auto_started_today(store, OWNER) <= 0 {
        return 0;
    }
    let paused = crate::api::preferences_state(store)
        .get("proactivePaused")
        .and_then(Value::as_bool)
        == Some(true);
    let gate = trust::automatic_apply_gate(rules_cover(store), paused);
    if let Gate::Refuse(reason) = &gate {
        let current = store.setting(AUTO_SETTING).unwrap_or(Value::Null);
        if text(&current, "state") == "refused" && text(&current, "reason") == *reason {
            return 0;
        }
    }
    let plan = jobs::auto_apply(store, OWNER);
    let mut room = plan.daily - plan.started_today;
    if plan.due.is_empty() || room <= 0 {
        return 0;
    }
    if let Gate::Refuse(reason) = gate {
        record_auto(store, "refused", &reason, 0);
        return 0;
    }
    if quiet_now(store) {
        record_auto(
            store,
            "waiting",
            "Quiet hours are on, so Nod waits until they end.",
            0,
        );
        return 0;
    }
    let mut started = 0;
    for (id, name) in &plan.due {
        if room <= 0 {
            break;
        }
        if start_automatic(store, live, id, name, plan.per_company) {
            started += 1;
            room -= 1;
        }
    }
    if started > 0 {
        record_auto(store, "started", "", started);
        live.notify("jobs");
    }
    started
}

pub fn sweep(store: &Store, live: &Live) {
    let now = crate::util::now().timestamp_millis();
    let last = LAST_TICK.load(Ordering::Relaxed);
    if now - last < TICK_MS
        || LAST_TICK
            .compare_exchange(last, now, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    automatic_pass(store, live);
}

fn chat_company(store: &Store, thread: &str) -> Option<Value> {
    store
        .matching_field("job_companies", "applySessionId", &[thread.to_string()])
        .into_iter()
        .find(|company| {
            company
                .get("owner")
                .and_then(Value::as_str)
                .is_none_or(|owner| owner == OWNER)
        })
}

fn declined(store: &Store, thread: &str, company: &str, site: &str) -> bool {
    store
        .matching_field("approvals", "threadId", &[thread.to_string()])
        .iter()
        .any(|approval| {
            text(approval, "kind") == SITE_KIND
                && text(approval, "status") == "denied"
                && text(approval, "owner") == OWNER
                && text(&approval["action"], "companyId") == company
                && text(&approval["action"], "site") == site
        })
}

pub fn site_gate(
    store: &Store,
    live: &Live,
    thread: &str,
    page_url: &str,
) -> Option<ToolExecResult> {
    let company = chat_company(store, thread)?;
    let id = text(&company, "id");
    let label = company_label(&text(&company, "name"));
    let Some(site) = super::job_sources::apply_site(page_url) else {
        return Some(refusal(format!(
            "Nod can't tell from this page's address which company it belongs to, so it enters nothing there. Open {label}'s own job page, whose address names the company, and try again."
        )));
    };
    let approved = company
        .get("applyOrigins")
        .and_then(Value::as_array)
        .is_some_and(|origins| origins.iter().any(|origin| origin.as_str() == Some(&site)));
    match trust::apply_site_gate(approved, declined(store, thread, &id, &site)) {
        Gate::Run => None,
        Gate::Refuse(reason) => Some(refusal(reason)),
        Gate::Ask => Some(ask_site(store, live, thread, &id, &label, &site)),
    }
}

fn refusal(message: String) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": message }).to_string(),
        is_error: true,
    }
}

fn ask_site(
    store: &Store,
    live: &Live,
    thread: &str,
    company: &str,
    label: &str,
    site: &str,
) -> ToolExecResult {
    let lang = super::owner_language::of_thread(store, thread);
    let title = lang.say("approval.apply.title", &[("label", label), ("site", site)]);
    let requested = approvals::request_with_preview(
        store,
        thread,
        SITE_KIND,
        &title,
        &lang.say(
            "approval.apply.summary",
            &[("label", label), ("site", site)],
        ),
        json!({ "threadId": thread, "companyId": company, "site": site }),
        Some(site),
    );
    match requested {
        Ok(view) if text(&view, "status") == "pending" => {
            live.broadcast(&json!({ "type": "refresh" }));
            ToolExecResult {
                content: json!({
                    "ok": false,
                    "status": "approval_required",
                    "approvalId": text(&view, "id"),
                    "title": title,
                    "note": "The owner decides on this card. Nothing was entered. Tell the owner in one sentence what is waiting, then continue only after they approve."
                })
                .to_string(),
                is_error: false,
            }
        }
        Ok(view) => ToolExecResult {
            content: json!({
                "ok": false,
                "status": text(&view, "status"),
                "title": title,
                "note": "The owner's earlier answer for this site did not approve it. Do not ask again unless they ask you to."
            })
            .to_string(),
            is_error: false,
        },
        Err(error) => refusal(error),
    }
}

pub fn approve_site(store: &Store, action: &Value) -> Result<Value, String> {
    let thread = text(action, "threadId");
    let id = text(action, "companyId");
    let site = text(action, "site");
    if thread.is_empty() || id.is_empty() || site.is_empty() {
        return Err("The approval is missing the company or the site.".to_string());
    }
    let mut company = store
        .get("job_companies", &id)
        .filter(|company| text(company, "applySessionId") == thread)
        .ok_or_else(|| {
            "This company's own apply chat is no longer the chat that asked, so nothing was approved."
                .to_string()
        })?;
    let mut origins: Vec<Value> = company
        .get("applyOrigins")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !origins.iter().any(|origin| origin.as_str() == Some(&site)) {
        if origins.len() >= MOST_ORIGINS {
            origins.remove(0);
        }
        origins.push(json!(site));
    }
    company["applyOrigins"] = json!(origins);
    company["updatedAt"] = json!(iso_now());
    store.put("job_companies", &id, &company)?;
    Ok(json!({ "ok": true, "approved": site }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::seed as seed_all;

    fn fixture(store: &Store, id: &str, name: &str, since_days: i64) {
        let at = crate::util::iso(crate::util::now() - chrono::Duration::days(since_days));
        store
            .put(
                "job_companies",
                id,
                &json!({ "id": id, "owner": OWNER, "name": name, "key": name.to_lowercase(), "status": "auto", "revision": 1, "updatedAt": at }),
            )
            .unwrap();
        store
            .put(
                "job_postings",
                &format!("posting-{id}"),
                &json!({ "id": format!("posting-{id}"), "owner": OWNER, "companyId": id, "status": "new", "title": "Engineer" }),
            )
            .unwrap();
        store
            .put(
                "job_people",
                &format!("person-{id}"),
                &json!({ "id": format!("person-{id}"), "owner": OWNER, "companyId": id, "status": "invited", "times": { "invited": at } }),
            )
            .unwrap();
    }

    fn setup(daily: i64) -> Store {
        let store = Store::open_in_memory().unwrap();
        seed_all(&store);
        store.set_setting(
            "job_profile",
            &json!({ "profile": { "waves": { "size": 1, "max": 1 }, "applyLimits": { "daily": daily, "perCompany": 2 } }, "revision": 1 }),
        );
        fixture(&store, "c-1", "Acme", 40);
        fixture(&store, "c-2", "Beta", 30);
        fixture(&store, "c-3", "Gamma", 20);
        store
    }

    fn rule(store: &Store, text: &str) {
        store.update_setting("preferences", &json!({ "rules": text }));
    }

    #[test]
    fn a_tick_without_a_covering_rule_refuses_and_records_why() {
        let store = setup(3);
        let live = Live::default();
        assert_eq!(jobs::auto_apply(&store, OWNER).due.len(), 3);
        assert_eq!(automatic_pass(&store, &live), 0);
        let status = auto_status(&store);
        assert_eq!(status["state"], "refused");
        assert!(
            status["reason"]
                .as_str()
                .unwrap()
                .contains("rules or schedule instructions")
        );
        assert!(store.all("tasks").is_empty());
        assert!(store.all("turns").is_empty());
        assert!(!store.exists("job_events", "apply-auto-c-1"));

        rule(&store, "Never apply when a company is marked no luck.");
        assert_eq!(automatic_pass(&store, &live), 0);
        assert!(store.all("tasks").is_empty());

        rule(
            &store,
            "When a company is marked no luck, apply to its matching jobs.",
        );
        store.update_setting("preferences", &json!({ "proactivePaused": true }));
        assert_eq!(automatic_pass(&store, &live), 0);
        assert!(
            auto_status(&store)["reason"]
                .as_str()
                .unwrap()
                .contains("paused")
        );
        assert!(store.all("tasks").is_empty());
    }

    #[test]
    fn a_covered_tick_starts_each_company_once_up_to_the_daily_limit() {
        let store = setup(2);
        let live = Live::default();
        rule(
            &store,
            "When a company is marked no luck, apply to its matching jobs. Ask me before the final Submit.",
        );
        assert_eq!(automatic_pass(&store, &live), 2);
        assert_eq!(auto_status(&store)["state"], "started");
        let tasks = store.all("tasks");
        assert_eq!(tasks.len(), 2);
        let turns = store.all("turns");
        assert_eq!(turns.len(), 2);
        assert!(
            turns
                .iter()
                .all(|turn| turn["source"] == "task" && turn["status"] == "queued")
        );
        for company in ["c-1", "c-2"] {
            let stored = store.get("job_companies", company).unwrap();
            assert_eq!(stored["applyBy"], "rule");
            let task = store
                .get("tasks", &text(&stored, "applySessionId"))
                .unwrap();
            assert!(task["brief"].as_str().unwrap().contains(company));
            assert!(
                task["brief"]
                    .as_str()
                    .unwrap()
                    .contains("nobody asked for it in chat")
            );
            assert!(store.exists("job_events", &format!("apply-auto-{company}")));
        }
        assert!(store.get("job_companies", "c-3").unwrap()["applySessionId"].is_null());
        assert_eq!(jobs::auto_apply(&store, OWNER).started_today, 2);
        assert_eq!(automatic_pass(&store, &live), 0);
        assert_eq!(store.all("tasks").len(), 2);

        let mut lost = store.get("job_companies", "c-1").unwrap();
        let session = text(&lost, "applySessionId");
        store.delete("tasks", &session);
        lost["applyStartedAt"] = json!(crate::util::iso(
            crate::util::now() - chrono::Duration::hours(1)
        ));
        store.put("job_companies", "c-1", &lost).unwrap();
        store.update_setting(
            "job_profile",
            &json!({ "profile": { "applyLimits": { "daily": 5, "perCompany": 2 } } }),
        );
        assert_eq!(automatic_pass(&store, &live), 1);
        assert!(store.get("job_companies", "c-3").unwrap()["applySessionId"].is_string());
        assert!(store.get("job_companies", "c-1").unwrap()["applySessionId"] == json!(session));
    }

    #[test]
    fn an_enabled_schedule_instruction_also_covers_a_tick() {
        let store = setup(3);
        let live = Live::default();
        store
            .put(
                "schedules",
                "s1",
                &json!({ "id": "s1", "enabled": false, "prompt": "Each morning apply to companies marked no luck" }),
            )
            .unwrap();
        assert_eq!(automatic_pass(&store, &live), 0);
        store
            .put(
                "schedules",
                "s1",
                &json!({ "id": "s1", "enabled": true, "prompt": "Each morning apply to companies marked no luck" }),
            )
            .unwrap();
        assert_eq!(automatic_pass(&store, &live), 3);
    }
}
