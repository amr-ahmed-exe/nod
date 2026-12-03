use super::{Ctx, Reply};
use serde_json::Value;

const UNAVAILABLE: &str = "This payment request is unavailable.";

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let rest = ctx.path.strip_prefix("/api/payment-requests/")?;
    if rest.is_empty() || rest.contains('/') && !rest.ends_with("/status") {
        return None;
    }
    let id = rest.strip_suffix("/status").unwrap_or(rest);
    let status = rest.ends_with("/status");
    let is_uuid = valid_uuid(id);
    match ctx.method {
        "GET" => {
            if !is_uuid {
                return Some(Reply::error(404, UNAVAILABLE));
            }
            Some(Reply::error(404, UNAVAILABLE))
        }
        "POST" if !status && !id.contains('/') => {
            if !is_uuid {
                return Some(Reply::error(400, "Check the payment fields."));
            }
            if !valid_code(&ctx.body) {
                return Some(Reply::error(400, "Check the payment fields."));
            }
            Some(Reply::error(
                409,
                "This payment needs a fresh secure request.",
            ))
        }
        _ => None,
    }
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.as_bytes()[8] == b'-'
        && value.as_bytes()[13] == b'-'
        && value.as_bytes()[18] == b'-'
        && value.as_bytes()[23] == b'-'
        && value
            .chars()
            .all(|character| character == '-' || character.is_ascii_hexdigit())
}

fn valid_code(body: &Value) -> bool {
    let Some(body) = body.as_object() else {
        return false;
    };
    if body.len() != 1 {
        return false;
    }
    body.get("code")
        .and_then(Value::as_str)
        .is_some_and(|code| {
            (3..=4).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn call(method: &str, path: &str, body: Value) -> Reply {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        let query = HashMap::new();
        let ctx = Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        };
        handle(&ctx).expect("handled")
    }

    const ID: &str = "10000000-0000-4000-8000-000000000001";

    #[test]
    fn unconfigured_payments_return_the_upstream_unavailable_errors() {
        let missing = call("GET", &format!("/api/payment-requests/{ID}"), Value::Null);
        assert_eq!(missing.status, 404);
        assert_eq!(missing.body["error"], json!(UNAVAILABLE));

        let status = call(
            "GET",
            &format!("/api/payment-requests/{ID}/status"),
            Value::Null,
        );
        assert_eq!(status.status, 404);
        assert_eq!(status.body["error"], json!(UNAVAILABLE));

        let bad_id = call("GET", "/api/payment-requests/not-a-uuid", Value::Null);
        assert_eq!(bad_id.status, 404);

        let bad_code = call(
            "POST",
            &format!("/api/payment-requests/{ID}"),
            json!({ "code": "12" }),
        );
        assert_eq!(bad_code.status, 400);
        assert_eq!(bad_code.body["error"], json!("Check the payment fields."));

        let extra = call(
            "POST",
            &format!("/api/payment-requests/{ID}"),
            json!({ "code": "123", "extra": true }),
        );
        assert_eq!(extra.status, 400);

        let closed = call(
            "POST",
            &format!("/api/payment-requests/{ID}"),
            json!({ "code": "123456" }),
        );
        assert_eq!(closed.status, 400);

        let unknown = call(
            "POST",
            &format!("/api/payment-requests/{ID}"),
            json!({ "code": "1234" }),
        );
        assert_eq!(unknown.status, 409);
        assert_eq!(
            unknown.body["error"],
            json!("This payment needs a fresh secure request.")
        );
    }
}
