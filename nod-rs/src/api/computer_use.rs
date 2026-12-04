//! Computer-use lifecycle, owner-scoped settings, and unified TrustGuard safety enforcement.

use super::{Ctx, Reply};
use crate::db::{Store, TrustApprovalReceipt};
use crate::runtime::storage;
use crate::util::{iso, now};
use chrono::Duration as ChronoDuration;
use serde_json::{Value, json};

const BLOCKED_APPS: &[&str] = &[
    "1password",
    "bitwarden",
    "keepass",
    "lastpass",
    "dashlane",
    "keychain",
    "credential manager",
    "powershell",
    "cmd.exe",
    "command prompt",
    "terminal",
    "windowsterminal",
    "regedit",
    "taskmgr",
];

const APPROVAL_REQUIRED_ACTIONS: &[&str] = &[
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
    "commit",
    "sign_in",
    "signin",
    "login",
    "saved_session",
    "use_saved_session",
    "submit",
    "payment",
    "purchase",
    "checkout",
    "delete",
    "transfer",
    "send",
];

/// Input inspected by the unified trust check before allowing any computer-use or browser action.
#[derive(Debug, Clone)]
pub struct TrustCheckInput {
    pub owner: String,
    pub surface: String,
    pub action: String,
    pub target: Option<String>,
    pub args: Value,
    pub approval_token: Option<String>,
    pub is_password_field: bool,
}

/// Outcome returned by `TrustGuard::verify`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustDecision {
    #[allow(dead_code)]
    Allowed,
    ApprovalRequired {
        request_id: String,
        reason: String,
    },
    Denied {
        reason: String,
    },
}

/// Shared security gate enforcing owner scoping, exact argument matching, and sensitive-target blocks.
pub struct TrustGuard;

impl TrustGuard {
    /// Computes canonical SHA-256 digest of `(owner, surface, action, target, args)`.
    pub fn args_digest(input: &TrustCheckInput) -> String {
        let mut sanitized = input.args.clone();
        if let Some(obj) = sanitized.as_object_mut() {
            obj.remove("approvalToken");
        }
        let canonical = json!({
            "owner": input.owner,
            "surface": input.surface,
            "action": input.action.to_ascii_lowercase(),
            "target": input.target,
            "args": sanitized,
        })
        .to_string();
        storage::sha256_bytes(canonical.as_bytes())
    }

    /// Returns why an operation is blocked, before any approval question is created.
    pub fn deny_reason(store: &Store, input: &TrustCheckInput) -> Option<String> {
        if input.is_password_field {
            return Some("Password and secret input fields are blocked from automation.".into());
        }
        if let Some(target) = &input.target {
            let lower = target.to_ascii_lowercase();
            if BLOCKED_APPS.iter().any(|app| lower.contains(app)) {
                return Some("This application is restricted by Nod safety policy.".into());
            }
            let keep_out = keep_out_list(store, &input.owner);
            if keep_out
                .iter()
                .any(|rule| !rule.is_empty() && lower.contains(&rule.to_ascii_lowercase()))
            {
                return Some("This app or site is in your Keep Out list.".into());
            }
        }
        None
    }

    #[cfg(test)]
    pub fn verify(store: &Store, input: &TrustCheckInput) -> TrustDecision {
        match Self::authorize(store, input) {
            Ok(Some(receipt)) => {
                let _ = store.finish_trust_approval_tx(receipt, "consumed");
                TrustDecision::Allowed
            }
            Ok(None) => TrustDecision::Allowed,
            Err(decision) => decision,
        }
    }

    pub fn authorize(
        store: &Store,
        input: &TrustCheckInput,
    ) -> Result<Option<TrustApprovalReceipt>, TrustDecision> {
        if let Some(reason) = Self::deny_reason(store, input) {
            return Err(TrustDecision::Denied { reason });
        }

        let normalized_action = input.action.to_ascii_lowercase();
        let needs_approval = APPROVAL_REQUIRED_ACTIONS
            .iter()
            .any(|kind| normalized_action == *kind || normalized_action.contains(kind));
        if !needs_approval {
            return Ok(None);
        }

        let digest = Self::args_digest(input);
        let thread_id = input.args.get("threadId").and_then(Value::as_str);
        if let Some(token) = &input.approval_token {
            match store.consume_trust_approval_tx(
                &input.owner,
                token,
                &input.action,
                &digest,
                thread_id,
            ) {
                Ok(receipt) => return Ok(Some(receipt)),
                Err(_) => {
                    return Err(TrustDecision::Denied {
                        reason: "Approval token did not match the owner or exact action arguments."
                            .into(),
                    });
                }
            }
        }

        let request_id = match storage::try_random_hex(12) {
            Ok(id) => id,
            Err(err) => {
                return Err(TrustDecision::Denied {
                    reason: format!("Could not issue approval request: {err}"),
                });
            }
        };
        let expires_at = iso(now() + ChronoDuration::minutes(10));
        let mut req = json!({
            "id": request_id,
            "owner": input.owner,
            "surface": input.surface,
            "action": input.action,
            "target": input.target,
            "digest": digest,
            "status": "pending",
            "approved": false,
            "createdAt": storage::now_iso(),
            "expiresAt": expires_at
        });
        if let Some(tid) = thread_id
            && let Some(obj) = req.as_object_mut()
        {
            obj.insert("threadId".to_string(), json!(tid));
        }
        if let Err(err) = store.put("trust_approvals", &request_id, &req) {
            return Err(TrustDecision::Denied {
                reason: format!("Could not record approval request: {err}"),
            });
        }
        Err(TrustDecision::ApprovalRequired {
            request_id,
            reason: format!(
                "Action '{}' requires explicit owner approval before proceeding.",
                input.action
            ),
        })
    }

    pub fn approve(store: &Store, owner: &str, request_id: &str) -> Result<String, String> {
        let token = storage::try_random_hex(24)
            .map_err(|err| format!("Could not generate approval token: {err}"))?;
        let expires_at = iso(now() + ChronoDuration::minutes(10));
        store.approve_trust_tx(request_id, owner, &token, &expires_at)?;
        Ok(token)
    }
}

/// Handles `/api/computer-use*` endpoints using live runtime status and TrustGuard policy.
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

fn settings_key(owner: &str) -> String {
    format!("computer_use:{owner}")
}

fn keep_out_key(owner: &str) -> String {
    format!("computer_use_keep_out:{owner}")
}

fn keep_out_list(store: &Store, owner: &str) -> Vec<String> {
    store
        .setting(&keep_out_key(owner))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn computer_use_state(ctx: &Ctx) -> Value {
    let key = settings_key(ctx.owner);
    let saved = ctx.store.setting(&key).unwrap_or_else(|| json!({}));
    let enabled = saved
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let runtime_ready = ctx.runtime.is_ready();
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

    let status = if !runtime_ready {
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
        "available": runtime_ready,
        "ready": runtime_ready,
        "status": status,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_guard_blocks_password_fields_and_sensitive_apps() {
        let store = Store::open_in_memory().unwrap();
        let pw_input = TrustCheckInput {
            owner: "owner-1".into(),
            surface: "browser".into(),
            action: "type".into(),
            target: Some("chrome".into()),
            args: json!({ "text": "hunter2" }),
            approval_token: None,
            is_password_field: true,
        };
        assert!(matches!(
            TrustGuard::verify(&store, &pw_input),
            TrustDecision::Denied { .. }
        ));

        let app_input = TrustCheckInput {
            owner: "owner-1".into(),
            surface: "computer-use".into(),
            action: "click".into(),
            target: Some("1Password".into()),
            args: json!({ "x": 10, "y": 10 }),
            approval_token: None,
            is_password_field: false,
        };
        assert!(matches!(
            TrustGuard::verify(&store, &app_input),
            TrustDecision::Denied { .. }
        ));
    }

    #[test]
    fn trust_guard_requires_approval_for_browser_mutations() {
        let store = Store::open_in_memory().unwrap();
        for action in [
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
        ] {
            let input = TrustCheckInput {
                owner: "owner-1".into(),
                surface: "browser".into(),
                action: action.into(),
                target: Some("https://example.com/".into()),
                args: json!({ "action": action }),
                approval_token: None,
                is_password_field: false,
            };
            assert!(
                matches!(
                    TrustGuard::verify(&store, &input),
                    TrustDecision::ApprovalRequired { .. }
                ),
                "{action} must require approval"
            );
        }

        for action in [
            "open",
            "snapshot",
            "scroll",
            "back",
            "forward",
            "reload",
            "tab_list",
            "tab_switch",
            "wait",
            "screenshot",
        ] {
            let input = TrustCheckInput {
                owner: "owner-1".into(),
                surface: "browser".into(),
                action: action.into(),
                target: Some("https://example.com/".into()),
                args: json!({ "action": action }),
                approval_token: None,
                is_password_field: false,
            };
            assert_eq!(
                TrustGuard::verify(&store, &input),
                TrustDecision::Allowed,
                "{action} must run directly"
            );
        }
    }

    #[test]
    fn trust_guard_binds_approval_to_owner_and_exact_args() {
        let store = Store::open_in_memory().unwrap();
        let commit_input = TrustCheckInput {
            owner: "owner-a".into(),
            surface: "browser".into(),
            action: "commit".into(),
            target: Some("https://example.com/checkout".into()),
            args: json!({ "action": "commit", "amount": 10 }),
            approval_token: None,
            is_password_field: false,
        };
        let req_id = match TrustGuard::verify(&store, &commit_input) {
            TrustDecision::ApprovalRequired { request_id, .. } => request_id,
            other => panic!("Expected approval required, got {other:?}"),
        };

        assert!(TrustGuard::approve(&store, "owner-b", &req_id).is_err());
        let token = TrustGuard::approve(&store, "owner-a", &req_id).unwrap();

        let tampered = TrustCheckInput {
            args: json!({ "action": "commit", "amount": 9999 }),
            approval_token: Some(token.clone()),
            ..commit_input.clone()
        };
        assert!(matches!(
            TrustGuard::verify(&store, &tampered),
            TrustDecision::Denied { .. }
        ));

        let exact = TrustCheckInput {
            approval_token: Some(token.clone()),
            ..commit_input.clone()
        };
        assert_eq!(TrustGuard::verify(&store, &exact), TrustDecision::Allowed);
        // Single-use token must not replay!
        assert!(matches!(
            TrustGuard::verify(&store, &exact),
            TrustDecision::Denied { .. }
        ));
    }

    #[test]
    fn trust_guard_enforces_owner_keep_out_list() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting(&keep_out_key("owner-x"), &json!(["my-bank.example"]));
        let input = TrustCheckInput {
            owner: "owner-x".into(),
            surface: "browser".into(),
            action: "navigate".into(),
            target: Some("https://my-bank.example/login".into()),
            args: json!({ "url": "https://my-bank.example/login" }),
            approval_token: None,
            is_password_field: false,
        };
        assert!(matches!(
            TrustGuard::verify(&store, &input),
            TrustDecision::Denied { .. }
        ));
    }

    #[test]
    fn concurrent_trust_approval_consume_allows_only_one_winner() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let input = TrustCheckInput {
            owner: "owner-race".into(),
            surface: "browser".into(),
            action: "commit".into(),
            target: Some("https://example.com/pay".into()),
            args: json!({ "action": "commit", "amount": 42 }),
            approval_token: None,
            is_password_field: false,
        };
        let req_id = match TrustGuard::verify(&store, &input) {
            TrustDecision::ApprovalRequired { request_id, .. } => request_id,
            other => panic!("Expected approval required, got {other:?}"),
        };
        let token = TrustGuard::approve(&store, "owner-race", &req_id).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let store = std::sync::Arc::clone(&store);
            let barrier = std::sync::Arc::clone(&barrier);
            let check = TrustCheckInput {
                approval_token: Some(token.clone()),
                ..input.clone()
            };
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                matches!(TrustGuard::verify(&store, &check), TrustDecision::Allowed)
            }));
        }
        let wins = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .filter(|&allowed| allowed)
            .count();
        assert_eq!(wins, 1);
    }

    #[test]
    fn trust_approval_rejects_expired_and_entropy_failure() {
        let store = Store::open_in_memory().unwrap();
        let input = TrustCheckInput {
            owner: "owner-exp".into(),
            surface: "computer-use".into(),
            action: "click".into(),
            target: Some("notes".into()),
            args: json!({ "action": "click", "x": 1 }),
            approval_token: None,
            is_password_field: false,
        };
        let req_id = match TrustGuard::verify(&store, &input) {
            TrustDecision::ApprovalRequired { request_id, .. } => request_id,
            other => panic!("Expected approval required, got {other:?}"),
        };
        let token = TrustGuard::approve(&store, "owner-exp", &req_id).unwrap();
        let mut record = store.get("trust_approvals", &req_id).unwrap();
        record["expiresAt"] = json!("2000-01-01T00:00:00.000Z");
        store.put("trust_approvals", &req_id, &record).unwrap();
        let expired_check = TrustCheckInput {
            approval_token: Some(token),
            ..input.clone()
        };
        assert!(matches!(
            TrustGuard::verify(&store, &expired_check),
            TrustDecision::Denied { .. }
        ));

        let _guard = crate::util::fail_entropy_for_test();
        assert!(matches!(
            TrustGuard::verify(&store, &input),
            TrustDecision::Denied { .. }
        ));
        assert!(TrustGuard::approve(&store, "owner-exp", &req_id).is_err());
    }
}
