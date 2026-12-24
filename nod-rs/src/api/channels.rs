use super::approval_reply::{self, Pick, Target};
use super::locale::Lang;
use super::{Ctx, Reply, bots, chat, owner_language, text, vault};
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

mod commands;
#[cfg(test)]
mod conversation_tests;
mod split;
mod turn;

const WHATSAPP_GRAPH_VERSION: &str = "v25.0";
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_TEXT_CHARS: usize = 100_000;
const MAX_ATTACHMENTS: usize = 10;
const MAX_MEDIA_BYTES: i64 = 50 * 1024 * 1024;
const MAX_UPDATE_AGE_SECONDS: i64 = 24 * 60 * 60;
const MAX_FUTURE_SECONDS: i64 = 15 * 60;
const PAIRING_LIFETIME_MINUTES: i64 = 15;
const MAX_PAIRING_ATTEMPTS_PER_BATCH: usize = 10;
const MAX_SEND_ATTEMPTS: i64 = 3;
const LONGEST_WAIT_DAYS: i64 = 3;
const RETRY_DELAY_SECONDS: i64 = 30;
const INLINE_GRACE_SECONDS: i64 = 120;
const SWEEP_SECONDS: u64 = 30;
const TELEGRAM_CALLBACK_BYTES: usize = 64;
const ANSWER_RECORDED: &str = "phone.answer_recorded";
const ALREADY_ANSWERED: &str = "phone.already_answered";
const REQUEST_EXPIRED: &str = "phone.expired";
const TELEGRAM_LIMIT: usize = 3500;
const WHATSAPP_LIMIT: usize = 4096;
const REPLY_ROOM: usize = 500;
const REVIEW_IN_NOD: &str = "phone.review_in_nod";
const INBOX: &str = "channel_inbox";
const RECEIVED: &str = "received";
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
    forwarded: bool,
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
    PairedMessage(Box<Inbound>),
    Approval {
        message_id: String,
        approved: bool,
        callback_id: String,
    },
    Choice {
        message_id: String,
        card_id: String,
        number: usize,
        callback_id: String,
    },
}

struct Accepted {
    events: Vec<Event>,
    failure: Option<(u16, String)>,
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
    Choice {
        message_id: String,
        card_id: String,
        number: usize,
        callback_id: String,
    },
}

pub fn ensure_background_listeners(store: Arc<Store>, live: Arc<Live>) {
    turn::recover(&store, &live);
    spawn_outbox_sweeper(Arc::clone(&store), Arc::clone(&live));
    let Some(doc) = store.setting("channel_telegram") else {
        return;
    };
    if doc.get("enabled").and_then(Value::as_bool) != Some(true) {
        return;
    }
    commands::register_in_background(&store);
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

fn secret_place(field: &str) -> String {
    let provider = if matches!(field, "tokenEnc" | "webhookSecretEnc") {
        "telegram"
    } else {
        "whatsapp"
    };
    vault::place(&format!("settings/{}", setting_key(provider)), "", field)
}

pub(crate) fn channel_secret(doc: &Value, field: &str) -> Result<String, String> {
    vault::decrypt_secret(&secret_place(field), &doc_text(doc, field))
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
    let Ok(secret) = channel_secret(&doc, "appSecretEnc") else {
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
    let Ok(secret) = channel_secret(&doc, "webhookSecretEnc") else {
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

#[cfg(test)]
thread_local! {
    static PROVIDER_MOCK: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn mocked_provider(url: &str, read_timeout: StdDuration) -> Option<(String, ureq::Agent)> {
    let base = PROVIDER_MOCK.with(|mock| mock.borrow().clone())?;
    let path = ["https://api.telegram.org", "https://graph.facebook.com"]
        .iter()
        .find_map(|host| url.strip_prefix(host))?;
    let agent =
        crate::runtime::outbound::loopback_test_agent(StdDuration::from_secs(2), read_timeout);
    Some((format!("{base}{path}"), agent))
}

fn pinned_channel_agent(
    url: &str,
    read_timeout: StdDuration,
) -> Result<(String, ureq::Agent), String> {
    #[cfg(test)]
    if let Some(mocked) = mocked_provider(url, read_timeout) {
        return Ok(mocked);
    }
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

const SEND_TIMEOUT: StdDuration = StdDuration::from_secs(30);

struct SendFailure {
    message: String,
    unsent: bool,
}

impl SendFailure {
    fn unsent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsent: true,
        }
    }

    fn uncertain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsent: false,
        }
    }
}

fn transport_failure(
    service: &str,
    action: &str,
    error: &ureq::Transport,
    secrets: &[String],
    deadline: StdDuration,
) -> SendFailure {
    if crate::llm::timed_out(error) {
        return SendFailure::uncertain(format!(
            "{service} {action} did not answer within {} seconds, so Nod stopped waiting. It may or may not have been delivered, and Nod does not send it again by itself.",
            deadline.as_secs()
        ));
    }
    let detail =
        crate::runtime::errors::redact_url_queries(&safe_error(&error.to_string(), secrets));
    SendFailure {
        message: format!("{service} {action} could not be reached: {detail}"),
        unsent: transport_unsent(error),
    }
}

fn transport_unsent(error: &ureq::Transport) -> bool {
    matches!(
        error.kind(),
        ureq::ErrorKind::Dns
            | ureq::ErrorKind::ConnectionFailed
            | ureq::ErrorKind::InvalidUrl
            | ureq::ErrorKind::UnknownScheme
    )
}

fn telegram_call(token: &str, method: &str, body: &Value) -> Result<Value, SendFailure> {
    let url = format!("https://api.telegram.org/bot{}/{}", token.trim(), method);
    let (pinned_url, agent) = pinned_channel_agent(&url, SEND_TIMEOUT).map_err(|error| {
        SendFailure::unsent(format!("Telegram {method} could not be reached: {error}"))
    })?;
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
            return Err(SendFailure {
                message: format!("Telegram {method} failed with status {status}: {detail}"),
                unsent: (400..500).contains(&status),
            });
        }
        Err(ureq::Error::Transport(error)) => {
            return Err(transport_failure(
                "Telegram",
                method,
                &error,
                &[token.to_string()],
                SEND_TIMEOUT,
            ));
        }
    };
    let value = response_json(response, "Telegram").map_err(SendFailure::uncertain)?;
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        let description = pointer_text(&value, "/description");
        let code = value
            .get("error_code")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        return Err(SendFailure::unsent(format!(
            "Telegram {method} was rejected (code {code}): {}",
            safe_error(&description, &[token.to_string()])
        )));
    }
    Ok(value)
}

fn telegram_request(token: &str, method: &str, body: &Value) -> Result<Value, String> {
    telegram_call(token, method, body).map_err(|failure| failure.message)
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
    let token = channel_secret(doc, "tokenEnc")
        .map_err(|_| "Could not decrypt the stored Telegram bot token.".to_string())?;
    let secret = channel_secret(doc, "webhookSecretEnc")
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
    if let Ok(token) = channel_secret(doc, "tokenEnc")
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
    let access_token = match vault::encrypt_secret(&secret_place("tokenEnc"), &token) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let secret = match storage::try_random_hex(32) {
        Ok(value) => value,
        Err(error) => {
            return Reply::error(500, format!("Could not generate webhook secret: {error}"));
        }
    };
    let webhook_secret = match vault::encrypt_secret(&secret_place("webhookSecretEnc"), &secret) {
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
    commands::register_in_background(ctx.store);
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
    let access_enc = match vault::encrypt_secret(&secret_place("accessTokenEnc"), &access_token) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let secret_enc = match vault::encrypt_secret(&secret_place("appSecretEnc"), &app_secret) {
        Ok(value) => value,
        Err(error) => return Reply::error(500, error),
    };
    let verify_enc = match vault::encrypt_secret(&secret_place("verifyTokenEnc"), &verify_token) {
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
    let Ok(expected) = channel_secret(&doc, "verifyTokenEnc") else {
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
    let failure = accepted.failure;
    if !accepted.events.is_empty() {
        let store = Arc::clone(ctx.store);
        let live = Arc::clone(ctx.live);
        let doc = doc.clone();
        thread::spawn(move || run_events(&store, &live, &doc, accepted.events));
    }
    if let Some((status, message)) = failure {
        return Reply::error(status, message);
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
    let Ok(secret) = channel_secret(&doc, "webhookSecretEnc") else {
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
    let failure = accepted.failure;
    if !accepted.events.is_empty() {
        let store = Arc::clone(ctx.store);
        let live = Arc::clone(ctx.live);
        let doc = doc.clone();
        thread::spawn(move || run_events(&store, &live, &doc, accepted.events));
    }
    if let Some((status, message)) = failure {
        return Reply::error(status, message);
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
    let mut pairing_senders: Vec<String> = Vec::new();
    let mut failure = None;
    'entries: for entry in entries.iter().take(100) {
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
                match mark_update(store, owner, &key, "whatsapp", timestamp.timestamp()) {
                    Ok(true) => {}
                    Ok(false) => {
                        replayed += 1;
                        continue;
                    }
                    Err(error) => {
                        failure = Some(inbound_failure(error));
                        break 'entries;
                    }
                }
                let paired_in_batch = pairing_senders.iter().any(|sender| sender == from);
                let effective_allowed = if paired_in_batch { from } else { &allowed };
                let event = parse_whatsapp_message(
                    raw,
                    &account_id,
                    effective_allowed,
                    from,
                    timestamp,
                    doc,
                );
                let Some(event) = event else {
                    continue;
                };
                match event {
                    Event::Message(inbound) => match record_inbound(store, owner, &inbound) {
                        Ok(true) => events.push(if paired_in_batch {
                            Event::PairedMessage(inbound)
                        } else {
                            Event::Message(inbound)
                        }),
                        Ok(false) => replayed += 1,
                        Err(error) => {
                            failure = Some(unaccepted(store, &key, error));
                            break 'entries;
                        }
                    },
                    Event::Pairing(inbound) => {
                        if pairing_senders.len() >= MAX_PAIRING_ATTEMPTS_PER_BATCH {
                            continue;
                        }
                        match record_discarded(store, owner, &inbound) {
                            Ok(true) => {
                                pairing_senders.push(from.to_string());
                                events.push(Event::Pairing(inbound));
                            }
                            Ok(false) => {}
                            Err(error) => {
                                failure = Some(unaccepted(store, &key, error));
                                break 'entries;
                            }
                        }
                    }
                    other => events.push(other),
                }
            }
        }
    }
    Ok(Accepted {
        events,
        failure,
        replayed,
    })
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
            failure: None,
            replayed: 1,
        });
    }
    let token = channel_secret(doc, "tokenEnc").map_err(|_| {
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
    if !mark_update(store, owner, &key, "telegram", update_id).map_err(inbound_failure)? {
        return Ok(Accepted {
            events: Vec::new(),
            failure: None,
            replayed: 1,
        });
    }
    let mut events = Vec::new();
    let mut replayed = 0usize;
    if let Some(callback) = update.get("callback_query") {
        match parse_telegram_callback(callback, &account_id, &doc_text(doc, "allowedUserId")) {
            Some(TelegramEvent::Approval {
                message_id,
                approved,
                callback_id,
            }) => events.push(Event::Approval {
                message_id,
                approved,
                callback_id,
            }),
            Some(TelegramEvent::Choice {
                message_id,
                card_id,
                number,
                callback_id,
            }) => events.push(Event::Choice {
                message_id,
                card_id,
                number,
                callback_id,
            }),
            _ => {}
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
                    if record_discarded(store, owner, &inbound)
                        .map_err(|error| unaccepted(store, &key, error))?
                    {
                        events.push(Event::Pairing(inbound));
                    }
                } else if record_inbound(store, owner, &inbound)
                    .map_err(|error| unaccepted(store, &key, error))?
                {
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
            Some(TelegramEvent::Approval { .. } | TelegramEvent::Choice { .. }) | None => {}
        }
    }
    patch_config(
        store,
        "telegram",
        &json!({ "lastUpdateId": update_id, "available": true, "lastError": Value::Null }),
    );
    Ok(Accepted {
        events,
        failure: None,
        replayed,
    })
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

fn unaccepted(store: &Store, key: &str, error: String) -> (u16, String) {
    store.delete(UPDATES, key);
    inbound_failure(error)
}

fn inbound_failure(error: String) -> (u16, String) {
    (
        500,
        format!("Could not record the incoming channel message: {error}"),
    )
}

fn mark_update(
    store: &Store,
    owner: &str,
    key: &str,
    provider: &str,
    update_id: i64,
) -> Result<bool, String> {
    if store.count(UPDATES)? > 5_000 {
        for (id, _) in store.try_pairs(UPDATES)?.into_iter().take(1_000) {
            store.try_delete(UPDATES, &id)?;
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
    if raw.get("group_id").is_some() || raw.pointer("/context/group_id").is_some() {
        return None;
    }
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
            forwarded: false,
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
        forwarded: ["/context/forwarded", "/context/frequently_forwarded"]
            .iter()
            .any(|path| raw.pointer(path).and_then(Value::as_bool) == Some(true)),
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
    if !matches!(kind, "document" | "image" | "video" | "audio" | "sticker") {
        return Vec::new();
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
        "size": size,
        "mediaId": clip(&pointer_text(media, "/id"), 256)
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
                forwarded: false,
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
        forwarded: message.get("forward_origin").is_some() || message.get("forward_date").is_some(),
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
        "voice": voice,
        "fileId": clip(&pointer_text(media, "/file_id"), 256)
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
    let data = callback.get("data").and_then(Value::as_str)?;
    let approved = match data {
        "nod:approval:yes" => Some(true),
        "nod:approval:no" => Some(false),
        _ => None,
    };
    let choice = data.strip_prefix("nod:q:").and_then(|rest| {
        let (card, number) = rest.split_once(':')?;
        let number = number
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=6).contains(n))?;
        (!card.is_empty() && card.len() <= 64).then(|| (card.to_string(), number))
    });
    if approved.is_none() && choice.is_none() {
        return None;
    }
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
    let message_id = format!("{chat}:{message_id}");
    if let Some((card_id, number)) = choice {
        return Some(TelegramEvent::Choice {
            message_id,
            card_id,
            number,
            callback_id: id,
        });
    }
    Some(TelegramEvent::Approval {
        message_id,
        approved: approved?,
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

fn record_inbound(store: &Store, owner: &str, inbound: &Inbound) -> Result<bool, String> {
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
            "createdAt": iso_now(),
            "attachments": inbound.attachments.clone(),
            "channel": conversation_for(inbound),
            "conversationThreadId": Value::Null,
            "forwarded": inbound.forwarded,
            "state": RECEIVED,
            "message_id": inbound_uuid(owner, &inbound.source_id)
        }),
    )
}

fn record_discarded(store: &Store, owner: &str, inbound: &Inbound) -> Result<bool, String> {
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
            "createdAt": iso_now(),
            "attachments": inbound.attachments.clone(),
            "channel": conversation_for(inbound),
            "conversationThreadId": Value::Null,
            "state": "discarded",
            "message_id": inbound_uuid(owner, &inbound.source_id)
        }),
    )
}

fn run_events(store: &Arc<Store>, live: &Arc<Live>, doc: &Value, events: Vec<Event>) {
    let mut paired: Vec<String> = Vec::new();
    for event in events {
        match event {
            Event::Message(inbound) => deliver_inbound(store, live, doc, &inbound),
            Event::PairedMessage(inbound) => {
                if paired.contains(&inbound.sender_id) {
                    deliver_inbound(store, live, doc, &inbound);
                } else {
                    settle_inbound(store, &inbound.source_id, "discarded");
                }
            }
            Event::Pairing(inbound) => {
                if complete_pairing(store, inbound.as_ref()) {
                    paired.push(inbound.sender_id.clone());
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
                        forwarded: false,
                    };
                    let _ = send_text(store, live, &notice, &notice.text, &Value::Null);
                    if inbound.provider == "telegram" {
                        commands::register_in_background(store);
                    }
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
            Event::Choice {
                message_id,
                card_id,
                number,
                callback_id,
            } => handle_choice(store, live, &message_id, &card_id, number, &callback_id),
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
        let Ok(token) = channel_secret(&doc, "tokenEnc") else {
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
    let Some(outbox) = outbox_for_provider_message(store, provider_message_id).filter(|row| {
        pointer_text(row, "/provider") == provider && pointer_text(row, "/accountId") == account_id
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
    let outbox = outbox_for_provider_message(store, provider_message_id)?;
    for key in ["approvalId", "approval_id"] {
        let value = pointer_text(&outbox, &format!("/{key}"));
        if !value.is_empty() {
            return Some(value);
        }
    }
    None
}

fn outbox_for_provider_message(store: &Store, provider_message_id: &str) -> Option<Value> {
    store
        .matching_field(
            OUTBOX,
            "providerMessageId",
            &[provider_message_id.to_string()],
        )
        .into_iter()
        .find(|row| pointer_text(row, "/owner") == crate::api::OWNER)
}

fn handle_approval(
    store: &Arc<Store>,
    live: &Arc<Live>,
    provider_message_id: &str,
    approved: bool,
    callback_id: &str,
) {
    let approval = find_approval_id(store, provider_message_id)
        .and_then(|id| store.get("approvals", &id).map(|row| (id, row)));
    let (notice, finished) = match approval {
        None => (REQUEST_EXPIRED, false),
        Some((id, row)) => match pointer_text(&row, "/status").as_str() {
            "pending" if approved && !phone_may_approve(store, &id) => (REVIEW_IN_NOD, false),
            "pending" => match decide_approval(store, live, &id, approved) {
                Ok(()) => (ANSWER_RECORDED, true),
                Err(_) => {
                    let expired = store
                        .get("approvals", &id)
                        .is_some_and(|row| pointer_text(&row, "/status") == "expired");
                    if expired {
                        (REQUEST_EXPIRED, true)
                    } else {
                        ("phone.no_answer", false)
                    }
                }
            },
            "expired" => (REQUEST_EXPIRED, true),
            _ => (ALREADY_ANSWERED, true),
        },
    };
    answer_callback(store, callback_id, &owner_lang(store).say(notice, &[]));
    if finished {
        clear_telegram_reply_markup(store, provider_message_id);
    }
}

fn phone_may_approve(store: &Store, approval_id: &str) -> bool {
    super::approvals::approvable_from_chat_app(store, approval_id)
        && super::approvals::full_text(store, approval_id).is_some()
        && sent_in_full(store, approval_id)
}

fn handle_choice(
    store: &Arc<Store>,
    live: &Arc<Live>,
    provider_message_id: &str,
    card_id: &str,
    number: usize,
    callback_id: &str,
) {
    let row = outbox_for_provider_message(store, provider_message_id)
        .filter(|row| pointer_text(row, "/cardId") == card_id);
    let card = store.get(CARD_INTERACTIONS, card_id);
    let (notice, finished, run) = match (&row, &card) {
        (Some(_), Some(card)) => match pointer_text(card, "/status").as_str() {
            "open" => (ANSWER_RECORDED, true, true),
            "selected" | "fulfilled" => (ALREADY_ANSWERED, true, false),
            _ => (REQUEST_EXPIRED, true, false),
        },
        _ => (REQUEST_EXPIRED, false, false),
    };
    answer_callback(store, callback_id, &owner_lang(store).say(notice, &[]));
    if finished {
        clear_telegram_reply_markup(store, provider_message_id);
    }
    let Some(row) = row else {
        return;
    };
    if !run {
        return;
    }
    let mut target = inbound_from_outbox(&row);
    target.reply_to = None;
    target.source_id = pointer_text(&row, "/sourceId");
    turn::submit(store, live, target, turn::Kind::Choice { number });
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
    let Ok(token) = channel_secret(&doc, "tokenEnc") else {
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
    let Ok(token) = channel_secret(&doc, "tokenEnc") else {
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

fn owner_lang(store: &Store) -> Lang {
    match main_thread(store) {
        Some(thread) => owner_language::of_thread(store, &thread),
        None => owner_language::of_owner(store),
    }
}

fn main_thread(store: &Store) -> Option<String> {
    bots::main_bot(store)
        .map(|bot| doc_text(&bot, "threadId"))
        .filter(|value| !value.is_empty())
}

fn answer_approval_text(store: &Arc<Store>, live: &Arc<Live>, inbound: &Inbound) -> Option<String> {
    let thread = main_thread(store)?;
    let card = match inbound.reply_to.as_deref() {
        Some(provider_message) => Some(find_approval_id(store, provider_message)?),
        None => None,
    };
    if card.is_none() {
        let shown = last_shown(store, inbound)?;
        let Pick::One(waiting) = approval_reply::pick(store, &thread, &Target::Latest) else {
            return None;
        };
        let id = pointer_text(&waiting, "/id");
        if pointer_text(&shown, "/approvalId") != id && pointer_text(&shown, "/cardId") != id {
            return None;
        }
    }
    let lang = owner_language::of_thread(store, &thread);
    let refused: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
    let decide = |id: &str, approved: bool| {
        if approved {
            if !super::approvals::approvable_from_chat_app(store, id) {
                let title = store
                    .get("approvals", id)
                    .map(|approval| channel_text(&pointer_text(&approval, "/title")).text)
                    .unwrap_or_default();
                let said = lang.say("phone.app_only", &[("title", &title)]);
                *refused.borrow_mut() = Some(said.clone());
                return Err(said);
            }
            if !phone_may_approve(store, id) {
                return Err(lang.say(REVIEW_IN_NOD, &[]));
            }
        }
        decide_approval(store, live, id, approved)
    };
    let answered = approval_reply::answer_on_channel(
        store,
        live,
        &thread,
        &inbound.text,
        card.as_deref(),
        &decide,
    )?;
    if let Some(said) = refused.into_inner() {
        return Some(said);
    }
    Some(match (answered.outcome, answered.allow) {
        (Ok(()), true) => lang.say("phone.approved", &[]),
        (Ok(()), false) => lang.say("phone.declined", &[]),
        (Err(error), _) => lang.say("phone.not_recorded", &[("error", &error)]),
    })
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

fn open_card_choices(store: &Store, thread: &str) -> Option<(String, Vec<(usize, String)>)> {
    let card = store
        .newest_by_field(CARD_INTERACTIONS, "threadId", thread, 5)
        .into_iter()
        .find(|row| {
            pointer_text(row, "/owner") == crate::api::OWNER
                && pointer_text(row, "/status") == "open"
        })?;
    let options = card.get("options").and_then(Value::as_array)?;
    let labels = options
        .iter()
        .take(6)
        .enumerate()
        .filter_map(|(index, option)| {
            choice_line(option)
                .map(|line| (index + 1, format_telegram_choice_label(index, &line, 60)))
        })
        .collect();
    Some((pointer_text(&card, "/id"), labels))
}

const SEND_CLOCK_SLACK_SECONDS: i64 = 60;

fn message_number(id: &str) -> Option<i64> {
    id.rsplit(':').next()?.parse().ok()
}

fn last_shown(store: &Store, inbound: &Inbound) -> Option<Value> {
    let own = store.get(INBOX, &inbound.source_id).unwrap_or(Value::Null);
    let kept = |path: &str, otherwise: &str| {
        Some(pointer_text(&own, path))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| otherwise.to_string())
    };
    let sent_at = kept("/sentAt", &inbound.sent_at);
    let topic = kept("/topicId", inbound.topic_id.as_deref().unwrap_or_default());
    let slack = Duration::seconds(SEND_CLOCK_SLACK_SECONDS);
    let late = iso(crate::util::parse_iso(&sent_at)? + slack);
    let number = message_number(&inbound.message_id).filter(|_| inbound.provider == "telegram");
    let rows = store
        .newest_by_field_ordered(OUTBOX, "senderId", &inbound.sender_id, "updatedAt", 50)
        .map_err(|error| {
            eprintln!("[Channels] Could not read what was last sent to this chat: {error}");
        })
        .ok()?;
    let mut shown: Vec<(Option<i64>, String, bool, Value)> = rows
        .into_iter()
        .filter(|row| {
            pointer_text(row, "/owner") == crate::api::OWNER
                && pointer_text(row, "/provider") == inbound.provider
                && pointer_text(row, "/accountId") == inbound.account_id
                && pointer_text(row, "/topicId") == topic
        })
        .filter_map(|row| {
            let id = pointer_text(&row, "/providerMessageId");
            let own_number = message_number(&id).filter(|_| number.is_some());
            let at = pointer_text(&row, "/updatedAt");
            let certain = match pointer_text(&row, "/state").as_str() {
                "sent" => match own_number.zip(number) {
                    Some((sent, written)) if sent < written => true,
                    Some(_) => return None,
                    None if at <= sent_at => true,
                    None if at <= late => false,
                    None => return None,
                },
                "sending" | "uncertain" if pointer_text(&row, "/createdAt") <= late => false,
                _ => return None,
            };
            Some((own_number, at, certain, row))
        })
        .collect();
    let last = (0..shown.len()).find(|&index| {
        let (number, at, ..) = &shown[index];
        shown
            .iter()
            .enumerate()
            .all(|(other, (sent, updated, ..))| {
                other == index
                    || match sent.zip(*number) {
                        Some((sent, number)) => sent < number,
                        None => updated < at,
                    }
            })
    })?;
    let (_, _, certain, row) = shown.swap_remove(last);
    certain.then_some(row)
}

fn answers_shown_card(store: &Store, inbound: &Inbound) -> bool {
    let Some((card_id, _)) =
        main_thread(store).and_then(|thread| open_card_choices(store, &thread))
    else {
        return false;
    };
    let shown = match inbound.reply_to.as_deref() {
        Some(provider_message) => outbox_for_provider_message(store, provider_message),
        None => last_shown(store, inbound),
    };
    if shown.is_none_or(|row| pointer_text(&row, "/cardId") != card_id) {
        return false;
    }
    let reply = inbound.text.trim();
    store
        .get(CARD_INTERACTIONS, &card_id)
        .and_then(|card| card.get("options").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .enumerate()
        .any(|(index, option)| {
            reply.parse() == Ok(index + 1)
                || pointer_text(option, "/label").eq_ignore_ascii_case(reply)
                || pointer_text(option, "/id") == reply
        })
}

struct ChannelText {
    text: String,
    secure_action: bool,
    artifact: bool,
}

fn private_path(path: &str) -> bool {
    if path.starts_with("/vault")
        || path.starts_with("/trust?add")
        || path.starts_with("/credentials")
        || path.starts_with("/payments")
        || path.starts_with("/approvals")
    {
        return true;
    }
    path.strip_prefix("/browser").is_some_and(|rest| {
        !rest
            .chars()
            .next()
            .is_some_and(|next| next.is_alphanumeric() || next == '_' || next == '-')
    })
}

fn private_link(url: &str) -> (bool, bool) {
    let lower = url.to_ascii_lowercase();
    let mut secure = private_path(&lower);
    let artifact = lower.starts_with("/api/artifacts") || lower.contains("/api/artifacts/");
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
        if let Some(index) = rest.find('/')
            && private_path(&rest[index..])
        {
            secure = true;
        }
    }
    (secure, artifact)
}

fn path_boundary(text: &[char], index: usize) -> bool {
    index == 0
        || text.get(index - 1).is_none_or(|previous| {
            !(previous.is_alphanumeric() || matches!(previous, '_' | '.' | '~' | '/' | '-'))
        })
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
        let path_prefix = path_boundary(&chars, index)
            && [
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

fn picture_agent(url: &str) -> Result<(String, ureq::Agent), String> {
    pinned_channel_agent(url, SEND_TIMEOUT)
}

fn telegram_picture_bytes(doc: &Value, file_id: &str) -> Result<Vec<u8>, String> {
    let token = channel_secret(doc, "tokenEnc")
        .map_err(|_| "Could not read the saved Telegram token.".to_string())?;
    if file_id.is_empty() {
        return Err("Telegram sent no file to download.".to_string());
    }
    let file = telegram_request(&token, "getFile", &json!({ "file_id": file_id }))
        .map_err(|error| safe_error(&error, std::slice::from_ref(&token)))?;
    let path = pointer_text(&file, "/result/file_path");
    if path.is_empty()
        || path.contains("..")
        || !path
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "/._-".contains(character))
    {
        return Err("Telegram returned an unusable file path.".to_string());
    }
    let url = format!("https://api.telegram.org/file/bot{}/{path}", token.trim());
    let (pinned_url, agent) = picture_agent(&url)?;
    let response = agent.get(&pinned_url).call().map_err(|error| {
        safe_error(
            &format!("Telegram did not send the picture: {error}"),
            std::slice::from_ref(&token),
        )
    })?;
    crate::runtime::outbound::read_bounded_bytes(response, crate::images::MAX_SOURCE_BYTES)
        .map_err(|error| error.to_string())
}

fn whatsapp_picture_bytes(doc: &Value, media_id: &str) -> Result<Vec<u8>, String> {
    let token = channel_secret(doc, "accessTokenEnc")
        .map_err(|_| "Could not read the saved WhatsApp token.".to_string())?;
    if media_id.is_empty() || !media_id.chars().all(|character| character.is_ascii_digit()) {
        return Err("WhatsApp sent no file to download.".to_string());
    }
    let secrets = std::slice::from_ref(&token);
    let lookup = format!("https://graph.facebook.com/{WHATSAPP_GRAPH_VERSION}/{media_id}");
    let (pinned_url, agent) = picture_agent(&lookup)?;
    let response = agent
        .get(&pinned_url)
        .set("Authorization", &format!("Bearer {token}"))
        .call()
        .map_err(|error| {
            safe_error(
                &format!("WhatsApp did not find the picture: {error}"),
                secrets,
            )
        })?;
    let found = response_json(response, "WhatsApp")?;
    let location = pointer_text(&found, "/url");
    if !location.starts_with("https://") {
        return Err("WhatsApp returned an unusable download address.".to_string());
    }
    let (pinned_url, agent) = picture_agent(&location)?;
    let response = agent
        .get(&pinned_url)
        .set("Authorization", &format!("Bearer {token}"))
        .call()
        .map_err(|error| {
            safe_error(
                &format!("WhatsApp did not send the picture: {error}"),
                secrets,
            )
        })?;
    crate::runtime::outbound::read_bounded_bytes(response, crate::images::MAX_SOURCE_BYTES)
        .map_err(|error| error.to_string())
}

struct InboundPictures {
    ids: Vec<String>,
    failures: Vec<String>,
}

fn keep_picture(
    store: &Store,
    prepared: &crate::images::Prepared,
    name: &str,
) -> Result<String, String> {
    let id = store.put_blob(&prepared.data)?;
    let artifact = json!({
        "id": id.as_str(),
        "owner": crate::api::OWNER,
        "name": name,
        "mimeType": prepared.mime,
        "size": prepared.data.len(),
        "url": format!("/api/artifacts/{id}"),
        "createdAt": iso_now()
    });
    store.put("artifacts", &id, &artifact)?;
    Ok(id)
}

fn inbound_pictures(store: &Store, doc: &Value, inbound: &Inbound, lang: Lang) -> InboundPictures {
    let mut found = InboundPictures {
        ids: Vec::new(),
        failures: Vec::new(),
    };
    let pictures: Vec<&Value> = inbound
        .attachments
        .iter()
        .filter(|file| {
            super::pictures::is_picture(file)
                && file.get("tooLarge").and_then(Value::as_bool) != Some(true)
        })
        .collect();
    for (index, file) in pictures.iter().enumerate() {
        if index >= crate::images::PER_MESSAGE {
            found.failures.push(lang.say_n(
                "phone.pictures_over_limit",
                pictures.len() - index,
                &[("limit", &crate::images::PER_MESSAGE.to_string())],
            ));
            break;
        }
        let name = crate::images::picture_name(&pointer_text(file, "/name"));
        let bytes = if inbound.provider == "telegram" {
            telegram_picture_bytes(doc, &pointer_text(file, "/fileId"))
        } else {
            whatsapp_picture_bytes(doc, &pointer_text(file, "/mediaId"))
        };
        match bytes
            .and_then(|bytes| crate::images::prepare(&bytes))
            .and_then(|prepared| keep_picture(store, &prepared, &name))
        {
            Ok(id) => found.ids.push(id),
            Err(reason) => found.failures.push(lang.say(
                "phone.picture_failed",
                &[("name", &name), ("reason", &lang.localize(&reason))],
            )),
        }
    }
    found
}

fn media_note(lang: Lang, inbound: &Inbound) -> String {
    let too_large = inbound
        .attachments
        .iter()
        .any(|file| file.get("tooLarge").and_then(Value::as_bool) == Some(true));
    lang.say(
        if too_large {
            "phone.file_too_large"
        } else {
            "phone.file_received"
        },
        &[],
    )
}

fn safe_reply_text(store: &Store, reply: &str) -> String {
    let safe = channel_text(reply);
    if safe.secure_action {
        owner_lang(store).say("phone.open_privately", &[])
    } else if safe.text.is_empty() && safe.artifact {
        owner_lang(store).say("phone.open_for_file", &[])
    } else {
        safe.text
    }
}

fn deliver_inbound(store: &Arc<Store>, live: &Arc<Live>, doc: &Value, inbound: &Inbound) {
    turn::accept(store, live, doc, inbound);
}

fn settle_inbound(store: &Store, id: &str, state: &str) {
    if let Err(error) = store.patch(INBOX, id, &json!({ "state": state })) {
        eprintln!("Could not mark the channel message as {state}: {error}");
    }
}

const UNANSWERED_QUOTE_CHARS: usize = 120;

struct ReplyExtras {
    text: String,
    keyboard: Value,
    approval_id: Option<String>,
    card_id: Option<String>,
}

fn reply_extras(store: &Store, thread: Option<&str>, buttons: bool) -> ReplyExtras {
    let mut extras = ReplyExtras {
        text: String::new(),
        keyboard: Value::Null,
        approval_id: None,
        card_id: None,
    };
    let Some(thread) = thread else {
        return extras;
    };
    let lang = owner_language::of_thread(store, thread);
    if let Ok(approvals) = super::approvals::list(store, Some(thread))
        && let Some(approval) = approvals
            .iter()
            .find(|approval| pointer_text(approval, "/status") == "pending")
    {
        if super::approvals::venue_of(store, &pointer_text(approval, "/id"))
            == super::approvals::Venue::NodClient
        {
            let title = channel_text(&pointer_text(approval, "/title")).text;
            extras.text = lang.say("phone.app_only", &[("title", &title)]);
            extras.approval_id = Some(pointer_text(approval, "/id"));
        } else if let Some(block) = approval_block(store, approval, buttons) {
            extras.text = block;
            extras.approval_id = Some(pointer_text(approval, "/id"));
            if buttons {
                extras.keyboard = json!([[
                    { "text": lang.say("phone.allow_once", &[]), "callback_data": "nod:approval:yes" },
                    { "text": lang.say("phone.deny", &[]), "callback_data": "nod:approval:no" }
                ]]);
            }
        } else {
            let title = channel_text(&pointer_text(approval, "/title")).text;
            extras.text = format!(
                "{}\n{}",
                lang.say("phone.approval_needed", &[("title", &title)]),
                lang.say(REVIEW_IN_NOD, &[])
            );
            extras.card_id = Some(pointer_text(approval, "/id"));
        }
        return extras;
    }
    if let Some((card_id, labels)) = open_card_choices(store, thread) {
        let lines: Vec<String> = labels.iter().map(|(_, label)| label.clone()).collect();
        if !lines.is_empty() {
            extras.text = lines.join("\n");
            if buttons {
                let rows: Vec<Value> = labels
                    .iter()
                    .filter_map(|(number, label)| {
                        let data = format!("nod:q:{card_id}:{number}");
                        (data.len() <= TELEGRAM_CALLBACK_BYTES)
                            .then(|| json!([{ "text": label, "callback_data": data }]))
                    })
                    .collect();
                if !rows.is_empty() {
                    extras.keyboard = Value::Array(rows);
                }
            }
            extras.card_id = Some(card_id);
        }
    }
    extras
}

fn approval_block(store: &Store, approval: &Value, buttons: bool) -> Option<String> {
    let details = super::approvals::full_text(store, &pointer_text(approval, "/id"))?;
    let lang = owner_language::of_thread(store, &pointer_text(approval, "/threadId"));
    let mut block = lang.say(
        "phone.approval_needed",
        &[("title", &pointer_text(approval, "/title"))],
    );
    if !details.is_empty() {
        block.push('\n');
        block.push_str(&details);
    }
    if !buttons {
        block.push('\n');
        block.push_str(&lang.say(
            if pointer_text(approval, "/kind") == super::apps::APPROVED_TOOL_KIND {
                "phone.reply_yes_card"
            } else {
                "phone.reply_yes"
            },
            &[],
        ));
    }
    let limit = if buttons {
        TELEGRAM_LIMIT
    } else {
        WHATSAPP_LIMIT
    };
    let safe = channel_text(&block);
    let whole = !safe.secure_action
        && !safe.artifact
        && safe.text == block.trim()
        && !block.chars().any(super::schedules::hidden_character)
        && safe.text.encode_utf16().count() <= limit - REPLY_ROOM;
    whole.then_some(safe.text)
}

fn sent_in_full(store: &Store, approval_id: &str) -> bool {
    store
        .matching_field(OUTBOX, "approvalId", &[approval_id.to_string()])
        .iter()
        .any(|row| {
            pointer_text(row, "/owner") == crate::api::OWNER
                && !pointer_text(row, "/providerMessageId").is_empty()
        })
}

const REPLY_CUT: &str = "phone.reply_cut";

fn fit_reply(lang: Lang, reply: &str, limit: usize) -> String {
    let reply = reply.trim();
    if reply.encode_utf16().count() <= limit {
        return reply.to_string();
    }
    let cut = lang.say(REPLY_CUT, &[]);
    let mut room = limit.saturating_sub(cut.encode_utf16().count());
    let kept: String = reply
        .chars()
        .take_while(|character| {
            let fits = character.len_utf16() <= room;
            room = room.saturating_sub(character.len_utf16());
            fits
        })
        .collect();
    format!("{}{cut}", kept.trim_end())
}

fn reply_with_extras(lang: Lang, reply: &str, extras: &str, limit: usize) -> String {
    if extras.is_empty() {
        return fit_reply(lang, reply, limit);
    }
    let extras = fit_reply(lang, extras, limit - REPLY_ROOM);
    let room = limit - extras.encode_utf16().count() - 2;
    format!("{}\n\n{extras}", fit_reply(lang, reply, room))
}

fn send_reply(store: &Arc<Store>, live: &Arc<Live>, target: &Inbound, raw_reply: &str) {
    let reply = safe_reply_text(store, raw_reply);
    if reply.trim().is_empty() {
        return;
    }
    let thread = main_thread(store);
    let extras = reply_extras(store, thread.as_deref(), target.provider == "telegram");
    let limit = if target.provider == "telegram" {
        TELEGRAM_LIMIT
    } else {
        WHATSAPP_LIMIT
    };
    let body = reply_with_extras(owner_lang(store), &reply, &extras.text, limit);
    if body.is_empty() {
        return;
    }
    if target.provider == "telegram" {
        typing(store, target);
    }
    let queued = QueuedReply {
        text: &body,
        keyboard: &extras.keyboard,
        approval_id: extras.approval_id.as_deref(),
        card_id: extras.card_id.as_deref(),
        existing_message: None,
        dispatch: "inline",
    };
    if let Some(id) = queue_outbound(store, target, &queued) {
        deliver_outbox(store, live, &id);
    }
}

struct QueuedReply<'a> {
    text: &'a str,
    keyboard: &'a Value,
    approval_id: Option<&'a str>,
    card_id: Option<&'a str>,
    existing_message: Option<&'a str>,
    dispatch: &'a str,
}

fn queue_outbound(store: &Store, target: &Inbound, queued: &QueuedReply) -> Option<String> {
    queue_part(store, target, queued, 0, None)
}

fn queue_part(
    store: &Store,
    target: &Inbound,
    queued: &QueuedReply,
    part: usize,
    after: Option<&str>,
) -> Option<String> {
    let message_id = match queued.existing_message {
        Some(id) => id.to_string(),
        None => {
            let id = uuid();
            let thread = main_thread(store).unwrap_or_default();
            let message = json!({
                "id": id.as_str(),
                "owner": crate::api::OWNER,
                "threadId": if thread.is_empty() { Value::Null } else { json!(thread) },
                "role": "assistant",
                "text": queued.text,
                "createdAt": iso_now(),
                "attachments": [],
                "reaction": Value::Null,
                "channel": target.provider.as_str(),
                "deliveredChannel": conversation_for(target)
            });
            store.put("messages", &id, &message).ok()?;
            id
        }
    };
    let row_id = if part == 0 {
        message_id.clone()
    } else {
        format!("{message_id}.{part}")
    };
    let at = iso_now();
    store
        .put(
            OUTBOX,
            &row_id,
            &json!({
                "id": row_id.as_str(),
                "owner": crate::api::OWNER,
                "messageId": message_id.as_str(),
                "part": part,
                "after": after,
                "sourceId": target.source_id.as_str(),
                "provider": target.provider.as_str(),
                "accountId": target.account_id.as_str(),
                "senderId": target.sender_id.as_str(),
                "threadId": target.thread_id.as_str(),
                "topicId": target.topic_id.clone(),
                "replyToMessageId": target.reply_to.clone(),
                "providerMessageId": Value::Null,
                "providerMessageIds": [],
                "state": "pending",
                "dispatch": queued.dispatch,
                "attempts": 0,
                "nextAttemptAt": Value::Null,
                "lastError": Value::Null,
                "text": queued.text,
                "keyboard": queued.keyboard.clone(),
                "approvalId": queued.approval_id,
                "cardId": queued.card_id,
                "createdAt": at.as_str(),
                "updatedAt": at.as_str()
            }),
        )
        .ok()?;
    Some(row_id)
}

fn inbound_from_outbox(row: &Value) -> Inbound {
    let topic = pointer_text(row, "/topicId");
    let reply = pointer_text(row, "/replyToMessageId");
    Inbound {
        provider: pointer_text(row, "/provider"),
        account_id: pointer_text(row, "/accountId"),
        sender_id: pointer_text(row, "/senderId"),
        message_id: String::new(),
        thread_id: pointer_text(row, "/threadId"),
        topic_id: (!topic.is_empty()).then_some(topic),
        text: pointer_text(row, "/text"),
        reply_to: (!reply.is_empty()).then_some(reply),
        sent_at: pointer_text(row, "/createdAt"),
        attachments: Vec::new(),
        source_id: pointer_text(row, "/sourceId"),
        sender_name: String::new(),
        sender_username: None,
        pairing_code: None,
        forwarded: false,
    }
}

fn claim_outbox(store: &Store, id: &str, token: &str) -> Option<Value> {
    let claimed = store
        .transition_doc_tx(OUTBOX, id, |row| {
            let state = pointer_text(row, "/state");
            if state != "pending" && state != "failed" {
                return Ok(None);
            }
            let attempts = row.get("attempts").and_then(Value::as_i64).unwrap_or(0);
            if attempts >= MAX_SEND_ATTEMPTS {
                return Ok(None);
            }
            let mut next = row.clone();
            let oldest = iso(now() - Duration::days(LONGEST_WAIT_DAYS));
            if pointer_text(row, "/createdAt") < oldest {
                next["state"] = json!("failed");
                next["attempts"] = json!(MAX_SEND_ATTEMPTS);
                next["nextAttemptAt"] = Value::Null;
                next["lastError"] =
                    json!("It waited more than 3 days for the chat app, so it stayed in Nod.");
                next["updatedAt"] = json!(iso_now());
                return Ok(Some(next));
            }
            next["state"] = json!("sending");
            next["attempts"] = json!(attempts + 1);
            next["claim"] = json!(token);
            next["updatedAt"] = json!(iso_now());
            Ok(Some(next))
        })
        .ok()?;
    (pointer_text(&claimed, "/state") == "sending" && pointer_text(&claimed, "/claim") == token)
        .then_some(claimed)
}

fn finish_outbox(
    store: &Store,
    id: &str,
    row: &Value,
    outcome: &Result<String, SendFailure>,
) -> String {
    let attempts = row.get("attempts").and_then(Value::as_i64).unwrap_or(1);
    let patch = match outcome {
        Ok(provider_id) => json!({
            "state": "sent",
            "providerMessageId": provider_id,
            "providerMessageIds": [provider_id],
            "lastError": Value::Null,
            "nextAttemptAt": Value::Null,
            "claim": Value::Null,
            "updatedAt": iso_now()
        }),
        Err(failure) if failure.unsent => json!({
            "state": "failed",
            "lastError": clip(&failure.message, 300),
            "nextAttemptAt": if attempts < MAX_SEND_ATTEMPTS {
                json!(iso(now() + Duration::seconds(RETRY_DELAY_SECONDS * attempts)))
            } else {
                Value::Null
            },
            "claim": Value::Null,
            "updatedAt": iso_now()
        }),
        Err(failure) => json!({
            "state": "uncertain",
            "lastError": clip(&failure.message, 300),
            "nextAttemptAt": Value::Null,
            "claim": Value::Null,
            "updatedAt": iso_now()
        }),
    };
    let state = pointer_text(&patch, "/state");
    if write_outbox(store, id, &patch) {
        return state;
    }
    "uncertain".to_string()
}

fn write_outbox(store: &Store, id: &str, patch: &Value) -> bool {
    let mut last = "the outgoing reply row is missing".to_string();
    for _ in 0..2 {
        match store.patch(OUTBOX, id, patch) {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            Err(error) => last = error,
        }
    }
    eprintln!(
        "[Channels] Saving the delivery state \"{}\" for an outgoing reply failed after two attempts, so the reply is uncertain until Nod restarts: {last}",
        pointer_text(patch, "/state")
    );
    false
}

fn deliver_outbox(store: &Store, live: &Live, id: &str) -> Option<String> {
    deliver_outbox_with(store, id, |target, text, keyboard| {
        let outcome = send_text(store, live, target, text, keyboard);
        if let Err(failure) = &outcome {
            set_error(store, live, &target.provider, Some(&failure.message));
        }
        outcome
    })
}

enum PartOrder {
    Ready,
    Wait,
    Never,
}

fn earlier_part(store: &Store, id: &str) -> PartOrder {
    let Some(row) = store.get(OUTBOX, id) else {
        return PartOrder::Ready;
    };
    let after = pointer_text(&row, "/after");
    if after.is_empty() {
        return PartOrder::Ready;
    }
    let Some(earlier) = store.get(OUTBOX, &after) else {
        return PartOrder::Never;
    };
    let attempts = earlier.get("attempts").and_then(Value::as_i64).unwrap_or(0);
    match pointer_text(&earlier, "/state").as_str() {
        "sent" => PartOrder::Ready,
        "uncertain" => PartOrder::Never,
        "failed" if attempts >= MAX_SEND_ATTEMPTS => PartOrder::Never,
        _ => PartOrder::Wait,
    }
}

fn deliver_outbox_with(
    store: &Store,
    id: &str,
    send: impl FnOnce(&Inbound, &str, &Value) -> Result<String, SendFailure>,
) -> Option<String> {
    match earlier_part(store, id) {
        PartOrder::Ready => {}
        PartOrder::Wait => return None,
        PartOrder::Never => {
            write_outbox(
                store,
                id,
                &json!({
                    "state": "failed",
                    "attempts": MAX_SEND_ATTEMPTS,
                    "nextAttemptAt": Value::Null,
                    "lastError": "An earlier part of this reply was not delivered.",
                    "updatedAt": iso_now()
                }),
            );
            return None;
        }
    }
    let row = claim_outbox(store, id, &uuid())?;
    let target = inbound_from_outbox(&row);
    let keyboard = row.get("keyboard").cloned().unwrap_or(Value::Null);
    let outcome = send(&target, &pointer_text(&row, "/text"), &keyboard);
    Some(finish_outbox(store, id, &row, &outcome))
}

fn outbox_due(row: &Value, at: &str, inline_cutoff: &str) -> bool {
    if row.get("attempts").and_then(Value::as_i64).unwrap_or(0) >= MAX_SEND_ATTEMPTS {
        return false;
    }
    match pointer_text(row, "/state").as_str() {
        "failed" => {
            let next = pointer_text(row, "/nextAttemptAt");
            !next.is_empty() && next.as_str() <= at
        }
        "pending" => {
            pointer_text(row, "/dispatch") == "background"
                || pointer_text(row, "/updatedAt").as_str() <= inline_cutoff
        }
        _ => false,
    }
}

fn sweep_outbox(store: &Store, live: &Live) {
    let at = iso_now();
    let cutoff = iso(now() - Duration::seconds(INLINE_GRACE_SECONDS));
    let states = vec!["pending".to_string(), "failed".to_string()];
    for row in store.matching_field(OUTBOX, "state", &states) {
        if pointer_text(&row, "/owner") != crate::api::OWNER || !outbox_due(&row, &at, &cutoff) {
            continue;
        }
        deliver_outbox(store, live, &pointer_text(&row, "/id"));
    }
}

fn recover_outbox(store: &Store) {
    let states = vec!["sending".to_string()];
    for row in store.matching_field(OUTBOX, "state", &states) {
        write_outbox(
            store,
            &pointer_text(&row, "/id"),
            &json!({
                "state": "uncertain",
                "lastError": "Nod stopped while this reply was being sent, so it may or may not have arrived.",
                "claim": Value::Null,
                "updatedAt": iso_now()
            }),
        );
    }
}

type OutboxWake = (std::sync::Mutex<bool>, std::sync::Condvar);

static OUTBOX_WAKE: OnceLock<OutboxWake> = OnceLock::new();
static OUTBOX_SWEEPER_RUNNING: AtomicBool = AtomicBool::new(false);

fn outbox_wake() -> &'static OutboxWake {
    OUTBOX_WAKE.get_or_init(|| (std::sync::Mutex::new(false), std::sync::Condvar::new()))
}

fn wake_outbox() {
    let (lock, signal) = outbox_wake();
    if let Ok(mut woken) = lock.lock() {
        *woken = true;
    }
    signal.notify_all();
}

fn spawn_outbox_sweeper(store: Arc<Store>, live: Arc<Live>) {
    if OUTBOX_SWEEPER_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(move || {
        recover_outbox(&store);
        loop {
            sweep_outbox(&store, &live);
            let (lock, signal) = outbox_wake();
            let Ok(woken) = lock.lock() else {
                break;
            };
            let mut guard = if *woken {
                woken
            } else {
                match signal.wait_timeout(woken, StdDuration::from_secs(SWEEP_SECONDS)) {
                    Ok((guard, _)) => guard,
                    Err(_) => break,
                }
            };
            *guard = false;
        }
        OUTBOX_SWEEPER_RUNNING.store(false, Ordering::SeqCst);
    });
}

fn inbound_from_inbox(row: &Value) -> Inbound {
    Inbound {
        provider: pointer_text(row, "/provider"),
        account_id: pointer_text(row, "/accountId"),
        sender_id: pointer_text(row, "/senderId"),
        message_id: pointer_text(row, "/messageId"),
        thread_id: pointer_text(row, "/threadId"),
        topic_id: None,
        text: pointer_text(row, "/text"),
        reply_to: None,
        sent_at: pointer_text(row, "/receivedAt"),
        attachments: row
            .get("attachments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        source_id: pointer_text(row, "/id"),
        sender_name: String::new(),
        sender_username: None,
        pairing_code: None,
        forwarded: row.get("forwarded").and_then(Value::as_bool) == Some(true),
    }
}

fn last_channel_target(store: &Store) -> Option<Inbound> {
    let mut best: Option<(String, Inbound)> = None;
    for provider in ["telegram", "whatsapp"] {
        let Some(doc) = config(store, provider) else {
            continue;
        };
        let allowed = if provider == "telegram" {
            doc_text(&doc, "allowedUserId")
        } else {
            doc_text(&doc, "allowedNumber")
        };
        if !enabled(&doc) || allowed.is_empty() {
            continue;
        }
        let rows = match store.newest_by_field_ordered(
            INBOX,
            "provider",
            provider,
            "receivedAt",
            20,
        ) {
            Ok(rows) => rows,
            Err(error) => {
                eprintln!(
                    "[Channels] Could not read the recent {provider} messages to find a reply target: {error}"
                );
                continue;
            }
        };
        let Some(row) = rows.into_iter().find(|row| {
            pointer_text(row, "/owner") == crate::api::OWNER
                && pointer_text(row, "/senderId").trim_start_matches('+')
                    == allowed.trim_start_matches('+')
        }) else {
            continue;
        };
        let received = pointer_text(&row, "/receivedAt");
        let Some(at) = crate::util::parse_iso(&received) else {
            continue;
        };
        if provider == "whatsapp" && now() - at > Duration::hours(24) {
            continue;
        }
        if best.as_ref().is_some_and(|(latest, _)| *latest >= received) {
            continue;
        }
        best = Some((received, inbound_from_inbox(&row)));
    }
    best.map(|(_, target)| target)
}

pub fn delivery_of(store: &Store, message_id: &str) -> Value {
    if message_id.is_empty() {
        return Value::Null;
    }
    let Some(row) = store.get(OUTBOX, message_id) else {
        return json!({ "target": "web", "result": "not_routed", "reason": null });
    };
    let result = match pointer_text(&row, "/state").as_str() {
        "sent" => "sent",
        "uncertain" => "not_confirmed",
        "failed" if pointer_text(&row, "/nextAttemptAt").is_empty() => "blocked",
        _ => "waiting",
    };
    let reason = (result == "blocked")
        .then(|| super::schedules::redact_failure(&pointer_text(&row, "/lastError")));
    json!({ "target": pointer_text(&row, "/provider"), "result": result, "reason": reason })
}

pub fn queue_proactive(store: &Store, message_id: &str, text: &str) {
    let Some(target) = last_channel_target(store) else {
        return;
    };
    let body = fit_reply(
        owner_lang(store),
        &safe_reply_text(store, text),
        if target.provider == "telegram" {
            TELEGRAM_LIMIT
        } else {
            WHATSAPP_LIMIT
        },
    );
    if body.trim().is_empty() {
        return;
    }
    let queued = QueuedReply {
        text: &body,
        keyboard: &Value::Null,
        approval_id: None,
        card_id: None,
        existing_message: Some(message_id),
        dispatch: "background",
    };
    if queue_outbound(store, &target, &queued).is_some() {
        wake_outbox();
    }
}

fn typing(store: &Store, inbound: &Inbound) {
    let Some(doc) = config(store, "telegram") else {
        return;
    };
    let Ok(token) = channel_secret(&doc, "tokenEnc") else {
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

fn send_text(
    store: &Store,
    live: &Live,
    inbound: &Inbound,
    text: &str,
    keyboard: &Value,
) -> Result<String, SendFailure> {
    if inbound.provider == "telegram" {
        send_telegram(store, inbound, text, keyboard)
    } else {
        send_whatsapp(store, live, inbound, text)
    }
}

fn send_telegram(
    store: &Store,
    inbound: &Inbound,
    text: &str,
    keyboard: &Value,
) -> Result<String, SendFailure> {
    let Some(doc) = config(store, "telegram") else {
        return Err(SendFailure::unsent("Channel is not configured."));
    };
    let reconnect = "Could not read the saved Telegram token. Reconnect the channel.";
    let token = channel_secret(&doc, "tokenEnc").map_err(|_| SendFailure::unsent(reconnect))?;
    if token.is_empty() {
        return Err(SendFailure::unsent(reconnect));
    }
    let (chat_id, _) = telegram_target(inbound)
        .ok_or_else(|| SendFailure::unsent("The Telegram target is unavailable."))?;
    let mut payload = json!({
        "chat_id": chat_id,
        "text": text,
        "link_preview_options": { "is_disabled": true }
    });
    if keyboard.as_array().is_some_and(|rows| !rows.is_empty()) {
        payload["reply_markup"] = json!({ "inline_keyboard": keyboard });
    }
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
    let response = telegram_call(&token, "sendMessage", &payload)?;
    let provider_id = response
        .pointer("/result/message_id")
        .and_then(Value::as_i64)
        .ok_or_else(|| SendFailure::uncertain("Telegram did not confirm delivery."))?;
    Ok(format!("{chat_id}:{provider_id}"))
}

fn send_whatsapp(
    store: &Store,
    live: &Live,
    inbound: &Inbound,
    text: &str,
) -> Result<String, SendFailure> {
    let Some(doc) = config(store, "whatsapp") else {
        return Err(SendFailure::unsent("Channel is not configured."));
    };
    let access_token = channel_secret(&doc, "accessTokenEnc").map_err(|_| {
        SendFailure::unsent("Could not read the saved WhatsApp token. Reconnect the channel.")
    })?;
    let phone_id = doc_text(&doc, "phoneNumberId");
    let to = inbound.sender_id.trim_start_matches('+');
    if access_token.is_empty() || phone_id.is_empty() || !valid_number(to) {
        return Err(SendFailure::unsent("The WhatsApp target is unavailable."));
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
    let (pinned_url, agent) = pinned_channel_agent(&url, SEND_TIMEOUT).map_err(|error| {
        SendFailure::unsent(format!(
            "Could not reach WhatsApp to send the reply: {error}"
        ))
    })?;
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
            return Err(SendFailure {
                message: format!("WhatsApp rejected the reply with status {status}: {detail}"),
                unsent: (400..500).contains(&status),
            });
        }
        Err(ureq::Error::Transport(error)) => {
            return Err(transport_failure(
                "WhatsApp",
                "reply",
                &error,
                std::slice::from_ref(&access_token),
                SEND_TIMEOUT,
            ));
        }
    };
    let value = response_json(response, "WhatsApp").map_err(SendFailure::uncertain)?;
    let id = value
        .pointer("/messages/0/id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| SendFailure::uncertain("WhatsApp did not confirm delivery."))?;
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

enum Poll {
    Stop,
    Retry,
    Updates(usize),
}

fn polling_failed(store: &Store, live: &Live, message: &str) -> Poll {
    set_error(store, live, "telegram", Some(message));
    Poll::Retry
}

fn poll_once(store: &Arc<Store>, live: &Arc<Live>) -> Poll {
    let Some(doc) = config(store, "telegram") else {
        return Poll::Stop;
    };
    if !enabled(&doc) || doc_text(&doc, "mode") == "webhook" {
        return Poll::Stop;
    }
    let reconnect = "Could not read the saved Telegram token. Reconnect the channel.";
    let Ok(token) = channel_secret(&doc, "tokenEnc") else {
        set_error(store, live, "telegram", Some(reconnect));
        return Poll::Stop;
    };
    if token.is_empty() {
        set_error(store, live, "telegram", Some(reconnect));
        return Poll::Stop;
    }
    let offset = doc.get("lastUpdateId").and_then(Value::as_i64).unwrap_or(0);
    let payload = json!({
        "offset": offset + 1,
        "limit": 100,
        "timeout": 25,
        "allowed_updates": ["message", "message_reaction", "callback_query"]
    });
    let url = format!("https://api.telegram.org/bot{token}/getUpdates");
    let Ok((pinned_url, agent)) = pinned_channel_agent(&url, StdDuration::from_secs(35)) else {
        return polling_failed(store, live, "Telegram polling could not reach the API.");
    };
    let response = agent
        .post(&pinned_url)
        .set("Content-Type", "application/json")
        .send_string(&payload.to_string());
    let value = match response {
        Ok(response) => match response_json(response, "Telegram polling") {
            Ok(value) => value,
            Err(error) => return polling_failed(store, live, &error),
        },
        Err(ureq::Error::Status(status, response)) => {
            let detail = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                .unwrap_or_default();
            let detail = safe_error(&detail, std::slice::from_ref(&token));
            return polling_failed(
                store,
                live,
                &format!("Telegram polling failed with status {status}: {detail}"),
            );
        }
        Err(_) => {
            return polling_failed(store, live, "Telegram polling could not reach the API.");
        }
    };
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        let description = pointer_text(&value, "/description");
        return polling_failed(
            store,
            live,
            &safe_error(
                &format!("Telegram polling was rejected: {description}"),
                std::slice::from_ref(&token),
            ),
        );
    }
    set_error(store, live, "telegram", None);
    let updates = value
        .get("result")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for update in updates.iter().take(100) {
        let Some(fresh) = config(store, "telegram") else {
            break;
        };
        if !enabled(&fresh) || doc_text(&fresh, "mode") == "webhook" {
            break;
        }
        match accept_telegram_update(store, crate::api::OWNER, update, &fresh) {
            Ok(accepted) => run_events(store, live, &fresh, accepted.events),
            Err((status, message)) => {
                set_error(store, live, "telegram", Some(&message));
                if status >= 500 {
                    return Poll::Retry;
                }
            }
        }
    }
    Poll::Updates(updates.len())
}

fn spawn_telegram_poller(store: Arc<Store>, live: Arc<Live>) {
    if poller_flag().swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(move || {
        loop {
            match poll_once(&store, &live) {
                Poll::Stop => break,
                Poll::Retry => thread::sleep(StdDuration::from_secs(5)),
                Poll::Updates(0) => thread::sleep(StdDuration::from_secs(1)),
                Poll::Updates(_) => {}
            }
        }
        poller_flag().store(false, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::interactions;

    fn secret(field: &str, value: &str) -> String {
        vault::encrypt_secret(&secret_place(field), value).unwrap()
    }

    #[test]
    fn a_send_that_stalls_names_the_seconds_and_stays_uncertain() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = thread::spawn(move || {
            let request = server.recv().unwrap();
            thread::sleep(StdDuration::from_secs(3));
            drop(request);
        });
        let agent = crate::runtime::outbound::loopback_test_agent(
            StdDuration::from_secs(2),
            StdDuration::from_secs(1),
        );
        let error = agent
            .post(&format!(
                "http://127.0.0.1:{port}/botsecret-token/sendMessage"
            ))
            .send_string("{}")
            .unwrap_err();
        let ureq::Error::Transport(error) = error else {
            panic!("expected a transport error");
        };
        let failure = transport_failure(
            "Telegram",
            "sendMessage",
            &error,
            &["secret-token".to_string()],
            StdDuration::from_secs(1),
        );
        handle.join().unwrap();
        assert!(!failure.unsent);
        assert!(
            failure
                .message
                .contains("Telegram sendMessage did not answer within 1 seconds"),
            "{}",
            failure.message
        );
        assert!(!failure.message.contains("secret-token"));
    }

    pub(super) fn configure_whatsapp(store: &Store) {
        store.set_setting(
            "channel_whatsapp",
            &json!({
                "provider": "whatsapp",
                "enabled": true,
                "mode": "webhook",
                "policyConfirmed": true,
                "phoneNumberId": "1234567890",
                "allowedNumber": "20100000000",
                "accessTokenEnc": secret("accessTokenEnc", "access-token-value"),
                "appSecretEnc": secret("appSecretEnc", "00112233445566778899aabbccddeeff"),
                "verifyTokenEnc": secret("verifyTokenEnc", "verify-token-0123456789"),
                "accountName": "Synthetic",
                "accountHandle": "+20100000000",
                "available": true
            }),
        );
    }

    pub(super) fn configure_telegram(store: &Store, allowed: &str) {
        store.set_setting(
            "channel_telegram",
            &json!({
                "provider": "telegram",
                "enabled": true,
                "mode": "polling",
                "tokenEnc": secret("tokenEnc", "123456:test-token"),
                "webhookSecretEnc": secret("webhookSecretEnc", "0123456789abcdef0123456789abcdef"),
                "allowedUserId": allowed,
                "accountHandle": "@synthetic_bot",
                "pairingHash": Value::Null,
                "lastUpdateId": 0
            }),
        );
    }

    pub(super) fn whatsapp_payload(id: &str, body: &str, timestamp: i64) -> Value {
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

    pub(super) fn telegram_update(update_id: i64, message: Value) -> Value {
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
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::new());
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
        let extras = reply_extras(&store, Some("thread-choice"), true);
        assert!(extras.text.contains("1. Work: The shared inbox"));
        assert!(extras.text.contains("2. Personal"));
        assert_eq!(extras.card_id.as_deref(), Some(card.as_str()));
        let rows = extras.keyboard.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[1][0]["callback_data"],
            json!(format!("nod:q:{card}:2"))
        );
        assert!(
            reply_extras(&store, Some("thread-choice"), false)
                .keyboard
                .is_null()
        );
        assert_eq!(
            reply_extras(&store, Some("thread-choice"), false).card_id,
            Some(card.clone())
        );
        let answer = typed("2", 50);
        assert!(!answers_shown_card(&store, &answer));
        row(&store, "asked", "", 10, "sent", -30);
        store
            .patch(OUTBOX, "asked", &json!({ "cardId": card }))
            .unwrap();
        assert!(answers_shown_card(&store, &answer));
        assert!(!answers_shown_card(&store, &typed("tomorrow", 50)));
        row(&store, "after", "", 11, "sent", -20);
        assert!(!answers_shown_card(&store, &answer));
        let pointed = Inbound {
            reply_to: Some("42:10".to_string()),
            ..typed("2", 50)
        };
        assert!(answers_shown_card(&store, &pointed));
        let turn = chat::accept_channel_reply(&store, &live, "2", "telegram");
        let selected = store.get(CARD_INTERACTIONS, &card).unwrap();
        assert_eq!(selected["status"], json!("fulfilled"));
        assert_eq!(selected["selectedOptionIds"], json!([second]));
        assert!(turn.is_some());
    }

    #[test]
    fn a_typed_yes_on_a_channel_decides_the_card_its_message_carried() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::new());
        let runtime = Arc::new(crate::runtime::RuntimeManager::new(live.clone()));
        live.set_runtime(Arc::downgrade(&runtime));
        bots::set_bot_thread(&store, bots::MAIN_BOT_ID, "thread-typed");
        let schedule = crate::api::schedules::create_from_chat(
            &store,
            &live,
            "Evening note",
            "0 18 * * *",
            "Note",
        )
        .unwrap();
        let pending = crate::api::schedules::delete_tool(
            &store,
            &live,
            "thread-typed",
            true,
            "tidy my tasks",
            &json!({ "schedule": "Evening note" }),
        );
        assert!(!pending.is_error, "{}", pending.content);
        let approvals = store.all("approvals");
        assert_eq!(approvals.len(), 1);
        let approval = pointer_text(&approvals[0], "/id");
        store
            .put(
                "messages",
                "m-assistant",
                &json!({ "id": "m-assistant", "threadId": "thread-typed", "role": "assistant", "createdAt": iso_now() }),
            )
            .unwrap();
        store
            .put(
                OUTBOX,
                "out-1",
                &json!({ "id": "out-1", "owner": crate::api::OWNER, "providerMessageId": "42:7", "approvalId": approval }),
            )
            .unwrap();
        let pointed = Inbound {
            reply_to: Some("42:7".to_string()),
            ..typed("yes", 50)
        };
        let reply = answer_approval_text(&store, &live, &pointed);
        assert_eq!(reply.as_deref(), Some("Approved. Nod ran the action once."));
        assert!(!store.exists("schedules", &pointer_text(&schedule, "/id")));
        let again = answer_approval_text(&store, &live, &pointed);
        assert_ne!(again.as_deref(), Some("Approved. Nod ran the action once."));
    }

    fn approval_store() -> (Arc<Store>, Arc<Live>, Arc<crate::runtime::RuntimeManager>) {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::new());
        let runtime = crate::runtime::RuntimeManager::new(live.clone());
        live.set_runtime(Arc::downgrade(&runtime));
        bots::set_bot_thread(&store, bots::MAIN_BOT_ID, "thread-phone");
        (store, live, runtime)
    }

    fn delivered(store: &Store, id: &str, approval: &str, provider_message: &str) {
        store
            .put(
                OUTBOX,
                id,
                &json!({ "id": id, "owner": crate::api::OWNER, "providerMessageId": provider_message, "approvalId": approval }),
            )
            .unwrap();
    }

    const WROTE_AT: &str = "2030-01-01T10:00:00.000Z";

    pub(super) fn typed(text: &str, number: i64) -> Inbound {
        Inbound {
            text: text.to_string(),
            message_id: number.to_string(),
            sent_at: WROTE_AT.to_string(),
            source_id: format!("channel:telegram:123456:42:{number}"),
            ..queued_target()
        }
    }

    fn row(store: &Store, id: &str, approval: &str, number: i64, state: &str, seconds: i64) {
        let at = iso(crate::util::parse_iso(WROTE_AT).unwrap() + Duration::seconds(seconds));
        let (provider, message) = match number {
            0 => ("whatsapp", format!("wamid.{id}")),
            _ => ("telegram", format!("42:{number}")),
        };
        store
            .put(
                OUTBOX,
                id,
                &json!({
                    "id": id,
                    "owner": crate::api::OWNER,
                    "provider": provider,
                    "accountId": "123456",
                    "senderId": "42",
                    "topicId": null,
                    "approvalId": approval,
                    "providerMessageId": (state == "sent").then_some(message),
                    "state": state,
                    "createdAt": at,
                    "updatedAt": at
                }),
            )
            .unwrap();
    }

    fn waiting_delete() -> (
        Arc<Store>,
        Arc<Live>,
        Arc<crate::runtime::RuntimeManager>,
        String,
    ) {
        let (store, live, runtime) = approval_store();
        crate::api::schedules::create_from_chat(
            &store,
            &live,
            "Evening note",
            "0 18 * * *",
            "Note",
        )
        .unwrap();
        crate::api::schedules::delete_tool(
            &store,
            &live,
            "thread-phone",
            true,
            "tidy my tasks",
            &json!({ "schedule": "Evening note" }),
        );
        let approval = pointer_text(&store.all("approvals")[0], "/id");
        store
            .put(
                "messages",
                "m-assistant",
                &json!({ "id": "m-assistant", "threadId": "thread-phone", "role": "assistant", "createdAt": iso_now() }),
            )
            .unwrap();
        (store, live, runtime, approval)
    }

    #[test]
    fn a_bare_yes_counts_only_when_the_card_was_certainly_shown_last() {
        type Sent = (bool, i64, &'static str, i64);
        let unsure: [(&str, &[Sent]); 9] = [
            (
                "not delivered yet",
                &[(false, 10, "sent", -60), (true, 11, "pending", -30)],
            ),
            ("being sent", &[(true, 10, "sending", -30)]),
            ("uncertain", &[(true, 10, "uncertain", -30)]),
            ("sent after, by number", &[(true, 60, "sent", -30)]),
            ("sent after, by time", &[(true, 0, "sent", 5)]),
            (
                "something sent after it",
                &[(true, 10, "sent", -30), (false, 11, "sent", -20)],
            ),
            (
                "something uncertain after it",
                &[(true, 10, "sent", -30), (false, 11, "uncertain", -20)],
            ),
            (
                "something that may have arrived first",
                &[(true, 0, "sent", -30), (false, 0, "sent", 5)],
            ),
            ("nothing sent here", &[]),
        ];
        for (case, rows) in unsure {
            let (store, live, _runtime, approval) = waiting_delete();
            for (index, (card, number, state, seconds)) in rows.iter().enumerate() {
                let approval = if *card { approval.as_str() } else { "" };
                row(
                    &store,
                    &format!("row-{index}"),
                    approval,
                    *number,
                    state,
                    *seconds,
                );
            }
            let mut answer = typed("yes", 50);
            if rows.first().is_some_and(|first| first.1 == 0) {
                answer.provider = "whatsapp".to_string();
                answer.message_id = "wamid.owner".to_string();
            }
            assert_eq!(answer_approval_text(&store, &live, &answer), None, "{case}");
            assert_eq!(
                store.get("approvals", &approval).unwrap()["status"],
                "pending",
                "{case}"
            );
        }
        let (store, live, _runtime, approval) = waiting_delete();
        row(&store, "card", &approval, 10, "sent", -30);
        let mut topic = typed("yes", 50);
        topic.topic_id = Some("7".to_string());
        assert_eq!(
            answer_approval_text(&store, &live, &topic),
            None,
            "another topic"
        );
        for number in [50, 0] {
            let (store, live, _runtime, approval) = waiting_delete();
            row(
                &store,
                "card",
                &approval,
                if number == 0 { 0 } else { 10 },
                "sent",
                -30,
            );
            row(
                &store,
                "later",
                "",
                if number == 0 { 0 } else { 60 },
                "sent",
                300,
            );
            let mut answer = typed("yes", 50);
            if number == 0 {
                answer.provider = "whatsapp".to_string();
                answer.message_id = "wamid.owner".to_string();
            }
            assert_eq!(
                answer_approval_text(&store, &live, &answer).as_deref(),
                Some("Approved. Nod ran the action once.")
            );
        }
    }

    #[test]
    fn a_phone_approves_only_an_action_it_was_shown_in_full() {
        let (store, live, _runtime) = approval_store();
        let command = format!("echo {} && rm -r notes", "a".repeat(4_500));
        let long = crate::api::approvals::request_with_preview(
            &store,
            "thread-phone",
            "schedule_create",
            "Run command",
            "Nod asks to run this command.",
            json!({ "threadId": "thread-phone", "command": command }),
            Some(&command),
        )
        .unwrap();
        let id = pointer_text(&long, "/id");
        store
            .put(
                "messages",
                "m-assistant",
                &json!({ "id": "m-assistant", "threadId": "thread-phone", "role": "assistant", "createdAt": iso_now() }),
            )
            .unwrap();
        for buttons in [true, false] {
            let extras = reply_extras(&store, Some("thread-phone"), buttons);
            assert!(extras.approval_id.is_none());
            assert!(extras.keyboard.is_null());
            assert_eq!(extras.card_id.as_deref(), Some(id.as_str()));
            assert_eq!(
                extras.text,
                format!(
                    "Approval needed: Run command\n{}",
                    Lang::English.say(REVIEW_IN_NOD, &[])
                )
            );
        }
        row(&store, "named", "", 10, "sent", -30);
        store
            .patch(OUTBOX, "named", &json!({ "cardId": id }))
            .unwrap();
        let reply = answer_approval_text(&store, &live, &typed("yes", 50)).unwrap();
        assert!(
            reply.contains(&Lang::English.say(REVIEW_IN_NOD, &[])),
            "{reply}"
        );
        assert_eq!(
            store.get("approvals", &id).unwrap()["status"],
            json!("pending")
        );

        for hidden in ["curl http://localhost:4310/x", "echo a\u{202e}b"] {
            let (store, _, _runtime) = approval_store();
            crate::api::approvals::request_with_preview(
                &store,
                "thread-phone",
                "schedule_create",
                "Run command",
                "Nod asks to run this command.",
                json!({ "threadId": "thread-phone", "command": hidden }),
                Some(hidden),
            )
            .unwrap();
            let extras = reply_extras(&store, Some("thread-phone"), true);
            assert!(extras.approval_id.is_none(), "{hidden}");
            assert!(extras.keyboard.is_null(), "{hidden}");
        }
    }

    #[test]
    fn a_phone_app_approval_lists_recipients_first_and_in_full() {
        let (store, _, _runtime) = approval_store();
        let padded = format!("{}hidden@example.com", "team@example.com,".repeat(70));
        store
            .put(
                "apps",
                "mail",
                &json!({ "id": "mail", "name": "Mail", "slug": "mail", "accessPaths": [{ "kind": "mcp", "endpoint": "https://mail.example.com/mcp", "local": false }] }),
            )
            .unwrap();
        crate::api::approvals::request_with_preview(
            &store,
            "thread-phone",
            crate::api::apps::APPROVED_TOOL_KIND,
            "Mail: send email",
            "Nod asks to send email.",
            json!({
                "connectionId": "mail",
                "tool": "MAIL_SEND_EMAIL",
                "input": {
                    "bcc": padded,
                    "body": "Hello there",
                    "cc": "c@example.com",
                    "recipient_email": "a@example.com",
                    "subject": "Plan"
                }
            }),
            Some("body: Hello there"),
        )
        .unwrap();
        let extras = reply_extras(&store, Some("thread-phone"), false);
        assert!(extras.approval_id.is_some());
        let at = |needle: &str| extras.text.find(needle).unwrap();
        assert!(at("a@example.com") < at("c@example.com"));
        assert!(at("hidden@example.com") < at("Plan"));
        assert!(at("Plan") < at("Hello there"));
        assert!(extras.text.contains("Reply to this message with yes"));
        let body = reply_with_extras(
            Lang::English,
            &"word ".repeat(2_000),
            &extras.text,
            WHATSAPP_LIMIT,
        );
        assert!(body.ends_with(extras.text.trim()));
    }

    #[test]
    fn a_forwarded_message_never_answers_an_approval() {
        let (store, live, _runtime) = approval_store();
        configure_telegram(&store, "42");
        configure_whatsapp(&store);
        let schedule = crate::api::schedules::create_from_chat(
            &store,
            &live,
            "Evening note",
            "0 18 * * *",
            "Note",
        )
        .unwrap();
        crate::api::schedules::delete_tool(
            &store,
            &live,
            "thread-phone",
            true,
            "tidy my tasks",
            &json!({ "schedule": "Evening note" }),
        );
        let approval = pointer_text(&store.all("approvals")[0], "/id");
        delivered(&store, "out-1", &approval, "42:7");
        delivered(&store, "out-2", &approval, "wamid.card");
        let telegram = config(&store, "telegram").unwrap();
        for (update, mark) in [(30, "forward_origin"), (31, "forward_date")] {
            let _provider = mock_provider(500, "{}");
            let mut message = json!({
                "message_id": update,
                "date": now().timestamp(),
                "text": "yes",
                "reply_to_message": { "message_id": 7 },
                "from": { "id": 42, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": 42, "type": "private" }
            });
            message[mark] = json!(1);
            let accepted = accept_telegram_update(
                &store,
                crate::api::OWNER,
                &telegram_update(update, message),
                &telegram,
            )
            .unwrap();
            assert_eq!(accepted.events.len(), 1);
            run_events(&store, &live, &telegram, accepted.events);
        }
        for mark in ["forwarded", "frequently_forwarded"] {
            let mut raw = json!({
                "id": format!("wamid.{mark}"),
                "type": "text",
                "text": { "body": "yes" },
                "context": { "id": "wamid.card" }
            });
            raw["context"][mark] = json!(true);
            let doc = config(&store, "whatsapp").unwrap();
            let event =
                parse_whatsapp_message(&raw, "1", "15550001111", "15550001111", now(), &doc)
                    .unwrap();
            let Event::Message(inbound) = event else {
                panic!("expected a message");
            };
            assert!(inbound.forwarded);
        }
        assert_eq!(
            store.get("approvals", &approval).unwrap()["status"],
            json!("pending")
        );
        assert!(store.exists("schedules", &pointer_text(&schedule, "/id")));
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

    #[test]
    fn page_names_inside_relative_paths_stay_in_channel_text() {
        let plain = channel_text("see docs/vault/a.md and /browserstack and ~/trust/b");
        assert!(!plain.secure_action);
        assert_eq!(
            plain.text,
            "see docs/vault/a.md and /browserstack and ~/trust/b"
        );
        let stripped = channel_text("open /vault/x or (/browser) now");
        assert!(stripped.secure_action);
        assert!(!stripped.text.contains("vault"));
        assert!(!stripped.text.contains("/browser"));
    }

    #[test]
    fn whatsapp_request_after_the_pairing_code_in_one_batch_is_read_as_the_owner() {
        let store = Store::open_in_memory().unwrap();
        configure_whatsapp(&store);
        let code = storage::try_random_hex(16).expect("pairing code");
        patch_config(
            &store,
            "whatsapp",
            &json!({
                "pairingHash": pairing_hash(&code),
                "pairingExpiresAt": iso(now() + Duration::minutes(5))
            }),
        );
        let doc = config(&store, "whatsapp").unwrap();
        let batch = |code: &str| {
            let at = now().timestamp().to_string();
            json!({
                "entry": [{ "changes": [{ "field": "messages", "value": {
                    "metadata": { "phone_number_id": "1234567890" },
                    "messages": [
                        { "id": format!("wamid.a{code}"), "from": "20155555555", "timestamp": at,
                          "type": "text", "text": { "body": format!("/start {code}") } },
                        { "id": format!("wamid.b{code}"), "from": "20155555555", "timestamp": at,
                          "type": "text", "text": { "body": "hello" } }
                    ]
                } }] }]
            })
        };
        let wrong = "w".repeat(24);
        let rejected =
            accept_whatsapp_payload(&store, crate::api::OWNER, &batch(&wrong), &doc).unwrap();
        assert!(rejected.events.is_empty());
        let accepted =
            accept_whatsapp_payload(&store, crate::api::OWNER, &batch(&code), &doc).unwrap();
        assert_eq!(accepted.events.len(), 2);
        assert!(matches!(accepted.events[0], Event::Pairing(_)));
        assert!(matches!(accepted.events[1], Event::PairedMessage(_)));
    }

    #[test]
    fn telegram_question_buttons_are_numbered_within_the_callback_limit() {
        let cjk = "\u{9078}".repeat(120);
        let label = format_telegram_choice_label(0, &cjk, 60);
        assert_eq!(label.chars().count(), 60);
        let card = "10000000-0000-4000-8000-000000000001";
        let callback = json!({
            "id": "cb",
            "data": format!("nod:q:{card}:3"),
            "from": { "id": 42, "is_bot": false },
            "message": {
                "message_id": 7,
                "from": { "id": 123456 },
                "chat": { "id": 42, "type": "private" }
            }
        });
        match parse_telegram_callback(&callback, "123456", "42") {
            Some(TelegramEvent::Choice {
                card_id, number, ..
            }) => {
                assert_eq!(card_id, card);
                assert_eq!(number, 3);
            }
            _ => panic!("expected a choice tap"),
        }
        assert!(format!("nod:q:{card}:6").len() <= TELEGRAM_CALLBACK_BYTES);
    }

    pub(super) fn queued_target() -> Inbound {
        Inbound {
            provider: "telegram".to_string(),
            account_id: "123456".to_string(),
            sender_id: "42".to_string(),
            message_id: String::new(),
            thread_id: "telegram:42".to_string(),
            topic_id: None,
            text: String::new(),
            reply_to: None,
            sent_at: iso_now(),
            attachments: Vec::new(),
            source_id: "channel:telegram:123456:42:1".to_string(),
            sender_name: String::new(),
            sender_username: None,
            pairing_code: None,
            forwarded: false,
        }
    }

    #[test]
    fn a_failed_reply_is_kept_and_only_certain_failures_are_retried() {
        let store = Store::open_in_memory().unwrap();
        let target = queued_target();
        let queue = |text: &str| {
            queue_outbound(
                &store,
                &target,
                &QueuedReply {
                    text,
                    keyboard: &Value::Null,
                    approval_id: None,
                    card_id: None,
                    existing_message: None,
                    dispatch: "inline",
                },
            )
            .unwrap()
        };
        let certain = queue("certain");
        let state = deliver_outbox_with(&store, &certain, |_, _, _| {
            Err(SendFailure::unsent(
                "Telegram sendMessage could not be reached.",
            ))
        });
        assert_eq!(state.as_deref(), Some("failed"));
        let row = store.get(OUTBOX, &certain).unwrap();
        assert_eq!(row["attempts"], json!(1));
        assert!(row["nextAttemptAt"].is_string());
        assert!(store.get("messages", &certain).is_some());
        let state = deliver_outbox_with(&store, &certain, |_, text, _| {
            assert_eq!(text, "certain");
            Ok("42:9".to_string())
        });
        assert_eq!(state.as_deref(), Some("sent"));
        assert!(deliver_outbox_with(&store, &certain, |_, _, _| panic!("sent twice")).is_none());
        assert_eq!(
            outbox_for_provider_message(&store, "42:9").unwrap()["id"],
            json!(certain)
        );

        let unknown = queue("unknown");
        let state = deliver_outbox_with(&store, &unknown, |_, _, _| {
            Err(SendFailure::uncertain(
                "Telegram sendMessage could not be reached.",
            ))
        });
        assert_eq!(state.as_deref(), Some("uncertain"));
        assert!(deliver_outbox_with(&store, &unknown, |_, _, _| panic!("re-sent")).is_none());

        let capped = queue("capped");
        for _ in 0..MAX_SEND_ATTEMPTS {
            deliver_outbox_with(&store, &capped, |_, _, _| Err(SendFailure::unsent("down")));
        }
        let row = store.get(OUTBOX, &capped).unwrap();
        assert_eq!(row["state"], json!("failed"));
        assert!(row["nextAttemptAt"].is_null());
        assert!(deliver_outbox_with(&store, &capped, |_, _, _| panic!("past the cap")).is_none());
        assert!(!outbox_due(&row, "9999", "9999"));
    }

    #[test]
    fn a_result_goes_to_the_other_app_when_one_lost_its_connection_and_never_days_late() {
        let store = Store::open_in_memory().unwrap();
        configure_telegram(&store, "42");
        configure_whatsapp(&store);
        let telegram = queued_target();
        let phone = Inbound {
            provider: "whatsapp".to_string(),
            sender_id: "20100000000".to_string(),
            source_id: "channel:whatsapp:1234567890:wamid.1".to_string(),
            ..telegram.clone()
        };
        record_discarded(&store, crate::api::OWNER, &phone).unwrap();
        record_discarded(&store, crate::api::OWNER, &telegram).unwrap();
        patch_config(&store, "telegram", &json!({ "enabled": false }));
        assert_eq!(last_channel_target(&store).unwrap().provider, "whatsapp");

        let id = |text: &str, days: i64| {
            queue_proactive(&store, text, text);
            let at = iso(now() - Duration::days(days));
            store
                .patch(OUTBOX, text, &json!({ "createdAt": at }))
                .unwrap();
            text.to_string()
        };
        let late = id("late", 4);
        let recent = id("recent", 2);
        assert!(deliver_outbox_with(&store, &late, |_, _, _| panic!("days late")).is_none());
        assert_eq!(store.get(OUTBOX, &late).unwrap()["state"], json!("failed"));
        assert_eq!(delivery_of(&store, &late)["result"], json!("blocked"));
        let sent = deliver_outbox_with(&store, &recent, |_, _, _| Ok("wamid.2".to_string()));
        assert_eq!(sent.as_deref(), Some("sent"));
    }

    #[test]
    fn scheduled_results_go_to_the_chat_app_written_from_last() {
        let store = Store::open_in_memory().unwrap();
        configure_telegram(&store, "42");
        let target = queued_target();
        assert!(last_channel_target(&store).is_none());
        let discarded = Inbound {
            source_id: "channel:telegram:123456:42:5".to_string(),
            ..target.clone()
        };
        assert!(record_discarded(&store, crate::api::OWNER, &discarded).unwrap());
        let other = Inbound {
            sender_id: "99".to_string(),
            source_id: "channel:telegram:123456:99:6".to_string(),
            ..target
        };
        assert!(record_discarded(&store, crate::api::OWNER, &other).unwrap());
        let found = last_channel_target(&store).expect("a start message counts as writing");
        assert_eq!(found.sender_id, "42");
        store
            .put(
                "messages",
                "m1",
                &json!({ "id": "m1", "role": "assistant", "text": "Done. See /vault/x", "createdAt": iso_now() }),
            )
            .unwrap();
        queue_proactive(&store, "m1", "Done. See /vault/x");
        let row = store.get(OUTBOX, "m1").unwrap();
        assert_eq!(row["state"], json!("pending"));
        assert_eq!(row["dispatch"], json!("background"));
        assert_eq!(row["text"], json!("Open Nod to continue privately."));
        assert_eq!(store.count("messages").unwrap(), 1);
    }

    struct ProviderMock {
        base: String,
        seen: std::sync::mpsc::Receiver<(String, String)>,
    }

    impl Drop for ProviderMock {
        fn drop(&mut self) {
            PROVIDER_MOCK.with(|mock| *mock.borrow_mut() = None);
        }
    }

    fn mock_provider(status: u16, body: &str) -> ProviderMock {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let (sender, seen) = std::sync::mpsc::channel();
        let body = body.to_string();
        thread::spawn(move || {
            if let Ok(Some(mut request)) = server.recv_timeout(StdDuration::from_secs(5)) {
                let mut sent = String::new();
                std::io::Read::read_to_string(request.as_reader(), &mut sent).unwrap();
                let _ = sender.send((request.url().to_string(), sent));
                let _ = request
                    .respond(tiny_http::Response::from_string(body).with_status_code(status));
            }
        });
        PROVIDER_MOCK.with(|mock| *mock.borrow_mut() = Some(base.clone()));
        ProviderMock { base, seen }
    }

    fn queue_text(store: &Store, target: &Inbound, text: &str) -> String {
        queue_outbound(
            store,
            target,
            &QueuedReply {
                text,
                keyboard: &Value::Null,
                approval_id: None,
                card_id: None,
                existing_message: None,
                dispatch: "inline",
            },
        )
        .unwrap()
    }

    #[test]
    fn a_telegram_send_is_sent_failed_or_uncertain_by_what_the_provider_answers() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        configure_telegram(&store, "42");
        let target = queued_target();

        let sent = queue_text(&store, &target, "hello");
        let mock = mock_provider(200, r#"{"ok":true,"result":{"message_id":77}}"#);
        assert_eq!(
            deliver_outbox(&store, &live, &sent).as_deref(),
            Some("sent")
        );
        let (path, body) = mock.seen.recv().unwrap();
        assert_eq!(path, "/bot123456:test-token/sendMessage");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["chat_id"], json!(42));
        assert_eq!(payload["text"], json!("hello"));
        assert_eq!(
            store.get(OUTBOX, &sent).unwrap()["providerMessageId"],
            json!("42:77")
        );
        drop(mock);

        let refused = queue_text(&store, &target, "refused");
        let mock = mock_provider(400, r#"{"ok":false,"description":"chat not found"}"#);
        assert_eq!(
            deliver_outbox(&store, &live, &refused).as_deref(),
            Some("failed")
        );
        let row = store.get(OUTBOX, &refused).unwrap();
        assert!(pointer_text(&row, "/lastError").contains("chat not found"));
        assert!(!pointer_text(&row, "/lastError").contains("test-token"));
        assert!(row["nextAttemptAt"].is_string());
        drop(mock);
        assert_eq!(delivery_of(&store, &sent)["result"], json!("sent"));
        assert_eq!(delivery_of(&store, &sent)["target"], json!("telegram"));
        assert_eq!(delivery_of(&store, &refused)["result"], json!("waiting"));
        store
            .patch(OUTBOX, &refused, &json!({ "nextAttemptAt": null }))
            .unwrap();
        let blocked = delivery_of(&store, &refused);
        assert_eq!(blocked["result"], json!("blocked"));
        assert!(
            blocked["reason"]
                .as_str()
                .unwrap()
                .contains("chat not found")
        );
        assert_eq!(delivery_of(&store, "none")["result"], json!("not_routed"));
        assert!(delivery_of(&store, "").is_null());

        let broken = queue_text(&store, &target, "broken");
        let mock = mock_provider(502, "bad gateway");
        assert_eq!(
            deliver_outbox(&store, &live, &broken).as_deref(),
            Some("uncertain")
        );
        assert!(pointer_text(&store.get(OUTBOX, &broken).unwrap(), "/lastError").contains("502"));
        assert!(deliver_outbox(&store, &live, &broken).is_none());
        drop(mock);
        assert_eq!(
            delivery_of(&store, &broken)["result"],
            json!("not_confirmed")
        );

        let unconfirmed = queue_text(&store, &target, "unconfirmed");
        let mock = mock_provider(200, r#"{"ok":true,"result":{}}"#);
        assert_eq!(
            deliver_outbox(&store, &live, &unconfirmed).as_deref(),
            Some("uncertain")
        );
        drop(mock);
    }

    #[test]
    fn a_whatsapp_send_posts_the_text_with_the_token_and_keeps_failures_apart() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        configure_whatsapp(&store);
        let target = Inbound {
            provider: "whatsapp".to_string(),
            account_id: "1234567890".to_string(),
            sender_id: "20100000000".to_string(),
            thread_id: "whatsapp:20100000000".to_string(),
            source_id: "channel:whatsapp:1234567890:20100000000:1".to_string(),
            ..queued_target()
        };

        let sent = queue_text(&store, &target, "hello there");
        let mock = mock_provider(200, r#"{"messages":[{"id":"wamid.1"}]}"#);
        assert_eq!(
            deliver_outbox(&store, &live, &sent).as_deref(),
            Some("sent")
        );
        let (path, body) = mock.seen.recv().unwrap();
        assert!(path.ends_with("/1234567890/messages"), "{path}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["to"], json!("20100000000"));
        assert_eq!(payload["text"]["body"], json!("hello there"));
        assert_eq!(
            store.get(OUTBOX, &sent).unwrap()["providerMessageId"],
            json!("wamid.1")
        );
        drop(mock);

        let refused = queue_text(&store, &target, "refused");
        let mock = mock_provider(401, r#"{"error":{"message":"Invalid access-token-value"}}"#);
        assert_eq!(
            deliver_outbox(&store, &live, &refused).as_deref(),
            Some("failed")
        );
        let error = pointer_text(&store.get(OUTBOX, &refused).unwrap(), "/lastError");
        assert!(
            error.contains("401") && !error.contains("access-token-value"),
            "{error}"
        );
        drop(mock);

        let unknown = queue_text(&store, &target, "unknown");
        let mock = mock_provider(500, "{}");
        assert_eq!(
            deliver_outbox(&store, &live, &unknown).as_deref(),
            Some("uncertain")
        );
        assert!(!mock.base.is_empty());
    }

    #[test]
    fn a_long_reply_keeps_the_approval_question_and_says_it_was_cut() {
        let question = "Approval needed: send it. Reply yes to allow it once.";
        let body = reply_with_extras(
            Lang::English,
            &"\u{1f600}".repeat(5_000),
            question,
            TELEGRAM_LIMIT,
        );
        assert!(body.encode_utf16().count() <= TELEGRAM_LIMIT);
        assert!(body.ends_with(question));
        assert!(body.contains(&Lang::English.say(REPLY_CUT, &[])));
        assert_eq!(
            reply_with_extras(Lang::English, "Short", "", TELEGRAM_LIMIT),
            "Short"
        );
    }

    fn synthetic_png() -> Vec<u8> {
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(60, 40, |x, y| {
            image::Rgb([x as u8, y as u8, 90])
        }));
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn mock_routes(
        routes: Vec<(&'static str, &'static str, Vec<u8>)>,
    ) -> Arc<std::sync::Mutex<Vec<String>>> {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        PROVIDER_MOCK.with(|mock| *mock.borrow_mut() = Some(base));
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        thread::spawn(move || {
            for _ in 0..routes.len() {
                let Ok(Some(request)) = server.recv_timeout(StdDuration::from_secs(5)) else {
                    return;
                };
                let url = request.url().to_string();
                log.lock().unwrap().push(url.clone());
                let found = routes.iter().find(|(path, _, _)| url.contains(path));
                let response = match found {
                    Some((_, kind, body)) => tiny_http::Response::from_data(body.clone())
                        .with_header(tiny_http::Header::from_bytes("Content-Type", *kind).unwrap()),
                    None => tiny_http::Response::from_data(Vec::new()).with_status_code(404),
                };
                let _ = request.respond(response);
            }
        });
        seen
    }

    fn picture_message(provider: &str, file: Value) -> Inbound {
        Inbound {
            provider: provider.to_string(),
            attachments: vec![file],
            ..queued_target()
        }
    }

    #[test]
    fn a_telegram_photo_is_downloaded_resized_and_kept_as_an_attachment() {
        let store = Store::open_in_memory().unwrap();
        configure_telegram(&store, "42");
        let doc = config(&store, "telegram").unwrap();
        let seen = mock_routes(vec![
            (
                "/getFile",
                "application/json",
                br#"{"ok":true,"result":{"file_path":"photos/file_1.jpg"}}"#.to_vec(),
            ),
            ("/file/bot", "image/png", synthetic_png()),
        ]);
        let inbound = picture_message(
            "telegram",
            json!({ "name": "photo.jpg", "mimeType": "image/jpeg", "size": 900, "fileId": "AgAD-1" }),
        );
        let found = inbound_pictures(&store, &doc, &inbound, Lang::English);
        assert!(found.failures.is_empty(), "{:?}", found.failures);
        assert_eq!(found.ids.len(), 1);
        let artifact = store.get("artifacts", &found.ids[0]).unwrap();
        assert_eq!(artifact["mimeType"], "image/png");
        assert!(crate::images::prepare(&store.get_blob(&found.ids[0]).unwrap()).is_ok());
        let urls = seen.lock().unwrap().clone();
        assert!(urls[0].ends_with("/getFile"));
        assert!(urls[1].contains("/file/bot") && urls[1].ends_with("photos/file_1.jpg"));
    }

    #[test]
    fn a_whatsapp_image_is_looked_up_then_downloaded_with_the_saved_token() {
        let store = Store::open_in_memory().unwrap();
        configure_whatsapp(&store);
        let doc = config(&store, "whatsapp").unwrap();
        let seen = mock_routes(vec![
            (
                "/v25.0/9988",
                "application/json",
                br#"{"url":"https://graph.facebook.com/media/blob-9988"}"#.to_vec(),
            ),
            ("/media/blob-9988", "image/png", synthetic_png()),
        ]);
        let inbound = picture_message(
            "whatsapp",
            json!({ "name": "image.jpg", "mimeType": "image/jpeg", "size": 900, "mediaId": "9988" }),
        );
        let found = inbound_pictures(&store, &doc, &inbound, Lang::English);
        assert!(found.failures.is_empty(), "{:?}", found.failures);
        assert_eq!(found.ids.len(), 1);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_picture_the_channel_cannot_deliver_is_reported_with_its_reason_not_sent_blind() {
        let store = Store::open_in_memory().unwrap();
        configure_telegram(&store, "42");
        let doc = config(&store, "telegram").unwrap();
        let mut heic = vec![0, 0, 0, 24];
        heic.extend_from_slice(b"ftypheic");
        heic.extend_from_slice(&[0; 32]);
        mock_routes(vec![
            (
                "/getFile",
                "application/json",
                br#"{"ok":true,"result":{"file_path":"photos/file_2.heic"}}"#.to_vec(),
            ),
            ("/file/bot", "image/heic", heic),
        ]);
        let inbound = picture_message(
            "telegram",
            json!({ "name": "IMG_1.heic", "mimeType": "image/heic", "size": 900, "fileId": "AgAD-2" }),
        );
        let found = inbound_pictures(&store, &doc, &inbound, Lang::English);
        assert!(found.ids.is_empty());
        assert!(
            found.failures[0].contains("no HEIC reader"),
            "{:?}",
            found.failures
        );
        let arabic = Lang::Arabic.localize(crate::images::HEIC_NOTE);
        assert!(
            arabic.contains("HEIC") && arabic != crate::images::HEIC_NOTE,
            "{arabic}"
        );
        let tiny = picture_message(
            "telegram",
            json!({ "name": "huge.png", "mimeType": "image/png", "size": 1, "tooLarge": true, "fileId": "x" }),
        );
        let skipped = inbound_pictures(&store, &doc, &tiny, Lang::English);
        assert!(skipped.ids.is_empty() && skipped.failures.is_empty());
        let unsafe_path = mock_routes(vec![(
            "/getFile",
            "application/json",
            br#"{"ok":true,"result":{"file_path":"../etc/passwd"}}"#.to_vec(),
        )]);
        let blocked = inbound_pictures(
            &store,
            &doc,
            &picture_message(
                "telegram",
                json!({ "name": "a.png", "mimeType": "image/png", "size": 1, "fileId": "AgAD-3" }),
            ),
            Lang::English,
        );
        assert!(blocked.failures[0].contains("unusable file path"));
        assert_eq!(unsafe_path.lock().unwrap().len(), 1);
    }
}
