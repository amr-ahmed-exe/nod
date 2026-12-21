use super::trust::{
    APPROVAL_REQUIRED_ACTIONS, TrustCheckInput, TrustDecision, TrustGuard, keep_out_key,
    keep_out_list,
};
use super::{Ctx, Reply};
use serde_json::{Value, json};

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    match (method, path) {
        ("GET", "/api/computer-use") => Some(get_state(ctx)),
        ("PATCH", "/api/computer-use") => Some(patch_state(ctx)),
        ("POST", "/api/computer-use/permission") => Some(handle_permission(ctx)),
        ("POST", "/api/computer-use/keep-out") => Some(add_keep_out(ctx)),
        ("DELETE", "/api/computer-use/keep-out") => Some(remove_keep_out(ctx)),
        ("POST", "/api/computer-use/action") => Some(execute_action(ctx)),
        _ => None,
    }
}

const NATIVE_APPS_AVAILABLE: bool = false;
const NATIVE_APPS_UNAVAILABLE: &str = "Computer use for apps on this computer is not available in this build of Nod. It is planned for 0.5.0. Nothing was switched on.";

fn settings_key(owner: &str) -> String {
    format!("computer_use:{owner}")
}

fn computer_use_state(ctx: &Ctx) -> Value {
    let key = settings_key(ctx.owner);
    let saved = ctx.store.setting(&key).unwrap_or_else(|| json!({}));
    let enabled = NATIVE_APPS_AVAILABLE
        && saved
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let runtime_ready = NATIVE_APPS_AVAILABLE && ctx.runtime.is_ready();
    let keep_out = keep_out_list(ctx.store, ctx.owner);
    let pending: Vec<Value> = ctx
        .store
        .all("trust_approvals")
        .into_iter()
        .filter(|v| {
            v.get("owner").and_then(Value::as_str) == Some(ctx.owner)
                && v.get("status").and_then(Value::as_str) == Some("pending")
        })
        .map(|mut v| {
            if let Some(obj) = v.as_object_mut() {
                obj.remove("token");
            }
            v
        })
        .collect();

    let status = if !NATIVE_APPS_AVAILABLE {
        "unavailable"
    } else if !runtime_ready {
        "setup_required"
    } else if enabled {
        "ready"
    } else {
        "disabled"
    };

    let platform = if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };

    json!({
        "owner": ctx.owner,
        "platform": platform,
        "enabled": enabled,
        "available": NATIVE_APPS_AVAILABLE,
        "ready": runtime_ready,
        "status": status,
        "reason": if NATIVE_APPS_AVAILABLE { Value::Null } else { json!(NATIVE_APPS_UNAVAILABLE) },
        "allowAutomaticRetry": false,
        "trustedActionsOnly": true,
        "blockSensitiveActionsWithoutApproval": true,
        "requiresApprovalFor": APPROVAL_REQUIRED_ACTIONS,
        "keptOut": keep_out,
        "keepOut": keep_out,
        "permissions": {
            "accessibility": if runtime_ready { "not_required" } else { "unknown" },
            "screen": if runtime_ready { "not_required" } else { "unknown" },
            "ready": runtime_ready,
            "sandboxed": false
        },
        "pendingApprovals": pending,
        "runtime": ctx.runtime.status_json(),
    })
}

fn get_state(ctx: &Ctx) -> Reply {
    Reply::ok(computer_use_state(ctx))
}

fn patch_state(ctx: &Ctx) -> Reply {
    let key = settings_key(ctx.owner);
    let mut current = ctx
        .store
        .setting(&key)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    if let Some(enabled) = ctx.body.get("enabled").and_then(Value::as_bool) {
        if enabled && !NATIVE_APPS_AVAILABLE {
            return Reply::json(
                409,
                json!({
                    "error": NATIVE_APPS_UNAVAILABLE,
                    "status": "unavailable",
                    "ready": false,
                    "state": computer_use_state(ctx)
                }),
            );
        }
        if enabled && !ctx.runtime.is_ready() {
            return Reply::json(
                409,
                json!({
                    "error": "Private computer runtime must be ready before enabling computer use.",
                    "status": "setup_required",
                    "ready": false,
                    "state": computer_use_state(ctx)
                }),
            );
        }
        current.insert("enabled".to_string(), json!(enabled));
    }
    ctx.store.set_setting(&key, &Value::Object(current));
    ctx.refresh();
    Reply::ok(computer_use_state(ctx))
}

fn handle_permission(ctx: &Ctx) -> Reply {
    let request_id = ctx
        .body
        .get("requestId")
        .or_else(|| ctx.body.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if request_id.is_empty() {
        return Reply::error(400, "Missing approval requestId.");
    }
    let approve = ctx
        .body
        .get("approved")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !approve {
        if let Err(msg) = ctx.store.deny_trust_tx(request_id, ctx.owner) {
            return Reply::error(403, msg);
        }
        return Reply::ok(json!({ "approved": false, "requestId": request_id }));
    }
    match TrustGuard::approve(ctx.store, ctx.owner, request_id) {
        Ok(token) => Reply::ok(json!({
            "approved": true,
            "requestId": request_id,
            "approvalToken": token
        })),
        Err(msg) => Reply::error(403, msg),
    }
}

fn add_keep_out(ctx: &Ctx) -> Reply {
    let target = ctx
        .body
        .get("target")
        .or_else(|| ctx.body.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if target.is_empty() {
        return Reply::error(400, "Missing keep-out target.");
    }
    let key = keep_out_key(ctx.owner);
    let mut items = keep_out_list(ctx.store, ctx.owner);
    if !items
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(target))
    {
        items.push(target.to_string());
    }
    ctx.store.set_setting(&key, &json!(items));
    ctx.refresh();
    Reply::ok(computer_use_state(ctx))
}

fn remove_keep_out(ctx: &Ctx) -> Reply {
    let target = ctx
        .body
        .get("target")
        .or_else(|| ctx.body.get("name"))
        .or_else(|| ctx.body.get("bundle"))
        .and_then(Value::as_str)
        .or_else(|| ctx.query.get("target").map(String::as_str))
        .map(str::trim)
        .unwrap_or("");
    let key = keep_out_key(ctx.owner);
    let mut items = keep_out_list(ctx.store, ctx.owner);
    items.retain(|existing| !existing.eq_ignore_ascii_case(target));
    ctx.store.set_setting(&key, &json!(items));
    ctx.refresh();
    Reply::ok(computer_use_state(ctx))
}

fn execute_action(ctx: &Ctx) -> Reply {
    if !NATIVE_APPS_AVAILABLE {
        return Reply::json(
            501,
            json!({
                "error": NATIVE_APPS_UNAVAILABLE,
                "status": "unavailable",
                "retryable": false
            }),
        );
    }
    if !ctx.runtime.is_ready() {
        return Reply::json(
            503,
            json!({
                "error": "Private computer runtime is not ready.",
                "status": "setup_required",
                "retryable": false
            }),
        );
    }
    let key = settings_key(ctx.owner);
    let enabled = ctx
        .store
        .setting(&key)
        .and_then(|v| v.get("enabled").and_then(Value::as_bool))
        .unwrap_or(false);
    if !enabled {
        return Reply::json(
            403,
            json!({
                "error": "Computer use is currently disabled.",
                "status": "disabled",
                "retryable": false
            }),
        );
    }

    let action = ctx
        .body
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if action.is_empty() {
        return Reply::error(400, "Missing computer-use action.");
    }
    let input = TrustCheckInput {
        owner: ctx.owner.to_string(),
        surface: "computer-use".to_string(),
        action: action.to_string(),
        target: ctx
            .body
            .get("target")
            .and_then(Value::as_str)
            .map(str::to_string),
        args: ctx.body.clone(),
        approval_token: ctx
            .body
            .get("approvalToken")
            .and_then(Value::as_str)
            .map(str::to_string),
        is_password_field: ctx
            .body
            .get("isPasswordField")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    match TrustGuard::authorize(ctx.store, &input) {
        Ok(receipt) => {
            if let Some(receipt) = receipt {
                let _ = ctx.store.finish_trust_approval_tx(receipt, "uncertain");
            }
            Reply::json(
                501,
                json!({
                    "error": "Desktop host pointer/keyboard driver is not connected in native preview.",
                    "status": "setup_required",
                    "retryable": false
                }),
            )
        }
        Err(TrustDecision::ApprovalRequired { request_id, reason }) => Reply::json(
            403,
            json!({
                "error": reason,
                "status": "approval_required",
                "requestId": request_id,
                "retryable": false
            }),
        ),
        Err(TrustDecision::Denied { reason }) => Reply::json(
            403,
            json!({
                "error": reason,
                "status": "blocked",
                "retryable": false
            }),
        ),
        Err(TrustDecision::Allowed) => Reply::error(500, "Unexpected trust decision."),
    }
}
