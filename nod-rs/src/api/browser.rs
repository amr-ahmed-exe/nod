use super::computer_use::{TrustCheckInput, TrustGuard};
use super::{Ctx, Reply};
use crate::db::Store;
use crate::llm::ToolExecResult;
use crate::runtime::browser_bridge::BridgeError;
use crate::runtime::errors::Redactor;
use crate::runtime::storage;
use crate::server::Live;
use serde_json::{Value, json};
use std::time::Duration;

const ACTION_TIMEOUT: Duration = Duration::from_secs(30);
const READING_TIMEOUT: Duration = Duration::from_secs(10);
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(12);
const SNAPSHOT_CHARS: usize = 40_000;
const SCREEN_BYTES: usize = 16 * 1024 * 1024;
pub const TOOL_ACTIONS: &[&str] = &[
    "open",
    "snapshot",
    "click",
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
];

const MUTATING_ACTIONS: &[&str] = &[
    "click",
    "fill",
    "type",
    "press",
    "select",
    "check",
    "uncheck",
    "hover",
    "drag",
    "evaluate",
    "accept_dialog",
    "dismiss_dialog",
];

const APPROVAL_NOTE: &str = "Approve one attempt with these exact arguments. If the page changed, Nod will not retry it. Inspect the page again afterwards.";

/// Handles `/api/browser` and `/api/browser-handoff` routes strictly against live runtime health.
pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if path == "/api/browser" && method == "GET" {
        return Some(status(ctx));
    }
    if path == "/api/browser/screen" && method == "GET" {
        return Some(screenshot(ctx));
    }
    if path == "/api/browser/action" && method == "POST" {
        return Some(action(ctx));
    }
    if path == "/api/browser-handoff" && method == "POST" {
        return Some(handoff_request(ctx));
    }
    if path == "/api/browser-handoff/complete" && method == "POST" {
        return Some(handoff_complete(ctx));
    }
    if path.starts_with("/api/browser") || path.starts_with("/api/browser-handoff") {
        return Some(Reply::json(
            501,
            json!({
                "error": "This private browser operation is not available yet.",
                "status": "setup_required",
                "ready": false
            }),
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

fn bridge_reply(error: BridgeError) -> Reply {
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
    Reply::ok(json!({
        "currentBrowser": ctx.live.browser_state(),
    }))
}

fn screenshot(ctx: &Ctx) -> Reply {
    if !ctx.runtime.browser_ready() {
        return unready_reply(ctx);
    }
    let Some(thread) = requested_thread(ctx) else {
        return Reply::error(404, "No browser view is available yet.");
    };
    match ctx
        .runtime
        .browser_request(&thread, "screenshot", None, SCREENSHOT_TIMEOUT)
    {
        Ok(Value::Null) => Reply::error(404, "No browser view is available yet."),
        Ok(Value::String(encoded)) => match decode_base64(&encoded) {
            Some(bytes) if !bytes.is_empty() => {
                ctx.live.set_browser_thread(&thread);
                Reply::bytes(200, bytes, "image/png".to_string())
                    .with_header("X-Screen-Captured-At", storage::now_iso())
                    .with_header("Cache-Control", "no-store")
            }
            _ => Reply::json(
                502,
                json!({ "error": "The private browser screen could not be read.", "status": "setup_required" }),
            ),
        },
        Ok(_) => Reply::json(
            502,
            json!({ "error": "The private browser screen had an unexpected shape.", "status": "setup_required" }),
        ),
        Err(error) => bridge_reply(error),
    }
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
    if MUTATING_ACTIONS.contains(&kind) {
        let bridge_input = match bind_mutation_to_page(ctx.runtime.as_ref(), &thread, bridge_input)
        {
            Ok(input) => input,
            Err(error) => return bridge_reply(error),
        };
        let card = request_browser_approval(ctx.store, &thread, kind, bridge_input);
        let body = serde_json::from_str(&card.content)
            .unwrap_or_else(|_| json!({ "error": card.content, "status": "approval_required" }));
        return Reply::json(403, body);
    }

    match ctx
        .runtime
        .browser_request(&thread, "act", Some(bridge_input), ACTION_TIMEOUT)
    {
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

fn tool_failure(message: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": message.into() }).to_string(),
        is_error: true,
    }
}

fn bridge_tool_failure(error: BridgeError) -> ToolExecResult {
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
    string_argument(args, "selector", 2000)?
        .ok_or_else(|| "That browser step needs a control or selector.".to_string())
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

fn http_url(value: &str) -> bool {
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

fn browser_input(args: &Value, action: &str) -> Result<Value, String> {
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
            let mut waiting = false;
            if let Some(text) = string_argument(args, "text", 2000)? {
                input.insert("text".to_string(), json!(text));
                waiting = true;
            }
            if let Some(url) = string_argument(args, "url", 8192)? {
                input.insert("url".to_string(), json!(url));
                waiting = true;
            }
            if let Some(load) = string_argument(args, "load", 32)? {
                if !matches!(load.as_str(), "load" | "domcontentloaded" | "networkidle") {
                    return Err("That page load state is not supported.".to_string());
                }
                input.insert("load".to_string(), json!(load));
                waiting = true;
            }
            if let Some(wait) = args.get("waitMs").and_then(Value::as_u64) {
                input.insert("waitMs".to_string(), json!(wait.min(60_000)));
            }
            if !waiting {
                return Err("Waiting needs page text, a URL or a load state.".to_string());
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

fn page_tool_result(result: Value) -> ToolExecResult {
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

fn scheduled_gate(scheduled: bool, action: &str) -> Result<(), String> {
    if scheduled && MUTATING_ACTIONS.contains(&action) {
        return Err(
            "A scheduled run cannot click, type or change a page. Ask the owner in chat."
                .to_string(),
        );
    }
    Ok(())
}

fn approval_title(action: &str) -> &'static str {
    match action {
        "click" => "Click a page control",
        "fill" => "Fill a page field",
        "type" => "Type on the page",
        "press" => "Press a page key",
        "select" => "Choose a page option",
        "check" => "Tick a page control",
        "uncheck" => "Clear a page control",
        "hover" => "Hover over a page control",
        "drag" => "Drag on the page",
        "evaluate" => "Run a page script",
        "accept_dialog" => "Accept a page dialog",
        "dismiss_dialog" => "Dismiss a page dialog",
        _ => "Change the page",
    }
}

fn approval_preview(action: &str, input: &Value) -> String {
    let mut lines = Vec::new();
    if let Some(url) = input
        .get("expectUrl")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        lines.push(format!("Page: {url}"));
    }
    lines.push(format!("Action: {action}"));
    for (label, key) in [
        ("Control", "selector"),
        ("Target", "targetSelector"),
        ("Text", "text"),
        ("Key", "key"),
        ("Script", "script"),
    ] {
        if let Some(value) = input.get(key).and_then(Value::as_str)
            && !value.is_empty()
        {
            lines.push(format!("{label}: {value}"));
        }
    }
    if let Some(points) = input.get("points").and_then(Value::as_array) {
        lines.push(format!(
            "Points: {}",
            points
                .iter()
                .filter_map(|point| {
                    Some(format!(
                        "({}, {})",
                        point.get("x")?.as_f64()?,
                        point.get("y")?.as_f64()?
                    ))
                })
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    lines.join("\n")
}

fn bind_mutation_to_page(
    runtime: &crate::runtime::RuntimeManager,
    thread: &str,
    mut input: Value,
) -> Result<Value, BridgeError> {
    let page = runtime.browser_request(thread, "currentPage", None, READING_TIMEOUT)?;
    let Some(page) = page.as_object() else {
        return Err(BridgeError::unavailable(
            "Open a page before asking the owner to change it.",
        ));
    };
    if let Some(input) = input.as_object_mut() {
        for (from, to) in [("origin", "expectOrigin"), ("url", "expectUrl")] {
            if let Some(value) = page.get(from).and_then(Value::as_str)
                && !value.is_empty()
            {
                input.insert(to.to_string(), json!(value));
            }
        }
    }
    Ok(input)
}

fn request_browser_approval(
    store: &Store,
    thread: &str,
    action: &str,
    input: Value,
) -> ToolExecResult {
    let title = approval_title(action).to_string();
    let page = input
        .get("expectUrl")
        .and_then(Value::as_str)
        .unwrap_or("the open page");
    let summary = format!(
        "Nod asks to run one browser step on {page}. Allow once runs this exact action; it does not retry if the page changed."
    );
    let preview = approval_preview(action, &input);
    match super::approvals::request_with_preview(
        store,
        thread,
        &format!("browser_{action}"),
        &title,
        &summary,
        json!({ "threadId": thread, "input": input }),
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

fn value_text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub fn execute_approved(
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
        .unwrap_or_default();
    if kind != format!("browser_{action_name}") {
        return Err("The approval does not match this browser action.".to_string());
    }
    live.set_browser_state(thread, None);
    match runtime.browser_request(thread, "act", Some(input), ACTION_TIMEOUT) {
        Ok(result) => {
            let url = value_text(&result, "url");
            Ok(json!({ "ok": true, "url": url }))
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
    scheduled: bool,
    attachments: &mut Vec<Value>,
    notes: &mut Vec<String>,
) -> ToolExecResult {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if !TOOL_ACTIONS.contains(&action) {
        return tool_failure(format!(
            "The private browser does not support that action. Use one of: {}.",
            TOOL_ACTIONS.join(", ")
        ));
    }
    if let Err(error) = scheduled_gate(scheduled, action) {
        return tool_failure(error);
    }
    let Some(runtime) = live.runtime() else {
        return tool_failure("The private computer is not ready yet.");
    };
    if !runtime.browser_ready() {
        return tool_failure("The private browser is not ready yet.");
    }
    let title = prompt_title(owner_prompt);

    if action == "screenshot" {
        let result = match runtime.browser_request(thread, "screenshot", None, SCREENSHOT_TIMEOUT) {
            Ok(value) => value,
            Err(error) => return bridge_tool_failure(error),
        };
        let Some(encoded) = result.as_str() else {
            return tool_failure("The private browser is not showing a page yet.");
        };
        let Some(bytes) = decode_base64(encoded) else {
            return tool_failure("The private browser screen could not be read.");
        };
        if bytes.is_empty() || bytes.len() > SCREEN_BYTES {
            return tool_failure("The private browser screen had an unexpected size.");
        }
        if !bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
            return tool_failure("The private browser screen was not a PNG image.");
        }
        let id = match store.put_blob(&bytes) {
            Ok(id) => id,
            Err(error) => {
                return tool_failure(format!("The screenshot could not be saved: {error}"));
            }
        };
        let name = format!("browser-{}.png", storage::random_hex(4));
        let artifact = json!({
            "id": id,
            "name": name,
            "mimeType": "image/png",
            "size": bytes.len(),
            "url": format!("/api/artifacts/{id}"),
            "threadId": thread,
        });
        if let Err(error) = store.put("artifacts", &id, &artifact) {
            return tool_failure(format!("The screenshot could not be saved: {error}"));
        }
        live.set_browser_state(thread, Some(&title));
        attachments.push(artifact.clone());
        notes.push("Captured the private browser screen".to_string());
        return ToolExecResult {
            content: json!({ "ok": true, "attachment": artifact }).to_string(),
            is_error: false,
        };
    }

    let input = match browser_input(args, action) {
        Ok(input) => input,
        Err(error) => return tool_failure(error),
    };
    let check = TrustCheckInput {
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
    };
    if let Some(reason) = TrustGuard::deny_reason(store, &check) {
        return tool_failure(reason);
    }

    if MUTATING_ACTIONS.contains(&action) {
        let input = match bind_mutation_to_page(runtime.as_ref(), thread, input) {
            Ok(input) => input,
            Err(error) => return bridge_tool_failure(error),
        };
        live.set_browser_state(thread, Some(&title));
        return request_browser_approval(store, thread, action, input);
    }

    match runtime.browser_request(thread, "act", Some(input), ACTION_TIMEOUT) {
        Ok(result) => {
            live.set_browser_state(thread, Some(&title));
            page_tool_result(result)
        }
        Err(error) => bridge_tool_failure(error),
    }
}

fn handoff_request(ctx: &Ctx) -> Reply {
    if !ctx.runtime.browser_ready() {
        return unready_reply(ctx);
    }
    let reason = ctx
        .body
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("Manual confirmation required");
    let id = storage::random_hex(12);
    let record = json!({
        "id": id,
        "owner": ctx.owner,
        "reason": reason,
        "status": "pending",
        "createdAt": storage::now_iso()
    });
    ctx.store.put("browser_handoffs", &id, &record).ok();
    Reply::ok(record)
}

fn handoff_complete(ctx: &Ctx) -> Reply {
    let Some(id) = ctx.body.get("id").and_then(Value::as_str) else {
        return Reply::error(400, "Missing browser handoff id.");
    };
    let Some(mut existing) = ctx.store.get("browser_handoffs", id) else {
        return Reply::error(404, "Browser handoff request not found.");
    };
    if existing.get("owner").and_then(Value::as_str) != Some(ctx.owner) {
        return Reply::error(403, "Handoff request belongs to a different owner.");
    }
    if let Some(obj) = existing.as_object_mut() {
        obj.insert("status".to_string(), json!("completed"));
        obj.insert("completedAt".to_string(), json!(storage::now_iso()));
    }
    if let Err(err) = ctx.store.put("browser_handoffs", id, &existing) {
        return Reply::error(500, format!("Could not update handoff: {err}"));
    }
    Reply::ok(existing)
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

fn decode_base64(input: &str) -> Option<Vec<u8>> {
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
        assert!(scheduled_gate(true, "click").is_err());
        assert!(scheduled_gate(true, "snapshot").is_ok());
        assert!(scheduled_gate(false, "click").is_ok());
    }

    #[test]
    fn browser_approvals_deduplicate_and_bind_the_exact_action() {
        let store = crate::db::Store::open_in_memory().unwrap();
        let first = request_browser_approval(
            &store,
            "thread-a",
            "click",
            json!({ "action": "click", "selector": "@e1", "expectUrl": "https://example.com/" }),
        );
        let second = request_browser_approval(
            &store,
            "thread-a",
            "click",
            json!({ "action": "click", "selector": "@e1", "expectUrl": "https://example.com/" }),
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
        );
        let other: Value = serde_json::from_str(&other.content).unwrap();
        assert_ne!(first["approvalId"], other["approvalId"]);
        assert_eq!(first["title"], json!("Click a page control"));
    }

    #[test]
    fn approved_browser_steps_refuse_a_kind_that_does_not_match() {
        let live = std::sync::Arc::new(Live::new());
        let runtime = crate::runtime::RuntimeManager::new(std::sync::Arc::clone(&live));
        let error = execute_approved(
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
        let error = execute_approved(&runtime, &live, "browser_click", &json!({})).unwrap_err();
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
}
