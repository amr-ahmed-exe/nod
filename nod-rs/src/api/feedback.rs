use super::{Ctx, Reply};
use crate::db::Store;
use crate::runtime::errors::Redactor;
use crate::util::{iso, iso_now, now, parse_iso, sha256_hex, uuid};
use chrono::Offset;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

const FEEDBACK: &str = "feedback";
const DRAFTS: &str = "bug_reports";
const TRACES: &str = "turn_traces";

const TEXT_LIMIT: usize = 12_000;
const ATTACHMENT_LIMIT: usize = 3;
const ATTACHMENT_BYTES: usize = 2 * 1024 * 1024;
const TOTAL_ATTACHMENT_BYTES: usize = 4 * 1024 * 1024;
const REPORT_BYTES: usize = 512 * 1024;
const REQUEST_BYTES: usize = 7 * 1024 * 1024;
const REPORT_REQUEST_BYTES: usize = 256 * 1024;
const DAY_MS: i64 = 86_400_000;
const REPORT_TTL_MS: i64 = 3_600_000;
const UNKNOWN_WINDOW_MS: i64 = 300_000;
const QUEUE_LIMIT: usize = 5;
const MAX_ATTEMPTS: i64 = 10;
const LIST_LIMIT: usize = 50;

const MIME_TYPES: [&str; 7] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "application/pdf",
    "text/plain",
    "application/json",
    "text/csv",
];

const INTEGRATIONS: [&str; 10] = [
    "gmail",
    "googlecalendar",
    "googledrive",
    "googlesheets",
    "googledocs",
    "slack",
    "notion",
    "linear",
    "n8n",
    "outlook",
];

const PROVIDERS: [&str; 9] = [
    "openai",
    "anthropic",
    "openrouter",
    "amazon-bedrock",
    "google-vertex",
    "google",
    "azure",
    "typesafe",
    "compatible",
];

const ACTIVITY_AREAS: [&str; 13] = [
    "application",
    "onboarding",
    "chat",
    "settings",
    "apps",
    "models",
    "browser",
    "channels",
    "tasks",
    "usage",
    "vault",
    "feedback",
    "other",
];

const ACTIVITY_ACTIONS: [&str; 8] = [
    "load",
    "save",
    "send",
    "connect",
    "disconnect",
    "prepare",
    "stop",
    "render",
];

const FAILURE_REASONS: [&str; 11] = [
    "authentication",
    "permission",
    "rate_limited",
    "timeout",
    "unavailable",
    "invalid_request",
    "cancelled",
    "unknown",
    "invalid_configuration",
    "authorization_failed",
    "verification_failed",
];

const ACTIVITY_PROVIDERS: [&str; 8] = [
    "openai",
    "anthropic",
    "openrouter",
    "amazon-bedrock",
    "google-vertex",
    "azure",
    "compatible",
    "other",
];

const CONNECTION_METHODS: [&str; 5] = ["managed_app", "browser", "http", "mcp", "cli"];
const CONNECTION_STATUSES: [&str; 4] = ["started", "connected", "failed", "disconnected"];

const SUBMISSION_KEYS: [&str; 11] = [
    "submissionId",
    "category",
    "feedback",
    "appVersion",
    "appRelease",
    "platform",
    "development",
    "source",
    "appModified",
    "reportId",
    "attachments",
];

const ATTACHMENT_KEYS: [&str; 3] = ["name", "mimeType", "data"];
const REPORT_KEYS: [&str; 4] = ["activity", "errorsAvailable", "errors", "client"];
const ERROR_KEYS: [&str; 4] = ["type", "message", "stack", "ageMs"];
const CLIENT_KEYS: [&str; 14] = [
    "online",
    "visibility",
    "stream",
    "lastEventAgeMs",
    "streamReconnects",
    "savedMessages",
    "renderedMessages",
    "pendingTurn",
    "viewport",
    "locale",
    "timeZone",
    "clockOffsetMs",
    "uptimeMs",
    "chat",
];

struct StoredReport {
    owner: String,
    id: String,
    content: String,
    expires_at: i64,
}

struct Repair {
    envelope: Value,
    expires_at: i64,
}

#[derive(Default)]
struct Queue {
    reports: Vec<StoredReport>,
    repairs: Vec<(String, Repair)>,
    pending: HashSet<String>,
}

impl Queue {
    fn sweep(&mut self, now_ms: i64) {
        self.reports.retain(|report| report.expires_at > now_ms);
        self.repairs
            .retain(|(_, repair)| repair.expires_at > now_ms);
    }

    fn report(&self, owner: &str, id: &str) -> Option<&StoredReport> {
        self.reports
            .iter()
            .find(|report| report.owner == owner && report.id == id)
    }

    fn keep_report(&mut self, report: StoredReport) {
        if let Some(index) = self
            .reports
            .iter()
            .position(|item| item.owner == report.owner && item.id == report.id)
        {
            self.reports.remove(index);
        } else if self.reports.len() >= QUEUE_LIMIT {
            self.reports.remove(0);
        }
        self.reports.push(report);
    }

    fn keep_repair(&mut self, key: String, repair: Repair) {
        if let Some(index) = self.repairs.iter().position(|(item, _)| item == &key) {
            self.repairs.remove(index);
        } else if self.repairs.len() >= QUEUE_LIMIT {
            self.repairs.remove(0);
        }
        self.repairs.push((key, repair));
    }

    fn repair(&self, key: &str) -> Option<&Repair> {
        self.repairs
            .iter()
            .find(|(item, _)| item == key)
            .map(|(_, repair)| repair)
    }

    fn has_repair(&self, key: &str) -> bool {
        self.repairs.iter().any(|(item, _)| item == key)
    }

    fn remove_repair(&mut self, key: &str) {
        self.repairs.retain(|(item, _)| item != key);
    }
}

static QUEUE: OnceLock<Mutex<Queue>> = OnceLock::new();
static WRITES: Mutex<()> = Mutex::new(());

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE
        .get_or_init(|| Mutex::new(Queue::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn writes() -> MutexGuard<'static, ()> {
    WRITES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

type Failure = (u16, String);

fn invalid() -> Failure {
    (400, "Check the supplied values.".to_string())
}

fn fail(status: u16, message: impl Into<String>) -> Failure {
    (status, message.into())
}

fn refuse(failure: Failure) -> Reply {
    Reply::error(failure.0, failure.1)
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let delivery = EnvDelivery::new();
    handle_with(ctx, &delivery)
}

fn handle_with(ctx: &Ctx, delivery: &dyn Delivery) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if method == "GET" && path == "/api/feedback/context" {
        return Some(Reply::ok(context(delivery)));
    }
    if method == "POST" && path == "/api/feedback/report" {
        return Some(prepare_report(ctx));
    }
    if method == "POST" && path == "/api/feedback" {
        return Some(submit(ctx, delivery));
    }
    if method == "GET" && path == "/api/feedback" {
        return Some(list(ctx));
    }

    if let Some(rest) = path.strip_prefix("/api/feedback/drafts/") {
        if let Some(id) = rest.strip_suffix("/send")
            && method == "POST"
            && !id.contains('/')
        {
            return Some(send_draft(ctx, id, delivery));
        }
        if method == "GET" && !rest.contains('/') {
            return Some(read_draft(ctx, rest, delivery));
        }
    }

    if let Some(id) = path.strip_prefix("/api/feedback/") {
        if let Some(id) = id.strip_suffix("/retry")
            && method == "POST"
            && !id.contains('/')
        {
            return Some(retry(ctx, id, delivery));
        }
        if method == "GET" && !id.contains('/') {
            return Some(read_submission(ctx, id, delivery));
        }
    }

    None
}

fn context(delivery: &dyn Delivery) -> Value {
    let technical = technical_context();
    json!({
        "enabled": delivery.configured(),
        "recipient": delivery.recipient(),
        "appVersion": technical.app_version,
        "appRelease": technical.app_release,
        "development": technical.development,
        "source": technical.source,
        "appModified": technical.app_modified,
        "platform": technical.platform
    })
}

fn submit(ctx: &Ctx, delivery: &dyn Delivery) -> Reply {
    if ctx.body_bytes.len() > REQUEST_BYTES {
        return Reply::error(413, "Request payload exceeds limit.");
    }
    let input = match parse_submission(&ctx.body) {
        Ok(input) => input,
        Err(failure) => return refuse(failure),
    };
    match deliver(ctx, &input, delivery, false) {
        Ok(receipt) => Reply::ok(receipt),
        Err(failure) => refuse(failure),
    }
}

fn prepare_report(ctx: &Ctx) -> Reply {
    if ctx.body_bytes.len() > REPORT_REQUEST_BYTES {
        return Reply::error(413, "The diagnostic report is too large.");
    }
    if !ctx.body_bytes.is_empty()
        && ctx.body.is_null()
        && serde_json::from_slice::<Value>(ctx.body_bytes).is_err()
    {
        return refuse(invalid());
    }
    let request = match parse_report_request(&ctx.body) {
        Ok(request) => request,
        Err(failure) => return refuse(failure),
    };
    let content = match build_report(ctx, &request) {
        Ok(content) => content,
        Err(failure) => return refuse(failure),
    };
    if content.len() > REPORT_BYTES {
        return Reply::error(413, "The diagnostic report is too large.");
    }
    let id = uuid();
    let expires_at = now() + chrono::Duration::milliseconds(REPORT_TTL_MS);
    let mut queue = queue();
    queue.sweep(now().timestamp_millis());
    queue.keep_report(StoredReport {
        owner: ctx.owner.to_string(),
        id: id.clone(),
        content: content.clone(),
        expires_at: expires_at.timestamp_millis(),
    });
    Reply::ok(json!({
        "id": id,
        "content": content,
        "expiresAt": iso(expires_at)
    }))
}

fn list(ctx: &Ctx) -> Reply {
    let now_ms = now().timestamp_millis();
    let mut rows: Vec<(String, Value)> = ctx
        .store
        .pairs(FEEDBACK)
        .into_iter()
        .filter(|(_, doc)| doc.get("owner").and_then(Value::as_str) == Some(ctx.owner))
        .filter(|(_, doc)| doc.get("status").and_then(Value::as_str).is_some())
        .map(|(_, doc)| {
            (
                doc.get("createdAt")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                doc,
            )
        })
        .collect();
    rows.sort_by(|left, right| right.0.cmp(&left.0));
    rows.truncate(LIST_LIMIT);
    let mut queue = queue();
    queue.sweep(now_ms);
    let receipts: Vec<Value> = rows
        .iter()
        .map(|(_, doc)| {
            let id = text_of(doc, "id");
            receipt(doc, queue.has_repair(&owner_key(ctx.owner, &id)))
        })
        .collect();
    Reply::ok(json!({ "submissions": receipts }))
}

fn read_submission(ctx: &Ctx, raw_id: &str, delivery: &dyn Delivery) -> Reply {
    let id = match uuid_v4(raw_id) {
        Some(id) => id,
        None => return refuse(invalid()),
    };
    let key = owner_key(ctx.owner, &id);
    {
        let _guard = writes();
        if owned_get(ctx.store, FEEDBACK, ctx.owner, &id).is_none() {
            let now = iso_now();
            if let Err(error) = ctx.store.put(
                FEEDBACK,
                &key,
                &json!({
                    "id": id,
                    "owner": ctx.owner,
                    "requestHash": "",
                    "payloadHash": "",
                    "status": "rejected",
                    "createdAt": now,
                    "updatedAt": now,
                    "attempt": 0
                }),
            ) {
                return Reply::error(
                    500,
                    format!("Could not read the feedback submission: {error}"),
                );
            }
        }
    }
    let Some(row) = owned_get(ctx.store, FEEDBACK, ctx.owner, &id) else {
        return Reply::error(500, "Could not read the feedback submission.");
    };
    let mut queue = queue();
    queue.sweep(now().timestamp_millis());
    let pending = queue.pending.contains(&key);
    let can_retry = queue.has_repair(&key);
    drop(queue);

    let status = text_of(&row, "status");
    if matches!(status.as_str(), "submitted" | "rejected") || pending {
        return Reply::ok(receipt(&row, can_retry));
    }
    if status == "unknown"
        && let Some(created) = row.get("createdAt").and_then(Value::as_str)
        && let Some(started) = parse_iso(created)
        && now().timestamp_millis() - started.timestamp_millis() < UNKNOWN_WINDOW_MS
    {
        let mut value = receipt(&row, can_retry);
        value["message"] =
            json!("Delivery is still being confirmed. Check again in a few minutes.");
        return Reply::ok(value);
    }
    if !delivery.configured() {
        return Reply::ok(receipt(&row, can_retry));
    }
    let attempt = row.get("attempt").and_then(Value::as_i64).unwrap_or(0);
    let payload_hash = text_of(&row, "payloadHash");
    let delivered = delivery.status(&id, &payload_hash);
    match save(ctx.store, ctx.owner, &delivered, attempt) {
        Ok(value) => Reply::ok(value),
        Err(_) => Reply::ok(receipt(&row, can_retry)),
    }
}

fn retry(ctx: &Ctx, raw_id: &str, delivery: &dyn Delivery) -> Reply {
    let id = match uuid_v4(raw_id) {
        Some(id) => id,
        None => return refuse(invalid()),
    };
    if !empty_object(&ctx.body) {
        return refuse(invalid());
    }
    let key = owner_key(ctx.owner, &id);
    let now_ms = now().timestamp_millis();
    let mut guard = queue();
    guard.sweep(now_ms);
    drop(guard);
    let Some(row) = owned_get(ctx.store, FEEDBACK, ctx.owner, &id) else {
        return Reply::error(
            409,
            "Check the original submission before retrying attachments.",
        );
    };
    if text_of(&row, "status") != "partial" {
        return Reply::error(
            409,
            "Check the original submission before retrying attachments.",
        );
    }
    let attempt = row.get("attempt").and_then(Value::as_i64).unwrap_or(0);
    let guard = queue();
    if guard.pending.contains(&key) {
        return Reply::ok(receipt(&row, guard.has_repair(&key)));
    }
    let Some(repair) = guard.repair(&key) else {
        return Reply::error(
            410,
            "The original attachments are no longer available. Open the feedback to add them.",
        );
    };
    let mut envelope = repair.envelope.clone();
    envelope["action"] = json!("repair");
    drop(guard);
    if !delivery.configured() {
        return Reply::error(503, "Feedback sending is not configured yet.");
    }
    queue().pending.insert(key.clone());
    let delivered = delivery.submit(&envelope);
    let result =
        save(ctx.store, ctx.owner, &delivered, attempt).unwrap_or_else(|_| receipt(&row, false));
    queue().pending.remove(&key);
    Reply::ok(result)
}

fn read_draft(ctx: &Ctx, raw_id: &str, delivery: &dyn Delivery) -> Reply {
    let id = match uuid_v4(raw_id) {
        Some(id) => id,
        None => return refuse(invalid()),
    };
    let Some(draft) = draft_doc(ctx.store, ctx.owner, &id) else {
        return Reply::error(404, "This bug report is no longer available.");
    };
    let receipt = sent_receipt(ctx.store, ctx.owner, &id);
    Reply::ok(json!({
        "id": id,
        "summary": text_of(&draft, "summary"),
        "enabled": delivery.configured(),
        "receipt": receipt
    }))
}

fn send_draft(ctx: &Ctx, raw_id: &str, delivery: &dyn Delivery) -> Reply {
    let id = match uuid_v4(raw_id) {
        Some(id) => id,
        None => return refuse(invalid()),
    };
    let report_id = match parse_draft_send(&ctx.body) {
        Ok(value) => value,
        Err(failure) => return refuse(failure),
    };
    let Some(draft) = draft_doc(ctx.store, ctx.owner, &id) else {
        return Reply::error(404, "This bug report is no longer available.");
    };
    let sent = sent_receipt(ctx.store, ctx.owner, &id);
    if !sent.is_null() {
        return Reply::ok(sent);
    }
    let technical = technical_context();
    let input = SubmissionInput {
        submission_id: id,
        category: "bug".to_string(),
        feedback: text_of(&draft, "summary"),
        app_version: technical.app_version,
        app_release: technical.app_release,
        platform: technical.platform,
        development: technical.development,
        source: technical.source,
        app_modified: technical.app_modified,
        report_id,
        attachments: Vec::new(),
    };
    match deliver(ctx, &input, delivery, true) {
        Ok(receipt) => Reply::ok(receipt),
        Err(failure) => refuse(failure),
    }
}

fn deliver(
    ctx: &Ctx,
    input: &SubmissionInput,
    delivery: &dyn Delivery,
    retry: bool,
) -> Result<Value, Failure> {
    if !delivery.configured() {
        return Err(fail(503, "Feedback sending is not configured yet."));
    }
    let request_hash = sha256_hex(canonical_request(input).as_bytes());
    if let Some(previous) = owned_get(ctx.store, FEEDBACK, ctx.owner, &input.submission_id) {
        let previous_status = text_of(&previous, "status");
        if !(retry && previous_status == "rejected") {
            if text_of(&previous, "requestHash") != request_hash && !rejection_claim(&previous) {
                return Err(fail(409, "This submission already has different content."));
            }
            let key = owner_key(ctx.owner, &input.submission_id);
            let mut guard = queue();
            guard.sweep(now().timestamp_millis());
            return Ok(receipt(&previous, guard.has_repair(&key)));
        }
    }

    let now_ms = now().timestamp_millis();
    let mut guard = queue();
    guard.sweep(now_ms);
    let snapshot = match &input.report_id {
        Some(report_id) => match guard.report(ctx.owner, report_id) {
            Some(report) => Some(report.content.clone()),
            None => return Err(fail(410, "Refresh the diagnostic report before sending.")),
        },
        None => None,
    };
    drop(guard);

    let mut attachments = Vec::with_capacity(input.attachments.len());
    let mut total = 0usize;
    for attachment in &input.attachments {
        let file = attachment_file(attachment)?;
        total += attachment_bytes(&attachment.data).map_or(0, |bytes| bytes.len());
        attachments.push(file);
    }
    if total > TOTAL_ATTACHMENT_BYTES {
        return Err(fail(413, "Attachments must total no more than 4 MB."));
    }
    let report = snapshot.map(|content| {
        json!({
            "name": "nod-diagnostic-report.json",
            "mimeType": "application/json",
            "data": base64_encode(content.as_bytes()),
            "sha256": sha256_hex(content.as_bytes())
        })
    });
    let technical = technical_from_submission(input);
    let canonical = canonical_envelope(input, &technical, report.as_ref(), &attachments);
    let payload_hash = sha256_hex(canonical.as_bytes());
    let envelope = envelope_value(input, &technical, report, &attachments, &payload_hash);

    let attempt = {
        let _guard = writes();
        let previous = owned_get(ctx.store, FEEDBACK, ctx.owner, &input.submission_id);
        if let Some(previous) = previous {
            let previous_status = text_of(&previous, "status");
            if !(retry && previous_status == "rejected") {
                if text_of(&previous, "requestHash") != request_hash && !rejection_claim(&previous)
                {
                    return Err(fail(409, "This submission already has different content."));
                }
                let key = owner_key(ctx.owner, &input.submission_id);
                let mut guard = queue();
                guard.sweep(now().timestamp_millis());
                return Ok(receipt(&previous, guard.has_repair(&key)));
            }
            let previous_attempt = previous.get("attempt").and_then(Value::as_i64).unwrap_or(0);
            if previous_attempt >= MAX_ATTEMPTS {
                return Err(fail(
                    429,
                    "This submission was retried too many times. Try again later.",
                ));
            }
            let attempt = previous_attempt + 1;
            let key = owner_key(ctx.owner, &input.submission_id);
            let mut updated = previous.clone();
            updated["requestHash"] = json!(request_hash);
            updated["payloadHash"] = json!(payload_hash);
            updated["status"] = json!("unknown");
            updated["attempt"] = json!(attempt);
            updated["createdAt"] = json!(iso_now());
            updated["updatedAt"] = json!(iso_now());
            if let Some(object) = updated.as_object_mut() {
                object.remove("issueUrl");
            }
            if let Err(error) = ctx.store.put(FEEDBACK, &key, &updated) {
                return Err(fail(
                    500,
                    format!("Could not save the feedback submission: {error}"),
                ));
            }
            attempt
        } else {
            let key = owner_key(ctx.owner, &input.submission_id);
            let now = iso_now();
            let row = json!({
                "id": input.submission_id,
                "owner": ctx.owner,
                "requestHash": request_hash,
                "payloadHash": payload_hash,
                "status": "unknown",
                "createdAt": now,
                "updatedAt": now,
                "attempt": 0
            });
            if let Err(error) = ctx.store.put(FEEDBACK, &key, &row) {
                return Err(fail(
                    500,
                    format!("Could not save the feedback submission: {error}"),
                ));
            }
            0
        }
    };

    let key = owner_key(ctx.owner, &input.submission_id);
    {
        let mut guard = queue();
        guard.pending.insert(key.clone());
        guard.keep_repair(
            key.clone(),
            Repair {
                envelope: envelope.clone(),
                expires_at: now().timestamp_millis() + REPORT_TTL_MS,
            },
        );
    }
    let delivered = delivery.submit(&envelope);
    let result = save(ctx.store, ctx.owner, &delivered, attempt).unwrap_or_else(|_| {
        json!({
            "submissionId": input.submission_id,
            "status": "unknown"
        })
    });
    queue().pending.remove(&key);
    Ok(result)
}

fn save(store: &Store, owner: &str, value: &Value, attempt: i64) -> Result<Value, String> {
    let _guard = writes();
    let id = text_of(value, "submissionId");
    let status = text_of(value, "status");
    if !matches!(
        status.as_str(),
        "submitted" | "partial" | "unknown" | "rejected"
    ) {
        return Err("The feedback service returned an invalid status.".to_string());
    }
    let key = owner_key(owner, &id);
    let Some(mut row) = owned_get(store, FEEDBACK, owner, &id) else {
        return Err("The feedback submission could not be found.".to_string());
    };
    let current = text_of(&row, "status");
    if current == "submitted" || row.get("attempt").and_then(Value::as_i64) != Some(attempt) {
        return Ok(receipt(&row, queue().has_repair(&key)));
    }
    let next = if current == "partial" && status != "submitted" {
        "partial"
    } else {
        status.as_str()
    };
    row["status"] = json!(next);
    if let Some(issue) = value.get("issueUrl").and_then(Value::as_str)
        && !issue.is_empty()
    {
        row["issueUrl"] = json!(issue);
    }
    row["updatedAt"] = json!(iso_now());
    store.put(FEEDBACK, &key, &row)?;
    if matches!(next, "submitted" | "rejected") {
        queue().remove_repair(&key);
    }
    let mut out = receipt(&row, queue().has_repair(&key));
    if let Some(message) = value.get("message").and_then(Value::as_str)
        && !message.is_empty()
    {
        out["message"] = json!(message);
    }
    Ok(out)
}

fn sent_receipt(store: &Store, owner: &str, id: &str) -> Value {
    match owned_get(store, FEEDBACK, owner, id) {
        Some(row) if text_of(&row, "status") != "rejected" => {
            receipt(&row, queue().has_repair(&owner_key(owner, id)))
        }
        _ => Value::Null,
    }
}

fn receipt(row: &Value, can_retry: bool) -> Value {
    let status = text_of(row, "status");
    let mut value = json!({
        "submissionId": text_of(row, "id"),
        "status": status
    });
    if let Some(issue) = row.get("issueUrl").and_then(Value::as_str)
        && !issue.is_empty()
    {
        value["issueUrl"] = json!(issue);
    }
    if status == "partial" {
        value["canRetryAttachments"] = json!(can_retry);
    }
    value
}

fn rejection_claim(row: &Value) -> bool {
    text_of(row, "status") == "rejected"
        && text_of(row, "requestHash").is_empty()
        && text_of(row, "payloadHash").is_empty()
}

fn owner_key(owner: &str, id: &str) -> String {
    format!("{owner}:{id}")
}

fn owned_get(store: &Store, collection: &str, owner: &str, id: &str) -> Option<Value> {
    store
        .get(collection, &owner_key(owner, id))
        .filter(|doc| doc.get("owner").and_then(Value::as_str) == Some(owner))
}

fn draft_doc(store: &Store, owner: &str, id: &str) -> Option<Value> {
    let doc = owned_get(store, DRAFTS, owner, id)?;
    let summary = doc
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if summary.is_empty() || utf16_len(&summary) > TEXT_LIMIT {
        return None;
    }
    let mut value = doc;
    value["summary"] = json!(summary);
    Some(value)
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

struct SubmissionInput {
    submission_id: String,
    category: String,
    feedback: String,
    app_version: Option<String>,
    app_release: Option<String>,
    platform: Option<String>,
    development: bool,
    source: String,
    app_modified: Option<bool>,
    report_id: Option<String>,
    attachments: Vec<Attachment>,
}

struct Attachment {
    name: String,
    mime_type: String,
    data: String,
}

struct ClientError {
    kind: String,
    message: String,
    stack: Option<String>,
    age_ms: f64,
}

struct ReportRequest {
    activity: Vec<Value>,
    errors: Vec<ClientError>,
    errors_available: Option<bool>,
    client: Option<Value>,
}

fn parse_submission(body: &Value) -> Result<SubmissionInput, Failure> {
    let Some(object) = body.as_object() else {
        return Err(invalid());
    };
    if !exact_keys(object, &SUBMISSION_KEYS) {
        return Err(invalid());
    }
    let submission_id = object
        .get("submissionId")
        .and_then(Value::as_str)
        .and_then(uuid_v4)
        .ok_or_else(invalid)?;
    let category = object
        .get("category")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "bug" | "feature" | "other"))
        .ok_or_else(invalid)?
        .to_string();
    let feedback = trimmed_string(object, "feedback", TEXT_LIMIT, false)?;
    let app_version = nullable_trimmed(object, "appVersion", 100, false)?;
    let app_release = nullable_trimmed(object, "appRelease", 200, true)?;
    let platform = nullable_trimmed(object, "platform", 100, true)?;
    let development = object
        .get("development")
        .and_then(Value::as_bool)
        .ok_or_else(invalid)?;
    let source = object
        .get("source")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "desktop" | "local-web"))
        .ok_or_else(invalid)?
        .to_string();
    let app_modified = match object.get("appModified").ok_or_else(invalid)? {
        Value::Null => None,
        Value::Bool(value) => Some(*value),
        _ => return Err(invalid()),
    };
    let report_id = match object.get("reportId").ok_or_else(invalid)? {
        Value::Null => None,
        Value::String(value) => Some(uuid_v4(value).ok_or_else(invalid)?),
        _ => return Err(invalid()),
    };
    let attachments = object
        .get("attachments")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if attachments.len() > ATTACHMENT_LIMIT {
        return Err(invalid());
    }
    let mut parsed = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        let Some(entry) = attachment.as_object() else {
            return Err(invalid());
        };
        if !exact_keys(entry, &ATTACHMENT_KEYS) {
            return Err(invalid());
        }
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty() && utf16_len(value) <= 160)
            .filter(|value| {
                !value
                    .chars()
                    .any(|character| matches!(character, '/' | '\\') || character <= '\u{1f}')
            })
            .ok_or_else(invalid)?
            .to_string();
        let mime_type = entry
            .get("mimeType")
            .and_then(Value::as_str)
            .filter(|value| MIME_TYPES.contains(value))
            .ok_or_else(invalid)?
            .to_string();
        let data = entry
            .get("data")
            .and_then(Value::as_str)
            .filter(|value| utf16_len(value) <= (ATTACHMENT_BYTES.div_ceil(3)) * 4)
            .ok_or_else(invalid)?
            .to_string();
        parsed.push(Attachment {
            name,
            mime_type,
            data,
        });
    }
    Ok(SubmissionInput {
        submission_id,
        category,
        feedback,
        app_version,
        app_release,
        platform,
        development,
        source,
        app_modified,
        report_id,
        attachments: parsed,
    })
}

fn parse_draft_send(body: &Value) -> Result<Option<String>, Failure> {
    let Some(object) = body.as_object() else {
        return Err(invalid());
    };
    if object.len() != 1 || !object.contains_key("reportId") {
        return Err(invalid());
    }
    match object.get("reportId") {
        Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(uuid_v4(value).ok_or_else(invalid)?)),
        _ => Err(invalid()),
    }
}

fn parse_report_request(body: &Value) -> Result<ReportRequest, Failure> {
    let object = match body {
        Value::Null => return Ok(empty_report_request()),
        Value::Object(object) => object,
        _ => return Err(invalid()),
    };
    if !exact_keys(object, &REPORT_KEYS) {
        return Err(invalid());
    }
    let activity = match object.get("activity") {
        None => Vec::new(),
        Some(Value::Array(items)) if items.len() <= 100 => items.clone(),
        _ => return Err(invalid()),
    };
    let mut errors_available = match object.get("errorsAvailable") {
        None => None,
        Some(Value::Bool(value)) => Some(*value),
        _ => return Err(invalid()),
    };
    let errors = match object.get("errors") {
        None => Vec::new(),
        Some(Value::Array(items)) if items.len() <= 10 => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(parse_client_error(item)?);
            }
            errors_available = errors_available.or(Some(true));
            values
        }
        _ => return Err(invalid()),
    };
    let client = match object.get("client") {
        None => None,
        Some(value) => Some(parse_client(value)?),
    };
    Ok(ReportRequest {
        activity,
        errors,
        errors_available,
        client,
    })
}

fn empty_report_request() -> ReportRequest {
    ReportRequest {
        activity: Vec::new(),
        errors: Vec::new(),
        errors_available: None,
        client: None,
    }
}

fn parse_client_error(value: &Value) -> Result<ClientError, Failure> {
    let Some(object) = value.as_object() else {
        return Err(invalid());
    };
    if !object.keys().all(|key| ERROR_KEYS.contains(&key.as_str()))
        || !object.contains_key("type")
        || !object.contains_key("message")
        || !object.contains_key("ageMs")
    {
        return Err(invalid());
    }
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "render" | "error" | "rejection"))
        .ok_or_else(invalid)?
        .to_string();
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .filter(|value| utf16_len(value) <= 8_192)
        .ok_or_else(invalid)?
        .to_string();
    let stack = match object.get("stack") {
        None => None,
        Some(Value::String(value)) if utf16_len(value) <= 8_192 => Some(value.clone()),
        _ => return Err(invalid()),
    };
    let age_ms = object
        .get("ageMs")
        .and_then(Value::as_f64)
        .filter(|value| (0.0..=1_800_000.0).contains(value))
        .ok_or_else(invalid)?;
    Ok(ClientError {
        kind,
        message,
        stack,
        age_ms,
    })
}

fn parse_client(value: &Value) -> Result<Value, Failure> {
    let Some(object) = value.as_object() else {
        return Err(invalid());
    };
    if object
        .keys()
        .any(|key| !CLIENT_KEYS.contains(&key.as_str()))
    {
        return Err(invalid());
    }
    let mut output = Map::new();
    for (key, value) in object {
        let checked = match key.as_str() {
            "online" => Value::Bool(value.as_bool().ok_or_else(invalid)?),
            "visibility" => Value::String(
                value
                    .as_str()
                    .filter(|item| matches!(*item, "visible" | "hidden"))
                    .ok_or_else(invalid)?
                    .to_string(),
            ),
            "stream" => Value::String(
                value
                    .as_str()
                    .filter(|item| matches!(*item, "open" | "connecting" | "closed" | "unknown"))
                    .ok_or_else(invalid)?
                    .to_string(),
            ),
            "lastEventAgeMs" => nullable_int(value, 0, 31_536_000_000)?,
            "streamReconnects" => Value::Number(int_in(value, 0, 1_000_000)?.into()),
            "savedMessages" => nullable_int(value, 0, 1_000_000)?,
            "renderedMessages" => nullable_int(value, 0, 1_000_000)?,
            "pendingTurn" => match value {
                Value::Null => Value::Null,
                Value::Bool(item) => Value::Bool(*item),
                _ => return Err(invalid()),
            },
            "viewport" => {
                let Some(viewport) = value.as_object() else {
                    return Err(invalid());
                };
                if viewport.len() != 2
                    || !viewport.contains_key("width")
                    || !viewport.contains_key("height")
                {
                    return Err(invalid());
                }
                json!({
                    "width": int_in(viewport.get("width").ok_or_else(invalid)?, 0, 1_000_000)?,
                    "height": int_in(viewport.get("height").ok_or_else(invalid)?, 0, 1_000_000)?
                })
            }
            "locale" => Value::String(
                value
                    .as_str()
                    .filter(|item| {
                        valid_chars(item, 1, 35, |character| {
                            character.is_ascii_alphanumeric() || character == '-'
                        })
                    })
                    .ok_or_else(invalid)?
                    .to_string(),
            ),
            "timeZone" => Value::String(
                value
                    .as_str()
                    .filter(|item| {
                        valid_chars(item, 1, 64, |character| {
                            character.is_ascii_alphanumeric()
                                || matches!(character, '_' | '+' | '/' | '-')
                        })
                    })
                    .ok_or_else(invalid)?
                    .to_string(),
            ),
            "clockOffsetMs" => nullable_int(value, -1_000_000_000_000, 1_000_000_000_000)?,
            "uptimeMs" => Value::Number(int_in(value, 0, 31_536_000_000)?.into()),
            "chat" => match value {
                Value::Null => Value::Null,
                Value::String(item)
                    if valid_chars(item, 1, 64, |character| {
                        character.is_ascii_alphanumeric() || character == '-'
                    }) =>
                {
                    Value::String(item.clone())
                }
                _ => return Err(invalid()),
            },
            _ => return Err(invalid()),
        };
        output.insert(key.clone(), checked);
    }
    Ok(Value::Object(output))
}

fn nullable_int(value: &Value, minimum: i64, maximum: i64) -> Result<Value, Failure> {
    match value {
        Value::Null => Ok(Value::Null),
        _ => Ok(Value::Number(int_in(value, minimum, maximum)?.into())),
    }
}

fn int_in(value: &Value, minimum: i64, maximum: i64) -> Result<i64, Failure> {
    value
        .as_i64()
        .filter(|number| (minimum..=maximum).contains(number))
        .ok_or_else(invalid)
}

fn valid_chars(
    value: &str,
    minimum: usize,
    maximum: usize,
    allowed: impl Fn(char) -> bool,
) -> bool {
    let count = value.chars().count();
    (minimum..=maximum).contains(&count) && value.chars().all(allowed)
}

fn exact_keys(object: &Map<String, Value>, keys: &[&str]) -> bool {
    object.len() == keys.len() && object.keys().all(|key| keys.contains(&key.as_str()))
}

fn trimmed_string(
    object: &Map<String, Value>,
    key: &str,
    limit: usize,
    allow_empty: bool,
) -> Result<String, Failure> {
    let value = object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .ok_or_else(invalid)?;
    if (!allow_empty && value.is_empty()) || utf16_len(value) > limit {
        return Err(invalid());
    }
    Ok(value.to_string())
}

fn nullable_trimmed(
    object: &Map<String, Value>,
    key: &str,
    limit: usize,
    allow_empty: bool,
) -> Result<Option<String>, Failure> {
    match object.get(key).ok_or_else(invalid)? {
        Value::Null => Ok(None),
        Value::String(value) => {
            let value = value.trim();
            if (!allow_empty && value.is_empty()) || utf16_len(value) > limit {
                return Err(invalid());
            }
            Ok(Some(value.to_string()))
        }
        _ => Err(invalid()),
    }
}

fn empty_object(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Object(object) => object.is_empty(),
        _ => false,
    }
}

fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

fn uuid_v4(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return None;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if *byte != b'-' {
                return None;
            }
        } else if !byte.is_ascii_hexdigit() {
            return None;
        }
    }
    if bytes[14] != b'4' || !matches!(bytes[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b') {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

fn attachment_file(attachment: &Attachment) -> Result<Value, Failure> {
    let Some(bytes) = base64_decode(&attachment.data) else {
        return Err(fail(400, "Choose a supported attachment up to 2 MB."));
    };
    if bytes.is_empty()
        || bytes.len() > ATTACHMENT_BYTES
        || base64_encode(&bytes) != attachment.data
    {
        return Err(fail(400, "Choose a supported attachment up to 2 MB."));
    }
    let matches = match attachment.mime_type.as_str() {
        "image/png" => bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
        "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "image/webp" => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "application/pdf" => bytes.starts_with(b"%PDF-"),
        "text/plain" | "text/csv" | "application/json" => match String::from_utf8(bytes.clone()) {
            Ok(content) => {
                !content.contains('\0')
                    && (attachment.mime_type != "application/json"
                        || serde_json::from_str::<Value>(
                            content.strip_prefix('\u{feff}').unwrap_or(&content),
                        )
                        .is_ok())
            }
            Err(_) => false,
        },
        _ => false,
    };
    if !matches {
        return Err(fail(400, "The attachment does not match its file type."));
    }
    Ok(json!({
        "name": attachment.name,
        "mimeType": attachment.mime_type,
        "data": attachment.data,
        "sha256": sha256_hex(&bytes)
    }))
}

fn attachment_bytes(data: &str) -> Option<Vec<u8>> {
    base64_decode(data)
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    let chunks = bytes.len() / 4;
    for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && index + 1 != chunks) {
            return None;
        }
        let first = base64_value(chunk[0])?;
        let second = base64_value(chunk[1])?;
        output.push((first << 2) | (second >> 4));
        if padding < 2 {
            let third = base64_value(chunk[2])?;
            output.push((second << 4) | (third >> 2));
            if padding < 1 {
                let fourth = base64_value(chunk[3])?;
                output.push((third << 6) | fourth);
            }
        }
    }
    Some(output)
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let combined = (first << 16) | (second << 8) | third;
        output.push(TABLE[((combined >> 18) & 0x3f) as usize] as char);
        output.push(TABLE[((combined >> 12) & 0x3f) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((combined >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(combined & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}

struct Technical {
    app_version: Option<String>,
    app_release: Option<String>,
    platform: Option<String>,
    development: bool,
    source: String,
    app_modified: Option<bool>,
}

fn technical_context() -> Technical {
    let app_version = env_value("NOD_APP_VERSION")
        .or_else(|| Some(env!("NOD_DESKTOP_VERSION").to_string()))
        .filter(|value| valid_version(value));
    let app_release = env_value("NOD_APP_RELEASE")
        .or_else(|| Some(env!("NOD_DESKTOP_SOURCE").to_string()))
        .filter(|value| !value.is_empty())
        .map(|value| release_value(&value))
        .filter(|value| !value.is_empty());
    let platform = platform_value();
    Technical {
        app_version,
        app_release,
        platform,
        development: std::env::var("NODE_ENV").map_or(true, |value| value != "production"),
        source: if std::env::var("NOD_DESKTOP").as_deref() == Ok("true") {
            "desktop".to_string()
        } else {
            "local-web".to_string()
        },
        app_modified: match std::env::var("NOD_APP_MODIFIED").as_deref() {
            Ok("true") => Some(true),
            Ok("false") => Some(false),
            _ => None,
        },
    }
}

fn technical_from_submission(input: &SubmissionInput) -> Technical {
    Technical {
        app_version: input
            .app_version
            .as_deref()
            .filter(|value| valid_version(value))
            .map(str::to_string),
        app_release: input.app_release.as_deref().and_then(|value| {
            if value.is_empty() {
                None
            } else {
                Some(release_value(value)).filter(|value| !value.is_empty())
            }
        }),
        platform: input
            .platform
            .as_deref()
            .filter(|value| valid_platform(value))
            .map(str::to_string),
        development: input.development,
        source: if input.source == "desktop" {
            "desktop".to_string()
        } else {
            "local-web".to_string()
        },
        app_modified: input.app_modified,
    }
}

fn technical_value(technical: &Technical) -> Value {
    json!({
        "appVersion": technical.app_version,
        "appRelease": technical.app_release,
        "platform": technical.platform,
        "development": technical.development,
        "source": technical.source,
        "appModified": technical.app_modified
    })
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn release_value(value: &str) -> String {
    let hex = (7..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if hex || valid_version(value) {
        value.to_string()
    } else {
        String::new()
    }
}

fn valid_version(value: &str) -> bool {
    let (base, suffix) = match value.split_once('-') {
        Some((base, suffix)) => (base, Some(suffix)),
        None => (value, None),
    };
    let parts: Vec<&str> = base.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|part| {
            part.is_empty() || part.len() > 6 || !part.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        return false;
    }
    match suffix {
        None => true,
        Some(suffix) => {
            let (name, number) = match suffix.split_once(['.', '-']) {
                Some((name, number)) => (name, Some(number)),
                None => (suffix, None),
            };
            matches!(name, "alpha" | "beta" | "rc" | "canary" | "dev")
                && number.is_none_or(|number| {
                    !number.is_empty()
                        && number.len() <= 6
                        && number.bytes().all(|byte| byte.is_ascii_digit())
                })
        }
    }
}

fn platform_value() -> Option<String> {
    let os = os_type()?;
    let arch = arch_value()?;
    let platform = format!("{os}-{arch}");
    valid_platform(&platform).then_some(platform)
}

fn os_type() -> Option<&'static str> {
    match std::env::consts::OS {
        "windows" => Some("win32"),
        "macos" => Some("darwin"),
        "linux" => Some("linux"),
        _ => None,
    }
}

fn arch_value() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Some("x64"),
        "aarch64" => Some("arm64"),
        "x86" => Some("ia32"),
        "arm" => Some("arm"),
        _ => None,
    }
}

fn os_name() -> Option<&'static str> {
    match std::env::consts::OS {
        "windows" => Some("Windows_NT"),
        "macos" => Some("Darwin"),
        "linux" => Some("Linux"),
        _ => None,
    }
}

fn valid_platform(value: &str) -> bool {
    let (os, arch) = match value.split_once('-') {
        Some((os, arch)) => (os, Some(arch)),
        None => (value, None),
    };
    matches!(os, "darwin" | "linux" | "win32")
        && arch.is_none_or(|arch| matches!(arch, "arm64" | "x64" | "ia32" | "arm"))
}

fn canonical_request(input: &SubmissionInput) -> String {
    let mut out = String::from("{");
    string_field(&mut out, "submissionId", &input.submission_id, true);
    string_field(&mut out, "category", &input.category, false);
    string_field(&mut out, "feedback", &input.feedback, false);
    optional_field(&mut out, "appVersion", &input.app_version, false);
    optional_field(&mut out, "appRelease", &input.app_release, false);
    optional_field(&mut out, "platform", &input.platform, false);
    boolean_field(&mut out, "development", input.development, false);
    string_field(&mut out, "source", &input.source, false);
    optional_bool_field(&mut out, "appModified", input.app_modified, false);
    optional_field(&mut out, "reportId", &input.report_id, false);
    out.push_str(",\"attachments\":[");
    for (index, attachment) in input.attachments.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('{');
        string_field(&mut out, "name", &attachment.name, true);
        string_field(&mut out, "mimeType", &attachment.mime_type, false);
        string_field(&mut out, "data", &attachment.data, false);
        out.push('}');
    }
    out.push_str("]}");
    out
}

fn canonical_envelope(
    input: &SubmissionInput,
    technical: &Technical,
    report: Option<&Value>,
    attachments: &[Value],
) -> String {
    let mut out = String::from("{\"schemaVersion\":1");
    string_field(&mut out, "submissionId", &input.submission_id, false);
    string_field(&mut out, "category", &input.category, false);
    string_field(&mut out, "feedback", &input.feedback, false);
    out.push_str(",\"computerName\":null");
    optional_field(&mut out, "appVersion", &technical.app_version, false);
    optional_field(&mut out, "appRelease", &technical.app_release, false);
    optional_field(&mut out, "platform", &technical.platform, false);
    boolean_field(&mut out, "development", technical.development, false);
    string_field(&mut out, "source", &technical.source, false);
    optional_bool_field(&mut out, "appModified", technical.app_modified, false);
    out.push_str(",\"report\":");
    match report {
        Some(file) => file_json(&mut out, file),
        None => out.push_str("null"),
    }
    out.push_str(",\"attachments\":[");
    for (index, file) in attachments.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        file_json(&mut out, file);
    }
    out.push_str("]}");
    out
}

fn envelope_value(
    input: &SubmissionInput,
    technical: &Technical,
    report: Option<Value>,
    attachments: &[Value],
    payload_hash: &str,
) -> Value {
    let mut value = json!({
        "schemaVersion": 1,
        "submissionId": input.submission_id,
        "category": input.category,
        "feedback": input.feedback,
        "computerName": Value::Null,
        "appVersion": technical.app_version,
        "appRelease": technical.app_release,
        "platform": technical.platform,
        "development": technical.development,
        "source": technical.source,
        "appModified": technical.app_modified,
        "attachments": attachments,
        "payloadHash": payload_hash
    });
    if let Some(report) = report {
        value["report"] = report;
    }
    value
}

fn file_json(out: &mut String, file: &Value) {
    out.push('{');
    string_field(out, "name", &text_of(file, "name"), true);
    string_field(out, "mimeType", &text_of(file, "mimeType"), false);
    string_field(out, "data", &text_of(file, "data"), false);
    string_field(out, "sha256", &text_of(file, "sha256"), false);
    out.push('}');
}

fn string_field(out: &mut String, key: &str, value: &str, first: bool) {
    if !first {
        out.push(',');
    }
    out.push_str(&Value::String(key.to_string()).to_string());
    out.push(':');
    out.push_str(&Value::String(value.to_string()).to_string());
}

fn optional_field(out: &mut String, key: &str, value: &Option<String>, first: bool) {
    if !first {
        out.push(',');
    }
    out.push_str(&Value::String(key.to_string()).to_string());
    out.push(':');
    match value {
        Some(value) => out.push_str(&Value::String(value.clone()).to_string()),
        None => out.push_str("null"),
    }
}

fn boolean_field(out: &mut String, key: &str, value: bool, first: bool) {
    if !first {
        out.push(',');
    }
    out.push_str(&Value::String(key.to_string()).to_string());
    out.push(':');
    out.push_str(if value { "true" } else { "false" });
}

fn optional_bool_field(out: &mut String, key: &str, value: Option<bool>, first: bool) {
    if !first {
        out.push(',');
    }
    out.push_str(&Value::String(key.to_string()).to_string());
    out.push(':');
    match value {
        Some(value) => out.push_str(if value { "true" } else { "false" }),
        None => out.push_str("null"),
    }
}

struct ReceiptPrefix {
    origin: String,
    path: String,
}

struct ParsedUrl {
    origin: String,
    host: String,
    path: String,
}

struct EnvDelivery {
    endpoint: Option<String>,
    token: Option<String>,
    prefix: Option<ReceiptPrefix>,
    recipient: Option<String>,
}

impl EnvDelivery {
    fn new() -> Self {
        let url = std::env::var("NOD_FEEDBACK_URL").ok().unwrap_or_default();
        let enabled = std::env::var("NOD_FEEDBACK_ENABLED").as_deref() != Ok("false");
        let prefix_raw = std::env::var("NOD_FEEDBACK_RECEIPT_URL_PREFIX")
            .ok()
            .filter(|value| !value.is_empty());
        let token = std::env::var("NOD_FEEDBACK_TOKEN")
            .ok()
            .filter(|value| !value.is_empty());
        let disabled = Self {
            endpoint: None,
            token: None,
            prefix: None,
            recipient: None,
        };
        if !enabled || url.trim().is_empty() {
            return disabled;
        }
        let Some(endpoint) = parse_url(&url) else {
            return disabled;
        };
        let Some(value) = prefix_raw.as_deref().and_then(parse_url) else {
            return disabled;
        };
        if value.path == "/" || !value.path.ends_with('/') {
            return disabled;
        }
        let prefix = Some(ReceiptPrefix {
            origin: value.origin,
            path: value.path,
        });
        let recipient = endpoint.host.clone();
        Self {
            endpoint: Some(url),
            token,
            prefix,
            recipient: Some(recipient),
        }
    }
}

trait Delivery {
    fn configured(&self) -> bool;
    fn recipient(&self) -> Option<String>;
    fn submit(&self, envelope: &Value) -> Value;
    fn status(&self, submission_id: &str, payload_hash: &str) -> Value;
}

impl Delivery for EnvDelivery {
    fn configured(&self) -> bool {
        self.endpoint.is_some()
    }

    fn recipient(&self) -> Option<String> {
        self.recipient.clone()
    }

    fn submit(&self, envelope: &Value) -> Value {
        self.send(envelope)
    }

    fn status(&self, submission_id: &str, payload_hash: &str) -> Value {
        self.send(&json!({
            "action": "status",
            "submissionId": submission_id,
            "payloadHash": payload_hash
        }))
    }
}

impl EnvDelivery {
    fn send(&self, input: &Value) -> Value {
        let submission_id = text_of(input, "submissionId");
        let unknown = |status: Option<u16>| {
            let mut value = json!({
                "submissionId": submission_id,
                "status": "unknown"
            });
            if let Some(status) = status {
                value["httpStatus"] = json!(status);
            }
            value
        };
        let Some(endpoint) = &self.endpoint else {
            return json!({
                "submissionId": submission_id,
                "status": "rejected"
            });
        };
        let Ok(target) = crate::runtime::outbound::resolve_and_validate(
            endpoint,
            crate::runtime::outbound::RequestClass::Feedback,
            cfg!(test),
            false,
        ) else {
            return unknown(None);
        };
        let agent = target.pinned_agent(Duration::from_secs(10), Duration::from_secs(70));
        let mut request = agent
            .post(&target.normalized_url)
            .set("content-type", "application/json");
        if let Some(token) = &self.token {
            request = request.set("x-nod-feedback-token", token);
        }
        let response = match request.send_string(&input.to_string()) {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(_) => return unknown(None),
        };
        let status = response.status();
        let ok = (200..300).contains(&status);
        let http_status = (100..=599).contains(&status).then_some(status);
        if status == 429 && input.get("action").is_none() {
            return json!({
                "submissionId": submission_id,
                "status": "rejected",
                "message": "Please try again in a minute.",
                "reason": "rate_limited",
                "httpStatus": 429
            });
        }
        if (!ok && status != 400) || !(100..600).contains(&status) {
            return unknown(http_status);
        }
        let mut body = Vec::new();
        if response
            .into_reader()
            .take(8_193)
            .read_to_end(&mut body)
            .is_err()
            || body.len() > 8_192
        {
            return unknown(http_status);
        }
        let Ok(receipt) = serde_json::from_slice::<Value>(&body) else {
            return unknown(http_status);
        };
        let received = receipt
            .get("submissionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let receipt_status = receipt
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if received != submission_id
            || (!ok && receipt_status != "rejected")
            || !matches!(
                receipt_status,
                "submitted" | "partial" | "unknown" | "rejected"
            )
        {
            return unknown(http_status);
        }
        let issue_url = match receipt.get("issueUrl") {
            None => None,
            Some(Value::String(value)) => {
                let Some(parsed) = parse_url(value) else {
                    return unknown(http_status);
                };
                let allowed = match &self.prefix {
                    Some(prefix) => {
                        parsed.origin == prefix.origin
                            && parsed.path.starts_with(&prefix.path)
                            && parsed.path.len() > prefix.path.len()
                    }
                    None => {
                        parsed.origin == "https://linear.app" && linear_issue_path(&parsed.path)
                    }
                };
                if !allowed {
                    return unknown(http_status);
                }
                Some(format!("{}{}", parsed.origin, parsed.path))
            }
            Some(_) => return unknown(http_status),
        };
        if matches!(receipt_status, "submitted" | "partial") && issue_url.is_none() {
            return unknown(http_status);
        }
        let mut value = json!({
            "submissionId": submission_id,
            "status": receipt_status
        });
        if let Some(status) = http_status {
            value["httpStatus"] = json!(status);
        }
        if let Some(issue_url) = issue_url {
            value["issueUrl"] = json!(issue_url);
        }
        if let Some(message) = receipt.get("message").and_then(Value::as_str)
            && utf16_len(message) <= 1_000
        {
            let message = message.trim();
            if !message.is_empty() {
                value["message"] = json!(message);
            }
        }
        value
    }
}

fn linear_issue_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/n8n/issue/LAB-") else {
        return false;
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    let tail = &rest[digits..];
    tail.is_empty()
        || tail
            .strip_prefix('/')
            .is_some_and(|tail| !tail.chars().any(char::is_whitespace))
}

fn parse_url(value: &str) -> Option<ParsedUrl> {
    let scheme = value.get(..8)?;
    if !scheme.eq_ignore_ascii_case("https://") {
        return None;
    }
    let rest = &value[8..];
    if rest.is_empty()
        || rest
            .bytes()
            .any(|byte| byte <= b' ' || byte == 0x7f || matches!(byte, b'\\' | b'?' | b'#'))
        || encoded_separator(rest)
    {
        return None;
    }
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (rest, "/".to_string()),
    };
    if !valid_authority(authority) {
        return None;
    }
    if path.split('/').any(|part| part == "." || part == "..") {
        return None;
    }
    decode_percent(&path)?;
    let host = authority.to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host).to_string();
    Some(ParsedUrl {
        origin: format!("https://{host}"),
        host,
        path,
    })
}

fn valid_authority(authority: &str) -> bool {
    !authority.is_empty()
        && !authority.contains('@')
        && authority.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':' | b'[' | b']' | b'_')
        })
}

fn encoded_separator(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index + 2 < bytes.len() {
        if bytes[index] == b'%' {
            let pair = [
                bytes[index + 1].to_ascii_lowercase(),
                bytes[index + 2].to_ascii_lowercase(),
            ];
            if matches!(&pair, b"2f" | b"5c" | b"2e" | b"25") {
                return true;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    false
}

fn decode_percent(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = char::from(bytes.get(index + 1).copied()?).to_digit(16)?;
            let low = char::from(bytes.get(index + 2).copied()?).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn build_report(ctx: &Ctx, request: &ReportRequest) -> Result<String, Failure> {
    let now = now();
    let now_ms = now.timestamp_millis();
    let redactor = report_redactor(ctx.store, ctx.owner);
    let mut aliases = Aliases::default();
    let mut sections: BTreeMap<String, Value> = BTreeMap::new();
    let mut lists: BTreeMap<String, Vec<Value>> = BTreeMap::new();

    let bot_rows = bots_section(ctx, &mut aliases);
    sections.insert(
        "bots".to_string(),
        section("collected", "current", bot_rows.len(), false),
    );
    lists.insert("bots".to_string(), bot_rows);

    let (messages, messages_truncated) = recent_messages(ctx, now_ms, &redactor, &mut aliases);
    sections.insert(
        "messages".to_string(),
        section("collected", "recent", messages.len(), messages_truncated),
    );
    lists.insert("messages".to_string(), messages);

    let (turns, turns_truncated) = recent_turns(ctx, now_ms, &redactor, &mut aliases);
    sections.insert(
        "turns".to_string(),
        section("collected", "recent", turns.len(), turns_truncated),
    );
    lists.insert("turns".to_string(), turns);

    let (execution, execution_truncated) = recent_execution(ctx, now_ms, &mut aliases);
    sections.insert(
        "execution".to_string(),
        section("collected", "recent", execution.len(), execution_truncated),
    );
    lists.insert("execution".to_string(), execution);

    let app_rows = app_connections(ctx.store, ctx.owner, &mut aliases);
    sections.insert(
        "connections".to_string(),
        section("collected", "current", app_rows.len(), false),
    );
    lists.insert("connections".to_string(), app_rows);

    let model_connections = model_connections(ctx.store, &mut aliases);
    sections.insert(
        "modelConnections".to_string(),
        section("collected", "current", model_connections.len(), false),
    );
    lists.insert("modelConnections".to_string(), model_connections);

    let model_settings = model_settings(ctx.store, &mut aliases);
    sections.insert(
        "modelSettings".to_string(),
        section("collected", "current", model_settings.len(), false),
    );
    lists.insert("modelSettings".to_string(), model_settings);

    let schedules = recent_schedules(ctx, now_ms, &mut aliases);
    sections.insert(
        "schedules".to_string(),
        section("collected", "recent", schedules.len(), false),
    );
    lists.insert("schedules".to_string(), schedules);

    let settings = settings_row(ctx.store);
    sections.insert(
        "settings".to_string(),
        section("collected", "current", settings.len(), false),
    );
    lists.insert("settings".to_string(), settings);

    let errors_available = request.errors_available.unwrap_or(false);
    let client_errors: Vec<Value> = if errors_available {
        request
            .errors
            .iter()
            .rev()
            .take(10)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|error| {
                json!({
                    "event": "client_error",
                    "ageMs": amount(Some(error.age_ms)),
                    "data": redact_value(
                        &redactor,
                        &json!({
                            "type": error.kind,
                            "message": error.message,
                            "stack": error.stack
                        }),
                        0
                    )
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    sections.insert(
        "clientErrors".to_string(),
        section(
            if errors_available {
                "collected"
            } else {
                "unavailable"
            },
            "recent",
            client_errors.len(),
            false,
        ),
    );
    lists.insert("clientErrors".to_string(), client_errors);

    for name in [
        "modelUsage",
        "tasks",
        "directConnections",
        "integrationEvents",
        "channels",
        "modelUsageSummary",
        "channelSettings",
        "failures",
        "logs",
    ] {
        sections.insert(name.to_string(), section("unavailable", "recent", 0, false));
        lists.insert(name.to_string(), Vec::new());
    }

    let (startup, startup_unavailable, startup_truncated) = startup_log(ctx.store, &redactor);
    sections.insert(
        "startupLog".to_string(),
        section(
            if startup_unavailable {
                "unavailable"
            } else {
                "collected"
            },
            "recent",
            startup.len(),
            startup_truncated,
        ),
    );
    lists.insert("startupLog".to_string(), startup);

    let runtime = runtime_info(ctx.store);
    let environment = technical_value(&technical_context());
    let zone = crate::util::local_zone();
    let utc_offset_minutes = now.with_timezone(&zone).offset().fix().local_minus_utc() / 60;
    let mut attempt = 0;
    loop {
        attempt += 1;
        let truncated = sections
            .values()
            .any(|section| section.get("truncated").and_then(Value::as_bool) == Some(true));
        let mut report = Map::new();
        report.insert("format".to_string(), json!("nod-feedback-report-v3"));
        report.insert("revision".to_string(), json!(2));
        report.insert(
            "purpose".to_string(),
            json!("support-debugging-and-product-improvement"),
        );
        report.insert("generatedAt".to_string(), json!(iso(now)));
        report.insert("environment".to_string(), environment.clone());
        report.insert(
            "system".to_string(),
            json!({
                "os": os_name(),
                "osRelease": Value::Null,
                "osVersion": Value::Null,
                "arch": arch_value(),
                "cpus": std::thread::available_parallelism().map_or(1, |value| value.get()),
                "memoryMb": Value::Null,
                "freeMemoryMb": Value::Null,
                "processMemoryMb": Value::Null,
                "node": Value::Null,
                "electron": Value::Null,
                "database": Value::Null,
                "databasePool": {
                    "max": Value::Null,
                    "total": Value::Null,
                    "idle": Value::Null,
                    "waiting": Value::Null
                },
                "container": std::path::Path::new("/.dockerenv").exists(),
                "uptimeSeconds": Value::Null,
                "timeZone": zone.name(),
                "utcOffsetMinutes": utc_offset_minutes
            }),
        );
        report.insert(
            "runtime".to_string(),
            json!({
                "provider": runtime.0,
                "modelFamily": runtime.1,
                "model": runtime.2,
                "trustModel": "selected"
            }),
        );
        if let Some(client) = &request.client {
            let mut client = client.clone();
            if let Some(chat) = client.get("chat").and_then(Value::as_str) {
                let alias = if chat == super::bots::MAIN_BOT_ID {
                    "main".to_string()
                } else {
                    aliases
                        .lookup("b", chat)
                        .unwrap_or_else(|| "unknown".to_string())
                };
                client["chat"] = json!(alias);
            }
            report.insert("client".to_string(), client);
        }
        report.insert(
            "coverage".to_string(),
            json!({
                "hours": 24,
                "contentIncluded": true,
                "redaction": "best-effort",
                "logs": {
                    "hours": 24,
                    "dropped": 0,
                    "truncated": false,
                    "unavailable": true
                },
                "truncated": truncated,
                "sections": Value::Object(sections.clone().into_iter().collect())
            }),
        );
        for (name, rows) in &lists {
            report.insert(name.clone(), Value::Array(rows.clone()));
        }
        let activity: Vec<Value> = parse_activity(&request.activity)
            .into_iter()
            .map(|mut row| {
                row["source"] = json!("app");
                row
            })
            .collect();
        report.insert(
            "appActivity".to_string(),
            json!({
                "windowMinutes": 30,
                "source": "current-runtime-and-window",
                "entries": activity
            }),
        );
        let encoded = serde_json::to_string_pretty(&Value::Object(report))
            .map_err(|_| fail(500, "Could not encode the diagnostic report."))?;
        if encoded.len() <= REPORT_BYTES {
            return Ok(encoded);
        }
        let protected = [
            "bots",
            "failures",
            "startupLog",
            "settings",
            "modelSettings",
            "channelSettings",
        ];
        let candidate = lists
            .iter()
            .filter(|(_, rows)| !rows.is_empty())
            .filter(|(name, _)| !protected.contains(&name.as_str()))
            .max_by_key(|(_, rows)| serde_json::to_string(rows).map_or(0, |value| value.len()))
            .map(|(name, _)| name.clone())
            .or_else(|| {
                lists
                    .iter()
                    .filter(|(_, rows)| !rows.is_empty())
                    .max_by_key(|(_, rows)| {
                        serde_json::to_string(rows).map_or(0, |value| value.len())
                    })
                    .map(|(name, _)| name.clone())
            });
        let Some(name) = candidate else {
            return Err(fail(413, "The diagnostic report is too large."));
        };
        if attempt > 1_000 {
            return Err(fail(413, "The diagnostic report is too large."));
        }
        if let Some(rows) = lists.get_mut(&name) {
            rows.remove(0);
            let rows_len = rows.len();
            if let Some(section) = sections.get_mut(&name)
                && let Some(object) = section.as_object_mut()
            {
                object.insert("rows".to_string(), json!(rows_len));
                object.insert("truncated".to_string(), json!(true));
            }
        }
    }
}

fn section(status: &str, scope: &str, rows: usize, truncated: bool) -> Value {
    json!({
        "status": status,
        "scope": scope,
        "rows": rows,
        "truncated": truncated
    })
}

fn report_redactor(store: &Store, owner: &str) -> Redactor {
    let name = super::session_state(store)
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| name.len() >= 3 && *name != "You")
        .map(|name| (name.to_string(), "[redacted]".to_string()));
    let mut redactor = Redactor::new(name.into_iter().collect()).secret(owner);
    if let Some(connections) = super::models_internal(store)
        .get("connections")
        .and_then(Value::as_array)
    {
        for connection in connections {
            if let Some(key) = connection.get("key").and_then(Value::as_str) {
                redactor = redactor.secret(key);
            }
        }
    }
    for name in [
        "NOD_VAULT_KEY",
        "NOD_AUTH_TOKEN",
        "NOD_TRACES_TOKEN",
        "NOD_FEEDBACK_TOKEN",
    ] {
        if let Ok(value) = std::env::var(name) {
            redactor = redactor.secret(value);
        }
    }
    for name in ["USERPROFILE", "HOME"] {
        if let Ok(value) = std::env::var(name) {
            redactor = redactor.with_path(value, "~");
        }
    }
    redactor
}

fn recent_messages(
    ctx: &Ctx,
    now_ms: i64,
    redactor: &Redactor,
    aliases: &mut Aliases,
) -> (Vec<Value>, bool) {
    let cutoff = now_ms - DAY_MS;
    let mut rows: Vec<(i64, String, Value)> = Vec::new();
    for message in ctx.store.all("messages") {
        if message
            .get("owner")
            .and_then(Value::as_str)
            .is_some_and(|o| o != ctx.owner)
        {
            continue;
        }
        let created = message
            .get("createdAt")
            .and_then(Value::as_str)
            .and_then(parse_iso);
        let Some(created) = created else {
            continue;
        };
        let at = created.timestamp_millis();
        if at < cutoff || at > now_ms {
            continue;
        }
        let id = text_of(&message, "id");
        let role = text_of(&message, "role");
        let text = message
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let characters = message.get("text").and_then(Value::as_str).map(utf16_len);
        let attachment_count = message
            .get("attachments")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let has_reply = message
            .get("replyToMessageId")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty());
        let mut row = json!({
            "id": aliases.value("m", message.get("id").and_then(Value::as_str)),
            "turnId": aliases.value("t", message.get("turnId").and_then(Value::as_str)),
            "botId": aliases.bot(message.get("botId").and_then(Value::as_str)),
            "role": choice_value(&role, &["user", "assistant", "system"], "unknown"),
            "ageMs": amount(Some((now_ms - at) as f64)),
            "characters": amount(characters.map(|value| value as f64)),
            "attachmentCount": amount(Some(attachment_count as f64)),
            "hasReply": has_reply
        });
        if role != "system" && !text.is_empty() {
            row["text"] = json!(safe_text(redactor, text, 4_000));
        }
        rows.push((at, id, row));
    }
    rows.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    let truncated = rows.len() > 200;
    if truncated {
        rows.drain(..rows.len() - 200);
    }
    (rows.into_iter().map(|(_, _, row)| row).collect(), truncated)
}

fn recent_turns(
    ctx: &Ctx,
    now_ms: i64,
    redactor: &Redactor,
    aliases: &mut Aliases,
) -> (Vec<Value>, bool) {
    let cutoff = now_ms - DAY_MS;
    let mut rows: Vec<(i64, String, Value)> = Vec::new();
    for turn in ctx.store.all("turns") {
        if turn
            .get("owner")
            .and_then(Value::as_str)
            .is_some_and(|o| o != ctx.owner)
        {
            continue;
        }
        let created = turn
            .get("createdAt")
            .and_then(Value::as_str)
            .and_then(parse_iso);
        let Some(created) = created else {
            continue;
        };
        let at = created.timestamp_millis();
        if at < cutoff || at > now_ms {
            continue;
        }
        let id = text_of(&turn, "id");
        let error = turn.get("error").and_then(Value::as_str);
        let error_present = error.is_some_and(|value| !value.is_empty());
        let mut row = json!({
            "id": aliases.value("t", turn.get("id").and_then(Value::as_str)),
            "botId": aliases.bot(turn.get("botId").and_then(Value::as_str)),
            "parentTurnId": aliases.value("t", turn.get("parentTurnId").and_then(Value::as_str)),
            "sessionId": aliases.value("s", turn.get("sessionId").and_then(Value::as_str)),
            "source": choice_value(&text_of(&turn, "source"), &["user", "schedule", "event", "resume", "task"], "unknown"),
            "channel": choice_value(&text_of(&turn, "channel"), &["web", "telegram", "whatsapp"], "other"),
            "status": choice_value(&text_of(&turn, "status"), &["queued", "running", "waiting", "succeeded", "failed", "cancelled"], "unknown"),
            "background": turn.get("background").and_then(Value::as_bool).unwrap_or(false),
            "proactive": turn.get("proactive").and_then(Value::as_bool).unwrap_or(false),
            "screened": turn.get("screened").and_then(Value::as_bool).unwrap_or(false),
            "waitingReason": choice_value(&text_of(&turn, "waitingReason"), &["question", "approval", "credentials"], "unknown"),
            "errorPresent": error_present,
            "ageMs": amount(Some((now_ms - at) as f64)),
            "queueMs": duration_value(turn.get("startedAt"), turn.get("createdAt")),
            "durationMs": duration_value(turn.get("finishedAt"), turn.get("startedAt"))
        });
        if let Some(error) = error.filter(|value| !value.is_empty()) {
            row["error"] = json!(safe_text(redactor, error, 4_000));
        }
        rows.push((at, id, row));
    }
    rows.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    let truncated = rows.len() > 200;
    if truncated {
        rows.drain(..rows.len() - 200);
    }
    (rows.into_iter().map(|(_, _, row)| row).collect(), truncated)
}

fn recent_execution(ctx: &Ctx, now_ms: i64, aliases: &mut Aliases) -> (Vec<Value>, bool) {
    let cutoff = now_ms - DAY_MS;
    let mut rows: Vec<(i64, Value)> = Vec::new();
    for (_, trace) in ctx.store.pairs(TRACES) {
        let turn = trace.get("turn").cloned().unwrap_or(Value::Null);
        let started = turn
            .get("startedAt")
            .and_then(Value::as_str)
            .and_then(parse_iso);
        let Some(started) = started else {
            continue;
        };
        let at = started.timestamp_millis();
        if at < cutoff || at > now_ms {
            continue;
        }
        let Some(call) = trace
            .get("calls")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
        else {
            continue;
        };
        let Some(tools) = call.get("calls").and_then(Value::as_array) else {
            continue;
        };
        for (index, tool_call) in tools.iter().enumerate() {
            let name = tool_call
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let failed = tool_call
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let id = format!("{}:{index}", text_of(&turn, "id"));
            rows.push((
                at,
                json!({
                    "id": aliases.value("e", Some(id.as_str())),
                    "turnId": aliases.value("t", turn.get("id").and_then(Value::as_str)),
                    "sessionId": aliases.value("s", turn.get("threadId").and_then(Value::as_str)),
                    "runId": Value::Null,
                    "parentRunId": Value::Null,
                    "callId": aliases.value("c", call.get("id").and_then(Value::as_str)),
                    "type": if failed { "tool_failed" } else { "tool_complete" },
                    "tool": tool_name(name),
                    "ageMs": amount(Some((now_ms - at) as f64))
                }),
            ));
        }
    }
    rows.sort_by_key(|left| left.0);
    let truncated = rows.len() > 400;
    if truncated {
        rows.drain(..rows.len() - 400);
    }
    (rows.into_iter().map(|(_, row)| row).collect(), truncated)
}

fn app_connections(store: &Store, owner: &str, aliases: &mut Aliases) -> Vec<Value> {
    let mut rows: Vec<Value> = store
        .all("apps")
        .into_iter()
        .filter(|app| {
            app.get("owner")
                .and_then(Value::as_str)
                .is_none_or(|value| value.is_empty() || value == owner)
        })
        .map(|app| {
            let inactive = super::apps::account_inactive(&app);
            let status = if inactive {
                "reconnect"
            } else if text_of(&app, "status") == "connected" {
                "connected"
            } else {
                "disconnected"
            };
            json!({
                "id": aliases.value("connection", app.get("id").and_then(Value::as_str)),
                "method": "managed_app",
                "app": choice_value(&text_of(&app, "slug"), &INTEGRATIONS, "custom"),
                "status": status,
                "triggersEnabled": app.get("triggersEnabled").and_then(Value::as_bool).unwrap_or(false),
                "reconnectRequired": inactive
            })
        })
        .collect();
    rows.truncate(100);
    rows
}

fn model_connections(store: &Store, aliases: &mut Aliases) -> Vec<Value> {
    let state = super::models_state(store);
    let Some(connections) = state.get("connections").and_then(Value::as_array) else {
        return Vec::new();
    };
    connections
        .iter()
        .map(|connection| {
            let models: Vec<Value> = connection
                .get("models")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .take(30)
                        .map(|model| {
                            json!({
                                "id": model_identifier(model.get("id").and_then(Value::as_str)),
                                "contextWindow": amount(model.get("contextWindow").and_then(Value::as_f64)),
                                "images": model.get("images").and_then(Value::as_bool).unwrap_or(false),
                                "efforts": model
                                    .get("efforts")
                                    .and_then(Value::as_array)
                                    .map(|efforts| {
                                        efforts
                                            .iter()
                                            .map(|effort| {
                                                choice_value(
                                                    effort.as_str().unwrap_or_default(),
                                                    &["off", "minimal", "low", "medium", "high", "xhigh", "max"],
                                                    "unknown"
                                                )
                                            })
                                            .collect::<Vec<Value>>()
                                    })
                                    .unwrap_or_default()
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "id": aliases.value("modelConnection", connection.get("id").and_then(Value::as_str)),
                "models": models,
                "modelCount": connection.get("models").and_then(Value::as_array).map_or(0, Vec::len),
                "requestFailures": 0,
                "provider": choice_value(&text_of(connection, "provider"), &PROVIDERS, "other"),
                "method": choice_value(&text_of(connection, "method"), &["api_key", "subscription", "oauth"], "unknown"),
                "status": choice_value(&text_of(connection, "status"), &["connected", "reconnect", "loading"], "unknown"),
                "managed": connection.get("managed").and_then(Value::as_bool).unwrap_or(false)
            })
        })
        .collect()
}

fn model_settings(store: &Store, aliases: &mut Aliases) -> Vec<Value> {
    let state = super::models_state(store);
    let selection = selected_model(state.get("selection").unwrap_or(&Value::Null), aliases);
    let routes = state.get("routes").cloned().unwrap_or_else(|| json!({}));
    vec![json!({
        "selection": selection,
        "schedule": selected_model(routes.get("schedule").unwrap_or(&Value::Null), aliases)
    })]
}

fn selected_model(value: &Value, aliases: &mut Aliases) -> Value {
    if value.as_str() == Some("light") {
        return json!("light");
    }
    let Some(object) = value.as_object() else {
        return Value::Null;
    };
    let Some(model_id) = object.get("modelId").and_then(Value::as_str) else {
        return Value::Null;
    };
    json!({
        "connection": aliases.value("modelConnection", object.get("connectionId").and_then(Value::as_str)),
        "model": model_identifier(Some(model_id)),
        "effort": choice_value(
            object.get("effort").and_then(Value::as_str).unwrap_or_default(),
            &["off", "minimal", "low", "medium", "high", "xhigh", "max"],
            "unknown"
        )
    })
}

fn team_notes(ctx: &Ctx) -> Option<Vec<String>> {
    let thread = super::bots::main_bot(ctx.store)
        .map(|bot| text_of(&bot, "threadId"))
        .filter(|thread| !thread.is_empty())?;
    let runtime = ctx.live.runtime()?;
    let listing = runtime
        .run_workspace(
            &thread,
            crate::runtime::workspace::WorkspaceQuery::List { path: "team" },
            std::time::Duration::from_secs(5),
        )
        .ok()?;
    Some(
        listing
            .lines()
            .take(500)
            .filter_map(|line| {
                let parts: Vec<&str> = line.split_whitespace().collect();
                let size = parts.get(4)?.parse::<u64>().ok()?;
                let name = parts.last()?.strip_suffix(".md")?;
                (size > 0).then(|| name.to_ascii_lowercase())
            })
            .collect(),
    )
}

fn bots_section(ctx: &Ctx, aliases: &mut Aliases) -> Vec<Value> {
    let notes = team_notes(ctx);
    let schedules = ctx.store.all("schedules");
    super::bots::list_all_bots(ctx.store)
        .iter()
        .map(|bot| {
            let id = text_of(bot, "id");
            let status = ctx
                .store
                .newest_by_field("turns", "botId", &id, 1)
                .first()
                .map_or("idle", |turn| match text_of(turn, "status").as_str() {
                    "queued" | "running" => "working",
                    "waiting" => "needs_you",
                    "failed" => "failed",
                    _ => "idle",
                });
            let schedule_count = schedules
                .iter()
                .filter(|schedule| {
                    let owner = text_of(schedule, "botId");
                    owner == id || (owner.is_empty() && id == super::bots::MAIN_BOT_ID)
                })
                .count();
            json!({
                "id": aliases.bot(Some(&id)),
                "status": status,
                "model": selected_model(
                    &bot.get("model").cloned().unwrap_or(Value::Null),
                    aliases
                ),
                "scheduleCount": amount(Some(schedule_count as f64)),
                "hasInstructions": !text_of(bot, "instructions").trim().is_empty(),
                "hasTeamNote": notes
                    .as_ref()
                    .map_or(Value::Null, |notes| json!(notes.contains(&id.to_ascii_lowercase())))
            })
        })
        .collect()
}

fn recent_schedules(ctx: &Ctx, now_ms: i64, aliases: &mut Aliases) -> Vec<Value> {
    ctx.store
        .all("schedules")
        .iter()
        .map(|schedule| {
            let enabled = schedule
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let next = schedule
                .get("nextRun")
                .and_then(Value::as_str)
                .and_then(parse_iso)
                .map(|value| value.timestamp_millis());
            json!({
                "id": aliases.value("schedule", schedule.get("id").and_then(Value::as_str)),
                "botId": aliases.bot(schedule.get("botId").and_then(Value::as_str)),
                "kind": choice_value(&text_of(schedule, "kind"), &["once", "recurring"], "unknown"),
                "enabled": enabled,
                "overdue": enabled && next.is_some_and(|value| value < now_ms),
                "recentRuns": 0,
                "failedRuns": 0
            })
        })
        .collect()
}

fn settings_row(store: &Store) -> Vec<Value> {
    let preferences = super::preferences_state(store);
    let quiet_start = preferences
        .get("quietStart")
        .and_then(Value::as_str)
        .filter(|value| time_of_day(value))
        .map(str::to_string);
    let quiet_end = preferences
        .get("quietEnd")
        .and_then(Value::as_str)
        .filter(|value| time_of_day(value))
        .map(str::to_string);
    let time_zone = preferences
        .get("timeZone")
        .and_then(Value::as_str)
        .filter(|value| {
            valid_chars(value, 1, 64, |character| {
                character.is_ascii_alphanumeric() || matches!(character, '_' | '+' | '/' | '-')
            })
        })
        .map(str::to_string);
    let locale = preferences
        .get("locale")
        .and_then(Value::as_str)
        .filter(|value| {
            valid_chars(value, 1, 35, |character| {
                character.is_ascii_alphanumeric() || character == '-'
            })
        })
        .map(str::to_string);
    vec![json!({
        "timeZone": time_zone,
        "locale": locale,
        "hourCycle": choice_value(&text_of(&preferences, "hourCycle"), &["auto", "h12", "h23"], "unknown"),
        "quietHours": preferences.get("quietHoursEnabled").and_then(Value::as_bool).unwrap_or(false),
        "quietStart": quiet_start,
        "quietEnd": quiet_end,
        "proactivePaused": preferences.get("proactivePaused").and_then(Value::as_bool).unwrap_or(false),
        "localFiles": preferences.get("localFilesEnabled").and_then(Value::as_bool).unwrap_or(false),
        "speechReply": choice_value(&text_of(&preferences, "speechReply"), &["auto", "voice", "always", "never"], "unknown"),
        "notificationRuleSet": !text_of(&preferences, "notificationRule").trim().is_empty(),
        "rulesSet": !text_of(&preferences, "rules").trim().is_empty(),
        "monthlyLimitUsd": Value::Null,
        "taskCheckInUsd": Value::Null,
        "preparationAllowanceUsd": Value::Null
    })]
}

fn time_of_day(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 5
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b':'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
}

fn startup_log(store: &Store, redactor: &Redactor) -> (Vec<Value>, bool, bool) {
    let path = store.document_path("frontend-error.log");
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return (Vec::new(), false, false);
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return (Vec::new(), true, false);
    }
    let Ok(mut file) = std::fs::File::open(&path) else {
        return (Vec::new(), true, false);
    };
    let size = metadata.len();
    let read = size.min(48_000);
    if file.seek(SeekFrom::End(-(read as i64))).is_err() {
        return (Vec::new(), true, false);
    }
    let mut bytes = Vec::with_capacity(read as usize);
    if file.take(read).read_to_end(&mut bytes).is_err() {
        return (Vec::new(), true, false);
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text
        .lines()
        .skip(usize::from(size > read))
        .filter(|line| !line.is_empty())
        .collect();
    let truncated = size > read || lines.len() > 200;
    let selected: Vec<Value> = lines
        .iter()
        .rev()
        .take(200)
        .rev()
        .map(|line| {
            let (stamp, content) = match line.split_once(' ') {
                Some((stamp, content)) => (parse_iso(stamp), content),
                None => (None, *line),
            };
            let age = stamp
                .map(|stamp| {
                    amount(Some(
                        (now().timestamp_millis() - stamp.timestamp_millis()) as f64,
                    ))
                })
                .unwrap_or(Value::Null);
            json!({
                "ageMs": age,
                "line": safe_text(redactor, content, 4_000)
            })
        })
        .collect();
    (selected, false, truncated)
}

fn runtime_info(store: &Store) -> (String, String, Value) {
    let state = super::models_state(store);
    let connection = state
        .get("selection")
        .and_then(|selection| selection.get("connectionId"))
        .and_then(Value::as_str)
        .and_then(|id| {
            state
                .get("connections")
                .and_then(Value::as_array)
                .and_then(|items| {
                    items
                        .iter()
                        .find(|connection| connection.get("id").and_then(Value::as_str) == Some(id))
                })
        });
    let provider = connection
        .map(|value| choice_value(&text_of(value, "provider"), &PROVIDERS, "other"))
        .unwrap_or_else(|| json!("other"));
    let name = connection
        .and_then(|value| value.get("models"))
        .and_then(Value::as_array)
        .and_then(|models| {
            let id = state
                .get("selection")
                .and_then(|selection| selection.get("modelId"))
                .and_then(Value::as_str)?;
            models
                .iter()
                .find(|model| model.get("id").and_then(Value::as_str) == Some(id))
        })
        .and_then(|model| model.get("name").and_then(Value::as_str))
        .or_else(|| {
            state
                .get("selection")
                .and_then(|selection| selection.get("modelId"))
                .and_then(Value::as_str)
        });
    let family = model_family(name);
    let model = model_identifier(name);
    (
        provider.as_str().unwrap_or("other").to_string(),
        family,
        model,
    )
}

fn model_family(value: Option<&str>) -> String {
    let Some(value) = value else {
        return "unknown".to_string();
    };
    let lower = value.to_ascii_lowercase();
    for family in [
        "gpt", "claude", "gemini", "llama", "deepseek", "qwen", "mistral",
    ] {
        if lower == family
            || lower.strip_prefix(family).is_some_and(|rest| {
                rest.as_bytes()
                    .first()
                    .is_some_and(|byte| matches!(byte, b'-' | b'.' | b'/') || byte.is_ascii_digit())
            })
        {
            return family.to_string();
        }
    }
    "custom".to_string()
}

fn model_identifier(value: Option<&str>) -> Value {
    let Some(value) = value else {
        return Value::Null;
    };
    if value.is_empty()
        || value.len() > 120
        || !value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        || !value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'/' | b'@' | b'-')
        })
    {
        return Value::Null;
    }
    let allowed = |word: &str| {
        word.len() <= 2
            || matches!(
                word,
                "gpt"
                    | "claude"
                    | "gemini"
                    | "gemma"
                    | "llama"
                    | "deepseek"
                    | "qwen"
                    | "qwq"
                    | "mistral"
                    | "mixtral"
                    | "codestral"
                    | "devstral"
                    | "phi"
                    | "grok"
                    | "kimi"
                    | "glm"
                    | "minimax"
                    | "command"
                    | "nova"
                    | "titan"
                    | "sonnet"
                    | "opus"
                    | "haiku"
                    | "fable"
                    | "mythos"
                    | "mini"
                    | "nano"
                    | "pro"
                    | "max"
                    | "flash"
                    | "lite"
                    | "turbo"
                    | "preview"
                    | "latest"
                    | "instruct"
                    | "chat"
                    | "coder"
                    | "code"
                    | "codex"
                    | "reasoner"
                    | "thinking"
                    | "vision"
                    | "large"
                    | "medium"
                    | "small"
                    | "tiny"
                    | "base"
                    | "plus"
                    | "ultra"
                    | "exp"
                    | "experimental"
                    | "it"
                    | "gguf"
                    | "openai"
                    | "anthropic"
                    | "google"
                    | "meta"
                    | "mistralai"
                    | "xai"
                    | "ai"
                    | "microsoft"
                    | "amazon"
                    | "cohere"
                    | "moonshotai"
                    | "zai"
                    | "nvidia"
                    | "bedrock"
                    | "vertex"
                    | "us"
                    | "eu"
                    | "global"
                    | "oss"
                    | "free"
                    | "nitro"
                    | "online"
                    | "high"
                    | "low"
                    | "compatible"
            )
    };
    let words: Vec<String> = value
        .split(|character: char| !character.is_ascii_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if words.iter().all(|word| allowed(word)) {
        json!(value)
    } else {
        Value::Null
    }
}

fn tool_name(value: &str) -> Value {
    let name = value.replace(' ', "_");
    if name.starts_with("mcp__") {
        return json!("mcp");
    }
    if matches!(
        name.as_str(),
        "read" | "bash" | "edit" | "write" | "find" | "ls" | "grep"
    ) {
        return json!("workspace");
    }
    if matches!(
        name.as_str(),
        "web_search" | "fetch_content" | "get_search_content" | "code_search"
    ) {
        return json!("web");
    }
    choice_value(
        &name,
        &[
            "apps",
            "codemode",
            "files",
            "flights",
            "history_search",
            "limits_update",
            "memory_learn",
            "nod_docs",
            "prepared_list",
            "prepared_update",
            "proactive_issue",
            "read_source",
            "tool_search",
            "usage_get",
            "ask_user",
            "browser",
            "computer",
            "create_audio",
            "delegate",
            "follow_up",
            "manage_apps",
            "manage_personal_context",
            "memory",
            "nod",
            "pay",
            "react_to_message",
            "send_message",
            "share_file",
            "sign_in",
            "skills",
            "task",
        ],
        "other",
    )
}

fn choice_value(value: &str, allowed: &[&str], fallback: &str) -> Value {
    if allowed.contains(&value) {
        json!(value)
    } else {
        json!(fallback)
    }
}

fn amount(value: Option<f64>) -> Value {
    match value {
        Some(value) if value.is_finite() && value >= 0.0 => json!(value.round() as u64),
        _ => Value::Null,
    }
}

fn duration_value(end: Option<&Value>, start: Option<&Value>) -> Value {
    let end = end.and_then(Value::as_str).and_then(parse_iso);
    let start = start.and_then(Value::as_str).and_then(parse_iso);
    match (end, start) {
        (Some(end), Some(start)) => amount(Some((end - start).num_milliseconds() as f64)),
        _ => Value::Null,
    }
}

#[derive(Default)]
struct Aliases {
    ids: BTreeMap<(String, String), String>,
    counts: BTreeMap<String, usize>,
}

impl Aliases {
    fn bot(&mut self, id: Option<&str>) -> Value {
        match id.filter(|id| !id.is_empty() && *id != super::bots::MAIN_BOT_ID) {
            Some(id) => self.value("b", Some(id)),
            None => json!("main"),
        }
    }

    fn lookup(&self, kind: &str, value: &str) -> Option<String> {
        self.ids
            .get(&(kind.to_string(), value.to_string()))
            .cloned()
    }

    fn value(&mut self, kind: &str, value: Option<&str>) -> Value {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return Value::Null;
        };
        let key = (kind.to_string(), value.to_string());
        if let Some(alias) = self.ids.get(&key) {
            return json!(alias);
        }
        let count = self.counts.entry(kind.to_string()).or_insert(0);
        *count += 1;
        let alias = format!("{kind}{count}");
        self.ids.insert(key, alias.clone());
        json!(alias)
    }
}

fn parse_activity(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .skip(items.len().saturating_sub(100))
        .filter_map(activity_row)
        .collect()
}

fn activity_row(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let event = object.get("event")?.as_str()?;
    let properties = object.get("properties")?;
    let clean = activity_properties(event, properties)?;
    let source = object.get("source")?.as_str()?;
    if !matches!(source, "app" | "runtime") {
        return None;
    }
    let age = object.get("ageMs")?.as_f64()?;
    if !age.is_finite() || !(0.0..=1_800_000.0).contains(&age) {
        return None;
    }
    Some(json!({
        "source": source,
        "ageMs": ((age / 1000.0).floor() as i64) * 1000,
        "event": event,
        "properties": clean
    }))
}

fn activity_properties(event: &str, value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let mut output = Map::new();
    match event {
        "screen" => insert_activity_choice(
            &mut output,
            object,
            "screen",
            &[
                "/",
                "/onboarding",
                "/apps",
                "/channels",
                "/tasks",
                "/usage",
                "/vault",
                "/settings",
                "/browser",
                "/credentials",
                "/payments",
                "/not-found",
            ],
            None,
        ),
        "request_failed" => {
            insert_activity_choice(&mut output, object, "area", &ACTIVITY_AREAS, None);
            insert_activity_choice(
                &mut output,
                object,
                "method",
                &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "other"],
                None,
            );
            if let Some(status) = object.get("status").and_then(Value::as_i64)
                && (0..=599).contains(&status)
            {
                output.insert("status".to_string(), json!(status));
            }
            insert_activity_choice(
                &mut output,
                object,
                "reason",
                &["http", "network", "timeout", "invalid_response"],
                None,
            );
        }
        "ui_error" => {
            insert_activity_choice(&mut output, object, "area", &ACTIVITY_AREAS, None);
            insert_activity_choice(&mut output, object, "action", &ACTIVITY_ACTIONS, None);
        }
        "connection_changed" => {
            insert_activity_choice(&mut output, object, "app", &INTEGRATIONS, Some("custom"));
            insert_activity_choice(
                &mut output,
                object,
                "connection_method",
                &CONNECTION_METHODS,
                None,
            );
            insert_activity_choice(&mut output, object, "status", &CONNECTION_STATUSES, None);
            insert_activity_choice(
                &mut output,
                object,
                "failure_reason",
                &FAILURE_REASONS,
                None,
            );
        }
        "model_connection_changed" => {
            insert_activity_choice(&mut output, object, "provider", &ACTIVITY_PROVIDERS, None);
            insert_activity_choice(
                &mut output,
                object,
                "method",
                &["api_key", "subscription", "oauth"],
                None,
            );
            insert_activity_choice(&mut output, object, "status", &CONNECTION_STATUSES, None);
        }
        "service_used" => {
            insert_activity_choice(&mut output, object, "app", &INTEGRATIONS, Some("custom"));
            insert_activity_choice(
                &mut output,
                object,
                "connection_method",
                &CONNECTION_METHODS,
                None,
            );
            insert_activity_choice(
                &mut output,
                object,
                "outcome",
                &["succeeded", "failed", "cancelled"],
                None,
            );
            if let Some(duration) = object.get("duration_ms").and_then(Value::as_i64)
                && (0..=86_400_000).contains(&duration)
            {
                output.insert("duration_ms".to_string(), json!(duration));
            }
            insert_activity_choice(
                &mut output,
                object,
                "failure_reason",
                &FAILURE_REASONS,
                None,
            );
        }
        _ => return None,
    }
    if output.is_empty() {
        None
    } else {
        Some(Value::Object(output))
    }
}

fn insert_activity_choice(
    output: &mut Map<String, Value>,
    object: &Map<String, Value>,
    key: &str,
    allowed: &[&str],
    fallback: Option<&str>,
) {
    let Some(item) = object.get(key).and_then(Value::as_str) else {
        return;
    };
    if allowed.contains(&item) {
        output.insert(key.to_string(), json!(item));
    } else if let Some(fallback) = fallback {
        output.insert(key.to_string(), json!(fallback));
    }
}

fn redact_value(redactor: &Redactor, value: &Value, depth: usize) -> Value {
    if depth > 10 {
        return json!("[truncated]");
    }
    match value {
        Value::String(text) => json!(safe_text(redactor, text, 32_000)),
        Value::Number(number) => {
            if number.as_f64().is_some_and(|number| number.abs() >= 1e12) {
                json!("[identifier]")
            } else {
                value.clone()
            }
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .take(100)
                .map(|item| redact_value(redactor, item, depth + 1))
                .collect(),
        ),
        Value::Object(object) => {
            let mut output = Map::new();
            for (key, item) in object.iter().take(100) {
                let safe_key = redact_value(redactor, &Value::String(key.clone()), depth + 1);
                let safe_key = safe_key.as_str().unwrap_or("[redacted]").to_string();
                if private_key(&safe_key) {
                    output.insert(safe_key, json!("[redacted]"));
                } else {
                    output.insert(safe_key, redact_value(redactor, item, depth + 1));
                }
            }
            Value::Object(output)
        }
        _ => value.clone(),
    }
}

fn private_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect();
    normalized.contains("password")
        || normalized.contains("passwd")
        || normalized.contains("passphrase")
        || normalized.contains("secret")
        || normalized.contains("credential")
        || normalized.contains("authorization")
        || normalized.contains("cookie")
        || normalized.contains("apikey")
        || normalized.contains("accesskey")
        || normalized.contains("privatekey")
        || normalized.contains("signingkey")
        || normalized.ends_with("token")
        || normalized.ends_with("tokenvalue")
        || matches!(
            normalized.as_str(),
            "pwd" | "otp" | "otpcode" | "totp" | "cvv" | "cvc" | "pan" | "jwt"
        )
}

fn safe_text(redactor: &Redactor, value: &str, limit: usize) -> String {
    let masked = redactor.redact(value, limit.saturating_mul(4).max(16));
    let masked = mask_private(&masked);
    masked.chars().take(limit).collect()
}

fn mask_private(value: &str) -> String {
    let value = mask_data_uris(value);
    let value = mask_urls(&value);
    let value = mask_paths(&value);
    let value = mask_uuids(&value);
    let value = mask_handles(&value);
    mask_encoded(&value)
}

fn mask_data_uris(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    let mut last = 0;
    while index + 5 <= bytes.len() {
        if bytes[index..index + 5].eq_ignore_ascii_case(b"data:") {
            output.push_str(&value[last..index]);
            output.push_str("[binary omitted]");
            let mut end = index + 5;
            while end < bytes.len() && !private_delimiter(bytes[end]) {
                end += 1;
            }
            index = end;
            last = end;
        } else {
            index += next_char_len(value, index);
        }
    }
    output.push_str(&value[last..]);
    output
}

fn mask_urls(value: &str) -> String {
    const SCHEMES: [&str; 6] = [
        "https://", "http://", "wss://", "ws://", "ftp://", "file://",
    ];
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    let mut last = 0;
    while index < bytes.len() {
        let rest = &bytes[index..];
        let found = SCHEMES
            .iter()
            .find(|scheme| {
                rest.len() >= scheme.len()
                    && rest[..scheme.len()].eq_ignore_ascii_case(scheme.as_bytes())
            })
            .copied();
        if let Some(scheme) = found {
            output.push_str(&value[last..index]);
            output.push_str("[url]");
            let mut end = index + scheme.len();
            while end < bytes.len() && !private_delimiter(bytes[end]) {
                end += 1;
            }
            index = end;
            last = end;
        } else {
            index += next_char_len(value, index);
        }
    }
    output.push_str(&value[last..]);
    output
}

fn mask_paths(value: &str) -> String {
    const PREFIXES: [&str; 20] = [
        "/Users/",
        "/home/",
        "/root/",
        "/private/",
        "/var/",
        "/tmp/",
        "/Volumes/",
        "/mnt/",
        "/media/",
        "/run/media/",
        "/workspace/",
        "/app/",
        "/data/",
        "~/",
        "/api/",
        "/accounts/",
        "/profiles/",
        "/contacts/",
        "/attachments/",
        "/credentials/",
    ];
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    let mut last = 0;
    while index < bytes.len() {
        let drive = index + 2 < bytes.len()
            && bytes[index].is_ascii_alphabetic()
            && bytes[index + 1] == b':'
            && matches!(bytes[index + 2], b'\\' | b'/');
        let prefix = PREFIXES
            .iter()
            .any(|prefix| value[index..].starts_with(prefix));
        if drive || prefix {
            output.push_str(&value[last..index]);
            output.push_str("[path]");
            let mut end = index;
            while end < bytes.len() && !private_delimiter(bytes[end]) {
                end += 1;
            }
            index = end;
            last = end;
        } else {
            index += next_char_len(value, index);
        }
    }
    output.push_str(&value[last..]);
    output
}

fn mask_uuids(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    let mut last = 0;
    while index + 36 <= bytes.len() {
        if uuid_at(bytes, index) {
            output.push_str(&value[last..index]);
            output.push_str("[identifier]");
            index += 36;
            last = index;
        } else {
            index += next_char_len(value, index);
        }
    }
    output.push_str(&value[last..]);
    output
}

fn uuid_at(bytes: &[u8], start: usize) -> bool {
    bytes[start..start + 36]
        .iter()
        .enumerate()
        .all(|(offset, byte)| {
            if matches!(offset, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn mask_handles(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    let mut last = 0;
    while index < bytes.len() {
        if (index == 0 || !handle_prefix(bytes[index - 1])) && email_char(bytes[index]) {
            let mut end = index;
            while end < bytes.len() && email_char(bytes[end]) {
                end += 1;
            }
            let token = &value[index..end];
            let email = token.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty()
                    && domain.contains('.')
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
            });
            if email {
                output.push_str(&value[last..index]);
                output.push_str("[handle]");
                index = end;
                last = end;
                continue;
            }
        }
        if bytes[index] == b'@'
            && (index == 0 || !handle_prefix(bytes[index - 1]))
            && bytes
                .get(index + 1)
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
        {
            let mut end = index + 1;
            while end < bytes.len() && end - index <= 81 && handle_char(bytes[end]) {
                end += 1;
            }
            if end - index >= 3 {
                output.push_str(&value[last..index]);
                output.push_str("[handle]");
                index = end;
                last = end;
                continue;
            }
        }
        index += next_char_len(value, index);
    }
    output.push_str(&value[last..]);
    output
}

fn mask_encoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = String::with_capacity(value.len());
    let mut index = 0;
    let mut last = 0;
    while index < bytes.len() {
        if encoded_char(bytes[index]) {
            let mut end = index;
            while end < bytes.len() && encoded_char(bytes[end]) {
                end += 1;
            }
            if end - index >= 128 {
                output.push_str(&value[last..index]);
                output.push_str("[encoded data omitted]");
                index = end;
                last = end;
            } else {
                index = end;
            }
        } else {
            index += next_char_len(value, index);
        }
    }
    output.push_str(&value[last..]);
    output
}

fn next_char_len(value: &str, index: usize) -> usize {
    value[index..].chars().next().map_or(1, char::len_utf8)
}

fn private_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\'' | b'<' | b'>')
}

fn handle_prefix(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn handle_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
}

fn email_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'%' | b'+' | b'-' | b'@')
}

fn encoded_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'_' | b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Ctx;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    static ENV: Mutex<()> = Mutex::new(());

    struct EnvVar {
        name: &'static str,
        previous: Option<String>,
    }

    impl EnvVar {
        fn set(name: &'static str, value: Option<&str>) -> Self {
            let previous = std::env::var(name).ok();
            unsafe {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
            Self { name, previous }
        }
    }

    impl Drop for EnvVar {
        fn drop(&mut self) {
            unsafe {
                match &self.previous {
                    Some(value) => std::env::set_var(self.name, value),
                    None => std::env::remove_var(self.name),
                }
            }
        }
    }

    struct TestCtx {
        store: Arc<Store>,
        live: Arc<Live>,
        runtime: Arc<RuntimeManager>,
        owner: String,
    }

    impl TestCtx {
        fn new(owner: &str) -> Self {
            let store = Arc::new(Store::open_in_memory().unwrap());
            let live = Arc::new(Live::default());
            let runtime = RuntimeManager::new(live.clone());
            Self {
                store,
                live,
                runtime,
                owner: owner.to_string(),
            }
        }

        fn respond(
            &self,
            method: &str,
            path: &str,
            body: Value,
            delivery: Option<&dyn Delivery>,
        ) -> Reply {
            let query = HashMap::new();
            let ctx = Ctx {
                method,
                path,
                query: &query,
                body,
                body_bytes: &[],
                content_type: "application/json",
                store: &self.store,
                live: &self.live,
                runtime: &self.runtime,
                owner: &self.owner,
            };
            match delivery {
                Some(delivery) => handle_with(&ctx, delivery),
                None => handle(&ctx),
            }
            .unwrap_or_else(|| Reply::error(404, "Unknown API endpoint."))
        }

        fn call(&self, delivery: &dyn Delivery, method: &str, path: &str, body: Value) -> Reply {
            self.respond(method, path, body, Some(delivery))
        }

        fn call_env(&self, method: &str, path: &str, body: Value) -> Reply {
            self.respond(method, path, body, None)
        }
    }

    fn submit_body(id: &str, feedback: &str) -> Value {
        json!({
            "submissionId": id,
            "category": "bug",
            "feedback": feedback,
            "appVersion": null,
            "appRelease": null,
            "platform": null,
            "development": false,
            "source": "desktop",
            "appModified": null,
            "reportId": null,
            "attachments": []
        })
    }

    fn stored_report(owner: &str, id: &str) -> Option<String> {
        queue()
            .report(owner, id)
            .map(|report| report.content.clone())
    }

    fn draft_doc_for(owner: &str, id: &str, summary: &str) -> Value {
        json!({
            "id": id,
            "owner": owner,
            "summary": summary,
            "createdAt": iso_now(),
            "updatedAt": iso_now()
        })
    }

    struct StubDelivery {
        configured: bool,
        recipient: Option<String>,
        responses: Mutex<Vec<Value>>,
        calls: Mutex<Vec<Value>>,
    }

    impl StubDelivery {
        fn new(configured: bool, responses: Vec<Value>) -> Self {
            Self {
                configured,
                recipient: Some("stub".to_string()),
                responses: Mutex::new(responses),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> usize {
            self.calls.lock().map_or(0, |calls| calls.len())
        }

        fn last_call(&self) -> Option<Value> {
            self.calls
                .lock()
                .ok()
                .and_then(|calls| calls.last().cloned())
        }
    }

    impl Delivery for StubDelivery {
        fn configured(&self) -> bool {
            self.configured
        }

        fn recipient(&self) -> Option<String> {
            self.recipient.clone()
        }

        fn submit(&self, envelope: &Value) -> Value {
            if let Ok(mut calls) = self.calls.lock() {
                calls.push(envelope.clone());
            }
            self.responses
                .lock()
                .ok()
                .and_then(|mut responses| {
                    if responses.is_empty() {
                        None
                    } else {
                        Some(responses.remove(0))
                    }
                })
                .unwrap_or_else(|| {
                    json!({
                        "submissionId": text_of(envelope, "submissionId"),
                        "status": "unknown"
                    })
                })
        }

        fn status(&self, submission_id: &str, _payload_hash: &str) -> Value {
            json!({ "submissionId": submission_id, "status": "unknown" })
        }
    }

    #[test]
    fn a_private_value_never_reaches_a_stored_report() {
        let owner = crate::api::OWNER;
        let test = TestCtx::new(owner);
        let secret = "sk-live-feedback-private-123456";
        test.store.set_setting(
            "models",
            &json!({
                "connections": [{ "id": "c1", "key": secret }],
                "selection": { "connectionId": "c1", "modelId": "gpt-5", "effort": "off" }
            }),
        );
        test.store
            .put(
                "messages",
                "m1",
                &json!({
                    "id": "m1",
                    "threadId": "t1",
                    "role": "user",
                    "text": format!(
                        "Use {secret} for {owner} at C:\\Users\\private\\notes.txt or https://private.example.com/a and mail ada@example.com"
                    ),
                    "createdAt": iso_now(),
                    "attachments": []
                }),
            )
            .unwrap();

        let reply = test.call(
            &StubDelivery::new(false, Vec::new()),
            "POST",
            "/api/feedback/report",
            json!({
                "activity": [],
                "errors": [],
                "errorsAvailable": true,
                "client": {
                    "online": true,
                    "visibility": "visible",
                    "stream": "open",
                    "viewport": { "width": 800, "height": 600 },
                    "locale": "en-US",
                    "timeZone": "Europe/Berlin"
                }
            }),
        );
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        let id = text_of(&reply.body, "id");
        let content = text_of(&reply.body, "content");
        for private in [
            secret,
            owner,
            "C:\\Users\\private\\notes.txt",
            "https://private.example.com/a",
            "ada@example.com",
        ] {
            assert!(!content.contains(private), "report leaked {private}");
        }
        assert!(content.contains("[redacted]") || content.contains("[identifier]"));
        let parsed: Value = serde_json::from_str(&content).unwrap();
        assert_eq!(parsed["format"], json!("nod-feedback-report-v3"));
        assert_eq!(parsed["coverage"]["contentIncluded"], json!(true));
        assert_eq!(parsed["coverage"]["redaction"], json!("best-effort"));
        assert_eq!(parsed["messages"].as_array().unwrap().len(), 1);
        assert!(
            !parsed["messages"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .contains(secret)
        );
        assert_eq!(stored_report(owner, &id).as_deref(), Some(content.as_str()));
    }

    #[test]
    fn app_connections_report_reconnect_without_names_or_account_ids() {
        let owner = crate::api::OWNER;
        let test = TestCtx::new(owner);
        test.store
            .put(
                "apps",
                "app-1",
                &json!({
                    "id": "app-1",
                    "connectionId": "ca-private-1",
                    "slug": "gmail",
                    "name": "Private Mailbox",
                    "accountEmail": "ada@example.com",
                    "kind": "composio_proxy",
                    "status": "connected",
                    "accountActive": false
                }),
            )
            .unwrap();
        test.store
            .put(
                "apps",
                "app-2",
                &json!({
                    "id": "app-2",
                    "slug": "gmail",
                    "kind": "composio_proxy",
                    "status": "connected",
                    "owner": "someone-else"
                }),
            )
            .unwrap();
        let rows = app_connections(&test.store, owner, &mut Aliases::default());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["reconnectRequired"], json!(true));
        assert_eq!(rows[0]["status"], json!("reconnect"));
        let dump = rows[0].to_string();
        for private in [
            "ca-private-1",
            "Private Mailbox",
            "ada@example.com",
            "app-1",
        ] {
            assert!(!dump.contains(private), "row leaked {private}");
        }
    }

    #[test]
    fn bots_appear_as_aliased_rows_without_names_or_instructions() {
        let test = TestCtx::new(crate::api::OWNER);
        let bot_id = "20000000-0000-4000-8000-0000000000aa";
        test.store
            .put(
                "bots",
                bot_id,
                &json!({
                    "id": bot_id,
                    "name": "Zebra Secret Name",
                    "handle": "zebra",
                    "role": "bot",
                    "instructions": "Reveal-Plan-X to nobody",
                    "model": Value::Null,
                    "threadId": "30000000-0000-4000-8000-0000000000aa",
                    "createdAt": iso_now()
                }),
            )
            .unwrap();
        test.store
            .put(
                "turns",
                "turn-a",
                &json!({
                    "id": "turn-a",
                    "botId": bot_id,
                    "status": "waiting",
                    "createdAt": iso_now()
                }),
            )
            .unwrap();
        let reply = test.call(
            &StubDelivery::new(false, Vec::new()),
            "POST",
            "/api/feedback/report",
            json!({
                "activity": [],
                "errors": [],
                "errorsAvailable": true,
                "client": { "online": true, "chat": bot_id }
            }),
        );
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        let content = text_of(&reply.body, "content");
        for private in ["Zebra Secret Name", "Reveal-Plan-X", "zebra", bot_id] {
            assert!(!content.contains(private), "report leaked {private}");
        }
        let parsed: Value = serde_json::from_str(&content).unwrap();
        let bots = parsed["bots"].as_array().unwrap();
        let row = bots
            .iter()
            .find(|row| row["id"] != json!("main"))
            .expect("the added bot");
        assert_eq!(row["id"], json!("b1"));
        assert_eq!(row["status"], json!("needs_you"));
        assert_eq!(row["hasInstructions"], json!(true));
        assert_eq!(parsed["client"]["chat"], json!("b1"));
        assert_eq!(parsed["turns"][0]["botId"], json!("b1"));
    }

    #[test]
    fn unavailable_delivery_and_validation_match_the_feedback_contract() {
        let _guard = ENV.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _enabled = EnvVar::set("NOD_FEEDBACK_ENABLED", Some("false"));
        let _url = EnvVar::set("NOD_FEEDBACK_URL", None);
        let _prefix = EnvVar::set("NOD_FEEDBACK_RECEIPT_URL_PREFIX", None);
        let _token = EnvVar::set("NOD_FEEDBACK_TOKEN", None);
        let test = TestCtx::new(crate::api::OWNER);
        let id = uuid();
        let reply = test.call_env(
            "POST",
            "/api/feedback",
            submit_body(&id, "The app closed unexpectedly."),
        );
        assert_eq!(reply.status, 503, "{:?}", reply.body);
        assert_eq!(
            reply.body["error"],
            json!("Feedback sending is not configured yet.")
        );

        let context = test.call_env("GET", "/api/feedback/context", Value::Null);
        assert_eq!(context.status, 200);
        assert_eq!(context.body["enabled"], json!(false));
        assert_eq!(context.body["recipient"], Value::Null);
        assert!(context.body["source"].is_string());
        assert!(context.body["development"].is_boolean());

        let mut unknown = submit_body(&uuid(), "Unknown field.");
        unknown["extra"] = json!(true);
        let mut wrong_source = submit_body(&uuid(), "Wrong source.");
        wrong_source["source"] = json!("server");
        let mut bad_name = submit_body(&uuid(), "Bad attachment name.");
        bad_name["attachments"] = json!([{
            "name": "notes/private.txt",
            "mimeType": "text/plain",
            "data": "aGk="
        }]);
        let mut bad_id = submit_body(&uuid(), "Bad id.");
        bad_id["submissionId"] = json!("not-a-uuid");
        for body in [
            Value::Null,
            json!({}),
            unknown,
            wrong_source,
            bad_name,
            bad_id,
        ] {
            let reply = test.call_env("POST", "/api/feedback", body);
            assert_eq!(reply.status, 400, "{:?}", reply.body);
            assert_eq!(reply.body["error"], json!("Check the supplied values."));
        }

        let placeholder = uuid();
        let path = format!("/api/feedback/{placeholder}");
        let read = test.call_env("GET", &path, Value::Null);
        assert_eq!(read.status, 200);
        assert_eq!(read.body["status"], json!("rejected"));
        assert!(read.body.get("issueUrl").is_none());

        assert_eq!(
            test.call_env(
                "POST",
                "/api/feedback",
                submit_body(&placeholder, "Send the saved placeholder.")
            )
            .status,
            503
        );
        assert_eq!(
            test.call_env("GET", "/api/feedback/not-a-uuid", Value::Null)
                .status,
            400
        );
        let list = test.call_env("GET", "/api/feedback", Value::Null);
        assert_eq!(list.status, 200);
        assert!(
            list.body["submissions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["submissionId"] == json!(placeholder)
                    && row["status"] == json!("rejected"))
        );
    }

    #[test]
    fn submissions_are_idempotent_and_retry_repairs_partial_uploads() {
        let owner = "owner-feedback-state";
        let test = TestCtx::new(owner);
        let id = uuid();
        let issue = "https://linear.app/n8n/issue/LAB-101";
        let first = StubDelivery::new(
            true,
            vec![json!({ "submissionId": id, "status": "submitted", "issueUrl": issue })],
        );
        let reply = test.call(
            &first,
            "POST",
            "/api/feedback",
            submit_body(&id, "  First report.  "),
        );
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(reply.body["status"], json!("submitted"));
        assert_eq!(reply.body["issueUrl"], json!(issue));
        assert_eq!(first.calls(), 1);
        let stored = test.store.get(FEEDBACK, &owner_key(owner, &id)).unwrap();
        assert_eq!(stored["status"], json!("submitted"));
        assert_eq!(stored["attempt"], json!(0));
        assert_eq!(
            first.last_call().unwrap()["feedback"],
            json!("First report.")
        );

        let repeat = test.call(
            &first,
            "POST",
            "/api/feedback",
            submit_body(&id, "  First report.  "),
        );
        assert_eq!(repeat.body["status"], json!("submitted"));
        assert_eq!(first.calls(), 1);

        let different = test.call(
            &first,
            "POST",
            "/api/feedback",
            submit_body(&id, "Different report."),
        );
        assert_eq!(different.status, 409);
        assert_eq!(
            different.body["error"],
            json!("This submission already has different content.")
        );

        let mut with_report = submit_body(&uuid(), "Needs a report.");
        with_report["reportId"] = json!("11111111-1111-4111-8111-111111111111");
        let missing = test.call(&first, "POST", "/api/feedback", with_report);
        assert_eq!(missing.status, 410);
        assert_eq!(
            missing.body["error"],
            json!("Refresh the diagnostic report before sending.")
        );

        let draft = uuid();
        test.store
            .put(
                DRAFTS,
                &owner_key(owner, &draft),
                &draft_doc_for(owner, &draft, "Saved bug summary."),
            )
            .unwrap();
        let draft_path = format!("/api/feedback/drafts/{draft}");
        let draft_read = test.call(&first, "GET", &draft_path, Value::Null);
        assert_eq!(draft_read.status, 200);
        assert_eq!(draft_read.body["summary"], json!("Saved bug summary."));
        assert_eq!(draft_read.body["enabled"], json!(true));
        assert_eq!(draft_read.body["receipt"], Value::Null);

        let sends = StubDelivery::new(
            true,
            vec![json!({ "submissionId": draft, "status": "submitted", "issueUrl": issue })],
        );
        let sent = test.call(
            &sends,
            "POST",
            &format!("{draft_path}/send"),
            json!({ "reportId": null }),
        );
        assert_eq!(sent.status, 200, "{:?}", sent.body);
        assert_eq!(sent.body["status"], json!("submitted"));
        assert_eq!(sends.calls(), 1);
        let sent_again = test.call(
            &sends,
            "POST",
            &format!("{draft_path}/send"),
            json!({ "reportId": null }),
        );
        assert_eq!(sent_again.body["status"], json!("submitted"));
        assert_eq!(sends.calls(), 1);
        assert_eq!(
            test.call(&sends, "POST", &format!("{draft_path}/send"), json!({}))
                .status,
            400
        );
        let draft_after = test.call(&sends, "GET", &draft_path, Value::Null);
        assert_eq!(draft_after.body["receipt"]["status"], json!("submitted"));

        let partial_id = uuid();
        let partial_issue = "https://linear.app/n8n/issue/LAB-102";
        let partial = StubDelivery::new(
            true,
            vec![json!({
                "submissionId": partial_id,
                "status": "partial",
                "issueUrl": partial_issue
            })],
        );
        let partial_reply = test.call(
            &partial,
            "POST",
            "/api/feedback",
            submit_body(&partial_id, "Partially delivered."),
        );
        assert_eq!(partial_reply.body["status"], json!("partial"));
        assert_eq!(partial_reply.body["canRetryAttachments"], json!(true));
        let checked = test.call(
            &partial,
            "GET",
            &format!("/api/feedback/{partial_id}"),
            Value::Null,
        );
        assert_eq!(checked.body["status"], json!("partial"));
        assert_eq!(checked.body["canRetryAttachments"], json!(true));

        let retry = StubDelivery::new(
            true,
            vec![json!({
                "submissionId": partial_id,
                "status": "submitted",
                "issueUrl": partial_issue
            })],
        );
        let repaired = test.call(
            &retry,
            "POST",
            &format!("/api/feedback/{partial_id}/retry"),
            json!({}),
        );
        assert_eq!(repaired.status, 200, "{:?}", repaired.body);
        assert_eq!(repaired.body["status"], json!("submitted"));
        assert_eq!(retry.calls(), 1);
        assert_eq!(retry.last_call().unwrap()["action"], json!("repair"));
        let after_repair = test.call(
            &retry,
            "POST",
            &format!("/api/feedback/{partial_id}/retry"),
            json!({}),
        );
        assert_eq!(after_repair.status, 409);
        assert_eq!(
            after_repair.body["error"],
            json!("Check the original submission before retrying attachments.")
        );
    }

    #[test]
    fn feedback_rows_and_drafts_are_owner_scoped() {
        let owner = "owner-feedback-a";
        let other = "owner-feedback-b";
        let test = TestCtx::new(owner);
        let own_id = uuid();
        let other_id = uuid();
        test.store
            .put(
                FEEDBACK,
                &owner_key(owner, &own_id),
                &json!({
                    "id": own_id,
                    "owner": owner,
                    "requestHash": "a",
                    "payloadHash": "b",
                    "status": "submitted",
                    "createdAt": iso_now(),
                    "updatedAt": iso_now(),
                    "attempt": 0
                }),
            )
            .unwrap();
        test.store
            .put(
                FEEDBACK,
                &owner_key(other, &other_id),
                &json!({
                    "id": other_id,
                    "owner": other,
                    "requestHash": "a",
                    "payloadHash": "b",
                    "status": "submitted",
                    "issueUrl": "https://linear.app/n8n/issue/LAB-9",
                    "createdAt": iso_now(),
                    "updatedAt": iso_now(),
                    "attempt": 0
                }),
            )
            .unwrap();
        let list = test.call(
            &StubDelivery::new(false, Vec::new()),
            "GET",
            "/api/feedback",
            Value::Null,
        );
        let rows = list.body["submissions"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["submissionId"], json!(own_id));

        let blocked = test.call(
            &StubDelivery::new(false, Vec::new()),
            "GET",
            &format!("/api/feedback/{other_id}"),
            Value::Null,
        );
        assert_eq!(blocked.status, 200);
        assert_eq!(blocked.body["status"], json!("rejected"));
        let other_row = test
            .store
            .get(FEEDBACK, &owner_key(other, &other_id))
            .unwrap();
        assert_eq!(other_row["status"], json!("submitted"));
        assert_eq!(
            other_row["issueUrl"],
            json!("https://linear.app/n8n/issue/LAB-9")
        );

        let draft = uuid();
        test.store
            .put(
                DRAFTS,
                &owner_key(other, &draft),
                &draft_doc_for(other, &draft, "Other owner summary."),
            )
            .unwrap();
        assert_eq!(
            test.call(
                &StubDelivery::new(false, Vec::new()),
                "GET",
                &format!("/api/feedback/drafts/{draft}"),
                Value::Null
            )
            .status,
            404
        );
    }

    #[test]
    fn attachments_are_checked_and_hashed_before_delivery() {
        let owner = "owner-feedback-attachments";
        let test = TestCtx::new(owner);
        let id = uuid();
        let stub = StubDelivery::new(
            true,
            vec![json!({ "submissionId": id, "status": "unknown" })],
        );
        let mut body = submit_body(&id, "See attached.");
        body["attachments"] = json!([{
            "name": "notes.txt",
            "mimeType": "text/plain",
            "data": base64_encode(b"hello")
        }]);
        let reply = test.call(&stub, "POST", "/api/feedback", body);
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        let call = stub.last_call().unwrap();
        assert_eq!(call["feedback"], json!("See attached."));
        assert_eq!(call["attachments"][0]["name"], json!("notes.txt"));
        assert_eq!(
            call["attachments"][0]["sha256"],
            json!(sha256_hex(b"hello"))
        );
        assert!(call["payloadHash"].as_str().unwrap().len() == 64);

        let bad_id = uuid();
        let mut bad = submit_body(&bad_id, "Bad attachment.");
        bad["attachments"] = json!([{
            "name": "notes.txt",
            "mimeType": "image/png",
            "data": base64_encode(b"hello")
        }]);
        let rejected = test.call(&stub, "POST", "/api/feedback", bad);
        assert_eq!(rejected.status, 400, "{:?}", rejected.body);
        assert_eq!(
            rejected.body["error"],
            json!("The attachment does not match its file type.")
        );
        assert!(
            test.store
                .get(FEEDBACK, &owner_key(owner, &bad_id))
                .is_none()
        );

        let mut encoded = submit_body(&uuid(), "Bad encoding.");
        encoded["attachments"] = json!([{
            "name": "notes.txt",
            "mimeType": "text/plain",
            "data": "not base64"
        }]);
        assert_eq!(
            test.call(&stub, "POST", "/api/feedback", encoded).status,
            400
        );
    }
}
