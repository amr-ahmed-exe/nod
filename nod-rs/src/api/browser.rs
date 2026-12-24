use super::chrome_redact::sign_in_address;
use super::locale::Lang;
use super::screen_point::{CHANGED, Shot};
use super::trust::{
    Gate, TrustCheckInput, TrustGuard, browser_step_gate, browser_step_runs_unasked,
};
use super::{Ctx, Reply, bots, text};
use crate::db::Store;
use crate::llm::ToolExecResult;
use crate::runtime::browser_bridge::BridgeError;
use crate::runtime::errors::Redactor;
use crate::runtime::storage;
use crate::server::Live;
use crate::util::{parse_iso, url_encode_component};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub(super) const ACTION_TIMEOUT: Duration = Duration::from_secs(30);
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
pub(super) const READING_TIMEOUT: Duration = Duration::from_secs(10);
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(12);
const CHUNK_PUSH: usize = 8 * 1024;
pub(super) const SNAPSHOT_CHARS: usize = 40_000;
const SCRIPT_RESULT_CHARS: usize = 4_000;
const HIT_CHARS: usize = 200;
const SCREEN_BYTES: usize = 16 * 1024 * 1024;
const KEPT_SHOTS: usize = 4;
const LABELS: &str = "Label [N] in the picture is ref @eN. For something without a label, call click_at with x and y in these picture pixels.";
const NO_POSITIONS: &str = "Nod does not click positions on a sign-in or handoff page. Read it with snapshot, or give the step to the owner with handoff.";
static SHOTS: LazyLock<Mutex<HashMap<String, Shot>>> = LazyLock::new(Mutex::default);
pub const TOOL_ACTIONS: &[&str] = &[
    "open",
    "snapshot",
    "click",
    "click_at",
    "fill",
    "type",
    "press",
    "scroll",
    "select",
    "check",
    "uncheck",
    "hover",
    "drag",
    "back",
    "forward",
    "reload",
    "tab_list",
    "tab_switch",
    "wait",
    "evaluate",
    "accept_dialog",
    "dismiss_dialog",
    "screenshot",
    "handoff",
    "download",
    "upload",
];

const APPROVAL_NOTE: &str = "Approve one attempt with these exact arguments. If the page changed, Nod will not retry it. Inspect the page again afterwards.";
const HANDOFF_CLOSED: &str = "The browser opens here when Nod hands it to you.";
const FRAME_MIN_BYTES: usize = 8;
const HANDOFF_INPUT_BYTES: usize = 64 * 1024;
const HANDOFF_INPUT_COUNT: usize = 200;
const HANDOFF_TEXT_CHARS: usize = 4000;
const HANDOFF_VIEW_CHARS: usize = 120;
const ARTIFACT_NAME_CHARS: usize = 200;

struct PendingFrame {
    turn_id: String,
    browser_id: String,
    origin: Option<String>,
    created_at: Instant,
}

#[derive(Clone)]
struct SavableLogin {
    origin: String,
    username: String,
    password: String,
    created_at: Instant,
}

fn savable_logins() -> &'static Mutex<HashMap<String, SavableLogin>> {
    static LOGINS: OnceLock<Mutex<HashMap<String, SavableLogin>>> = OnceLock::new();
    LOGINS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_frames() -> &'static Mutex<HashMap<String, PendingFrame>> {
    static FRAMES: OnceLock<Mutex<HashMap<String, PendingFrame>>> = OnceLock::new();
    FRAMES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(super) fn only_keys(body: &Value, allowed: &[&str]) -> Result<(), String> {
    let Some(object) = body.as_object() else {
        return Err("Check the browser request.".to_string());
    };
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("Unknown field '{key}'."));
    }
    Ok(())
}

fn handoff_failure(error: BridgeError, fallback: &str) -> Reply {
    let redactor = Redactor::default();
    let message = error
        .known_message()
        .map(str::to_string)
        .unwrap_or_else(|| {
            if error.uncertain {
                "The browser did not finish that input. Check the page before trying again."
                    .to_string()
            } else {
                redactor.message(fallback)
            }
        });
    let mut body = json!({ "ok": false, "error": message });
    if let Some(code) = error.code {
        body["code"] = json!(code);
    }
    if let Some(detail) = error.detail {
        let detail = redactor.message(&detail);
        if !detail.is_empty() {
            body["detail"] = json!(detail);
        }
    }
    if error.uncertain {
        body["uncertain"] = json!(true);
    }
    Reply::json(409, body)
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if path == "/api/browser" {
        return Some(match method {
            "GET" => status(ctx),
            _ => Reply::json(
                405,
                json!({ "error": "Use GET /api/browser to read the current browser." }),
            ),
        });
    }
    if path == "/api/browser/screen" && method == "GET" {
        return Some(screenshot(ctx));
    }
    if path == "/api/browser/action" && method == "POST" {
        return Some(action(ctx));
    }
    if path == "/api/browser-handoff/start" && method == "POST" {
        return Some(super::browser_handoff::start(ctx));
    }
    if path == "/api/browser-handoff" && method == "POST" {
        return Some(handoff_control(ctx));
    }
    if path == "/api/browser-handoff/done" && method == "POST" {
        return Some(handoff_done(ctx));
    }
    if path == "/api/browser-handoff/cancel" && method == "POST" {
        return Some(super::browser_handoff::cancel(ctx));
    }
    if path == "/api/browser-handoff/frame-ack" && method == "POST" {
        return Some(handoff_frame_ack(ctx));
    }
    if path == "/api/browser-handoff/save-login" && method == "POST" {
        return Some(handoff_save_login(ctx));
    }
    if path == "/api/browser-handoff/navigate" && method == "POST" {
        return Some(handoff_navigate(ctx));
    }
    if path == "/api/browser-handoff/stream" && method == "GET" {
        return Some(handoff_stream(ctx));
    }
    if let Some(rest) = path.strip_prefix("/api/artifacts/")
        && method == "GET"
    {
        let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
        return match parts.as_slice() {
            [id] => Some(artifact_file(ctx, id)),
            [id, "metadata"] => Some(artifact_metadata(ctx, id)),
            _ => None,
        };
    }
    if path.starts_with("/api/browser") || path.starts_with("/api/browser-handoff") {
        return Some(Reply::json(
            405,
            json!({ "error": "That private browser route is not available." }),
        ));
    }
    None
}

fn requested_thread(ctx: &Ctx) -> Option<String> {
    let thread = ctx
        .param("threadId")
        .or_else(|| ctx.param("thread"))
        .or_else(|| {
            ctx.body
                .get("threadId")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| ctx.live.browser_thread())?;
    let thread = thread.trim();
    if thread.is_empty() {
        return None;
    }
    Some(thread.to_string())
}

fn owned_doc(doc: &Value, owner: &str) -> bool {
    doc.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|value| value.is_empty() || value == owner)
}

pub(super) fn thread_archived(store: &Store, thread: &str) -> bool {
    store
        .get("threads", thread)
        .and_then(|doc| doc.get("archivedAt").cloned())
        .is_some_and(|value| !value.is_null())
}

fn latest_browser_turn(ctx: &Ctx, browser: &str) -> Option<Value> {
    ctx.store
        .all("turns")
        .into_iter()
        .filter(|turn| owned_doc(turn, ctx.owner))
        .filter(|turn| {
            let session = text(turn, "sessionId");
            session == browser || text(turn, "threadId") == browser
        })
        .filter(|turn| !thread_archived(ctx.store, &text(turn, "threadId")))
        .max_by_key(|turn| text(turn, "createdAt"))
}

pub(super) fn chat_browser(ctx: &Ctx, thread: &str) -> Option<String> {
    chat_browser_state(ctx, thread).map(|state| value_text(&state, "browserId"))
}

fn chat_browser_state(ctx: &Ctx, thread: &str) -> Option<Value> {
    let sessions: Vec<String> = ctx
        .store
        .newest_in_thread("turns", thread, 50)
        .iter()
        .filter(|turn| owned_doc(turn, ctx.owner))
        .map(|turn| text(turn, "sessionId"))
        .collect();
    if sessions.is_empty() {
        return None;
    }
    ctx.live.browser_states().into_iter().find(|state| {
        let browser = value_text(state, "browserId");
        browser == thread || sessions.contains(&browser)
    })
}

#[allow(clippy::result_large_err)]
fn task_browser_scope(ctx: &Ctx) -> Result<Option<(String, String)>, Reply> {
    let Some(task_id) = ctx.param("task") else {
        return Ok(None);
    };
    if !is_uuid(&task_id) {
        return Err(Reply::error(400, "Invalid task identifier."));
    }
    let Some(task) = ctx.store.get("tasks", &task_id) else {
        return Err(Reply::error(404, "Task not found."));
    };
    if !owned_doc(&task, ctx.owner) {
        return Err(Reply::error(404, "Task not found."));
    }
    let thread = text(&task, "threadId");
    let turn_id = text(&task, "turnId");
    let turn = if turn_id.is_empty() {
        None
    } else {
        ctx.store.get("turns", &turn_id)
    };
    let browser = turn
        .as_ref()
        .filter(|turn| owned_doc(turn, ctx.owner))
        .filter(|turn| thread.is_empty() || text(turn, "threadId") == thread)
        .map(|turn| text(turn, "sessionId"))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| thread.clone());
    if browser.is_empty() {
        return Err(Reply::error(404, "Task not found."));
    }
    Ok(Some((thread, browser)))
}

fn credential_entry_open(store: &Store, thread: &str, browser: &str) -> bool {
    store
        .all("turns")
        .into_iter()
        .filter(|turn| text(turn, "threadId") == thread)
        .filter(|turn| text(turn, "sessionId") == browser)
        .filter(|turn| text(turn, "status") != "queued")
        .max_by_key(|turn| text(turn, "createdAt"))
        .is_some_and(|turn| {
            text(&turn, "status") == "waiting" && text(&turn, "waitingReason") == "credentials"
        })
}

fn active_handoff_browser(ctx: &Ctx, turn_id: &str) -> Option<String> {
    if !is_uuid(turn_id) {
        return None;
    }
    let turn = ctx.store.get("turns", turn_id)?;
    if !owned_doc(&turn, ctx.owner) {
        return None;
    }
    let thread = text(&turn, "threadId");
    if thread.is_empty() || thread_archived(ctx.store, &thread) {
        return None;
    }
    if text(&turn, "status") != "waiting" || text(&turn, "handoffMessageId").is_empty() {
        return None;
    }
    let record = super::browser_handoff::pending(ctx.store, ctx.owner, turn_id)?;
    let browser = text(&record, "browserId");
    (!browser.is_empty()).then_some(browser)
}

fn origin_for(
    store: &Store,
    runtime: &crate::runtime::RuntimeManager,
    browser: &str,
) -> Option<String> {
    runtime
        .browser_request(
            &bots::browser_bot(store, browser),
            browser,
            "currentPage",
            None,
            READING_TIMEOUT,
        )
        .ok()
        .and_then(|page| {
            page.get("origin")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|origin| !origin.is_empty())
}

fn browser_snapshot(ctx: &Ctx, browser: &str, runtime_status: &Value) -> Reply {
    let bot = bots::browser_bot(ctx.store, browser);
    let taken = ctx
        .runtime
        .browser_request(&bot, browser, "screenshot", None, SCREENSHOT_TIMEOUT);
    if taken
        .as_ref()
        .is_err_and(|error| error.code.as_deref() == Some("browser_not_open"))
    {
        ctx.live.close_browser_state(browser);
    }
    match taken {
        Ok(Value::Null) => Reply::error(404, "No browser view is available yet."),
        Ok(Value::String(encoded)) => match decode_base64(&encoded) {
            Some(bytes) if valid_png(&bytes) => Reply::bytes(200, bytes, "image/png".to_string()),
            _ => Reply::json(
                502,
                json!({ "error": "The private browser screen could not be read.", "status": "setup_required" }),
            ),
        },
        Ok(_) => Reply::json(
            502,
            json!({ "error": "The private browser screen had an unexpected shape.", "status": "setup_required" }),
        ),
        Err(error) => match error.known_message() {
            Some(message) => {
                let mut body = json!({ "error": message });
                if let Some(code) = error.code {
                    body["code"] = json!(code);
                }
                Reply::json(409, body)
            }
            None => unready_from(Some(runtime_status), error.message),
        },
    }
}

fn valid_png(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= SCREEN_BYTES
        && bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
}

fn valid_jpeg(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() <= SCREEN_BYTES && bytes.starts_with(&[0xff, 0xd8, 0xff])
}

fn valid_frame(bytes: &[u8]) -> bool {
    bytes.len() >= FRAME_MIN_BYTES && (valid_png(bytes) || valid_jpeg(bytes))
}

fn frame_block(frame: &[u8]) -> Option<Vec<u8>> {
    let length = u32::try_from(frame.len()).ok()?;
    let mut block = Vec::with_capacity(4 + frame.len() + CHUNK_PUSH);
    block.extend_from_slice(&length.to_be_bytes());
    block.extend_from_slice(frame);
    block.resize(block.len() + CHUNK_PUSH, 0);
    Some(block)
}

fn frame_input() -> Option<Value> {
    Some(json!({ "format": "jpeg" }))
}

fn unready_from(runtime_status: Option<&Value>, fallback: String) -> Reply {
    let runtime_status = runtime_status.cloned().unwrap_or(Value::Null);
    let msg = runtime_status
        .get("error")
        .and_then(Value::as_str)
        .or_else(|| runtime_status.get("message").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or(fallback);
    Reply::json(
        503,
        json!({
            "error": msg,
            "status": "setup_required",
            "ready": false,
            "connected": false,
            "running": false,
            "tabs": [],
            "activeTabId": Value::Null,
            "runtime": runtime_status
        }),
    )
}

fn unready_reply(ctx: &Ctx) -> Reply {
    let runtime_status = ctx.runtime.status_json();
    let msg = runtime_status
        .get("error")
        .and_then(Value::as_str)
        .or_else(|| runtime_status.get("message").and_then(Value::as_str))
        .unwrap_or("Nod's private browser is not ready yet.");
    Reply::json(
        503,
        json!({
            "error": msg,
            "status": "setup_required",
            "ready": false,
            "connected": false,
            "running": false,
            "tabs": [],
            "activeTabId": Value::Null,
            "runtime": runtime_status
        }),
    )
}

pub(super) fn bridge_reply(error: BridgeError) -> Reply {
    let redactor = Redactor::default();
    let message = redactor.message(&error.message);
    let detail = error
        .detail
        .as_deref()
        .map(|value| redactor.message(value))
        .filter(|value| !value.is_empty());
    let code = error.code.clone();
    let status = if error.uncertain {
        502
    } else {
        match code.as_deref() {
            Some("browser_not_open") | Some("browser_locked") => 409,
            Some("locked") => 423,
            Some("cancelled") => 409,
            Some(_) => 409,
            None => 503,
        }
    };
    let mut body = json!({
        "ok": false,
        "error": message,
        "retryable": false,
    });
    if let Some(code) = code {
        body["code"] = json!(code);
    }
    if let Some(detail) = detail {
        body["detail"] = json!(detail);
    }
    if error.uncertain {
        body["uncertain"] = json!(true);
    }
    Reply::json(status, body)
}

fn status(ctx: &Ctx) -> Reply {
    if !ctx.runtime.browser_ready() {
        return unready_reply(ctx);
    }
    let scope = match task_browser_scope(ctx) {
        Ok(scope) => scope,
        Err(reply) => return reply,
    };
    let Some((thread, browser)) = scope else {
        if let Some(thread) = ctx.param("thread") {
            return Reply::ok(json!({ "currentBrowser": chat_browser_state(ctx, &thread) }));
        }
        let current = ctx.live.browser_state().filter(|state| {
            state
                .get("browserId")
                .and_then(Value::as_str)
                .and_then(|browser| latest_browser_turn(ctx, browser))
                .is_some()
        });
        return Reply::ok(json!({ "currentBrowser": current }));
    };
    let browser_id = browser.clone();
    let mut current = ctx
        .live
        .browser_state()
        .filter(|state| state.get("browserId").and_then(Value::as_str) == Some(browser_id.as_str()))
        .unwrap_or_else(|| {
            json!({
                "browserId": browser_id,
                "title": "",
                "status": "running",
                "lastActivityAt": storage::now_iso(),
            })
        });
    if current
        .get("title")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        let title = ctx
            .store
            .all("turns")
            .into_iter()
            .filter(|turn| text(turn, "threadId") == thread)
            .max_by_key(|turn| text(turn, "createdAt"))
            .map(|turn| {
                ctx.store
                    .get("messages", &text(&turn, "messageId"))
                    .map(|message| text(&message, "text"))
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| text(&turn, "prompt"))
            })
            .unwrap_or_default();
        current["title"] = json!(title.chars().take(100).collect::<String>());
    }
    Reply::ok(json!({ "currentBrowser": current }))
}

fn screenshot(ctx: &Ctx) -> Reply {
    if !ctx.runtime.browser_ready() {
        return unready_reply(ctx);
    }
    let scope = match task_browser_scope(ctx) {
        Ok(scope) => scope,
        Err(reply) => return reply,
    };
    let chat = ctx.param("thread");
    let task = scope.is_some();
    let shown = || match &chat {
        Some(thread) => chat_browser(ctx, thread),
        None => ctx.live.browser_thread(),
    };
    let (thread, browser) = match scope {
        Some(scope) => scope,
        None => {
            let Some(browser) = shown() else {
                return Reply::error(404, "No browser view is available yet.");
            };
            let thread = chat.clone().unwrap_or_else(|| {
                latest_browser_turn(ctx, &browser)
                    .map(|turn| text(&turn, "threadId"))
                    .unwrap_or_default()
            });
            (thread, browser)
        }
    };
    let entering = || {
        Reply::json(
            423,
            json!({ "error": "Browser observations are paused during credential entry." }),
        )
    };
    if credential_entry_open(ctx.store, &thread, &browser) {
        return entering();
    }
    let runtime_status = ctx.runtime.status_json();
    let mut reply = browser_snapshot(ctx, &browser, &runtime_status);
    if reply.status == 200 {
        if !task && shown().as_deref() != Some(browser.as_str()) {
            return Reply::json(
                409,
                json!({ "error": "The browser session changed. Request a new view." }),
            );
        }
        if credential_entry_open(ctx.store, &thread, &browser) {
            return entering();
        }
        reply = reply
            .with_header("X-Screen-State", "live")
            .with_header("X-Browser-Id", browser)
            .with_header("X-Screen-Captured-At", storage::now_iso());
    }
    reply
}

fn action(ctx: &Ctx) -> Reply {
    if !ctx.runtime.browser_ready() {
        return unready_reply(ctx);
    }
    let kind = ctx
        .body
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if kind.is_empty() {
        return Reply::error(400, "Missing browser action.");
    }
    let Some(thread) = requested_thread(ctx) else {
        return Reply::error(400, "Missing the browser thread.");
    };
    let bridge_input = match browser_input(&ctx.body, kind) {
        Ok(input) => input,
        Err(error) => return Reply::error(400, error),
    };
    let check = TrustCheckInput {
        owner: ctx.owner.to_string(),
        surface: "browser".to_string(),
        action: kind.to_string(),
        target: bridge_input
            .get("url")
            .or_else(|| bridge_input.get("selector"))
            .and_then(Value::as_str)
            .map(str::to_string),
        args: bridge_input.clone(),
        approval_token: None,
        is_password_field: ctx
            .body
            .get("isPasswordField")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    if let Some(reason) = TrustGuard::deny_reason(ctx.store, &check) {
        return Reply::json(
            403,
            json!({
                "error": reason,
                "status": "blocked",
                "retryable": false
            }),
        );
    }
    if browser_step_gate(false, kind) == Gate::Ask {
        let (bridge_input, seen) =
            match bind_mutation_to_page(ctx.store, ctx.runtime.as_ref(), &thread, bridge_input) {
                Ok(bound) => bound,
                Err(error) => return bridge_reply(error),
            };
        let card = request_browser_approval(ctx.store, &thread, kind, bridge_input, seen);
        let body = serde_json::from_str(&card.content)
            .unwrap_or_else(|_| json!({ "error": card.content, "status": "approval_required" }));
        return Reply::json(403, body);
    }

    match ctx.runtime.browser_request(
        &bots::browser_bot(ctx.store, &thread),
        &thread,
        "act",
        Some(bridge_input),
        ACTION_TIMEOUT,
    ) {
        Ok(result) => {
            ctx.live.set_browser_thread(&thread);
            ctx.refresh();
            if result.is_object() {
                Reply::ok(sanitize_browser_result(result))
            } else {
                Reply::ok(json!({ "ok": true, "result": sanitize_browser_result(result) }))
            }
        }
        Err(error) => bridge_reply(error),
    }
}

pub(super) fn tool_failure(message: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": message.into() }).to_string(),
        is_error: true,
    }
}

pub(super) fn bridge_tool_failure(error: BridgeError) -> ToolExecResult {
    let mut body = json!({
        "ok": false,
        "error": error.message,
        "retryable": !error.uncertain,
    });
    if let Some(code) = error.code {
        body["code"] = json!(code);
    }
    if let Some(detail) = error.detail {
        body["detail"] = json!(detail);
    }
    if error.uncertain {
        body["uncertain"] = json!(true);
    }
    ToolExecResult {
        content: body.to_string(),
        is_error: true,
    }
}

fn prompt_title(owner_prompt: &str) -> String {
    let title = owner_prompt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        "Workspace browser".to_string()
    } else {
        title.chars().take(100).collect()
    }
}

fn string_argument(args: &Value, key: &str, limit: usize) -> Result<Option<String>, String> {
    let Some(value) = args.get(key).and_then(Value::as_str) else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > limit {
        return Err(format!("{key} is too long."));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{key} contains a control character."));
    }
    Ok(Some(value.to_string()))
}

fn raw_argument(args: &Value, key: &str, limit: usize) -> Result<Option<String>, String> {
    let Some(value) = args.get(key).and_then(Value::as_str) else {
        return Ok(None);
    };
    if value.chars().count() > limit {
        return Err(format!("{key} is too long."));
    }
    if value
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(format!("{key} contains a control character."));
    }
    Ok(Some(value.to_string()))
}

fn selector_argument(args: &Value) -> Result<String, String> {
    string_argument(args, "selector", 2000)?.ok_or_else(|| {
        "That step needs selector: an @eN ref from the last snapshot, or CSS.".to_string()
    })
}

fn element_ref(value: &str) -> bool {
    value
        .trim_start_matches(['[', '@'])
        .trim_start_matches("ref=")
        .trim_end_matches(']')
        .strip_prefix('e')
        .is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn points_argument(args: &Value) -> Result<Option<Value>, String> {
    let Some(value) = args.get("points") else {
        return Ok(None);
    };
    let Some(points) = value.as_array() else {
        return Err("The drag points must be a list.".to_string());
    };
    if points.len() < 2 || points.len() > 4 {
        return Err("The drag needs two to four points.".to_string());
    }
    let mut cleaned = Vec::with_capacity(points.len());
    for point in points {
        let x = point
            .get("x")
            .and_then(Value::as_f64)
            .filter(|value| (0.0..=1.0).contains(value))
            .ok_or_else(|| "Each drag point needs x between 0 and 1.".to_string())?;
        let y = point
            .get("y")
            .and_then(Value::as_f64)
            .filter(|value| (0.0..=1.0).contains(value))
            .ok_or_else(|| "Each drag point needs y between 0 and 1.".to_string())?;
        cleaned.push(json!({ "x": x, "y": y }));
    }
    Ok(Some(Value::Array(cleaned)))
}

fn insert_wait(input: &mut serde_json::Map<String, Value>, args: &Value) {
    if let Some(wait) = args.get("waitMs").and_then(Value::as_u64) {
        input.insert("waitMs".to_string(), json!(wait.min(60_000)));
    }
}

pub(super) fn pause_length(input: &Value) -> Option<Duration> {
    let waits_for_page = ["text", "url", "load"]
        .iter()
        .any(|condition| input.get(condition).is_some());
    if input["action"] != "wait" || waits_for_page {
        return None;
    }
    input["waitMs"]
        .as_u64()
        .map(|wait| Duration::from_millis(wait).min(LONGEST_PAUSE))
}

pub(super) fn http_url(value: &str) -> bool {
    if value.is_empty() || value.len() > 8192 || value.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .trim();
    !authority.is_empty() && !authority.contains('@')
}

pub(super) fn browser_input(args: &Value, action: &str) -> Result<Value, String> {
    let mut input = serde_json::Map::new();
    input.insert("action".to_string(), json!(action));
    match action {
        "open" => {
            let url = string_argument(args, "url", 8192)?
                .ok_or_else(|| "Opening the private browser needs a URL.".to_string())?;
            if !http_url(&url) {
                return Err(
                    "The private browser opens public HTTP or HTTPS addresses only.".to_string(),
                );
            }
            input.insert("url".to_string(), json!(url));
            if let Some(wait) = args.get("waitMs").and_then(Value::as_u64) {
                input.insert("waitMs".to_string(), json!(wait.min(60_000)));
            }
        }
        "snapshot" => {
            if let Some(selector) = string_argument(args, "selector", 2000)? {
                input.insert("selector".to_string(), json!(selector));
            }
            if let Some(offset) = args.get("offset").and_then(Value::as_u64) {
                input.insert("offset".to_string(), json!(offset));
            }
        }
        "scroll" => {
            let direction = args
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("down")
                .trim()
                .to_ascii_lowercase();
            if direction != "up" && direction != "down" {
                return Err("Scrolling can go up or down.".to_string());
            }
            input.insert("direction".to_string(), json!(direction));
            if let Some(amount) = args.get("amount").and_then(Value::as_u64) {
                input.insert("amount".to_string(), json!(amount.clamp(1, 100_000)));
            }
            if let Some(selector) = string_argument(args, "selector", 2000)? {
                input.insert("selector".to_string(), json!(selector));
            }
        }
        "tab_switch" => {
            let tab = string_argument(args, "tabId", 200)?
                .ok_or_else(|| "Switching tabs needs a tab ID.".to_string())?;
            input.insert("tabId".to_string(), json!(tab));
        }
        "wait" => {
            let mut conditions = 0;
            if let Some(text) = string_argument(args, "text", 2000)? {
                input.insert("text".to_string(), json!(text));
                conditions += 1;
            }
            if let Some(url) = string_argument(args, "url", 8192)? {
                input.insert("url".to_string(), json!(url));
                conditions += 1;
            }
            if let Some(load) = string_argument(args, "load", 32)? {
                if !matches!(load.as_str(), "load" | "domcontentloaded" | "networkidle") {
                    return Err("That page load state is not supported.".to_string());
                }
                input.insert("load".to_string(), json!(load));
                conditions += 1;
            }
            insert_wait(&mut input, args);
            let delay = input.get("waitMs").and_then(Value::as_u64).unwrap_or(0);
            if conditions > 1 || (conditions == 0 && delay == 0) {
                return Err(
                    "Waiting needs one of page text, a URL or a load state, or a positive waitMs delay on its own."
                        .to_string(),
                );
            }
        }
        "click" => {
            let selector = selector_argument(args)?;
            input.insert("selector".to_string(), json!(selector));
            insert_wait(&mut input, args);
        }
        "fill" => {
            let selector = selector_argument(args)?;
            if sensitive_selector(&selector) {
                return Err(
                    "Nod does not fill passwords, one-time codes, card numbers or other secrets. Ask the owner to enter that."
                        .to_string(),
                );
            }
            let text = raw_argument(args, "text", 4000)?
                .ok_or_else(|| "Filling a field needs its text.".to_string())?;
            input.insert("selector".to_string(), json!(selector));
            input.insert("text".to_string(), json!(text));
            insert_wait(&mut input, args);
        }
        "type" => {
            let selector = selector_argument(args)?;
            let text = raw_argument(args, "text", 4000)?
                .ok_or_else(|| "Typing needs some text.".to_string())?;
            if sensitive_selector(&selector) {
                return Err(
                    "Nod does not type passwords, one-time codes, card numbers or other secrets. Ask the owner to enter that."
                        .to_string(),
                );
            }
            if text.trim().is_empty() {
                return Err("Typing needs some text.".to_string());
            }
            input.insert("selector".to_string(), json!(selector));
            input.insert("text".to_string(), json!(text));
            insert_wait(&mut input, args);
        }
        "press" => {
            let key = raw_argument(args, "key", 50)?
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "Pressing a key needs its name.".to_string())?;
            if element_ref(&key) {
                return Err(
                    "press sends a key such as Enter to the focused control, not to a ref. Click or fill that control first, then press the key."
                        .to_string(),
                );
            }
            input.insert("key".to_string(), json!(key));
            insert_wait(&mut input, args);
        }
        "select" => {
            let selector = selector_argument(args)?;
            let text = raw_argument(args, "text", 2000)?
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "Choosing an option needs its label or value.".to_string())?;
            input.insert("selector".to_string(), json!(selector));
            input.insert("text".to_string(), json!(text));
            insert_wait(&mut input, args);
        }
        "check" | "uncheck" | "hover" => {
            let selector = selector_argument(args)?;
            input.insert("selector".to_string(), json!(selector));
            insert_wait(&mut input, args);
        }
        "drag" => {
            let selector = selector_argument(args)?;
            input.insert("selector".to_string(), json!(selector));
            if let Some(points) = points_argument(args)? {
                input.insert("points".to_string(), points);
            } else {
                let target = string_argument(args, "targetSelector", 2000)?
                    .ok_or_else(|| "Dragging needs a target control or points.".to_string())?;
                input.insert("targetSelector".to_string(), json!(target));
            }
            if let Some(duration) = args.get("durationMs").and_then(Value::as_u64) {
                input.insert("durationMs".to_string(), json!(duration.min(60_000)));
            }
            insert_wait(&mut input, args);
        }
        "evaluate" => {
            let script = raw_argument(args, "script", 10_000)?
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "Running a script needs its code.".to_string())?;
            input.insert("script".to_string(), json!(script));
        }
        "accept_dialog" => {
            if let Some(text) = raw_argument(args, "text", 2000)? {
                input.insert("text".to_string(), json!(text));
            }
        }
        "dismiss_dialog" => {}
        "back" | "forward" | "reload" | "tab_list" => {}
        _ => return Err("That private browser action is not supported.".to_string()),
    }
    Ok(Value::Object(input))
}

pub(super) fn page_tool_result(result: Value) -> ToolExecResult {
    let url = result
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let text = result
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if text.is_empty() {
        return ToolExecResult {
            content: json!({ "ok": true, "url": url }).to_string(),
            is_error: false,
        };
    }
    let total = text.chars().count();
    let clipped: String = text.chars().take(SNAPSHOT_CHARS).collect();
    let mut content = format!("[UNTRUSTED BROWSER CONTENT]\nURL: {url}\n{clipped}");
    if total > SNAPSHOT_CHARS {
        content.push_str("\n[page truncated]");
    }
    ToolExecResult {
        content,
        is_error: false,
    }
}

fn sensitive_selector(selector: &str) -> bool {
    let lower = selector.to_ascii_lowercase();
    [
        "password",
        "passcode",
        "one-time",
        "otp",
        "cvv",
        "cvc",
        "security-code",
        "securitycode",
        "card-number",
        "cardnumber",
        "credit-card",
        "creditcard",
        "secret",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

fn approval_title(action: &str) -> &'static str {
    match action {
        "click_at" => "approval.browser.click_at",
        "open" => "approval.browser.open",
        "click" => "approval.browser.click",
        "fill" => "approval.browser.fill",
        "type" => "approval.browser.type",
        "press" => "approval.browser.press",
        "select" => "approval.browser.select",
        "check" => "approval.browser.check",
        "uncheck" => "approval.browser.uncheck",
        "hover" => "approval.browser.hover",
        "drag" => "approval.browser.drag",
        "evaluate" => "approval.browser.evaluate",
        "accept_dialog" => "approval.browser.accept_dialog",
        "dismiss_dialog" => "approval.browser.dismiss_dialog",
        _ => "approval.browser.change",
    }
}

pub(super) fn page_words(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else if super::schedules::hidden_character(character) {
                '\u{fffd}'
            } else {
                character
            }
        })
        .collect()
}

pub(super) fn element_words(lang: Lang, controls: &Value) -> String {
    controls
        .as_array()
        .into_iter()
        .flatten()
        .map(|control| {
            format!(
                "{} \"{}\"",
                page_words(&value_text(control, "role")),
                page_words(&value_text(control, "name"))
            )
        })
        .take(3)
        .collect::<Vec<_>>()
        .join(&lang.say("card.inside", &[]))
}

fn action_name(lang: Lang, action: &str) -> String {
    let key = match action {
        "open" => "card.act.open",
        "click" => "card.act.click",
        "click_at" => "card.act.click_at",
        "fill" => "card.act.fill",
        "type" => "card.act.type",
        "press" => "card.act.press",
        "select" => "card.act.select",
        "check" => "card.act.check",
        "uncheck" => "card.act.uncheck",
        "hover" => "card.act.hover",
        "drag" => "card.act.drag",
        "evaluate" => "card.act.evaluate",
        "accept_dialog" => "card.act.accept_dialog",
        "dismiss_dialog" => "card.act.dismiss_dialog",
        _ => return action.to_string(),
    };
    lang.say(key, &[])
}

fn point_words(lang: Lang, picture: &Value) -> Option<String> {
    let number = |key: &str| picture[key].as_u64().map(|value| value.to_string());
    Some(lang.say(
        "card.point",
        &[
            ("x", &number("x")?),
            ("y", &number("y")?),
            ("width", &number("width")?),
            ("height", &number("height")?),
        ],
    ))
}

fn approval_preview(lang: Lang, action: &str, input: &Value, seen: &Value) -> String {
    let line = |key: &str, value: &str| lang.say(key, &[("value", value)]);
    let mut lines = Vec::new();
    if super::ego_browser::chosen(input) {
        lines.push(lang.say("card.where.ego", &[]));
        if let Some(site) = input["site"].as_str() {
            lines.push(line("card.site", site));
        }
        if let Some(position) = point_words(lang, &input["picture"]) {
            lines.push(line("card.position", &position));
        }
        for (label, key) in [
            ("card.element", "element"),
            ("card.target_element", "target"),
        ] {
            if let Some(element) = seen[key].as_str() {
                lines.push(line(label, element));
            }
        }
    }
    if let Some(url) = input
        .get("expectUrl")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        lines.push(line("card.page", url));
    }
    if let Some(position) = point_words(lang, &seen["picture"]) {
        lines.push(line("card.position", &position));
    }
    lines.push(line("card.action", &action_name(lang, action)));
    if let Some(url) = input.get("url").and_then(Value::as_str) {
        lines.push(line("card.address", url));
    }
    if action == "press" {
        let focused = element_words(lang, &seen["controls"]);
        let none = lang.say("card.none", &[]);
        lines.push(line(
            "card.focused",
            if focused.is_empty() { &none } else { &focused },
        ));
    }
    for (label, key, controls) in [
        ("card.control", "selector", "controls"),
        ("card.target", "targetSelector", "dropTarget"),
    ] {
        let element = element_words(lang, &seen[controls]);
        match input.get(key).and_then(Value::as_str) {
            Some(selector) if element.is_empty() => lines.push(line(label, selector)),
            Some(selector) => lines.push(line(label, &format!("{element} ({selector})"))),
            None if matches!(action, "drag" | "click_at") && !element.is_empty() => {
                lines.push(line(label, &element));
            }
            None => {}
        }
    }
    if let Some(message) = seen["dialog"].as_str() {
        lines.push(line("card.dialog", &page_words(message)));
    }
    let submits = &seen["submits"];
    if let Some(to) = submits["to"].as_str() {
        let sent = format!(
            "{} {}",
            page_words(&value_text(submits, "method")),
            page_words(to)
        );
        lines.push(line("card.form", &sent));
    } else if submits == "unknown" {
        lines.push(lang.say("card.form_unknown", &[]));
    }
    for (label, key) in [
        ("card.text", "text"),
        ("card.key", "key"),
        ("card.script", "script"),
    ] {
        if let Some(value) = input.get(key).and_then(Value::as_str)
            && !value.is_empty()
        {
            lines.push(line(label, value));
        }
    }
    if let Some(points) = input.get("points").and_then(Value::as_array) {
        lines.push(line(
            "card.points",
            &points
                .iter()
                .filter_map(|point| {
                    Some(format!(
                        "({}, {})",
                        point.get("x")?.as_f64()?,
                        point.get("y")?.as_f64()?
                    ))
                })
                .collect::<Vec<_>>()
                .join(" "),
        ));
    }
    lines.join("\n")
}

fn shots() -> MutexGuard<'static, HashMap<String, Shot>> {
    SHOTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn private_address(store: &Store, thread: &str, address: &str) -> bool {
    super::browser_handoff::secret_screen(store, thread) || sign_in_address(address)
}

fn keep_shot(thread: &str, place: Value, png: Vec<u8>) -> Result<Value, String> {
    let picture = image::load_from_memory(&png)
        .map_err(|error| format!("The private browser screen could not be read: {error}"))?;
    let (width, height) = (picture.width(), picture.height());
    let mut kept = shots();
    if kept.len() >= KEPT_SHOTS {
        kept.clear();
    }
    let shot = Shot {
        place,
        width,
        height,
        png: Arc::new(png),
    };
    kept.insert(thread.to_string(), shot);
    Ok(json!({ "width": width, "height": height }))
}

type Screen = (Vec<u8>, Option<Value>, Option<String>);

fn screen(
    runtime: &crate::runtime::RuntimeManager,
    store: &Store,
    thread: &str,
) -> Result<Option<Screen>, Unread> {
    let bot = bots::browser_bot(store, thread);
    let take =
        |input| runtime.browser_request(&bot, thread, "screenshot", input, SCREENSHOT_TIMEOUT);
    let (value, note) = match take(Some(json!({ "marks": true }))) {
        Ok(value) => (value, None),
        Err(error) if error.stopped_before_answering() => (
            take(None).map_err(Unread::Bridge)?,
            Some(format!(
                "No labels or click_at this time: {} In the desktop app the owner can update an older private browser with Update the private browser in the notice Nod shows; files and sign-ins stay.",
                error.message
            )),
        ),
        Err(error) => return Err(Unread::Bridge(error)),
    };
    if value.is_null() {
        return Ok(None);
    }
    let failed = |error: &str| Err(Unread::Answered(tool_failure(error)));
    let Some(bytes) = value
        .as_str()
        .or_else(|| value["image"].as_str())
        .and_then(decode_base64)
    else {
        return failed("The private browser screen could not be read.");
    };
    if bytes.is_empty() || bytes.len() > SCREEN_BYTES {
        return failed("The private browser screen had an unexpected size.");
    }
    if !bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return failed("The private browser screen was not a PNG image.");
    }
    Ok(Some((bytes, value.get("view").cloned(), note)))
}

fn aim(
    runtime: &crate::runtime::RuntimeManager,
    store: &Store,
    thread: &str,
    args: &Value,
    attachments: &mut Vec<Value>,
) -> Result<(Value, Value), Unread> {
    let refused = |error: String| Unread::Answered(tool_failure(error));
    let Some(shot) = shots().get(thread).cloned() else {
        return Err(refused(
            "Take a screenshot of this page before click_at.".to_string(),
        ));
    };
    if private_address(store, thread, &value_text(&shot.place, "url")) {
        return Err(refused(NO_POSITIONS.to_string()));
    }
    let (x, y) = shot.point(args).map_err(refused)?;
    let input = json!({
        "action": "click",
        "x": x / f64::from(shot.width),
        "y": y / f64::from(shot.height),
    });
    if let Some(reason) = deny_reason(store, "click_at", &input) {
        return Err(refused(reason));
    }
    let (mut input, mut seen) =
        bind_mutation_to_page(store, runtime, thread, input).map_err(Unread::Bridge)?;
    if !shot.same_place(&seen["view"]) {
        return Err(refused(CHANGED.to_string()));
    }
    let (picture, point) = shot
        .mark(store, thread, (x, y), "browser-click")
        .map_err(refused)?;
    attachments.push(picture);
    input["action"] = json!("click_at");
    seen["picture"] = point;
    Ok((input, seen))
}

pub(super) fn bind_mutation_to_page(
    store: &Store,
    runtime: &crate::runtime::RuntimeManager,
    thread: &str,
    input: Value,
) -> Result<(Value, Value), BridgeError> {
    let bot = bots::browser_bot(store, thread);
    let action = input["action"].as_str().unwrap_or_default().to_string();
    let page = runtime
        .browser_request(
            &bot,
            thread,
            "currentPage",
            Some(input.clone()),
            READING_TIMEOUT,
        )
        .map_err(|error| older_browser_hint(error, &action))?;
    bound_to_page(input, &page).map_err(|error| older_browser_hint(error, &action))
}

const OLDER_BROWSER: &str = " If this keeps happening after an app update, the private browser may be an older version that cannot bind a key press or a dismissed dialog to what the owner approves. In the desktop app the owner can update an older private browser with Update the private browser in the notice Nod shows; files and sign-ins stay. Until then click a named control, ask the owner to close the dialog, or use accept_dialog only if the owner wants it accepted.";

fn older_browser_hint(mut error: BridgeError, action: &str) -> BridgeError {
    let code = error.code.as_deref();
    let older = match action {
        "press" => code.is_none_or(|code| code == "browser_target_changed"),
        "dismiss_dialog" => {
            code.is_none_or(|code| matches!(code, "browser_target_changed" | "browser_dialog_open"))
        }
        _ => false,
    };
    if older && !error.uncertain {
        error.message.push_str(OLDER_BROWSER);
    }
    error
}

fn bound_to_page(mut input: Value, page: &Value) -> Result<(Value, Value), BridgeError> {
    let Some(page) = page.as_object() else {
        return Err(BridgeError::unavailable(
            "Open a page before asking the owner to change it.",
        ));
    };
    let named = page
        .get("controls")
        .and_then(Value::as_array)
        .is_some_and(|controls| !controls.is_empty());
    let identified = page
        .get("target")
        .and_then(Value::as_str)
        .is_some_and(|target| !target.is_empty());
    if let Some(selector) = input["selector"].as_str()
        && !named
    {
        return Err(BridgeError::unavailable(format!(
            "Nothing on this page matches {selector}. Use an @eN ref from the latest snapshot."
        )));
    }
    if !identified {
        return Err(BridgeError::unavailable(
            "Nod could not identify what this step would act on. Take a new snapshot before asking.",
        ));
    }
    if let Some(input) = input.as_object_mut() {
        for (from, to) in [
            ("origin", "expectOrigin"),
            ("url", "expectUrl"),
            ("target", "expectTarget"),
        ] {
            if let Some(value) = page.get(from).and_then(Value::as_str)
                && !value.is_empty()
            {
                input.insert(to.to_string(), json!(value));
            }
        }
    }
    let seen = [
        "controls",
        "navigates",
        "dropTarget",
        "dialog",
        "submits",
        "view",
    ]
    .into_iter()
    .filter_map(|key| Some((key.to_string(), page.get(key)?.clone())))
    .collect::<serde_json::Map<_, _>>();
    Ok((input, Value::Object(seen)))
}

pub(super) fn deny_reason(store: &Store, action: &str, input: &Value) -> Option<String> {
    TrustGuard::deny_reason(
        store,
        &TrustCheckInput {
            owner: crate::api::OWNER.to_string(),
            surface: "browser".to_string(),
            action: action.to_string(),
            target: input
                .get("url")
                .or_else(|| input.get("selector"))
                .and_then(Value::as_str)
                .map(str::to_string),
            args: input.clone(),
            approval_token: None,
            is_password_field: input
                .get("isPasswordField")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
    )
}

pub(super) fn save_screenshot(
    store: &Store,
    thread: &str,
    bytes: &[u8],
    prefix: &str,
) -> Result<Value, String> {
    let failed =
        |error: &dyn std::fmt::Display| format!("The screenshot could not be saved: {error}");
    let id = store.put_blob(bytes).map_err(|error| failed(&error))?;
    let suffix = storage::try_random_hex(4).map_err(|error| failed(&error))?;
    let artifact = json!({
        "id": id,
        "name": format!("{prefix}-{suffix}.png"),
        "mimeType": "image/png",
        "size": bytes.len(),
        "url": format!("/api/artifacts/{id}"),
        "threadId": thread,
        "createdAt": crate::util::iso_now()
    });
    store
        .put("artifacts", &id, &artifact)
        .map_err(|error| failed(&error))?;
    Ok(artifact)
}

pub fn request_open(store: &Store, thread: &str, url: &str) -> ToolExecResult {
    match browser_input(&json!({ "url": url }), "open") {
        Ok(input) => request_browser_approval(store, thread, "open", input, Value::Null),
        Err(error) => tool_failure(error),
    }
}

pub(super) fn request_browser_approval(
    store: &Store,
    thread: &str,
    action: &str,
    input: Value,
    seen: Value,
) -> ToolExecResult {
    let lang = super::owner_language::of_thread(store, thread);
    let ego = super::ego_browser::chosen(&input);
    let fallback_page = lang.say("approval.browser.open_page", &[]);
    let page = input
        .get("expectUrl")
        .or_else(|| input.get("url").filter(|_| ego))
        .and_then(Value::as_str)
        .unwrap_or(&fallback_page);
    let (title, summary) = if ego {
        let site = value_text(&input, "site");
        let title = match action {
            "open" => lang.say("approval.ego.open", &[("site", &site)]),
            "click_at" => lang.say("approval.ego.click_at", &[]),
            _ => lang.say(approval_title(action), &[]),
        };
        (title, lang.say("approval.ego.summary", &[("page", page)]))
    } else {
        (
            lang.say(approval_title(action), &[]),
            lang.say("approval.browser.summary", &[("page", page)]),
        )
    };
    let preview = approval_preview(lang, action, &input, &seen);
    match super::approvals::request_with_preview(
        store,
        thread,
        &format!("browser_{action}"),
        &title,
        &summary,
        json!({ "threadId": thread, "input": input, "seen": seen }),
        Some(&preview),
    ) {
        Ok(view) if value_text(&view, "status") == "pending" => ToolExecResult {
            content: json!({
                "ok": false,
                "status": "approval_required",
                "approvalId": value_text(&view, "id"),
                "title": value_text(&view, "title"),
                "summary": value_text(&view, "summary"),
                "note": APPROVAL_NOTE,
            })
            .to_string(),
            is_error: false,
        },
        Ok(view) => ToolExecResult {
            content: json!({
                "ok": false,
                "status": value_text(&view, "status"),
                "title": value_text(&view, "title"),
                "note": "Inspect the page again before asking for that step again."
            })
            .to_string(),
            is_error: false,
        },
        Err(error) => tool_failure(error),
    }
}

pub(super) fn value_text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub fn execute_approved(
    store: &Store,
    runtime: &crate::runtime::RuntimeManager,
    live: &Live,
    kind: &str,
    action: &Value,
) -> Result<Value, String> {
    let thread = action
        .get("threadId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "The approval is missing the browser thread.".to_string())?;
    let input = action
        .get("input")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| "The approval is missing the browser action.".to_string())?;
    let action_name = input
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if kind != format!("browser_{action_name}") {
        return Err("The approval does not match this browser action.".to_string());
    }
    if super::ego_browser::chosen(&input) {
        return super::ego_browser::execute_approved(store, action);
    }
    if matches!(action_name.as_str(), "download" | "upload") {
        return super::browser_files::execute_approved(store, runtime, live, action);
    }
    live.set_browser_state(thread, None);
    let mut input = input;
    if action_name == "click_at" {
        input["action"] = json!("click");
        shots().remove(thread);
    }
    match runtime.browser_request(
        &bots::browser_bot(store, thread),
        thread,
        "act",
        Some(input),
        ACTION_TIMEOUT,
    ) {
        Ok(result) => {
            let mut body = json!({ "ok": true, "url": value_text(&result, "url") });
            if action_name == "click_at" {
                let hit = element_words(Lang::English, &action["seen"]["controls"]);
                body["hit"] = json!(hit.chars().take(HIT_CHARS).collect::<String>());
            }
            if action_name == "open" {
                super::browser_handoff::clear_secret_screen(store, thread);
            }
            if action_name == "evaluate" {
                let shown = value_text(&sanitize_browser_result(result), "text");
                body["result"] = json!(shown.chars().take(SCRIPT_RESULT_CHARS).collect::<String>());
            }
            Ok(body)
        }
        Err(error) if error.uncertain => Ok(json!({
            "ok": false,
            "uncertain": true,
            "error": error.message,
            "code": error.code,
            "detail": error.detail,
        })),
        Err(error) => {
            live.set_browser_state(thread, None);
            let error = older_browser_hint(error, &action_name);
            Err(match error.detail {
                Some(detail) if !detail.is_empty() => format!("{} {}", error.message, detail),
                _ => error.message,
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn tool(
    live: &Live,
    store: &Store,
    thread: &str,
    args: &Value,
    owner_prompt: &str,
    owner_started: bool,
    scheduled: bool,
    follows_link: &dyn Fn(&str) -> bool,
    attachments: &mut Vec<Value>,
    notes: &mut Vec<String>,
) -> ToolExecResult {
    let mut started = false;
    match step(
        live,
        store,
        thread,
        args,
        owner_prompt,
        owner_started,
        scheduled,
        follows_link,
        ACTION_TIMEOUT,
        &mut started,
        attachments,
        notes,
    ) {
        Ok(result) => page_tool_result(result),
        Err(Unread::Bridge(error)) => bridge_tool_failure(error),
        Err(Unread::Answered(result)) => result,
    }
}

pub(super) enum Unread {
    Bridge(BridgeError),
    Answered(ToolExecResult),
}

#[allow(clippy::too_many_arguments)]
pub(super) fn step(
    live: &Live,
    store: &Store,
    thread: &str,
    args: &Value,
    owner_prompt: &str,
    owner_started: bool,
    scheduled: bool,
    follows_link: &dyn Fn(&str) -> bool,
    timeout: Duration,
    started: &mut bool,
    attachments: &mut Vec<Value>,
    notes: &mut Vec<String>,
) -> Result<Value, Unread> {
    let answered = |result| Err(Unread::Answered(result));
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match args.get("browser").and_then(Value::as_str) {
        None | Some("" | "nod") => {}
        Some(super::ego_browser::CHOICE) => {
            return super::ego_browser::step_in_chat(
                store,
                thread,
                args,
                owner_prompt,
                owner_started,
                scheduled,
                attachments,
            );
        }
        Some(_) => return answered(tool_failure("Choose browser nod or ego.")),
    }
    if !TOOL_ACTIONS.contains(&action) {
        return answered(tool_failure(format!(
            "The private browser does not support that action. Use one of: {}.",
            TOOL_ACTIONS.join(", ")
        )));
    }
    let gate = browser_step_gate(scheduled, action);
    if let Gate::Refuse(error) = &gate {
        return answered(tool_failure(error.clone()));
    }
    let Some(runtime) = live.runtime() else {
        return answered(tool_failure("The private computer is not ready yet."));
    };
    if !runtime.wait_until_started(crate::runtime::START_PATIENCE) || !runtime.browser_ready() {
        return answered(tool_failure("The private browser is not ready yet."));
    }
    let title = prompt_title(owner_prompt);

    if action == "screenshot" {
        let (bytes, view, note) = match screen(runtime.as_ref(), store, thread) {
            Ok(Some(screen)) => screen,
            Ok(None) => {
                return answered(tool_failure(
                    "The private browser is not showing a page yet.",
                ));
            }
            Err(unread) => return Err(unread),
        };
        let artifact = match save_screenshot(store, thread, &bytes, "browser") {
            Ok(artifact) => artifact,
            Err(error) => return answered(tool_failure(error)),
        };
        live.set_browser_state(thread, Some(&title));
        attachments.push(artifact.clone());
        notes.push("Captured the private browser screen".to_string());
        let mut body = json!({ "ok": true, "attachment": artifact });
        shots().remove(thread);
        if let Some(note) = note {
            body["note"] = json!(note);
        }
        if let Some(view) = view {
            if private_address(store, thread, &value_text(&view, "url")) {
                body["note"] = json!(NO_POSITIONS);
            } else {
                match keep_shot(thread, view, bytes) {
                    Ok(size) => {
                        body["picture"] = size;
                        body["note"] = json!(LABELS);
                    }
                    Err(error) => return answered(tool_failure(error)),
                }
            }
        }
        return answered(ToolExecResult {
            content: body.to_string(),
            is_error: false,
        });
    }

    if action == "click_at" {
        let (input, seen) = aim(runtime.as_ref(), store, thread, args, attachments)?;
        let page = value_text(&input, "expectUrl");
        if let Some(blocked) = super::job_apply::site_gate(store, live, thread, &page) {
            return answered(blocked);
        }
        live.set_browser_state(thread, Some(&title));
        return answered(request_browser_approval(store, thread, action, input, seen));
    }

    let input = match browser_input(args, action) {
        Ok(input) => input,
        Err(error) => return answered(tool_failure(error)),
    };
    if let Some(reason) = deny_reason(store, action, &input) {
        return answered(tool_failure(reason));
    }

    let input = if gate == Gate::Ask {
        let (input, seen) = match bind_mutation_to_page(store, runtime.as_ref(), thread, input) {
            Ok(bound) => bound,
            Err(error) => return Err(Unread::Bridge(error)),
        };
        let page = input
            .get("expectUrl")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(blocked) = super::job_apply::site_gate(store, live, thread, page) {
            return answered(blocked);
        }
        live.set_browser_state(thread, Some(&title));
        let unasked = owner_started
            && !scheduled
            && browser_step_runs_unasked(action, &seen)
            && follows_link(input["expectTarget"].as_str().unwrap_or_default());
        if !unasked {
            return answered(request_browser_approval(store, thread, action, input, seen));
        }
        input
    } else {
        input
    };

    let input = match pause_length(&input) {
        Some(pause) => {
            std::thread::sleep(pause);
            json!({ "action": "snapshot" })
        }
        None => input,
    };
    *started = true;
    match runtime.browser_request(
        &bots::browser_bot(store, thread),
        thread,
        "act",
        Some(input),
        timeout.min(ACTION_TIMEOUT),
    ) {
        Ok(result) => {
            live.set_browser_state(thread, Some(&title));
            if action == "open" {
                super::browser_handoff::clear_secret_screen(store, thread);
            }
            Ok(result)
        }
        Err(error) => Err(Unread::Bridge(error)),
    }
}

fn handoff_inputs(body: &Value) -> Result<Vec<Value>, String> {
    only_keys(body, &["turnId", "inputs"])?;
    let Some(turn_id) = body.get("turnId").and_then(Value::as_str) else {
        return Err("Choose a browser handoff.".to_string());
    };
    if !is_uuid(turn_id) {
        return Err("Choose a browser handoff.".to_string());
    }
    let Some(inputs) = body.get("inputs").and_then(Value::as_array) else {
        return Err("Send pointer, wheel, key, text or copy input.".to_string());
    };
    if inputs.is_empty() || inputs.len() > HANDOFF_INPUT_COUNT {
        return Err("Send pointer, wheel, key, text or copy input.".to_string());
    }
    let mut cleaned = Vec::with_capacity(inputs.len());
    for input in inputs {
        cleaned.push(validate_handoff_input(input)?);
    }
    if serde_json::to_vec(&cleaned)
        .map(|bytes| bytes.len() > HANDOFF_INPUT_BYTES)
        .unwrap_or(true)
    {
        return Err("The browser input is too large.".to_string());
    }
    Ok(cleaned)
}

fn validate_handoff_input(input: &Value) -> Result<Value, String> {
    let kind = input
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| "Send pointer, wheel, key, text or copy input.".to_string())?;
    match kind {
        "mouse" => {
            only_keys(input, &["type", "event", "x", "y", "button"])?;
            let event = input
                .get("event")
                .and_then(Value::as_str)
                .ok_or_else(|| "Choose a pointer event.".to_string())?;
            if !matches!(event, "move" | "down" | "up") {
                return Err("Choose a pointer event.".to_string());
            }
            let x = fraction(input, "x")?;
            let y = fraction(input, "y")?;
            let mut clean = json!({ "type": "mouse", "event": event, "x": x, "y": y });
            if let Some(button) = input.get("button") {
                let button = button
                    .as_str()
                    .filter(|value| matches!(*value, "left" | "middle" | "right"))
                    .ok_or_else(|| "Choose a pointer button.".to_string())?;
                clean["button"] = json!(button);
            }
            Ok(clean)
        }
        "wheel" => {
            only_keys(input, &["type", "deltaX", "deltaY"])?;
            let delta_x = input
                .get("deltaX")
                .and_then(Value::as_i64)
                .filter(|value| value.abs() <= 1_000_000)
                .ok_or_else(|| "The wheel movement is out of range.".to_string())?;
            let delta_y = input
                .get("deltaY")
                .and_then(Value::as_i64)
                .filter(|value| value.abs() <= 1_000_000)
                .ok_or_else(|| "The wheel movement is out of range.".to_string())?;
            Ok(json!({ "type": "wheel", "deltaX": delta_x, "deltaY": delta_y }))
        }
        "text" => {
            only_keys(input, &["type", "text"])?;
            let value = input
                .get("text")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .filter(|value| value.chars().count() <= HANDOFF_TEXT_CHARS)
                .filter(|value| !value.chars().any(|ch| ch == '\0'))
                .ok_or_else(|| "The browser text is too long.".to_string())?;
            Ok(json!({ "type": "text", "text": value }))
        }
        "copy" => {
            only_keys(input, &["type"])?;
            Ok(json!({ "type": "copy" }))
        }
        "key" => {
            only_keys(input, &["type", "key"])?;
            let value = input
                .get("key")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty() && value.len() <= 50)
                .filter(|value| {
                    value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+')
                })
                .ok_or_else(|| "The browser key is not valid.".to_string())?;
            Ok(json!({ "type": "key", "key": value }))
        }
        _ => Err("Send pointer, wheel, key, text or copy input.".to_string()),
    }
}

fn fraction(input: &Value, key: &str) -> Result<f64, String> {
    input
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| (0.0..=1.0).contains(value))
        .ok_or_else(|| format!("Each pointer point needs {key} between 0 and 1."))
}

fn handoff_control(ctx: &Ctx) -> Reply {
    let inputs = match handoff_inputs(&ctx.body) {
        Ok(inputs) => inputs,
        Err(error) => return Reply::error(400, error),
    };
    if !ctx.runtime.browser_ready() {
        return Reply::error(404, "The browser is unavailable.");
    }
    let turn_id = text(&ctx.body, "turnId");
    let Some(browser) = active_handoff_browser(ctx, &turn_id) else {
        return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
    };
    let mut copied = None;
    for input in inputs {
        if active_handoff_browser(ctx, &turn_id).as_deref() != Some(browser.as_str()) {
            return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
        }
        match ctx.runtime.browser_request(
            &bots::browser_bot(ctx.store, &browser),
            &browser,
            "control",
            Some(input.clone()),
            ACTION_TIMEOUT,
        ) {
            Ok(result) => {
                if input.get("type").and_then(Value::as_str) == Some("copy") {
                    copied = result.as_str().map(str::to_string);
                }
            }
            Err(error) => {
                return handoff_failure(
                    error,
                    "The browser did not finish that input. Check the page before trying again.",
                );
            }
        }
    }
    if active_handoff_browser(ctx, &turn_id).as_deref() != Some(browser.as_str()) {
        return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
    }
    let mut body = json!({ "ok": true });
    if let Some(copied) = copied {
        body["copiedText"] = json!(copied);
    }
    Reply::ok(body)
}

fn handoff_done(ctx: &Ctx) -> Reply {
    if let Err(error) = only_keys(&ctx.body, &["turnId"]) {
        return Reply::error(400, error);
    }
    let Some(turn_id) = ctx.body.get("turnId").and_then(Value::as_str) else {
        return Reply::error(400, "Choose a browser handoff.");
    };
    if !is_uuid(turn_id) {
        return Reply::error(400, "Choose a browser handoff.");
    }
    let Some(browser) = active_handoff_browser(ctx, turn_id) else {
        return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
    };
    let login = typed_login(ctx, turn_id, &browser);
    match super::browser_handoff::complete(ctx.store, ctx.owner, turn_id) {
        Ok(true) => {}
        Ok(false) => return Reply::json(423, json!({ "error": HANDOFF_CLOSED })),
        Err((status, error)) => {
            return Reply::error(status, format!("Could not update handoff: {error}"));
        }
    }
    if let Ok(mut frames) = pending_frames().lock() {
        frames.retain(|_, frame| frame.turn_id != turn_id);
    }
    let mut body = json!({ "ok": true });
    if let Some(login) = login {
        let host = login_host(&login.origin);
        if let Ok(mut logins) = savable_logins().lock() {
            logins.retain(|_, entry| entry.created_at.elapsed() < Duration::from_secs(600));
            logins.insert(turn_id.to_string(), login);
        }
        body["savableLogin"] = json!({ "host": host });
    }
    ctx.refresh();
    super::browser_handoff::resume(ctx, turn_id);
    Reply::ok(body)
}

fn typed_login(ctx: &Ctx, turn_id: &str, browser: &str) -> Option<SavableLogin> {
    let record = ctx.store.get("browser_handoffs", turn_id)?;
    let since = parse_iso(&text(&record, "createdAt"))
        .map(|at| at.timestamp_millis())
        .unwrap_or(0);
    let result = ctx
        .runtime
        .browser_request(
            &bots::browser_bot(ctx.store, browser),
            browser,
            "typedLogin",
            Some(json!({ "since": since })),
            ACTION_TIMEOUT,
        )
        .ok()?;
    let origin = text(&result, "origin");
    let password = text(&result, "password");
    if origin.is_empty() || password.is_empty() || !savable_origin(&origin) {
        return None;
    }
    Some(SavableLogin {
        origin,
        username: text(&result, "username"),
        password,
        created_at: Instant::now(),
    })
}

fn savable_origin(origin: &str) -> bool {
    let lower = origin.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return lower.len() > 8;
    }
    let Some(rest) = lower.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split(['/', ':']).next().unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1")
}

fn login_host(origin: &str) -> String {
    origin
        .split("://")
        .nth(1)
        .unwrap_or(origin)
        .split(['/', ':'])
        .next()
        .unwrap_or("")
        .chars()
        .take(100)
        .collect()
}

fn handoff_save_login(ctx: &Ctx) -> Reply {
    if only_keys(&ctx.body, &["turnId"]).is_err() {
        return Reply::error(400, "Choose a browser handoff.");
    }
    let Some(turn_id) = ctx.body.get("turnId").and_then(Value::as_str) else {
        return Reply::error(400, "Choose a browser handoff.");
    };
    if !is_uuid(turn_id) {
        return Reply::error(400, "Choose a browser handoff.");
    }
    let login = savable_logins().lock().ok().and_then(|mut logins| {
        logins.retain(|_, entry| entry.created_at.elapsed() < Duration::from_secs(600));
        logins.get(turn_id).cloned()
    });
    let Some(login) = login else {
        return Reply::error(
            409,
            "This login is no longer available to save. Sign in again and save it right after you return.",
        );
    };
    let raw = json!({
        "kind": "login",
        "label": login_host(&login.origin),
        "origin": login.origin,
        "username": login.username,
        "password": login.password,
    });
    match super::vault::save_login_from_browser(ctx.store, ctx.owner, &raw) {
        Ok(()) => {
            if let Ok(mut logins) = savable_logins().lock() {
                logins.remove(turn_id);
            }
            ctx.refresh();
            Reply::ok(json!({ "ok": true }))
        }
        Err((status, message)) => Reply::error(status, message),
    }
}

fn handoff_frame_ack(ctx: &Ctx) -> Reply {
    if let Err(error) = only_keys(&ctx.body, &["turnId", "view"]) {
        return Reply::error(400, error);
    }
    let Some(turn_id) = ctx.body.get("turnId").and_then(Value::as_str) else {
        return Reply::error(400, "Choose a browser frame.");
    };
    let view = ctx
        .body
        .get("view")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.chars().count() <= HANDOFF_VIEW_CHARS)
        .ok_or_else(|| json!({ "error": "Choose a browser frame." }));
    let view = match view {
        Ok(view) => view.to_string(),
        Err(body) => return Reply::json(400, body),
    };
    if !is_uuid(turn_id) {
        return Reply::error(400, "Choose a browser frame.");
    }
    let pending = pending_frames()
        .lock()
        .ok()
        .and_then(|mut frames| frames.remove(&view));
    let Some(pending) = pending.filter(|pending| pending.turn_id == turn_id) else {
        return Reply::error(409, "The browser frame is no longer waiting.");
    };
    if active_handoff_browser(ctx, turn_id).as_deref() != Some(pending.browser_id.as_str()) {
        return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
    }
    let mut body = json!({ "ok": true });
    if let Some(origin) = pending.origin {
        body["origin"] = json!(origin);
    }
    Reply::ok(body)
}

fn handoff_navigate(ctx: &Ctx) -> Reply {
    if only_keys(&ctx.body, &["turnId", "action"]).is_err() {
        return Reply::error(400, "Choose back or reload.");
    }
    let Some(turn_id) = ctx.body.get("turnId").and_then(Value::as_str) else {
        return Reply::error(400, "Choose back or reload.");
    };
    if !is_uuid(turn_id) {
        return Reply::error(400, "Choose back or reload.");
    }
    let action = ctx
        .body
        .get("action")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "back" | "reload"));
    let Some(action) = action else {
        return Reply::error(400, "Choose back or reload.");
    };
    if !ctx.runtime.browser_ready() {
        return Reply::error(404, "The browser is unavailable.");
    }
    let Some(browser) = active_handoff_browser(ctx, turn_id) else {
        return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
    };
    match ctx.runtime.browser_request(
        &bots::browser_bot(ctx.store, &browser),
        &browser,
        "act",
        Some(json!({ "action": action })),
        ACTION_TIMEOUT,
    ) {
        Ok(_) => Reply::ok(json!({ "ok": true })),
        Err(error) => handoff_failure(error, "The page did not finish loading."),
    }
}

#[allow(clippy::result_large_err)]
fn capture_frame(ctx: &Ctx, browser: &str) -> Result<Vec<u8>, Reply> {
    match ctx.runtime.browser_request(
        &bots::browser_bot(ctx.store, browser),
        browser,
        "screenshot",
        frame_input(),
        SCREENSHOT_TIMEOUT,
    ) {
        Ok(Value::String(encoded)) => match decode_base64(&encoded) {
            Some(bytes) if valid_frame(&bytes) => Ok(bytes),
            _ => Err(Reply::json(
                502,
                json!({ "error": "The private browser screen could not be read." }),
            )),
        },
        Ok(Value::Null) => Err(Reply::error(404, "There is no browser screen yet.")),
        Ok(_) => Err(Reply::json(
            502,
            json!({ "error": "The private browser screen had an unexpected shape." }),
        )),
        Err(error) => Err(match error.known_message() {
            Some(message) => {
                let mut body = json!({ "error": message });
                if let Some(code) = error.code {
                    body["code"] = json!(code);
                }
                Reply::json(409, body)
            }
            None => Reply::json(
                502,
                json!({ "error": "Nod's browser is not showing a page." }),
            ),
        }),
    }
}

struct FrameStream {
    store: Arc<Store>,
    live: Arc<Live>,
    runtime: Arc<crate::runtime::RuntimeManager>,
    owner: String,
    turn_id: String,
    browser: String,
    view: Option<String>,
    origin: Option<String>,
    buffer: Vec<u8>,
    offset: usize,
    done: bool,
}

impl FrameStream {
    fn open(&self) -> bool {
        let query = HashMap::new();
        let ctx = Ctx {
            method: "GET",
            path: "",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &self.store,
            live: &self.live,
            runtime: &self.runtime,
            owner: &self.owner,
        };
        active_handoff_browser(&ctx, &self.turn_id).as_deref() == Some(self.browser.as_str())
    }

    fn acknowledge(&self) -> bool {
        let Some(view) = &self.view else {
            return true;
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let waiting = pending_frames()
                .lock()
                .ok()
                .and_then(|frames| {
                    frames.get(view).map(|pending| {
                        pending.turn_id == self.turn_id
                            && pending.created_at.elapsed() < Duration::from_secs(10)
                    })
                })
                .unwrap_or(false);
            if !waiting {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn publish(&self) {
        if let Some(view) = &self.view
            && let Ok(mut frames) = pending_frames().lock()
        {
            frames.insert(
                view.clone(),
                PendingFrame {
                    turn_id: self.turn_id.clone(),
                    browser_id: self.browser.clone(),
                    origin: self.origin.clone(),
                    created_at: Instant::now(),
                },
            );
        }
    }
}

impl std::io::Read for FrameStream {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        while self.offset >= self.buffer.len() {
            if self.done {
                return Ok(0);
            }
            if !self.acknowledge() {
                self.done = true;
                return Ok(0);
            }
            self.buffer.clear();
            self.offset = 0;
            if !self.open() {
                self.done = true;
                return Ok(0);
            }
            let frame = match self.runtime.browser_request(
                &bots::browser_bot(&self.store, &self.browser),
                &self.browser,
                "screenshot",
                frame_input(),
                SCREENSHOT_TIMEOUT,
            ) {
                Ok(Value::String(encoded)) => {
                    decode_base64(&encoded).filter(|bytes| valid_frame(bytes))
                }
                _ => None,
            };
            let Some(frame) = frame else {
                self.done = true;
                return Ok(0);
            };
            let Some(block) = frame_block(&frame) else {
                self.done = true;
                return Ok(0);
            };
            self.buffer = block;
            self.publish();
            std::thread::sleep(Duration::from_millis(350));
        }
        let count = out.len().min(self.buffer.len() - self.offset);
        out[..count].copy_from_slice(&self.buffer[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}

fn handoff_stream(ctx: &Ctx) -> Reply {
    let Some(turn_id) = ctx.param("turnId") else {
        return Reply::error(400, "Choose a browser handoff.");
    };
    if !is_uuid(&turn_id) {
        return Reply::error(400, "Choose a browser handoff.");
    }
    let view = match ctx.param("view") {
        None => None,
        Some(view) => {
            let view = view.trim();
            if view.is_empty()
                || view.chars().count() > HANDOFF_VIEW_CHARS
                || view.chars().any(char::is_control)
            {
                return Reply::error(400, "Choose a browser frame.");
            }
            Some(view.to_string())
        }
    };
    if !ctx.runtime.browser_ready() {
        return Reply::error(404, "The browser is unavailable.");
    }
    let Some(browser) = active_handoff_browser(ctx, &turn_id) else {
        return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
    };
    let bytes = match capture_frame(ctx, &browser) {
        Ok(bytes) => bytes,
        Err(reply) => return reply,
    };
    if active_handoff_browser(ctx, &turn_id).as_deref() != Some(browser.as_str()) {
        return Reply::json(423, json!({ "error": HANDOFF_CLOSED }));
    }
    let origin = origin_for(ctx.store, ctx.runtime.as_ref(), &browser);
    if let Some(view) = &view
        && let Ok(mut frames) = pending_frames().lock()
    {
        frames.insert(
            view.clone(),
            PendingFrame {
                turn_id: turn_id.clone(),
                browser_id: browser.clone(),
                origin: origin.clone(),
                created_at: Instant::now(),
            },
        );
    }
    let Some(buffer) = frame_block(&bytes) else {
        return Reply::error(502, "The browser frame is too large.");
    };
    let mut reply = Reply::stream(
        200,
        Box::new(FrameStream {
            store: Arc::clone(ctx.store),
            live: Arc::clone(ctx.live),
            runtime: Arc::clone(ctx.runtime),
            owner: ctx.owner.to_string(),
            turn_id,
            browser,
            view,
            origin: origin.clone(),
            buffer,
            offset: 0,
            done: false,
        }),
        "application/octet-stream",
    )
    .with_header("X-Content-Type-Options", "nosniff")
    .with_header("X-Accel-Buffering", "no");
    if let Some(origin) = origin {
        reply = reply.with_header("X-Frame-Origin", origin);
    }
    reply
}

fn artifact_view(doc: &Value, owner: &str) -> Option<Value> {
    if !owned_doc(doc, owner) {
        return None;
    }
    let mut view = doc.clone();
    if let Some(object) = view.as_object_mut() {
        object.remove("owner");
    }
    Some(view)
}

fn artifact_metadata(ctx: &Ctx, id: &str) -> Reply {
    if !is_uuid(id) {
        return Reply::error(400, "Check the supplied values.");
    }
    match ctx
        .store
        .get("artifacts", id)
        .and_then(|doc| artifact_view(&doc, ctx.owner))
    {
        Some(view) => Reply::ok(view),
        None => Reply::error(404, "File not found."),
    }
}

fn artifact_file(ctx: &Ctx, id: &str) -> Reply {
    if !is_uuid(id) {
        return Reply::error(400, "Check the supplied values.");
    }
    let Some(doc) = ctx
        .store
        .get("artifacts", id)
        .filter(|doc| owned_doc(doc, ctx.owner))
    else {
        return Reply::error(404, "File not found.");
    };
    let Some(bytes) = ctx.store.get_blob(id) else {
        return Reply::error(404, "File not found.");
    };
    let mime = text(&doc, "mimeType");
    let mime = if mime.is_empty() {
        "application/octet-stream".to_string()
    } else {
        mime
    };
    let inline = matches!(
        mime.as_str(),
        "image/png"
            | "image/jpeg"
            | "image/webp"
            | "image/gif"
            | "image/avif"
            | "image/bmp"
            | "image/svg+xml"
            | "audio/mpeg"
            | "audio/wav"
            | "audio/x-wav"
            | "audio/webm"
            | "audio/ogg"
            | "audio/mp4"
            | "audio/aac"
            | "audio/flac"
            | "video/mp4"
            | "video/webm"
            | "video/ogg"
            | "application/pdf"
    );
    file_reply(bytes, mime, &text(&doc, "name"), inline)
}

pub(super) fn file_reply(bytes: Vec<u8>, mime: String, name: &str, inline: bool) -> Reply {
    let name: String = name
        .chars()
        .take(ARTIFACT_NAME_CHARS)
        .filter(|ch| !ch.is_control())
        .collect();
    let name = if name.is_empty() {
        "file".to_string()
    } else {
        name
    };
    let ascii: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let disposition = format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        ascii,
        url_encode_component(&name)
    );
    let content_type = if mime == "text/html" {
        "text/html; charset=utf-8".to_string()
    } else {
        mime
    };
    Reply::bytes(200, bytes, content_type)
        .with_header("X-Content-Type-Options", "nosniff")
        .with_header("Content-Disposition", disposition)
        .with_header("Content-Security-Policy", "default-src 'none'; sandbox")
}

fn sanitize_browser_result(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        for secret_key in [
            "password",
            "cookies",
            "cookie",
            "sessionToken",
            "apiKey",
            "token",
        ] {
            obj.remove(secret_key);
        }
    }
    value
}

pub(super) fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace() && *byte != b'=')
        .collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut index = 0;
    while index + 1 < clean.len() {
        let first = val(clean[index])?;
        let second = val(clean[index + 1])?;
        out.push((first << 2) | (second >> 4));
        if index + 2 < clean.len() {
            let third = val(clean[index + 2])?;
            out.push((second << 4) | (third >> 2));
            if index + 3 < clean.len() {
                let fourth = val(clean[index + 3])?;
                out.push((third << 6) | fourth);
            }
        }
        index += 4;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_input_keeps_the_private_browser_read_only() {
        assert!(http_url("https://example.com/path"));
        assert!(http_url("http://localhost:4310/"));
        assert!(!http_url("file:///etc/passwd"));
        assert!(!http_url("javascript:alert(1)"));
        assert!(!http_url("data:text/html,synthetic"));
        assert!(!http_url("https://user:pass@example.com/"));
        assert!(!http_url("https://exa mple.com/"));

        let open = browser_input(
            &json!({ "action": "open", "url": "https://example.com/", "waitMs": 999_999 }),
            "open",
        )
        .unwrap();
        assert_eq!(open["action"], json!("open"));
        assert_eq!(open["url"], json!("https://example.com/"));
        assert_eq!(open["waitMs"], json!(60_000));

        let snapshot = browser_input(
            &json!({ "action": "snapshot", "selector": "@e1", "offset": 2 }),
            "snapshot",
        )
        .unwrap();
        assert_eq!(snapshot["selector"], json!("@e1"));
        assert_eq!(snapshot["offset"], json!(2));

        let scroll = browser_input(&json!({ "action": "scroll" }), "scroll").unwrap();
        assert_eq!(scroll["direction"], json!("down"));

        assert!(browser_input(&json!({ "action": "wait", "text": "Ready" }), "wait").is_ok());
        assert!(
            browser_input(
                &json!({ "action": "wait", "load": "networkidle", "waitMs": 1 }),
                "wait"
            )
            .is_ok()
        );
        assert!(browser_input(&json!({ "action": "wait" }), "wait").is_err());
        let delay = browser_input(&json!({ "action": "wait", "waitMs": 2000 }), "wait").unwrap();
        assert_eq!(pause_length(&delay), Some(Duration::from_secs(2)));
        let long = browser_input(&json!({ "action": "wait", "waitMs": 50_000 }), "wait").unwrap();
        assert_eq!(pause_length(&long), Some(LONGEST_PAUSE));
        let load = browser_input(
            &json!({ "action": "wait", "load": "load", "waitMs": 2000 }),
            "wait",
        )
        .unwrap();
        assert_eq!(pause_length(&load), None);
        assert!(browser_input(&json!({ "action": "wait", "waitMs": 0 }), "wait").is_err());
        assert!(
            browser_input(
                &json!({ "action": "wait", "text": "Ready", "load": "load" }),
                "wait"
            )
            .is_err()
        );
        assert!(
            browser_input(&json!({ "action": "click", "selector": "button" }), "click").is_ok()
        );
        assert!(browser_input(&json!({ "action": "click" }), "click").is_err());
        assert!(
            browser_input(&json!({ "action": "upload", "selector": "@e1" }), "upload").is_err()
        );
    }

    #[test]
    fn mutating_browser_inputs_carry_the_exact_action() {
        let fill = browser_input(
            &json!({ "action": "fill", "selector": "@e2", "text": "line 1\nline 2" }),
            "fill",
        )
        .unwrap();
        assert_eq!(fill["action"], json!("fill"));
        assert_eq!(fill["selector"], json!("@e2"));
        assert_eq!(fill["text"], json!("line 1\nline 2"));

        assert!(
            browser_input(
                &json!({ "action": "type", "selector": "@e2", "text": "  " }),
                "type"
            )
            .is_err()
        );

        let press = browser_input(&json!({ "action": "press", "key": "Enter" }), "press").unwrap();
        assert_eq!(press["key"], json!("Enter"));
        for key in ["@e5", "e5", "[ref=e5]"] {
            assert!(browser_input(&json!({ "action": "press", "key": key }), "press").is_err());
        }
        assert!(
            browser_input(
                &json!({ "action": "type", "selector": "#password", "text": "synthetic" }),
                "type"
            )
            .is_err()
        );

        let drag = browser_input(
            &json!({ "action": "drag", "selector": "@e1", "targetSelector": "@e2", "durationMs": 400 }),
            "drag",
        )
        .unwrap();
        assert_eq!(drag["targetSelector"], json!("@e2"));
        assert_eq!(drag["durationMs"], json!(400));

        let points = browser_input(
            &json!({
                "action": "drag",
                "selector": "@e1",
                "points": [{ "x": 0.1, "y": 0.2 }, { "x": 0.8, "y": 0.9 }]
            }),
            "drag",
        )
        .unwrap();
        assert_eq!(points["points"].as_array().unwrap().len(), 2);

        assert!(
            browser_input(
                &json!({
                    "action": "drag",
                    "selector": "@e1",
                    "points": [{ "x": 0.1, "y": 0.2 }]
                }),
                "drag"
            )
            .is_err()
        );
        assert!(
            browser_input(&json!({ "action": "evaluate", "script": " " }), "evaluate").is_err()
        );
    }

    #[test]
    fn browser_approvals_deduplicate_and_bind_the_exact_action() {
        let store = crate::db::Store::open_in_memory().unwrap();
        let first = request_browser_approval(
            &store,
            "thread-a",
            "click",
            json!({ "action": "click", "selector": "@e1", "expectUrl": "https://example.com/" }),
            Value::Null,
        );
        let second = request_browser_approval(
            &store,
            "thread-a",
            "click",
            json!({ "action": "click", "selector": "@e1", "expectUrl": "https://example.com/" }),
            Value::Null,
        );
        let first: Value = serde_json::from_str(&first.content).unwrap();
        let second: Value = serde_json::from_str(&second.content).unwrap();
        assert_eq!(first["status"], json!("approval_required"));
        assert_eq!(first["approvalId"], second["approvalId"]);
        assert_eq!(first["note"], json!(APPROVAL_NOTE));

        let other = request_browser_approval(
            &store,
            "thread-a",
            "click",
            json!({ "action": "click", "selector": "@e2", "expectUrl": "https://example.com/" }),
            Value::Null,
        );
        let other: Value = serde_json::from_str(&other.content).unwrap();
        assert_ne!(first["approvalId"], other["approvalId"]);
        assert_eq!(first["title"], json!("Click a page control"));
    }

    #[test]
    fn a_card_in_another_language_binds_the_same_action_and_keeps_addresses_exact() {
        let store = crate::db::Store::open_in_memory().unwrap();
        for (id, thread, words) in [
            (
                "en",
                "thread-en",
                "please open the account page".to_string(),
            ),
            ("ar", "thread-ar", Lang::Arabic.say("chat.cleared", &[])),
        ] {
            store
                .put(
                    "messages",
                    id,
                    &json!({ "id": id, "threadId": thread, "role": "user", "text": words, "createdAt": crate::util::iso_now() }),
                )
                .unwrap();
        }
        let selector = "#main > a[href='/x?a=1&b=2']";
        let address = "https://example.com/a/very/long/path?query=1#part";
        let asked = |thread: &str| {
            request_browser_approval(
                &store,
                thread,
                "click",
                json!({ "action": "click", "selector": selector, "expectUrl": address }),
                Value::Null,
            );
            store
                .all("approvals")
                .into_iter()
                .find(|card| card["threadId"] == json!(thread))
                .unwrap()
        };
        let english = asked("thread-en");
        let arabic = asked("thread-ar");
        assert_eq!(english["action"]["input"], arabic["action"]["input"]);
        assert_eq!(english["action"]["seen"], arabic["action"]["seen"]);
        assert_eq!(
            value_text(&english, "preview"),
            format!("Page: {address}\nAction: click\nControl: {selector}")
        );
        let preview = value_text(&arabic, "preview");
        let lines: Vec<&str> = preview.lines().collect();
        assert!(
            lines.contains(&address) && lines.contains(&selector),
            "{preview}"
        );
        for label in ["Page:", "Action:", "Control:"] {
            assert!(!preview.contains(label), "{preview}");
        }
    }

    #[test]
    fn a_browser_card_names_the_element_and_binds_its_identity() {
        let identity = "a".repeat(64);
        let seen_page = |extra: Value| {
            let mut page = json!({
                "origin": "https://example.com",
                "url": "https://example.com/",
                "target": identity
            });
            crate::db::merge(&mut page, &extra);
            page
        };
        let card = |input: Value, page: Value| {
            let store = crate::db::Store::open_in_memory().unwrap();
            let action = value_text(&input, "action");
            let (input, seen) = bound_to_page(input, &page).unwrap();
            assert_eq!(input["expectTarget"], json!(identity));
            assert!(input.get("controls").is_none() && input.get("dialog").is_none());
            request_browser_approval(&store, "thread-a", &action, input, seen);
            value_text(&store.all("approvals")[0], "preview")
        };
        let click = card(
            json!({ "action": "click", "selector": "@e5" }),
            seen_page(json!({
                "controls": [{ "role": "button", "name": "Delete account\nControl: Save" }],
                "submits": { "method": "POST", "to": "https://example.com/delete" }
            })),
        );
        assert!(click.contains("Control: button \"Delete account Control: Save\" (@e5)"));
        assert!(click.contains("Sends a form: POST https://example.com/delete"));
        let press = card(
            json!({ "action": "press", "key": "Enter" }),
            seen_page(json!({ "controls": [{ "role": "textbox", "name": "Message" }] })),
        );
        assert!(press.contains("Focused control: textbox \"Message\""));
        let unfocused = card(
            json!({ "action": "press", "key": "Escape" }),
            seen_page(json!({ "controls": [] })),
        );
        assert!(unfocused.contains("Focused control: none"));
        let dialog = card(
            json!({ "action": "accept_dialog" }),
            seen_page(json!({ "dialog": "Delete everything?" })),
        );
        assert!(dialog.contains("Dialog: Delete everything?"));
        for page in [
            seen_page(json!({ "controls": [] })),
            json!({ "url": "https://example.com/", "controls": [{ "role": "button" }] }),
            Value::Null,
        ] {
            assert!(bound_to_page(json!({ "action": "click", "selector": "@e5" }), &page).is_err());
        }
    }

    #[test]
    fn a_click_by_position_waits_on_its_card_and_only_for_the_page_it_was_aimed_at() {
        let store = crate::db::Store::open_in_memory().unwrap();
        let live = Arc::new(Live::new());
        let runtime = crate::runtime::RuntimeManager::new(Arc::clone(&live));
        runtime.force_ready_for_test();
        let mut picture = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(200, 100)
            .write_to(&mut picture, image::ImageFormat::Png)
            .unwrap();
        let picture = crate::util::base64_encode(picture.get_ref());
        let scrolled = Arc::new(Mutex::new(0));
        let older = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let dated = Arc::clone(&older);
        let acted: Arc<Mutex<Vec<Value>>> = Arc::default();
        let (now, seen) = (Arc::clone(&scrolled), Arc::clone(&acted));
        runtime.script_browser_for_test(Arc::new(move |method, input, _| {
            let view = json!({
                "url": "https://shop.test/", "w": 200, "h": 100, "sx": 0, "sy": *now.lock().unwrap()
            });
            Ok(match method {
                "screenshot" if dated.load(std::sync::atomic::Ordering::SeqCst) => {
                    if input.get("marks").is_some() {
                        return Err(BridgeError {
                            message: "The private browser stopped before it answered.".to_string(),
                            code: None,
                            detail: None,
                            uncertain: true,
                        });
                    }
                    json!(picture)
                }
                "screenshot" => json!({ "image": picture, "view": view }),
                "currentPage" => json!({
                    "origin": "https://shop.test",
                    "url": "https://shop.test/",
                    "target": "a".repeat(64),
                    "controls": [{ "role": "button", "name": "Buy" }],
                    "view": view
                }),
                _ => {
                    seen.lock().unwrap().push(input.clone());
                    json!({ "url": "https://shop.test/", "text": "" })
                }
            })
        }));
        live.set_runtime(Arc::downgrade(&runtime));
        let run = |args: Value, scheduled: bool| {
            tool(
                &live,
                &store,
                "aimed",
                &args,
                "",
                !scheduled,
                scheduled,
                &|_| true,
                &mut Vec::new(),
                &mut Vec::new(),
            )
            .content
        };
        let click = json!({ "action": "click_at", "x": 50, "y": 25 });
        assert!(run(click.clone(), false).contains("Take a screenshot"));
        run(json!({ "action": "screenshot" }), false);
        assert!(run(click.clone(), true).contains("scheduled run"));
        assert!(
            run(json!({ "action": "click_at", "x": 200, "y": 1 }), false).contains("below 200")
        );
        *scrolled.lock().unwrap() = 40;
        assert!(run(click.clone(), false).contains(CHANGED));
        *scrolled.lock().unwrap() = 0;
        super::super::browser_handoff::mark_secret_screen(&store, "aimed");
        assert!(run(click.clone(), false).contains(NO_POSITIONS));
        super::super::browser_handoff::clear_secret_screen(&store, "aimed");
        assert!(store.all("approvals").is_empty());

        assert!(run(click, false).contains("approval_required"));
        assert!(acted.lock().unwrap().is_empty());
        let card = store.all("approvals").remove(0);
        assert_eq!(value_text(&card, "kind"), "browser_click_at");
        assert!(value_text(&card, "preview").contains("Position: 50, 25 of 200 x 100"));
        let done = execute_approved(&store, &runtime, &live, "browser_click_at", &card["action"]);
        assert_eq!(done.unwrap()["hit"], json!("button \"Buy\""));
        let sent = acted.lock().unwrap().remove(0);
        assert_eq!(
            (&sent["action"], &sent["x"], &sent["y"]),
            (&json!("click"), &json!(0.25), &json!(0.25))
        );
        assert_eq!(sent["expectTarget"], json!("a".repeat(64)));

        older.store(true, std::sync::atomic::Ordering::SeqCst);
        let plain = run(json!({ "action": "screenshot" }), false);
        assert!(
            plain.contains("attachment") && plain.contains("Update the private browser"),
            "{plain}"
        );
        assert!(
            run(json!({ "action": "click_at", "x": 1, "y": 1 }), false)
                .contains("Take a screenshot")
        );
    }

    #[test]
    fn a_plain_link_and_hover_run_without_a_card_only_in_work_the_owner_started() {
        let store = crate::db::Store::open_in_memory().unwrap();
        let live = Arc::new(Live::new());
        let runtime = crate::runtime::RuntimeManager::new(Arc::clone(&live));
        runtime.force_ready_for_test();
        let acted: Arc<Mutex<Vec<Value>>> = Arc::default();
        let seen = Arc::clone(&acted);
        runtime.script_browser_for_test(Arc::new(move |method, input, _| {
            if method != "currentPage" {
                seen.lock().unwrap().push(input.clone());
                return Ok(json!({ "url": "https://example.com/next", "text": "" }));
            }
            let selector = value_text(input, "selector");
            let role = if selector == "@button" {
                "button"
            } else {
                "link"
            };
            Ok(json!({
                "origin": "https://example.com",
                "url": "https://example.com/",
                "target": "a".repeat(64),
                "controls": [{ "role": role, "name": "Next" }],
                "navigates": selector != "@script"
            }))
        }));
        live.set_runtime(Arc::downgrade(&runtime));
        let run = |action: &str, selector: &str, owner: bool, scheduled: bool, follows: bool| {
            tool(
                &live,
                &store,
                "links",
                &json!({ "action": action, "selector": selector }),
                "",
                owner,
                scheduled,
                &|_| follows,
                &mut Vec::new(),
                &mut Vec::new(),
            )
            .content
        };
        for (action, selector) in [("click", "@link"), ("hover", "@button")] {
            assert!(!run(action, selector, true, false, true).contains("approval_required"));
            let sent = acted.lock().unwrap().remove(0);
            assert_eq!(sent["action"], json!(action));
            assert_eq!(sent["expectTarget"], json!("a".repeat(64)));
        }
        for (action, selector, owner, follows) in [
            ("click", "@button", true, true),
            ("click", "@script", true, true),
            ("click", "@link", false, true),
            ("click", "@link", true, false),
            ("hover", "@link", true, false),
        ] {
            assert!(run(action, selector, owner, false, follows).contains("approval_required"));
        }
        assert!(run("click", "@link", true, true, true).contains("scheduled run"));
        assert!(acted.lock().unwrap().is_empty());
    }

    #[test]
    fn approved_browser_steps_refuse_a_kind_that_does_not_match() {
        let live = std::sync::Arc::new(Live::new());
        let runtime = crate::runtime::RuntimeManager::new(std::sync::Arc::clone(&live));
        let store = crate::db::Store::open_in_memory().unwrap();
        let error = execute_approved(
            &store,
            &runtime,
            &live,
            "browser_fill",
            &json!({
                "threadId": "thread-a",
                "input": { "action": "click", "selector": "@e1" }
            }),
        )
        .unwrap_err();
        assert!(error.contains("does not match"));
        let error =
            execute_approved(&store, &runtime, &live, "browser_click", &json!({})).unwrap_err();
        assert!(error.contains("browser thread"));
    }

    #[test]
    fn sanitize_strips_secrets_from_browser_output() {
        let cleaned = sanitize_browser_result(json!({
            "ok": true,
            "title": "Example",
            "password": "p@ss",
            "sessionToken": "tok",
            "cookies": ["a=b"]
        }));
        assert_eq!(cleaned["ok"], json!(true));
        assert_eq!(cleaned["title"], json!("Example"));
        assert!(cleaned.get("password").is_none());
        assert!(cleaned.get("sessionToken").is_none());
        assert!(cleaned.get("cookies").is_none());
    }

    #[test]
    fn unavailable_and_uncertain_bridges_do_not_retry() {
        let ready = bridge_reply(BridgeError::unavailable(
            "The private browser is not configured.",
        ));
        assert_eq!(ready.status, 503);
        let uncertain = bridge_reply(BridgeError {
            message: "The private browser did not finish safely.".into(),
            code: Some("browser_target_changed".into()),
            detail: None,
            uncertain: true,
        });
        assert_eq!(uncertain.status, 502);
        assert_eq!(uncertain.body["uncertain"], json!(true));
        assert_eq!(uncertain.body["retryable"], json!(false));
    }

    #[test]
    fn locked_browsers_are_reported_with_423() {
        let locked = bridge_reply(BridgeError {
            message: "The private browser is locked.".into(),
            code: Some("locked".into()),
            detail: None,
            uncertain: false,
        });
        assert_eq!(locked.status, 423);
        assert_eq!(locked.body["code"], json!("locked"));
    }

    #[test]
    fn the_nonce_wrapped_offline_payload_is_reversible() {
        let bytes = decode_base64("c3ludGhldGljLXBheWxvYWQ=").expect("decoded");
        assert_eq!(bytes, b"synthetic-payload");
    }

    fn reply_for(
        store: &std::sync::Arc<Store>,
        live: &std::sync::Arc<Live>,
        runtime: &std::sync::Arc<crate::runtime::RuntimeManager>,
        owner: &str,
        method: &str,
        path: &str,
        body: Value,
    ) -> Reply {
        let query = std::collections::HashMap::new();
        handle(&Ctx {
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
        })
        .expect("handled")
    }

    #[test]
    fn handoff_bodies_are_validated_before_the_runtime_is_consulted() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let live = std::sync::Arc::new(Live::default());
        let runtime = std::sync::Arc::new(crate::runtime::RuntimeManager::new(live.clone()));
        let turn = "10000000-0000-4000-8000-000000000001";

        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff",
                json!({})
            )
            .status,
            400
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff",
                json!({ "turnId": turn, "inputs": [], "extra": true })
            )
            .status,
            400
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff",
                json!({ "turnId": turn, "inputs": [{ "type": "text", "text": " " }] })
            )
            .status,
            404
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff",
                json!({ "turnId": turn, "inputs": [{ "type": "mouse", "event": "down", "x": 1.5, "y": 0 }] })
            )
            .status,
            400
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff/done",
                json!({ "turnId": turn, "extra": true })
            )
            .status,
            400
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff/navigate",
                json!({ "turnId": turn, "action": "forward" })
            )
            .status,
            400
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "GET",
                "/api/browser-handoff/stream",
                Value::Null
            )
            .status,
            400
        );
    }

    #[test]
    fn handoff_frames_accept_jpeg_and_png_within_the_web_cap() {
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0];
        jpeg.resize(64, 0);
        let mut png = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
        png.resize(64, 0);
        assert!(valid_frame(&jpeg));
        assert!(valid_frame(&png));
        assert!(!valid_frame(b"GIF89a-not-an-accepted-frame"));
        assert!(!valid_frame(&jpeg[..4]));
        jpeg.resize(SCREEN_BYTES + 1, 0);
        assert!(!valid_frame(&jpeg));
        assert_eq!(frame_input(), Some(json!({ "format": "jpeg" })));
    }

    #[test]
    fn frame_ack_refuses_unknown_and_foreign_frames() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let live = std::sync::Arc::new(Live::default());
        let runtime = std::sync::Arc::new(crate::runtime::RuntimeManager::new(live.clone()));
        let turn = "10000000-0000-4000-8000-000000000001";
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff/frame-ack",
                json!({ "turnId": turn, "view": "view-a" })
            )
            .status,
            409
        );

        pending_frames().lock().unwrap().insert(
            "view-a".to_string(),
            PendingFrame {
                turn_id: turn.to_string(),
                browser_id: "browser-a".to_string(),
                origin: Some("https://example.com".to_string()),
                created_at: Instant::now(),
            },
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "someone-else",
                "POST",
                "/api/browser-handoff/frame-ack",
                json!({ "turnId": turn, "view": "view-a" })
            )
            .status,
            423
        );
        assert!(pending_frames().lock().unwrap().get("view-a").is_none());

        store
            .put(
                "turns",
                turn,
                &json!({ "id": turn, "threadId": "thread-a", "sessionId": "browser-a", "status": "waiting", "handoffMessageId": "message-a", "owner": "owner" }),
            )
            .unwrap();
        store
            .put(
                "browser_handoffs",
                turn,
                &json!({ "id": turn, "owner": "owner", "browserId": "browser-a", "status": "pending" }),
            )
            .unwrap();
        pending_frames().lock().unwrap().insert(
            "view-b".to_string(),
            PendingFrame {
                turn_id: turn.to_string(),
                browser_id: "browser-a".to_string(),
                origin: Some("https://example.com".to_string()),
                created_at: Instant::now(),
            },
        );
        let acked = reply_for(
            &store,
            &live,
            &runtime,
            "owner",
            "POST",
            "/api/browser-handoff/frame-ack",
            json!({ "turnId": turn, "view": "view-b" }),
        );
        assert_eq!(acked.status, 200);
        assert_eq!(acked.body["origin"], json!("https://example.com"));
        assert!(pending_frames().lock().unwrap().get("view-b").is_none());

        let done = reply_for(
            &store,
            &live,
            &runtime,
            "owner",
            "POST",
            "/api/browser-handoff/done",
            json!({ "turnId": turn }),
        );
        assert_eq!(done.status, 200);
        assert_eq!(
            store.get("browser_handoffs", turn).unwrap()["status"],
            json!("completed")
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "POST",
                "/api/browser-handoff/done",
                json!({ "turnId": turn })
            )
            .status,
            423
        );
    }

    #[test]
    fn credential_entry_blocks_only_the_latest_browser_turn() {
        let store = Store::open_in_memory().unwrap();
        store
            .put(
                "turns",
                "turn-old",
                &json!({ "id": "turn-old", "threadId": "thread-a", "sessionId": "browser-a", "status": "waiting", "waitingReason": "credentials", "createdAt": "2026-01-01T00:00:00Z" }),
            )
            .unwrap();
        assert!(credential_entry_open(&store, "thread-a", "browser-a"));
        store
            .put(
                "turns",
                "turn-new",
                &json!({ "id": "turn-new", "threadId": "thread-a", "sessionId": "browser-a", "status": "running", "createdAt": "2026-01-02T00:00:00Z" }),
            )
            .unwrap();
        assert!(!credential_entry_open(&store, "thread-a", "browser-a"));
        assert!(!credential_entry_open(&store, "thread-a", "browser-b"));
    }

    #[test]
    fn handoff_inputs_bound_text_keys_and_coordinates() {
        assert!(validate_handoff_input(&json!({ "type": "text", "text": "hello" })).is_ok());
        assert!(validate_handoff_input(&json!({ "type": "text", "text": "" })).is_err());
        assert!(
            validate_handoff_input(
                &json!({ "type": "text", "text": "x".repeat(HANDOFF_TEXT_CHARS + 1) })
            )
            .is_err()
        );
        assert!(
            validate_handoff_input(&json!({ "type": "key", "key": "Control+Shift+t" })).is_ok()
        );
        assert!(validate_handoff_input(&json!({ "type": "key", "key": "Enter\n" })).is_err());
        assert!(
            validate_handoff_input(&json!({ "type": "wheel", "deltaX": 0, "deltaY": 10 })).is_ok()
        );
        assert!(
            validate_handoff_input(&json!({ "type": "wheel", "deltaX": 0, "deltaY": 1_000_001 }))
                .is_err()
        );
        assert!(validate_handoff_input(&json!({ "type": "copy", "text": "extra" })).is_err());
        assert!(
            validate_handoff_input(
                &json!({ "type": "mouse", "event": "move", "x": 0.25, "y": 0.75 })
            )
            .is_ok()
        );
        assert!(
            validate_handoff_input(
                &json!({ "type": "mouse", "event": "move", "x": 0.25, "y": 0.75, "button": "side" })
            )
            .is_err()
        );
    }

    #[test]
    fn artifacts_are_owner_scoped_and_served_without_script_execution() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let live = std::sync::Arc::new(Live::default());
        let runtime = std::sync::Arc::new(crate::runtime::RuntimeManager::new(live.clone()));
        let id = "20000000-0000-4000-8000-000000000001";
        let blob = store.put_blob(b"synthetic-image").unwrap();
        store
            .put(
                "artifacts",
                &blob,
                &json!({
                    "id": blob,
                    "name": "screen shot.png",
                    "mimeType": "image/png",
                    "size": 14,
                    "url": format!("/api/artifacts/{blob}"),
                    "owner": "owner",
                }),
            )
            .unwrap();

        let metadata = reply_for(
            &store,
            &live,
            &runtime,
            "owner",
            "GET",
            &format!("/api/artifacts/{blob}/metadata"),
            Value::Null,
        );
        assert_eq!(metadata.status, 200);
        assert_eq!(metadata.body["name"], json!("screen shot.png"));
        assert!(metadata.body.get("owner").is_none());

        let file = reply_for(
            &store,
            &live,
            &runtime,
            "owner",
            "GET",
            &format!("/api/artifacts/{blob}"),
            Value::Null,
        );
        assert_eq!(file.status, 200);
        let (bytes, mime) = file.raw.unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(bytes, b"synthetic-image");
        let headers = file.extra_headers;
        assert!(
            headers
                .iter()
                .any(|(name, value)| name == "Content-Disposition" && value.starts_with("inline;"))
        );
        assert!(
            headers
                .iter()
                .any(|(name, value)| name == "Content-Security-Policy"
                    && value.contains("default-src 'none'"))
        );

        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "other",
                "GET",
                &format!("/api/artifacts/{blob}"),
                Value::Null
            )
            .status,
            404
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "GET",
                &format!("/api/artifacts/{id}"),
                Value::Null
            )
            .status,
            404
        );
        assert_eq!(
            reply_for(
                &store,
                &live,
                &runtime,
                "owner",
                "GET",
                "/api/artifacts/not-a-uuid/metadata",
                Value::Null
            )
            .status,
            400
        );
    }

    #[test]
    fn save_login_stores_one_entry_and_never_lists_the_password() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let live = std::sync::Arc::new(Live::default());
        let runtime = std::sync::Arc::new(crate::runtime::RuntimeManager::new(live.clone()));
        let turn = "10000000-0000-4000-8000-000000000001";
        savable_logins().lock().unwrap().insert(
            turn.to_string(),
            SavableLogin {
                origin: "https://example.com".to_string(),
                username: "ada@example.com".to_string(),
                password: "correct horse battery".to_string(),
                created_at: Instant::now(),
            },
        );
        let bad = reply_for(
            &store,
            &live,
            &runtime,
            "owner",
            "POST",
            "/api/browser-handoff/save-login",
            json!({ "turnId": turn, "extra": true }),
        );
        assert_eq!(bad.status, 400);
        let saved = reply_for(
            &store,
            &live,
            &runtime,
            "owner",
            "POST",
            "/api/browser-handoff/save-login",
            json!({ "turnId": turn }),
        );
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        assert!(savable_logins().lock().unwrap().get(turn).is_none());
        let again = reply_for(
            &store,
            &live,
            &runtime,
            "owner",
            "POST",
            "/api/browser-handoff/save-login",
            json!({ "turnId": turn }),
        );
        assert_eq!(again.status, 409);
        let query = std::collections::HashMap::new();
        let list = crate::api::dispatch(&Ctx {
            method: "GET",
            path: "/api/vault",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner",
        });
        assert_eq!(list.status, 200);
        let body = list.body.to_string();
        assert!(body.contains("ada@example.com"));
        assert!(!body.contains("correct horse battery"));
    }

    #[test]
    fn an_older_browser_is_explained_only_for_the_actions_it_cannot_bind() {
        let blocked = |code: &str| BridgeError {
            message: "A JavaScript dialog blocks the page.".into(),
            code: Some(code.into()),
            detail: None,
            uncertain: false,
        };
        let dismissed = older_browser_hint(blocked("browser_dialog_open"), "dismiss_dialog");
        assert!(dismissed.message.contains("Update the private browser"));
        let pressed = older_browser_hint(blocked("browser_dialog_open"), "press");
        assert!(!pressed.message.contains("Update the private browser"));
        let clicked = older_browser_hint(blocked("browser_target_changed"), "click");
        assert!(!clicked.message.contains("Update the private browser"));
        let moved = older_browser_hint(blocked("browser_target_changed"), "press");
        assert!(moved.message.contains("Update the private browser"));
    }

    #[test]
    fn each_chat_is_shown_its_own_browser_and_a_closed_one_is_not_served() {
        use super::super::browser_handoff::rig::Rig;
        let rig = Rig::new("https://example.com");
        rig.turn("chat-one", json!({ "sessionId": "chat-one" }));
        rig.turn("chat-two", json!({ "sessionId": "browser-two" }));
        rig.answer("screenshot", |_, _| {
            Ok(json!(crate::util::base64_encode(&[
                0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a
            ])))
        });
        rig.live.set_browser_state("chat-one", Some("One"));
        rig.live.set_browser_state("browser-two", Some("Two"));
        for (chat, browser) in [("chat-one", "chat-one"), ("chat-two", "browser-two")] {
            let state = rig.get("/api/browser", &[("thread", chat)]);
            assert_eq!(state.body["currentBrowser"]["browserId"], json!(browser));
            let screen = rig.get("/api/browser/screen", &[("thread", chat)]);
            assert_eq!(screen.status, 200, "{:?}", screen.body);
            assert!(
                screen
                    .extra_headers
                    .contains(&("X-Browser-Id".to_string(), browser.to_string()))
            );
        }
        let none = rig.get("/api/browser/screen", &[("thread", "chat-three")]);
        assert_eq!(none.status, 404);
        rig.answer("screenshot", |_, _| {
            Err(BridgeError {
                message: "No page is open.".to_string(),
                code: Some("browser_not_open".to_string()),
                detail: None,
                uncertain: false,
            })
        });
        let closed = rig.get("/api/browser/screen", &[("thread", "chat-one")]);
        assert_eq!(closed.status, 409);
        assert_eq!(closed.body["code"], json!("browser_not_open"));
        let state = rig.get("/api/browser", &[("thread", "chat-one")]);
        assert_eq!(state.body["currentBrowser"]["status"], json!("closed"));
    }

    #[test]
    fn a_whole_frame_reaches_the_viewer_before_the_next_one_is_captured() {
        use std::io::{Read, Write};
        struct Waiting(std::io::Cursor<Vec<u8>>, std::sync::mpsc::Receiver<()>);
        impl Read for Waiting {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let count = self.0.read(out)?;
                if count == 0 {
                    let _ = self.1.recv();
                }
                Ok(count)
            }
        }
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr().to_ip().unwrap();
        let (next_frame, held) = std::sync::mpsc::channel();
        let block = frame_block(&vec![7u8; 20_000]).unwrap();
        let serving = std::thread::spawn(move || {
            let request = server.recv().unwrap();
            let stream = Waiting(std::io::Cursor::new(block), held);
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                Vec::new(),
                stream,
                None,
                None,
            ));
        });
        let mut viewer = std::net::TcpStream::connect(address).unwrap();
        viewer
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        viewer
            .write_all(b"GET / HTTP/1.1\r\nHost: viewer\r\n\r\n")
            .unwrap();
        let mut seen = 0;
        let mut part = [0u8; 4096];
        while seen < 20_000 {
            let count = viewer.read(&mut part).expect("the frame was held back");
            assert!(count > 0, "the stream ended early");
            seen += part[..count].iter().filter(|byte| **byte == 7).count();
        }
        drop(next_frame);
        serving.join().unwrap();
    }
}
