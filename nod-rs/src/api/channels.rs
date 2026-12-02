//! Telegram and WhatsApp messaging channel configuration, pairing, and live bot routing.

use super::{Ctx, Reply, bots, chat, text, vault};
use crate::db::Store;
use crate::runtime::storage;
use crate::server::Live;
use crate::util::now;
use chrono::Duration;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration as StdDuration;

const WHATSAPP_GRAPH_VERSION: &str = "v25.0";

static TELEGRAM_POLLER_RUNNING: OnceLock<AtomicBool> = OnceLock::new();

fn poller_flag() -> &'static AtomicBool {
    TELEGRAM_POLLER_RUNNING.get_or_init(|| AtomicBool::new(false))
}

/// Ensures the background Telegram polling worker starts once if Telegram is enabled.
pub fn ensure_background_listeners(store: Arc<Store>, live: Arc<Live>) {
    let settings = store.setting("channel_telegram").unwrap_or(Value::Null);
    let enabled = settings
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mode = text(&settings, "mode");
    if enabled && mode != "webhook" {
        spawn_telegram_poller(store, live);
    }
}

/// Handles `/api/channels*`, `/api/channel-settings*`, and `/api/webhooks/whatsapp`.
pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    match (method, path) {
        ("GET", "/api/channels") => Some(channels_status(ctx)),
        ("GET", "/api/channel-settings") => Some(channel_settings(ctx)),
        ("PUT", "/api/channel-settings/telegram") => Some(save_telegram(ctx)),
        ("DELETE", "/api/channel-settings/telegram") => Some(disable_channel(ctx, "telegram")),
        ("POST", "/api/channel-settings/telegram/pairing") => Some(restart_telegram_pairing(ctx)),
        ("POST", "/api/channel-settings/telegram/confirm") => Some(confirm_telegram(ctx, None)),
        ("POST", "/api/channel-settings/telegram/user") => {
            let id = text(&ctx.body, "allowedUserId").trim().to_string();
            Some(confirm_telegram(ctx, Some(id)))
        }
        ("POST", "/api/channel-settings/telegram/reconnect") => {
            Some(reconnect_channel(ctx, "telegram"))
        }
        ("PUT", "/api/channel-settings/whatsapp") => Some(save_whatsapp(ctx)),
        ("DELETE", "/api/channel-settings/whatsapp") => Some(disable_channel(ctx, "whatsapp")),
        ("POST", "/api/channel-settings/whatsapp/reconnect") => {
            Some(reconnect_channel(ctx, "whatsapp"))
        }
        ("GET", "/api/webhooks/whatsapp") => Some(whatsapp_webhook_verify(ctx)),
        ("POST", "/api/webhooks/whatsapp") => Some(whatsapp_webhook(ctx)),
        _ => None,
    }
}

fn telegram_summary(doc: Option<&Value>) -> Value {
    let Some(cfg) = doc else {
        return json!({ "provider": "telegram", "enabled": false });
    };
    json!({
        "provider": "telegram",
        "enabled": cfg.get("enabled").and_then(Value::as_bool).unwrap_or(false),
        "accountName": cfg.get("accountName").cloned().unwrap_or(Value::Null),
        "accountHandle": cfg.get("accountHandle").cloned().unwrap_or(Value::Null),
        "mode": cfg.get("mode").cloned().unwrap_or(json!("polling")),
        "webhookStatus": cfg.get("webhookStatus").cloned().unwrap_or(Value::Null),
        "webhookUrl": cfg.get("webhookUrl").cloned().unwrap_or(Value::Null),
        "allowedUserId": cfg.get("allowedUserId").cloned().unwrap_or(Value::Null),
        "pairedUser": cfg.get("pairedUser").cloned().unwrap_or(Value::Null),
        "pairedUsername": cfg.get("pairedUsername").cloned().unwrap_or(Value::Null),
        "pairingCandidate": cfg.get("pairingCandidate").cloned().unwrap_or(Value::Null),
        "pairingExpiresAt": cfg.get("pairingExpiresAt").cloned().unwrap_or(Value::Null),
    })
}

fn whatsapp_summary(doc: Option<&Value>) -> Value {
    let Some(cfg) = doc else {
        return json!({ "provider": "whatsapp", "enabled": false });
    };
    json!({
        "provider": "whatsapp",
        "enabled": cfg.get("enabled").and_then(Value::as_bool).unwrap_or(false),
        "accountName": cfg.get("accountName").cloned().unwrap_or(Value::Null),
        "accountHandle": cfg.get("accountHandle").cloned().unwrap_or(Value::Null),
        "mode": cfg.get("mode").cloned().unwrap_or(json!("webhook")),
        "connectionState": cfg.get("connectionState").cloned().unwrap_or(Value::Null),
        "webhookStatus": cfg.get("webhookStatus").cloned().unwrap_or(Value::Null),
        "webhookUrl": cfg.get("webhookUrl").cloned().unwrap_or(Value::Null),
        "lastError": cfg.get("lastError").cloned().unwrap_or(Value::Null),
    })
}

fn channels_status(ctx: &Ctx) -> Reply {
    let tg = ctx.store.setting("channel_telegram");
    let wa = ctx.store.setting("channel_whatsapp");

    let tg_enabled = tg
        .as_ref()
        .and_then(|v| v.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let wa_enabled = wa
        .as_ref()
        .and_then(|v| v.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    Reply::ok(json!({
        "channels": [
            {
                "provider": "telegram",
                "status": if tg_enabled { "configured" } else { "disabled" },
                "missing": if tg_enabled { json!([]) } else { json!(["botToken"]) },
                "available": tg_enabled
            },
            {
                "provider": "whatsapp",
                "status": if wa_enabled { "configured" } else { "disabled" },
                "missing": if wa_enabled { json!([]) } else { json!(["credentials"]) },
                "available": wa_enabled
            }
        ],
        "error": Value::Null
    }))
}

fn channel_settings(ctx: &Ctx) -> Reply {
    let tg = ctx.store.setting("channel_telegram");
    let wa = ctx.store.setting("channel_whatsapp");
    Reply::ok(json!({
        "ready": true,
        "channels": [
            telegram_summary(tg.as_ref()),
            whatsapp_summary(wa.as_ref())
        ]
    }))
}

fn telegram_get_me(bot_token: &str) -> Result<(String, String), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(StdDuration::from_secs(6))
        .timeout(StdDuration::from_secs(10))
        .build();
    let url = format!("https://api.telegram.org/bot{}/getMe", bot_token.trim());
    let resp = agent.get(&url).call().map_err(|_| {
        "Could not verify the bot token with Telegram. Check the token and your network."
            .to_string()
    })?;
    let val: Value = serde_json::from_str(&resp.into_string().map_err(|e| e.to_string())?)
        .map_err(|_| "Unexpected response from Telegram.".to_string())?;
    if !val.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        return Err("Telegram rejected that bot token.".to_string());
    }
    let name = val
        .pointer("/result/first_name")
        .and_then(Value::as_str)
        .unwrap_or("Telegram Bot")
        .to_string();
    let username = val
        .pointer("/result/username")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let handle = if username.is_empty() {
        String::new()
    } else {
        format!("@{username}")
    };
    Ok((name, handle))
}

fn telegram_send_message(bot_token: &str, chat_id: i64, message: &str) {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(StdDuration::from_secs(6))
        .timeout(StdDuration::from_secs(12))
        .build();
    let url = format!("https://api.telegram.org/bot{bot_token}/sendMessage");
    let _ = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .send_string(
            &json!({
                "chat_id": chat_id,
                "text": message
            })
            .to_string(),
        );
}

fn save_telegram(ctx: &Ctx) -> Reply {
    let bot_token = text(&ctx.body, "botToken").trim().to_string();
    let webhook_url = text(&ctx.body, "webhookUrl").trim().to_string();
    if bot_token.is_empty() {
        return Reply::error(400, "Enter your Telegram bot token.");
    }
    let (account_name, account_handle) = match telegram_get_me(&bot_token) {
        Ok(pair) => pair,
        Err(err) => return Reply::error(400, err),
    };
    let enc_token = match vault::encrypt_secret(&bot_token) {
        Ok(v) => v,
        Err(e) => return Reply::error(500, e),
    };

    let pairing_code = storage::random_hex(16); // exactly 32 alphanumeric hex characters
    let expires_at =
        (now() + Duration::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mode = if webhook_url.is_empty() {
        "polling"
    } else {
        "webhook"
    };
    let doc = json!({
        "enabled": true,
        "tokenEnc": enc_token,
        "accountName": account_name,
        "accountHandle": account_handle,
        "mode": mode,
        "webhookStatus": if webhook_url.is_empty() { Value::Null } else { json!("registered") },
        "webhookUrl": if webhook_url.is_empty() { Value::Null } else { json!(webhook_url) },
        "pairingCode": pairing_code,
        "pairingExpiresAt": expires_at,
        "pairingCandidate": Value::Null,
        "allowedUserId": Value::Null,
        "pairedUser": Value::Null,
        "pairedUsername": Value::Null,
        "lastUpdateId": 0,
    });
    ctx.store.set_setting("channel_telegram", &doc);
    if mode == "polling" {
        spawn_telegram_poller(Arc::clone(ctx.store), Arc::clone(ctx.live));
    }
    ctx.live.notify("channels");
    ctx.refresh();
    let pairing_url = format!(
        "https://t.me/{}?start={}",
        account_handle.trim_start_matches('@'),
        pairing_code
    );
    Reply::ok(json!({
        "channel": telegram_summary(Some(&doc)),
        "pairingUrl": pairing_url
    }))
}

fn restart_telegram_pairing(ctx: &Ctx) -> Reply {
    let Some(mut doc) = ctx.store.setting("channel_telegram") else {
        return Reply::error(404, "Connect your Telegram bot token first.");
    };
    let pairing_code = storage::random_hex(16);
    let expires_at =
        (now() + Duration::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("pairingCode".to_string(), json!(pairing_code));
        obj.insert("pairingExpiresAt".to_string(), json!(expires_at));
        obj.insert("pairingCandidate".to_string(), Value::Null);
    }
    ctx.store.set_setting("channel_telegram", &doc);
    spawn_telegram_poller(Arc::clone(ctx.store), Arc::clone(ctx.live));
    ctx.live.notify("channels");
    let handle = text(&doc, "accountHandle");
    let pairing_url = format!(
        "https://t.me/{}?start={}",
        handle.trim_start_matches('@'),
        pairing_code
    );
    Reply::ok(json!({
        "channel": telegram_summary(Some(&doc)),
        "pairingUrl": pairing_url
    }))
}

fn confirm_telegram(ctx: &Ctx, explicit_id: Option<String>) -> Reply {
    let Some(mut doc) = ctx.store.setting("channel_telegram") else {
        return Reply::error(404, "Telegram is not connected.");
    };
    let (uid, uname, uhandle) = if let Some(id) = explicit_id {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Reply::error(400, "Enter a valid numeric Telegram user ID.");
        }
        (id, "Telegram User".to_string(), String::new())
    } else {
        let Some(cand) = doc.get("pairingCandidate").filter(|v| !v.is_null()) else {
            return Reply::error(400, "Send the Start command to your bot in Telegram first.");
        };
        (text(cand, "id"), text(cand, "name"), text(cand, "username"))
    };
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("allowedUserId".to_string(), json!(uid));
        obj.insert("pairedUser".to_string(), json!(uname));
        obj.insert(
            "pairedUsername".to_string(),
            if uhandle.is_empty() {
                Value::Null
            } else {
                json!(uhandle)
            },
        );
        obj.insert("pairingExpiresAt".to_string(), Value::Null);
        obj.insert("pairingCandidate".to_string(), Value::Null);
    }
    ctx.store.set_setting("channel_telegram", &doc);
    ctx.live.notify("channels");
    ctx.refresh();
    Reply::ok(json!({ "channel": telegram_summary(Some(&doc)) }))
}

fn save_whatsapp(ctx: &Ctx) -> Reply {
    let access_token = text(&ctx.body, "accessToken").trim().to_string();
    let app_secret = text(&ctx.body, "appSecret").trim().to_string();
    let phone_id = text(&ctx.body, "phoneNumberId").trim().to_string();
    let allowed = text(&ctx.body, "allowedNumber").trim().to_string();
    let verify = text(&ctx.body, "verifyToken").trim().to_string();
    let webhook = text(&ctx.body, "webhookUrl").trim().to_string();
    if access_token.is_empty()
        || app_secret.is_empty()
        || phone_id.is_empty()
        || allowed.is_empty()
        || verify.is_empty()
    {
        return Reply::error(400, "Complete all required WhatsApp Cloud API credentials.");
    }
    let enc_access = match vault::encrypt_secret(&access_token) {
        Ok(v) => v,
        Err(e) => return Reply::error(500, e),
    };
    let enc_secret = match vault::encrypt_secret(&app_secret) {
        Ok(v) => v,
        Err(e) => return Reply::error(500, e),
    };
    let enc_verify = match vault::encrypt_secret(&verify) {
        Ok(v) => v,
        Err(e) => return Reply::error(500, e),
    };
    let doc = json!({
        "enabled": true,
        "accountName": format!("WhatsApp +{allowed}"),
        "accountHandle": phone_id,
        "mode": "webhook",
        "connectionState": "connected",
        "webhookStatus": if webhook.is_empty() { "manual_setup" } else { "registered" },
        "webhookUrl": if webhook.is_empty() { Value::Null } else { json!(webhook) },
        "phoneNumberId": phone_id,
        "allowedNumber": allowed,
        "accessTokenEnc": enc_access,
        "appSecretEnc": enc_secret,
        "verifyTokenEnc": enc_verify,
        "lastError": Value::Null,
    });
    ctx.store.set_setting("channel_whatsapp", &doc);
    ctx.live.notify("channels");
    ctx.refresh();
    Reply::ok(json!({ "channel": whatsapp_summary(Some(&doc)) }))
}

fn disable_channel(ctx: &Ctx, provider: &str) -> Reply {
    let key = format!("channel_{provider}");
    ctx.store.set_setting(&key, &json!({ "enabled": false }));
    ctx.live.notify("channels");
    ctx.refresh();
    let summary = if provider == "telegram" {
        telegram_summary(None)
    } else {
        whatsapp_summary(None)
    };
    Reply::ok(json!({ "channel": summary }))
}

fn reconnect_channel(ctx: &Ctx, provider: &str) -> Reply {
    if provider == "telegram" {
        let Some(doc) = ctx.store.setting("channel_telegram") else {
            return Reply::error(404, "Telegram is not connected.");
        };
        let Ok(token) = vault::decrypt_secret(&text(&doc, "tokenEnc")) else {
            return Reply::error(500, "Could not decrypt stored bot token.");
        };
        if let Err(err) = telegram_get_me(&token) {
            return Reply::error(400, err);
        }
        spawn_telegram_poller(Arc::clone(ctx.store), Arc::clone(ctx.live));
        return Reply::ok(json!({ "channel": telegram_summary(Some(&doc)) }));
    }
    let Some(doc) = ctx.store.setting("channel_whatsapp") else {
        return Reply::error(404, "WhatsApp is not connected.");
    };
    Reply::ok(json!({ "channel": whatsapp_summary(Some(&doc)) }))
}

fn whatsapp_webhook_verify(ctx: &Ctx) -> Reply {
    let mode = ctx.param("hub.mode").unwrap_or_default();
    let token = ctx.param("hub.verify_token").unwrap_or_default();
    let challenge = ctx.param("hub.challenge").unwrap_or_default();
    let Some(doc) = ctx.store.setting("channel_whatsapp") else {
        return Reply::error(403, "WhatsApp not configured.");
    };
    if doc.get("enabled").and_then(Value::as_bool) != Some(true) {
        return Reply::error(403, "WhatsApp not configured.");
    }
    let expected = vault::decrypt_secret(&text(&doc, "verifyTokenEnc")).unwrap_or_default();
    if mode == "subscribe"
        && !expected.is_empty()
        && !challenge.is_empty()
        && constant_time_eq(token.as_bytes(), expected.as_bytes())
    {
        return Reply::text(
            200,
            challenge.chars().take(256).collect::<String>(),
            "text/plain",
        );
    }
    Reply::error(403, "Verification token mismatch.")
}

pub(crate) fn whatsapp_signature_matches(
    store: &Store,
    signature: Option<&str>,
    body: &[u8],
) -> bool {
    let Some(doc) = store.setting("channel_whatsapp") else {
        return false;
    };
    if doc.get("enabled").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let Ok(secret) = vault::decrypt_secret(&text(&doc, "appSecretEnc")) else {
        return false;
    };
    if secret.is_empty() {
        return false;
    }
    signature.is_some_and(|value| signature_matches(&secret, value, body))
}

fn whatsapp_webhook(ctx: &Ctx) -> Reply {
    let Some(doc) = ctx.store.setting("channel_whatsapp") else {
        return Reply::ok(json!({ "ok": true }));
    };
    if doc.get("enabled").and_then(Value::as_bool) != Some(true) {
        return Reply::ok(json!({ "ok": true }));
    }
    let access_token = vault::decrypt_secret(&text(&doc, "accessTokenEnc")).unwrap_or_default();
    let phone_number_id = text(&doc, "phoneNumberId");
    let allowed = whatsapp_number(&text(&doc, "allowedNumber"));
    if access_token.is_empty() || phone_number_id.is_empty() || allowed.is_empty() {
        return Reply::ok(json!({ "ok": true }));
    }
    for (message_id, from, message) in whatsapp_messages(&ctx.body) {
        if whatsapp_number(&from) != allowed {
            continue;
        }
        if ctx.store.exists("whatsapp-inbound", &message_id) {
            continue;
        }
        let marker = json!({ "at": crate::util::iso_now(), "from": &from });
        if !ctx.store.put_once("whatsapp-inbound", &message_id, &marker) {
            continue;
        }
        let store = Arc::clone(ctx.store);
        let live = Arc::clone(ctx.live);
        let access_token = access_token.clone();
        let phone_number_id = phone_number_id.clone();
        thread::spawn(move || {
            reply_whatsapp(store, live, access_token, phone_number_id, from, message);
        });
    }
    Reply::ok(json!({ "ok": true }))
}

fn reply_whatsapp(
    store: Arc<Store>,
    live: Arc<Live>,
    access_token: String,
    phone_number_id: String,
    to: String,
    message: String,
) {
    if let Some(reply) =
        chat::accept_channel_reply(store.as_ref(), live.as_ref(), &message, "whatsapp")
    {
        let reply: String = reply.trim().chars().take(4096).collect();
        if !reply.is_empty() {
            let result = whatsapp_send_message(&access_token, &phone_number_id, &to, &reply);
            update_whatsapp_error(store.as_ref(), live.as_ref(), result.err());
        }
        return;
    }
    let bot_id = bots::main_bot(store.as_ref())
        .map(|bot| text(&bot, "id"))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "main".to_string());
    let system = bots::build_system_prompt(store.as_ref(), &bot_id, false);
    let reply = match crate::llm::complete_with_selection(
        store.as_ref(),
        None,
        None,
        Some(&system),
        &[("user".to_string(), message.clone())],
    ) {
        Ok(output) => output.text,
        Err(error) if error == crate::llm::DEMO => crate::llm::demo_reply(&message),
        Err(error) => format!("Could not answer right now: {error}"),
    };
    let reply: String = reply.trim().chars().take(4096).collect();
    if reply.is_empty() {
        return;
    }
    let result = whatsapp_send_message(&access_token, &phone_number_id, &to, &reply);
    update_whatsapp_error(store.as_ref(), live.as_ref(), result.err());
}

fn whatsapp_send_message(
    access_token: &str,
    phone_number_id: &str,
    to: &str,
    message: &str,
) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(StdDuration::from_secs(8))
        .timeout(StdDuration::from_secs(20))
        .build();
    let url =
        format!("https://graph.facebook.com/{WHATSAPP_GRAPH_VERSION}/{phone_number_id}/messages");
    let payload = json!({
        "messaging_product": "whatsapp",
        "recipient_type": "individual",
        "to": to,
        "type": "text",
        "text": { "preview_url": false, "body": message }
    });
    match agent
        .post(&url)
        .set("Authorization", &format!("Bearer {access_token}"))
        .set("Content-Type", "application/json")
        .send_string(&payload.to_string())
    {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(status, response)) => {
            let detail = response.into_string().unwrap_or_default();
            let detail: String = detail.chars().take(300).collect();
            Err(format!(
                "WhatsApp rejected the reply with status {status}: {detail}"
            ))
        }
        Err(error) => Err(format!(
            "Could not reach WhatsApp to send the reply: {error}"
        )),
    }
}

fn update_whatsapp_error(store: &Store, live: &Live, error: Option<String>) {
    let Some(mut config) = store.setting("channel_whatsapp") else {
        return;
    };
    let Some(object) = config.as_object_mut() else {
        return;
    };
    match error {
        Some(message) => {
            object.insert(
                "lastError".to_string(),
                json!(message.chars().take(300).collect::<String>()),
            );
        }
        None => {
            if object.remove("lastError").is_none() {
                return;
            }
        }
    }
    store.set_setting("channel_whatsapp", &config);
    live.notify("channels");
}

fn whatsapp_messages(payload: &Value) -> Vec<(String, String, String)> {
    let Some(entries) = payload.get("entry").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut messages = Vec::new();
    for entry in entries {
        let Some(changes) = entry.get("changes").and_then(Value::as_array) else {
            continue;
        };
        for change in changes {
            let Some(items) = change.pointer("/value/messages").and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                if item.get("type").and_then(Value::as_str) != Some("text") {
                    continue;
                }
                let (Some(id), Some(from), Some(body)) = (
                    item.get("id").and_then(Value::as_str),
                    item.get("from").and_then(Value::as_str),
                    item.pointer("/text/body").and_then(Value::as_str),
                ) else {
                    continue;
                };
                let (id, from, body) = (id.trim(), from.trim(), body.trim());
                if id.is_empty() || id.len() > 256 || from.is_empty() || body.is_empty() {
                    continue;
                }
                messages.push((
                    id.to_string(),
                    from.to_string(),
                    body.chars().take(8000).collect(),
                ));
            }
        }
    }
    messages
}

fn whatsapp_number(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect()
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

fn hex_bytes(value: &str) -> Option<[u8; 32]> {
    let bytes = value.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut output = [0u8; 32];
    for (index, slot) in output.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(output)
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

fn spawn_telegram_poller(store: Arc<Store>, live: Arc<Live>) {
    if poller_flag().swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(move || {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(StdDuration::from_secs(8))
            .timeout(StdDuration::from_secs(20))
            .build();
        while let Some(mut cfg) = store.setting("channel_telegram") {
            let enabled = cfg.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let mode = text(&cfg, "mode");
            if !enabled || mode == "webhook" {
                break;
            }
            let Ok(token) = vault::decrypt_secret(&text(&cfg, "tokenEnc")) else {
                break;
            };
            let offset = cfg.get("lastUpdateId").and_then(Value::as_i64).unwrap_or(0);
            let url = format!(
                "https://api.telegram.org/bot{token}/getUpdates?timeout=10&offset={}",
                offset + 1
            );
            let Ok(resp) = agent.get(&url).call() else {
                thread::sleep(StdDuration::from_secs(4));
                continue;
            };
            let Ok(body) = resp.into_string() else {
                thread::sleep(StdDuration::from_secs(2));
                continue;
            };
            let Ok(parsed) = serde_json::from_str::<Value>(&body) else {
                thread::sleep(StdDuration::from_secs(2));
                continue;
            };
            if let Some(updates) = parsed.get("result").and_then(Value::as_array) {
                for upd in updates {
                    let uid = upd
                        .get("update_id")
                        .and_then(Value::as_i64)
                        .unwrap_or(offset);
                    if let Some(obj) = cfg.as_object_mut() {
                        obj.insert("lastUpdateId".to_string(), json!(uid));
                    }
                    let Some(msg) = upd.get("message") else {
                        continue;
                    };
                    let chat_id = msg.pointer("/chat/id").and_then(Value::as_i64).unwrap_or(0);
                    let from_id = msg
                        .pointer("/from/id")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        .to_string();
                    let from_name = msg
                        .pointer("/from/first_name")
                        .and_then(Value::as_str)
                        .unwrap_or("User")
                        .to_string();
                    let from_user = msg
                        .pointer("/from/username")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let text_msg = msg.get("text").and_then(Value::as_str).unwrap_or("").trim();
                    let pairing_code = text(&cfg, "pairingCode");
                    if !pairing_code.is_empty() && text_msg == format!("/start {pairing_code}") {
                        if let Some(obj) = cfg.as_object_mut() {
                            obj.insert(
                                "pairingCandidate".to_string(),
                                json!({
                                    "id": from_id,
                                    "name": from_name,
                                    "username": from_user
                                }),
                            );
                        }
                        store.set_setting("channel_telegram", &cfg);
                        live.notify("channels");
                        telegram_send_message(
                            &token,
                            chat_id,
                            "Account detected! Return to Nod to confirm.",
                        );
                        continue;
                    }
                    let allowed = text(&cfg, "allowedUserId");
                    if !allowed.is_empty() && allowed == from_id && !text_msg.is_empty() {
                        if let Some(reply) = chat::accept_channel_reply(
                            store.as_ref(),
                            live.as_ref(),
                            text_msg,
                            "telegram",
                        ) {
                            telegram_send_message(&token, chat_id, &reply);
                            continue;
                        }
                        let main_bot = bots::main_bot(store.as_ref());
                        let bot_id = main_bot
                            .as_ref()
                            .map(|b| text(b, "id"))
                            .unwrap_or_else(|| "main".to_string());
                        let sys = bots::build_system_prompt(store.as_ref(), &bot_id, false);
                        let reply_text = match crate::llm::complete_with_selection(
                            store.as_ref(),
                            None,
                            None,
                            Some(&sys),
                            &[("user".to_string(), text_msg.to_string())],
                        ) {
                            Ok(out) => out.text,
                            Err(e) if e == crate::llm::DEMO => crate::llm::demo_reply(text_msg),
                            Err(e) => format!("Could not answer right now: {e}"),
                        };
                        telegram_send_message(&token, chat_id, &reply_text);
                    }
                }
                store.set_setting("channel_telegram", &cfg);
            }
        }
        poller_flag().store(false, Ordering::SeqCst);
    });
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_sha256_matches_the_known_vector() {
        let signature = hmac_sha256(b"key", b"The quick brown fox jumps over the lazy dog");
        let encoded: String = signature.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(
            encoded,
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
        assert!(signature_matches(
            "key",
            "sha256=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8",
            b"The quick brown fox jumps over the lazy dog"
        ));
        assert!(!signature_matches(
            "key",
            "sha256=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd9",
            b"The quick brown fox jumps over the lazy dog"
        ));
        assert!(!signature_matches(
            "key",
            "sha1=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8",
            b"The quick brown fox jumps over the lazy dog"
        ));
    }

    #[test]
    fn webhook_reads_text_messages_and_skips_the_rest() {
        let payload = json!({
            "entry": [{
                "changes": [
                    {
                        "value": {
                            "messages": [
                                {
                                    "id": "m1",
                                    "from": "20100000000",
                                    "type": "text",
                                    "text": { "body": "  hello  " }
                                },
                                {
                                    "id": "m2",
                                    "from": "20100000000",
                                    "type": "image"
                                },
                                {
                                    "id": "m3",
                                    "from": "20100000000",
                                    "type": "text",
                                    "text": {}
                                }
                            ]
                        }
                    },
                    {
                        "value": {
                            "statuses": [{ "id": "s1", "status": "read" }]
                        }
                    }
                ]
            }]
        });
        let messages = whatsapp_messages(&payload);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].0, "m1");
        assert_eq!(messages[0].1, "20100000000");
        assert_eq!(messages[0].2, "hello");
        assert!(whatsapp_messages(&json!({ "entry": [] })).is_empty());
        assert!(whatsapp_messages(&json!({})).is_empty());
    }

    #[test]
    fn numbers_compare_without_formatting() {
        assert_eq!(whatsapp_number("+20 (100) 000-0000"), "201000000000");
        assert_eq!(whatsapp_number("201000000000"), "201000000000");
        assert_eq!(whatsapp_number(" "), "");
    }

    #[test]
    fn summary_exposes_the_last_delivery_error_without_secrets() {
        let summary = whatsapp_summary(Some(&json!({
            "enabled": true,
            "accessTokenEnc": "secret",
            "appSecretEnc": "secret",
            "verifyTokenEnc": "secret",
            "lastError": "WhatsApp rejected the reply with status 400"
        })));
        assert_eq!(
            summary["lastError"],
            json!("WhatsApp rejected the reply with status 400")
        );
        assert!(summary.get("accessTokenEnc").is_none());
        assert!(summary.get("appSecretEnc").is_none());
        assert!(summary.get("verifyTokenEnc").is_none());
    }
}
