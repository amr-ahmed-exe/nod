use super::{Ctx, Reply, bots, chat, text, vault};
use crate::db::Store;
use crate::runtime::storage;
use crate::server::Live;
use crate::util::{iso, iso_now, now, uuid};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration as StdDuration;

const WHATSAPP_GRAPH_VERSION: &str = "v25.0";
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_TEXT_CHARS: usize = 100_000;
const MAX_ATTACHMENTS: usize = 10;
const MAX_MEDIA_BYTES: i64 = 50 * 1024 * 1024;
const MAX_UPDATE_AGE_SECONDS: i64 = 24 * 60 * 60;
const MAX_FUTURE_SECONDS: i64 = 15 * 60;
const PAIRING_LIFETIME_MINUTES: i64 = 15;
const TELEGRAM_LIMIT: usize = 3500;
const WHATSAPP_LIMIT: usize = 4096;
const INBOX: &str = "channel_inbox";
const OUTBOX: &str = "channel_outbox";
const UPDATES: &str = "channel_updates";
const REACTIONS: &str = "channel_reactions";
const CARD_INTERACTIONS: &str = "card_interactions";
const TELEGRAM_REACTIONS: &str = "❤ 👍 👎 🔥 🥰 👏 😁 🤔 🤯 😱 🤬 😢 🎉 🤩 🤮 💩 🙏 👌 🕊 🤡 🥱 🥴 😍 🐳 ❤‍🔥 🌚 🌭 💯 🤣 ⚡ 🍌 🏆 💔 🤨 😐 🍓 🍾 💋 🖕 😈 😴 😭 🤓 👻 👨‍💻 👀 🎃 🙈 😇 😨 🤝 ✍ 🤗 🫡 🎅 🎄 ☃ 💅 🤪 🗿 🆒 💘 🙉 🦄 😘 💊 🙊 😎 👾 🤷‍♂ 🤷 🤷‍♀ 😡";

static TELEGRAM_POLLER_RUNNING: OnceLock<AtomicBool> = OnceLock::new();

fn poller_flag() -> &'static AtomicBool {
    TELEGRAM_POLLER_RUNNING.get_or_init(|| AtomicBool::new(false))
}

#[derive(Clone)]
struct Inbound {
    provider: String,
    account_id: String,
    sender_id: String,
    message_id: String,
    thread_id: String,
    topic_id: Option<String>,
    text: String,
    reply_to: Option<String>,
    sent_at: String,
    attachments: Vec<Value>,
    source_id: String,
    sender_name: String,
    sender_username: Option<String>,
    pairing_code: Option<String>,
}

enum Event {
    Message(Box<Inbound>),
    Reaction {
        provider: String,
        account_id: String,
        sender_id: String,
        message_id: String,
        reaction: Option<String>,
    },
    Pairing(Box<Inbound>),
    Approval {
        message_id: String,
        approved: bool,
        callback_id: String,
    },
}

struct Accepted {
    events: Vec<Event>,
    #[cfg_attr(not(test), allow(dead_code))]
    replayed: usize,
}

enum TelegramEvent {
    Message(Box<Inbound>),
    Reaction {
        message_id: String,
        reaction: Option<String>,
    },
    Approval {
        message_id: String,
        approved: bool,
        callback_id: String,
    },
}

pub fn ensure_background_listeners(store: Arc<Store>, live: Arc<Live>) {
    let Some(doc) = store.setting("channel_telegram") else {
        return;
    };
    if doc.get("enabled").and_then(Value::as_bool) != Some(true) {
        return;
    }
    if doc_text(&doc, "mode") != "webhook" {
        spawn_telegram_poller(store, live);
    }
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if method == "GET" && path == "/api/channels" {
        return Some(channels_status(ctx));
    }
    if method == "GET" && path == "/api/channel-settings" {
        return Some(channel_settings(ctx));
    }
    if let Some(reply) = channel_setting_route(ctx) {
        return Some(reply);
    }
    if path == "/api/webhooks/whatsapp" {
        return Some(match method {
            "GET" => whatsapp_webhook_verify(ctx),
            "POST" => whatsapp_webhook(ctx),
            _ => Reply::error(405, "This webhook method is unavailable."),
        });
    }
    if path == "/api/webhooks/telegram" {
        return Some(match method {
            "GET" => Reply::error(405, "This webhook method is unavailable."),
            "POST" => telegram_webhook(ctx),
            _ => Reply::error(405, "This webhook method is unavailable."),
        });
    }
    None
}

fn channel_setting_route(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let rest = ctx.path.strip_prefix("/api/channel-settings/")?;
    if rest == "telegram/pairing" {
        return (method == "POST").then(|| restart_pairing(ctx, "telegram"));
    }
    if rest == "telegram/confirm" {
        return (method == "POST").then(|| confirm_telegram(ctx, None));
    }
    if rest == "telegram/user" {
        return (method == "POST").then(|| {
            let id = text(&ctx.body, "allowedUserId").trim().to_string();
            confirm_telegram(ctx, Some(id))
        });
    }
    if rest == "whatsapp/phone" {
        return (method == "POST").then(|| restart_pairing(ctx, "whatsapp"));
    }
    if rest == "whatsapp/pairing" {
        return match method {
            "GET" => Some(whatsapp_pairing_status(ctx)),
            "POST" => Some(whatsapp_pairing_restart(ctx)),
            "DELETE" => Some(whatsapp_pairing_cancel(ctx)),
            _ => Some(Reply::error(405, "This channel method is unavailable.")),
        };
    }
    if let Some(provider) = rest.strip_suffix("/reconnect") {
        if method != "POST" {
            return Some(Reply::error(404, "Unknown API endpoint."));
        }
        return Some(match provider_name(provider) {
            Some(provider) => reconnect_channel(ctx, provider),
            None => Reply::error(400, "Unknown channel provider."),
        });
    }
    if rest.contains('/') {
        return None;
    }
    let provider = match provider_name(rest) {
        Some(provider) => provider,
        None => return Some(Reply::error(400, "Unknown channel provider.")),
    };
    match method {
        "PUT" | "PATCH" => Some(save_channel(ctx, provider)),
        "DELETE" => Some(disable_channel(ctx, provider)),
        _ => None,
    }
}

fn provider_name(value: &str) -> Option<&'static str> {
    match value {
        "telegram" => Some("telegram"),
        "whatsapp" => Some("whatsapp"),
        _ => None,
    }
}

fn setting_key(provider: &str) -> String {
    format!("channel_{provider}")
}

fn config(store: &Store, provider: &str) -> Option<Value> {
    store.setting(&setting_key(provider))
}

fn save_config(store: &Store, provider: &str, doc: &Value) {
    store.set_setting(&setting_key(provider), doc);
}

fn patch_config(store: &Store, provider: &str, patch: &Value) {
    if let Some(mut doc) = config(store, provider) {
        crate::db::merge(&mut doc, patch);
        save_config(store, provider, &doc);
    }
}

fn enabled(doc: &Value) -> bool {
    doc.get("enabled").and_then(Value::as_bool) == Some(true)
}

fn doc_text(doc: &Value, key: &str) -> String {
    doc.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn pointer_text(doc: &Value, path: &str) -> String {
    doc.pointer(path)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn clip(value: &str, limit: usize) -> String {
    value.trim().chars().take(limit).collect()
}

fn safe_error(message: &str, secrets: &[String]) -> String {
    let mut result = message.chars().take(300).collect::<String>();
    for secret in secrets {
        if !secret.is_empty() {
            result = result.replace(secret, "[redacted]");
        }
    }
    result
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

fn hex_bytes(value: &str) -> Option<Vec<u8>> {
    if !value.len().is_multiple_of(2) {
        return None;
    }
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).ok())
        .collect()
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let mut outer = Sha256::new();
    for byte in block {
        inner.update([byte ^ 0x36]);
        outer.update([byte ^ 0x5c]);
    }
    inner.update(message);
    outer.update(inner.finalize());
    let digest = outer.finalize();
    let mut output = [0u8; 32];
    output.copy_from_slice(&digest);
    output
}

fn signature_matches(secret: &str, header: &str, body: &[u8]) -> bool {
    let Some(signature) = header.trim().strip_prefix("sha256=") else {
        return false;
    };
    let Some(expected) = hex_bytes(signature) else {
        return false;
    };
    constant_time_eq(&expected, &hmac_sha256(secret.as_bytes(), body))
}

pub(crate) fn whatsapp_signature_matches(
    store: &Store,
    signature: Option<&str>,
    body: &[u8],
) -> bool {
    let Some(doc) = config(store, "whatsapp") else {
        return false;
    };
    if !enabled(&doc) {
        return false;
    }
    let Ok(secret) = vault::decrypt_secret(&doc_text(&doc, "appSecretEnc")) else {
        return false;
    };
    if secret.is_empty() || body.len() > MAX_BODY_BYTES {
        return false;
    }
    signature.is_some_and(|value| signature_matches(&secret, value, body))
}

pub(crate) fn telegram_secret_matches(store: &Store, header: Option<&str>) -> bool {
    let Some(doc) = config(store, "telegram") else {
        return false;
    };
    if !enabled(&doc) {
        return false;
    }
    let Ok(secret) = vault::decrypt_secret(&doc_text(&doc, "webhookSecretEnc")) else {
        return false;
    };
    let Some(header) = header else {
        return false;
    };
    !secret.is_empty() && constant_time_eq(header.trim().as_bytes(), secret.as_bytes())
}

fn telegram_missing(doc: &Value) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if doc_text(doc, "tokenEnc").is_empty() {
        missing.push("TELEGRAM_BOT_TOKEN");
    }
    if doc_text(doc, "webhookSecretEnc").is_empty() {
        missing.push("TELEGRAM_WEBHOOK_SECRET_TOKEN");
    }
    let pairing = doc_text(doc, "pairingExpiresAt");
    let paired = !doc_text(doc, "allowedUserId").is_empty()
        || crate::util::parse_iso(&pairing).is_some_and(|at| at > now());
    if !paired {
        missing.push("TELEGRAM_ALLOWED_USER_ID");
    }
    missing
}

fn whatsapp_missing(doc: &Value) -> Vec<&'static str> {
    let mut missing = Vec::new();
    let mode = doc_text(doc, "mode");
    if mode == "linked" {
        if doc.get("policyConfirmed").and_then(Value::as_bool) != Some(true) {
            missing.push("WHATSAPP_POLICY_CONFIRMED");
        }
        return missing;
    }
    if doc_text(doc, "accessTokenEnc").is_empty() {
        missing.push("WHATSAPP_ACCESS_TOKEN");
    }
    if doc_text(doc, "appSecretEnc").is_empty() {
        missing.push("WHATSAPP_APP_SECRET");
    }
    if doc_text(doc, "phoneNumberId").is_empty() {
        missing.push("WHATSAPP_PHONE_NUMBER_ID");
    }
    if !valid_number(&doc_text(doc, "allowedNumber")) {
        missing.push("WHATSAPP_ALLOWED_NUMBER");
    }
    if doc_text(doc, "verifyTokenEnc").is_empty() {
        missing.push("WHATSAPP_VERIFY_TOKEN");
    }
    if doc.get("policyConfirmed").and_then(Value::as_bool) != Some(true) {
        missing.push("WHATSAPP_POLICY_CONFIRMED");
    }
    missing
}

fn last_message_at(store: &Store, owner: &str, provider: &str) -> Value {
    let latest = store
        .all(INBOX)
        .into_iter()
        .filter(|row| pointer_text(row, "/owner") == owner)
        .filter(|row| pointer_text(row, "/provider") == provider)
        .filter_map(|row| {
            row.get("receivedAt")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .max();
    latest.map_or(Value::Null, Value::String)
}

fn channel_status(store: &Store, owner: &str, provider: &str) -> Value {
    let Some(doc) = config(store, provider) else {
        return json!({
            "provider": provider,
            "status": "disabled",
            "missing": [],
            "ownerLinked": false,
            "lastMessageAt": Value::Null
        });
    };
    if !enabled(&doc) {
        return json!({
            "provider": provider,
            "status": "disabled",
            "missing": [],
            "ownerLinked": false,
            "lastMessageAt": last_message_at(store, owner, provider)
        });
    }
    let missing = if provider == "telegram" {
        telegram_missing(&doc)
    } else {
        whatsapp_missing(&doc)
    };
    let error = doc_text(&doc, "lastError");
    let status = if missing.is_empty() {
        "configured"
    } else {
        "setup_required"
    };
    let owner_linked = if provider == "telegram" {
        !doc_text(&doc, "allowedUserId").is_empty()
    } else {
        !doc_text(&doc, "allowedNumber").is_empty()
    };
    let available = doc
        .get("available")
        .and_then(Value::as_bool)
        .unwrap_or(status == "configured" && error.is_empty());
    let mut value = json!({
        "provider": provider,
        "status": status,
        "missing": missing,
        "available": available,
        "ownerLinked": owner_linked,
        "lastMessageAt": last_message_at(store, owner, provider)
    });
    if !error.is_empty() {
        value["error"] = json!(error);
    }
    value
}

fn counts(store: &Store, collection: &str, owner: &str) -> Value {
    let mut totals: Vec<(String, i64)> = Vec::new();
    for row in store.all(collection) {
        if pointer_text(&row, "/owner") != owner {
            continue;
        }
        let state = pointer_text(&row, "/state");
        if state.is_empty() {
            continue;
        }
        if let Some(entry) = totals.iter_mut().find(|(known, _)| *known == state) {
            entry.1 += 1;
        } else {
            totals.push((state, 1));
        }
    }
    totals.sort_by(|left, right| left.0.cmp(&right.0));
    Value::Array(
        totals
            .into_iter()
            .map(|(state, count)| json!({ "state": state, "count": count }))
            .collect(),
    )
}

fn channels_status(ctx: &Ctx) -> Reply {
    let channels = vec![
        channel_status(ctx.store, ctx.owner, "telegram"),
        channel_status(ctx.store, ctx.owner, "whatsapp"),
    ];
    let error = channels
        .iter()
        .find_map(|channel| channel.get("error").and_then(Value::as_str))
        .map(str::to_string);
    Reply::ok(json!({
        "channels": channels,
        "error": error,
        "inbox": counts(ctx.store, INBOX, ctx.owner),
        "deliveries": counts(ctx.store, OUTBOX, ctx.owner)
    }))
}

fn provider_summary(doc: Option<&Value>, provider: &str) -> Value {
    let Some(doc) = doc else {
        return json!({ "provider": provider, "enabled": false });
    };
    let mut value = json!({
        "provider": provider,
        "enabled": enabled(doc)
    });
    if !enabled(doc) {
        return value;
    }
    for key in ["accountName", "accountHandle", "mode"] {
        let item = doc_text(doc, key);
        if !item.is_empty() {
            value[key] = json!(item);
        }
    }
    if provider == "whatsapp" {
        let mode = doc_text(doc, "mode");
        if mode == "linked" {
            let state = doc_text(doc, "connectionState");
            value["connectionState"] = json!(if state.is_empty() {
                "disconnected"
            } else {
                state.as_str()
            });
        }
        if let Some(link) = doc.get("link").filter(|item| item.is_object()) {
            for key in ["connectionState", "accountHandle", "accountName"] {
                let item = pointer_text(link, &format!("/{key}"));
                if !item.is_empty() {
                    value[key] = json!(item);
                }
            }
        }
    }
    for key in ["webhookStatus", "webhookUrl", "pairedUser"] {
        let item = doc_text(doc, key);
        if !item.is_empty() {
            value[key] = json!(item);
        }
    }
    if provider == "telegram" {
        for key in ["allowedUserId", "pairedUsername", "pairingExpiresAt"] {
            let item = doc_text(doc, key);
            if !item.is_empty() {
                value[key] = json!(item);
            }
        }
    }
    if provider == "whatsapp" {
        let mode = doc_text(doc, "mode");
        if mode == "linked" {
            let number = doc_text(doc, "allowedNumber");
            if !number.is_empty() {
                value["pairedUser"] = json!(format!("+{number}"));
            }
            let pairing = doc_text(doc, "pairingExpiresAt");
            if !pairing.is_empty() {
                value["pairingExpiresAt"] = json!(pairing);
            }
        }
    }
    value
}

fn channel_settings(ctx: &Ctx) -> Reply {
    let channels = vec![
        provider_summary(config(ctx.store, "telegram").as_ref(), "telegram"),
        provider_summary(config(ctx.store, "whatsapp").as_ref(), "whatsapp"),
    ];
    Reply::ok(json!({
        "ready": true,
        "channels": channels
    }))
}

fn known_keys(body: &Value, allowed: &[&str]) -> bool {
    let Some(object) = body.as_object() else {
        return false;
    };
    object
        .keys()
        .all(|key| allowed.iter().any(|name| name == key))
}

fn invalid_setup() -> Reply {
    Reply::error(
        400,
        "Check the account details and use a public HTTPS URL ending in the channel webhook path.",
    )
}

fn public_webhook(value: &str, provider: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if !value.starts_with("https://") || value.contains('?') || value.contains('#') {
        return None;
    }
    if value
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    let rest = &value["https://".len()..];
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (rest, String::from("/")),
    };
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return None;
    }
    let host = authority.trim_end_matches('.').to_ascii_lowercase();
    if !host.contains('.')
        || host
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.')
    {
        return None;
    }
    if ["localhost", "local", "internal", "test", "invalid"]
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
    {
        return None;
    }
    if path != format!("/api/webhooks/{provider}") {
        return None;
    }
    Some(value.to_string())
}

fn valid_number(value: &str) -> bool {
    (7..=15).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn valid_verify_token(value: &str) -> bool {
    (16..=256).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn valid_hex_secret(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_pairing_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn extract_telegram_token(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut found: Vec<String> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let boundary = index == 0
            || !(bytes[index - 1].is_ascii_alphanumeric()
                || bytes[index - 1] == b'_'
                || bytes[index - 1] == b'-'
                || bytes[index - 1] == b':');
        if !boundary || !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start || index >= bytes.len() || bytes[index] != b':' {
            continue;
        }
        index += 1;
        let secret_start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric()
                || bytes[index] == b'_'
                || bytes[index] == b'-')
        {
            index += 1;
        }
        let end = index;
        let after = end == bytes.len()
            || !(bytes[end].is_ascii_alphanumeric()
                || bytes[end] == b'_'
                || bytes[end] == b'-'
                || bytes[end] == b':');
        if end > secret_start && after {
            let token = &input[start..end];
            if token.len() <= 512 {
                found.push(token.to_string());
            }
        }
    }
    if found.len() == 1 { found.pop() } else { None }
}

fn pairing_hash(code: &str) -> String {
    crate::util::sha256_hex(code.as_bytes())
}

fn issue_pairing(provider: &str, address: &str) -> Option<(String, String, String)> {
    let address = address.trim();
    let digits = if provider == "telegram" {
        let handle = address.strip_prefix('@')?;
        if handle.is_empty()
            || handle.len() > 64
            || !handle
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return None;
        }
        handle.to_string()
    } else {
        let digits = address.trim_start_matches('+');
        if !valid_number(digits) {
            return None;
        }
        digits.to_string()
    };
    let code = storage::try_random_hex(16).ok()?;
    let expires = now() + Duration::minutes(PAIRING_LIFETIME_MINUTES);
    let pairing_url = if provider == "telegram" {
        format!("https://t.me/{digits}?start={code}")
    } else {
        format!("https://wa.me/{digits}?text={code}")
    };
    Some((code, iso(expires), pairing_url))
}

struct TelegramAccount {
    name: String,
    handle: String,
    webhook: String,
}

fn response_json(response: ureq::Response, service: &str) -> Result<Value, String> {
    let body = crate::runtime::outbound::read_bounded_string(response, 4 * 1024 * 1024)
        .map_err(|_| format!("{service} returned an unreadable response."))?;
    serde_json::from_str(&body).map_err(|_| format!("{service} returned an unexpected response."))
}

fn pinned_channel_agent(
    url: &str,
    read_timeout: StdDuration,
) -> Result<(String, ureq::Agent), String> {
    let target = crate::runtime::outbound::resolve_and_validate(
        url,
        crate::runtime::outbound::RequestClass::ChannelTransport,
        false,
        true,
    )
    .map_err(|error| error.to_string())?;
    let agent = target.pinned_agent(StdDuration::from_secs(8), read_timeout);
    Ok((target.normalized_url, agent))
}

fn telegram_request(token: &str, method: &str, body: &Value) -> Result<Value, String> {
    let url = format!("https://api.telegram.org/bot{}/{}", token.trim(), method);
    let (pinned_url, agent) = pinned_channel_agent(&url, StdDuration::from_secs(20))
        .map_err(|error| format!("Telegram {method} could not be reached: {error}"))?;
    let response = match agent
        .post(&pinned_url)
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let detail = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                .unwrap_or_default();
            let detail = safe_error(&detail, &[token.to_string()]);
            return Err(format!(
                "Telegram {method} failed with status {status}: {detail}"
            ));
        }
        Err(_) => return Err(format!("Telegram {method} could not be reached.")),
    };
    let value = response_json(response, "Telegram")?;
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        let description = pointer_text(&value, "/description");
        let code = value
            .get("error_code")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        return Err(format!(
            "Telegram {method} was rejected (code {code}): {}",
            safe_error(&description, &[token.to_string()])
        ));
    }
    Ok(value)
}

fn telegram_verify(token: &str) -> Result<TelegramAccount, String> {
    let me = telegram_request(token, "getMe", &json!({}))?;
    let account = me.get("result").cloned().unwrap_or(Value::Null);
    if account.get("is_bot").and_then(Value::as_bool) != Some(true) {
        return Err("Telegram did not return a bot account for that token.".to_string());
    }
    let id = account
        .get("id")
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let prefix = token.split(':').next().unwrap_or_default();
    if id <= 0 || id.to_string() != prefix {
        return Err("The bot token does not match the Telegram account.".to_string());
    }
    let name = pointer_text(&account, "/first_name");
    let username = pointer_text(&account, "/username");
    let webhook = telegram_request(token, "getWebhookInfo", &json!({}))?;
    Ok(TelegramAccount {
        name: if name.is_empty() {
            "Telegram Bot".to_string()
        } else {
            name
        },
        handle: if username.is_empty() {
            String::new()
        } else {
            format!("@{username}")
        },
        webhook: pointer_text(&webhook, "/result/url"),
    })
}

fn telegram_register(doc: &Value) -> Result<(), String> {
    let token = vault::decrypt_secret(&doc_text(doc, "tokenEnc"))
        .map_err(|_| "Could not decrypt the stored Telegram bot token.".to_string())?;
    let secret = vault::decrypt_secret(&doc_text(doc, "webhookSecretEnc"))
        .map_err(|_| "Could not decrypt the stored Telegram webhook secret.".to_string())?;
    let url = doc_text(doc, "webhookUrl");
    if !token.is_empty() && !secret.is_empty() && !url.is_empty() {
        let payload = json!({
            "url": url,
            "secret_token": secret,
            "allowed_updates": ["message", "message_reaction", "callback_query"],
            "drop_pending_updates": false
        });
        telegram_request(&token, "setWebhook", &payload)
            .map_err(|error| safe_error(&error, &[token.clone(), secret.clone()]))?;
    }
    Ok(())
}

fn telegram_unregister(doc: &Value) {
    if let Ok(token) = vault::decrypt_secret(&doc_text(doc, "tokenEnc"))
        && !token.is_empty()
        && !doc_text(doc, "webhookUrl").is_empty()
    {
        let _ = telegram_request(
            &token,
            "deleteWebhook",
            &json!({ "drop_pending_updates": false }),
        );
    }
}

fn save_channel(ctx: &Ctx, provider: &str) -> Reply {
    if provider == "telegram" {
        save_telegram(ctx)
    } else {
        save_whatsapp(ctx)
    }
}

fn save_telegram(ctx: &Ctx) -> Reply {
    if !known_keys(&ctx.body, &["botToken", "webhookUrl"]) {
        return invalid_setup();
    }
    let raw_token = text(&ctx.body, "botToken");
    let Some(token) = extract_telegram_token(&raw_token) else {
        return invalid_setup();
    };
    let webhook_input = text(&ctx.body, "webhookUrl");
    let webhook_url = if webhook_input.trim().is_empty() {
        None
    } else {
        match public_webhook(&webhook_input, "telegram") {
            Some(value) => Some(value),
            None => return invalid_setup(),
        }
    };
    let account = match telegram_verify(&token) {
        Ok(account) => account,
        Err(error) => {
            return Reply::error(
                400,
                format!(
                    "The account could not be verified. Check the token, account and permissions. {error}"
                ),
            );
        }
    };
    if webhook_url.is_none() && !account.webhook.is_empty() {
        return Reply::error(
            400,
            "This bot already uses a webhook. Remove it before connecting here, or configure webhook delivery on your server.",
        );
    }
    let access_token = match vault::encrypt_secret(&token) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let secret = match storage::try_random_hex(32) {
        Ok(value) => value,
        Err(error) => {
            return Reply::error(500, format!("Could not generate webhook secret: {error}"));
        }
    };
    let webhook_secret = match vault::encrypt_secret(&secret) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let Some((code, expires, pairing_url)) = issue_pairing("telegram", &account.handle) else {
        return Reply::error(
            400,
            "The account could not be verified. Check the token, account and permissions.",
        );
    };
    let mode = if webhook_url.is_some() {
        "webhook"
    } else {
        "polling"
    };
    let mut doc = json!({
        "provider": "telegram",
        "enabled": true,
        "tokenEnc": access_token,
        "webhookSecretEnc": webhook_secret,
        "accountName": account.name,
        "accountHandle": account.handle,
        "mode": mode,
        "allowedUserId": Value::Null,
        "pairedUser": Value::Null,
        "pairedUsername": Value::Null,
        "pairingHash": pairing_hash(&code),
        "pairingExpiresAt": expires,
        "pairingCandidate": Value::Null,
        "available": mode == "polling",
        "lastUpdateId": 0
    });
    if let Some(url) = &webhook_url {
        doc["webhookUrl"] = json!(url);
        doc["webhookStatus"] = json!("registration_pending");
    }
    save_config(ctx.store, "telegram", &doc);
    if webhook_url.is_some() {
        if let Err(error) = telegram_register(&doc) {
            let body = json!({
                "error": format!("The setup was saved, but message delivery could not be confirmed. Retry the connection to continue. {error}")
            });
            ctx.live.notify("channels");
            ctx.refresh();
            return Reply::json(503, body);
        }
        doc["webhookStatus"] = json!("registered");
        doc["available"] = json!(true);
        save_config(ctx.store, "telegram", &doc);
    } else {
        spawn_telegram_poller(Arc::clone(ctx.store), Arc::clone(ctx.live));
    }
    ctx.live.notify("channels");
    ctx.refresh();
    Reply::ok(json!({
        "ok": true,
        "channel": provider_summary(Some(&doc), "telegram"),
        "pairingUrl": pairing_url
    }))
}

fn restart_pairing(ctx: &Ctx, provider: &str) -> Reply {
    let Some(doc) = config(ctx.store, provider) else {
        return Reply::error(
            400,
            "This channel setup step is no longer available. Refresh Channels and try again.",
        );
    };
    if !enabled(&doc) {
        return Reply::error(
            400,
            "This channel setup step is no longer available. Refresh Channels and try again.",
        );
    }
    if provider == "whatsapp" {
        if doc_text(&doc, "mode") == "linked" {
            return Reply::error(
                503,
                "WhatsApp linked devices are unavailable in this build. Use WhatsApp Cloud API credentials instead.",
            );
        }
        let address = format!("+{}", doc_text(&doc, "allowedNumber"));
        let Some((code, expires, pairing_url)) = issue_pairing("whatsapp", &address) else {
            return Reply::error(
                400,
                "This channel setup step is no longer available. Refresh Channels and try again.",
            );
        };
        patch_config(
            ctx.store,
            "whatsapp",
            &json!({
                "pairingHash": pairing_hash(&code),
                "pairingExpiresAt": expires
            }),
        );
        ctx.live.notify("channels");
        return Reply::ok(json!({
            "ok": true,
            "channel": provider_summary(config(ctx.store, "whatsapp").as_ref(), "whatsapp"),
            "pairingUrl": pairing_url
        }));
    }
    if doc_text(&doc, "webhookStatus") == "registration_pending" {
        if let Err(error) = telegram_register(&doc) {
            return Reply::json(
                503,
                json!({
                    "error": format!("The setup was saved, but message delivery could not be confirmed. Retry the connection to continue. {error}")
                }),
            );
        }
        patch_config(
            ctx.store,
            "telegram",
            &json!({ "webhookStatus": "registered", "available": true }),
        );
        let latest = config(ctx.store, "telegram").unwrap_or(doc);
        if !doc_text(&latest, "allowedUserId").is_empty() {
            ctx.live.notify("channels");
            return Reply::ok(json!({
                "ok": true,
                "channel": provider_summary(Some(&latest), "telegram")
            }));
        }
        return restart_pairing_code(ctx, &latest);
    }
    if !doc_text(&doc, "allowedUserId").is_empty() {
        return Reply::ok(json!({
            "ok": true,
            "channel": provider_summary(Some(&doc), "telegram")
        }));
    }
    restart_pairing_code(ctx, &doc)
}

fn restart_pairing_code(ctx: &Ctx, doc: &Value) -> Reply {
    let Some((code, expires, pairing_url)) =
        issue_pairing("telegram", &doc_text(doc, "accountHandle"))
    else {
        return Reply::error(
            400,
            "The account could not be verified. Check the token, account and permissions.",
        );
    };
    patch_config(
        ctx.store,
        "telegram",
        &json!({
            "pairingHash": pairing_hash(&code),
            "pairingExpiresAt": expires,
            "pairingCandidate": Value::Null
        }),
    );
    ctx.live.notify("channels");
    Reply::ok(json!({
        "ok": true,
        "channel": provider_summary(config(ctx.store, "telegram").as_ref(), "telegram"),
        "pairingUrl": pairing_url
    }))
}

fn confirm_telegram(ctx: &Ctx, explicit_id: Option<String>) -> Reply {
    let Some(mut doc) = config(ctx.store, "telegram") else {
        return Reply::error(404, "Telegram is not connected.");
    };
    if !enabled(&doc) {
        return Reply::error(404, "Telegram is not connected.");
    }
    let (uid, uname, uhandle) = match explicit_id {
        Some(id) => {
            if id.is_empty() || id.len() > 32 || !id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Reply::error(400, "Enter a valid numeric Telegram user ID.");
            }
            (id, "Telegram User".to_string(), String::new())
        }
        None => {
            let candidate = doc.get("pairingCandidate").cloned().unwrap_or(Value::Null);
            if !candidate.is_object() {
                return Reply::error(400, "Send the Start command to your bot in Telegram first.");
            }
            let expiry = doc_text(&doc, "pairingExpiresAt");
            if crate::util::parse_iso(&expiry).is_none_or(|at| at <= now()) {
                return Reply::error(
                    400,
                    "The Telegram pairing code expired. Start again to get a new code.",
                );
            }
            (
                pointer_text(&candidate, "/id"),
                pointer_text(&candidate, "/name"),
                pointer_text(&candidate, "/username"),
            )
        }
    };
    if uid.is_empty() {
        return Reply::error(400, "Send the Start command to your bot in Telegram first.");
    }
    doc["allowedUserId"] = json!(uid);
    doc["pairedUser"] = json!(uname);
    doc["pairedUsername"] = if uhandle.is_empty() {
        Value::Null
    } else {
        json!(uhandle)
    };
    doc["pairingExpiresAt"] = Value::Null;
    doc["pairingHash"] = Value::Null;
    doc["pairingCandidate"] = Value::Null;
    save_config(ctx.store, "telegram", &doc);
    ctx.live.notify("channels");
    ctx.refresh();
    Reply::ok(json!({ "ok": true, "channel": provider_summary(Some(&doc), "telegram") }))
}

fn save_whatsapp(ctx: &Ctx) -> Reply {
    let Some(object) = ctx.body.as_object() else {
        return invalid_setup();
    };
    let linked = object.get("mode").and_then(Value::as_str) == Some("linked");
    if linked {
        if !known_keys(&ctx.body, &["mode", "policyConfirmed"])
            || object.get("policyConfirmed").and_then(Value::as_bool) != Some(true)
        {
            return invalid_setup();
        }
        let doc = json!({
            "provider": "whatsapp",
            "enabled": true,
            "mode": "linked",
            "policyConfirmed": true,
            "connectionState": "disconnected",
            "allowedNumber": Value::Null,
            "available": false,
            "lastError": Value::Null
        });
        save_config(ctx.store, "whatsapp", &doc);
        ctx.live.notify("channels");
        ctx.refresh();
        return Reply::ok(json!({
            "ok": true,
            "channel": provider_summary(Some(&doc), "whatsapp")
        }));
    }
    if !known_keys(
        &ctx.body,
        &[
            "accessToken",
            "appSecret",
            "phoneNumberId",
            "allowedNumber",
            "verifyToken",
            "webhookUrl",
            "policyConfirmed",
        ],
    ) || object.get("policyConfirmed").and_then(Value::as_bool) != Some(true)
    {
        return invalid_setup();
    }
    let access_token = text(&ctx.body, "accessToken").trim().to_string();
    let app_secret = text(&ctx.body, "appSecret").trim().to_string();
    let phone_id = text(&ctx.body, "phoneNumberId").trim().to_string();
    let allowed = text(&ctx.body, "allowedNumber")
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect::<String>();
    let verify_token = text(&ctx.body, "verifyToken").trim().to_string();
    let webhook_input = text(&ctx.body, "webhookUrl");
    let webhook_url = if webhook_input.trim().is_empty() {
        None
    } else {
        match public_webhook(&webhook_input, "whatsapp") {
            Some(value) => Some(value),
            None => return invalid_setup(),
        }
    };
    if access_token.chars().count() < 10
        || access_token.chars().count() > 4096
        || !valid_hex_secret(&app_secret)
        || phone_id.is_empty()
        || phone_id.len() > 30
        || !phone_id.bytes().all(|byte| byte.is_ascii_digit())
        || !valid_number(&allowed)
        || !valid_verify_token(&verify_token)
    {
        return invalid_setup();
    }
    let (account_name, account_handle) = match whatsapp_account(
        &access_token,
        &app_secret,
        &phone_id,
    ) {
        Ok(account) => account,
        Err(error) => {
            return Reply::error(
                400,
                format!(
                    "The account could not be verified. Check the token, account and permissions. {error}"
                ),
            );
        }
    };
    let access_enc = match vault::encrypt_secret(&access_token) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let secret_enc = match vault::encrypt_secret(&app_secret) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let verify_enc = match vault::encrypt_secret(&verify_token) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let mut doc = json!({
        "provider": "whatsapp",
        "enabled": true,
        "mode": "webhook",
        "policyConfirmed": true,
        "connectionState": "connected",
        "accountName": account_name,
        "accountHandle": account_handle,
        "phoneNumberId": phone_id,
        "allowedNumber": allowed,
        "accessTokenEnc": access_enc,
        "appSecretEnc": secret_enc,
        "verifyTokenEnc": verify_enc,
        "webhookStatus": "manual_setup",
        "available": true,
        "lastError": Value::Null
    });
    if let Some(url) = webhook_url {
        doc["webhookUrl"] = json!(url);
    }
    save_config(ctx.store, "whatsapp", &doc);
    ctx.live.notify("channels");
    ctx.refresh();
    Reply::ok(json!({
        "ok": true,
        "channel": provider_summary(Some(&doc), "whatsapp")
    }))
}

fn whatsapp_account(
    access_token: &str,
    app_secret: &str,
    phone_id: &str,
) -> Result<(String, String), String> {
    let proof = {
        let signature = hmac_sha256(app_secret.as_bytes(), access_token.as_bytes());
        signature
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let url = format!(
        "https://graph.facebook.com/{WHATSAPP_GRAPH_VERSION}/{phone_id}?fields=id,display_phone_number,verified_name&appsecret_proof={proof}"
    );
    let (pinned_url, agent) = pinned_channel_agent(&url, StdDuration::from_secs(20))
        .map_err(|error| format!("WhatsApp Cloud API could not be reached: {error}"))?;
    let response = match agent
        .get(&pinned_url)
        .set("Authorization", &format!("Bearer {access_token}"))
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let detail = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                .unwrap_or_default();
            let detail = safe_error(
                &detail,
                &[
                    access_token.to_string(),
                    app_secret.to_string(),
                    proof.clone(),
                ],
            );
            return Err(format!(
                "WhatsApp rejected the credentials with status {status}: {detail}"
            ));
        }
        Err(_) => return Err("WhatsApp Cloud API could not be reached.".to_string()),
    };
    let value = response_json(response, "WhatsApp")?;
    let id = pointer_text(&value, "/id");
    if id != phone_id {
        return Err("The phone number id does not match the WhatsApp account.".to_string());
    }
    let name = pointer_text(&value, "/verified_name");
    let display = pointer_text(&value, "/display_phone_number");
    Ok((
        if name.is_empty() {
            "WhatsApp".to_string()
        } else {
            name
        },
        display,
    ))
}

fn disable_channel(ctx: &Ctx, provider: &str) -> Reply {
    if let Some(doc) = config(ctx.store, provider)
        && provider == "telegram"
    {
        telegram_unregister(&doc);
    }
    let doc = json!({
        "provider": provider,
        "enabled": false,
        "mode": if provider == "telegram" { "polling" } else { "webhook" }
    });
    save_config(ctx.store, provider, &doc);
    ctx.live.notify("channels");
    ctx.refresh();
    Reply::ok(json!({
        "ok": true,
        "channel": provider_summary(Some(&doc), provider)
    }))
}

fn reconnect_channel(ctx: &Ctx, provider: &str) -> Reply {
    let Some(doc) = config(ctx.store, provider) else {
        return Reply::error(
            400,
            "This channel setup step is no longer available. Refresh Channels and try again.",
        );
    };
    if !enabled(&doc) {
        return Reply::error(
            400,
            "This channel setup step is no longer available. Refresh Channels and try again.",
        );
    }
    if provider == "telegram" {
        if doc_text(&doc, "mode") == "webhook" {
            if let Err(error) = telegram_register(&doc) {
                return Reply::json(
                    503,
                    json!({
                        "error": format!("The setup was saved, but message delivery could not be confirmed. Retry the connection to continue. {error}")
                    }),
                );
            }
            patch_config(
                ctx.store,
                "telegram",
                &json!({ "webhookStatus": "registered", "available": true, "lastError": Value::Null }),
            );
        } else {
            patch_config(
                ctx.store,
                "telegram",
                &json!({ "available": true, "lastError": Value::Null }),
            );
            spawn_telegram_poller(Arc::clone(ctx.store), Arc::clone(ctx.live));
        }
    } else {
        patch_config(
            ctx.store,
            "whatsapp",
            &json!({ "available": true, "lastError": Value::Null }),
        );
    }
    ctx.live.notify("channels");
    Reply::ok(json!({
        "ok": true,
        "channel": provider_summary(config(ctx.store, provider).as_ref(), provider)
    }))
}

fn whatsapp_pairing_status(ctx: &Ctx) -> Reply {
    let Some(doc) = config(ctx.store, "whatsapp") else {
        return Reply::error(
            400,
            "This channel setup step is no longer available. Refresh Channels and try again.",
        );
    };
    if !enabled(&doc) || doc_text(&doc, "mode") != "linked" {
        return Reply::error(
            400,
            "This channel setup step is no longer available. Refresh Channels and try again.",
        );
    }
    let link = doc.get("link").cloned().unwrap_or(Value::Null);
    if link.is_object() {
        return Reply::ok(link).with_header("Cache-Control", "no-store");
    }
    Reply::json(
        503,
        json!({ "error": "WhatsApp linked devices are unavailable in this build. Use WhatsApp Cloud API credentials instead." }),
    )
    .with_header("Cache-Control", "no-store")
}

fn whatsapp_pairing_restart(ctx: &Ctx) -> Reply {
    let Some(object) = ctx.body.as_object() else {
        return Reply::error(400, "The pairing request is invalid.");
    };
    let pairing_id = object
        .get("pairingId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !known_keys(&ctx.body, &["pairingId"]) || !valid_pairing_id(pairing_id) {
        return Reply::error(400, "The pairing request is invalid.");
    }
    whatsapp_pairing_status(ctx)
}

fn whatsapp_pairing_cancel(ctx: &Ctx) -> Reply {
    let Some(object) = ctx.body.as_object() else {
        return Reply::error(400, "The pairing request is invalid.");
    };
    let pairing_id = object
        .get("pairingId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !known_keys(&ctx.body, &["pairingId"]) || !valid_pairing_id(pairing_id) {
        return Reply::error(400, "The pairing request is invalid.");
    }
    disable_channel(ctx, "whatsapp")
}

fn whatsapp_webhook_verify(ctx: &Ctx) -> Reply {
    let Some(doc) = config(ctx.store, "whatsapp") else {
        return Reply::error(403, "Invalid webhook.");
    };
    if !enabled(&doc) || doc_text(&doc, "mode") == "linked" {
        return Reply::error(404, "Channel is not configured.");
    }
    let Ok(expected) = vault::decrypt_secret(&doc_text(&doc, "verifyTokenEnc")) else {
        return Reply::error(403, "Invalid webhook.");
    };
    let mode = ctx.param("hub.mode").unwrap_or_default();
    let token = ctx.param("hub.verify_token").unwrap_or_default();
    let challenge = ctx.param("hub.challenge").unwrap_or_default();
    if mode == "subscribe"
        && !expected.is_empty()
        && (1..=256).contains(&challenge.len())
        && challenge.bytes().all(|byte| byte.is_ascii_digit())
        && constant_time_eq(token.as_bytes(), expected.as_bytes())
    {
        return Reply::text(200, challenge, "text/plain");
    }
    Reply::error(403, "Invalid webhook.")
}

fn whatsapp_webhook(ctx: &Ctx) -> Reply {
    let Some(doc) = config(ctx.store, "whatsapp") else {
        return Reply::error(404, "Channel is not configured.");
    };
    if !enabled(&doc) || doc_text(&doc, "mode") == "linked" {
        return Reply::error(404, "Channel is not configured.");
    }
    if ctx.body_bytes.len() > MAX_BODY_BYTES {
        return Reply::error(413, "Request payload exceeds limit.");
    }
    if ctx.body.is_null() {
        return Reply::error(400, "Invalid JSON.");
    }
    let accepted = match accept_whatsapp_payload(ctx.store, ctx.owner, &ctx.body, &doc) {
        Ok(accepted) => accepted,
        Err((status, message)) => return Reply::error(status, message),
    };
    if !accepted.events.is_empty() {
        let store = Arc::clone(ctx.store);
        let live = Arc::clone(ctx.live);
        let doc = doc.clone();
        thread::spawn(move || run_events(&store, &live, &doc, accepted.events));
    }
    Reply::ok(json!({ "ok": true }))
}

fn telegram_webhook(ctx: &Ctx) -> Reply {
    let Some(doc) = config(ctx.store, "telegram") else {
        return Reply::error(404, "Channel is not configured.");
    };
    if !enabled(&doc) {
        return Reply::error(404, "Channel is not configured.");
    }
    if ctx.body_bytes.len() > MAX_BODY_BYTES {
        return Reply::error(413, "Request payload exceeds limit.");
    }
    let Ok(secret) = vault::decrypt_secret(&doc_text(&doc, "webhookSecretEnc")) else {
        return Reply::error(401, "Invalid webhook.");
    };
    let provided = ctx
        .param("secret")
        .or_else(|| ctx.param("secret_token"))
        .unwrap_or_default();
    if secret.is_empty() || !constant_time_eq(provided.as_bytes(), secret.as_bytes()) {
        return Reply::error(401, "Invalid webhook.");
    }
    if ctx.body.is_null() {
        return Reply::error(400, "Invalid JSON.");
    }
    let accepted = match accept_telegram_update(ctx.store, ctx.owner, &ctx.body, &doc) {
        Ok(accepted) => accepted,
        Err((status, message)) => return Reply::error(status, message),
    };
    if !accepted.events.is_empty() {
        let store = Arc::clone(ctx.store);
        let live = Arc::clone(ctx.live);
        let doc = doc.clone();
        thread::spawn(move || run_events(&store, &live, &doc, accepted.events));
    }
    Reply::ok(json!({ "ok": true }))
}

fn accept_whatsapp_payload(
    store: &Store,
    owner: &str,
    payload: &Value,
    doc: &Value,
) -> Result<Accepted, (u16, String)> {
    let account_id = doc_text(doc, "phoneNumberId");
    let allowed = doc_text(doc, "allowedNumber");
    if account_id.is_empty() || !valid_number(&allowed) {
        return Err((404, "Channel is not configured.".to_string()));
    }
    let Some(entries) = payload.get("entry").and_then(Value::as_array) else {
        return Err((400, "Invalid JSON.".to_string()));
    };
    let mut events = Vec::new();
    let mut replayed = 0usize;
    for entry in entries.iter().take(100) {
        let Some(changes) = entry.get("changes").and_then(Value::as_array) else {
            continue;
        };
        for change in changes.iter().take(100) {
            if change.get("field").and_then(Value::as_str) != Some("messages") {
                continue;
            }
            let Some(value) = change.get("value") else {
                continue;
            };
            let phone_number_id = pointer_text(value, "/metadata/phone_number_id");
            if phone_number_id != account_id {
                continue;
            }
            let Some(messages) = value.get("messages").and_then(Value::as_array) else {
                continue;
            };
            for raw in messages.iter().take(200) {
                let Some(message_id) = raw.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let message_id = message_id.trim();
                if message_id.is_empty() || message_id.len() > 256 {
                    continue;
                }
                let Some(from) = raw.get("from").and_then(Value::as_str) else {
                    continue;
                };
                let from = from.trim();
                if !valid_number(from) {
                    continue;
                }
                let Some(timestamp) = whatsapp_timestamp(raw.get("timestamp")) else {
                    continue;
                };
                if stale(timestamp) {
                    continue;
                }
                let key = format!("whatsapp:{account_id}:{message_id}");
                if !mark_update(store, owner, &key, "whatsapp", timestamp.timestamp()) {
                    replayed += 1;
                    continue;
                }
                let event =
                    parse_whatsapp_message(raw, &account_id, &allowed, from, timestamp, doc);
                let Some(event) = event else {
                    continue;
                };
                match event {
                    Event::Message(inbound) => {
                        if record_inbound(store, owner, &inbound) {
                            events.push(Event::Message(inbound));
                        } else {
                            replayed += 1;
                        }
                    }
                    Event::Pairing(inbound) => {
                        if record_discarded(store, owner, &inbound) {
                            events.push(Event::Pairing(inbound));
                        }
                    }
                    other => events.push(other),
                }
            }
        }
    }
    Ok(Accepted { events, replayed })
}

fn accept_telegram_update(
    store: &Store,
    owner: &str,
    update: &Value,
    doc: &Value,
) -> Result<Accepted, (u16, String)> {
    let Some(update_id) = update.get("update_id").and_then(Value::as_i64) else {
        return Err((400, "Invalid update.".to_string()));
    };
    if update_id < 0 || update_id.to_string().len() > 20 {
        return Err((400, "Invalid update.".to_string()));
    }
    let previous = doc.get("lastUpdateId").and_then(Value::as_i64).unwrap_or(0);
    if update_id <= previous {
        return Ok(Accepted {
            events: Vec::new(),
            replayed: 1,
        });
    }
    let token = vault::decrypt_secret(&doc_text(doc, "tokenEnc")).map_err(|_| {
        (
            503,
            "Could not read the saved Telegram token. Reconnect the channel.".to_string(),
        )
    })?;
    let Some(account_id) = token.split(':').next().map(str::to_string) else {
        return Err((
            503,
            "Could not read the saved Telegram token. Reconnect the channel.".to_string(),
        ));
    };
    let key = format!("telegram:{account_id}:{update_id}");
    if !mark_update(store, owner, &key, "telegram", update_id) {
        return Ok(Accepted {
            events: Vec::new(),
            replayed: 1,
        });
    }
    let mut events = Vec::new();
    let mut replayed = 0usize;
    if let Some(callback) = update.get("callback_query") {
        if let Some(TelegramEvent::Approval {
            message_id,
            approved,
            callback_id,
        }) = parse_telegram_callback(callback, &account_id, &doc_text(doc, "allowedUserId"))
        {
            events.push(Event::Approval {
                message_id,
                approved,
                callback_id,
            });
        }
    } else if let Some(reaction) = update.get("message_reaction") {
        if let Some(TelegramEvent::Reaction {
            message_id,
            reaction,
        }) = parse_telegram_reaction(reaction, &doc_text(doc, "allowedUserId"))
        {
            events.push(Event::Reaction {
                provider: "telegram".to_string(),
                account_id: account_id.clone(),
                sender_id: doc_text(doc, "allowedUserId"),
                message_id,
                reaction,
            });
        }
    } else if let Some(message) = update.get("message") {
        let allowed = doc_text(doc, "allowedUserId");
        match parse_telegram_message(message, &account_id, &allowed, doc) {
            Some(TelegramEvent::Message(inbound)) => {
                if inbound.pairing_code.is_some() {
                    if record_discarded(store, owner, &inbound) {
                        events.push(Event::Pairing(inbound));
                    }
                } else if record_inbound(store, owner, &inbound) {
                    events.push(Event::Message(inbound));
                } else {
                    replayed += 1;
                }
            }
            Some(TelegramEvent::Reaction {
                message_id,
                reaction,
            }) => {
                events.push(Event::Reaction {
                    provider: "telegram".to_string(),
                    account_id: account_id.clone(),
                    sender_id: allowed,
                    message_id,
                    reaction,
                });
            }
            Some(TelegramEvent::Approval {
                message_id,
                approved,
                callback_id,
            }) => events.push(Event::Approval {
                message_id,
                approved,
                callback_id,
            }),
            None => {}
        }
    }
    patch_config(
        store,
        "telegram",
        &json!({ "lastUpdateId": update_id, "available": true, "lastError": Value::Null }),
    );
    Ok(Accepted { events, replayed })
}

fn whatsapp_timestamp(value: Option<&Value>) -> Option<DateTime<Utc>> {
    let value = value?;
    let seconds = match value {
        Value::Number(number) => number.as_i64()?,
        Value::String(raw) => raw.trim().parse::<i64>().ok()?,
        _ => return None,
    };
    if seconds <= 0 {
        return None;
    }
    DateTime::from_timestamp(seconds, 0)
}

fn stale(at: DateTime<Utc>) -> bool {
    let delta = now().signed_duration_since(at);
    delta.num_seconds() > MAX_UPDATE_AGE_SECONDS || delta.num_seconds() < -MAX_FUTURE_SECONDS
}

fn mark_update(store: &Store, owner: &str, key: &str, provider: &str, update_id: i64) -> bool {
    if store.count(UPDATES) > 5_000 {
        for (id, _) in store.pairs(UPDATES).into_iter().take(1_000) {
            store.delete(UPDATES, &id);
        }
    }
    store.put_once(
        UPDATES,
        key,
        &json!({
            "id": key,
            "owner": owner,
            "provider": provider,
            "updateId": update_id,
            "createdAt": iso_now()
        }),
    )
}

fn parse_whatsapp_message(
    raw: &Value,
    account_id: &str,
    allowed: &str,
    from: &str,
    sent_at: DateTime<Utc>,
    doc: &Value,
) -> Option<Event> {
    let message_id = raw.get("id").and_then(Value::as_str)?.trim().to_string();
    let kind = raw.get("type").and_then(Value::as_str).unwrap_or_default();
    if kind == "reaction" {
        let reaction = raw.get("reaction")?;
        let target = pointer_text(reaction, "/message_id");
        if target.is_empty() || target.len() > 256 {
            return None;
        }
        if from != allowed {
            return None;
        }
        let emoji = pointer_text(reaction, "/emoji");
        let reaction = if emoji.is_empty() {
            None
        } else {
            Some(clip(&emoji, 64))
        };
        return Some(Event::Reaction {
            provider: "whatsapp".to_string(),
            account_id: account_id.to_string(),
            sender_id: from.to_string(),
            message_id: target,
            reaction,
        });
    }
    let text = match kind {
        "text" => pointer_text(raw, "/text/body"),
        "image" | "document" | "video" | "audio" | "sticker" => {
            pointer_text(raw, &format!("/{kind}/caption"))
        }
        "location" | "contacts" => String::new(),
        _ => return None,
    };
    if text.chars().count() > MAX_TEXT_CHARS {
        return None;
    }
    let attachments = whatsapp_attachments(raw, kind);
    if from != allowed {
        let code = extract_pairing_code(&text);
        let code = code?;
        if !pairing_matches(doc, &code) {
            return None;
        }
        return Some(Event::Pairing(Box::new(Inbound {
            provider: "whatsapp".to_string(),
            account_id: account_id.to_string(),
            sender_id: from.to_string(),
            message_id: message_id.clone(),
            thread_id: format!("whatsapp:{from}"),
            topic_id: None,
            text: String::new(),
            reply_to: None,
            sent_at: iso(sent_at),
            attachments: Vec::new(),
            source_id: source_id("whatsapp", account_id, &message_id),
            sender_name: "Your other phone".to_string(),
            sender_username: None,
            pairing_code: Some(code),
        })));
    }
    if text.is_empty() && attachments.is_empty() {
        return None;
    }
    let reply_to = pointer_text(raw, "/context/id");
    Some(Event::Message(Box::new(Inbound {
        provider: "whatsapp".to_string(),
        account_id: account_id.to_string(),
        sender_id: from.to_string(),
        message_id: message_id.clone(),
        thread_id: format!("whatsapp:{from}"),
        topic_id: None,
        text: text.trim().to_string(),
        reply_to: if reply_to.is_empty() || reply_to.len() > 256 {
            None
        } else {
            Some(reply_to)
        },
        sent_at: iso(sent_at),
        attachments,
        source_id: source_id("whatsapp", account_id, &message_id),
        sender_name: String::new(),
        sender_username: None,
        pairing_code: None,
    })))
}

fn whatsapp_attachments(raw: &Value, kind: &str) -> Vec<Value> {
    if kind == "location" {
        let location = raw.get("location").cloned().unwrap_or(Value::Null);
        if location.is_object() {
            return vec![json!({
                "name": "location.json",
                "mimeType": "application/json",
                "size": 0,
                "source": "location"
            })];
        }
        return Vec::new();
    }
    if kind == "contacts" {
        return vec![json!({
            "name": "contact.json",
            "mimeType": "application/json",
            "size": 0,
            "source": "contact"
        })];
    }
    let Some(media) = raw.get(kind).filter(|value| value.is_object()) else {
        return Vec::new();
    };
    let mime = pointer_text(media, "/mime_type");
    let size = media
        .get("file_size")
        .and_then(Value::as_i64)
        .unwrap_or_default()
        .max(0);
    let name = match kind {
        "document" => pointer_text(media, "/filename"),
        "image" => "image.jpg".to_string(),
        "video" => "video.mp4".to_string(),
        "audio" => "voice.ogg".to_string(),
        "sticker" => "sticker.webp".to_string(),
        _ => String::new(),
    };
    let name = if name.is_empty() {
        "file".to_string()
    } else {
        clip(&name, 255)
    };
    let mime = if mime.is_empty() {
        match kind {
            "image" | "sticker" => "image/jpeg".to_string(),
            "video" => "video/mp4".to_string(),
            "audio" => "audio/ogg".to_string(),
            _ => "application/octet-stream".to_string(),
        }
    } else {
        clip(&mime, 200)
    };
    let mut attachment = json!({
        "name": name,
        "mimeType": mime,
        "size": size
    });
    if kind == "audio" {
        attachment["voice"] = json!(true);
    }
    if kind == "sticker" {
        attachment["source"] = json!("sticker");
    }
    if size > MAX_MEDIA_BYTES {
        attachment["tooLarge"] = json!(true);
    }
    vec![attachment]
}

fn parse_telegram_message(
    message: &Value,
    account_id: &str,
    allowed: &str,
    doc: &Value,
) -> Option<TelegramEvent> {
    let message_id = message.get("message_id").and_then(Value::as_i64)?;
    if message_id < 0 || message_id.to_string().len() > 20 {
        return None;
    }
    let date = message.get("date").and_then(Value::as_i64)?;
    if date <= 0 {
        return None;
    }
    let at = DateTime::from_timestamp(date, 0)?;
    if stale(at) {
        return None;
    }
    let from_id = message.pointer("/from/id").and_then(Value::as_i64)?;
    let chat_id = message.pointer("/chat/id").and_then(Value::as_i64)?;
    if from_id <= 0 || from_id != chat_id {
        return None;
    }
    if message.pointer("/from/is_bot").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    if message.pointer("/chat/type").and_then(Value::as_str) != Some("private") {
        return None;
    }
    let text = pointer_text(message, "/text");
    let caption = pointer_text(message, "/caption");
    let body = if text.is_empty() { &caption } else { &text };
    if body.chars().count() > MAX_TEXT_CHARS {
        return None;
    }
    let sender = from_id.to_string();
    if text.starts_with("/start") {
        if let Some(code) = extract_pairing_code(&text) {
            if !pairing_matches(doc, &code) {
                return None;
            }
            let sender_name = [
                pointer_text(message, "/from/first_name"),
                pointer_text(message, "/from/last_name"),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<String>>()
            .join(" ");
            let username = pointer_text(message, "/from/username");
            return Some(TelegramEvent::Message(Box::new(Inbound {
                provider: "telegram".to_string(),
                account_id: account_id.to_string(),
                sender_id: sender.clone(),
                message_id: message_id.to_string(),
                thread_id: format!("telegram:{chat_id}"),
                topic_id: None,
                text: String::new(),
                reply_to: None,
                sent_at: iso(at),
                attachments: Vec::new(),
                source_id: source_id("telegram", account_id, &format!("{chat_id}:{message_id}")),
                sender_name: if sender_name.is_empty() {
                    "your Telegram account".to_string()
                } else {
                    clip(&sender_name, 200)
                },
                sender_username: if username.is_empty() || username.len() > 64 {
                    None
                } else {
                    Some(username)
                },
                pairing_code: Some(code),
            })));
        }
        return None;
    }
    if sender != allowed {
        return None;
    }
    let attachments = telegram_attachments(message);
    if body.is_empty() && attachments.is_empty() {
        return None;
    }
    let topic_id = if message.get("is_topic_message").and_then(Value::as_bool) == Some(true) {
        message
            .get("message_thread_id")
            .and_then(Value::as_i64)
            .filter(|value| *value > 0)
            .map(|value| value.to_string())
    } else {
        None
    };
    let reply_to = message
        .pointer("/reply_to_message/message_id")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .filter(|value| topic_id.as_deref() != Some(value.to_string().as_str()))
        .map(|value| format!("{chat_id}:{value}"));
    Some(TelegramEvent::Message(Box::new(Inbound {
        provider: "telegram".to_string(),
        account_id: account_id.to_string(),
        sender_id: sender,
        message_id: message_id.to_string(),
        thread_id: format!("telegram:{chat_id}"),
        topic_id,
        text: body.to_string(),
        reply_to,
        sent_at: iso(at),
        attachments,
        source_id: source_id("telegram", account_id, &format!("{chat_id}:{message_id}")),
        sender_name: String::new(),
        sender_username: None,
        pairing_code: None,
    })))
}

fn telegram_file(
    media: &Value,
    name: &str,
    mime: &str,
    voice: bool,
    source: Option<&str>,
) -> Value {
    let declared = media
        .get("file_size")
        .and_then(Value::as_i64)
        .unwrap_or_default()
        .max(0);
    let file_name = pointer_text(media, "/file_name");
    let mime_type = pointer_text(media, "/mime_type");
    let mut attachment = json!({
        "name": if file_name.is_empty() { name.to_string() } else { clip(&file_name, 255) },
        "mimeType": if mime_type.is_empty() { mime.to_string() } else { clip(&mime_type, 200) },
        "size": declared,
        "voice": voice
    });
    if let Some(source) = source {
        attachment["source"] = json!(source);
    }
    if declared > MAX_MEDIA_BYTES {
        attachment["tooLarge"] = json!(true);
    }
    attachment
}

fn telegram_attachments(message: &Value) -> Vec<Value> {
    let mut attachments: Vec<Value> = Vec::new();
    if let Some(photo) = message
        .get("photo")
        .and_then(Value::as_array)
        .and_then(|photos| photos.last())
    {
        attachments.push(telegram_file(photo, "photo.jpg", "image/jpeg", false, None));
    }
    for (key, name, mime) in [
        ("document", "file", "application/octet-stream"),
        ("video", "video.mp4", "video/mp4"),
        ("audio", "audio.mp3", "audio/mpeg"),
        ("animation", "animation.mp4", "video/mp4"),
        ("video_note", "video-note.mp4", "video/mp4"),
    ] {
        if let Some(media) = message.get(key).filter(|value| value.is_object()) {
            attachments.push(telegram_file(media, name, mime, false, None));
        }
    }
    if let Some(voice) = message.get("voice").filter(|value| value.is_object()) {
        attachments.push(telegram_file(voice, "voice.ogg", "audio/ogg", true, None));
    }
    if let Some(sticker) = message.get("sticker").filter(|value| value.is_object()) {
        attachments.push(telegram_file(
            sticker,
            "sticker.webp",
            "image/webp",
            false,
            Some("sticker"),
        ));
    }
    if message.get("location").is_some() || message.get("venue").is_some() {
        attachments.push(json!({
            "name": "location.json",
            "mimeType": "application/json",
            "size": 0,
            "source": "location"
        }));
    }
    if message.get("contact").is_some() {
        attachments.push(json!({
            "name": "contact.json",
            "mimeType": "application/json",
            "size": 0,
            "source": "contact"
        }));
    }
    attachments.truncate(MAX_ATTACHMENTS);
    attachments
}

fn parse_telegram_reaction(reaction: &Value, allowed: &str) -> Option<TelegramEvent> {
    let message_id = reaction.get("message_id").and_then(Value::as_i64)?;
    if message_id < 0 {
        return None;
    }
    let user = reaction.pointer("/user/id").and_then(Value::as_i64)?;
    let chat = reaction.pointer("/chat/id").and_then(Value::as_i64)?;
    if allowed.is_empty() || user.to_string() != allowed || user != chat {
        return None;
    }
    if reaction.pointer("/chat/type").and_then(Value::as_str) != Some("private") {
        return None;
    }
    let items = reaction.get("new_reaction").and_then(Value::as_array)?;
    if items.len() > 10 {
        return None;
    }
    let emoji = items
        .iter()
        .rev()
        .find(|item| item.get("type").and_then(Value::as_str) == Some("emoji"))
        .and_then(|item| item.get("emoji").and_then(Value::as_str))
        .map(|value| clip(value, 64));
    if !items.is_empty() && emoji.is_none() {
        return None;
    }
    if let Some(value) = &emoji
        && !TELEGRAM_REACTIONS
            .split_whitespace()
            .any(|known| known == value)
    {
        return None;
    }
    Some(TelegramEvent::Reaction {
        message_id: format!("{chat}:{message_id}"),
        reaction: emoji,
    })
}

fn parse_telegram_callback(
    callback: &Value,
    account_id: &str,
    allowed: &str,
) -> Option<TelegramEvent> {
    let id = pointer_text(callback, "/id");
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    let approved = match callback.get("data").and_then(Value::as_str) {
        Some("nod:approval:yes") => true,
        Some("nod:approval:no") => false,
        _ => return None,
    };
    if callback.pointer("/from/is_bot").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    let from = callback.pointer("/from/id").and_then(Value::as_i64)?;
    let message_from = callback
        .pointer("/message/from/id")
        .and_then(Value::as_i64)?;
    let chat = callback
        .pointer("/message/chat/id")
        .and_then(Value::as_i64)?;
    if allowed.is_empty()
        || from.to_string() != allowed
        || message_from.to_string() != account_id
        || chat != from
    {
        return None;
    }
    if callback
        .pointer("/message/chat/type")
        .and_then(Value::as_str)
        != Some("private")
    {
        return None;
    }
    let message_id = callback
        .pointer("/message/message_id")
        .and_then(Value::as_i64)
        .filter(|value| *value > 0)?;
    Some(TelegramEvent::Approval {
        message_id: format!("{chat}:{message_id}"),
        approved,
        callback_id: id,
    })
}

fn extract_pairing_code(value: &str) -> Option<String> {
    let mut parts = value.split_whitespace();
    let first = parts.next()?;
    if first != "/start" {
        return None;
    }
    let code = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if !(16..=64).contains(&code.len())
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return None;
    }
    Some(code.to_string())
}

fn pairing_matches(doc: &Value, code: &str) -> bool {
    let expected = doc_text(doc, "pairingHash");
    let expiry = doc_text(doc, "pairingExpiresAt");
    if expected.is_empty() || crate::util::parse_iso(&expiry).is_none_or(|at| at <= now()) {
        return false;
    }
    let actual = pairing_hash(code);
    constant_time_eq(expected.as_bytes(), actual.as_bytes())
}

fn source_id(provider: &str, account_id: &str, message_id: &str) -> String {
    format!("channel:{provider}:{account_id}:{message_id}")
}

fn conversation_for(inbound: &Inbound) -> String {
    let provider = inbound.provider.as_str();
    let digest = Sha256::digest(
        json!([inbound.account_id.as_str(), inbound.sender_id.as_str()])
            .to_string()
            .as_bytes(),
    );
    let hex = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{provider}:{}", &hex[..32])
}

fn inbound_uuid(owner: &str, source: &str) -> String {
    let mut digest = Sha256::digest(json!([owner, source]).to_string().as_bytes());
    digest[6] = (digest[6] & 0x0f) | 0x80;
    digest[8] = (digest[8] & 0x3f) | 0x80;
    let hex = digest
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn record_inbound(store: &Store, owner: &str, inbound: &Inbound) -> bool {
    store.put_once(
        INBOX,
        &inbound.source_id,
        &json!({
            "id": inbound.source_id.as_str(),
            "owner": owner,
            "provider": inbound.provider.as_str(),
            "accountId": inbound.account_id.as_str(),
            "senderId": inbound.sender_id.as_str(),
            "messageId": inbound.message_id.as_str(),
            "threadId": inbound.thread_id.as_str(),
            "topicId": inbound.topic_id.clone(),
            "text": inbound.text.as_str(),
            "replyToMessageId": inbound.reply_to.clone(),
            "sentAt": inbound.sent_at.as_str(),
            "receivedAt": iso_now(),
            "attachments": inbound.attachments.clone(),
            "channel": conversation_for(inbound),
            "conversationThreadId": Value::Null,
            "state": "submitted",
            "message_id": inbound_uuid(owner, &inbound.source_id)
        }),
    )
}

fn record_discarded(store: &Store, owner: &str, inbound: &Inbound) -> bool {
    store.put_once(
        INBOX,
        &inbound.source_id,
        &json!({
            "id": inbound.source_id.as_str(),
            "owner": owner,
            "provider": inbound.provider.as_str(),
            "accountId": inbound.account_id.as_str(),
            "senderId": inbound.sender_id.as_str(),
            "messageId": inbound.message_id.as_str(),
            "threadId": inbound.thread_id.as_str(),
            "topicId": inbound.topic_id.clone(),
            "text": inbound.text.as_str(),
            "replyToMessageId": inbound.reply_to.clone(),
            "sentAt": inbound.sent_at.as_str(),
            "receivedAt": iso_now(),
            "attachments": inbound.attachments.clone(),
            "channel": conversation_for(inbound),
            "conversationThreadId": Value::Null,
            "state": "discarded",
            "message_id": inbound_uuid(owner, &inbound.source_id)
        }),
    )
}

fn run_events(store: &Arc<Store>, live: &Arc<Live>, doc: &Value, events: Vec<Event>) {
    for event in events {
        match event {
            Event::Message(inbound) => deliver_inbound(store, live, doc, &inbound),
            Event::Pairing(inbound) => {
                if complete_pairing(store, inbound.as_ref()) {
                    let notice = Inbound {
                        provider: inbound.provider.clone(),
                        account_id: inbound.account_id.clone(),
                        sender_id: inbound.sender_id.clone(),
                        message_id: inbound.message_id.clone(),
                        thread_id: inbound.thread_id.clone(),
                        topic_id: None,
                        text: "Connected. You can message Nod here now.".to_string(),
                        reply_to: None,
                        sent_at: iso_now(),
                        attachments: Vec::new(),
                        source_id: inbound.source_id.clone(),
                        sender_name: String::new(),
                        sender_username: None,
                        pairing_code: None,
                    };
                    let _ = send_text(store, live, &notice, &notice.text);
                }
            }
            Event::Reaction {
                provider,
                account_id,
                sender_id,
                message_id,
                reaction,
            } => apply_reaction(
                store,
                &provider,
                &account_id,
                &sender_id,
                &message_id,
                reaction,
            ),
            Event::Approval {
                message_id,
                approved,
                callback_id,
            } => handle_approval(store, live, &message_id, approved, &callback_id),
        }
    }
    live.notify("channels");
}

fn complete_pairing(store: &Store, inbound: &Inbound) -> bool {
    let Some(mut doc) = config(store, &inbound.provider) else {
        return false;
    };
    if !enabled(&doc) {
        return false;
    }
    let expected = doc_text(&doc, "pairingHash");
    let expiry = doc_text(&doc, "pairingExpiresAt");
    if expected.is_empty() || crate::util::parse_iso(&expiry).is_none_or(|at| at <= now()) {
        return false;
    }
    let Some(code) = pairing_code_from_event(inbound) else {
        return false;
    };
    if !constant_time_eq(expected.as_bytes(), pairing_hash(&code).as_bytes()) {
        return false;
    }
    if inbound.provider == "telegram" {
        let Ok(token) = vault::decrypt_secret(&doc_text(&doc, "tokenEnc")) else {
            return false;
        };
        if token.split(':').next().unwrap_or_default() != inbound.account_id.as_str() {
            return false;
        }
        doc["allowedUserId"] = json!(inbound.sender_id.as_str());
        doc["pairedUser"] = json!(inbound.sender_name.as_str());
        doc["pairedUsername"] = match &inbound.sender_username {
            Some(value) => json!(value),
            None => Value::Null,
        };
    } else {
        let number = inbound.sender_id.trim_start_matches('+');
        if !valid_number(number) {
            return false;
        }
        doc["allowedNumber"] = json!(number);
        doc["pairedUser"] = json!(format!("+{number}"));
    }
    doc["pairingHash"] = Value::Null;
    doc["pairingExpiresAt"] = Value::Null;
    doc["pairingCandidate"] = Value::Null;
    doc["available"] = json!(true);
    save_config(store, &inbound.provider, &doc);
    true
}

fn pairing_code_from_event(inbound: &Inbound) -> Option<String> {
    inbound.pairing_code.clone()
}

fn apply_reaction(
    store: &Store,
    provider: &str,
    account_id: &str,
    sender_id: &str,
    provider_message_id: &str,
    reaction: Option<String>,
) {
    if reaction
        .as_ref()
        .is_some_and(|value| value.chars().count() > 64)
    {
        return;
    }
    let Some(outbox) = store.all(OUTBOX).into_iter().find(|row| {
        pointer_text(row, "/provider") == provider
            && pointer_text(row, "/accountId") == account_id
            && row
                .get("providerMessageIds")
                .and_then(Value::as_array)
                .is_some_and(|ids| {
                    ids.iter()
                        .any(|id| id.as_str() == Some(provider_message_id))
                })
    }) else {
        return;
    };
    let message_id = pointer_text(&outbox, "/messageId");
    if message_id.is_empty() {
        return;
    }
    let Some(mut message) = store.get("messages", &message_id) else {
        return;
    };
    message["reaction"] = match reaction.as_ref() {
        Some(value) => json!(value),
        None => Value::Null,
    };
    let _ = store.put("messages", &message_id, &message);
    let _ = store.put(
        REACTIONS,
        &format!("{provider}:{account_id}:{provider_message_id}:{}", uuid()),
        &json!({
            "provider": provider,
            "accountId": account_id,
            "senderId": sender_id,
            "messageId": provider_message_id,
            "reaction": reaction,
            "at": iso_now()
        }),
    );
}

fn find_approval_id(store: &Store, provider_message_id: &str) -> Option<String> {
    let outbox = store.all(OUTBOX).into_iter().find(|row| {
        row.get("providerMessageIds")
            .and_then(Value::as_array)
            .is_some_and(|ids| {
                ids.iter()
                    .any(|id| id.as_str() == Some(provider_message_id))
            })
    })?;
    for key in ["approvalId", "approval_id"] {
        let value = pointer_text(&outbox, &format!("/{key}"));
        if !value.is_empty() {
            return Some(value);
        }
    }
    let message_id = pointer_text(&outbox, "/messageId");
    let message = store.get("messages", &message_id)?;
    for key in ["approvalId", "approval_id"] {
        let value = pointer_text(&message, &format!("/{key}"));
        if !value.is_empty() {
            return Some(value);
        }
    }
    None
}

fn handle_approval(
    store: &Arc<Store>,
    live: &Arc<Live>,
    provider_message_id: &str,
    approved: bool,
    callback_id: &str,
) {
    let (notice, answered) = match find_approval_id(store, provider_message_id) {
        Some(approval_id) => match decide_approval(store, live, &approval_id, approved) {
            Ok(()) => ("Answer recorded.", true),
            Err(_) => ("No answer was recorded for this tap.", false),
        },
        None => ("No answer was recorded for this tap.", false),
    };
    answer_callback(store, callback_id, notice);
    if answered {
        clear_telegram_reply_markup(store, provider_message_id);
    }
}

fn decide_approval(
    store: &Arc<Store>,
    live: &Arc<Live>,
    approval_id: &str,
    approved: bool,
) -> Result<(), String> {
    let runtime = live
        .runtime()
        .ok_or_else(|| "The runtime is not ready.".to_string())?;
    let path = format!("/api/approvals/{approval_id}/decision");
    let query = HashMap::new();
    let body = json!({ "decision": if approved { "allow" } else { "deny" } });
    let empty: &[u8] = &[];
    let ctx = Ctx {
        method: "POST",
        path: &path,
        query: &query,
        body,
        body_bytes: empty,
        content_type: "application/json",
        store,
        live,
        runtime: &runtime,
        owner: crate::api::OWNER,
    };
    match super::approvals::handle(&ctx) {
        Some(reply) if reply.status == 200 => Ok(()),
        Some(reply) => Err(reply
            .body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("The approval was not recorded.")
            .to_string()),
        None => Err("The approval endpoint is unavailable.".to_string()),
    }
}

fn answer_callback(store: &Store, callback_id: &str, notice: &str) {
    let Some(doc) = config(store, "telegram") else {
        return;
    };
    let Ok(token) = vault::decrypt_secret(&doc_text(&doc, "tokenEnc")) else {
        return;
    };
    if token.is_empty() {
        return;
    }
    let _ = telegram_request(
        &token,
        "answerCallbackQuery",
        &json!({ "callback_query_id": callback_id, "text": notice }),
    );
}

fn clear_telegram_reply_markup(store: &Store, provider_message_id: &str) {
    let Some((chat_raw, msg_raw)) = provider_message_id.split_once(':') else {
        return;
    };
    let (Ok(chat_id), Ok(message_id)) = (chat_raw.parse::<i64>(), msg_raw.parse::<i64>()) else {
        return;
    };
    let Some(doc) = config(store, "telegram") else {
        return;
    };
    let Ok(token) = vault::decrypt_secret(&doc_text(&doc, "tokenEnc")) else {
        return;
    };
    if token.is_empty() {
        return;
    }
    let _ = telegram_request(
        &token,
        "editMessageReplyMarkup",
        &json!({
            "chat_id": chat_id,
            "message_id": message_id,
            "reply_markup": { "inline_keyboard": [] }
        }),
    );
}

#[cfg_attr(not(test), allow(dead_code))]
fn format_telegram_choice_label(index: usize, label: &str, max_chars: usize) -> String {
    let full = format!("{}. {}", index + 1, label.trim());
    if full.chars().count() <= max_chars {
        return full;
    }
    if max_chars <= 1 {
        return full.chars().take(max_chars).collect();
    }
    let mut clipped: String = full.chars().take(max_chars - 1).collect();
    clipped.push('…');
    clipped
}

fn main_thread(store: &Store) -> Option<String> {
    bots::main_bot(store)
        .map(|bot| doc_text(&bot, "threadId"))
        .filter(|value| !value.is_empty())
}

fn answer_channel(store: &Store, live: &Live, text: &str, channel: &str) -> String {
    if let Some(reply) = chat::accept_channel_reply(store, live, text, channel) {
        return reply;
    }
    let bot_id = bots::main_bot(store)
        .map(|bot| doc_text(&bot, "id"))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| bots::MAIN_BOT_ID.to_string());
    let system = bots::build_system_prompt(store, &bot_id, false);
    match crate::llm::complete_with_selection(
        store,
        None,
        None,
        Some(&system),
        &[("user".to_string(), text.to_string())],
    ) {
        Ok(output) => output.text,
        Err(error) if error == crate::llm::DEMO => crate::llm::demo_reply(text),
        Err(error) => format!("Could not answer right now: {error}"),
    }
}

fn choice_line(option: &Value) -> Option<String> {
    let label = pointer_text(option, "/label");
    if label.is_empty() {
        return None;
    }
    let description = pointer_text(option, "/description");
    let line = if description.is_empty() || description.eq_ignore_ascii_case(&label) {
        label
    } else {
        format!("{label}: {description}")
    };
    let safe = channel_text(&line);
    if safe.secure_action || safe.artifact || safe.text.is_empty() {
        None
    } else {
        Some(safe.text)
    }
}

fn open_choice_lines(store: &Store, thread: &str) -> Vec<String> {
    let Some(card) = store.all(CARD_INTERACTIONS).into_iter().rev().find(|row| {
        pointer_text(row, "/owner") == crate::api::OWNER
            && pointer_text(row, "/threadId") == thread
            && pointer_text(row, "/status") == "open"
    }) else {
        return Vec::new();
    };
    let Some(options) = card.get("options").and_then(Value::as_array) else {
        return Vec::new();
    };
    options
        .iter()
        .take(6)
        .enumerate()
        .filter_map(|(index, option)| {
            choice_line(option).map(|line| format!("{}. {line}", index + 1))
        })
        .collect()
}

fn with_choices(store: &Store, thread: Option<&str>, text: &str) -> String {
    let Some(thread) = thread else {
        return text.to_string();
    };
    let lines = open_choice_lines(store, thread);
    if lines.is_empty() {
        return text.to_string();
    }
    format!("{text}\n\n{}", lines.join("\n"))
}

struct ChannelText {
    text: String,
    secure_action: bool,
    artifact: bool,
}

fn private_link(url: &str) -> (bool, bool) {
    let lower = url.to_ascii_lowercase();
    let mut secure = false;
    let artifact = lower.starts_with("/api/artifacts") || lower.contains("/api/artifacts/");
    if lower.starts_with("/vault")
        || lower.starts_with("/trust?add")
        || lower.starts_with("/browser")
        || lower.starts_with("/credentials")
        || lower.starts_with("/payments")
        || lower.starts_with("/approvals")
    {
        secure = true;
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let rest = lower
            .split_once("://")
            .map(|(_, value)| value)
            .unwrap_or(&lower);
        let host = rest
            .split(['/', '#', '?'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('.');
        let hostname = host.split(':').next().unwrap_or(host);
        if hostname == "localhost"
            || hostname.ends_with(".localhost")
            || hostname == "127.0.0.1"
            || hostname == "0.0.0.0"
            || host == "[::1]"
        {
            secure = true;
        }
        if let Some(index) = rest.find('/') {
            let path = &rest[index..];
            if path.starts_with("/vault")
                || path.starts_with("/trust?add")
                || path.starts_with("/browser")
                || path.starts_with("/credentials")
                || path.starts_with("/payments")
                || path.starts_with("/approvals")
            {
                secure = true;
            }
        }
    }
    (secure, artifact)
}

fn starts_with_ascii(text: &[char], index: usize, needle: &str) -> bool {
    for (at, expected) in (index..).zip(needle.chars()) {
        let Some(found) = text.get(at) else {
            return false;
        };
        if !found.eq_ignore_ascii_case(&expected) {
            return false;
        }
    }
    true
}

fn channel_text(input: &str) -> ChannelText {
    let chars: Vec<char> = input.chars().collect();
    let mut text = String::new();
    let mut secure_action = false;
    let mut artifact = false;
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '['
            && let Some(offset) = chars[index..].iter().position(|value| *value == ']')
            && let close = index + offset
            && chars.get(close + 1) == Some(&'(')
            && let Some(end_offset) = chars[close + 2..].iter().position(|value| *value == ')')
            && let end = close + 2 + end_offset
        {
            let url = chars[close + 2..end].iter().collect::<String>();
            let (secure, file) = private_link(&url);
            if secure || file {
                secure_action |= secure;
                artifact |= file;
                text.extend(&chars[index + 1..close]);
                index = end + 1;
                continue;
            }
        }
        let url_prefix = ["http://", "https://"]
            .iter()
            .any(|prefix| starts_with_ascii(&chars, index, prefix));
        let path_prefix = [
            "/api/artifacts",
            "/vault",
            "/credentials",
            "/payments",
            "/approvals",
            "/browser",
        ]
        .iter()
        .any(|prefix| starts_with_ascii(&chars, index, prefix));
        if url_prefix || path_prefix {
            let mut end = index;
            while end < chars.len()
                && !chars[end].is_whitespace()
                && !matches!(chars[end], ')' | ']' | '<' | '>' | '"' | '`')
            {
                end += 1;
            }
            let url = chars[index..end].iter().collect::<String>();
            let (secure, file) = private_link(&url);
            if secure || file {
                secure_action |= secure;
                artifact |= file;
                index = end;
                continue;
            }
            text.extend(&chars[index..end]);
            index = end;
            continue;
        }
        text.push(chars[index]);
        index += 1;
    }
    ChannelText {
        text: text.trim().to_string(),
        secure_action,
        artifact,
    }
}

fn media_note(inbound: &Inbound) -> String {
    if inbound
        .attachments
        .iter()
        .any(|file| file.get("tooLarge").and_then(Value::as_bool) == Some(true))
    {
        return "That file is too large for the messaging channel. Attach a smaller file in Nod."
            .to_string();
    }
    "I received the file, but Nod cannot read it here yet. Attach it in Nod to send it to a task."
        .to_string()
}

fn deliver_inbound(store: &Arc<Store>, live: &Arc<Live>, _doc: &Value, inbound: &Inbound) {
    let channel = conversation_for(inbound);
    let reply = if inbound.text.trim().is_empty() && !inbound.attachments.is_empty() {
        media_note(inbound)
    } else {
        answer_channel(store, live, &inbound.text, &channel)
    };
    let safe = channel_text(&reply);
    let reply = if safe.secure_action {
        "Open Nod to continue privately.".to_string()
    } else if safe.text.is_empty() && safe.artifact {
        "Open Nod for the file.".to_string()
    } else {
        safe.text
    };
    if reply.trim().is_empty() {
        return;
    }
    let thread = main_thread(store);
    let reply = with_choices(store, thread.as_deref(), &reply);
    let limit = if inbound.provider == "telegram" {
        TELEGRAM_LIMIT
    } else {
        WHATSAPP_LIMIT
    };
    let reply = clip(&reply, limit);
    if reply.is_empty() {
        return;
    }
    if inbound.provider == "telegram" {
        typing(store, inbound);
    }
    match send_text(store, live, inbound, &reply) {
        Ok(provider_message_id) => record_outbound(store, inbound, &reply, &provider_message_id),
        Err(error) => set_error(store, live, &inbound.provider, Some(&error)),
    }
}

fn record_outbound(store: &Store, inbound: &Inbound, text: &str, provider_message_id: &str) {
    let message_id = uuid();
    let thread = main_thread(store).unwrap_or_default();
    let message = json!({
        "id": message_id.as_str(),
        "owner": crate::api::OWNER,
        "threadId": if thread.is_empty() { Value::Null } else { json!(thread) },
        "role": "assistant",
        "text": text,
        "createdAt": iso_now(),
        "attachments": [],
        "reaction": Value::Null,
        "deliveredChannel": conversation_for(inbound)
    });
    if store.put("messages", &message_id, &message).is_err() {
        return;
    }
    let _ = store.put(
        OUTBOX,
        &message_id,
        &json!({
            "id": message_id.as_str(),
            "owner": crate::api::OWNER,
            "messageId": message_id.as_str(),
            "sourceId": inbound.source_id.as_str(),
            "provider": inbound.provider.as_str(),
            "accountId": inbound.account_id.as_str(),
            "senderId": inbound.sender_id.as_str(),
            "threadId": inbound.thread_id.as_str(),
            "topicId": inbound.topic_id.clone(),
            "providerMessageId": provider_message_id,
            "providerMessageIds": [provider_message_id],
            "state": "sent",
            "text": text,
            "createdAt": iso_now(),
            "updatedAt": iso_now(),
            "replyToMessageId": inbound.reply_to.clone()
        }),
    );
}

fn typing(store: &Store, inbound: &Inbound) {
    let Some(doc) = config(store, "telegram") else {
        return;
    };
    let Ok(token) = vault::decrypt_secret(&doc_text(&doc, "tokenEnc")) else {
        return;
    };
    let Some((chat_id, _)) = telegram_target(inbound) else {
        return;
    };
    let mut payload = json!({ "chat_id": chat_id, "action": "typing" });
    if let Some(topic) = inbound
        .topic_id
        .as_deref()
        .and_then(|value| value.parse::<i64>().ok())
    {
        payload["message_thread_id"] = json!(topic);
    }
    let _ = telegram_request(&token, "sendChatAction", &payload);
}

fn telegram_target(inbound: &Inbound) -> Option<(i64, String)> {
    let chat = inbound.thread_id.strip_prefix("telegram:")?;
    let chat_id = chat.parse::<i64>().ok()?;
    if inbound.sender_id.parse::<i64>().ok()? != chat_id {
        return None;
    }
    Some((chat_id, chat.to_string()))
}

fn send_text(store: &Store, live: &Live, inbound: &Inbound, text: &str) -> Result<String, String> {
    if inbound.provider == "telegram" {
        send_telegram(store, inbound, text)
    } else {
        send_whatsapp(store, live, inbound, text)
    }
}

fn send_telegram(store: &Store, inbound: &Inbound, text: &str) -> Result<String, String> {
    let Some(doc) = config(store, "telegram") else {
        return Err("Channel is not configured.".to_string());
    };
    let token = vault::decrypt_secret(&doc_text(&doc, "tokenEnc")).map_err(|_| {
        "Could not read the saved Telegram token. Reconnect the channel.".to_string()
    })?;
    if token.is_empty() {
        return Err("Could not read the saved Telegram token. Reconnect the channel.".to_string());
    }
    let (chat_id, _) = telegram_target(inbound)
        .ok_or_else(|| "The Telegram target is unavailable.".to_string())?;
    let mut payload = json!({
        "chat_id": chat_id,
        "text": text,
        "link_preview_options": { "is_disabled": true }
    });
    if let Some(topic) = inbound
        .topic_id
        .as_deref()
        .and_then(|value| value.parse::<i64>().ok())
    {
        payload["message_thread_id"] = json!(topic);
    }
    if let Some(reply) = inbound
        .reply_to
        .as_deref()
        .and_then(|value| value.rsplit(':').next())
        .and_then(|value| value.parse::<i64>().ok())
    {
        payload["reply_parameters"] = json!({
            "message_id": reply,
            "allow_sending_without_reply": true
        });
    }
    let response = telegram_request(&token, "sendMessage", &payload)?;
    let provider_id = response
        .pointer("/result/message_id")
        .and_then(Value::as_i64)
        .ok_or_else(|| "Telegram did not confirm delivery.".to_string())?;
    Ok(format!("{chat_id}:{provider_id}"))
}

fn send_whatsapp(
    store: &Store,
    live: &Live,
    inbound: &Inbound,
    text: &str,
) -> Result<String, String> {
    let Some(doc) = config(store, "whatsapp") else {
        return Err("Channel is not configured.".to_string());
    };
    let access_token = vault::decrypt_secret(&doc_text(&doc, "accessTokenEnc")).map_err(|_| {
        "Could not read the saved WhatsApp token. Reconnect the channel.".to_string()
    })?;
    let phone_id = doc_text(&doc, "phoneNumberId");
    let to = inbound.sender_id.trim_start_matches('+');
    if access_token.is_empty() || phone_id.is_empty() || !valid_number(to) {
        return Err("The WhatsApp target is unavailable.".to_string());
    }
    let mut payload = json!({
        "messaging_product": "whatsapp",
        "recipient_type": "individual",
        "to": to,
        "type": "text",
        "text": { "preview_url": false, "body": text }
    });
    if let Some(reply) = &inbound.reply_to {
        payload["context"] = json!({ "message_id": reply });
    }
    let url = format!("https://graph.facebook.com/{WHATSAPP_GRAPH_VERSION}/{phone_id}/messages");
    let (pinned_url, agent) = match pinned_channel_agent(&url, StdDuration::from_secs(20)) {
        Ok(pair) => pair,
        Err(error) => {
            let message = format!("Could not reach WhatsApp to send the reply: {error}");
            set_error(store, live, "whatsapp", Some(&message));
            return Err(message);
        }
    };
    let response = match agent
        .post(&pinned_url)
        .set("Authorization", &format!("Bearer {access_token}"))
        .set("Content-Type", "application/json")
        .send_string(&payload.to_string())
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let detail = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                .unwrap_or_default();
            let detail = safe_error(&detail, std::slice::from_ref(&access_token));
            let message = format!("WhatsApp rejected the reply with status {status}: {detail}");
            set_error(store, live, "whatsapp", Some(&message));
            return Err(message);
        }
        Err(_) => {
            let message = "Could not reach WhatsApp to send the reply.".to_string();
            set_error(store, live, "whatsapp", Some(&message));
            return Err(message);
        }
    };
    let value = response_json(response, "WhatsApp")?;
    let id = value
        .pointer("/messages/0/id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "WhatsApp did not confirm delivery.".to_string())?;
    set_error(store, live, "whatsapp", None);
    Ok(id)
}

fn set_error(store: &Store, live: &Live, provider: &str, error: Option<&str>) {
    patch_config(
        store,
        provider,
        &json!({
            "lastError": match error {
                Some(value) => json!(value.chars().take(300).collect::<String>()),
                None => Value::Null
            }
        }),
    );
    live.notify("channels");
}

fn spawn_telegram_poller(store: Arc<Store>, live: Arc<Live>) {
    if poller_flag().swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(move || {
        while let Some(doc) = config(&store, "telegram") {
            if !enabled(&doc) || doc_text(&doc, "mode") == "webhook" {
                break;
            }
            let Ok(token) = vault::decrypt_secret(&doc_text(&doc, "tokenEnc")) else {
                set_error(
                    &store,
                    &live,
                    "telegram",
                    Some("Could not read the saved Telegram token. Reconnect the channel."),
                );
                break;
            };
            if token.is_empty() {
                set_error(
                    &store,
                    &live,
                    "telegram",
                    Some("Could not read the saved Telegram token. Reconnect the channel."),
                );
                break;
            }
            let offset = doc.get("lastUpdateId").and_then(Value::as_i64).unwrap_or(0);
            let payload = json!({
                "offset": offset + 1,
                "limit": 100,
                "timeout": 25,
                "allowed_updates": ["message", "message_reaction", "callback_query"]
            });
            let url = format!("https://api.telegram.org/bot{token}/getUpdates");
            let Ok((pinned_url, agent)) = pinned_channel_agent(&url, StdDuration::from_secs(35))
            else {
                set_error(
                    &store,
                    &live,
                    "telegram",
                    Some("Telegram polling could not reach the API."),
                );
                thread::sleep(StdDuration::from_secs(5));
                continue;
            };
            let response = agent
                .post(&pinned_url)
                .set("Content-Type", "application/json")
                .send_string(&payload.to_string());
            let value = match response {
                Ok(response) => match response_json(response, "Telegram polling") {
                    Ok(value) => value,
                    Err(error) => {
                        set_error(&store, &live, "telegram", Some(&error));
                        thread::sleep(StdDuration::from_secs(5));
                        continue;
                    }
                },
                Err(ureq::Error::Status(status, response)) => {
                    let detail = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                        .unwrap_or_default();
                    let detail = safe_error(&detail, std::slice::from_ref(&token));
                    set_error(
                        &store,
                        &live,
                        "telegram",
                        Some(&format!(
                            "Telegram polling failed with status {status}: {detail}"
                        )),
                    );
                    thread::sleep(StdDuration::from_secs(5));
                    continue;
                }
                Err(_) => {
                    set_error(
                        &store,
                        &live,
                        "telegram",
                        Some("Telegram polling could not reach the API."),
                    );
                    thread::sleep(StdDuration::from_secs(5));
                    continue;
                }
            };
            if value.get("ok").and_then(Value::as_bool) != Some(true) {
                let description = pointer_text(&value, "/description");
                set_error(
                    &store,
                    &live,
                    "telegram",
                    Some(&safe_error(
                        &format!("Telegram polling was rejected: {description}"),
                        std::slice::from_ref(&token),
                    )),
                );
                thread::sleep(StdDuration::from_secs(5));
                continue;
            }
            set_error(&store, &live, "telegram", None);
            let updates = value
                .get("result")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for update in updates.iter().take(100) {
                let Some(fresh) = config(&store, "telegram") else {
                    break;
                };
                if !enabled(&fresh) || doc_text(&fresh, "mode") == "webhook" {
                    break;
                }
                if let Ok(accepted) =
                    accept_telegram_update(&store, crate::api::OWNER, update, &fresh)
                    && !accepted.events.is_empty()
                {
                    run_events(&store, &live, &fresh, accepted.events);
                }
            }
            if updates.is_empty() {
                thread::sleep(StdDuration::from_secs(1));
            }
        }
        poller_flag().store(false, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::interactions;

    fn secret(value: &str) -> String {
        vault::encrypt_secret(value).unwrap()
    }

    fn configure_whatsapp(store: &Store) {
        store.set_setting(
            "channel_whatsapp",
            &json!({
                "provider": "whatsapp",
                "enabled": true,
                "mode": "webhook",
                "policyConfirmed": true,
                "phoneNumberId": "1234567890",
                "allowedNumber": "20100000000",
                "accessTokenEnc": secret("access-token-value"),
                "appSecretEnc": secret("00112233445566778899aabbccddeeff"),
                "verifyTokenEnc": secret("verify-token-0123456789"),
                "accountName": "Synthetic",
                "accountHandle": "+20100000000",
                "available": true
            }),
        );
    }

    fn configure_telegram(store: &Store, allowed: &str) {
        store.set_setting(
            "channel_telegram",
            &json!({
                "provider": "telegram",
                "enabled": true,
                "mode": "polling",
                "tokenEnc": secret("123456:test-token"),
                "webhookSecretEnc": secret("0123456789abcdef0123456789abcdef"),
                "allowedUserId": allowed,
                "accountHandle": "@synthetic_bot",
                "pairingHash": Value::Null,
                "lastUpdateId": 0
            }),
        );
    }

    fn whatsapp_payload(id: &str, body: &str, timestamp: i64) -> Value {
        json!({
            "object": "whatsapp_business_account",
            "entry": [{
                "changes": [{
                    "field": "messages",
                    "value": {
                        "metadata": { "phone_number_id": "1234567890" },
                        "messages": [{
                            "id": id,
                            "from": "20100000000",
                            "timestamp": timestamp.to_string(),
                            "type": "text",
                            "text": { "body": body }
                        }]
                    }
                }]
            }]
        })
    }

    fn telegram_update(update_id: i64, message: Value) -> Value {
        json!({ "update_id": update_id, "message": message })
    }

    #[test]
    fn whatsapp_signature_is_required_and_constant_time() {
        let store = Store::open_in_memory().unwrap();
        let body = br#"{"object":"whatsapp_business_account"}"#;
        assert!(!whatsapp_signature_matches(&store, Some("sha256=00"), body));
        configure_whatsapp(&store);
        assert!(!whatsapp_signature_matches(&store, None, body));
        let digest = hmac_sha256(b"00112233445566778899aabbccddeeff", body);
        let header = format!(
            "sha256={}",
            digest
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        assert!(whatsapp_signature_matches(&store, Some(&header), body));
        let mut wrong = header.clone();
        wrong.push('0');
        assert!(!whatsapp_signature_matches(&store, Some(&wrong), body));
        assert!(!whatsapp_signature_matches(
            &store,
            Some(&header),
            b"{\"object\":\"changed\"}"
        ));
    }

    #[test]
    fn private_links_are_removed_from_delivery_text() {
        let safe = channel_text(
            "Open [Vault](https://vault.example/vault/add?token=secret) and https://127.0.0.1:55432/secret now",
        );
        assert!(safe.secure_action);
        assert!(!safe.text.contains("secret"));
        assert!(!safe.text.contains("127.0.0.1"));
        let artifact = channel_text("See /api/artifacts/abc for the file");
        assert!(artifact.artifact);
        assert!(!artifact.text.contains("/api/artifacts"));
        assert!(artifact.text.contains("for the file"));
    }

    #[test]
    fn replayed_whatsapp_messages_are_rejected() {
        let store = Store::open_in_memory().unwrap();
        configure_whatsapp(&store);
        let payload = whatsapp_payload("wamid.1", "hello", now().timestamp());
        let first = accept_whatsapp_payload(
            &store,
            crate::api::OWNER,
            &payload,
            &config(&store, "whatsapp").unwrap(),
        )
        .unwrap();
        assert_eq!(first.events.len(), 1);
        assert_eq!(first.replayed, 0);
        let again = accept_whatsapp_payload(
            &store,
            crate::api::OWNER,
            &payload,
            &config(&store, "whatsapp").unwrap(),
        )
        .unwrap();
        assert!(again.events.is_empty());
        assert_eq!(again.replayed, 1);
        let stale_at = now().timestamp() - MAX_UPDATE_AGE_SECONDS - 60;
        let stale = whatsapp_payload("wamid.stale", "old", stale_at);
        let result = accept_whatsapp_payload(
            &store,
            crate::api::OWNER,
            &stale,
            &config(&store, "whatsapp").unwrap(),
        )
        .unwrap();
        assert!(result.events.is_empty());
        assert_eq!(result.replayed, 0);
        let stored = store
            .get(INBOX, "channel:whatsapp:1234567890:wamid.1")
            .unwrap();
        assert_eq!(stored["owner"], json!(crate::api::OWNER));
        assert_eq!(stored["text"], json!("hello"));
    }

    #[test]
    fn whatsapp_media_metadata_is_recorded_and_bounded() {
        let store = Store::open_in_memory().unwrap();
        configure_whatsapp(&store);
        let payload = json!({
            "entry": [{
                "changes": [{
                    "field": "messages",
                    "value": {
                        "metadata": { "phone_number_id": "1234567890" },
                        "messages": [{
                            "id": "wamid.media",
                            "from": "20100000000",
                            "timestamp": now().timestamp().to_string(),
                            "type": "image",
                            "image": { "mime_type": "image/jpeg", "file_size": 2048, "caption": "Look" }
                        }]
                    }
                }]
            }]
        });
        let accepted = accept_whatsapp_payload(
            &store,
            crate::api::OWNER,
            &payload,
            &config(&store, "whatsapp").unwrap(),
        )
        .unwrap();
        assert_eq!(accepted.events.len(), 1);
        let stored = store
            .get(INBOX, "channel:whatsapp:1234567890:wamid.media")
            .unwrap();
        assert_eq!(stored["text"], json!("Look"));
        assert_eq!(stored["attachments"][0]["name"], json!("image.jpg"));
        assert_eq!(stored["attachments"][0]["mimeType"], json!("image/jpeg"));
        assert_eq!(stored["attachments"][0]["size"], json!(2048));
        let oversized = json!({
            "entry": [{
                "changes": [{
                    "field": "messages",
                    "value": {
                        "metadata": { "phone_number_id": "1234567890" },
                        "messages": [{
                            "id": "wamid.large",
                            "from": "20100000000",
                            "timestamp": now().timestamp().to_string(),
                            "type": "document",
                            "document": { "filename": "huge.zip", "mime_type": "application/zip", "file_size": MAX_MEDIA_BYTES + 1 }
                        }]
                    }
                }]
            }]
        });
        accept_whatsapp_payload(
            &store,
            crate::api::OWNER,
            &oversized,
            &config(&store, "whatsapp").unwrap(),
        )
        .unwrap();
        let large = store
            .get(INBOX, "channel:whatsapp:1234567890:wamid.large")
            .unwrap();
        assert_eq!(large["attachments"][0]["tooLarge"], json!(true));
        assert_eq!(large["attachments"][0]["size"], json!(MAX_MEDIA_BYTES + 1));
    }

    #[test]
    fn telegram_topic_text_reaction_and_replay_are_handled() {
        let store = Store::open_in_memory().unwrap();
        configure_telegram(&store, "42");
        let doc = config(&store, "telegram").unwrap();
        let update = telegram_update(
            10,
            json!({
                "message_id": 5,
                "message_thread_id": 7,
                "is_topic_message": true,
                "date": now().timestamp(),
                "text": "hello",
                "from": { "id": 42, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": 42, "type": "private" },
                "reply_to_message": { "message_id": 3 }
            }),
        );
        let accepted = accept_telegram_update(&store, crate::api::OWNER, &update, &doc).unwrap();
        assert_eq!(accepted.events.len(), 1);
        match &accepted.events[0] {
            Event::Message(inbound) => {
                assert_eq!(inbound.topic_id.as_deref(), Some("7"));
                assert_eq!(inbound.thread_id, "telegram:42");
                assert_eq!(inbound.reply_to.as_deref(), Some("42:3"));
                assert_eq!(inbound.source_id, "channel:telegram:123456:42:5");
            }
            _ => panic!("expected a message"),
        }
        let doc = config(&store, "telegram").unwrap();
        let replay = accept_telegram_update(&store, crate::api::OWNER, &update, &doc).unwrap();
        assert!(replay.events.is_empty());
        assert_eq!(replay.replayed, 1);
        let reaction = json!({
            "update_id": 11,
            "message_reaction": {
                "message_id": 5,
                "user": { "id": 42, "is_bot": false },
                "chat": { "id": 42, "type": "private" },
                "new_reaction": [{ "type": "emoji", "emoji": "❤" }]
            }
        });
        let accepted = accept_telegram_update(
            &store,
            crate::api::OWNER,
            &reaction,
            &config(&store, "telegram").unwrap(),
        )
        .unwrap();
        assert_eq!(accepted.events.len(), 1);
        match &accepted.events[0] {
            Event::Reaction {
                message_id,
                reaction,
                ..
            } => {
                assert_eq!(message_id, "42:5");
                assert_eq!(reaction.as_deref(), Some("❤"));
            }
            _ => panic!("expected a reaction"),
        }
    }

    #[test]
    fn telegram_rejects_unknown_senders_and_unsigned_callbacks() {
        let store = Store::open_in_memory().unwrap();
        configure_telegram(&store, "42");
        let doc = config(&store, "telegram").unwrap();
        let stranger = telegram_update(
            20,
            json!({
                "message_id": 9,
                "date": now().timestamp(),
                "text": "hello",
                "from": { "id": 99, "is_bot": false, "first_name": "Other" },
                "chat": { "id": 99, "type": "private" }
            }),
        );
        let accepted = accept_telegram_update(&store, crate::api::OWNER, &stranger, &doc).unwrap();
        assert!(accepted.events.is_empty());
        let callback = json!({
            "update_id": 21,
            "callback_query": {
                "id": "cb1",
                "data": "nod:approval:yes",
                "from": { "id": 99, "is_bot": false },
                "message": {
                    "message_id": 7,
                    "date": now().timestamp(),
                    "from": { "id": 123456, "is_bot": true },
                    "chat": { "id": 99, "type": "private" }
                }
            }
        });
        let accepted = accept_telegram_update(
            &store,
            crate::api::OWNER,
            &callback,
            &config(&store, "telegram").unwrap(),
        )
        .unwrap();
        assert!(accepted.events.is_empty());
    }

    #[test]
    fn pairing_code_binds_the_owner_once() {
        let store = Store::open_in_memory().unwrap();
        configure_telegram(&store, "");
        let code = storage::try_random_hex(16).expect("pairing code");
        patch_config(
            &store,
            "telegram",
            &json!({
                "pairingHash": pairing_hash(&code),
                "pairingExpiresAt": iso(now() + Duration::minutes(5))
            }),
        );
        let doc = config(&store, "telegram").unwrap();
        let update = telegram_update(
            30,
            json!({
                "message_id": 1,
                "date": now().timestamp(),
                "text": format!("/start {code}"),
                "from": { "id": 42, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": 42, "type": "private" }
            }),
        );
        let accepted = accept_telegram_update(&store, crate::api::OWNER, &update, &doc).unwrap();
        assert_eq!(accepted.events.len(), 1);
        match &accepted.events[0] {
            Event::Pairing(inbound) => {
                assert!(complete_pairing(&store, inbound));
            }
            _ => panic!("expected a pairing message"),
        }
        let saved = config(&store, "telegram").unwrap();
        assert_eq!(saved["allowedUserId"], json!("42"));
        assert!(saved.get("pairingHash").is_none_or(Value::is_null));
        let reused = telegram_update(
            31,
            json!({
                "message_id": 2,
                "date": now().timestamp(),
                "text": format!("/start {code}"),
                "from": { "id": 42, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": 42, "type": "private" }
            }),
        );
        let accepted = accept_telegram_update(
            &store,
            crate::api::OWNER,
            &reused,
            &config(&store, "telegram").unwrap(),
        )
        .unwrap();
        assert!(accepted.events.is_empty());
    }

    #[test]
    fn a_channel_choice_reply_selects_the_open_option() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::new();
        bots::set_bot_thread(&store, bots::MAIN_BOT_ID, "thread-choice");
        store
            .put(
                "turns",
                "turn-choice",
                &json!({
                    "id": "turn-choice",
                    "threadId": "thread-choice",
                    "botId": bots::MAIN_BOT_ID,
                    "status": "running",
                    "source": "user",
                    "sessionId": "thread-choice",
                    "createdAt": iso_now(),
                    "finishedAt": Value::Null,
                    "error": Value::Null
                }),
            )
            .unwrap();
        let first = uuid();
        let second = uuid();
        let message = json!({
            "id": "message-choice",
            "threadId": "thread-choice",
            "turnId": "turn-choice",
            "botId": bots::MAIN_BOT_ID,
            "role": "assistant",
            "text": "Which inbox?",
            "answerChoices": {
                "options": [
                    { "id": first, "label": "Work", "description": "The shared inbox" },
                    { "id": second, "label": "Personal" }
                ],
                "multiple": false
            },
            "createdAt": iso_now(),
            "attachments": []
        });
        let card = interactions::open(
            &store,
            crate::api::OWNER,
            &message,
            &interactions::default_valid_until(),
        )
        .unwrap();
        let shown = with_choices(&store, Some("thread-choice"), "Which inbox?");
        assert!(shown.contains("1. Work: The shared inbox"));
        assert!(shown.contains("2. Personal"));
        let reply = answer_channel(
            &store,
            &live,
            "2",
            "telegram:0123456789abcdef0123456789abcdef",
        );
        let selected = store.get(CARD_INTERACTIONS, &card).unwrap();
        assert_eq!(selected["status"], json!("fulfilled"));
        assert_eq!(selected["selectedOptionIds"], json!([second]));
        assert!(!reply.is_empty());
    }

    #[test]
    fn telegram_choice_labels_are_numbered_and_utf8_safe() {
        assert_eq!(
            format_telegram_choice_label(0, "Option A", 60),
            "1. Option A"
        );
        let long = "a".repeat(80);
        let clipped = format_telegram_choice_label(1, &long, 20);
        assert_eq!(clipped.chars().count(), 20);
        assert!(clipped.starts_with("2. "));
        assert!(clipped.ends_with('…'));
    }
}
