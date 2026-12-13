use super::{Ctx, chat, text};
use crate::util::{iso_now, parse_iso, uuid};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Mutex;

const STARTING_MS: i64 = 120_000;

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
