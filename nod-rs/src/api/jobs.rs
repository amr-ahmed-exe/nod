use super::job_openings::{self, OpeningInputs};
use super::{Ctx, Reply, preferences_state, text};
use super::{job_companies, job_postings};
use crate::db::Store;
use crate::util::{iso_now, parse_iso, uuid};
use chrono::{Duration, TimeZone, Timelike, Utc};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::thread;

pub(super) mod ops;

const CV_FOLDER: &str = "shared/career-ops";
const CV_MIME_PDF: &str = "application/pdf";
const CV_MIME_DOCX: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const KEPT_REVISIONS: usize = 20;
const DAY_MS: i64 = 86_400_000;
const MOST_LISTED: i64 = 100_000;
const CV_TEXT_CHARS: usize = 200_000;
const CV_CONVERSION_PROMPT: &str = "Convert the CV below into clean Markdown for the owner's job search. Preserve every fact, date, role, employer, skill, contact detail and link. Do not invent, summarize away or omit anything. Return only Markdown, without a code fence or commentary.";
const JOB_PLACEHOLDERS: &[&str] = &[
    "greeting",
    "first_name",
    "company",
    "programme",
    "track",
    "role",
    "my_name",
    "my_intro",
];
pub(super) const SWITCH_KEYS: [&str; 3] = ["scan", "scan:full", "email"];
const PERSON_STATUSES: [&str; 6] = [
    "invited", "accepted", "asked", "replied", "referred", "declined",
];
pub(super) const COMPANY_FILTERS: [&str; 7] = [
    "all",
    "waiting",
    "to_ask",
    "asked",
    "replied",
    "next_wave",
    "no_luck",
];
const POSTING_STATUSES: [&str; 4] = ["new", "shortlisted", "skipped", "applied"];

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    match (ctx.method, ctx.path) {
        ("GET", "/api/jobs/setup") => Some(setup(ctx)),
        ("GET", "/api/jobs/cvs") => Some(cvs(ctx)),
        ("POST", "/api/jobs/cvs") => Some(upload_cv(ctx)),
        ("GET", "/api/jobs/profile") => Some(profile(ctx)),
        ("GET", "/api/jobs/automation") => Some(Reply::ok(super::job_apply::automation_view(
            ctx.store, ctx.owner,
        ))),
        ("PUT", "/api/jobs/profile") | ("POST", "/api/jobs/profile") => Some(update_profile(ctx)),
        ("GET", "/api/jobs/profile/revisions") => Some(profile_revisions(ctx)),
        ("GET", "/api/jobs/templates") => Some(templates(ctx)),
        ("PUT", "/api/jobs/templates") | ("POST", "/api/jobs/templates") => {
            Some(update_templates(ctx))
        }
        ("GET", "/api/jobs/companies") => Some(list_companies(ctx)),
        ("GET", "/api/jobs/postings") => Some(list_postings(ctx)),
        ("GET", "/api/jobs/sources") => Some(list_sources(ctx)),
        ("POST", "/api/jobs/sources/telegram") => Some(add_telegram_channel(ctx)),
        _ => dispatch_dynamic(ctx),
    }
}

fn dispatch_dynamic(ctx: &Ctx) -> Option<Reply> {
    if let Some(rev) = ctx
        .path
        .strip_prefix("/api/jobs/profile/revisions/")
        .and_then(|value| value.strip_suffix("/restore"))
        && ctx.method == "POST"
    {
        return Some(restore_profile_revision(ctx, rev.trim_matches('/')));
    }

    if let Some(rest) = ctx.path.strip_prefix("/api/jobs/cvs/") {
        return Some(cv_by_id(ctx, rest));
    }

    if let Some(rest) = ctx.path.strip_prefix("/api/jobs/companies/") {
        let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
        return match (ctx.method, parts.as_slice()) {
            ("GET", [id]) => Some(get_company(ctx, id)),
            ("PUT", [id, "no-luck"]) => Some(set_company_no_luck(ctx, id)),
            ("POST", [id, "no-luck"]) => Some(set_company_no_luck(ctx, id)),
            ("PUT", [id, "opening"]) => Some(set_company_opening(ctx, id)),
            _ => None,
        };
    }

    if let Some(rest) = ctx.path.strip_prefix("/api/jobs/people/") {
        let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
        return match (ctx.method, parts.as_slice()) {
            ("PATCH", [id]) => Some(update_person(ctx, id, true)),
            ("POST", [id, "draft"]) => Some(remake_person_draft(ctx, id)),
            ("PUT", [id, "draft"]) => Some(save_person_draft(ctx, id)),
            _ => None,
        };
    }

    if let Some(rest) = ctx.path.strip_prefix("/api/jobs/postings/") {
        let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
        return match (ctx.method, parts.as_slice()) {
            ("GET", [id]) => Some(get_posting(ctx, id)),
            ("PATCH", [id]) => Some(update_posting(ctx, id)),
            _ => None,
        };
    }

    if let Some(name) = ctx.path.strip_prefix("/api/jobs/sources/telegram/") {
        let name = crate::util::percent_decode(name.trim_matches('/'));
        return match ctx.method {
            "PATCH" => Some(update_telegram_channel(ctx, &name)),
            "DELETE" => Some(delete_telegram_channel(ctx, &name)),
            _ => None,
        };
    }

    if let Some(key) = ctx.path.strip_prefix("/api/jobs/sources/switches/")
        && ctx.method == "PUT"
    {
        return Some(update_source_switch(
            ctx,
            &crate::util::percent_decode(key.trim_matches('/')),
        ));
    }

    None
}

fn notify_jobs(ctx: &Ctx) {
    ctx.live.notify("jobs");
    ctx.refresh();
}

fn markdown_from_reply(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_open = trimmed
        .strip_prefix("```markdown")
        .or_else(|| trimmed.strip_prefix("```md"))
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed)
        .trim_start();
    let without_close = without_open
        .strip_suffix("```")
        .unwrap_or(without_open)
        .trim_end();
    without_close.chars().take(CV_TEXT_CHARS).collect()
}

fn start_cv_conversion(
    store: Arc<Store>,
    live: Arc<crate::server::Live>,
    cv_id: String,
    source: String,
) {
    thread::spawn(move || {
        let label = store
            .get("cvs", &cv_id)
            .map(|cv| text(&cv, "label"))
            .unwrap_or_default();
        let result = super::usage::background_call(
            store.as_ref(),
            &live,
            &super::usage::ModelCall::new("job", &label),
            "You convert documents into faithful Markdown.",
            &format!("{CV_CONVERSION_PROMPT}\n\n{source}"),
        );
        let mut cv = store.get("cvs", &cv_id).unwrap_or(Value::Null);
        if !cv.is_object() {
            return;
        }
        let owner = text(&cv, "owner");
        let (markdown, error) = match result {
            Ok(reply) => {
                let clean = markdown_from_reply(&reply);
                if clean.trim().is_empty() {
                    (
                        String::new(),
                        Some("The CV conversion returned no text.".to_string()),
                    )
                } else {
                    (clean, None)
                }
            }
            Err(error) => (String::new(), Some(error)),
        };
        cv["conversionStartedAt"] = Value::Null;
        if markdown.trim().is_empty() {
            cv["conversionError"] =
                json!(error.unwrap_or_else(|| "The CV conversion failed. Try again.".to_string()));
            cv["updatedAt"] = json!(iso_now());
            let _ = store.put("cvs", &cv_id, &cv);
        } else {
            let revision = int_field(&cv, "revision").unwrap_or(0) + 1;
            cv["markdown"] = json!(markdown);
            cv["revision"] = json!(revision);
            cv["updatedAt"] = json!(iso_now());
            cv["conversionError"] = Value::Null;
            if store.put("cvs", &cv_id, &cv).is_ok() {
                snapshot_cv(store.as_ref(), &owner, &cv_id, revision, &markdown, "nod");
            }
        }
        live.notify("jobs");
    });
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

#[allow(clippy::result_large_err)]
fn parse_uuid(value: &str, what: &str) -> Result<String, Reply> {
    let trimmed = value.trim();
    if is_uuid(trimmed) {
        Ok(trimmed.to_ascii_lowercase())
    } else {
        Err(Reply::error(400, format!("{what} must be a UUID.")))
    }
}

fn owner_matches(doc: &Value, owner: &str) -> bool {
    doc.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|value| value.is_empty() || value == owner)
}

fn artifact_visible(doc: &Value, owner: &str) -> bool {
    doc.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|value| value == owner)
        && doc
            .get("deletingAt")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        && doc.get("deletingAt").is_none_or(Value::is_null)
}

pub(super) fn owned_docs(store: &Store, collection: &str, owner: &str) -> Vec<Value> {
    store
        .all(collection)
        .into_iter()
        .filter(|doc| owner_matches(doc, owner))
        .collect()
}

pub(super) fn owned_get(store: &Store, collection: &str, owner: &str, id: &str) -> Option<Value> {
    store
        .get(collection, id)
        .filter(|doc| owner_matches(doc, owner))
}

fn int_field(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(Value::as_i64)
}

fn bool_field(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|entry| !entry.is_empty())
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub(super) fn iso_ms(value: i64) -> String {
    iso_now_from_millis(value)
}

fn iso_now_from_millis(value: i64) -> String {
    chrono::DateTime::<Utc>::from_timestamp_millis(value)
        .map(crate::util::iso)
        .unwrap_or_else(iso_now)
}

pub(super) fn millis(value: Option<&str>) -> Option<i64> {
    value
        .and_then(parse_iso)
        .map(|date| date.timestamp_millis())
}

pub(super) fn time_zone(store: &Store) -> chrono_tz::Tz {
    let preferences = preferences_state(store);
    crate::util::zone(
        preferences
            .get("timeZone")
            .and_then(Value::as_str)
            .unwrap_or(""),
    )
}

fn local_day_start(store: &Store, days_back: i64) -> i64 {
    let zone = time_zone(store);
    let today = Utc::now().with_timezone(&zone).date_naive() - Duration::days(days_back);
    today
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| zone.from_local_datetime(&naive).earliest())
        .map(|date| date.timestamp_millis())
        .unwrap_or_else(now_ms)
}

fn strict_keys(object: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("Unexpected field '{key}' in {what}."));
        }
    }
    Ok(())
}

fn required_object<'a>(body: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    body.as_object()
        .ok_or_else(|| format!("{what} must be an object."))
}

fn trimmed_text(value: &Value, field: &str, max: usize) -> Result<String, String> {
    let Some(raw) = value.as_str() else {
        return Err(format!("{field} must be a string."));
    };
    let trimmed = raw.trim();
    if trimmed.chars().count() > max {
        return Err(format!("{field} must be at most {max} characters."));
    }
    Ok(trimmed.to_string())
}

fn bounded_int(value: &Value, field: &str, min: i64, max: i64) -> Result<i64, String> {
    let Some(number) = value.as_i64() else {
        return Err(format!("{field} must be a whole number."));
    };
    if number < min || number > max {
        return Err(format!("{field} must be between {min} and {max}."));
    }
    Ok(number)
}

fn item_list(
    value: &Value,
    field: &str,
    max_items: usize,
    max_len: usize,
) -> Result<Vec<Value>, String> {
    let Some(items) = value.as_array() else {
        return Err(format!("{field} must be a list."));
    };
    if items.len() > max_items {
        return Err(format!("{field} accepts at most {max_items} items."));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = trimmed_text(item, field, max_len)?;
        if text.is_empty() {
            return Err(format!("{field} items cannot be empty."));
        }
        out.push(json!(text));
    }
    Ok(out)
}

fn clean_word(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|character| {
            !character.is_control()
                && *character != '{'
                && *character != '}'
                && *character != '\u{2028}'
                && *character != '\u{2029}'
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ")
        .chars()
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn cv_label(value: &str) -> String {
    clean_word(value, 80)
}

fn is_language_tag(value: &str) -> bool {
    let trimmed = value.trim();
    let mut parts = trimmed.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&first.len()) || !first.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return false;
    }
    for part in parts {
        if !(2..=8).contains(&part.len())
            || !part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return false;
        }
    }
    !trimmed.is_empty()
}

fn is_http_url(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 500
        || trimmed
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return false;
    }
    let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.contains('\\')
}

fn unknown_placeholders(body: &str) -> Vec<String> {
    let mut bad = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            break;
        };
        let candidate = &after[..end];
        if !candidate.contains('{') {
            if !JOB_PLACEHOLDERS.contains(&candidate) && !bad.iter().any(|name| name == candidate) {
                bad.push(candidate.to_string());
            }
            rest = &after[end + 1..];
        } else {
            rest = after;
        }
    }
    bad
}

fn cv_kind(name: &str, mime: &str) -> Option<&'static str> {
    let base = mime.split(';').next().unwrap_or("").trim();
    if base == CV_MIME_PDF {
        return Some(CV_MIME_PDF);
    }
    if base == CV_MIME_DOCX {
        return Some(CV_MIME_DOCX);
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        Some(CV_MIME_PDF)
    } else if lower.ends_with(".docx") {
        Some(CV_MIME_DOCX)
    } else {
        None
    }
}

fn cv_pdf_path(id: &str) -> String {
    format!("{CV_FOLDER}/output/cv-{id}.pdf")
}

fn archived(cv: &Value) -> bool {
    cv.get("archivedAt")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
}

pub(super) fn is_main(cv: &Value) -> bool {
    bool_field(cv, "isMain")
}

pub(super) fn cv_rows(
    store: &Store,
    owner: &str,
    include_archived: bool,
    id: Option<&str>,
) -> Vec<Value> {
    let mut rows: Vec<Value> = owned_docs(store, "cvs", owner)
        .into_iter()
        .filter(|cv| include_archived || !archived(cv))
        .filter(|cv| id.is_none_or(|wanted| text(cv, "id") == wanted))
        .collect();
    rows.sort_by(|left, right| {
        is_main(right)
            .cmp(&is_main(left))
            .then_with(|| text(right, "createdAt").cmp(&text(left, "createdAt")))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    rows
}

#[allow(clippy::result_large_err)]
fn one_cv(store: &Store, owner: &str, id: &str, include_archived: bool) -> Result<Value, Reply> {
    let id = parse_uuid(id, "The CV id")?;
    cv_rows(store, owner, include_archived, Some(&id))
        .into_iter()
        .next()
        .ok_or_else(|| Reply::error(404, "CV not found."))
}

fn cv_artifact(store: &Store, owner: &str, id: &str) -> Option<Value> {
    if id.is_empty() {
        return None;
    }
    store
        .get("artifacts", id)
        .filter(|artifact| artifact_visible(artifact, owner))
}

fn cv_uploaded_pdf(artifact: Option<&Value>) -> bool {
    let Some(artifact) = artifact else {
        return false;
    };
    let name = text(artifact, "name");
    !name.is_empty() && cv_kind(&name, &text(artifact, "mimeType")) == Some(CV_MIME_PDF)
}

pub(super) fn cv_view(store: &Store, owner: &str, cv: &Value) -> Value {
    let artifact_id = text(cv, "artifactId");
    let artifact = cv_artifact(store, owner, &artifact_id);
    let original = match artifact.as_ref() {
        Some(artifact) if !text(artifact, "name").is_empty() => json!({
            "id": artifact_id,
            "name": text(artifact, "name"),
            "mimeType": text(artifact, "mimeType"),
            "url": format!("/api/artifacts/{artifact_id}")
        }),
        _ => Value::Null,
    };
    let pdf_artifact_id = text(cv, "pdfArtifactId");
    let pdf = if cv_uploaded_pdf(artifact.as_ref()) {
        json!({
            "id": artifact_id,
            "name": text(artifact.as_ref().unwrap_or(&Value::Null), "name"),
            "url": format!("/api/artifacts/{artifact_id}")
        })
    } else if int_field(cv, "pdfRevision") == int_field(cv, "revision").or(Some(0))
        && !pdf_artifact_id.is_empty()
    {
        match cv_artifact(store, owner, &pdf_artifact_id) {
            Some(pdf) if !text(&pdf, "name").is_empty() => json!({
                "id": pdf_artifact_id,
                "name": text(&pdf, "name"),
                "url": format!("/api/artifacts/{pdf_artifact_id}")
            }),
            _ => Value::Null,
        }
    } else {
        Value::Null
    };
    let markdown = text(cv, "markdown");
    json!({
        "id": text(cv, "id"),
        "label": text(cv, "label"),
        "isMain": is_main(cv),
        "status": if markdown.is_empty() { "converting" } else { "ready" },
        "revision": int_field(cv, "revision").unwrap_or(0),
        "markdown": markdown,
        "file": original,
        "pdf": pdf,
        "pdfFile": cv_pdf_path(&text(cv, "id")),
        "converting": cv_converting(store, owner, cv),
        "conversionError": text(cv, "conversionError"),
        "createdAt": text(cv, "createdAt"),
        "updatedAt": text(cv, "updatedAt")
    })
}

fn cv_converting(store: &Store, owner: &str, cv: &Value) -> bool {
    let session = text(cv, "conversionSession");
    let task = if session.is_empty() {
        None
    } else {
        owned_get(store, "tasks", owner, &session)
    };
    let open = task
        .as_ref()
        .is_some_and(|task| text(task, "state") == "open");
    let started = millis(Some(&text(cv, "conversionStartedAt")))
        .is_some_and(|value| value > now_ms() - 600_000);
    open || (task.is_none() && started)
}

fn keep_revisions(store: &Store, collection: &str, owner: &str, kind: &str, cv_id: Option<&str>) {
    let mut rows: Vec<(String, String, i64)> = store
        .pairs(collection)
        .into_iter()
        .filter(|(_, doc)| owner_matches(doc, owner) && text(doc, "kind") == kind)
        .filter(|(_, doc)| {
            cv_id.is_none_or(|wanted| doc.get("cvId").and_then(Value::as_str) == Some(wanted))
        })
        .map(|(id, doc)| {
            (
                id,
                text(&doc, "createdAt"),
                int_field(&doc, "revision").unwrap_or(0),
            )
        })
        .collect();
    rows.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| right.2.cmp(&left.2)));
    for (id, _, _) in rows.into_iter().skip(KEPT_REVISIONS) {
        store.delete(collection, &id);
    }
}

fn compare_revisions(left: &Value, right: &Value) -> std::cmp::Ordering {
    text(right, "createdAt")
        .cmp(&text(left, "createdAt"))
        .then_with(|| {
            int_field(right, "revision")
                .unwrap_or(0)
                .cmp(&int_field(left, "revision").unwrap_or(0))
        })
        .then_with(|| text(left, "id").cmp(&text(right, "id")))
}

fn snapshot_cv(
    store: &Store,
    owner: &str,
    cv_id: &str,
    revision: i64,
    markdown: &str,
    actor: &str,
) {
    let id = uuid();
    let _ = store.put(
        "job_cv_revisions",
        &id,
        &json!({
            "id": id,
            "owner": owner,
            "kind": "cv",
            "cvId": cv_id,
            "revision": revision,
            "actor": actor,
            "createdAt": iso_now(),
            "data": { "markdown": markdown }
        }),
    );
    keep_revisions(store, "job_cv_revisions", owner, "cv", Some(cv_id));
}

fn cv_revisions(store: &Store, owner: &str, cv_id: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = owned_docs(store, "job_cv_revisions", owner)
        .into_iter()
        .filter(|doc| text(doc, "kind") == "cv")
        .filter(|doc| doc.get("cvId").and_then(Value::as_str) == Some(cv_id))
        .collect();
    rows.sort_by(compare_revisions);
    rows.into_iter()
        .map(|doc| {
            json!({
                "id": text(&doc, "id"),
                "revision": int_field(&doc, "revision").unwrap_or(0),
                "actor": text(&doc, "actor"),
                "createdAt": text(&doc, "createdAt"),
                "data": doc.get("data").cloned().unwrap_or_else(|| json!({}))
            })
        })
        .collect()
}

pub(super) fn expire_artifacts(store: &Store, owner: &str, ids: &[Option<String>], cv_id: &str) {
    for id in ids.iter().flatten() {
        let referenced = owned_docs(store, "cvs", owner).iter().any(|cv| {
            text(cv, "id") != cv_id
                && (text(cv, "artifactId") == *id || text(cv, "pdfArtifactId") == *id)
        });
        if referenced {
            continue;
        }
        if let Some(mut artifact) = cv_artifact(store, owner, id) {
            artifact["expiresAt"] = json!(iso_now());
            let _ = store.put("artifacts", id, &artifact);
        }
    }
}

fn promote_main(store: &Store, owner: &str) {
    let mut active = owned_docs(store, "cvs", owner)
        .into_iter()
        .filter(|cv| !archived(cv))
        .collect::<Vec<Value>>();
    if active.iter().any(is_main) {
        return;
    }
    active.sort_by(|left, right| {
        text(right, "updatedAt")
            .cmp(&text(left, "updatedAt"))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    if let Some(first) = active.first_mut() {
        first["isMain"] = json!(true);
        let _ = store.put("cvs", &text(first, "id"), first);
    }
}

pub(super) fn has_search(store: &Store) -> bool {
    int_field(&profile_state(store), "revision").unwrap_or(0) > 0
        || !cv_rows(store, super::OWNER, false, None).is_empty()
}

fn setup(ctx: &Ctx) -> Reply {
    let main = cv_rows(ctx.store, ctx.owner, false, None)
        .into_iter()
        .find(is_main);
    let state = profile_state(ctx.store);
    let templates = saved_templates(ctx.store);
    let profile_revision = int_field(&state, "revision").unwrap_or(0);
    Reply::ok(json!({
        "items": [
            { "key": "cv", "done": main.as_ref().is_some_and(|cv| !text(cv, "markdown").is_empty()) },
            { "key": "profile", "done": profile_revision > 0 },
            { "key": "templates", "done": !templates.is_empty() }
        ],
        "mainCv": main.map(|cv| json!({
            "id": text(&cv, "id"),
            "label": text(&cv, "label"),
            "status": if text(&cv, "markdown").is_empty() { "converting" } else { "ready" }
        }))
    }))
}

fn cvs(ctx: &Ctx) -> Reply {
    Reply::ok(Value::Array(
        cv_rows(ctx.store, ctx.owner, false, None)
            .iter()
            .map(|cv| cv_view(ctx.store, ctx.owner, cv))
            .collect(),
    ))
}

fn upload_cv(ctx: &Ctx) -> Reply {
    let object = match required_object(&ctx.body, "The new CV") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["uploadId", "label", "sourceText"], "The new CV") {
        return Reply::error(400, error);
    }
    let upload_id = match parse_uuid(&text(&ctx.body, "uploadId"), "The upload id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    let source_text = match object.get("sourceText") {
        None => String::new(),
        Some(value) => {
            let Some(raw) = value.as_str() else {
                return Reply::error(400, "The CV text must be a string.");
            };
            if raw.chars().count() > CV_TEXT_CHARS {
                return Reply::error(400, "The CV text is too long to convert.");
            }
            raw.trim().to_string()
        }
    };
    let label = match object.get("label") {
        None => None,
        Some(value) => {
            let Some(raw) = value.as_str() else {
                return Reply::error(400, "The CV label must be a string.");
            };
            if raw.chars().count() > 1000 {
                return Reply::error(400, "The CV label must be at most 1000 characters.");
            }
            let label = cv_label(raw);
            if label.is_empty() {
                return Reply::error(400, "A CV label needs at least one visible character.");
            }
            Some(label)
        }
    };
    let conversion_started = !source_text.trim().is_empty();
    let cv = match new_cv(ctx.store, ctx.owner, &upload_id, label, &source_text) {
        Ok(cv) => cv,
        Err(reply) => return reply,
    };
    let id = text(&cv, "id");
    notify_jobs(ctx);
    if conversion_started {
        start_cv_conversion(
            Arc::clone(ctx.store),
            Arc::clone(ctx.live),
            id.clone(),
            source_text,
        );
    }
    let view = cv_view(ctx.store, ctx.owner, &cv);
    Reply::ok(json!({
        "cv": view,
        "conversion": if conversion_started {
            "started"
        } else {
            "This CV has no readable text to convert."
        }
    }))
}

#[allow(clippy::result_large_err)]
fn new_cv(
    store: &Store,
    owner: &str,
    upload_id: &str,
    label: Option<String>,
    source_text: &str,
) -> Result<Value, Reply> {
    let Some(artifact) = store.get("artifacts", upload_id) else {
        return Err(Reply::error(
            400,
            "The upload is unavailable. Choose the file again.",
        ));
    };
    if !artifact_visible(&artifact, owner) {
        return Err(Reply::error(
            400,
            "The upload is unavailable. Choose the file again.",
        ));
    }
    let file_name = text(&artifact, "name");
    if cv_kind(&file_name, &text(&artifact, "mimeType")).is_none() {
        return Err(Reply::error(
            400,
            "A CV must be a PDF or a Word (.docx) file.",
        ));
    }
    let active = cv_rows(store, owner, false, None);
    if active.iter().any(|cv| text(cv, "artifactId") == upload_id) {
        return Err(Reply::error(409, "This file is already in your CVs."));
    }
    let id = uuid();
    let now = iso_now();
    let label = label.unwrap_or_else(|| {
        let without_extension = file_name
            .rsplit_once('.')
            .map_or(file_name.as_str(), |(base, _)| base);
        let cleaned = cv_label(without_extension);
        if cleaned.is_empty() {
            "CV".to_string()
        } else {
            cleaned
        }
    });
    let conversion_started = !source_text.trim().is_empty();
    let cv = json!({
        "id": id,
        "owner": owner,
        "label": label,
        "artifactId": upload_id,
        "pdfArtifactId": Value::Null,
        "pdfRevision": Value::Null,
        "markdown": "",
        "sourceText": source_text,
        "revision": 0,
        "isMain": active.is_empty(),
        "conversionSession": Value::Null,
        "conversionStartedAt": if conversion_started { json!(now) } else { Value::Null },
        "conversionError": Value::Null,
        "createdAt": now,
        "updatedAt": now,
        "archivedAt": Value::Null
    });
    store
        .put("cvs", &id, &cv)
        .map_err(|error| Reply::error(500, error))?;
    Ok(cv)
}

fn convert_cv(ctx: &Ctx, id: &str) -> Reply {
    let mut cv = match one_cv(ctx.store, ctx.owner, id, false) {
        Ok(cv) => cv,
        Err(reply) => return reply,
    };
    let source = match ctx.body.get("sourceText") {
        None => text(&cv, "sourceText"),
        Some(value) => {
            let Some(raw) = value.as_str() else {
                return Reply::error(400, "The CV text must be a string.");
            };
            if raw.chars().count() > CV_TEXT_CHARS {
                return Reply::error(400, "The CV text is too long to convert.");
            }
            raw.trim().to_string()
        }
    };
    if source.trim().is_empty() {
        return Reply::error(
            409,
            "This CV has no readable text to convert. Add the file again or connect a model that can read it.",
        );
    }
    if cv_converting(ctx.store, ctx.owner, &cv) {
        return Reply::error(409, "This CV is already being converted.");
    }
    let now = iso_now();
    cv["sourceText"] = json!(source.clone());
    cv["conversionStartedAt"] = json!(now.clone());
    cv["conversionError"] = Value::Null;
    cv["updatedAt"] = json!(now);
    if let Err(error) = ctx.store.put("cvs", &text(&cv, "id"), &cv) {
        return Reply::error(500, error);
    }
    notify_jobs(ctx);
    start_cv_conversion(
        Arc::clone(ctx.store),
        Arc::clone(ctx.live),
        text(&cv, "id"),
        source,
    );
    Reply::ok(json!({ "ok": true, "conversion": "started" }))
}

pub(super) fn make_main(store: &Store, owner: &str, cv: &Value) -> Result<(), String> {
    let wanted = text(cv, "id");
    for existing in owned_docs(store, "cvs", owner) {
        let existing_id = text(&existing, "id");
        if existing_id == wanted || is_main(&existing) {
            let mut updated = existing.clone();
            updated["isMain"] = json!(existing_id == wanted);
            if existing_id == wanted {
                updated["updatedAt"] = json!(iso_now());
            }
            store.put("cvs", &existing_id, &updated)?;
        }
    }
    Ok(())
}

fn cv_by_id(ctx: &Ctx, rest: &str) -> Reply {
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    match (ctx.method, parts.as_slice()) {
        ("GET", [id]) => match one_cv(ctx.store, ctx.owner, id, false) {
            Ok(cv) => Reply::ok(cv_view(ctx.store, ctx.owner, &cv)),
            Err(reply) => reply,
        },
        ("PATCH", [id]) => patch_cv(ctx, id),
        ("POST", [id, "main"]) => match one_cv(ctx.store, ctx.owner, id, false) {
            Ok(cv) if is_main(&cv) => {
                notify_jobs(ctx);
                Reply::ok(cv_view(ctx.store, ctx.owner, &cv))
            }
            Ok(cv) => {
                if let Err(error) = make_main(ctx.store, ctx.owner, &cv) {
                    return Reply::error(500, error);
                }
                match one_cv(ctx.store, ctx.owner, id, false) {
                    Ok(cv) => {
                        notify_jobs(ctx);
                        Reply::ok(cv_view(ctx.store, ctx.owner, &cv))
                    }
                    Err(reply) => reply,
                }
            }
            Err(reply) => reply,
        },
        ("POST", [id, "archive"]) => match one_cv(ctx.store, ctx.owner, id, false) {
            Ok(cv) => {
                let was_main = is_main(&cv);
                let mut updated = cv.clone();
                updated["archivedAt"] = json!(iso_now());
                updated["isMain"] = json!(false);
                updated["updatedAt"] = json!(iso_now());
                let _ = ctx.store.put("cvs", &text(&cv, "id"), &updated);
                if was_main {
                    promote_main(ctx.store, ctx.owner);
                }
                notify_jobs(ctx);
                Reply::ok(json!({ "ok": true }))
            }
            Err(reply) => reply,
        },
        ("POST", [id, "convert"]) => convert_cv(ctx, id),
        ("GET", [id, "revisions"]) => match one_cv(ctx.store, ctx.owner, id, false) {
            Ok(cv) => Reply::ok(Value::Array(cv_revisions(
                ctx.store,
                ctx.owner,
                &text(&cv, "id"),
            ))),
            Err(reply) => reply,
        },
        ("POST", [id, "revisions", revision, "restore"]) => {
            match one_cv(ctx.store, ctx.owner, id, false) {
                Ok(cv) => {
                    let revision = match parse_uuid(revision, "The revision id") {
                        Ok(revision) => revision,
                        Err(reply) => return reply,
                    };
                    let Some(earlier) =
                        owned_get(ctx.store, "job_cv_revisions", ctx.owner, &revision)
                            .filter(|doc| text(doc, "kind") == "cv")
                            .filter(|doc| {
                                doc.get("cvId").and_then(Value::as_str) == Some(&text(&cv, "id"))
                            })
                    else {
                        return Reply::error(404, "That earlier version is no longer kept.");
                    };
                    let markdown = earlier
                        .pointer("/data/markdown")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    match edit_cv(
                        ctx.store,
                        ctx.owner,
                        &cv,
                        None,
                        Some(markdown),
                        None,
                        "owner",
                    ) {
                        Ok(cv) => {
                            notify_jobs(ctx);
                            Reply::ok(cv_view(ctx.store, ctx.owner, &cv))
                        }
                        Err(reply) => reply,
                    }
                }
                Err(reply) => reply,
            }
        }
        ("DELETE", [id]) => match one_cv(ctx.store, ctx.owner, id, true) {
            Ok(cv) => {
                let was_main = is_main(&cv);
                expire_artifacts(
                    ctx.store,
                    ctx.owner,
                    &[
                        string_field(&cv, "artifactId"),
                        string_field(&cv, "pdfArtifactId"),
                    ],
                    &text(&cv, "id"),
                );
                for revision in owned_docs(ctx.store, "job_cv_revisions", ctx.owner)
                    .into_iter()
                    .filter(|doc| doc.get("cvId").and_then(Value::as_str) == Some(&text(&cv, "id")))
                {
                    ctx.store.delete("job_cv_revisions", &text(&revision, "id"));
                }
                ctx.store.delete("cvs", &text(&cv, "id"));
                if was_main {
                    promote_main(ctx.store, ctx.owner);
                }
                notify_jobs(ctx);
                Reply::ok(json!({ "ok": true }))
            }
            Err(reply) => reply,
        },
        _ => Reply::error(404, "CV not found."),
    }
}

fn patch_cv(ctx: &Ctx, id: &str) -> Reply {
    let object = match required_object(&ctx.body, "The CV change") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["label", "markdown", "revision"], "The CV change") {
        return Reply::error(400, error);
    }
    if object.get("label").is_none() && object.get("markdown").is_none() {
        return Reply::error(400, "Send a label, markdown or both.");
    }
    let label = match object.get("label") {
        None => None,
        Some(value) => {
            let Some(raw) = value.as_str() else {
                return Reply::error(400, "The CV label must be a string.");
            };
            if raw.chars().count() > 1000 {
                return Reply::error(400, "The CV label must be at most 1000 characters.");
            }
            let label = cv_label(raw);
            if label.is_empty() {
                return Reply::error(400, "A CV label needs at least one visible character.");
            }
            Some(label)
        }
    };
    let markdown = match object.get("markdown") {
        None => None,
        Some(value) => {
            let Some(raw) = value.as_str() else {
                return Reply::error(400, "The CV text must be a string.");
            };
            let trimmed = raw.trim();
            if trimmed.chars().count() > 200_000 {
                return Reply::error(400, "The CV text must be at most 200000 characters.");
            }
            Some(trimmed.to_string())
        }
    };
    let revision = match object.get("revision") {
        None => None,
        Some(value) => match value.as_i64() {
            Some(number) if number >= 0 => Some(number),
            _ => return Reply::error(400, "The CV revision must be a whole number of 0 or more."),
        },
    };
    let cv = match one_cv(ctx.store, ctx.owner, id, false) {
        Ok(cv) => cv,
        Err(reply) => return reply,
    };
    match edit_cv(
        ctx.store, ctx.owner, &cv, label, markdown, revision, "owner",
    ) {
        Ok(cv) => {
            notify_jobs(ctx);
            Reply::ok(cv_view(ctx.store, ctx.owner, &cv))
        }
        Err(reply) => reply,
    }
}

#[allow(clippy::result_large_err)]
fn edit_cv(
    store: &Store,
    owner: &str,
    cv: &Value,
    label: Option<String>,
    markdown: Option<String>,
    revision: Option<i64>,
    actor: &str,
) -> Result<Value, Reply> {
    let current_revision = int_field(cv, "revision").unwrap_or(0);
    if revision.is_some_and(|value| value != current_revision) {
        return Err(Reply::error(
            409,
            format!(
                "This CV's text changed while you were editing it; it is now at version {current_revision}. Load the newer version, then make your change again."
            ),
        ));
    }
    let mut updated = cv.clone();
    if let Some(label) = label
        && label != text(cv, "label")
    {
        updated["label"] = json!(label);
        updated["updatedAt"] = json!(iso_now());
    }
    if let Some(markdown) = markdown
        && markdown != text(cv, "markdown")
    {
        let next_revision = current_revision + 1;
        updated["markdown"] = json!(markdown);
        updated["revision"] = json!(next_revision);
        updated["pdfArtifactId"] = Value::Null;
        updated["pdfRevision"] = Value::Null;
        updated["conversionStartedAt"] = Value::Null;
        updated["conversionError"] = Value::Null;
        updated["updatedAt"] = json!(iso_now());
        expire_artifacts(
            store,
            owner,
            &[string_field(cv, "pdfArtifactId")],
            &text(cv, "id"),
        );
        snapshot_cv(
            store,
            owner,
            &text(cv, "id"),
            next_revision,
            &markdown,
            actor,
        );
    }
    if let Err(error) = store.put("cvs", &text(cv, "id"), &updated) {
        return Err(Reply::error(500, error));
    }
    Ok(updated)
}

fn default_profile() -> Value {
    json!({
        "name": "",
        "intro": "",
        "location": "",
        "targetRoles": [],
        "regions": [],
        "languages": [],
        "languageRule": { "default": "en", "byCountry": {} },
        "programmes": [],
        "workAuthorization": "",
        "links": [],
        "followUpDays": 3,
        "inviteLimits": { "daily": 15, "weekly": 80 },
        "noLuck": { "noAcceptDays": 7, "noReplyDays": 5 },
        "waves": { "size": 5, "max": 10 },
        "applyLimits": { "daily": 3, "perCompany": 2 }
    })
}

fn merge_missing(target: &mut Value, defaults: &Value) {
    if let (Some(target), Some(defaults)) = (target.as_object_mut(), defaults.as_object()) {
        for (key, value) in defaults {
            match target.get_mut(key) {
                None => {
                    target.insert(key.clone(), value.clone());
                }
                Some(existing) if existing.is_object() && value.is_object() => {
                    merge_missing(existing, value);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn profile_state(store: &Store) -> Value {
    let stored = store.setting("job_profile").unwrap_or_else(|| json!({}));
    let mut profile = stored
        .get("profile")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    merge_missing(&mut profile, &default_profile());
    let profile = validate_profile(&profile).unwrap_or_else(|_| default_profile());
    let portals = stored
        .get("portals")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    json!({
        "profile": profile,
        "portals": portals,
        "revision": int_field(&stored, "revision").unwrap_or(0),
        "templatesRevision": int_field(&stored, "templatesRevision").unwrap_or(0)
    })
}

#[allow(clippy::result_large_err)]
fn save_profile(
    store: &Store,
    owner: &str,
    profile: &Value,
    portals: Option<&Value>,
    actor: &str,
    expected: Option<i64>,
) -> Result<i64, Reply> {
    let current = profile_state(store);
    let current_revision = int_field(&current, "revision").unwrap_or(0);
    if expected.is_some_and(|value| value != current_revision) {
        return Err(Reply::error(
            409,
            format!(
                "The profile changed while you were editing it; it is now at version {current_revision}. Reload it, then make your change again."
            ),
        ));
    }
    let portals = portals
        .cloned()
        .unwrap_or_else(|| current["portals"].clone());
    if current_revision > 0 && profile == &current["profile"] && portals == current["portals"] {
        return Ok(current_revision);
    }
    let revision = current_revision + 1;
    let mut stored = store
        .setting("job_profile")
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    stored["profile"] = profile.clone();
    stored["portals"] = portals.clone();
    stored["revision"] = json!(revision);
    if stored.get("templatesRevision").is_none() {
        stored["templatesRevision"] = json!(0);
    }
    store.set_setting("job_profile", &stored);
    let id = uuid();
    let _ = store.put(
        "job_profile_revisions",
        &id,
        &json!({
            "id": id,
            "owner": owner,
            "kind": "profile",
            "cvId": Value::Null,
            "revision": revision,
            "actor": actor,
            "createdAt": iso_now(),
            "data": { "profile": profile, "portals": portals }
        }),
    );
    keep_revisions(store, "job_profile_revisions", owner, "profile", None);
    Ok(revision)
}

fn profile_view_data(store: &Store) -> Value {
    let state = profile_state(store);
    json!({
        "profile": state["profile"].clone(),
        "portals": state["portals"].clone(),
        "revision": int_field(&state, "revision").unwrap_or(0)
    })
}

fn profile(ctx: &Ctx) -> Reply {
    Reply::ok(profile_view_data(ctx.store))
}

fn validate_profile(body: &Value) -> Result<Value, String> {
    let object = body
        .as_object()
        .ok_or_else(|| "The profile must be an object.".to_string())?;
    strict_keys(
        object,
        &[
            "name",
            "intro",
            "location",
            "targetRoles",
            "regions",
            "languages",
            "languageRule",
            "programmes",
            "workAuthorization",
            "links",
            "followUpDays",
            "inviteLimits",
            "noLuck",
            "waves",
            "applyLimits",
        ],
        "The profile",
    )?;
    for required in [
        "name",
        "intro",
        "location",
        "targetRoles",
        "regions",
        "languages",
        "languageRule",
        "programmes",
        "workAuthorization",
        "links",
        "inviteLimits",
        "noLuck",
        "waves",
    ] {
        if object.get(required).is_none() {
            return Err(format!("The profile needs {required}."));
        }
    }
    let mut clean = Map::new();
    clean.insert(
        "name".to_string(),
        json!(trimmed_text(&object["name"], "name", 120)?),
    );
    clean.insert(
        "intro".to_string(),
        json!(trimmed_text(&object["intro"], "intro", 600)?),
    );
    clean.insert(
        "location".to_string(),
        json!(trimmed_text(&object["location"], "location", 200)?),
    );
    clean.insert(
        "targetRoles".to_string(),
        Value::Array(item_list(&object["targetRoles"], "targetRoles", 30, 120)?),
    );
    clean.insert(
        "regions".to_string(),
        Value::Array(item_list(&object["regions"], "regions", 30, 120)?),
    );
    clean.insert(
        "languages".to_string(),
        Value::Array(item_list(&object["languages"], "languages", 20, 60)?),
    );
    let rule = object["languageRule"]
        .as_object()
        .ok_or_else(|| "languageRule must be an object.".to_string())?;
    strict_keys(rule, &["default", "byCountry"], "languageRule")?;
    let default = trimmed_text(
        rule.get("default").unwrap_or(&Value::Null),
        "languageRule.default",
        32,
    )?;
    if !is_language_tag(&default) {
        return Err("Use a language tag such as en or fr-CA.".to_string());
    }
    let countries = rule
        .get("byCountry")
        .and_then(Value::as_object)
        .ok_or_else(|| "languageRule.byCountry must be an object.".to_string())?;
    let mut by_country = Map::new();
    for (country, language) in countries {
        if country.len() != 2 || !country.bytes().all(|byte| byte.is_ascii_uppercase()) {
            return Err("Use a two-letter country code such as CA.".to_string());
        }
        let language = trimmed_text(language, "languageRule.byCountry", 32)?;
        if !is_language_tag(&language) {
            return Err("Use a language tag such as en or fr-CA.".to_string());
        }
        by_country.insert(country.clone(), json!(language));
    }
    clean.insert(
        "languageRule".to_string(),
        json!({ "default": default, "byCountry": by_country }),
    );
    let programmes = object["programmes"]
        .as_array()
        .ok_or_else(|| "programmes must be a list.".to_string())?;
    if programmes.len() > 50 {
        return Err("programmes accepts at most 50 items.".to_string());
    }
    let mut clean_programmes = Vec::with_capacity(programmes.len());
    for programme in programmes {
        let programme = programme
            .as_object()
            .ok_or_else(|| "Each programme must be an object.".to_string())?;
        strict_keys(programme, &["name", "company", "tracks"], "programme")?;
        let name = trimmed_text(
            programme.get("name").unwrap_or(&Value::Null),
            "programme.name",
            160,
        )?;
        if name.is_empty() {
            return Err("Programme name cannot be empty.".to_string());
        }
        let company = programme
            .get("company")
            .map(|company| trimmed_text(company, "programme.company", 160))
            .transpose()?;
        if company.as_deref() == Some("") {
            return Err("A programme needs a company after @, or no @.".to_string());
        }
        let tracks = item_list(
            programme.get("tracks").unwrap_or(&Value::Null),
            "programme.tracks",
            50,
            160,
        )?;
        let mut clean_programme = json!({ "name": name, "tracks": tracks });
        if let Some(company) = company {
            clean_programme["company"] = json!(company);
        }
        clean_programmes.push(clean_programme);
    }
    clean.insert("programmes".to_string(), Value::Array(clean_programmes));
    clean.insert(
        "workAuthorization".to_string(),
        json!(trimmed_text(
            &object["workAuthorization"],
            "workAuthorization",
            400
        )?),
    );
    let links = object["links"]
        .as_array()
        .ok_or_else(|| "links must be a list.".to_string())?;
    if links.len() > 20 {
        return Err("links accepts at most 20 items.".to_string());
    }
    let mut clean_links = Vec::with_capacity(links.len());
    for link in links {
        let link = link
            .as_object()
            .ok_or_else(|| "Each link must be an object.".to_string())?;
        strict_keys(link, &["label", "url"], "link")?;
        let label = trimmed_text(link.get("label").unwrap_or(&Value::Null), "link.label", 60)?;
        if label.is_empty() {
            return Err("Link label cannot be empty.".to_string());
        }
        let url = link.get("url").and_then(Value::as_str).unwrap_or("");
        if !is_http_url(url) {
            return Err("Enter a valid URL for link.".to_string());
        }
        clean_links.push(json!({ "label": label, "url": url.trim() }));
    }
    clean.insert("links".to_string(), Value::Array(clean_links));
    let follow_up_days = match object.get("followUpDays") {
        None => 3,
        Some(value) => bounded_int(value, "followUpDays", 1, 30)?,
    };
    clean.insert("followUpDays".to_string(), json!(follow_up_days));
    let invite_limits = object["inviteLimits"]
        .as_object()
        .ok_or_else(|| "inviteLimits must be an object.".to_string())?;
    strict_keys(invite_limits, &["daily", "weekly"], "inviteLimits")?;
    clean.insert(
        "inviteLimits".to_string(),
        json!({
            "daily": bounded_int(invite_limits.get("daily").unwrap_or(&Value::Null), "inviteLimits.daily", 0, 100)?,
            "weekly": bounded_int(invite_limits.get("weekly").unwrap_or(&Value::Null), "inviteLimits.weekly", 0, 500)?
        }),
    );
    let no_luck = object["noLuck"]
        .as_object()
        .ok_or_else(|| "noLuck must be an object.".to_string())?;
    strict_keys(no_luck, &["noAcceptDays", "noReplyDays"], "noLuck")?;
    clean.insert(
        "noLuck".to_string(),
        json!({
            "noAcceptDays": bounded_int(no_luck.get("noAcceptDays").unwrap_or(&Value::Null), "noLuck.noAcceptDays", 1, 90)?,
            "noReplyDays": bounded_int(no_luck.get("noReplyDays").unwrap_or(&Value::Null), "noLuck.noReplyDays", 1, 90)?
        }),
    );
    let waves = object["waves"]
        .as_object()
        .ok_or_else(|| "waves must be an object.".to_string())?;
    strict_keys(waves, &["size", "max"], "waves")?;
    clean.insert(
        "waves".to_string(),
        json!({
            "size": bounded_int(waves.get("size").unwrap_or(&Value::Null), "waves.size", 1, 50)?,
            "max": bounded_int(waves.get("max").unwrap_or(&Value::Null), "waves.max", 1, 200)?
        }),
    );
    let apply_limits = match object.get("applyLimits") {
        None => json!({ "daily": 3, "perCompany": 2 }),
        Some(value) => {
            let value = value
                .as_object()
                .ok_or_else(|| "applyLimits must be an object.".to_string())?;
            strict_keys(value, &["daily", "perCompany"], "applyLimits")?;
            json!({
                "daily": bounded_int(value.get("daily").unwrap_or(&Value::Null), "applyLimits.daily", 0, 20)?,
                "perCompany": bounded_int(value.get("perCompany").unwrap_or(&Value::Null), "applyLimits.perCompany", 1, 10)?
            })
        }
    };
    clean.insert("applyLimits".to_string(), apply_limits);
    Ok(Value::Object(clean))
}

fn update_profile(ctx: &Ctx) -> Reply {
    let object = match required_object(&ctx.body, "The profile") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["profile", "portals", "revision"], "The profile") {
        return Reply::error(400, error);
    }
    let Some(profile) = object.get("profile") else {
        return Reply::error(400, "The profile needs profile.");
    };
    let profile = match validate_profile(profile) {
        Ok(profile) => profile,
        Err(error) => return Reply::error(400, error),
    };
    let portals = match object.get("portals") {
        None => None,
        Some(value) => {
            let Some(portals) = value.as_object() else {
                return Reply::error(400, "portals must be an object.");
            };
            for key in portals.keys() {
                if key.is_empty() || key.chars().count() > 80 {
                    return Reply::error(400, "Portal keys must be 1 to 80 characters.");
                }
            }
            Some(value)
        }
    };
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "The profile revision must be a whole number.");
    };
    if revision < 0 {
        return Reply::error(400, "The profile revision must be 0 or more.");
    }
    if let Err(reply) = save_profile(
        ctx.store,
        ctx.owner,
        &profile,
        portals,
        "owner",
        Some(revision),
    ) {
        return reply;
    }
    notify_jobs(ctx);
    Reply::ok(profile_view_data(ctx.store))
}

fn profile_revisions(ctx: &Ctx) -> Reply {
    let mut rows = owned_docs(ctx.store, "job_profile_revisions", ctx.owner)
        .into_iter()
        .filter(|doc| text(doc, "kind") == "profile")
        .collect::<Vec<Value>>();
    rows.sort_by(compare_revisions);
    Reply::ok(Value::Array(
        rows.into_iter()
            .map(|doc| {
                json!({
                    "id": text(&doc, "id"),
                    "revision": int_field(&doc, "revision").unwrap_or(0),
                    "actor": text(&doc, "actor"),
                    "createdAt": text(&doc, "createdAt"),
                    "data": doc.get("data").cloned().unwrap_or_else(|| json!({}))
                })
            })
            .collect(),
    ))
}

fn restore_profile_revision(ctx: &Ctx, revision: &str) -> Reply {
    let revision = match parse_uuid(revision, "The revision id") {
        Ok(revision) => revision,
        Err(reply) => return reply,
    };
    let Some(earlier) = owned_get(ctx.store, "job_profile_revisions", ctx.owner, &revision)
        .filter(|doc| text(doc, "kind") == "profile")
    else {
        return Reply::error(404, "That earlier version is no longer kept.");
    };
    let mut profile = earlier
        .pointer("/data/profile")
        .cloned()
        .unwrap_or_else(|| json!({}));
    merge_missing(&mut profile, &default_profile());
    let profile = match validate_profile(&profile) {
        Ok(profile) => profile,
        Err(error) => return Reply::error(400, error),
    };
    let portals = earlier.pointer("/data/portals").cloned();
    if let Err(reply) = save_profile(
        ctx.store,
        ctx.owner,
        &profile,
        portals.as_ref(),
        "owner",
        None,
    ) {
        return reply;
    }
    notify_jobs(ctx);
    Reply::ok(profile_view_data(ctx.store))
}

fn example_templates() -> Vec<Value> {
    vec![
        json!({
            "language": "en",
            "body": "{greeting} {first_name},\n\nI'm {my_name}, {my_intro}. I'm applying for the {role} role at {company} through {programme} ({track}), and I'd be grateful for a referral if you're comfortable giving one.\n\nI can send my CV whenever it helps. Thank you for your time.",
            "greetings": {
                "morning": "Good morning",
                "afternoon": "Good afternoon",
                "evening": "Good evening",
                "default": "Hi"
            }
        }),
        json!({
            "language": "ar",
            "body": "{greeting} {first_name}،\n\nأنا {my_name}، {my_intro}. أتقدم لوظيفة {role} في {company} ضمن {programme} (مسار {track})، وسيسعدني كثيرًا ترشيحكم لي إن كان ذلك مناسبًا.\n\nيمكنني إرسال سيرتي الذاتية في أي وقت. شكرًا جزيلًا على وقتكم.",
            "greetings": { "morning": "صباح الخير", "evening": "مساء الخير", "default": "أهلاً" }
        }),
    ]
}

pub(super) fn saved_templates(store: &Store) -> Vec<Value> {
    store
        .setting("job_templates")
        .and_then(|doc| doc.get("templates").and_then(Value::as_array).cloned())
        .filter(|items| !items.is_empty())
        .unwrap_or_default()
        .into_iter()
        .map(|mut template| {
            if template.get("revision").and_then(Value::as_i64).is_none() && template.is_object() {
                template["revision"] = json!(1);
            }
            template
        })
        .collect()
}

fn templates_view(store: &Store) -> Value {
    let saved = saved_templates(store);
    let revision = int_field(&profile_state(store), "templatesRevision").unwrap_or(0);
    if saved.is_empty() {
        let mut examples = example_templates();
        for example in &mut examples {
            example["revision"] = json!(0);
        }
        return json!({ "templates": examples, "examples": true, "revision": revision });
    }
    let mut templates = saved;
    templates.sort_by_key(|left| text(left, "language"));
    json!({ "templates": templates, "examples": false, "revision": revision })
}

fn templates(ctx: &Ctx) -> Reply {
    Reply::ok(templates_view(ctx.store))
}

fn validate_template(value: &Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Each template must be an object.".to_string())?;
    strict_keys(object, &["language", "body", "greetings"], "template")?;
    let language = trimmed_text(
        object.get("language").unwrap_or(&Value::Null),
        "template.language",
        32,
    )?;
    if !is_language_tag(&language) {
        return Err("Use a language tag such as en or fr-CA.".to_string());
    }
    let body = trimmed_text(
        object.get("body").unwrap_or(&Value::Null),
        "template.body",
        4000,
    )?;
    if body.is_empty() {
        return Err("Enter template text.".to_string());
    }
    let unknown = unknown_placeholders(&body);
    if !unknown.is_empty() {
        return Err(format!(
            "The {language} template uses {}, which Nod can't fill. Use only {}.",
            unknown
                .iter()
                .map(|name| format!("{{{name}}}"))
                .collect::<Vec<String>>()
                .join(", "),
            JOB_PLACEHOLDERS
                .iter()
                .map(|name| format!("{{{name}}}"))
                .collect::<Vec<String>>()
                .join(" ")
        ));
    }
    let greetings = object
        .get("greetings")
        .and_then(Value::as_object)
        .ok_or_else(|| "template.greetings must be an object.".to_string())?;
    let mut clean_greetings = Map::new();
    for (key, value) in greetings {
        let valid_key = (1..=30).contains(&key.len())
            && key
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_');
        if !valid_key {
            return Err("Greeting keys must use lowercase letters or underscores.".to_string());
        }
        let greeting = trimmed_text(value, "greeting", 80)?;
        if greeting.is_empty() {
            return Err("Greeting value cannot be empty.".to_string());
        }
        clean_greetings.insert(key.clone(), json!(greeting));
    }
    Ok(json!({
        "language": language,
        "body": body,
        "greetings": clean_greetings
    }))
}

fn update_templates(ctx: &Ctx) -> Reply {
    let object = match required_object(&ctx.body, "The templates") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["templates", "revision"], "The templates") {
        return Reply::error(400, error);
    }
    let Some(list) = object.get("templates").and_then(Value::as_array) else {
        return Reply::error(400, "templates must be a list.");
    };
    if list.len() > 20 {
        return Reply::error(400, "templates accepts at most 20 items.");
    }
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "The templates revision must be a whole number.");
    };
    if revision < 0 {
        return Reply::error(400, "The templates revision must be 0 or more.");
    }
    let mut clean = Vec::with_capacity(list.len());
    let mut languages = BTreeSet::new();
    for item in list {
        let template = match validate_template(item) {
            Ok(template) => template,
            Err(error) => return Reply::error(400, error),
        };
        let language = text(&template, "language");
        if !languages.insert(language.clone()) {
            return Reply::error(
                400,
                format!("There are two {language} templates. Keep one per language."),
            );
        }
        clean.push(template);
    }
    let state = profile_state(ctx.store);
    let current_revision = int_field(&state, "templatesRevision").unwrap_or(0);
    if revision != current_revision {
        return Reply::error(
            409,
            "The templates changed while you were editing them. Reload them, then make your change again.",
        );
    }
    let previous = saved_templates(ctx.store);
    let mut next = Vec::with_capacity(clean.len());
    for template in clean {
        let language = text(&template, "language");
        let existing = previous
            .iter()
            .find(|entry| text(entry, "language").eq_ignore_ascii_case(&language));
        let next_revision = match existing {
            Some(existing) => {
                let same = existing.get("body") == template.get("body")
                    && existing.get("greetings") == template.get("greetings");
                if same {
                    int_field(existing, "revision").unwrap_or(1)
                } else {
                    int_field(existing, "revision").unwrap_or(1) + 1
                }
            }
            None => 1,
        };
        next.push(json!({
            "language": language,
            "body": template["body"].clone(),
            "greetings": template["greetings"].clone(),
            "revision": next_revision
        }));
    }
    ctx.store.set_setting(
        "job_templates",
        &json!({ "templates": next, "examples": false, "revision": current_revision + 1 }),
    );
    let mut stored = ctx
        .store
        .setting("job_profile")
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    stored["templatesRevision"] = json!(current_revision + 1);
    ctx.store.set_setting("job_profile", &stored);
    let changed: Vec<String> = saved_templates(ctx.store)
        .iter()
        .filter(|template| {
            previous
                .iter()
                .find(|entry| text(entry, "language") == text(template, "language"))
                .is_none_or(|entry| entry.get("body") != template.get("body"))
        })
        .map(|template| text(template, "language"))
        .collect();
    rewritten(ctx.store, ctx.owner, &changed);
    notify_jobs(ctx);
    Reply::ok(templates_view(ctx.store))
}

#[derive(Clone)]
struct JobLimits {
    no_accept_days: i64,
    no_reply_days: i64,
    wave_size: i64,
    wave_max: i64,
    daily_invites: i64,
    weekly_invites: i64,
    apply_daily: i64,
    apply_per_company: i64,
    follow_up_days: i64,
}

impl JobLimits {
    fn from_state(state: &Value) -> Self {
        let profile = &state["profile"];
        let int = |pointer: &str, fallback: i64| {
            profile
                .pointer(pointer)
                .and_then(Value::as_i64)
                .unwrap_or(fallback)
        };
        Self {
            no_accept_days: int("/noLuck/noAcceptDays", 7),
            no_reply_days: int("/noLuck/noReplyDays", 5),
            wave_size: int("/waves/size", 5),
            wave_max: int("/waves/max", 10),
            daily_invites: int("/inviteLimits/daily", 15),
            weekly_invites: int("/inviteLimits/weekly", 80),
            apply_daily: int("/applyLimits/daily", 3),
            apply_per_company: int("/applyLimits/perCompany", 2),
            follow_up_days: int("/followUpDays", 3),
        }
    }

    fn value(&self) -> Value {
        json!({
            "noAcceptDays": self.no_accept_days,
            "noReplyDays": self.no_reply_days,
            "waves": { "size": self.wave_size, "max": self.wave_max },
            "apply": { "daily": self.apply_daily, "perCompany": self.apply_per_company }
        })
    }
}

pub(super) struct AutoApply {
    pub due: Vec<(String, String)>,
    pub started_today: i64,
    pub daily: i64,
    pub per_company: i64,
}

pub(super) fn auto_started_today(store: &Store, owner: &str) -> i64 {
    let day = iso_ms(local_day_start(store, 0));
    store
        .on_or_after_day("job_events", &["createdAt"], &day)
        .unwrap_or_default()
        .iter()
        .filter(|event| {
            text(event, "owner") == owner
                && text(event, "kind") == "apply_started"
                && text(event, "source") == "apply-auto"
        })
        .count() as i64
}

pub(super) fn auto_daily_limit(store: &Store) -> i64 {
    JobLimits::from_state(&profile_state(store)).apply_daily
}

pub(super) fn auto_apply(store: &Store, owner: &str) -> AutoApply {
    let limits = JobLimits::from_state(&profile_state(store));
    let mut due: Vec<(String, String, i64)> = summaries(store, owner, None, None)
        .into_iter()
        .map(|summary| summary.company)
        .filter(|company| {
            company.pointer("/noLuck/choice").and_then(Value::as_str) == Some("auto")
                && company.pointer("/noLuck/by").and_then(Value::as_str) == Some("rule")
                && company
                    .get("openPostings")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    > 0
                && company
                    .pointer("/applyChat/state")
                    .and_then(Value::as_str)
                    .is_none_or(|state| state == "lost")
        })
        .map(|company| {
            let since = millis(company.pointer("/noLuck/since").and_then(Value::as_str));
            (
                text(&company, "id"),
                text(&company, "name"),
                since.unwrap_or(0),
            )
        })
        .collect();
    due.sort_by(|left, right| (left.2, &left.0).cmp(&(right.2, &right.0)));
    let started_today = auto_started_today(store, owner);
    AutoApply {
        due: due.into_iter().map(|(id, name, _)| (id, name)).collect(),
        started_today,
        daily: limits.apply_daily,
        per_company: limits.apply_per_company,
    }
}

pub(super) fn company_key(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let mut words: Vec<String> = lower
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    const LEGAL: [&str; 30] = [
        "inc",
        "incorporated",
        "corp",
        "corporation",
        "co",
        "company",
        "ltd",
        "limited",
        "llc",
        "llp",
        "lp",
        "plc",
        "gmbh",
        "ag",
        "sa",
        "sas",
        "sarl",
        "srl",
        "spa",
        "bv",
        "nv",
        "ab",
        "as",
        "oy",
        "pty",
        "pvt",
        "sae",
        "sal",
        "fze",
        "fzco",
    ];
    while words.len() > 1
        && words
            .last()
            .is_some_and(|word| LEGAL.contains(&word.as_str()))
    {
        words.pop();
    }
    words.join(" ")
}

pub(super) fn short_name(name: &str) -> Option<(String, String)> {
    static SPLIT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i),\s+(?:now|formerly)\s+|\s+\(").expect("short name pattern")
    });
    let cleaned = clean_word(name, 160);
    let short = SPLIT.split(&cleaned).next().unwrap_or("").to_string();
    let key = employer_key(&short);
    (!key.is_empty() && key != employer_key(name)).then_some((short, key))
}

pub(super) fn employer_key(name: &str) -> String {
    if super::job_sources::placeholder_company(name) {
        String::new()
    } else {
        company_key(name)
    }
}

pub(super) fn spoken_company(name: &str) -> String {
    short_name(name).map_or_else(|| name.to_string(), |(short, _)| short)
}

pub(super) fn company_named(store: &Store, owner: &str, name: &str) -> Option<String> {
    job_companies::find(&owned_docs(store, "job_companies", owner), name, None).map(|(id, _)| id)
}

fn name_words(key: &str) -> Vec<String> {
    [super::locale::Lang::English, super::locale::Lang::Arabic]
        .into_iter()
        .flat_map(|lang| {
            lang.say(key, &[])
                .split('|')
                .filter(|word| !word.is_empty())
                .map(str::to_string)
                .collect::<Vec<String>>()
        })
        .collect()
}

pub(super) fn first_name(name: &str) -> String {
    let characters: Vec<char> = name.chars().collect();
    let mut spaced = String::with_capacity(name.len());
    for (index, character) in characters.iter().enumerate() {
        spaced.push(*character);
        if matches!(character, '.' | '/')
            && characters
                .get(index + 1..index + 3)
                .is_some_and(|next| next.iter().all(|letter| letter.is_alphabetic()))
        {
            spaced.push(' ');
        }
    }
    let mut words: Vec<&str> = spaced.split_whitespace().collect();
    let titles = name_words("jobs.name_titles");
    while words.len() > 1 && titles.contains(&words[0].trim_end_matches(['.', '/']).to_lowercase())
    {
        words.remove(0);
    }
    let joined = name_words("jobs.name_joined");
    let mut count = 1;
    while count < words.len() && joined.contains(&words[count - 1].to_lowercase()) {
        count += 1;
    }
    let first = words[..count.min(words.len())].join(" ");
    if first.chars().count() >= 3 && first.chars().all(char::is_uppercase) {
        let mut letters = first.chars();
        letters
            .next()
            .into_iter()
            .map(String::from)
            .chain([letters.as_str().to_lowercase()])
            .collect()
    } else {
        first
    }
}

fn person_times(person: &Value) -> Map<String, Value> {
    person
        .get("times")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn person_time(person: &Value, status: &str) -> Option<i64> {
    let times = person_times(person);
    millis(
        times
            .get(status)
            .and_then(Value::as_str)
            .or_else(|| person.get(format!("{status}At")).and_then(Value::as_str)),
    )
}

fn person_status(person: &Value) -> String {
    text(person, "status")
}

pub(super) fn invite_counts(store: &Store, owner: &str) -> (i64, i64) {
    let today = local_day_start(store, 0);
    let week = local_day_start(store, 6);
    let mut today_count = 0;
    let mut week_count = 0;
    let deleted = store
        .job_events_since(owner, "deleted_invite", &iso_ms(week), 1000)
        .unwrap_or_else(|error| {
            eprintln!("Could not count deleted invites: {error}");
            Vec::new()
        });
    let kept = owned_docs(store, "job_people", owner)
        .into_iter()
        .filter_map(|person| person_time(&person, "invited"));
    for invited in kept.chain(
        deleted
            .iter()
            .filter_map(|event| millis(Some(&text(event, "createdAt")))),
    ) {
        if invited >= week {
            week_count += 1;
        }
        if invited >= today {
            today_count += 1;
        }
    }
    (today_count, week_count)
}

fn chance_end(person: &Value, limits: &JobLimits) -> Option<i64> {
    match person_status(person).as_str() {
        "invited" => person_time(person, "invited")
            .or_else(|| millis(Some(&text(person, "createdAt"))))
            .map(|at| at + limits.no_accept_days * DAY_MS),
        "asked" => person_time(person, "asked").map(|at| at + limits.no_reply_days * DAY_MS),
        "declined" => Some(person_time(person, "declined").unwrap_or(0)),
        _ => None,
    }
}

fn automatic_no_luck(people: &[Value], limits: &JobLimits, now: i64) -> Option<i64> {
    if (people.len() as i64) < limits.wave_max
        || people
            .iter()
            .any(|person| person_status(person) == "referred")
    {
        return None;
    }
    let mut since = 0;
    for person in people {
        let end = chance_end(person, limits)?;
        if end > now {
            return None;
        }
        since = since.max(end);
    }
    Some(since)
}

fn company_waves(people: &[Value], limits: &JobLimits, invites: (i64, i64), now: i64) -> Value {
    let size = limits.wave_size.max(1);
    let max = limits.wave_max;
    let invited = people.len() as i64;
    let ends: Vec<Option<i64>> = people
        .iter()
        .map(|person| chance_end(person, limits))
        .collect();
    let within: Vec<Option<i64>> = ends
        .iter()
        .filter(|end| end.is_none_or(|value| value > now))
        .cloned()
        .collect();
    let allowance = (limits.daily_invites - invites.0)
        .min(limits.weekly_invites - invites.1)
        .max(0);
    let in_wave = invited % size;
    let full = invited > 0 && in_wave == 0;
    let wave = ((invited + size - 1) / size).max(1);
    let owed = people
        .iter()
        .enumerate()
        .filter(|(index, person)| {
            ends[*index].is_none()
                && matches!(person_status(person).as_str(), "accepted" | "replied")
        })
        .count() as i64;
    let over = if invites.0 > limits.daily_invites {
        json!("day")
    } else if invites.1 > limits.weekly_invites {
        json!("week")
    } else {
        Value::Null
    };
    let base = |state: &str, wave: i64, in_wave: i64, left: i64, more: i64, until: Value| {
        json!({
            "state": state,
            "wave": wave,
            "inWave": in_wave,
            "left": left,
            "more": more,
            "invited": invited,
            "size": size,
            "max": max,
            "today": invites.0,
            "week": invites.1,
            "daily": limits.daily_invites,
            "weekly": limits.weekly_invites,
            "over": over,
            "until": until,
            "owed": owed
        })
    };
    if people
        .iter()
        .any(|person| person_status(person) == "referred")
    {
        return base(
            "stopped",
            wave,
            if full { size } else { in_wave },
            0,
            0,
            Value::Null,
        );
    }
    if !full && invited < max {
        let left = (size - in_wave).min(max - invited);
        return base(
            "open",
            invited / size + 1,
            in_wave,
            left,
            left.min(allowance),
            Value::Null,
        );
    }
    if !within.is_empty() {
        let until = if within.iter().all(Option::is_some) {
            json!(iso_ms(
                within.iter().flatten().copied().max().unwrap_or(now)
            ))
        } else {
            Value::Null
        };
        return base(
            "waiting",
            wave,
            if full { size } else { in_wave },
            0,
            0,
            until,
        );
    }
    if invited < max {
        let left = size.min(max - invited);
        return base("next", wave + 1, 0, left, left.min(allowance), Value::Null);
    }
    base(
        "done",
        wave,
        if full { size } else { in_wave },
        0,
        0,
        Value::Null,
    )
}

fn apply_chat(store: &Store, owner: &str, company: &Value) -> Value {
    let session = text(company, "applySessionId");
    if session.is_empty() {
        return Value::Null;
    }
    let task = owned_get(store, "tasks", owner, &session);
    let state = if task.is_some() {
        "open"
    } else if millis(Some(&text(company, "applyStartedAt")))
        .is_some_and(|value| value > now_ms() - 120_000)
    {
        "starting"
    } else {
        "lost"
    };
    let progress = if let Some(task) = task.as_ref().filter(|_| state == "open") {
        let session_id = text(task, "sessionId");
        let working_turn = owned_docs(store, "turns", owner).iter().any(|turn| {
            text(turn, "sessionId") == session_id
                && matches!(text(turn, "status").as_str(), "queued" | "running")
        });
        let waiting = task
            .get("waitingFor")
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty());
        let next_check =
            millis(Some(&text(task, "nextCheck"))).is_some_and(|value| value > now_ms());
        if text(task, "state") != "open" {
            json!("done")
        } else if working_turn || waiting || next_check {
            json!("working")
        } else {
            json!("needs_you")
        }
    } else {
        Value::Null
    };
    json!({
        "id": session,
        "state": state,
        "progress": progress,
        "by": company.get("applyBy").cloned().unwrap_or(Value::Null)
    })
}

pub(super) fn people_link(company: &Value) -> Value {
    let slug = text(company, "linkedinSlug");
    let url = if slug.is_empty() {
        format!(
            "https://www.linkedin.com/search/results/companies/?keywords={}",
            crate::util::url_encode_component(&text(company, "name"))
        )
    } else {
        format!(
            "https://www.linkedin.com/company/{}/people/",
            crate::util::url_encode_component(&slug)
        )
    };
    json!({ "url": url, "page": !slug.is_empty() })
}

pub(super) fn apply_chat_busy(store: &Store, owner: &str, company: &Value) -> bool {
    let chat = apply_chat(store, owner, company);
    chat["state"] == "starting" || chat["state"] == "open" && chat["progress"] != "done"
}

struct CompanySummary {
    company: Value,
    filters: BTreeSet<String>,
    active: i64,
}

#[allow(clippy::too_many_arguments)]
fn company_summary(
    store: &Store,
    owner: &str,
    company: &Value,
    people: &[Value],
    postings: &[Value],
    limits: &JobLimits,
    invites: (i64, i64),
    now: i64,
) -> CompanySummary {
    let id = text(company, "id");
    let status = text(company, "status");
    let open = || {
        postings.iter().filter(|posting| {
            matches!(text(posting, "status").as_str(), "new" | "shortlisted")
                && !job_postings::closed(posting)
        })
    };
    let open_postings = open().count() as i64;
    let best_score = open()
        .filter_map(|posting| posting.get("score").and_then(Value::as_f64))
        .reduce(f64::max);
    let rule = if status == "auto" {
        automatic_no_luck(people, limits, now)
    } else {
        None
    };
    let no_luck = if status == "no_luck" {
        json!({
            "value": true,
            "by": company.get("noLuckBy").and_then(Value::as_str).unwrap_or("owner"),
            "since": company.get("noLuckAt").cloned().unwrap_or(Value::Null),
            "choice": "no_luck"
        })
    } else if status == "auto" && rule.is_some() {
        json!({
            "value": true,
            "by": "rule",
            "since": rule.map(iso_ms),
            "choice": "auto"
        })
    } else {
        json!({
            "value": false,
            "by": Value::Null,
            "since": Value::Null,
            "choice": if status.is_empty() { "auto" } else { status.as_str() }
        })
    };
    let mut counts = [0_i64; 5];
    for person in people {
        let index = match person_status(person).as_str() {
            "invited" => 0,
            "accepted" => 1,
            "asked" => 2,
            "replied" => 3,
            "referred" => 4,
            _ => continue,
        };
        counts[index] += 1;
    }
    let stage = |person: &Value| match person_status(person).as_str() {
        "invited" => 0,
        "accepted" => 1,
        "asked" => 2,
        "replied" | "declined" => 3,
        "referred" => 4,
        _ => 0,
    };
    let reached = |from: i64| people.iter().filter(|person| stage(person) >= from).count() as i64;
    let waves = company_waves(people, limits, invites, now);
    let active = people
        .iter()
        .filter_map(|person| millis(Some(&text(person, "updatedAt"))))
        .max()
        .unwrap_or(0)
        .max(if status == "auto" {
            0
        } else {
            millis(Some(&text(company, "updatedAt"))).unwrap_or(0)
        });
    let outcome = company
        .get("outcome")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .and_then(|label| {
            company
                .get("outcomeAt")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(|at| json!({ "label": label, "at": at }))
        })
        .unwrap_or(Value::Null);
    let follow_ups = people
        .iter()
        .filter(|person| {
            person_status(person) == "asked"
                && person
                    .get("followUp")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
                && person_time(person, "asked")
                    .is_some_and(|at| at + limits.follow_up_days * DAY_MS <= now)
        })
        .count() as i64;
    let mut filters = BTreeSet::new();
    let no_luck_value = bool_field(&no_luck, "value");
    if !people.is_empty() || open_postings > 0 || status != "auto" {
        filters.insert("all".to_string());
    }
    if no_luck_value {
        filters.insert("no_luck".to_string());
    } else {
        if people
            .iter()
            .any(|person| person_status(person) == "invited")
        {
            filters.insert("waiting".to_string());
        }
        if people
            .iter()
            .any(|person| person_status(person) == "accepted")
        {
            filters.insert("to_ask".to_string());
        }
        if people.iter().any(|person| person_status(person) == "asked") {
            filters.insert("asked".to_string());
        }
        if text(&waves, "state") == "next" {
            filters.insert("next_wave".to_string());
        }
    }
    if people
        .iter()
        .any(|person| person_status(person) == "replied")
        || !outcome.is_null()
    {
        filters.insert("replied".to_string());
        filters.insert("all".to_string());
    }
    CompanySummary {
        company: json!({
            "id": id,
            "name": text(company, "name"),
            "linkedinUrl": company.get("linkedinSlug").and_then(Value::as_str).filter(|slug| !slug.is_empty()).map(|slug| format!("https://www.linkedin.com/company/{}/", crate::util::url_encode_component(slug))),
            "aliases": job_companies::alias_names(company),
            "peopleLink": people_link(company),
            "careersUrl": company.get("careersUrl").cloned().unwrap_or(Value::Null),
            "openPostings": open_postings,
            "bestScore": best_score,
            "counts": {
                "invited": people.len() as i64,
                "accepted": reached(1),
                "asked": reached(2),
                "replied": reached(3),
                "referred": counts[4]
            },
            "noLuck": no_luck,
            "applyChat": apply_chat(store, owner, company),
            "waves": waves,
            "revision": int_field(company, "revision").unwrap_or(0),
            "lastActivityAt": if active > 0 { json!(iso_ms(active)) } else { Value::Null },
            "outcome": outcome,
            "followUps": follow_ups
        }),
        filters,
        active,
    }
}

fn parse_company_query(ctx: &Ctx) -> Result<(String, Option<String>, usize), String> {
    let mut filter = "all".to_string();
    let mut search = None;
    let mut limit = 100_usize;
    for (key, value) in ctx.query {
        match key.as_str() {
            "filter" => {
                if !COMPANY_FILTERS.contains(&value.as_str()) {
                    return Err("Choose a valid companies filter.".to_string());
                }
                filter = value.clone();
            }
            "search" => {
                let trimmed = value.trim();
                if trimmed.is_empty() || trimmed.chars().count() > 80 {
                    return Err("The search must be 1 to 80 characters.".to_string());
                }
                search = Some(trimmed.to_string());
            }
            "limit" => {
                let parsed = value
                    .parse::<i64>()
                    .map_err(|_| "The limit must be a whole number.".to_string())?;
                if !(1..=MOST_LISTED).contains(&parsed) {
                    return Err(format!("The limit must be between 1 and {MOST_LISTED}."));
                }
                limit = parsed as usize;
            }
            other => {
                return Err(format!(
                    "Unexpected field '{other}' in the companies filter."
                ));
            }
        }
    }
    Ok((filter, search, limit))
}

fn summaries(
    store: &Store,
    owner: &str,
    id: Option<&str>,
    search: Option<&str>,
) -> Vec<CompanySummary> {
    let state = profile_state(store);
    let limits = JobLimits::from_state(&state);
    let invites = invite_counts(store, owner);
    let now = now_ms();
    let search = search.map(str::to_lowercase);
    let people = owned_docs(store, "job_people", owner);
    let postings = owned_docs(store, "job_postings", owner);
    owned_docs(store, "job_companies", owner)
        .into_iter()
        .filter(|company| id.is_none_or(|wanted| text(company, "id") == wanted))
        .filter(|company| {
            let Some(search) = search.as_deref() else {
                return true;
            };
            text(company, "name").to_lowercase().contains(search)
                || (!company_key(search).is_empty()
                    && std::iter::once(text(company, "key"))
                        .chain(job_companies::alias_keys(company))
                        .any(|key| key.contains(&company_key(search))))
        })
        .map(|company| {
            let company_id = text(&company, "id");
            let company_people: Vec<Value> = people
                .iter()
                .filter(|person| text(person, "companyId") == company_id)
                .cloned()
                .collect();
            let company_postings: Vec<Value> = postings
                .iter()
                .filter(|posting| text(posting, "companyId") == company_id)
                .cloned()
                .collect();
            company_summary(
                store,
                owner,
                &company,
                &company_people,
                &company_postings,
                &limits,
                invites,
                now,
            )
        })
        .collect()
}

fn list_companies(ctx: &Ctx) -> Reply {
    let (filter, search, limit) = match parse_company_query(ctx) {
        Ok(query) => query,
        Err(error) => return Reply::error(400, error),
    };
    Reply::ok(company_list_view(
        ctx.store,
        ctx.owner,
        &filter,
        search.as_deref(),
        limit,
    ))
}

pub(super) fn company_list_view(
    store: &Store,
    owner: &str,
    filter: &str,
    search: Option<&str>,
    limit: usize,
) -> Value {
    let state = profile_state(store);
    let limits = JobLimits::from_state(&state);
    let invites = invite_counts(store, owner);
    let list = summaries(store, owner, None, search);
    let mut counts = Map::new();
    for name in COMPANY_FILTERS {
        counts.insert(name.to_string(), json!(0));
    }
    for entry in &list {
        for name in &entry.filters {
            if let Some(value) = counts.get_mut(name) {
                let count = value.as_i64().unwrap_or(0) + 1;
                *value = json!(count);
            }
        }
    }
    let mut chosen: Vec<&CompanySummary> = list
        .iter()
        .filter(|entry| entry.filters.contains(filter))
        .collect();
    chosen.sort_by(|left, right| {
        right
            .active
            .cmp(&left.active)
            .then_with(|| {
                let left_score = left
                    .company
                    .get("bestScore")
                    .and_then(Value::as_f64)
                    .unwrap_or(-1.0);
                let right_score = right
                    .company
                    .get("bestScore")
                    .and_then(Value::as_f64)
                    .unwrap_or(-1.0);
                right_score
                    .partial_cmp(&left_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| {
                int_field(&right.company, "openPostings")
                    .unwrap_or(0)
                    .cmp(&int_field(&left.company, "openPostings").unwrap_or(0))
            })
            .then_with(|| {
                text(&left.company, "name")
                    .to_lowercase()
                    .cmp(&text(&right.company, "name").to_lowercase())
            })
    });
    json!({
        "companies": chosen.iter().take(limit).map(|entry| entry.company.clone()).collect::<Vec<Value>>(),
        "total": chosen.len(),
        "counts": counts,
        "limits": limits.value(),
        "invites": {
            "today": invites.0,
            "week": invites.1,
            "daily": limits.daily_invites,
            "weekly": limits.weekly_invites
        }
    })
}

pub(super) fn company_detail(store: &Store, owner: &str, id: &str) -> Option<Value> {
    let found = summaries(store, owner, Some(id), None).into_iter().next()?;
    let state = profile_state(store);
    let limits = JobLimits::from_state(&state);
    let mut people: Vec<Value> = owned_docs(store, "job_people", owner)
        .into_iter()
        .filter(|person| text(person, "companyId") == id)
        .collect();
    people.sort_by(|left, right| {
        let order = |person: &Value| match person_status(person).as_str() {
            "accepted" => 0,
            "replied" => 1,
            "asked" => 2,
            "invited" => 3,
            "referred" => 4,
            "declined" => 5,
            _ => 6,
        };
        order(left)
            .cmp(&order(right))
            .then_with(|| text(right, "updatedAt").cmp(&text(left, "updatedAt")))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    let mut postings: Vec<Value> = owned_docs(store, "job_postings", owner)
        .into_iter()
        .filter(|posting| text(posting, "companyId") == id)
        .collect();
    postings.sort_by(posting_order);
    let first = super::job_events::first_drafts(store, owner);
    let viewer = job_openings::viewer(store, owner);
    let mut detail = found.company;
    detail["people"] = Value::Array(
        people
            .iter()
            .map(|person| person_view_in(store, person, first.as_ref(), &viewer))
            .collect(),
    );
    detail["opening"] = job_openings::for_company(store, owner, id)
        .map_or(Value::Null, |opening| viewer.view(&opening));
    detail["openings"] = Value::Array(job_openings::choices(store, owner, id));
    detail["postings"] = Value::Array(
        postings
            .iter()
            .map(|posting| posting_view(store, owner, posting))
            .collect(),
    );
    detail["limits"] = limits.value();
    Some(detail)
}

fn get_company(ctx: &Ctx, id: &str) -> Reply {
    let id = match parse_uuid(id, "The company id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    match company_detail(ctx.store, ctx.owner, &id) {
        Some(detail) => Reply::ok(detail),
        None => Reply::error(404, "Company not found."),
    }
}

pub(super) struct NoLuckChoice {
    pub marked: Option<bool>,
    revision: Option<i64>,
}

pub(super) fn parse_no_luck(body: &Value) -> Result<NoLuckChoice, String> {
    let object = required_object(body, "The no-luck choice")?;
    strict_keys(object, &["noLuck", "revision"], "The no-luck choice")?;
    let Some(choice) = object.get("noLuck") else {
        return Err("The no-luck choice needs noLuck.".to_string());
    };
    if !choice.is_boolean() && !choice.is_null() {
        return Err("The no-luck choice must be true, false or null.".to_string());
    }
    let revision = match object.get("revision") {
        None => None,
        Some(value) => match value.as_i64() {
            Some(number) if number >= 0 => Some(number),
            _ => {
                return Err("The company revision must be a whole number of 0 or more.".to_string());
            }
        },
    };
    if choice.as_bool() != Some(true) && revision.is_none() {
        return Err(
            "Unticking or handing the choice back to Nod needs the company's revision.".to_string(),
        );
    }
    Ok(NoLuckChoice {
        marked: choice.as_bool(),
        revision,
    })
}

pub(super) fn mark_no_luck(
    store: &Store,
    owner: &str,
    id: &str,
    choice: &NoLuckChoice,
    by: &str,
) -> Result<(), (u16, String)> {
    let Some(mut company) = owned_get(store, "job_companies", owner, id) else {
        return Err((404, "Company not found.".to_string()));
    };
    let current_revision = int_field(&company, "revision").unwrap_or(0);
    if choice.marked != Some(true) && choice.revision != Some(current_revision) {
        return Err((409, COMPANY_CHANGED.to_string()));
    }
    let status = match choice.marked {
        Some(true) => "no_luck",
        Some(false) => "keep_trying",
        None => "auto",
    };
    let taken_over = status == "no_luck" && by == "owner" && text(&company, "noLuckBy") != "owner";
    if text(&company, "status") != status || taken_over {
        company["status"] = json!(status);
        company["noLuckAt"] = if status == "no_luck" {
            json!(iso_now())
        } else {
            Value::Null
        };
        company["noLuckBy"] = if status == "no_luck" {
            json!(by)
        } else {
            Value::Null
        };
        company["revision"] = json!(current_revision + 1);
        company["updatedAt"] = json!(iso_now());
        store
            .put("job_companies", id, &company)
            .map_err(|error| (500, error))?;
    }
    Ok(())
}

fn set_company_no_luck(ctx: &Ctx, id: &str) -> Reply {
    let choice = match parse_no_luck(&ctx.body) {
        Ok(choice) => choice,
        Err(error) => return Reply::error(400, error),
    };
    let id = match parse_uuid(id, "The company id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    if let Err(failure) = mark_no_luck(ctx.store, ctx.owner, &id, &choice, "owner") {
        return refused(failure);
    }
    let apply = if choice.marked == Some(true) {
        super::job_apply::continue_or_start(ctx, &id)
    } else {
        Value::Null
    };
    notify_jobs(ctx);
    Reply::ok(json!({
        "company": get_company_view(ctx.store, ctx.owner, &id),
        "apply": apply
    }))
}

fn get_company_view(store: &Store, owner: &str, id: &str) -> Value {
    company_detail(store, owner, id).unwrap_or(Value::Null)
}

fn person_owner(person: &Value) -> String {
    let owner = text(person, "owner");
    if owner.is_empty() {
        super::OWNER.to_string()
    } else {
        owner
    }
}

pub(super) fn person_view(store: &Store, person: &Value) -> Value {
    let owner = person_owner(person);
    let first = super::job_events::first_drafts(store, &owner);
    person_view_in(
        store,
        person,
        first.as_ref(),
        &job_openings::viewer(store, &owner),
    )
}

pub(super) fn people_views(store: &Store, owner: &str, people: &[Value]) -> Vec<Value> {
    let first = super::job_events::first_drafts(store, owner);
    let viewer = job_openings::viewer(store, owner);
    people
        .iter()
        .map(|person| person_view_in(store, person, first.as_ref(), &viewer))
        .collect()
}

fn person_view_in(
    store: &Store,
    person: &Value,
    first: Option<&std::collections::HashSet<String>>,
    viewer: &job_openings::Viewer,
) -> Value {
    let times = person_times(person);
    let mut clean_times = Map::new();
    for status in PERSON_STATUSES {
        if let Some(time) = times
            .get(status)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            clean_times.insert(status.to_string(), json!(time));
        }
    }
    let status = person_status(person);
    let draft = text(person, "draft");
    let draft_state = text(person, "draftState");
    let draft_info = if draft.is_empty() && draft_state.is_empty() {
        Value::Null
    } else {
        let language = text(person, "draftLanguage");
        let chosen = language_or(&language, &text(person, "language"));
        let templates = saved_templates(store);
        let profile = profile_state(store);
        let fallback = profile
            .pointer("/profile/languageRule/default")
            .and_then(Value::as_str)
            .unwrap_or("en");
        let greeting = template_for(&templates, &chosen, fallback)
            .map(|template| greeting_for(&template, store))
            .unwrap_or_default();
        json!({
            "text": show_draft(&draft, &greeting),
            "raw": draft,
            "state": if draft_state.is_empty() { "edited" } else { draft_state.as_str() },
            "reason": text(person, "draftReason"),
            "note": text(person, "draftNote"),
            "early": super::job_events::is_early_in(first, &text(person, "id")),
            "language": language,
            "languageBy": person.get("draftLanguageBy").cloned().unwrap_or(Value::Null),
            "templateRevision": person.get("draftTemplateRevision").cloned().unwrap_or(Value::Null),
            "missing": person.get("draftMissing").cloned().unwrap_or_else(|| json!([])),
            "editedBy": if draft_state == "edited" {
                let edited_by = text(person, "draftEditedBy");
                json!(if edited_by.is_empty() { "owner".to_string() } else { edited_by })
            } else {
                Value::Null
            },
            "at": person.get("draftAt").cloned().unwrap_or(Value::Null),
            "otherPosition": !draft.is_empty()
                && !job_openings::names_opening(
                    &draft,
                    job_openings::saved_opening(&person["opening"]).as_ref()
                )
        })
    };
    let limits = JobLimits::from_state(&profile_state(store));
    let follow_up = if status == "asked" {
        match person_time(person, "asked") {
            Some(asked) => {
                let follow_up_state = text(person, "followUp");
                let follow_up_at = text(person, "followUpAt");
                if !follow_up_state.is_empty() && !follow_up_at.is_empty() {
                    json!({ "state": follow_up_state, "at": follow_up_at })
                } else {
                    let due = asked + limits.follow_up_days * DAY_MS;
                    json!({
                        "state": if due <= now_ms() { "due" } else { "waiting" },
                        "at": iso_ms(due)
                    })
                }
            }
            None => Value::Null,
        }
    } else {
        Value::Null
    };
    let profile_key = text(person, "profileKey");
    json!({
        "id": text(person, "id"),
        "companyId": text(person, "companyId"),
        "name": text(person, "name"),
        "headline": text(person, "headline"),
        "language": text(person, "language"),
        "profileKey": profile_key,
        "profileUrl": format!("https://www.linkedin.com/in/{}/", crate::util::url_encode_component(&profile_key)),
        "messageUrl": person.get("memberUrn").and_then(Value::as_str).filter(|urn| !urn.is_empty()).map(|urn| format!("https://www.linkedin.com/messaging/compose/?recipient={}", crate::util::url_encode_component(urn))),
        "status": status,
        "statusAt": clean_times.get(&person_status(person)).cloned().unwrap_or(Value::Null),
        "times": clean_times,
        "opening": viewer.opening(&person["opening"]),
        "draft": draft,
        "draftRevision": int_field(person, "draftRevision").unwrap_or(0),
        "draftInfo": draft_info,
        "revision": int_field(person, "revision").unwrap_or(0),
        "updatedAt": text(person, "updatedAt"),
        "followUp": follow_up
    })
}

fn language_or(value: &str, fallback: &str) -> String {
    if value.is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn opening_key(person: &Value) -> Option<job_openings::StoredOpening> {
    job_openings::saved_opening(&person["opening"])
}

pub(super) fn draft_after_change(
    store: &Store,
    owner: &str,
    before: &Value,
    after: &Value,
    replace: bool,
) {
    let status = person_status(after);
    let accepted = status == "accepted" && person_status(before) != "accepted";
    let moved = (opening_key(before) != opening_key(after)
        || text(before, "companyId") != text(after, "companyId"))
        && matches!(status.as_str(), "invited" | "accepted");
    let prepared = !text(after, "draft").is_empty()
        || !text(after, "draftState").is_empty()
        || (status == "accepted" && !accepted);
    if (moved || text(before, "language") != text(after, "language")) && prepared {
        let _ = make_draft(store, owner, after, replace, moved, Map::new());
    }
    if accepted && let Some(person) = owned_get(store, "job_people", owner, &text(after, "id")) {
        maybe_make_draft(store, owner, &person, true, Map::new());
    }
}

fn rewritten(store: &Store, owner: &str, languages: &[String]) {
    if languages.is_empty() {
        return;
    }
    let templates = saved_templates(store);
    let state = profile_state(store);
    let fallback = state
        .pointer("/profile/languageRule/default")
        .and_then(Value::as_str)
        .unwrap_or("en");
    let mut people: Vec<Value> = owned_docs(store, "job_people", owner)
        .into_iter()
        .filter(|person| {
            person_status(person) == "accepted"
                && !matches!(text(person, "draftState").as_str(), "" | "edited")
        })
        .collect();
    people.sort_by(|left, right| {
        person_time(left, "accepted")
            .cmp(&person_time(right, "accepted"))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    for person in people {
        let language = language_or(&text(&person, "draftLanguage"), &text(&person, "language"));
        if template_for(&templates, &language, fallback)
            .is_some_and(|used| languages.contains(&text(&used, "language")))
        {
            let _ = make_draft(store, owner, &person, false, false, Map::new());
        }
    }
}

const COMPANY_CHANGED: &str =
    "This company changed since you loaded it. Reload it, then make your choice again.";
const PERSON_CHANGED: &str =
    "This person changed since you loaded the company. Reload it, then make your change again.";

pub(super) fn refused((status, error): job_openings::Failure) -> Reply {
    let code = match error.as_str() {
        job_openings::CLOSED_POSTING => "job_closed",
        job_openings::WRONG_POSTING => "job_wrong_posting",
        COMPANY_CHANGED => "job_company_changed",
        PERSON_CHANGED => "job_person_changed",
        "Company not found." => "job_company_gone",
        "Person not found." => "job_person_gone",
        "That company name can't be tracked; use the employer's real name." => "job_company_name",
        _ => return Reply::error(status, error),
    };
    Reply::coded(status, code, error)
}

pub(super) fn choose_opening(
    store: &Store,
    owner: &str,
    company_id: &str,
    choice: Option<&job_openings::OpeningChoice>,
) -> Result<(), job_openings::Failure> {
    let chosen = choice
        .map(|choice| job_openings::chosen(store, owner, company_id, choice))
        .transpose()?;
    let Some(mut company) = owned_get(store, "job_companies", owner, company_id) else {
        return Err((404, "Company not found.".to_string()));
    };
    let withdrawn = job_openings::saved_opening(&company["opening"]);
    company["opening"] = chosen.map_or(Value::Null, |opening| opening.value());
    store
        .put("job_companies", company_id, &company)
        .map_err(|error| (500, error))?;
    let next = job_openings::for_company(store, owner, company_id);
    if next.is_none() && withdrawn.is_none() {
        return Ok(());
    }
    let mut people: Vec<Value> = owned_docs(store, "job_people", owner)
        .into_iter()
        .filter(|person| {
            text(person, "companyId") == company_id
                && matches!(person_status(person).as_str(), "invited" | "accepted")
                && text(&person["opening"], "by") != "owner"
        })
        .collect();
    people.sort_by(|left, right| {
        text(left, "createdAt")
            .cmp(&text(right, "createdAt"))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    for person in people {
        let own = opening_key(&person);
        let target = match &next {
            Some(next) => Some(job_openings::StoredOpening {
                by: job_openings::By::Guess,
                ..next.clone()
            }),
            None if own
                .as_ref()
                .zip(withdrawn.as_ref())
                .is_some_and(|(own, gone)| {
                    job_openings::opening_name(own) == job_openings::opening_name(gone)
                }) =>
            {
                None
            }
            None => continue,
        };
        if target == own {
            continue;
        }
        let mut updated = person.clone();
        updated["opening"] = target.map_or(Value::Null, |opening| opening.value());
        updated["revision"] = json!(int_field(&person, "revision").unwrap_or(0) + 1);
        updated["updatedAt"] = json!(iso_now());
        store
            .put("job_people", &text(&person, "id"), &updated)
            .map_err(|error| (500, error))?;
        draft_after_change(store, owner, &person, &updated, false);
    }
    Ok(())
}

fn set_company_opening(ctx: &Ctx, id: &str) -> Reply {
    let choice = match required_object(&ctx.body, "The position")
        .and_then(|object| strict_keys(object, &["opening"], "The position").map(|()| object))
        .and_then(|object| match object.get("opening") {
            None => Err("The position needs opening.".to_string()),
            Some(Value::Null) => Ok(None),
            Some(value) => job_openings::opening_choice(value).map(Some),
        }) {
        Ok(choice) => choice,
        Err(error) => return Reply::error(400, error),
    };
    let id = match parse_uuid(id, "The company id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    if let Err(failure) = choose_opening(ctx.store, ctx.owner, &id, choice.as_ref()) {
        return refused(failure);
    }
    notify_jobs(ctx);
    Reply::ok(get_company_view(ctx.store, ctx.owner, &id))
}

pub(super) fn update_person(ctx: &Ctx, id: &str, replace_edits: bool) -> Reply {
    let object = match required_object(&ctx.body, "The person change") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(
        object,
        &[
            "name", "headline", "language", "status", "opening", "revision",
        ],
        "The person change",
    ) {
        return Reply::error(400, error);
    }
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "The person change needs revision.");
    };
    if revision < 0 {
        return Reply::error(400, "The person revision must be 0 or more.");
    }
    let name = match object.get("name") {
        None => None,
        Some(value) => match trimmed_text(value, "name", 4000) {
            Ok(value) => Some(clean_word(&value, 160)),
            Err(error) => return Reply::error(400, error),
        },
    };
    let headline = match object.get("headline") {
        None => None,
        Some(value) => match trimmed_text(value, "headline", 4000) {
            Ok(value) => Some(clean_word(&value, 300)),
            Err(error) => return Reply::error(400, error),
        },
    };
    let language = match object.get("language") {
        None => None,
        Some(value) => match trimmed_text(value, "language", 32) {
            Ok(value) if value.is_empty() || is_language_tag(&value) => Some(value),
            Ok(_) => return Reply::error(400, "Use a language tag such as en or fr-CA."),
            Err(error) => return Reply::error(400, error),
        },
    };
    let status = match object.get("status") {
        None => None,
        Some(value) => match value.as_str() {
            Some(value) if PERSON_STATUSES.contains(&value) => Some(value.to_string()),
            _ => return Reply::error(400, "Choose a valid person status."),
        },
    };
    let choice = match object
        .get("opening")
        .map(job_openings::opening_choice)
        .transpose()
    {
        Ok(choice) => choice,
        Err(error) => return Reply::error(400, error),
    };
    if name.is_none()
        && headline.is_none()
        && language.is_none()
        && status.is_none()
        && choice.is_none()
    {
        return Reply::error(400, "Send a status, name, headline, language or opening.");
    }
    let id = match parse_uuid(id, "The person id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    let Some(current) = owned_get(ctx.store, "job_people", ctx.owner, &id) else {
        return refused((404, "Person not found.".to_string()));
    };
    let current_revision = int_field(&current, "revision").unwrap_or(0);
    if revision != current_revision {
        return refused((409, PERSON_CHANGED.to_string()));
    }
    let next_status = status.clone().unwrap_or_else(|| person_status(&current));
    let status_changed = next_status != person_status(&current);
    let language_changed = language
        .as_deref()
        .is_some_and(|value| value != text(&current, "language"));
    let mut updated = current.clone();
    let mut changed = false;
    if let Some(choice) = &choice {
        let opening = match job_openings::chosen(
            ctx.store,
            ctx.owner,
            &text(&current, "companyId"),
            choice,
        ) {
            Ok(opening) => opening,
            Err(failure) => return refused(failure),
        };
        if opening_key(&current).as_ref() != Some(&opening) {
            updated["opening"] = opening.value();
            changed = true;
        }
    }
    if let Some(name) = name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && name != text(&current, "name")
    {
        updated["name"] = json!(name);
        changed = true;
    }
    if let Some(headline) = headline
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && headline != text(&current, "headline")
    {
        updated["headline"] = json!(headline);
        changed = true;
    }
    if let Some(language) = language
        && language_changed
    {
        updated["language"] = json!(language);
        changed = true;
    }
    if status_changed {
        super::job_status::set_status(&mut updated, &next_status, None);
        changed = true;
    }
    if !changed {
        return Reply::ok(person_view(ctx.store, &current));
    }
    updated["revision"] = json!(current_revision + 1);
    updated["updatedAt"] = json!(iso_now());
    if let Err(error) = ctx.store.put("job_people", &id, &updated) {
        return Reply::error(500, error);
    }
    if status_changed && next_status == "accepted" && person_status(&current) == "invited" {
        super::job_accepts::forget_accept(ctx.store, ctx.owner, &updated);
    }
    draft_after_change(ctx.store, ctx.owner, &current, &updated, replace_edits);
    notify_jobs(ctx);
    match owned_get(ctx.store, "job_people", ctx.owner, &id) {
        Some(person) => Reply::ok(person_view(ctx.store, &person)),
        None => Reply::error(404, "Person not found."),
    }
}

fn template_for(templates: &[Value], language: &str, fallback: &str) -> Option<Value> {
    let find = |tag: &str| {
        templates
            .iter()
            .find(|entry| text(entry, "language").eq_ignore_ascii_case(tag))
            .or_else(|| {
                let base = tag.split('-').next().unwrap_or(tag);
                templates
                    .iter()
                    .find(|entry| text(entry, "language").eq_ignore_ascii_case(base))
            })
            .cloned()
    };
    let chosen = if language.is_empty() {
        None
    } else {
        find(language)
    };
    chosen
        .or_else(|| find(fallback))
        .or_else(|| templates.first().cloned())
}

fn greeting_for(template: &Value, store: &Store) -> String {
    let zone = time_zone(store);
    let hour = Utc::now().with_timezone(&zone).hour();
    let key = if (5..12).contains(&hour) {
        "morning"
    } else if (12..17).contains(&hour) {
        "afternoon"
    } else {
        "evening"
    };
    template
        .pointer(&format!("/greetings/{key}"))
        .and_then(Value::as_str)
        .or_else(|| {
            template
                .pointer("/greetings/default")
                .and_then(Value::as_str)
        })
        .unwrap_or("")
        .to_string()
}

fn show_draft(raw: &str, greeting: &str) -> String {
    if greeting.is_empty() {
        raw.replace("{greeting}", "").trim().to_string()
    } else {
        raw.replace("{greeting}", greeting).trim().to_string()
    }
}

pub(super) fn used_placeholders(body: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            break;
        };
        let candidate = &after[..end];
        if !candidate.contains('{') {
            if JOB_PLACEHOLDERS.contains(&candidate) && !names.iter().any(|name| name == candidate)
            {
                names.push(candidate.to_string());
            }
            rest = &after[end + 1..];
        } else {
            rest = after;
        }
    }
    names
}

fn fill_template(body: &str, values: &Map<String, Value>) -> (String, Vec<String>) {
    let used = used_placeholders(body);
    let missing = used
        .iter()
        .filter(|name| name.as_str() != "greeting")
        .filter(|name| {
            values
                .get(name.as_str())
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        })
        .cloned()
        .collect::<Vec<String>>();
    let mut text = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find('{') {
        text.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            text.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let candidate = &after[..end];
        if candidate.contains('{') {
            text.push('{');
            rest = after;
            continue;
        }
        if candidate == "greeting" {
            text.push_str("{greeting}");
        } else if let Some(value) = values.get(candidate).and_then(Value::as_str) {
            if value.is_empty() {
                text.push('{');
                text.push_str(candidate);
                text.push('}');
            } else {
                text.push_str(value);
            }
        } else {
            text.push('{');
            text.push_str(candidate);
            text.push('}');
        }
        rest = &after[end + 1..];
    }
    text.push_str(rest);
    (text.trim().to_string(), missing)
}

#[allow(clippy::result_large_err)]
pub(super) fn make_draft(
    store: &Store,
    owner: &str,
    person: &Value,
    replace: bool,
    moved: bool,
    extra: Map<String, Value>,
) -> Result<(bool, Vec<String>, Option<String>), Reply> {
    if text(person, "draftState") == "edited" && text(person, "draftEditedBy") != "nod" && !replace
    {
        return Ok((false, Vec::new(), Some("edited".to_string())));
    }
    let state = profile_state(store);
    let profile = &state["profile"];
    let fallback = profile
        .pointer("/languageRule/default")
        .and_then(Value::as_str)
        .unwrap_or("en");
    let company_id = text(person, "companyId");
    let inputs = OpeningInputs::from_map(&extra);
    let opening = if inputs.is_empty() {
        job_openings::for_person(store, owner, &company_id, &person["opening"])
    } else {
        Some(
            job_openings::typed(store, owner, &company_id, &person["opening"], &inputs)
                .map_err(|(status, error)| Reply::error(status, error))?,
        )
    };
    let renamed = opening_key(person)
        .as_ref()
        .zip(opening.as_ref())
        .is_some_and(|(before, after)| {
            job_openings::opening_name(before) != job_openings::opening_name(after)
        });
    let moved = moved || renamed;
    let templates = saved_templates(store);
    let template = template_for(&templates, &text(person, "language"), fallback);
    let filled = template.as_ref().map(|template| {
        let body = text(template, "body");
        let uses = used_placeholders(&body).into_iter().collect();
        let company = owned_get(store, "job_companies", owner, &company_id)
            .map(|company| clean_word(&spoken_company(&text(&company, "name")), 160))
            .unwrap_or_default();
        let asked = job_openings::values(store, owner, &company_id, opening.as_ref(), &uses);
        let mut values = Map::new();
        for (key, value) in [
            (
                "first_name",
                first_name(&clean_word(&text(person, "name"), 160)),
            ),
            ("company", company),
            ("my_name", clean_word(&text(profile, "name"), 120)),
            ("my_intro", clean_word(&text(profile, "intro"), 600)),
            ("role", asked.role),
            ("programme", asked.programme),
            ("track", asked.track),
        ] {
            values.insert(key.to_string(), json!(value));
        }
        fill_template(&body, &values)
    });
    let missing = filled.as_ref().map_or_else(
        || vec!["template".to_string()],
        |(_, missing)| missing.clone(),
    );
    let mut updated = person.clone();
    updated["opening"] = opening
        .as_ref()
        .map_or(Value::Null, |opening| opening.value());
    let (Some(template), Some((body_text, _)), true) = (&template, &filled, missing.is_empty())
    else {
        let draft = text(person, "draft");
        let cleared = draft.is_empty() || moved;
        if cleared {
            if !draft.is_empty() {
                updated["draftRevision"] =
                    json!(int_field(person, "draftRevision").unwrap_or(0) + 1);
            }
            updated["draft"] = json!("");
            updated["draftState"] = json!("missing");
            updated["draftMissing"] = json!(missing);
            updated["draftReason"] = json!("");
            updated["draftNote"] = json!("");
            updated["draftEditedBy"] = Value::Null;
        } else {
            updated["opening"] = person["opening"].clone();
            if text(person, "draftState") != "edited" {
                updated["draftReason"] = json!(format!(
                    "Nod couldn't make this message again: it needs {}. So this is still the one from before.",
                    needs(&missing)
                ));
            }
        }
        if let Err(error) = store.put("job_people", &text(person, "id"), &updated) {
            return Err(Reply::error(500, error));
        }
        let state = if cleared {
            "missing".to_string()
        } else {
            text(person, "draftState")
        };
        return Ok((false, missing, Some(state)));
    };
    updated["draft"] = json!(body_text);
    updated["draftLanguage"] = json!(text(template, "language"));
    updated["draftLanguageBy"] = json!(if text(person, "language").is_empty() {
        "default"
    } else {
        "owner"
    });
    updated["draftTemplateRevision"] = template.get("revision").cloned().unwrap_or(json!(1));
    updated["draftNote"] = json!("");
    updated["draftState"] = json!("filled");
    updated["draftReason"] =
        json!("No small model is set up, so this is your template filled in as it is.");
    updated["draftMissing"] = json!([]);
    updated["draftAt"] = json!(iso_now());
    updated["draftEditedBy"] = Value::Null;
    let revision = int_field(person, "draftRevision").unwrap_or(0) + 1;
    updated["draftRevision"] = json!(revision);
    if let Err(error) = store.put("job_people", &text(person, "id"), &updated) {
        return Err(Reply::error(500, error));
    }
    super::job_events::record_draft(store, &person_owner(person), &text(person, "id"));
    Ok((true, Vec::new(), Some("filled".to_string())))
}

fn needs(missing: &[String]) -> String {
    let mut names: Vec<String> = Vec::new();
    for name in missing {
        let name = match name.as_str() {
            "template" => "a saved template".to_string(),
            "programme" | "role" => "the position to ask about".to_string(),
            other => format!("{{{other}}}"),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

pub(super) fn maybe_make_draft(
    store: &Store,
    owner: &str,
    person: &Value,
    replace: bool,
    extra: Map<String, Value>,
) {
    if !text(person, "draft").is_empty() {
        return;
    }
    let _ = make_draft(store, owner, person, replace, false, extra);
}

fn remake_person_draft(ctx: &Ctx, id: &str) -> Reply {
    let object = match required_object(&ctx.body, "The remake") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["draftRevision"], "The remake") {
        return Reply::error(400, error);
    }
    let Some(draft_revision) = object.get("draftRevision").and_then(Value::as_i64) else {
        return Reply::error(400, "The remake needs draftRevision.");
    };
    if draft_revision < 0 {
        return Reply::error(400, "The draft revision must be 0 or more.");
    }
    let id = match parse_uuid(id, "The person id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    let Some(person) = owned_get(ctx.store, "job_people", ctx.owner, &id) else {
        return Reply::error(404, "Person not found.");
    };
    if int_field(&person, "draftRevision").unwrap_or(0) != draft_revision {
        return Reply::error(
            409,
            "This message changed since you opened it. Reload the company, then remake it again.",
        );
    }
    let (_, missing, _) = match make_draft(ctx.store, ctx.owner, &person, true, false, Map::new()) {
        Ok(made) => made,
        Err(reply) => return reply,
    };
    notify_jobs(ctx);
    match owned_get(ctx.store, "job_people", ctx.owner, &id) {
        Some(person) => Reply::ok(json!({
            "person": person_view(ctx.store, &person),
            "missing": missing
        })),
        None => Reply::error(404, "Person not found."),
    }
}

fn save_person_draft(ctx: &Ctx, id: &str) -> Reply {
    let object = match required_object(&ctx.body, "The message") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["text", "draftRevision"], "The message") {
        return Reply::error(400, error);
    }
    let Some(draft_revision) = object.get("draftRevision").and_then(Value::as_i64) else {
        return Reply::error(400, "The message needs draftRevision.");
    };
    if draft_revision < 0 {
        return Reply::error(400, "The draft revision must be 0 or more.");
    }
    let body = match trimmed_text(object.get("text").unwrap_or(&Value::Null), "text", 8000) {
        Ok(body) => body,
        Err(error) => return Reply::error(400, error),
    };
    let id = match parse_uuid(id, "The person id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    let Some(person) = owned_get(ctx.store, "job_people", ctx.owner, &id) else {
        return Reply::error(404, "Person not found.");
    };
    if let Err(reply) = store_draft(ctx.store, &person, &body, draft_revision, "owner", "") {
        return reply;
    }
    notify_jobs(ctx);
    match owned_get(ctx.store, "job_people", ctx.owner, &id) {
        Some(person) => Reply::ok(person_view(ctx.store, &person)),
        None => Reply::error(404, "Person not found."),
    }
}

#[allow(clippy::result_large_err)]
pub(super) fn store_draft(
    store: &Store,
    person: &Value,
    body: &str,
    draft_revision: i64,
    actor: &str,
    note: &str,
) -> Result<Value, Reply> {
    if int_field(person, "draftRevision").unwrap_or(0) != draft_revision {
        return Err(Reply::error(
            409,
            if actor == "owner" {
                "This message changed since you opened it. Reload the company, then make your edit again."
            } else {
                "This message changed after you read it. Read the company again with jobs company, then save against its draftRevision."
            },
        ));
    }
    let body_text = body.replace("\r\n", "\n").replace('\r', "\n");
    let body_text = body_text.trim().to_string();
    if body_text.is_empty() {
        return Err(Reply::error(400, "The message is empty."));
    }
    if body_text.chars().count() > 4000 {
        return Err(Reply::error(
            400,
            "The message is longer than 4,000 characters.",
        ));
    }
    let leftover = used_placeholders(&body_text)
        .into_iter()
        .filter(|name| name != "greeting")
        .collect::<Vec<String>>();
    if !leftover.is_empty() {
        return Err(Reply::error(
            400,
            format!(
                "The message uses {}, which Nod doesn't fill in a saved message. Write the words themselves; only {{greeting}} stays a field.",
                leftover
                    .iter()
                    .map(|name| format!("{{{}}}", name.chars().take(30).collect::<String>()))
                    .collect::<Vec<String>>()
                    .join(", ")
            ),
        ));
    }
    let profile = profile_state(store);
    let fallback = profile
        .pointer("/profile/languageRule/default")
        .and_then(Value::as_str)
        .unwrap_or("en");
    let mut updated = person.clone();
    updated["draft"] = json!(body_text);
    updated["draftNote"] = json!(note);
    updated["draftState"] = json!("edited");
    updated["draftReason"] = json!("");
    updated["draftMissing"] = json!([]);
    if text(person, "draftLanguage").is_empty() {
        updated["draftLanguage"] = json!(if text(person, "language").is_empty() {
            fallback.to_string()
        } else {
            text(person, "language")
        });
    }
    if person.get("draftLanguageBy").is_none_or(Value::is_null) {
        updated["draftLanguageBy"] = json!(if text(person, "language").is_empty() {
            "default"
        } else {
            "owner"
        });
    }
    updated["draftEditedBy"] = json!(actor);
    updated["draftAt"] = json!(iso_now());
    updated["draftRevision"] = json!(draft_revision + 1);
    if let Err(error) = store.put("job_people", &text(person, "id"), &updated) {
        return Err(Reply::error(500, error));
    }
    super::job_events::record_draft(store, &person_owner(person), &text(person, "id"));
    Ok(updated)
}

pub(super) fn posting_view(store: &Store, owner: &str, posting: &Value) -> Value {
    let id = text(posting, "id");
    let status = text(posting, "status");
    let tailored_id = text(posting, "tailoredCvId");
    let tailored = if tailored_id.is_empty() {
        Value::Null
    } else {
        cv_artifact(store, owner, &tailored_id)
            .map(|artifact| {
                json!({
                    "id": tailored_id,
                    "name": text(&artifact, "name"),
                    "url": format!("/api/artifacts/{tailored_id}")
                })
            })
            .unwrap_or(Value::Null)
    };
    json!({
        "id": id,
        "title": text(posting, "title"),
        "company": text(posting, "company"),
        "location": text(posting, "location"),
        "url": text(posting, "url"),
        "sources": posting.get("sources").cloned().unwrap_or_else(|| json!([])),
        "postedAt": posting.get("postedAt").cloned().unwrap_or(Value::Null),
        "score": posting.get("score").cloned().unwrap_or(Value::Null),
        "scoreKind": posting.get("scoreKind").cloned().unwrap_or(Value::Null),
        "summary": text(posting, "summary"),
        "excerpt": text(posting, "excerpt"),
        "status": status,
        "closed": job_postings::closed(posting),
        "programme": text(posting, "programme"),
        "track": text(posting, "track"),
        "appliedAt": if status == "applied" { posting.get("appliedAt").cloned().unwrap_or(Value::Null) } else { Value::Null },
        "applicationRef": text(posting, "applicationRef"),
        "tailoredCv": tailored,
        "applyChatId": posting.get("applySessionId").cloned().unwrap_or(Value::Null),
        "revision": int_field(posting, "revision").unwrap_or(0),
        "firstSeenAt": text(posting, "firstSeenAt"),
        "lastSeenAt": text(posting, "lastSeenAt")
    })
}

pub(super) fn posting_rows(
    store: &Store,
    owner: &str,
    status: &str,
    min_score: Option<f64>,
    source: Option<&str>,
    limit: usize,
) -> Vec<Value> {
    let mut rows: Vec<Value> = owned_docs(store, "job_postings", owner)
        .into_iter()
        .filter(|posting| status == "all" || text(posting, "status") == status)
        .filter(|posting| {
            min_score.is_none_or(|minimum| {
                posting
                    .get("score")
                    .and_then(Value::as_f64)
                    .is_some_and(|score| score >= minimum)
            })
        })
        .filter(|posting| {
            source.is_none_or(|wanted| {
                posting
                    .get("sources")
                    .and_then(Value::as_array)
                    .is_some_and(|items| items.iter().any(|item| text(item, "kind") == wanted))
            })
        })
        .collect();
    rows.sort_by(posting_order);
    rows.into_iter().take(limit).collect()
}

fn posting_order(left: &Value, right: &Value) -> std::cmp::Ordering {
    let left_score = left.get("score").and_then(Value::as_f64);
    let right_score = right.get("score").and_then(Value::as_f64);
    let order = match (left_score, right_score) {
        (Some(left), Some(right)) => right
            .partial_cmp(&left)
            .unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    };
    job_postings::closed(left)
        .cmp(&job_postings::closed(right))
        .then(order)
        .then_with(|| text(right, "firstSeenAt").cmp(&text(left, "firstSeenAt")))
        .then_with(|| text(left, "id").cmp(&text(right, "id")))
}

struct PostingQuery {
    status: String,
    min_score: Option<f64>,
    source: Option<String>,
    words: Vec<String>,
    limit: usize,
}

fn parse_posting_query(ctx: &Ctx) -> Result<PostingQuery, String> {
    let mut status = "new".to_string();
    let mut min_score = None;
    let mut source = None;
    let mut words = Vec::new();
    let mut limit = 100_usize;
    for (key, value) in ctx.query {
        match key.as_str() {
            "search" => {
                let trimmed = value.trim();
                if trimmed.is_empty() || trimmed.chars().count() > 80 {
                    return Err("The search must be 1 to 80 characters.".to_string());
                }
                words = trimmed
                    .to_lowercase()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect();
            }
            "status" => {
                if value != "all" && !POSTING_STATUSES.contains(&value.as_str()) {
                    return Err("Choose a valid posting status.".to_string());
                }
                status = value.clone();
            }
            "minScore" => {
                let parsed = value
                    .parse::<f64>()
                    .map_err(|_| "The minimum score must be a number.".to_string())?;
                if !(0.0..=5.0).contains(&parsed) {
                    return Err("The minimum score must be between 0 and 5.".to_string());
                }
                min_score = Some(parsed);
            }
            "source" => {
                if !["career-ops", "telegram", "email", "web"].contains(&value.as_str()) {
                    return Err("Choose a valid posting source.".to_string());
                }
                source = Some(value.clone());
            }
            "limit" => {
                let parsed = value
                    .parse::<i64>()
                    .map_err(|_| "The limit must be a whole number.".to_string())?;
                if !(1..=MOST_LISTED).contains(&parsed) {
                    return Err(format!("The limit must be between 1 and {MOST_LISTED}."));
                }
                limit = parsed as usize;
            }
            other => {
                return Err(format!(
                    "Unexpected field '{other}' in the postings filter."
                ));
            }
        }
    }
    Ok(PostingQuery {
        status,
        min_score,
        source,
        words,
        limit,
    })
}

fn list_postings(ctx: &Ctx) -> Reply {
    let query = match parse_posting_query(ctx) {
        Ok(query) => query,
        Err(error) => return Reply::error(400, error),
    };
    let mut matching = posting_rows(
        ctx.store,
        ctx.owner,
        "all",
        query.min_score,
        query.source.as_deref(),
        usize::MAX,
    );
    matching.retain(|posting| {
        let shown = ["title", "company", "location"]
            .map(|field| text(posting, field))
            .join(" ")
            .to_lowercase();
        query.words.iter().all(|word| shown.contains(word))
    });
    let mut counts = Map::new();
    for status in POSTING_STATUSES {
        let count = matching
            .iter()
            .filter(|posting| text(posting, "status") == status)
            .count();
        counts.insert(status.to_string(), json!(count));
    }
    matching.retain(|posting| query.status == "all" || text(posting, "status") == query.status);
    let total = matching.len();
    matching.truncate(query.limit);
    let links: std::collections::HashMap<String, Value> =
        owned_docs(ctx.store, "job_companies", ctx.owner)
            .iter()
            .map(|company| (text(company, "id"), people_link(company)))
            .collect();
    Reply::ok(json!({
        "postings": matching
            .iter()
            .map(|posting| {
                let mut view = posting_view(ctx.store, ctx.owner, posting);
                view["peopleLink"] = links
                    .get(&text(posting, "companyId"))
                    .cloned()
                    .unwrap_or(Value::Null);
                view
            })
            .collect::<Vec<Value>>(),
        "total": total,
        "counts": counts
    }))
}

fn get_posting(ctx: &Ctx, id: &str) -> Reply {
    let id = match parse_uuid(id, "The posting id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    match owned_get(ctx.store, "job_postings", ctx.owner, &id) {
        Some(posting) => Reply::ok(posting_view(ctx.store, ctx.owner, &posting)),
        None => Reply::error(404, "Posting not found."),
    }
}

fn update_posting(ctx: &Ctx, id: &str) -> Reply {
    let object = match required_object(&ctx.body, "The posting change") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["status", "revision"], "The posting change") {
        return Reply::error(400, error);
    }
    let Some(status) = object.get("status").and_then(Value::as_str) else {
        return Reply::error(400, "The posting change needs status.");
    };
    if !POSTING_STATUSES.contains(&status) {
        return Reply::error(400, "Choose a valid posting status.");
    }
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "The posting change needs revision.");
    };
    if revision < 0 {
        return Reply::error(400, "The posting revision must be 0 or more.");
    }
    let id = match parse_uuid(id, "The posting id") {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    let Some(mut posting) = owned_get(ctx.store, "job_postings", ctx.owner, &id) else {
        return Reply::error(404, "Posting not found.");
    };
    let current_revision = int_field(&posting, "revision").unwrap_or(0);
    if current_revision != revision {
        return Reply::error(
            409,
            "This posting changed since you loaded it. Reload the list, then make your change again.",
        );
    }
    if text(&posting, "status") != status {
        posting["status"] = json!(status);
        posting["appliedAt"] = if status == "applied" {
            json!(iso_now())
        } else {
            Value::Null
        };
        posting["revision"] = json!(current_revision + 1);
        posting["updatedAt"] = json!(iso_now());
        if let Err(error) = ctx.store.put("job_postings", &id, &posting) {
            return Reply::error(500, error);
        }
    }
    notify_jobs(ctx);
    Reply::ok(posting_view(ctx.store, ctx.owner, &posting))
}

fn sources_state(store: &Store) -> Value {
    let stored = store.setting("job_sources").unwrap_or_else(|| json!({}));
    let channels = stored
        .get("channels")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let switches = stored
        .get("switches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    json!({ "channels": channels, "switches": switches })
}

fn switch_default(key: &str) -> bool {
    key != "scan:full"
}

fn scan_summary(store: &Store) -> (Vec<String>, i64) {
    let state = profile_state(store);
    let profile = &state["profile"];
    let portals = &state["portals"];
    let has_config = !profile
        .get("targetRoles")
        .and_then(Value::as_array)
        .is_none_or(|items| items.is_empty())
        || portals.as_object().is_some_and(|object| !object.is_empty());
    if !has_config {
        return (Vec::new(), 0);
    }
    let default_boards = vec![
        "Remotive".to_string(),
        "Himalayas".to_string(),
        "Jobicy".to_string(),
        "Remote OK".to_string(),
        "We Work Remotely".to_string(),
        "Working Nomads".to_string(),
    ];
    let boards = match portals.get("job_boards").and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter(|board| board.get("enabled").and_then(Value::as_bool) != Some(false))
            .filter_map(|board| board.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
        None => default_boards,
    };
    let companies = portals
        .get("tracked_companies")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|entry| entry.get("enabled").and_then(Value::as_bool) != Some(false))
                .filter(|entry| entry.get("name").and_then(Value::as_str).is_some())
                .count() as i64
        })
        .unwrap_or(0);
    (boards, companies)
}

pub(super) fn sources_view(store: &Store) -> Value {
    let state = sources_state(store);
    let mut channels: Vec<Value> = state
        .get("channels")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|channel| {
            json!({
                "name": text(&channel, "name"),
                "enabled": channel.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                "revision": int_field(&channel, "revision").unwrap_or(1),
                "lastPostId": channel.get("lastPostId").cloned().filter(|value| !value.is_null()),
                "lastReadAt": channel.get("lastReadAt").cloned().filter(|value| !value.is_null()),
                "lastError": channel.get("lastError").cloned().filter(|value| !value.is_null())
            })
        })
        .collect();
    channels.sort_by(|left, right| {
        text(left, "name")
            .to_lowercase()
            .cmp(&text(right, "name").to_lowercase())
    });
    let saved = state
        .get("switches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let switches: Vec<Value> = SWITCH_KEYS
        .iter()
        .map(|key| {
            match saved.iter().find(|entry| text(entry, "key") == *key) {
                Some(entry) => json!({
                    "key": key,
                    "enabled": entry.get("enabled").and_then(Value::as_bool).unwrap_or(switch_default(key)),
                    "revision": int_field(entry, "revision").unwrap_or(0),
                    "lastRunAt": entry.get("lastRunAt").cloned().filter(|value| !value.is_null())
                }),
                None => json!({
                    "key": key,
                    "enabled": switch_default(key),
                    "revision": 0,
                    "lastRunAt": Value::Null
                }),
            }
        })
        .collect();
    let sweep = switches
        .iter()
        .find(|entry| text(entry, "key") == "scan:full");
    let sweep_due = sweep.is_some_and(|entry| {
        bool_field(entry, "enabled")
            && entry
                .get("lastRunAt")
                .and_then(Value::as_str)
                .and_then(parse_iso)
                .map(|value| value.timestamp_millis() <= now_ms() - 7 * DAY_MS)
                .unwrap_or(true)
    });
    let (boards, companies) = scan_summary(store);
    json!({
        "channels": channels,
        "switches": switches,
        "sweepDue": sweep_due,
        "boards": boards,
        "companies": companies
    })
}

fn list_sources(ctx: &Ctx) -> Reply {
    Reply::ok(sources_view(ctx.store))
}

pub(super) fn telegram_channel(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > 200 {
        return Err("Use a public channel name such as example_jobs, @example_jobs or https://t.me/example_jobs.".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("joinchat") || lower.contains("/+") || trimmed.starts_with('+') {
        return Err(
            "That's an invite link. Nod reads public channels only, by their name.".to_string(),
        );
    }
    let after_scheme = if lower.starts_with("https://") {
        &trimmed[8..]
    } else if lower.starts_with("http://") {
        &trimmed[7..]
    } else {
        trimmed
    };
    let after_www = if after_scheme.to_ascii_lowercase().starts_with("www.") {
        &after_scheme[4..]
    } else {
        after_scheme
    };
    let after_host = ["t.me/", "telegram.me/"]
        .iter()
        .find_map(|prefix| {
            after_www
                .to_ascii_lowercase()
                .strip_prefix(prefix)
                .map(|_| &after_www[prefix.len()..])
        })
        .unwrap_or(after_www);
    let after_public = if after_host.to_ascii_lowercase().starts_with("s/") {
        &after_host[2..]
    } else {
        after_host
    };
    let no_at = after_public.strip_prefix('@').unwrap_or(after_public);
    let clean = no_at.split(['/', '?', '#']).next().unwrap_or("").trim();
    let valid = (5..=32).contains(&clean.len())
        && clean.starts_with(|character: char| character.is_ascii_alphabetic())
        && clean
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    if valid {
        Ok(clean.to_string())
    } else {
        Err("Use a public channel name such as example_jobs, @example_jobs or https://t.me/example_jobs.".to_string())
    }
}

fn add_channel(store: &Store, name: &str) -> bool {
    let mut state = sources_state(store);
    let channels = state
        .get_mut("channels")
        .and_then(Value::as_array_mut)
        .expect("channels");
    if channels
        .iter()
        .any(|channel| text(channel, "name").eq_ignore_ascii_case(name))
    {
        return false;
    }
    channels.push(json!({
        "name": name,
        "enabled": true,
        "revision": 1,
        "lastPostId": Value::Null,
        "lastReadAt": Value::Null,
        "lastError": Value::Null
    }));
    store.set_setting("job_sources", &state);
    true
}

fn remove_channel(store: &Store, name: &str) -> bool {
    let mut state = sources_state(store);
    let channels = state
        .get_mut("channels")
        .and_then(Value::as_array_mut)
        .expect("channels");
    let before = channels.len();
    channels.retain(|channel| !text(channel, "name").eq_ignore_ascii_case(name));
    if channels.len() == before {
        return false;
    }
    store.set_setting("job_sources", &state);
    true
}

#[allow(clippy::result_large_err)]
fn set_source(
    store: &Store,
    kind: &str,
    name: &str,
    enabled: bool,
    expected: Option<i64>,
) -> Result<(), Reply> {
    let mut state = sources_state(store);
    let key = if kind == "switch" {
        "switches"
    } else {
        "channels"
    };
    let rows = state
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .expect("sources");
    let found = rows.iter().position(|entry| {
        let value = if kind == "switch" {
            text(entry, "key")
        } else {
            text(entry, "name")
        };
        value.eq_ignore_ascii_case(name)
    });
    let current_revision = found
        .and_then(|index| int_field(&rows[index], "revision"))
        .unwrap_or(0);
    if expected.is_some_and(|value| value != current_revision) {
        return Err(Reply::error(
            409,
            "This source changed since you opened the Sources tab. Reload it, then make your change again.",
        ));
    }
    match found {
        None if kind == "telegram" => {
            return Err(Reply::error(404, "That channel is not on your list."));
        }
        None => {
            rows.push(json!({
                "key": name,
                "enabled": enabled,
                "revision": 1,
                "lastRunAt": Value::Null
            }));
        }
        Some(index) => {
            if rows[index].get("enabled").and_then(Value::as_bool) != Some(enabled) {
                rows[index]["enabled"] = json!(enabled);
                rows[index]["revision"] = json!(current_revision + 1);
            }
        }
    }
    store.set_setting("job_sources", &state);
    Ok(())
}

fn add_telegram_channel(ctx: &Ctx) -> Reply {
    let object = match required_object(&ctx.body, "The channel") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["name"], "The channel") {
        return Reply::error(400, error);
    }
    let name = match telegram_channel(&text(&ctx.body, "name")) {
        Ok(name) => name,
        Err(error) => return Reply::error(400, error),
    };
    if !add_channel(ctx.store, &name) {
        return Reply::error(409, format!("{name} is already on your list."));
    }
    notify_jobs(ctx);
    Reply::ok(sources_view(ctx.store))
}

fn update_telegram_channel(ctx: &Ctx, name: &str) -> Reply {
    let object = match required_object(&ctx.body, "The channel change") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["enabled", "revision"], "The channel change") {
        return Reply::error(400, error);
    }
    let Some(enabled) = object.get("enabled").and_then(Value::as_bool) else {
        return Reply::error(400, "The channel change needs enabled.");
    };
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "The channel change needs revision.");
    };
    if revision < 0 {
        return Reply::error(400, "The channel revision must be 0 or more.");
    }
    let name = match telegram_channel(name) {
        Ok(name) => name,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(reply) = set_source(ctx.store, "telegram", &name, enabled, Some(revision)) {
        return reply;
    }
    notify_jobs(ctx);
    Reply::ok(sources_view(ctx.store))
}

fn delete_telegram_channel(ctx: &Ctx, name: &str) -> Reply {
    let name = match telegram_channel(name) {
        Ok(name) => name,
        Err(error) => return Reply::error(400, error),
    };
    if !remove_channel(ctx.store, &name) {
        return Reply::error(404, "That channel is not on your list.");
    }
    notify_jobs(ctx);
    Reply::ok(sources_view(ctx.store))
}

fn update_source_switch(ctx: &Ctx, key: &str) -> Reply {
    if !SWITCH_KEYS.contains(&key) {
        return Reply::error(400, "Choose a valid source.");
    }
    let object = match required_object(&ctx.body, "The source change") {
        Ok(object) => object,
        Err(error) => return Reply::error(400, error),
    };
    if let Err(error) = strict_keys(object, &["enabled", "revision"], "The source change") {
        return Reply::error(400, error);
    }
    let Some(enabled) = object.get("enabled").and_then(Value::as_bool) else {
        return Reply::error(400, "The source change needs enabled.");
    };
    let Some(revision) = object.get("revision").and_then(Value::as_i64) else {
        return Reply::error(400, "The source change needs revision.");
    };
    if revision < 0 {
        return Reply::error(400, "The source revision must be 0 or more.");
    }
    if let Err(reply) = set_source(ctx.store, "switch", key, enabled, Some(revision)) {
        return reply;
    }
    notify_jobs(ctx);
    Reply::ok(sources_view(ctx.store))
}

pub(super) fn invite_limits(store: &Store) -> (i64, i64) {
    let limits = JobLimits::from_state(&profile_state(store));
    (limits.daily_invites, limits.weekly_invites)
}

pub(super) fn company_waves_by_id(
    store: &Store,
    owner: &str,
) -> std::collections::HashMap<String, Value> {
    summaries(store, owner, None, None)
        .into_iter()
        .map(|entry| {
            (
                text(&entry.company, "id"),
                entry.company.get("waves").cloned().unwrap_or(Value::Null),
            )
        })
        .collect()
}

pub(super) fn template_languages(store: &Store) -> Vec<String> {
    let mut tags: Vec<String> = saved_templates(store)
        .iter()
        .map(|template| text(template, "language"))
        .filter(|tag| !tag.is_empty())
        .collect();
    tags.sort();
    tags.dedup();
    tags
}

pub(super) fn main_cv_pdf(store: &Store, owner: &str) -> Result<(String, Vec<u8>), String> {
    let cv = cv_rows(store, owner, false, None)
        .into_iter()
        .find(is_main)
        .ok_or_else(|| "There is no main CV yet. Add one on the Jobs page.".to_string())?;
    let view = cv_view(store, owner, &cv);
    let id = text(&view["pdf"], "id");
    if id.is_empty() {
        return Err("The main CV has no PDF yet. Make one on the Jobs page.".to_string());
    }
    let bytes = store.try_blob(&id)?.ok_or_else(|| {
        "The main CV's PDF file is missing. Make it again on the Jobs page.".to_string()
    })?;
    Ok((text(&view["pdf"], "name"), bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn test_env() -> (Arc<Store>, Arc<Live>, Arc<RuntimeManager>) {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        (store, live, runtime)
    }

    fn call(
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
        method: &str,
        path: &str,
        body: Value,
    ) -> Reply {
        call_as(
            store,
            live,
            runtime,
            "owner",
            method,
            path,
            body,
            HashMap::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn call_as(
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
        owner: &str,
        method: &str,
        path: &str,
        body: Value,
        query: HashMap<String, String>,
    ) -> Reply {
        let ctx = Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner,
        };
        crate::api::dispatch(&ctx)
    }

    fn artifact(store: &Store, id: &str, name: &str, mime: &str) {
        store
            .put(
                "artifacts",
                id,
                &json!({ "id": id, "name": name, "mimeType": mime, "size": 10 }),
            )
            .unwrap();
    }

    fn cv(store: &Store, id: &str, label: &str, main: bool) {
        store
            .put(
                "cvs",
                id,
                &json!({
                    "id": id,
                    "owner": "owner",
                    "label": label,
                    "artifactId": Value::Null,
                    "markdown": "text",
                    "revision": 1,
                    "isMain": main,
                    "createdAt": "2026-01-01T00:00:00.000Z",
                    "updatedAt": "2026-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
    }

    #[test]
    fn cvs_upload_edit_archive_main_and_delete() {
        let (store, live, runtime) = test_env();
        artifact(
            &store,
            "10000000-0000-4000-8000-000000000001",
            "Ada CV.pdf",
            "application/pdf",
        );
        let uploaded = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/cvs",
            json!({ "uploadId": "10000000-0000-4000-8000-000000000001" }),
        );
        assert_eq!(uploaded.status, 200, "{:?}", uploaded.body);
        let id = uploaded.body["cv"]["id"].as_str().unwrap().to_string();
        assert_eq!(uploaded.body["cv"]["label"], json!("Ada CV"));
        assert_eq!(uploaded.body["cv"]["isMain"], json!(true));
        assert_eq!(uploaded.body["cv"]["status"], json!("converting"));
        assert_eq!(uploaded.body["cv"]["file"]["name"], json!("Ada CV.pdf"));
        assert_eq!(
            uploaded.body["conversion"],
            json!("This CV has no readable text to convert.")
        );

        let duplicate = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/cvs",
            json!({ "uploadId": "10000000-0000-4000-8000-000000000001" }),
        );
        assert_eq!(duplicate.status, 409);

        let listed = call(&store, &live, &runtime, "GET", "/api/jobs/cvs", Value::Null);
        assert_eq!(listed.body.as_array().unwrap().len(), 1);

        let edited = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            &format!("/api/jobs/cvs/{id}"),
            json!({ "label": "Main CV", "markdown": "## Ada\n\nEngineer", "revision": 0 }),
        );
        assert_eq!(edited.status, 200, "{:?}", edited.body);
        assert_eq!(edited.body["label"], json!("Main CV"));
        assert_eq!(edited.body["revision"], json!(1));
        assert_eq!(edited.body["status"], json!("ready"));

        let stale = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            &format!("/api/jobs/cvs/{id}"),
            json!({ "markdown": "stale", "revision": 0 }),
        );
        assert_eq!(stale.status, 409);

        let revisions = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/jobs/cvs/{id}/revisions"),
            Value::Null,
        );
        assert_eq!(revisions.body.as_array().unwrap().len(), 1);
        let revision_id = revisions.body[0]["id"].as_str().unwrap().to_string();

        let second = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            &format!("/api/jobs/cvs/{id}"),
            json!({ "markdown": "newer text", "revision": 1 }),
        );
        assert_eq!(second.status, 200);
        assert_eq!(second.body["revision"], json!(2));

        let restored = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/jobs/cvs/{id}/revisions/{revision_id}/restore"),
            Value::Null,
        );
        assert_eq!(restored.status, 200, "{:?}", restored.body);
        assert_eq!(restored.body["markdown"], json!("## Ada\n\nEngineer"));
        assert_eq!(restored.body["revision"], json!(3));

        artifact(
            &store,
            "10000000-0000-4000-8000-000000000002",
            "Other.docx",
            CV_MIME_DOCX,
        );
        let other = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/cvs",
            json!({
                "uploadId": "10000000-0000-4000-8000-000000000002",
                "label": "Other"
            }),
        );
        let other_id = other.body["cv"]["id"].as_str().unwrap().to_string();
        assert_eq!(other.body["cv"]["isMain"], json!(false));

        let main = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/jobs/cvs/{other_id}/main"),
            Value::Null,
        );
        assert_eq!(main.status, 200);
        assert_eq!(main.body["isMain"], json!(true));

        let archived = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/jobs/cvs/{other_id}/archive"),
            Value::Null,
        );
        assert_eq!(archived.status, 200);
        let after_archive = call(&store, &live, &runtime, "GET", "/api/jobs/cvs", Value::Null);
        assert_eq!(after_archive.body.as_array().unwrap().len(), 1);
        assert_eq!(after_archive.body[0]["id"], json!(id));
        assert_eq!(after_archive.body[0]["isMain"], json!(true));

        let deleted = call(
            &store,
            &live,
            &runtime,
            "DELETE",
            &format!("/api/jobs/cvs/{id}"),
            Value::Null,
        );
        assert_eq!(deleted.status, 200);
        assert_eq!(
            call(&store, &live, &runtime, "GET", "/api/jobs/cvs", Value::Null)
                .body
                .as_array()
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn cvs_reject_bad_uploads_and_foreign_owners() {
        let (store, live, runtime) = test_env();
        artifact(
            &store,
            "10000000-0000-4000-8000-000000000003",
            "notes.txt",
            "text/plain",
        );
        let rejected = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/cvs",
            json!({ "uploadId": "10000000-0000-4000-8000-000000000003" }),
        );
        assert_eq!(rejected.status, 400);

        artifact(
            &store,
            "10000000-0000-4000-8000-000000000004",
            "Owner CV.pdf",
            "application/pdf",
        );
        store
            .patch(
                "artifacts",
                "10000000-0000-4000-8000-000000000004",
                &json!({ "owner": "someone-else" }),
            )
            .unwrap();
        let foreign = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/cvs",
            json!({ "uploadId": "10000000-0000-4000-8000-000000000004" }),
        );
        assert_eq!(foreign.status, 400);

        cv(&store, "20000000-0000-4000-8000-000000000001", "Mine", true);
        store
            .put(
                "cvs",
                "20000000-0000-4000-8000-000000000002",
                &json!({
                    "id": "20000000-0000-4000-8000-000000000002",
                    "owner": "someone-else",
                    "label": "Theirs",
                    "markdown": "secret",
                    "revision": 1,
                    "isMain": true
                }),
            )
            .unwrap();
        let listed = call(&store, &live, &runtime, "GET", "/api/jobs/cvs", Value::Null);
        assert_eq!(listed.body.as_array().unwrap().len(), 1);
        assert_eq!(listed.body[0]["label"], json!("Mine"));

        let missing = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/cvs/20000000-0000-4000-8000-000000000002",
            Value::Null,
        );
        assert_eq!(missing.status, 404);
    }

    #[test]
    fn profile_is_revision_checked_snapshotted_and_restored() {
        let (store, live, runtime) = test_env();
        let defaults = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/profile",
            Value::Null,
        );
        assert_eq!(defaults.status, 200);
        assert_eq!(defaults.body["revision"], json!(0));
        assert_eq!(defaults.body["profile"]["waves"]["size"], json!(5));
        assert_eq!(defaults.body["profile"]["followUpDays"], json!(3));

        let mut profile = defaults.body["profile"].clone();
        profile["name"] = json!("Ada");
        let saved = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/profile",
            json!({ "profile": profile, "revision": 0 }),
        );
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        assert_eq!(saved.body["revision"], json!(1));
        assert_eq!(saved.body["profile"]["name"], json!("Ada"));

        let stale = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/profile",
            json!({ "profile": profile, "revision": 0 }),
        );
        assert_eq!(stale.status, 409);

        let revisions = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/profile/revisions",
            Value::Null,
        );
        assert_eq!(revisions.body.as_array().unwrap().len(), 1);
        let revision_id = revisions.body[0]["id"].as_str().unwrap().to_string();
        assert_eq!(revisions.body[0]["data"]["portals"], json!({}));

        let mut later = profile.clone();
        later["name"] = json!("Ada Lovelace");
        let saved_later = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/profile",
            json!({ "profile": later, "revision": 1 }),
        );
        assert_eq!(saved_later.status, 200);

        let restored = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/jobs/profile/revisions/{revision_id}/restore"),
            Value::Null,
        );
        assert_eq!(restored.status, 200, "{:?}", restored.body);
        assert_eq!(restored.body["profile"]["name"], json!("Ada"));

        let bad_country = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/profile",
            json!({
                "profile": {
                    "name": "", "intro": "", "location": "", "targetRoles": [],
                    "regions": [], "languages": [],
                    "languageRule": { "default": "en", "byCountry": { "usa": "en" } },
                    "programmes": [], "workAuthorization": "", "links": [],
                    "inviteLimits": { "daily": 15, "weekly": 80 },
                    "noLuck": { "noAcceptDays": 7, "noReplyDays": 5 },
                    "waves": { "size": 5, "max": 10 }
                },
                "revision": 3
            }),
        );
        assert_eq!(bad_country.status, 400);

        let bad_limit = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/profile",
            json!({
                "profile": {
                    "name": "", "intro": "", "location": "", "targetRoles": [],
                    "regions": [], "languages": [],
                    "languageRule": { "default": "en", "byCountry": {} },
                    "programmes": [], "workAuthorization": "", "links": [],
                    "inviteLimits": { "daily": 150, "weekly": 80 },
                    "noLuck": { "noAcceptDays": 7, "noReplyDays": 5 },
                    "waves": { "size": 5, "max": 10 }
                },
                "revision": 3
            }),
        );
        assert_eq!(bad_limit.status, 400);
    }

    #[test]
    fn templates_start_as_examples_and_validate_saved_changes() {
        let (store, live, runtime) = test_env();
        let examples = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/templates",
            Value::Null,
        );
        assert_eq!(examples.status, 200);
        assert_eq!(examples.body["examples"], json!(true));
        assert_eq!(examples.body["templates"].as_array().unwrap().len(), 2);

        let bad = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/templates",
            json!({
                "templates": [{
                    "language": "en",
                    "body": "Hi {first_name} {unknown}",
                    "greetings": { "default": "Hi" }
                }],
                "revision": 0
            }),
        );
        assert_eq!(bad.status, 400);

        let duplicate = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/templates",
            json!({
                "templates": [
                    { "language": "en", "body": "{greeting} {first_name}", "greetings": { "default": "Hi" } },
                    { "language": "en", "body": "Again", "greetings": { "default": "Hi" } }
                ],
                "revision": 0
            }),
        );
        assert_eq!(duplicate.status, 400);

        let saved = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/templates",
            json!({
                "templates": [{
                    "language": "en",
                    "body": "{greeting} {first_name} at {company}",
                    "greetings": { "default": "Hello" }
                }],
                "revision": 0
            }),
        );
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        assert_eq!(saved.body["examples"], json!(false));
        assert_eq!(saved.body["templates"][0]["revision"], json!(1));
        assert_eq!(saved.body["revision"], json!(1));

        let stale = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/templates",
            json!({ "templates": [], "revision": 0 }),
        );
        assert_eq!(stale.status, 409);
    }

    #[test]
    fn no_luck_opens_one_apply_chat_and_a_later_tick_reuses_or_resumes_it() {
        let (store, live, runtime) = test_env();
        let company = "30000000-0000-4000-8000-000000000077";
        store
            .put(
                "job_companies",
                company,
                &json!({
                    "id": company,
                    "owner": "owner",
                    "name": "Acme Ltd",
                    "key": "acme",
                    "status": "auto",
                    "revision": 1,
                    "updatedAt": "2026-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        let path = format!("/api/jobs/companies/{company}/no-luck");
        let first = call(
            &store,
            &live,
            &runtime,
            "PUT",
            &path,
            json!({ "noLuck": true }),
        );
        assert_eq!(first.status, 200, "{:?}", first.body);
        assert_eq!(first.body["apply"]["state"], json!("started"));
        let session = first.body["company"]["applyChat"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(first.body["company"]["noLuck"]["choice"], json!("no_luck"));
        let task = store.get("tasks", &session).expect("task");
        assert_eq!(task["state"], json!("open"));
        assert_eq!(task["title"], json!("Apply at Acme Ltd"));
        let turns = store.matching_field("turns", "sessionId", std::slice::from_ref(&session));
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0]["taskId"], json!(session));
        let messages = store.matching_field("messages", "threadId", std::slice::from_ref(&session));
        assert!(messages.iter().any(|message| message["role"] == "user"
            && message["text"].as_str().unwrap().contains(company)));
        let second = call(
            &store,
            &live,
            &runtime,
            "PUT",
            &path,
            json!({ "noLuck": true }),
        );
        assert_eq!(second.body["apply"]["state"], json!("reused"));
        assert_eq!(second.body["company"]["applyChat"]["id"], json!(session));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let turns = store.matching_field("turns", "sessionId", std::slice::from_ref(&session));
            let done = turns.iter().all(|turn| {
                matches!(
                    turn["status"].as_str(),
                    Some("succeeded" | "failed" | "cancelled")
                )
            });
            if done {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the first apply turn never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mut closed = store.get("tasks", &session).unwrap();
        closed["state"] = json!("done");
        store.put("tasks", &session, &closed).unwrap();
        let third = call(
            &store,
            &live,
            &runtime,
            "PUT",
            &path,
            json!({ "noLuck": true }),
        );
        assert_eq!(
            third.body["apply"]["state"],
            json!("resumed"),
            "{:?}",
            third.body
        );
        assert_eq!(
            store.get("tasks", &session).unwrap()["state"],
            json!("open")
        );
        let turns = store.matching_field("turns", "sessionId", std::slice::from_ref(&session));
        assert_eq!(turns.len(), 2);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while store
            .matching_field("turns", "sessionId", std::slice::from_ref(&session))
            .iter()
            .any(|turn| matches!(turn["status"].as_str(), Some("queued" | "running")))
        {
            assert!(
                std::time::Instant::now() < deadline,
                "the resumed apply turn never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[test]
    fn companies_list_detail_and_filters_follow_people_and_postings() {
        let (store, live, runtime) = test_env();
        store
            .put(
                "job_companies",
                "30000000-0000-4000-8000-000000000001",
                &json!({
                    "id": "30000000-0000-4000-8000-000000000001",
                    "owner": "owner",
                    "name": "Acme Ltd",
                    "key": "acme",
                    "status": "auto",
                    "revision": 1,
                    "updatedAt": "2026-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        store
            .put(
                "job_people",
                "40000000-0000-4000-8000-000000000001",
                &json!({
                    "id": "40000000-0000-4000-8000-000000000001",
                    "owner": "owner",
                    "companyId": "30000000-0000-4000-8000-000000000001",
                    "profileKey": "ada",
                    "name": "Ada Lovelace",
                    "headline": "Engineer",
                    "language": "",
                    "status": "accepted",
                    "times": { "invited": "2026-01-01T00:00:00.000Z", "accepted": "2026-01-02T00:00:00.000Z" },
                    "revision": 1,
                    "updatedAt": "2026-01-02T00:00:00.000Z"
                }),
            )
            .unwrap();
        store
            .put(
                "job_postings",
                "50000000-0000-4000-8000-000000000001",
                &json!({
                    "id": "50000000-0000-4000-8000-000000000001",
                    "owner": "owner",
                    "companyId": "30000000-0000-4000-8000-000000000001",
                    "title": "Engineer",
                    "status": "new",
                    "score": 4.0,
                    "firstSeenAt": "2026-01-03T00:00:00.000Z"
                }),
            )
            .unwrap();

        let mut query = HashMap::new();
        query.insert("filter".to_string(), "to_ask".to_string());
        let list = call_as(
            &store,
            &live,
            &runtime,
            "owner",
            "GET",
            "/api/jobs/companies",
            Value::Null,
            query,
        );
        assert_eq!(list.status, 200, "{:?}", list.body);
        assert_eq!(list.body["total"], json!(1));
        assert_eq!(list.body["companies"][0]["name"], json!("Acme Ltd"));
        assert_eq!(list.body["companies"][0]["counts"]["accepted"], json!(1));
        assert_eq!(list.body["companies"][0]["openPostings"], json!(1));

        let detail = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/companies/30000000-0000-4000-8000-000000000001",
            Value::Null,
        );
        assert_eq!(detail.status, 200);
        assert_eq!(
            detail.body["people"][0]["profileUrl"],
            json!("https://www.linkedin.com/in/ada/")
        );
        assert_eq!(detail.body["people"][0]["draftRevision"], json!(0));
        assert_eq!(detail.body["postings"][0]["title"], json!("Engineer"));

        let no_luck = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/companies/30000000-0000-4000-8000-000000000001/no-luck",
            json!({ "noLuck": false, "revision": 1 }),
        );
        assert_eq!(no_luck.status, 200, "{:?}", no_luck.body);
        assert_eq!(
            no_luck.body["company"]["noLuck"]["choice"],
            json!("keep_trying")
        );
        assert_eq!(no_luck.body["company"]["revision"], json!(2));
        assert_eq!(
            no_luck.body["company"]["people"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            no_luck.body["company"]["postings"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(no_luck.body["apply"], Value::Null);

        let stale = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/companies/30000000-0000-4000-8000-000000000001/no-luck",
            json!({ "noLuck": false, "revision": 1 }),
        );
        assert_eq!(stale.status, 409);

        let no_revision = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/companies/30000000-0000-4000-8000-000000000001/no-luck",
            json!({ "noLuck": null }),
        );
        assert_eq!(no_revision.status, 400);
    }

    #[test]
    fn people_change_status_keep_revisions_and_build_a_draft() {
        let (store, live, runtime) = test_env();
        store
            .put(
                "job_companies",
                "30000000-0000-4000-8000-000000000002",
                &json!({
                    "id": "30000000-0000-4000-8000-000000000002",
                    "owner": "owner",
                    "name": "Globex",
                    "key": "globex",
                    "status": "auto",
                    "revision": 1,
                    "updatedAt": "2026-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        store
            .put(
                "job_people",
                "40000000-0000-4000-8000-000000000002",
                &json!({
                    "id": "40000000-0000-4000-8000-000000000002",
                    "owner": "owner",
                    "companyId": "30000000-0000-4000-8000-000000000002",
                    "profileKey": "grace",
                    "name": "Grace Hopper",
                    "headline": "Admiral",
                    "language": "",
                    "status": "invited",
                    "times": { "invited": "2026-01-01T00:00:00.000Z" },
                    "revision": 1,
                    "draftRevision": 0,
                    "updatedAt": "2026-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        let templates = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/templates",
            json!({
                "templates": [{
                    "language": "en",
                    "body": "{greeting} {first_name}, welcome to {company}",
                    "greetings": { "default": "Hi" }
                }],
                "revision": 0
            }),
        );
        assert_eq!(templates.status, 200);

        let changed = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/people/40000000-0000-4000-8000-000000000002",
            json!({ "status": "accepted", "revision": 1 }),
        );
        assert_eq!(changed.status, 200, "{:?}", changed.body);
        assert_eq!(changed.body["status"], json!("accepted"));
        assert_eq!(changed.body["revision"], json!(2));
        assert_eq!(changed.body["draftRevision"], json!(1));
        assert!(changed.body["draft"].as_str().unwrap().contains("Globex"));

        let unchanged = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/people/40000000-0000-4000-8000-000000000002",
            json!({ "status": "accepted", "revision": 2 }),
        );
        assert_eq!(unchanged.status, 200);
        assert_eq!(unchanged.body["revision"], json!(2));

        let stale = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/people/40000000-0000-4000-8000-000000000002",
            json!({ "status": "asked", "revision": 1 }),
        );
        assert_eq!(stale.status, 409);

        let saved = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000002/draft",
            json!({ "text": "Hi Grace, edited.", "draftRevision": 1 }),
        );
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        assert_eq!(saved.body["draft"], json!("Hi Grace, edited."));
        assert_eq!(saved.body["draftInfo"]["state"], json!("edited"));
        assert_eq!(saved.body["draftRevision"], json!(2));

        let remake = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/people/40000000-0000-4000-8000-000000000002/draft",
            json!({ "draftRevision": 2 }),
        );
        assert_eq!(remake.status, 200, "{:?}", remake.body);
        assert_eq!(remake.body["person"]["draftRevision"], json!(3));
        assert!(
            remake.body["person"]["draft"]
                .as_str()
                .unwrap()
                .contains("welcome")
        );
    }

    #[test]
    fn follow_up_only_applies_to_asked_people_and_is_revision_scoped() {
        let (store, live, runtime) = test_env();
        store
            .put(
                "job_companies",
                "30000000-0000-4000-8000-000000000003",
                &json!({
                    "id": "30000000-0000-4000-8000-000000000003",
                    "owner": "owner",
                    "name": "Initech",
                    "key": "initech",
                    "status": "auto",
                    "revision": 1,
                    "updatedAt": "2026-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        store
            .put(
                "job_people",
                "40000000-0000-4000-8000-000000000003",
                &json!({
                    "id": "40000000-0000-4000-8000-000000000003",
                    "owner": "owner",
                    "companyId": "30000000-0000-4000-8000-000000000003",
                    "profileKey": "linus",
                    "name": "Linus",
                    "status": "asked",
                    "times": { "invited": "2025-12-01T00:00:00.000Z", "asked": "2025-12-02T00:00:00.000Z" },
                    "revision": 1,
                    "draftRevision": 0,
                    "updatedAt": "2025-12-02T00:00:00.000Z"
                }),
            )
            .unwrap();
        let asked = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/companies/30000000-0000-4000-8000-000000000003",
            Value::Null,
        );
        assert_eq!(asked.status, 200);
        assert_eq!(asked.body["people"][0]["followUp"]["state"], json!("due"));

        let done = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000003/follow-up",
            json!({ "state": "done" }),
        );
        assert_eq!(done.status, 200, "{:?}", done.body);
        assert_eq!(done.body["ok"], json!(true));
        let after = store
            .get("job_people", "40000000-0000-4000-8000-000000000003")
            .unwrap();
        assert_eq!(after["followUp"], json!("done"));
        assert_eq!(after["revision"], json!(2));

        let not_asked = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/people/40000000-0000-4000-8000-000000000003",
            json!({ "status": "invited", "revision": 2 }),
        );
        assert_eq!(not_asked.status, 200);
        let rejected = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/people/40000000-0000-4000-8000-000000000003/follow-up",
            json!({ "state": "dismissed" }),
        );
        assert_eq!(rejected.status, 409);
    }

    #[test]
    fn postings_filter_sort_and_revision_checked_status() {
        let (store, live, runtime) = test_env();
        store
            .put(
                "job_postings",
                "50000000-0000-4000-8000-000000000002",
                &json!({
                    "id": "50000000-0000-4000-8000-000000000002",
                    "owner": "owner",
                    "title": "Senior Engineer",
                    "company": "Acme",
                    "status": "new",
                    "score": 3.0,
                    "sources": [{ "kind": "telegram", "detail": "example_jobs", "url": "https://e.x/1" }],
                    "firstSeenAt": "2026-01-02T00:00:00.000Z",
                    "lastSeenAt": "2026-01-02T00:00:00.000Z",
                    "revision": 1
                }),
            )
            .unwrap();
        store
            .put(
                "job_postings",
                "50000000-0000-4000-8000-000000000003",
                &json!({
                    "id": "50000000-0000-4000-8000-000000000003",
                    "owner": "owner",
                    "title": "Staff Engineer",
                    "company": "Acme",
                    "status": "shortlisted",
                    "score": 5.0,
                    "firstSeenAt": "2026-01-01T00:00:00.000Z",
                    "lastSeenAt": "2026-01-01T00:00:00.000Z",
                    "revision": 1
                }),
            )
            .unwrap();
        let list = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/postings",
            Value::Null,
        );
        assert_eq!(list.status, 200, "{:?}", list.body);
        assert_eq!(list.body["total"], json!(1));
        assert_eq!(
            list.body["postings"][0]["id"],
            json!("50000000-0000-4000-8000-000000000002")
        );
        assert_eq!(list.body["counts"]["shortlisted"], json!(1));

        let mut query = HashMap::new();
        query.insert("status".to_string(), "all".to_string());
        query.insert("source".to_string(), "telegram".to_string());
        let sourced = call_as(
            &store,
            &live,
            &runtime,
            "owner",
            "GET",
            "/api/jobs/postings",
            Value::Null,
            query,
        );
        assert_eq!(sourced.body["total"], json!(1));
        assert_eq!(sourced.body["postings"].as_array().unwrap().len(), 1);
        assert_eq!(
            sourced.body["postings"][0]["title"],
            json!("Senior Engineer")
        );

        let patched = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/postings/50000000-0000-4000-8000-000000000002",
            json!({ "status": "shortlisted", "revision": 1 }),
        );
        assert_eq!(patched.status, 200, "{:?}", patched.body);
        assert_eq!(patched.body["status"], json!("shortlisted"));
        assert_eq!(patched.body["revision"], json!(2));

        let detail = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/postings/50000000-0000-4000-8000-000000000002",
            Value::Null,
        );
        assert_eq!(detail.status, 200);
        assert_eq!(detail.body["title"], json!("Senior Engineer"));
        assert_eq!(detail.body["revision"], json!(2));

        let stale = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/postings/50000000-0000-4000-8000-000000000002",
            json!({ "status": "skipped", "revision": 1 }),
        );
        assert_eq!(stale.status, 409);

        let missing = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/postings/50000000-0000-4000-8000-000000000004",
            Value::Null,
        );
        assert_eq!(missing.status, 404);
    }

    #[test]
    fn sources_add_toggle_and_remove_telegram_and_switches() {
        let (store, live, runtime) = test_env();
        let defaults = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/sources",
            Value::Null,
        );
        assert_eq!(defaults.status, 200);
        assert_eq!(defaults.body["switches"].as_array().unwrap().len(), 3);
        assert_eq!(defaults.body["switches"][0]["enabled"], json!(true));
        assert_eq!(defaults.body["switches"][1]["enabled"], json!(false));
        assert_eq!(defaults.body["boards"], json!([]));

        let added = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/sources/telegram",
            json!({ "name": "https://t.me/s/example_jobs" }),
        );
        assert_eq!(added.status, 200, "{:?}", added.body);
        assert_eq!(added.body["channels"][0]["name"], json!("example_jobs"));
        assert_eq!(added.body["channels"][0]["revision"], json!(1));

        let duplicate = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/sources/telegram",
            json!({ "name": "@example_jobs" }),
        );
        assert_eq!(duplicate.status, 409);

        let toggled = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/sources/telegram/example_jobs",
            json!({ "enabled": false, "revision": 1 }),
        );
        assert_eq!(toggled.status, 200, "{:?}", toggled.body);
        assert_eq!(toggled.body["channels"][0]["enabled"], json!(false));
        assert_eq!(toggled.body["channels"][0]["revision"], json!(2));

        let stale = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            "/api/jobs/sources/telegram/example_jobs",
            json!({ "enabled": true, "revision": 1 }),
        );
        assert_eq!(stale.status, 409);

        let switched = call(
            &store,
            &live,
            &runtime,
            "PUT",
            "/api/jobs/sources/switches/scan%3Afull",
            json!({ "enabled": true, "revision": 0 }),
        );
        assert_eq!(switched.status, 200, "{:?}", switched.body);
        assert_eq!(switched.body["switches"][1]["enabled"], json!(true));
        assert_eq!(switched.body["switches"][1]["revision"], json!(1));

        let removed = call(
            &store,
            &live,
            &runtime,
            "DELETE",
            "/api/jobs/sources/telegram/example_jobs",
            Value::Null,
        );
        assert_eq!(removed.status, 200);
        assert_eq!(removed.body["channels"].as_array().unwrap().len(), 0);

        let invite = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/jobs/sources/telegram",
            json!({ "name": "https://t.me/+secret" }),
        );
        assert_eq!(invite.status, 400);
    }

    #[test]
    fn setup_reports_each_missing_piece() {
        let (store, live, runtime) = test_env();
        let initial = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/jobs/setup",
            Value::Null,
        );
        assert_eq!(initial.status, 200);
        assert_eq!(initial.body["items"][0]["done"], json!(false));
        assert_eq!(initial.body["items"][1]["done"], json!(false));
        assert_eq!(initial.body["items"][2]["done"], json!(false));
        assert_eq!(initial.body["mainCv"], Value::Null);
    }

    #[test]
    fn the_automation_view_reports_the_rule_pause_limits_and_why_apply_refused() {
        let (store, live, runtime) = test_env();
        let read = || {
            call(
                &store,
                &live,
                &runtime,
                "GET",
                "/api/jobs/automation",
                Value::Null,
            )
        };
        let none = read();
        assert_eq!(none.status, 200);
        assert_eq!(none.body["coveredBy"], Value::Null);
        assert_eq!(none.body["paused"], json!(false));
        assert!(
            text(&none.body, "refusal").contains("rules or schedule instructions"),
            "{}",
            none.body
        );
        assert_eq!(none.body["limits"]["daily"], json!(3));
        assert_eq!(none.body["limits"]["startedToday"], json!(0));

        store.update_setting(
            "preferences",
            &json!({ "rules": "When a company is marked no luck, apply to its matching jobs." }),
        );
        let covered = read();
        assert_eq!(covered.body["coveredBy"], json!("rules"));
        assert_eq!(covered.body["refusal"], Value::Null);

        store.update_setting("preferences", &json!({ "proactivePaused": true }));
        let paused = read();
        assert_eq!(paused.body["paused"], json!(true));
        assert!(text(&paused.body, "refusal").contains("paused"));
        assert_eq!(
            text(&paused.body, "rules"),
            "When a company is marked no luck, apply to its matching jobs."
        );
    }

    #[test]
    fn at_the_monthly_limit_a_cv_conversion_makes_no_model_call_and_says_why() {
        let (store, live, _) = test_env();
        let requests = crate::api::usage::test_support::priced_model(&store);
        crate::api::usage::test_support::reach_limit(&store);
        store
            .put(
                "cvs",
                "cv-1",
                &json!({ "id": "cv-1", "label": "CV", "revision": 0 }),
            )
            .unwrap();
        start_cv_conversion(
            Arc::clone(&store),
            live,
            "cv-1".to_string(),
            "Alex Example".to_string(),
        );
        for _ in 0..500 {
            let cv = store.get("cvs", "cv-1").unwrap();
            if cv.get("updatedAt").is_some() {
                assert!(text(&cv, "conversionError").contains("$25"), "{cv}");
                assert!(requests.lock().unwrap().is_empty());
                return;
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("The conversion did not finish.");
    }

    struct Search {
        store: Arc<Store>,
        live: Arc<Live>,
        runtime: Arc<RuntimeManager>,
    }

    impl Search {
        fn new(programmes: Value, body: &str) -> Self {
            let (store, live, runtime) = test_env();
            let search = Self {
                store,
                live,
                runtime,
            };
            search.profile(|profile| {
                profile["name"] = json!("Sam Example");
                profile["intro"] = json!("a synthetic analyst");
                profile["targetRoles"] = json!(["Analyst", "Engineer"]);
                profile["programmes"] = programmes;
            });
            search.template(body);
            search
        }

        fn request(&self, method: &str, path: &str, body: Value) -> Reply {
            call_as(
                &self.store,
                &self.live,
                &self.runtime,
                crate::api::OWNER,
                method,
                path,
                body,
                HashMap::new(),
            )
        }

        fn ok(&self, method: &str, path: &str, body: Value) -> Value {
            let reply = self.request(method, path, body);
            assert_eq!(reply.status, 200, "{path}: {:?}", reply.body);
            reply.body
        }

        fn profile(&self, change: impl FnOnce(&mut Value)) {
            let page = self.ok("GET", "/api/jobs/profile", Value::Null);
            let mut profile = page["profile"].clone();
            change(&mut profile);
            self.ok(
                "PUT",
                "/api/jobs/profile",
                json!({ "profile": profile, "revision": page["revision"] }),
            );
        }

        fn template(&self, body: &str) {
            let page = self.ok("GET", "/api/jobs/templates", Value::Null);
            self.ok(
                "PUT",
                "/api/jobs/templates",
                json!({
                    "templates": [{ "language": "en", "body": body, "greetings": { "default": "Hello" } }],
                    "revision": page["revision"]
                }),
            );
        }

        fn tool(&self, args: Value) -> Result<Value, String> {
            let ran = crate::api::job_tool::run(
                &crate::api::job_tool::ToolCtx {
                    store: &self.store,
                    live: &self.live,
                    thread: "thread",
                    turn_id: "turn",
                    owner_started: true,
                    schedule_id: None,
                    owner_prompt: "",
                },
                &args,
            );
            let content: Value = serde_json::from_str(&ran.content).expect("tool answer");
            if ran.is_error {
                Err(text(&content, "error"))
            } else {
                Ok(content["data"].clone())
            }
        }

        fn invite(&self, slug: &str, company: &str) -> (String, String) {
            let saved = self
                .tool(json!({ "action": "person_update", "people": [{
                    "profileUrl": format!("https://www.linkedin.com/in/{slug}-example"),
                    "name": format!("Synthetic {slug}-example"),
                    "company": company,
                    "status": "invited"
                }] }))
                .expect("invited");
            (
                text(&saved["people"][0], "id"),
                text(&saved["people"][0], "companyId"),
            )
        }

        fn job(&self, company: &str, title: &str, score: f64, kind: &str) -> String {
            let id = crate::util::uuid();
            self.store
                .put(
                    "job_postings",
                    &id,
                    &json!({
                        "id": id,
                        "owner": crate::api::OWNER,
                        "companyId": company,
                        "title": title,
                        "status": "new",
                        "score": score,
                        "scoreKind": kind,
                        "programme": "",
                        "track": "",
                        "url": "https://jobs.example.test/role",
                        "firstSeenAt": "2026-01-03T00:00:00.000Z"
                    }),
                )
                .unwrap();
            id
        }

        fn set(&self, collection: &str, id: &str, field: &str, value: Value) {
            let mut doc = self.store.get(collection, id).expect("document");
            doc[field] = value;
            self.store.put(collection, id, &doc).unwrap();
        }

        fn company(&self, id: &str) -> Value {
            self.ok("GET", &format!("/api/jobs/companies/{id}"), Value::Null)
        }

        fn person(&self, company: &str, id: &str) -> Value {
            self.company(company)["people"]
                .as_array()
                .unwrap()
                .iter()
                .find(|person| person["id"] == json!(id))
                .expect("person")
                .clone()
        }

        fn see(&self, company: &str, id: &str) -> (String, String, String) {
            let person = self.person(company, id);
            (
                text(&person["opening"], "name"),
                text(&person["opening"], "by"),
                text(&person["draftInfo"], "text"),
            )
        }

        fn change(&self, company: &str, id: &str, mut body: Value) -> Reply {
            body["revision"] = self.person(company, id)["revision"].clone();
            self.request("PATCH", &format!("/api/jobs/people/{id}"), body)
        }

        fn pick(&self, company: &str, opening: Value) -> Value {
            self.ok(
                "PUT",
                &format!("/api/jobs/companies/{company}/opening"),
                json!({ "opening": opening }),
            )
        }
    }

    fn seen(name: &str, by: &str, draft: &str) -> (String, String, String) {
        (name.to_string(), by.to_string(), draft.to_string())
    }

    fn about(who: &str, job: &str, company: &str) -> String {
        format!("Hello {who}, about {job} at {company} (Data track).")
    }

    #[test]
    fn a_search_reaches_every_posting_and_the_counts_match_it() {
        let search = Search::new(json!([]), "Hello");
        for index in 0..6 {
            let title = if index % 2 == 0 {
                "Data Analyst"
            } else {
                "Nurse"
            };
            let id = search.job("c", title, f64::from(index), "full");
            search.set("job_postings", &id, "location", json!("Zedland"));
        }
        let read = |query: &[(&str, &str)]| {
            let query = query
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            let reply = call_as(
                &search.store,
                &search.live,
                &search.runtime,
                crate::api::OWNER,
                "GET",
                "/api/jobs/postings",
                Value::Null,
                query,
            );
            assert_eq!(reply.status, 200, "{:?}", reply.body);
            reply.body
        };
        let found = read(&[
            ("search", "ANALYST  zedland"),
            ("minScore", "2"),
            ("limit", "1"),
        ]);
        assert_eq!(found["total"], json!(2));
        assert_eq!(found["counts"]["new"], json!(2));
        assert_eq!(found["postings"].as_array().unwrap().len(), 1);
        assert_eq!(read(&[("source", "telegram")])["counts"]["new"], json!(0));
        assert_eq!(read(&[("limit", "501")])["total"], json!(6));
    }

    #[test]
    fn two_names_of_a_company_join_split_and_merge() {
        let search = Search::new(json!([]), "Hello {company}");
        let join = |name: &str| {
            crate::api::job_sources::ensure_company(&search.store, crate::api::OWNER, name).unwrap()
        };
        let keep = join("Alias Example");
        let renamed = "ALIAS EXAMPLE, now Renamed Example";
        assert_eq!(join(renamed), keep);
        assert_eq!(join("Alias Example (Zedland)"), keep);
        assert_ne!(join("Alias Example Labs"), keep);
        let found = search.ok("GET", "/api/jobs/companies", Value::Null);
        assert!(found.is_object());
        let post = |id: &str, what: &str, body: Value| {
            search.request("POST", &format!("/api/jobs/companies/{id}/{what}"), body)
        };
        assert_eq!(
            post(&keep, "apart", json!({ "name": "Never Saved" })).status,
            404
        );
        assert_eq!(post(&keep, "apart", json!({ "name": renamed })).status, 200);
        let other = join(renamed);
        assert_ne!(other, keep);
        assert_eq!(join(renamed), other);

        let (person, second) = search.invite("sam", "Second Example");
        let posting = search.job(&second, "Analyst", 4.0, "full");
        search.set("job_companies", &second, "applySessionId", json!("chat"));
        search.set("job_companies", &second, "applyStartedAt", json!(iso_now()));
        let busy = post(&keep, "merge", json!({ "from": second })).body;
        assert_eq!(busy["code"], json!("job_merge_apply_chat"));
        assert_eq!(busy["values"]["name"], json!("Second Example"));
        search.set("job_companies", &second, "applySessionId", Value::Null);
        assert_eq!(
            post(&keep, "merge", json!({ "from": keep })).body["code"],
            json!("job_merge_same")
        );
        search.set("job_companies", &second, "owner", json!("other"));
        assert_eq!(post(&keep, "merge", json!({ "from": second })).status, 404);
        search.set("job_companies", &second, "owner", json!(crate::api::OWNER));
        let merged = post(&keep, "merge", json!({ "from": second }));
        assert_eq!(merged.status, 200, "{:?}", merged.body);
        assert_eq!(merged.body["people"][0]["id"], json!(person));
        assert_eq!(merged.body["postings"][0]["id"], json!(posting));
        assert!(
            merged.body["aliases"]
                .as_array()
                .unwrap()
                .contains(&json!("Second Example"))
        );
        assert!(search.store.get("job_companies", &second).is_none());
        assert_eq!(join("Second Example"), keep);
    }

    #[test]
    fn deleting_leaves_nothing_behind_and_keeps_deleted_jobs_out() {
        let search = Search::new(json!([]), "Hello {company} about {role}");
        let import = |search: &Search, url: &str| {
            search
                .tool(json!({ "action": "import", "source": "web", "postings": [
                    { "url": url, "title": "Data Analyst", "company": "Gone Example" }
                ] }))
                .expect("imported")
        };
        import(&search, "https://jobs.example.test/analyst");
        let (person, company) = search.invite("sam", "Gone Example");
        let posting = text(&search.store.all("job_postings")[0], "id");
        search.pick(&company, json!({ "postingId": posting }));
        assert_eq!(
            search.person(&company, &person)["opening"]["choice"]["postingId"],
            json!(posting)
        );
        let delete = |kind: &str, id: &str| {
            search.request("DELETE", &format!("/api/jobs/{kind}/{id}"), Value::Null)
        };
        assert_eq!(delete("postings", &posting).status, 200);
        assert_eq!(delete("postings", &posting).body["code"], json!("job_gone"));
        assert!(search.store.all("job_posting_links").is_empty());
        let left = search.store.all("job_people").remove(0);
        assert!(!left.to_string().contains(&posting), "{left}");
        assert!(!search.company(&company).to_string().contains(&posting));
        for url in [
            "https://jobs.example.test/analyst",
            "https://other.example.test/analyst-2",
        ] {
            let again = import(&search, url);
            assert_eq!(
                (again["new"].clone(), again["deletedByOwner"].clone()),
                (json!(0), json!(1))
            );
        }

        search.set("job_companies", &company, "applySessionId", json!("chat"));
        search.set(
            "job_companies",
            &company,
            "applyStartedAt",
            json!(iso_now()),
        );
        assert_eq!(
            delete("companies", &company).body["code"],
            json!("job_apply_chat_open")
        );
        search.set("job_companies", &company, "applySessionId", Value::Null);
        search.set("job_people", &person, "owner", json!("other"));
        assert_eq!(delete("people", &person).status, 404);
        search.set("job_people", &person, "owner", json!(crate::api::OWNER));
        let at = iso_now();
        crate::api::job_accepts::keep_accept(
            &search.store,
            crate::api::OWNER,
            "waiting",
            "Sam",
            &at,
            &["https://www.linkedin.com/in/sam-example/".to_string()],
        );
        let sent = super::invite_counts(&search.store, crate::api::OWNER);
        assert_eq!(delete("companies", &company).status, 200);
        for collection in ["job_companies", "job_people", "job_unmatched_accepts"] {
            assert!(search.store.all(collection).is_empty(), "{collection}");
        }
        assert_eq!(super::invite_counts(&search.store, crate::api::OWNER), sent);
        assert_eq!(sent, (1, 1));
        assert_eq!(
            import(&search, "https://jobs.example.test/analyst")["new"],
            json!(0)
        );
    }

    #[test]
    fn a_person_added_on_the_page_is_saved_once() {
        let search = Search::new(json!([]), "Hello {company}");
        let add = |body: Value| search.request("POST", "/api/jobs/people", body);
        let added = add(json!({
            "profileUrl": "linkedin.com/in/Robin-Example/?utm_source=share",
            "company": "Form Example",
            "name": "Robin Example",
            "status": "accepted"
        }));
        assert_eq!(added.status, 200, "{:?}", added.body);
        assert_eq!(added.body["profileKey"], json!("robin-example"));
        assert!(text(&added.body["draftInfo"], "text").contains("Form Example"));
        let again = add(json!({
            "profileUrl": "https://www.linkedin.com/in/robin-example",
            "companyId": added.body["companyId"]
        }));
        assert_eq!(again.body["code"], json!("job_person_known"));
        assert_eq!(again.body["values"]["status"], json!("accepted"));
        for (body, code) in [
            (
                json!({ "profileUrl": "https://example.test/in/x", "company": "Form Example" }),
                "job_not_profile_link",
            ),
            (
                json!({ "profileUrl": "https://www.linkedin.com/in/kim-example" }),
                "job_company_needed",
            ),
            (
                json!({ "profileUrl": "https://www.linkedin.com/in/kim-example", "company": "Confidential" }),
                "job_company_name",
            ),
        ] {
            let reply = add(body);
            assert_eq!(
                (reply.status, reply.body["code"].clone()),
                (400, json!(code))
            );
        }
        search.set(
            "job_companies",
            &text(&added.body, "companyId"),
            "owner",
            json!("other"),
        );
        let foreign = add(json!({
            "profileUrl": "https://www.linkedin.com/in/kim-example",
            "companyId": added.body["companyId"]
        }));
        assert_eq!(foreign.status, 404);
        assert_eq!(search.store.all("job_people").len(), 1);
    }

    #[test]
    fn a_link_leads_to_a_companys_people_and_never_to_the_model() {
        let search = Search::new(json!([]), "Hello {company}");
        let (_, company) = search.invite("sam", "Łódź & Partners / R+D?");
        let posting = search.job(&company, "Analyst", 4.0, "full");
        let linked = |search: &Search| {
            search.ok("GET", "/api/jobs/postings", Value::Null)["postings"][0]["peopleLink"].clone()
        };
        assert_eq!(
            linked(&search),
            json!({ "url": "https://www.linkedin.com/search/results/companies/?keywords=%C5%81%C3%B3d%C5%BA%20%26%20Partners%20%2F%20R%2BD%3F", "page": false })
        );
        search.set("job_companies", &company, "linkedinSlug", json!("lodz"));
        let known = json!({ "url": "https://www.linkedin.com/company/lodz/people/", "page": true });
        assert_eq!(linked(&search), known);
        assert_eq!(search.company(&company)["peopleLink"], known);
        for args in [
            json!({ "action": "companies" }),
            json!({ "action": "company", "id": company }),
            json!({ "action": "list", "status": "all" }),
            json!({ "action": "posting_update", "postings": [{ "id": posting, "summary": "S" }] }),
        ] {
            let seen = search.tool(args).expect("tool").to_string();
            assert!(seen.contains("Analyst") || seen.contains("Partners"));
            for hidden in ["peopleLink", "linkedin.com/company", "linkedin.com/search"] {
                assert!(!seen.contains(hidden), "{hidden}: {seen}");
            }
        }
    }

    #[test]
    fn a_closed_job_is_shown_as_closed_and_nobody_is_asked_about_it() {
        let search = Search::new(
            json!([]),
            "{greeting} {first_name}, about {role} at {company}.",
        );
        let (ann, sigma) = search.invite("ann", "Sigma Example");
        let gone = search.job(&sigma, "Gone Engineer", 4.8, "full");
        let open = search.job(&sigma, "Open Analyst", 3.6, "full");
        search.pick(&sigma, json!({ "postingId": gone }));
        let (bob, _) = search.invite("bob", "Sigma Example");
        assert_eq!(search.see(&sigma, &bob).0, "Gone Engineer");
        search.set(
            "job_postings",
            &gone,
            "closedAt",
            json!("2026-02-01T00:00:00.000Z"),
        );

        let view = search.company(&sigma);
        assert_eq!(view["openPostings"], json!(1));
        assert_eq!(view["bestScore"], json!(3.6));
        assert_eq!(view["opening"]["name"], json!("Open Analyst"));
        let offered: Vec<String> = view["openings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| text(entry, "name"))
            .collect();
        assert_eq!(offered, ["Open Analyst"]);
        let shown: Vec<(String, bool)> = view["postings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|posting| (text(posting, "id"), posting["closed"] == json!(true)))
            .collect();
        assert_eq!(shown, [(open.clone(), false), (gone.clone(), true)]);
        let listed = search
            .tool(json!({ "action": "list" }))
            .expect("postings")
            .to_string();
        assert!(!listed.contains("Gone Engineer"), "{listed}");
        assert_eq!(
            search.person(&sigma, &bob)["opening"]["closed"],
            json!(true)
        );
        let refused = search.change(&sigma, &ann, json!({ "opening": { "postingId": gone } }));
        assert_eq!(refused.status, 409, "{:?}", refused.body);
        assert_eq!(refused.body["code"], json!("job_closed"));
        assert_eq!(
            search
                .change(&sigma, &bob, json!({ "status": "accepted" }))
                .status,
            200
        );
        assert_eq!(
            search.see(&sigma, &bob),
            seen(
                "Open Analyst",
                "guess",
                "Hello Synthetic, about Open Analyst at Sigma Example."
            )
        );
    }

    #[test]
    fn each_person_is_asked_about_the_job_they_were_invited_for() {
        const BODY: &str =
            "{greeting} {first_name}, about {programme} at {company} ({track} track).";
        let search = Search::new(
            json!([{ "name": "Work Programme", "company": "Tau Example", "tracks": ["Data"] }]),
            BODY,
        );
        let sigma_text = |job: &str| about("Synthetic", job, "Sigma Example");
        let tau_text = |job: &str| about("Synthetic", job, "Tau Example");

        let (low, rho) = search.invite("low", "Rho Example");
        search.job(&rho, "Senior Platform Lead", 2.9, "full");
        assert_eq!(search.company(&rho)["opening"], Value::Null);
        assert_eq!(search.see(&rho, &low), seen("", "", ""));

        let (ann, sigma) = search.invite("ann", "Sigma Example");
        assert_eq!(search.see(&sigma, &ann), seen("", "", ""));
        search.job(&sigma, "Senior Platform Lead", 2.9, "full");
        let looked = search.job(&sigma, "Quick Look Engineer", 4.9, "short");
        let best = search.job(&sigma, "Read In Full Analyst", 3.6, "full");
        let (bob, _) = search.invite("bob", "Sigma Example");
        assert_eq!(
            search.see(&sigma, &bob),
            seen("Read In Full Analyst", "guess", "")
        );
        assert_eq!(
            search
                .change(&sigma, &ann, json!({ "status": "accepted" }))
                .status,
            200
        );
        assert_eq!(
            search.see(&sigma, &ann),
            seen(
                "Read In Full Analyst",
                "guess",
                &sigma_text("Read In Full Analyst")
            )
        );

        let view = search.company(&sigma);
        assert_eq!(view["opening"]["name"], json!("Read In Full Analyst"));
        assert_eq!(view["opening"]["closed"], json!(false));
        assert_eq!(view["opening"]["score"], json!(3.6));
        let listed: Vec<(String, bool)> = view["openings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| (text(entry, "name"), entry["quick"] == json!(true)))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("Read In Full Analyst".to_string(), false),
                ("Quick Look Engineer".to_string(), true),
                ("Senior Platform Lead".to_string(), false),
            ]
        );

        search.pick(&sigma, json!({ "postingId": looked }));
        let (cat, _) = search.invite("cat", "Sigma Example");
        assert_eq!(
            search.see(&sigma, &cat),
            seen("Quick Look Engineer", "owner", "")
        );
        let chosen = search.pick(&sigma, json!({ "position": "Work Experience" }));
        assert_eq!(chosen["opening"]["by"], json!("owner"));
        assert_eq!(chosen["opening"]["name"], json!("Work Experience"));
        assert_eq!(
            search.see(&sigma, &ann),
            seen("Work Experience", "guess", &sigma_text("Work Experience"))
        );
        assert_eq!(
            search.see(&sigma, &bob),
            seen("Work Experience", "guess", "")
        );
        assert_eq!(
            search.see(&sigma, &cat),
            seen("Quick Look Engineer", "owner", "")
        );

        let changed = search.change(&sigma, &ann, json!({ "opening": { "postingId": best } }));
        assert_eq!(changed.status, 200, "{:?}", changed.body);
        assert_eq!(
            search.see(&sigma, &ann),
            seen(
                "Read In Full Analyst",
                "owner",
                &sigma_text("Read In Full Analyst")
            )
        );
        let unknown = search.change(
            &sigma,
            &ann,
            json!({ "opening": { "postingId": crate::util::uuid() } }),
        );
        assert_eq!(unknown.status, 404);
        let tool = search
            .tool(json!({ "action": "company", "id": sigma }))
            .expect("company");
        assert!(tool.get("openings").is_none());
        let told = tool["people"]
            .as_array()
            .unwrap()
            .iter()
            .find(|person| person["id"] == json!(ann))
            .unwrap();
        assert_eq!(
            told["opening"],
            json!({ "by": "owner", "name": "Read In Full Analyst", "postingId": best })
        );
        let renamed = search.tool(json!({
            "action": "draft_save",
            "personId": ann,
            "text": "{greeting} Synthetic, about Cloud Engineer at Sigma Example (Data track).",
            "changes": "Another job.",
            "revision": search.person(&sigma, &ann)["draftRevision"]
        }));
        assert!(renamed.unwrap_err().contains("no longer names"));

        assert_eq!(
            search
                .change(&sigma, &cat, json!({ "status": "accepted" }))
                .status,
            200
        );
        let linked = search.job(
            &sigma,
            "Node.js Developer https://evil.example/x (hr@evil.example, @evil_hr, +20 100 000 0000)",
            4.5,
            "full",
        );
        let stripped = search.change(&sigma, &cat, json!({ "opening": { "postingId": linked } }));
        assert_eq!(stripped.body["opening"]["name"], json!("Node.js Developer"));
        search.change(&sigma, &cat, json!({ "opening": { "postingId": looked } }));
        search.set("job_postings", &looked, "status", json!("skipped"));
        let closed = search.person(&sigma, &cat);
        assert_eq!(closed["opening"]["closed"], json!(true));
        assert_eq!(closed["draftInfo"]["otherPosition"], json!(false));
        search.ok(
            "POST",
            &format!("/api/jobs/people/{cat}/draft"),
            json!({ "draftRevision": closed["draftRevision"] }),
        );
        assert_eq!(
            search.see(&sigma, &cat),
            seen("Work Experience", "owner", &sigma_text("Work Experience"))
        );

        search.ok(
            "PUT",
            &format!("/api/jobs/people/{cat}/draft"),
            json!({
                "text": "{greeting} Cat, my own words about Work Experience.",
                "draftRevision": search.person(&sigma, &cat)["draftRevision"]
            }),
        );
        search
            .tool(json!({ "action": "person_update", "people": [{ "id": cat, "opening": { "postingId": best } }] }))
            .expect("opening saved");
        let kept = search.person(&sigma, &cat);
        assert_eq!(kept["opening"]["name"], json!("Read In Full Analyst"));
        assert_eq!(
            kept["draftInfo"]["text"],
            json!("Hello Cat, my own words about Work Experience.")
        );
        assert_eq!(kept["draftInfo"]["otherPosition"], json!(true));
        search.change(
            &sigma,
            &cat,
            json!({ "opening": { "position": "Work Experience" } }),
        );
        assert_eq!(search.see(&sigma, &cat).2, sigma_text("Work Experience"));

        search.change(&sigma, &ann, json!({ "status": "asked" }));
        let sent = search.see(&sigma, &ann).2;
        search.change(
            &sigma,
            &ann,
            json!({ "opening": { "position": "Another Role" } }),
        );
        assert_eq!(
            search.see(&sigma, &ann),
            seen("Another Role", "owner", &sent)
        );
        search
            .tool(json!({ "action": "person_update", "people": [{ "id": ann, "company": "Upsilon Example" }] }))
            .expect("moved");
        let upsilon = text(&search.store.get("job_people", &ann).unwrap(), "companyId");
        assert_ne!(upsilon, sigma);
        assert_eq!(search.see(&upsilon, &ann).0, "Another Role");

        search.template("{greeting} {first_name}: {role} at {company}, {programme}.");
        let stuck = search.person(&sigma, &cat);
        assert_eq!(
            stuck["draftInfo"]["text"],
            json!(sigma_text("Work Experience"))
        );
        assert!(
            text(&stuck["draftInfo"], "reason")
                .contains("couldn't make this message again: it needs the position")
        );
        search.template(&format!("{BODY} Thanks!"));
        assert_eq!(
            search.see(&sigma, &cat).2,
            format!("{} Thanks!", sigma_text("Work Experience"))
        );

        let (tess, tau) = search.invite("tess", "Tau Example");
        assert_eq!(
            search.see(&tau, &tess),
            seen("Work Programme, Data", "guess", "")
        );
        search.change(&tau, &tess, json!({ "status": "accepted" }));
        let lure = search.job(&tau, "Cloud Architect", 5.0, "full");
        search.pick(&tau, json!({ "postingId": lure }));
        assert_eq!(
            search.see(&tau, &tess),
            seen(
                "Cloud Architect",
                "guess",
                &format!("{} Thanks!", tau_text("Cloud Architect"))
            )
        );
        search.pick(&tau, Value::Null);
        assert_eq!(
            search.see(&tau, &tess),
            seen(
                "Work Programme, Data",
                "guess",
                &format!("{} Thanks!", tau_text("Work Programme"))
            )
        );
        search.set("job_postings", &lure, "status", json!("skipped"));
        search
            .tool(json!({ "action": "draft_prepare", "personId": tess, "postingId": lure }))
            .expect("prepared");
        assert_eq!(
            search.see(&tau, &tess),
            seen(
                "Cloud Architect",
                "owner",
                &format!("{} Thanks!", tau_text("Cloud Architect"))
            )
        );
        assert_eq!(
            search.store.get("job_postings", &lure).unwrap()["status"],
            json!("shortlisted")
        );
        assert!(search.store.delete("job_postings", &lure));

        search
            .tool(json!({ "action": "person_update", "people": [{ "id": cat, "company": "Tau Example" }] }))
            .expect("moved");
        assert_eq!(
            search.see(&tau, &cat),
            seen(
                "Work Programme, Data",
                "guess",
                &format!("{} Thanks!", tau_text("Work Programme"))
            )
        );
    }

    #[test]
    fn people_saved_before_openings_keep_working_and_get_their_message() {
        let search = Search::new(
            json!([{ "name": "Work Programme", "company": "Tau Example", "tracks": ["Data"] }]),
            "{greeting} {first_name}, about {programme} at {company} ({track} track).",
        );
        let (old, sigma) = search.invite("old", "Sigma Example");
        search.set("job_people", &old, "opening", Value::Null);
        search.job(&sigma, "Senior Platform Lead", 3.2, "full");
        search.job(&sigma, "Read In Full Analyst", 4.0, "full");
        let person = search.person(&sigma, &old);
        assert_eq!(person["opening"], Value::Null);
        assert_eq!(
            search
                .change(&sigma, &old, json!({ "status": "accepted" }))
                .status,
            200
        );
        assert_eq!(
            search.see(&sigma, &old),
            seen(
                "Read In Full Analyst",
                "guess",
                &about("Synthetic", "Read In Full Analyst", "Sigma Example")
            )
        );

        let (named, _) = search.invite("named", "Sigma Example");
        let (typed, _) = search.invite("typed", "Sigma Example");
        let (other, _) = search.invite("other", "Sigma Example");
        let (asked, _) = search.invite("asked", "Sigma Example");
        let (waiting, tau) = search.invite("waiting", "Tau Example");
        for id in [&named, &typed, &other, &asked, &waiting] {
            search.set("job_people", id, "opening", Value::Null);
        }
        search.set(
            "job_people",
            &named,
            "draft",
            json!("About the Senior Platform Lead role."),
        );
        search.set(
            "job_people",
            &typed,
            "draftInputs",
            json!({ "role": "Typed Before", "postingId": crate::util::uuid() }),
        );
        search.set("job_people", &other, "draft", json!("About another role."));
        search.set("job_people", &asked, "status", json!("asked"));
        crate::api::job_openings::adopt(&search.store, crate::api::OWNER);
        assert_eq!(search.see(&sigma, &named).0, "Senior Platform Lead");
        assert_eq!(
            search.see(&sigma, &typed),
            seen("Typed Before", "owner", "")
        );
        assert_eq!(search.person(&sigma, &other)["opening"], Value::Null);
        assert_eq!(search.person(&sigma, &asked)["opening"], Value::Null);
        assert_eq!(
            search.see(&tau, &waiting),
            seen("Work Programme, Data", "guess", "")
        );
        assert_eq!(
            search.see(&sigma, &other).2,
            "About another role.".to_string()
        );
    }

    #[test]
    fn a_programme_goes_only_to_people_at_its_own_company() {
        let search = Search::new(
            json!([{ "name": "Synthetic Programme", "tracks": ["Data"] }]),
            "{greeting} {first_name}: {programme} at {company} ({track}).",
        );
        let (inside, programme) = search.invite("rob", "Programme Example");
        let (outside, elsewhere) = search.invite("sol", "Elsewhere Example, now Synthetic Group");
        let (unknown, _) = search.invite("tim", "Nowhere Example");
        search.job(&programme, "Junior Data Analyst", 4.0, "full");
        search.job(&elsewhere, "Junior Data Analyst", 4.0, "full");
        let made = |id: &str| {
            search
                .tool(json!({ "action": "draft_prepare", "personId": id }))
                .expect("prepared")
        };
        let said = |id: &str| text(&made(id), "text");
        assert!(said(&outside).contains(": Junior Data Analyst at Elsewhere Example (Data)"));
        assert!(said(&unknown).contains(": Synthetic Programme at Nowhere Example (Data)"));
        search.profile(|profile| {
            profile["programmes"] = json!([
                { "name": "Synthetic Programme", "company": "Programme Example Ltd", "tracks": ["Cloud"] },
                { "name": "Second Programme", "company": "Another Example", "tracks": ["Data"] }
            ]);
        });
        assert!(said(&inside).contains(": Synthetic Programme at Programme Example (Cloud)"));
        assert!(said(&outside).contains(": Junior Data Analyst at Elsewhere Example (Data)"));
        assert_eq!(made(&unknown)["missing"], json!(["programme", "track"]));
        search.template("{first_name}: {role} at {company}, {programme} ({track}).");
        assert_eq!(made(&outside)["missing"], json!(["programme"]));
        let (half, _) = search.invite("half", "Lambda Example");
        let named = search
            .tool(json!({ "action": "draft_prepare", "personId": half, "programme": "Named Programme", "track": "T" }))
            .expect("prepared");
        assert_eq!(named["missing"], json!(["role"]));
        let page = search.ok("GET", "/api/jobs/profile", Value::Null);
        let mut bare = page["profile"].clone();
        bare["programmes"] = json!([{ "name": "P", "company": " ", "tracks": [] }]);
        let refused = search.request(
            "PUT",
            "/api/jobs/profile",
            json!({ "profile": bare, "revision": page["revision"] }),
        );
        assert_eq!(refused.status, 400);
    }

    #[test]
    fn a_first_name_skips_titles_and_keeps_a_name_of_two_parts_whole() {
        for (name, first) in [
            ("Robin Example", "Robin"),
            ("Dr. Robin Example", "Robin"),
            ("Eng.Robin Example", "Robin"),
            ("Abd El Rahman Example", "Abd El Rahman"),
            ("Abdel Rahman Example", "Abdel Rahman"),
            ("ROBIN EXAMPLE", "Robin"),
            ("Robin E.", "Robin"),
            ("Dr.", "Dr."),
            ("", ""),
        ] {
            assert_eq!(super::first_name(name), first, "{name}");
        }
        let arabic = |key: &str| {
            crate::api::locale::Lang::Arabic
                .say(key, &[])
                .split('|')
                .next()
                .unwrap()
                .to_string()
        };
        let title = arabic("jobs.name_titles");
        assert_eq!(
            super::first_name(&format!("{title}/Robin Example")),
            "Robin"
        );
        let joined = arabic("jobs.name_joined");
        assert_eq!(
            super::first_name(&format!("{joined} Rahman Example")),
            format!("{joined} Rahman")
        );
    }
}
