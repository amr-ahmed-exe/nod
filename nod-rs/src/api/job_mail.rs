use super::{Ctx, Reply};
use crate::db::Store;
use crate::util::{iso_now, parse_iso};
use serde_json::{Value, json};
use std::sync::{Mutex, TryLockError};

const SETTING: &str = "job_mail";
const QUIET_FAILURES_HOURS: i64 = 3;
static CHECKING: Mutex<()> = Mutex::new(());

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    match (ctx.method, ctx.path) {
        ("GET", "/api/jobs/mail") => Some(Reply::ok(view(ctx.store, ctx.owner))),
        ("PUT", "/api/jobs/mail") => Some(put(ctx)),
        ("POST", "/api/jobs/mail/check") => Some(check_now(ctx)),
        _ => follow_up(ctx),
    }
}

fn follow_up(ctx: &Ctx) -> Option<Reply> {
    let id = ctx
        .path
        .strip_prefix("/api/jobs/people/")
        .and_then(|value| value.strip_suffix("/follow-up"))?
        .trim_matches('/');
    if ctx.method != "PUT" {
        return None;
    }
    let id = if is_uuid(id) {
        id.to_ascii_lowercase()
    } else {
        return Some(Reply::error(400, "The person id must be a UUID."));
    };
    let object = match ctx.body.as_object() {
        Some(object) => object,
        None => return Some(Reply::error(400, "The follow-up must be an object.")),
    };
    if let Some(key) = object.keys().find(|key| key.as_str() != "state") {
        return Some(Reply::error(
            400,
            format!("Unexpected field '{key}' in The follow-up."),
        ));
    }
    let Some(state) = object.get("state").and_then(Value::as_str) else {
        return Some(Reply::error(400, "The follow-up needs state."));
    };
    if !matches!(state, "done" | "dismissed") {
        return Some(Reply::error(400, "Choose a valid follow-up state."));
    }
    if let Err((status, message)) = mark_follow_up(ctx.store, ctx.owner, &id, state) {
        return Some(Reply::error(status, message));
    }
    ctx.live.notify("jobs");
    ctx.refresh();
    Some(Reply::ok(json!({ "ok": true })))
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if [8, 13, 18, 23].contains(&index) {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn owned_get(store: &Store, owner: &str, id: &str) -> Option<Value> {
    store
        .get("job_people", id)
        .filter(|person| visible(person, owner))
}

fn visible(doc: &Value, owner: &str) -> bool {
    doc.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|value| value.is_empty() || value == owner)
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn state(store: &Store) -> Value {
    store
        .setting(SETTING)
        .filter(Value::is_object)
        .unwrap_or_else(|| {
            json!({
                "account": Value::Null,
                "scheduleId": Value::Null,
                "revision": 0,
                "offeredAt": Value::Null,
                "run": Value::Null
            })
        })
}

fn accounts(store: &Store, owner: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for app in store.all("apps") {
        if !visible(&app, owner) {
            continue;
        }
        if text_of(&app, "slug") != "gmail" || text_of(&app, "status") != "connected" {
            continue;
        }
        let id = text_of(&app, "connectionId");
        if id.is_empty() || out.iter().any(|entry| text_of(entry, "id") == id) {
            continue;
        }
        let address = [text_of(&app, "accountEmail"), text_of(&app, "accountName")]
            .into_iter()
            .find(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "Gmail".to_string());
        out.push(json!({ "id": id, "address": address }));
    }
    out
}

fn find_account(accounts: &[Value], id: &str) -> Option<Value> {
    accounts
        .iter()
        .find(|entry| text_of(entry, "id") == id)
        .cloned()
}

fn schedule(store: &Store, owner: &str, id: &str) -> Value {
    if id.is_empty() {
        return Value::Null;
    }
    let Some(row) = store.get("schedules", id).filter(|row| visible(row, owner)) else {
        return Value::Null;
    };
    json!({
        "id": text_of(&row, "id"),
        "title": text_of(&row, "title"),
        "enabled": row.get("enabled").and_then(Value::as_bool).unwrap_or(false)
    })
}

fn counts_from(run: &Value) -> Value {
    run.get("counts")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

fn last_run(state: &Value) -> Value {
    let Some(run) = state.get("run").filter(|value| value.is_object()) else {
        return Value::Null;
    };
    let at = text_of(run, "at");
    if at.is_empty() {
        return Value::Null;
    }
    let reasons = run
        .get("reasons")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    json!({ "at": at, "counts": counts_from(run), "reasons": reasons })
}

fn view(store: &Store, owner: &str) -> Value {
    let saved = state(store);
    let accounts = accounts(store, owner);
    let chosen_id = text_of(&saved, "account");
    let chosen = if chosen_id.is_empty() {
        None
    } else {
        find_account(&accounts, &chosen_id)
    };
    let schedule = schedule(store, owner, &text_of(&saved, "scheduleId"));
    let account_gone = !chosen_id.is_empty() && chosen.is_none();
    json!({
        "accounts": accounts,
        "account": chosen.unwrap_or(Value::Null),
        "accountGone": account_gone,
        "schedule": schedule,
        "revision": saved.get("revision").and_then(Value::as_i64).unwrap_or(0),
        "lastRun": last_run(&saved),
        "lastFailure": saved.get("failure").cloned().unwrap_or(Value::Null)
    })
}

const NO_ACCOUNT: (&str, &str) = (
    "job_mail_no_account",
    "Choose your Gmail account in the list above, then check again.",
);
const ACCOUNT_GONE: (&str, &str) = (
    "job_mail_account_gone",
    "This Gmail account is no longer connected. Choose another one above, or reconnect it on the Apps page.",
);
const NO_ADDRESS: (&str, &str) = (
    "job_mail_no_address",
    "Nod can't see this account's email address. Reconnect it on the Apps page, then check again.",
);

fn page_refusal(status: u16, (code, error): (&str, &str)) -> Reply {
    Reply::json(status, json!({ "error": error, "code": code }))
}

fn unusable_account(store: &Store, owner: &str) -> Option<(&'static str, &'static str)> {
    let account = text_of(&state(store), "account");
    if account.is_empty() {
        return Some(NO_ACCOUNT);
    }
    let Some(entry) = find_account(&accounts(store, owner), &account) else {
        return Some(ACCOUNT_GONE);
    };
    super::job_mail_scan::mailbox_key(&text_of(&entry, "address"))
        .is_empty()
        .then_some(NO_ADDRESS)
}

fn put(ctx: &Ctx) -> Reply {
    let Some(object) = ctx.body.as_object() else {
        return Reply::error(400, "Send the job mail settings as an object.");
    };
    const KEYS: [&str; 2] = ["account", "revision"];
    if let Some(key) = object.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Reply::error(400, format!("Unknown job mail field '{key}'."));
    }
    let account = match object.get("account") {
        Some(Value::Null) => None,
        Some(Value::String(value)) => {
            let value = value.trim();
            if value.is_empty() || value.chars().count() > 200 {
                return Reply::error(400, "Choose one of the connected Gmail accounts.");
            }
            Some(value.to_string())
        }
        _ => return Reply::error(400, "Choose one of the connected Gmail accounts."),
    };
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "Send the job mail revision.");
    };
    if revision < 0 {
        return Reply::error(400, "Choose one of the connected Gmail accounts.");
    }
    let mut saved = state(ctx.store);
    let current = saved.get("revision").and_then(Value::as_i64).unwrap_or(0);
    if revision != current {
        return Reply::error(
            409,
            "The job mail settings changed since you loaded them. Reload them, then choose again.",
        );
    }
    if let Some(id) = account.as_deref()
        && find_account(&accounts(ctx.store, ctx.owner), id).is_none()
    {
        return page_refusal(404, ACCOUNT_GONE);
    }
    saved["account"] = account.map_or(Value::Null, |value| json!(value));
    saved["revision"] = json!(current + 1);
    saved["updatedAt"] = json!(iso_now());
    ctx.store.set_setting(SETTING, &saved);
    ctx.live.notify("jobs");
    ctx.refresh();
    Reply::ok(view(ctx.store, ctx.owner))
}

pub(super) fn status_value(store: &Store, owner: &str) -> Value {
    let mut shown = view(store, owner);
    let saved = state(store);
    let invited = !store
        .matching_field("job_people", "owner", &[owner.to_string()])
        .is_empty();
    let offer = shown["schedule"].is_null()
        && text_of(&saved, "offeredAt").is_empty()
        && shown["accounts"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        && invited;
    shown["offer"] = json!(offer);
    let asked = store
        .matching_field("job_people", "owner", &[owner.to_string()])
        .iter()
        .any(|person| super::jobs::person_time(person, "asked").is_some());
    shown["reportOffer"] = json!(text_of(&saved, "reportOfferedAt").is_empty() && asked);
    shown
}

pub(super) fn setup(
    store: &Store,
    owner: &str,
    account: Option<Option<String>>,
    schedule_id: Option<String>,
) -> Result<Value, String> {
    let mut saved = state(store);
    if let Some(Some(id)) = &account
        && find_account(&accounts(store, owner), id).is_none()
    {
        return Err("That isn't one of the owner's connected Gmail accounts. Use an id from mail_status accounts.".to_string());
    }
    if let Some(id) = &schedule_id {
        let Some(row) = store.get("schedules", id).filter(|row| visible(row, owner)) else {
            return Err("No schedule has that id.".to_string());
        };
        if text_of(&row, "cron").is_empty() {
            return Err("The Job mail schedule must be a recurring schedule.".to_string());
        }
        saved["scheduleId"] = json!(id);
        if text_of(&saved, "offeredAt").is_empty() {
            saved["offeredAt"] = json!(iso_now());
        }
    }
    if let Some(account) = account {
        saved["account"] = account.map_or(Value::Null, |value| json!(value));
    }
    let revision = saved.get("revision").and_then(Value::as_i64).unwrap_or(0);
    saved["revision"] = json!(revision + 1);
    saved["updatedAt"] = json!(iso_now());
    store.set_setting(SETTING, &saved);
    Ok(view(store, owner))
}

pub(super) fn offer_made(store: &Store, offer: &str) -> Result<Value, String> {
    let mut saved = state(store);
    let key = match offer {
        "job_mail" => "offeredAt",
        "weekly_report" => "reportOfferedAt",
        _ => return Err("offer must be job_mail or weekly_report.".to_string()),
    };
    if text_of(&saved, key).is_empty() {
        saved[key] = json!(iso_now());
        store.set_setting(SETTING, &saved);
    }
    Ok(json!({ "ok": true }))
}

pub(super) fn mark_follow_up(
    store: &Store,
    owner: &str,
    id: &str,
    state_name: &str,
) -> Result<(), (u16, String)> {
    if !matches!(state_name, "done" | "dismissed") {
        return Err((400, "Choose a valid follow-up state.".to_string()));
    }
    let Some(mut person) = owned_get(store, owner, id) else {
        return Err((404, "Person not found.".to_string()));
    };
    if text_of(&person, "status") != "asked" {
        return Err((
            409,
            "Only someone the owner asked, who hasn't replied yet, has a follow-up.".to_string(),
        ));
    }
    if !text_of(&person, "followUp").is_empty() {
        return Ok(());
    }
    let revision = person.get("revision").and_then(Value::as_i64).unwrap_or(0);
    person["followUp"] = json!(state_name);
    person["followUpAt"] = json!(iso_now());
    person["revision"] = json!(revision + 1);
    person["updatedAt"] = json!(iso_now());
    store
        .put("job_people", id, &person)
        .map_err(|error| (500, error))
}

fn find_array<'a>(value: &'a Value, key: &str, depth: usize) -> Option<&'a Vec<Value>> {
    if depth > 6 {
        return None;
    }
    match value {
        Value::Object(object) => {
            if let Some(Value::Array(items)) = object.get(key) {
                return Some(items);
            }
            object
                .values()
                .find_map(|inner| find_array(inner, key, depth + 1))
        }
        Value::Array(items) => items
            .iter()
            .find_map(|inner| find_array(inner, key, depth + 1)),
        _ => None,
    }
}

fn find_text<'a>(value: &'a Value, key: &str, depth: usize) -> Option<&'a str> {
    if depth > 6 {
        return None;
    }
    match value {
        Value::Object(object) => {
            if let Some(Value::String(text)) = object.get(key)
                && !text.is_empty()
            {
                return Some(text);
            }
            object
                .values()
                .find_map(|inner| find_text(inner, key, depth + 1))
        }
        Value::Array(items) => items
            .iter()
            .find_map(|inner| find_text(inner, key, depth + 1)),
        _ => None,
    }
}

pub(super) fn gmail_page(result: &Value) -> Result<(Vec<Value>, Option<String>), String> {
    let mut documents: Vec<Value> = vec![result.clone()];
    if let Some(parts) = result.get("content").and_then(Value::as_array) {
        for part in parts {
            if let Some(body) = part.get("text").and_then(Value::as_str)
                && let Ok(parsed) = serde_json::from_str::<Value>(body)
            {
                documents.push(parsed);
            }
        }
    }
    for document in &documents {
        if document.get("successful").and_then(Value::as_bool) == Some(false) {
            let reason = document
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Gmail refused the search.");
            return Err(reason.to_string());
        }
    }
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        let reason = documents
            .iter()
            .find_map(|document| find_text(document, "text", 0))
            .unwrap_or("Gmail refused the search.");
        return Err(reason.chars().take(300).collect());
    }
    for document in &documents {
        if let Some(items) = find_array(document, "messages", 0) {
            let token = find_text(document, "nextPageToken", 0).map(str::to_string);
            return Ok((items.clone(), token));
        }
    }
    Ok((Vec::new(), None))
}

fn gmail_reader<'a>(
    store: &'a Store,
    owner: &'a str,
    account: &'a str,
) -> impl Fn(&str, usize) -> Result<Vec<Value>, String> + 'a {
    move |query: &str, max: usize| {
        let app = store
            .matching_field("apps", "slug", &["gmail".to_string()])
            .into_iter()
            .find(|app| {
                visible(app, owner)
                    && text_of(app, "slug") == "gmail"
                    && text_of(app, "status") == "connected"
                    && text_of(app, "connectionId") == account
            })
            .ok_or_else(|| "That Gmail account is no longer connected.".to_string())?;
        let app_id = text_of(&app, "id");
        let mut messages: Vec<Value> = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..6 {
            let wanted = (max - messages.len()).min(50);
            let mut input = json!({
                "user_id": "me",
                "query": query,
                "max_results": wanted,
                "include_spam_trash": false,
                "verbose": true,
                "include_payload": true
            });
            if let Some(page) = &token {
                input["page_token"] = json!(page);
            }
            let result =
                super::apps::call_connected_mcp_tool(store, &app_id, "GMAIL_FETCH_EMAILS", input)?;
            let (page, next) = gmail_page(&result)?;
            let empty = page.is_empty();
            messages.extend(page);
            token = next;
            if token.is_none() || empty || messages.len() >= max {
                break;
            }
        }
        messages.truncate(max);
        Ok(messages)
    }
}

fn check_now(ctx: &Ctx) -> Reply {
    let _held = match CHECKING.try_lock() {
        Ok(held) => held,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {
            drop(checking());
            return Reply::ok(view(ctx.store, ctx.owner));
        }
    };
    if let Some(refusal) = unusable_account(ctx.store, ctx.owner) {
        return page_refusal(409, refusal);
    }
    let run = crate::util::uuid();
    match check_mail(ctx.store, ctx.live, ctx.owner, &run, false, None) {
        Ok(_) => {
            ctx.refresh();
            Reply::ok(view(ctx.store, ctx.owner))
        }
        Err((status, message)) => Reply::error(status, message),
    }
}

fn checking() -> std::sync::MutexGuard<'static, ()> {
    CHECKING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn run_match(
    store: &Store,
    live: &crate::server::Live,
    owner: &str,
    turn_id: &str,
    owner_started: bool,
    schedule_id: Option<&str>,
) -> Result<Value, String> {
    let saved = state(store);
    let own_schedule = schedule_id.is_some_and(|id| text_of(&saved, "scheduleId") == id);
    if !owner_started && !own_schedule {
        return Err("Only work started by an owner message, or a run of the owner's own Job mail schedule, can apply job mail to the records.".to_string());
    }
    let _held = checking();
    check_mail(store, live, owner, turn_id, schedule_id.is_some(), None)
        .map_err(|(_, message)| message)
}

fn check_mail(
    store: &Store,
    live: &crate::server::Live,
    owner: &str,
    turn_id: &str,
    scheduled: bool,
    reader: Option<&super::job_mail_scan::MailReader>,
) -> Result<Value, (u16, String)> {
    let saved = state(store);
    let account = text_of(&saved, "account");
    if account.is_empty() {
        return Err((409, "The owner hasn't chosen the Gmail account linked to their LinkedIn. Ask them which one it is, or to choose it on the Sources tab of the Jobs page, and save it with mail_setup {account}.".to_string()));
    }
    let Some(address) =
        find_account(&accounts(store, owner), &account).map(|entry| text_of(&entry, "address"))
    else {
        return Err((409, "The chosen Gmail account is no longer connected. Ask the owner to choose another with mail_setup {account}.".to_string()));
    };
    let run = saved.get("run").cloned().unwrap_or(Value::Null);
    let scan_state = super::job_mail_scan::ScanState {
        run_at: Some(text_of(&run, "at")).filter(|value| !value.is_empty()),
        retry_from: Some(text_of(&run, "retryFrom")).filter(|value| !value.is_empty()),
    };
    let connected = gmail_reader(store, owner, &account);
    let label = |mail: &super::job_mail_scan::Mail, company: &str| {
        label_mail(store, live, turn_id, mail, company)
    };
    let output = super::job_mail_scan::scan(
        store,
        owner,
        &scan_state,
        &address,
        reader.unwrap_or(&connected),
        &label,
    )
    .map_err(|error| (502, unread(store, live, &error, scheduled)))?;
    let mut updated = state(store);
    updated["run"] = output.run;
    updated["failure"] = Value::Null;
    store.set_setting(SETTING, &updated);
    super::job_events::prune(store, owner);
    ping(store, live, &output.notices);
    live.notify("jobs");
    Ok(output.result)
}

fn unread(store: &Store, live: &crate::server::Live, error: &str, scheduled: bool) -> String {
    let reason = super::schedules::redact_failure(error);
    let at = iso_now();
    let mut saved = state(store);
    let earlier = &saved["failure"];
    let since = [text_of(earlier, "since"), text_of(earlier, "at")]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or_else(|| at.clone());
    let told = earlier["told"] == json!(true);
    let lasting = parse_iso(&at)
        .zip(parse_iso(&since))
        .is_some_and(|(now, start)| now - start >= chrono::Duration::hours(QUIET_FAILURES_HOURS));
    let tell = scheduled && !told && lasting;
    saved["failure"] = json!({ "at": at, "reason": reason, "since": since, "told": tell || told });
    store.set_setting(SETTING, &saved);
    live.notify("jobs");
    if !scheduled {
        return reason;
    }
    let next = if tell {
        format!(
            "Job mail has failed since {since}, so tell the owner once, in one short message, with this reason."
        )
    } else {
        "Don't message the owner about it: finish the run without a message.".to_string()
    };
    format!("{reason} Nothing is lost: the next run reads the same mail again. {next}")
}

const MOST_PINGS: usize = 5;

fn ping(store: &Store, live: &crate::server::Live, notices: &[String]) {
    let Some(bot) = super::bots::main_bot(store) else {
        return;
    };
    let thread = text_of(&bot, "threadId");
    if thread.is_empty() {
        return;
    }
    let mut lines: Vec<String> = notices.iter().take(MOST_PINGS).cloned().collect();
    if notices.len() > MOST_PINGS {
        lines.push(super::owner_language::of_thread(store, &thread).say_n(
            "jobmail.more",
            notices.len() - MOST_PINGS,
            &[],
        ));
    }
    for body in lines {
        let id = crate::util::uuid();
        let message = json!({
            "id": id,
            "owner": crate::api::OWNER,
            "threadId": thread,
            "botId": text_of(&bot, "id"),
            "botName": text_of(&bot, "name"),
            "botRole": text_of(&bot, "role"),
            "role": "assistant",
            "text": body,
            "processSteps": [],
            "jobNotice": true,
            "createdAt": crate::util::iso_now(),
            "attachments": [],
            "reaction": Value::Null
        });
        match store.put("messages", &id, &message) {
            Ok(_) => super::channels::queue_proactive(store, &id, &body),
            Err(error) => eprintln!("Could not save a job notice for the owner: {error}"),
        }
    }
    if !notices.is_empty() {
        live.broadcast(&json!({ "type": "refresh" }));
    }
}

fn label_mail(
    store: &Store,
    live: &crate::server::Live,
    turn_id: &str,
    mail: &super::job_mail_scan::Mail,
    company: &str,
) -> super::job_mail_scan::Label {
    use super::job_mail_scan::Label;
    if store.exists("stopped-turns", turn_id) {
        return Label::Retry("the run was stopped".to_string());
    }
    let email = super::mail_screen::Email {
        from: mail.address.clone(),
        subject: mail.subject.clone(),
        text: mail.text.clone(),
    };
    match super::mail_screen::check_with_model(store, live, turn_id, std::slice::from_ref(&email))
        .into_iter()
        .next()
    {
        Some(super::mail_screen::Verdict::Plain) => {}
        Some(super::mail_screen::Verdict::Secret) => {
            return Label::Done {
                label: "unrelated".to_string(),
                note: Some("Skipped because the mail is for signing in.".to_string()),
            };
        }
        Some(super::mail_screen::Verdict::Unchecked(reason)) => {
            return Label::Retry(format!("the sign-in check could not run ({reason})"));
        }
        None => return Label::Retry("the sign-in check returned no answer".to_string()),
    }
    let call = super::usage::ModelCall {
        turn_id: Some(turn_id),
        ..super::usage::ModelCall::new("job", "Job mail")
    };
    match super::usage::background_call(
        store,
        live,
        &call,
        super::job_mail_scan::LABEL_INSTRUCTIONS,
        &super::job_mail_scan::label_input(mail, company),
    ) {
        Ok(reply) => match super::job_mail_scan::parse_label(&reply) {
            Some(label) => Label::Done { label, note: None },
            None => Label::Done {
                label: "other".to_string(),
                note: Some("Labelled other because the model's label wasn't interview, rejection, other or unrelated.".to_string()),
            },
        },
        Err(error) if error == crate::llm::DEMO => Label::Done {
            label: "other".to_string(),
            note: Some("Labelled other because no model is connected.".to_string()),
        },
        Err(error) => {
            let detail: String = super::schedules::redact_failure(&error)
                .chars()
                .take(200)
                .collect();
            Label::Retry(format!("the model couldn't label it ({detail})"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SETTING;
    use crate::api::{Ctx, Reply, dispatch, seed};
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use crate::util::iso_now;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn app(store: &Store, id: &str, slug: &str, status: &str, name: &str) {
        store
            .put(
                "apps",
                id,
                &json!({
                    "id": id,
                    "connectionId": id,
                    "slug": slug,
                    "status": status,
                    "accountName": name
                }),
            )
            .unwrap();
    }

    fn send(store: &Arc<Store>, method: &str, body: Value) -> Reply {
        send_as(store, "owner-test", method, "/api/jobs/mail", body)
    }

    fn send_as(store: &Arc<Store>, owner: &str, method: &str, path: &str, body: Value) -> Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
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
            owner,
        })
    }

    #[test]
    fn the_mail_page_starts_with_no_account_or_schedule() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let reply = send(&store, "GET", Value::Null);
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(
            reply.body,
            json!({
                "accounts": [],
                "account": null,
                "accountGone": false,
                "schedule": null,
                "revision": 0,
                "lastRun": null,
                "lastFailure": null
            })
        );
    }

    #[test]
    fn only_connected_gmail_accounts_are_listed() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        app(&store, "g1", "gmail", "connected", "owner@example.com");
        app(&store, "g2", "gmail", "disconnected", "old@example.com");
        app(&store, "o1", "outlook", "connected", "owner@outlook.com");
        let reply = send(&store, "GET", Value::Null);
        assert_eq!(
            reply.body["accounts"],
            json!([{ "id": "g1", "address": "owner@example.com" }])
        );
        assert_eq!(reply.body["account"], Value::Null);
        assert_eq!(reply.body["accountGone"], json!(false));
    }

    #[test]
    fn choosing_an_account_is_revision_checked() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        app(&store, "g1", "gmail", "connected", "one@example.com");
        app(&store, "g2", "gmail", "connected", "two@example.com");
        let first = send(&store, "PUT", json!({ "account": "g2", "revision": 0 }));
        assert_eq!(first.status, 200, "{:?}", first.body);
        assert_eq!(first.body["account"]["id"], json!("g2"));
        assert_eq!(first.body["revision"], json!(1));
        let shown = send(&store, "GET", Value::Null);
        assert_eq!(shown.body["account"]["address"], json!("two@example.com"));

        let stale = send(&store, "PUT", json!({ "account": "g1", "revision": 0 }));
        assert_eq!(stale.status, 409);
        let missing = send(&store, "PUT", json!({ "account": "gone", "revision": 1 }));
        assert_eq!(missing.status, 404);
        let cleared = send(&store, "PUT", json!({ "account": null, "revision": 1 }));
        assert_eq!(cleared.status, 200);
        assert_eq!(cleared.body["account"], Value::Null);
        assert_eq!(cleared.body["revision"], json!(2));
    }

    #[test]
    fn malformed_account_changes_are_refused() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        for body in [
            json!({ "account": "", "revision": 0 }),
            json!({ "account": "g1" }),
            json!({ "account": "g1", "revision": -1 }),
            json!({ "account": "g1", "revision": 0, "extra": true }),
            json!([]),
        ] {
            assert_eq!(send(&store, "PUT", body).status, 400);
        }
    }

    #[test]
    fn the_mail_page_reports_the_schedule_and_the_last_run() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        store
            .put(
                "schedules",
                "s1",
                &json!({
                    "id": "s1",
                    "title": "Job mail",
                    "kind": "recurring",
                    "enabled": true
                }),
            )
            .unwrap();
        store.set_setting(
            SETTING,
            &json!({
                "account": "gone",
                "scheduleId": "s1",
                "revision": 4,
                "run": {
                    "at": iso_now(),
                    "counts": { "emails": 2, "accepted": 1 },
                    "reasons": ["Two LinkedIn accept emails."]
                }
            }),
        );
        let reply = send(&store, "GET", Value::Null);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body["account"], Value::Null);
        assert_eq!(reply.body["accountGone"], json!(true));
        assert_eq!(reply.body["revision"], json!(4));
        assert_eq!(
            reply.body["schedule"],
            json!({ "id": "s1", "title": "Job mail", "enabled": true })
        );
        assert_eq!(reply.body["lastRun"]["counts"]["accepted"], json!(1));
        assert_eq!(
            reply.body["lastRun"]["reasons"],
            json!(["Two LinkedIn accept emails."])
        );
    }

    #[test]
    fn mail_accounts_and_schedules_are_owner_scoped() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        store
            .put(
                "apps",
                "foreign",
                &json!({
                    "id": "foreign",
                    "connectionId": "foreign",
                    "slug": "gmail",
                    "status": "connected",
                    "accountName": "other@example.com",
                    "owner": "someone-else"
                }),
            )
            .unwrap();
        store
            .put(
                "schedules",
                "s-foreign",
                &json!({
                    "id": "s-foreign",
                    "title": "Theirs",
                    "kind": "recurring",
                    "enabled": true,
                    "owner": "someone-else"
                }),
            )
            .unwrap();
        store.set_setting(
            SETTING,
            &json!({
                "account": "foreign",
                "scheduleId": "s-foreign",
                "revision": 2,
                "run": Value::Null
            }),
        );
        let reply = send(&store, "GET", Value::Null);
        assert_eq!(reply.body["accounts"], json!([]));
        assert_eq!(reply.body["account"], Value::Null);
        assert_eq!(reply.body["accountGone"], json!(true));
        assert_eq!(reply.body["schedule"], Value::Null);
    }

    #[test]
    fn the_page_is_told_what_to_do_there_and_never_what_the_model_would() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let told = |reply: Reply, code: &str| {
            assert_eq!(reply.body["code"], json!(code), "{}", reply.body);
            let words = reply.body["error"].as_str().unwrap();
            assert!(
                words.contains("above") || words.contains("Apps page"),
                "{words}"
            );
            for model_only in ["mail_setup", "mail_status", "Ask ", "owner"] {
                assert!(!words.contains(model_only), "{words}");
            }
        };
        let check_now = || {
            send_as(
                &store,
                "owner-test",
                "POST",
                "/api/jobs/mail/check",
                Value::Null,
            )
        };
        told(check_now(), "job_mail_no_account");
        told(
            send(&store, "PUT", json!({ "account": "gone", "revision": 0 })),
            "job_mail_account_gone",
        );
        app(&store, "g2", "gmail", "connected", "Sam Example");
        super::setup(&store, "owner-test", Some(Some("g2".to_string())), None).unwrap();
        told(check_now(), "job_mail_no_address");
        app(&store, "g2", "gmail", "disconnected", "Sam Example");
        told(check_now(), "job_mail_account_gone");
    }

    #[test]
    fn follow_up_needs_an_asked_person_and_keeps_its_revision() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        store
            .put(
                "job_people",
                "40000000-0000-4000-8000-000000000009",
                &json!({
                    "id": "40000000-0000-4000-8000-000000000009",
                    "owner": "owner-test",
                    "companyId": "30000000-0000-4000-8000-000000000009",
                    "profileKey": "ada",
                    "status": "asked",
                    "revision": 3
                }),
            )
            .unwrap();
        let done = send_as(
            &store,
            "owner-test",
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000009/follow-up",
            json!({ "state": "done" }),
        );
        assert_eq!(done.status, 200, "{:?}", done.body);
        let person = store
            .get("job_people", "40000000-0000-4000-8000-000000000009")
            .unwrap();
        assert_eq!(person["followUp"], json!("done"));
        assert_eq!(person["revision"], json!(4));

        let repeated = send_as(
            &store,
            "owner-test",
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000009/follow-up",
            json!({ "state": "dismissed" }),
        );
        assert_eq!(repeated.status, 200);
        assert_eq!(
            store
                .get("job_people", "40000000-0000-4000-8000-000000000009")
                .unwrap()["followUp"],
            json!("done")
        );

        store
            .put(
                "job_people",
                "40000000-0000-4000-8000-000000000010",
                &json!({
                    "id": "40000000-0000-4000-8000-000000000010",
                    "owner": "owner-test",
                    "companyId": "30000000-0000-4000-8000-000000000009",
                    "profileKey": "grace",
                    "status": "accepted",
                    "revision": 1
                }),
            )
            .unwrap();
        let refused = send_as(
            &store,
            "owner-test",
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000010/follow-up",
            json!({ "state": "done" }),
        );
        assert_eq!(refused.status, 409);

        let foreign = send_as(
            &store,
            "someone-else",
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000009/follow-up",
            json!({ "state": "done" }),
        );
        assert_eq!(foreign.status, 404);

        let bad_state = send_as(
            &store,
            "owner-test",
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000009/follow-up",
            json!({ "state": "later" }),
        );
        assert_eq!(bad_state.status, 400);
    }

    #[test]
    fn a_failed_check_says_why_until_one_works_and_only_a_lasting_one_is_worth_a_message() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        app(&store, "g1", "gmail", "connected", "me@gmail.com");
        let unchosen = send_as(
            &store,
            "owner-test",
            "POST",
            "/api/jobs/mail/check",
            Value::Null,
        );
        assert_eq!(unchosen.status, 409);
        assert_eq!(
            send(&store, "PUT", json!({ "account": "g1", "revision": 0 })).status,
            200
        );
        let failed = send_as(
            &store,
            "owner-test",
            "POST",
            "/api/jobs/mail/check",
            Value::Null,
        );
        assert_eq!(failed.status, 502, "{:?}", failed.body);
        let live = Live::default();
        let down = |_: &str, _: usize| Err("Gmail answered with HTTP 503.".to_string());
        let works = |_: &str, _: usize| Ok(Vec::new());
        let check = |scheduled, reader: &super::super::job_mail_scan::MailReader| {
            super::check_mail(&store, &live, "owner-test", "run", scheduled, Some(reader))
        };
        let shown = || send(&store, "GET", Value::Null).body["lastFailure"].clone();
        assert!(
            shown()["reason"]
                .as_str()
                .is_some_and(|reason| !reason.is_empty())
        );
        let (_, quiet) = check(true, &down).unwrap_err();
        assert!(quiet.contains("HTTP 503"), "{quiet}");
        assert!(quiet.contains("Don't message the owner"), "{quiet}");
        assert!(shown()["reason"].as_str().unwrap().contains("HTTP 503"));
        let mut saved = store.setting(SETTING).unwrap();
        saved["failure"]["since"] = json!("2020-01-01T00:00:00.000Z");
        store.set_setting(SETTING, &saved);
        let (_, told) = check(true, &down).unwrap_err();
        assert!(told.contains("tell the owner once"), "{told}");
        let (_, again) = check(true, &down).unwrap_err();
        assert!(again.contains("Don't message the owner"), "{again}");
        let (_, owner_asked) = check(false, &down).unwrap_err();
        assert!(!owner_asked.contains("message the owner"), "{owner_asked}");
        let empty = check(true, &works).expect("a mailbox without job mail is an empty check");
        assert_eq!(empty["counts"]["emails"], json!(0));
        assert_eq!(shown(), Value::Null);
        assert!(send(&store, "GET", Value::Null).body["lastRun"].is_object());
    }

    #[test]
    fn waiting_accepts_are_picked_or_dismissed_one_at_a_time_and_stay_with_their_owner() {
        use super::super::job_accepts;
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let person = |id: &str, name: &str, status: &str| {
            let record = json!({
                "id": id, "owner": "owner-test", "companyId": "c1", "profileKey": id,
                "name": name, "status": status, "revision": 1,
                "times": { "invited": "2026-01-01T00:00:00.000Z" }
            });
            store.put("job_people", id, &record).unwrap();
        };
        person("sam", "Sam Example", "invited");
        person("kim", "Kim Example", "asked");
        let ago = |days: i64| crate::util::iso(chrono::Utc::now() - chrono::Duration::days(days));
        for (id, name, days) in [
            ("a1", "Samuel Example", 1),
            ("a2", "Samuel Example", 2),
            ("old", "Ada Example", 40),
        ] {
            job_accepts::keep_accept(&store, "owner-test", id, name, &ago(days), &[]);
        }
        let ids = |reply: &Reply| -> Vec<String> {
            reply.body["accepts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|accept| super::text_of(accept, "id"))
                .collect()
        };
        let call = |owner: &str, method: &str, path: &str, body: Value| {
            send_as(&store, owner, method, path, body)
        };
        let shown = call("owner-test", "GET", "/api/jobs/accepts", Value::Null);
        assert_eq!(ids(&shown), ["a1", "a2"]);
        assert_eq!(shown.body["people"].as_array().unwrap().len(), 1);
        let foreign = call(
            "someone-else",
            "POST",
            "/api/jobs/accepts/a1",
            json!({ "personId": "sam" }),
        );
        assert_eq!(foreign.status, 404);
        let gone = call(
            "someone-else",
            "DELETE",
            "/api/jobs/accepts/a1",
            Value::Null,
        );
        assert_eq!(gone.status, 404);
        let taken = call(
            "owner-test",
            "POST",
            "/api/jobs/accepts/a1",
            json!({ "personId": "kim" }),
        );
        assert_eq!(taken.status, 409, "{:?}", taken.body);
        assert!(super::text_of(&taken.body, "error").starts_with("Kim Example is already asked"));
        let picked = call(
            "owner-test",
            "POST",
            "/api/jobs/accepts/a1",
            json!({ "personId": "sam" }),
        );
        assert_eq!(picked.status, 200, "{:?}", picked.body);
        assert_eq!(ids(&picked), ["a2"]);
        let sam = store.get("job_people", "sam").unwrap();
        assert_eq!(sam["status"], json!("accepted"));
        assert!(super::text_of(&sam["times"], "accepted") < ago(0));
        let dismissed = call("owner-test", "DELETE", "/api/jobs/accepts/a2", Value::Null);
        assert!(ids(&dismissed).is_empty());

        let twin = "40000000-0000-4000-8000-000000000021";
        person(twin, "Twin Example", "invited");
        for (id, days) in [("earlier", 3), ("latest", 1)] {
            job_accepts::keep_accept(&store, "owner-test", id, "Twin", &ago(days), &[]);
        }
        let marked = call(
            "owner-test",
            "PATCH",
            &format!("/api/jobs/people/{twin}"),
            json!({ "status": "accepted", "revision": 1 }),
        );
        assert_eq!(marked.status, 200, "{:?}", marked.body);
        let left = call("owner-test", "GET", "/api/jobs/accepts", Value::Null);
        assert_eq!(ids(&left), ["earlier"]);
    }

    #[test]
    fn pings_reach_the_main_chat_and_are_capped() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let live = Live::default();
        let notices: Vec<String> = (0..8)
            .map(|index| format!("Person {index} (Acme) accepted your LinkedIn invitation."))
            .collect();
        super::ping(&store, &live, &notices);
        let thread = super::text_of(&super::super::bots::main_bot(&store).unwrap(), "threadId");
        let sent: Vec<Value> = store
            .matching_field("messages", "threadId", &[thread])
            .into_iter()
            .filter(|message| message["jobNotice"] == json!(true))
            .collect();
        assert_eq!(sent.len(), super::MOST_PINGS + 1);
        assert!(
            sent.iter()
                .all(|message| message["role"] == json!("assistant"))
        );
        assert!(
            sent.iter()
                .any(|message| super::text_of(message, "text").starts_with("3 more accepts"))
        );
        super::ping(&store, &live, &[]);
        assert_eq!(
            store
                .all("messages")
                .iter()
                .filter(|m| m["jobNotice"] == json!(true))
                .count(),
            sent.len()
        );
    }
}
