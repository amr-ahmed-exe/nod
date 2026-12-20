use super::{Ctx, Reply};
use crate::db::Store;
use crate::util::{
    base64url_encode, iso, iso_now, now, parse_iso, sha256_hex, try_random_base64url, uuid,
};
use chrono::{DateTime, Datelike, Duration, Utc};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;

#[cfg(windows)]
mod dpapi {
    use core::ffi::c_void;

    #[repr(C)]
    struct CryptIntegerBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            p_data_in: *const CryptIntegerBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const CryptIntegerBlob,
            pv_reserved: *const c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut CryptIntegerBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const CryptIntegerBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const CryptIntegerBlob,
            pv_reserved: *const c_void,
            p_prompt_struct: *const c_void,
            dw_flags: u32,
            p_data_out: *mut CryptIntegerBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(hmem: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

    pub fn protect(plain: &str) -> Result<String, String> {
        if plain.is_empty() {
            return Ok(String::new());
        }
        let mut bytes = plain.as_bytes().to_vec();
        let input = CryptIntegerBlob {
            cb_data: u32::try_from(bytes.len()).map_err(|_| "Secret is too large.".to_string())?,
            pb_data: bytes.as_mut_ptr(),
        };
        let mut out = CryptIntegerBlob {
            cb_data: 0,
            pb_data: core::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pb_data.is_null() {
            return Err("Windows credential encryption failed.".to_string());
        }
        let cipher =
            unsafe { core::slice::from_raw_parts(out.pb_data, out.cb_data as usize) }.to_vec();
        unsafe { LocalFree(out.pb_data.cast()) };
        Ok(format!("dpapi:{}", hex_encode(&cipher)))
    }

    pub fn unprotect(encoded: &str) -> Result<String, String> {
        if encoded.is_empty() {
            return Ok(String::new());
        }
        let Some(hex) = encoded.strip_prefix("dpapi:") else {
            return Ok(encoded.to_string());
        };
        let mut cipher = hex_decode(hex)?;
        let input = CryptIntegerBlob {
            cb_data: u32::try_from(cipher.len())
                .map_err(|_| "Ciphertext is too large.".to_string())?,
            pb_data: cipher.as_mut_ptr(),
        };
        let mut out = CryptIntegerBlob {
            cb_data: 0,
            pb_data: core::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                core::ptr::null_mut(),
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pb_data.is_null() {
            return Err("Windows credential decryption failed.".to_string());
        }
        let plain =
            unsafe { core::slice::from_raw_parts(out.pb_data, out.cb_data as usize) }.to_vec();
        unsafe { LocalFree(out.pb_data.cast()) };
        String::from_utf8(plain).map_err(|_| "Stored secret is not valid UTF-8.".to_string())
    }

    fn hex_encode(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn hex_decode(hex: &str) -> Result<Vec<u8>, String> {
        if !hex.len().is_multiple_of(2) {
            return Err("Invalid encrypted secret encoding.".to_string());
        }
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| "Invalid hex.".to_string()))
            .collect()
    }
}

pub use super::vault_key::place;

#[cfg(windows)]
pub fn encrypt_secret(place: &str, plain: &str) -> Result<String, String> {
    super::vault_key::registered(place)?;
    dpapi::protect(plain)
}

#[cfg(not(windows))]
pub fn encrypt_secret(place: &str, plain: &str) -> Result<String, String> {
    super::vault_key::seal(place, plain)
}

pub(crate) fn save_login_from_browser(
    store: &Store,
    owner: &str,
    raw: &Value,
) -> Result<(), (u16, String)> {
    save_login(store, owner, raw)
        .map(|_| ())
        .map_err(|failure| (failure.status, failure.message))
}

#[cfg(windows)]
pub fn decrypt_secret(_place: &str, encoded: &str) -> Result<String, String> {
    dpapi::unprotect(encoded)
}

#[cfg(not(windows))]
pub fn decrypt_secret(place: &str, encoded: &str) -> Result<String, String> {
    super::vault_key::open(place, encoded)
}

const ENTRIES: &str = "vault_entries";
const REQUESTS: &str = "credential_requests";
const USES: &str = "vault_uses";
const SELECTIONS: &str = "credential_account_selections";
const REQUEST_KEY: &str = "vault_request_key";
const MAX_SCAN: usize = 10_000;
const MAX_LIST: usize = 500;
const MAX_SAVED: usize = 100;
const MAX_FIELDS: usize = 20;
const MAX_METHODS: usize = 10;
const MAX_IMPORT: usize = 500;
const MAX_LABEL: usize = 100;
const MAX_ORIGIN: usize = 2048;
const MAX_AUTHENTICATOR: usize = 2048;
const MAX_USERNAME: usize = 1024;
const MAX_PASSWORD: usize = 8192;
const MAX_SELECTOR: usize = 2048;
const VAULT_BODY: usize = 16_384;
const IMPORT_BODY: usize = 5_000_000;
const METHOD_MINUTES: i64 = 30;
const FLOW_MINUTES: i64 = 30;
const SELECTION_MINUTES: i64 = 10;

#[derive(Debug)]
struct VaultFailure {
    status: u16,
    message: String,
}

impl VaultFailure {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug)]
struct LoginSecret {
    username: String,
    password: String,
    authenticator: Option<String>,
}

#[derive(Debug)]
struct CardSecret {
    cardholder: String,
    card_number: String,
    expiry_month: i64,
    expiry_year: i64,
}

#[derive(Debug)]
struct ParsedUrl {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: String,
    has_query: bool,
    has_fragment: bool,
}

#[derive(Debug)]
struct CredentialInput {
    origin: String,
    label: String,
    kind: String,
    username_selector: Option<String>,
}

#[derive(Debug)]
struct RequestRow {
    key: String,
    id: String,
    thread_id: String,
    browser_id: String,
    turn_id: String,
    root_turn_id: String,
    origin: String,
    label: String,
    kind: String,
    status: String,
    operation_status: String,
    token_hash: String,
    token: String,
    selectors: Value,
    inspection: Value,
    flow_id: String,
    flow_expires_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    failed_at: Option<String>,
}

impl RequestRow {
    fn parse(key: String, doc: Value) -> Self {
        let created_at = parse_iso(&text_any(&doc, "createdAt", "created_at")).unwrap_or_else(now);
        Self {
            key,
            id: text_any(&doc, "id", "id"),
            thread_id: text_any(&doc, "threadId", "thread_id"),
            browser_id: text_any(&doc, "browserId", "browser_id"),
            turn_id: text_any(&doc, "turnId", "turn_id"),
            root_turn_id: text_any(&doc, "rootTurnId", "root_turn_id"),
            origin: text_any(&doc, "origin", "origin"),
            label: text_any(&doc, "label", "label"),
            kind: text_any(&doc, "kind", "kind"),
            status: text_any(&doc, "status", "status"),
            operation_status: text_any(&doc, "operationStatus", "operation_status"),
            token_hash: text_any(&doc, "tokenHash", "token_hash"),
            token: text_any(&doc, "token", "token"),
            selectors: doc.get("selectors").cloned().unwrap_or(Value::Null),
            inspection: doc.get("inspection").cloned().unwrap_or(Value::Null),
            flow_id: text_any(&doc, "flowId", "flow_id"),
            flow_expires_at: parse_iso(&text_any(&doc, "flowExpiresAt", "flow_expires_at")),
            created_at,
            failed_at: doc
                .get("failedAt")
                .or_else(|| doc.get("failed_at"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
        }
    }

    fn id(&self) -> String {
        if self.id.is_empty() {
            self.key.clone()
        } else {
            self.id.clone()
        }
    }

    fn browser(&self) -> String {
        if self.browser_id.is_empty() {
            self.thread_id.clone()
        } else {
            self.browser_id.clone()
        }
    }
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn value_any<'a>(value: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    value.get(camel).or_else(|| value.get(snake))
}

fn text_any(value: &Value, camel: &str, snake: &str) -> String {
    value_any(value, camel, snake)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn owned_by(value: &Value, owner: &str) -> bool {
    match value_any(value, "ownerId", "owner_id")
        .or_else(|| value.get("owner"))
        .and_then(Value::as_str)
    {
        Some(found) => found == owner,
        None => true,
    }
}

fn owned_pairs(store: &Store, collection: &str, owner: &str) -> Vec<(String, Value)> {
    store
        .pairs(collection)
        .into_iter()
        .filter(|(_, doc)| owned_by(doc, owner))
        .take(MAX_SCAN)
        .collect()
}

fn schema_error() -> VaultFailure {
    VaultFailure::new(400, "Check the credential fields.")
}

fn too_large() -> Reply {
    Reply::error(413, "This is too large. Import fewer logins at a time.")
}

fn strict_keys(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), VaultFailure> {
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        Err(schema_error())
    } else {
        Ok(())
    }
}

fn required_string(
    map: &Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<String, VaultFailure> {
    match map.get(key) {
        Some(Value::String(value)) if value.chars().count() <= max => Ok(value.clone()),
        _ => Err(schema_error()),
    }
}

fn optional_string(
    map: &Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<String>, VaultFailure> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(value)) if value.chars().count() <= max => Ok(Some(value.clone())),
        _ => Err(schema_error()),
    }
}

fn required_trimmed(
    map: &Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<String, VaultFailure> {
    let value = required_string(map, key, max)?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(schema_error());
    }
    Ok(trimmed.to_string())
}

fn int_field(map: &Map<String, Value>, key: &str, min: i64, max: i64) -> Result<i64, VaultFailure> {
    match map.get(key).and_then(Value::as_i64) {
        Some(value) if (min..=max).contains(&value) => Ok(value),
        _ => Err(schema_error()),
    }
}

fn body_kind(body: &Value) -> Result<Option<String>, VaultFailure> {
    let map = body.as_object().ok_or_else(schema_error)?;
    match map.get("kind") {
        None => Ok(None),
        Some(Value::String(kind)) if kind == "login" || kind == "card" => Ok(Some(kind.clone())),
        _ => Err(schema_error()),
    }
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1")
}

fn parse_url(raw: &str) -> Option<ParsedUrl> {
    if raw.is_empty()
        || raw.len() > 4096
        || raw
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    let scheme_end = raw.find("://")?;
    let scheme = &raw[..scheme_end];
    let mut scheme_chars = scheme.chars();
    let first = scheme_chars.next()?;
    if !first.is_ascii_alphabetic()
        || !scheme_chars.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let rest = &raw[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let remainder = &rest[authority_end..];
    let (before_fragment, has_fragment) = match remainder.split_once('#') {
        Some((head, _)) => (head, true),
        None => (remainder, false),
    };
    let (before_query, has_query) = match before_fragment.split_once('?') {
        Some((head, _)) => (head, true),
        None => (before_fragment, false),
    };
    let path = if before_query.is_empty() {
        "/".to_string()
    } else {
        before_query.to_string()
    };
    let (host, port) = split_authority(authority)?;
    Some(ParsedUrl {
        scheme,
        host,
        port,
        path,
        has_query,
        has_fragment,
    })
}

fn split_authority(authority: &str) -> Option<(String, Option<u16>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let inside = &rest[..end];
        if inside.is_empty()
            || !inside
                .chars()
                .all(|character| character.is_ascii_hexdigit() || matches!(character, ':' | '.'))
        {
            return None;
        }
        let host = format!("[{}]", inside.to_ascii_lowercase());
        let after = &rest[end + 1..];
        if after.is_empty() {
            return Some((host, None));
        }
        let port = after.strip_prefix(':')?;
        return Some((host, parse_port(port)?));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, parse_port(port)?),
        None => (authority, None),
    };
    if host.is_empty()
        || host.starts_with('.')
        || host.contains("..")
        || !host.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_')
        })
    {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

fn parse_port(raw: &str) -> Option<Option<u16>> {
    if raw.is_empty() {
        return Some(None);
    }
    if !raw.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok().map(Some)
}

fn origin_of(parsed: &ParsedUrl) -> String {
    let port = match parsed.port {
        Some(443) if parsed.scheme == "https" => String::new(),
        Some(80) if parsed.scheme == "http" => String::new(),
        Some(port) => format!(":{port}"),
        None => String::new(),
    };
    format!("{}://{}{}", parsed.scheme, parsed.host, port)
}

fn has_userinfo(raw: &str) -> bool {
    let Some(scheme_end) = raw.find("://") else {
        return false;
    };
    let rest = &raw[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest[..authority_end].contains('@')
}

fn credential_url(raw: &str) -> Result<ParsedUrl, VaultFailure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VaultFailure::new(
            400,
            "The website address is not valid. Enter a URL such as https://example.com.",
        ));
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    if has_userinfo(&candidate) {
        return Err(VaultFailure::new(
            400,
            "Remove the username and password from the website address. Enter them in the login fields.",
        ));
    }
    let parsed = parse_url(&candidate).ok_or_else(|| {
        VaultFailure::new(
            400,
            "The website address is not valid. Enter a URL such as https://example.com.",
        )
    })?;
    if parsed.scheme != "https" && !(parsed.scheme == "http" && is_loopback(&parsed.host)) {
        return Err(VaultFailure::new(
            400,
            "This website address needs HTTPS. Use an address that starts with https://, such as https://example.com.",
        ));
    }
    Ok(parsed)
}

fn saved_credential_origin(raw: &str) -> Result<String, VaultFailure> {
    Ok(origin_of(&credential_url(raw)?))
}

fn credential_origin(raw: &str) -> Result<String, VaultFailure> {
    let parsed = credential_url(raw)?;
    if parsed.path != "/" || parsed.has_query || parsed.has_fragment {
        return Err(VaultFailure::new(
            400,
            "Use only the website origin, such as https://example.com. Remove the path, query, and fragment.",
        ));
    }
    Ok(origin_of(&parsed))
}

fn full_host(host: &str) -> bool {
    if is_loopback(host) {
        return true;
    }
    let bytes = host.as_bytes();
    bytes.iter().enumerate().any(|(index, byte)| {
        *byte == b'.'
            && index > 0
            && index + 1 < bytes.len()
            && bytes[index - 1] != b'.'
            && bytes[index + 1] != b'.'
    })
}

fn require_full_host(raw: &str) -> Result<(), VaultFailure> {
    let origin = saved_credential_origin(raw)?;
    let parsed = parse_url(&origin).ok_or_else(|| {
        VaultFailure::new(
            400,
            "The website address is not valid. Enter a URL such as https://example.com.",
        )
    })?;
    if full_host(&parsed.host) {
        Ok(())
    } else {
        Err(VaultFailure::new(
            400,
            "The website domain is incomplete. Enter the full domain, such as example.com.",
        ))
    }
}

fn is_ip(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.parse::<Ipv4Addr>().is_ok() || bare.contains(':')
}

fn registrable(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() == 2 {
        return true;
    }
    labels.len() == 3
        && matches!(
            labels[1],
            "co" | "com" | "org" | "net" | "gov" | "ac" | "edu"
        )
}

fn credential_origins(raw: &str) -> Result<Vec<String>, VaultFailure> {
    let origin = credential_origin(raw)?;
    let parsed = parse_url(&origin).ok_or_else(|| {
        VaultFailure::new(
            400,
            "The website address is not valid. Enter a URL such as https://example.com.",
        )
    })?;
    if parsed.host.starts_with("www.") || is_loopback(&parsed.host) || is_ip(&parsed.host) {
        return Ok(vec![origin]);
    }
    if !registrable(&parsed.host) {
        return Ok(vec![origin]);
    }
    let mut alternate = ParsedUrl {
        scheme: parsed.scheme,
        host: format!("www.{}", parsed.host),
        port: parsed.port,
        path: parsed.path,
        has_query: parsed.has_query,
        has_fragment: parsed.has_fragment,
    };
    alternate.host.make_ascii_lowercase();
    Ok(vec![origin, origin_of(&alternate)])
}

fn base32(value: &str) -> Option<String> {
    let secret: String = value
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .collect::<String>()
        .trim_end_matches('=')
        .to_ascii_uppercase();
    if !(16..=256).contains(&secret.len())
        || !matches!(secret.len() % 8, 0 | 2 | 4 | 5 | 7)
        || !secret
            .chars()
            .all(|character| character.is_ascii_uppercase() || matches!(character, '2'..='7'))
    {
        return None;
    }
    Some(secret)
}

fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        if key == name {
            Some(crate::util::percent_decode(value))
        } else {
            None
        }
    })
}

fn authenticator_key(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    if !text.to_ascii_lowercase().starts_with("otpauth://") {
        let secret = base32(text)?;
        return Some(format!(
            "otpauth://totp/?secret={secret}&algorithm=SHA1&digits=6&period=30"
        ));
    }
    let rest = &text["otpauth://".len()..];
    let host_end = rest.find(['/', '?']).unwrap_or(rest.len());
    if !rest[..host_end].eq_ignore_ascii_case("totp") {
        return None;
    }
    let query = rest.split_once('?')?.1;
    let secret = base32(&query_value(query, "secret")?)?;
    let algorithm = query_value(query, "algorithm")
        .unwrap_or_else(|| "SHA1".to_string())
        .to_ascii_uppercase();
    if !matches!(algorithm.as_str(), "SHA1" | "SHA256" | "SHA512") {
        return None;
    }
    let digits = query_value(query, "digits")
        .unwrap_or_else(|| "6".to_string())
        .parse::<i64>()
        .ok()?;
    if !matches!(digits, 6..=8) {
        return None;
    }
    let period = query_value(query, "period")
        .unwrap_or_else(|| "30".to_string())
        .parse::<i64>()
        .ok()?;
    if !(1..=300).contains(&period) {
        return None;
    }
    Some(format!(
        "otpauth://totp/?secret={secret}&algorithm={algorithm}&digits={digits}&period={period}"
    ))
}

fn saved_authenticator(value: Option<String>) -> Result<Option<String>, VaultFailure> {
    match value {
        None => Ok(None),
        Some(raw) if raw.trim().is_empty() => Ok(None),
        Some(raw) => authenticator_key(&raw).map(Some).ok_or_else(|| {
            VaultFailure::new(
                400,
                "The authenticator key is not valid. Paste the setup key or otpauth:// link from the website.",
            )
        }),
    }
}

fn username_hint(username: &str) -> String {
    if username.is_empty() {
        String::new()
    } else {
        let prefix: String = username.chars().take(2).collect();
        format!("{prefix}…")
    }
}

fn email_like(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !value.chars().any(char::is_whitespace)
}

fn identifier_label(username: &str) -> &'static str {
    if email_like(username) {
        "Email"
    } else {
        "Username"
    }
}

fn normalized_iso(raw: &str) -> String {
    parse_iso(raw).map(iso).unwrap_or_else(|| raw.to_string())
}

fn login_metadata(key: &str, entry: &Value, username: Option<&str>) -> Value {
    let id = {
        let stored = text_of(entry, "id");
        if stored.is_empty() {
            key.to_string()
        } else {
            stored
        }
    };
    let hint = {
        let stored = text_any(entry, "usernameHint", "username_hint");
        if stored.is_empty() {
            username.map(username_hint).unwrap_or_default()
        } else {
            stored
        }
    };
    let mut view = json!({
        "kind": "login",
        "id": id,
        "label": text_of(entry, "label"),
        "origin": text_of(entry, "origin"),
        "usernameHint": hint,
        "updatedAt": normalized_iso(&text_any(entry, "updatedAt", "updated_at")),
    });
    if let Some(username) = username
        && let Some(object) = view.as_object_mut()
    {
        object.insert(
            "identifierLabel".to_string(),
            json!(identifier_label(username)),
        );
    }
    view
}

fn card_metadata(key: &str, entry: &Value) -> Value {
    let id = {
        let stored = text_of(entry, "id");
        if stored.is_empty() {
            key.to_string()
        } else {
            stored
        }
    };
    json!({
        "kind": "card",
        "id": id,
        "label": text_of(entry, "label"),
        "brand": text_of(entry, "brand"),
        "last4": text_of(entry, "last4"),
        "expiryMonth": value_any(entry, "expiryMonth", "expiry_month").and_then(Value::as_i64).unwrap_or(1),
        "expiryYear": value_any(entry, "expiryYear", "expiry_year").and_then(Value::as_i64).unwrap_or(2030),
        "updatedAt": normalized_iso(&text_any(entry, "updatedAt", "updated_at")),
    })
}

fn is_login(entry: &Value) -> bool {
    text_of(entry, "kind") != "card"
}

fn open_login(collection: &str, id: &str, entry: &Value) -> Result<LoginSecret, VaultFailure> {
    let ciphertext = text_of(entry, "ciphertext");
    if !ciphertext.is_empty() {
        let plain = decrypt_secret(&place(collection, id, "ciphertext"), &ciphertext)
            .map_err(|_| VaultFailure::new(500, "This saved login could not be opened."))?;
        let parsed: Value = serde_json::from_str(&plain)
            .map_err(|_| VaultFailure::new(500, "This saved login could not be opened."))?;
        let map = parsed
            .as_object()
            .ok_or_else(|| VaultFailure::new(500, "This saved login could not be opened."))?;
        if strict_keys(map, &["username", "password", "authenticator"]).is_err() {
            return Err(VaultFailure::new(
                500,
                "This saved login could not be opened.",
            ));
        }
        let username = map
            .get("username")
            .and_then(Value::as_str)
            .ok_or_else(|| VaultFailure::new(500, "This saved login could not be opened."))?;
        let password = map
            .get("password")
            .and_then(Value::as_str)
            .ok_or_else(|| VaultFailure::new(500, "This saved login could not be opened."))?;
        let authenticator = map
            .get("authenticator")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        return Ok(LoginSecret {
            username: username.to_string(),
            password: password.to_string(),
            authenticator,
        });
    }
    let password = decrypt_secret(
        &place(collection, id, "passwordEnc"),
        &text_of(entry, "passwordEnc"),
    )
    .map_err(|_| VaultFailure::new(500, "This saved login could not be opened."))?;
    let authenticator = {
        let encrypted = text_of(entry, "authenticatorEnc");
        if encrypted.is_empty() {
            None
        } else {
            Some(
                decrypt_secret(&place(collection, id, "authenticatorEnc"), &encrypted)
                    .map_err(|_| VaultFailure::new(500, "This saved login could not be opened."))?,
            )
        }
    };
    Ok(LoginSecret {
        username: text_of(entry, "username"),
        password,
        authenticator,
    })
}

fn seal_login(collection: &str, id: &str, secret: &LoginSecret) -> Result<String, VaultFailure> {
    let mut value = json!({
        "username": secret.username,
        "password": secret.password,
    });
    if let Some(authenticator) = &secret.authenticator
        && !authenticator.is_empty()
        && let Some(object) = value.as_object_mut()
    {
        object.insert("authenticator".to_string(), json!(authenticator));
    }
    encrypt_secret(&place(collection, id, "ciphertext"), &value.to_string())
        .map_err(|_| VaultFailure::new(500, "The Vault could not save this login."))
}

fn open_card(id: &str, entry: &Value) -> Result<CardSecret, VaultFailure> {
    let ciphertext = text_of(entry, "ciphertext");
    if !ciphertext.is_empty() {
        let plain = decrypt_secret(&place(ENTRIES, id, "ciphertext"), &ciphertext)
            .map_err(|_| VaultFailure::new(500, "This saved card could not be opened."))?;
        let parsed: Value = serde_json::from_str(&plain)
            .map_err(|_| VaultFailure::new(500, "This saved card could not be opened."))?;
        let map = parsed
            .as_object()
            .ok_or_else(|| VaultFailure::new(500, "This saved card could not be opened."))?;
        if strict_keys(
            map,
            &["cardholder", "cardNumber", "expiryMonth", "expiryYear"],
        )
        .is_err()
        {
            return Err(VaultFailure::new(
                500,
                "This saved card could not be opened.",
            ));
        }
        let cardholder = map
            .get("cardholder")
            .and_then(Value::as_str)
            .ok_or_else(|| VaultFailure::new(500, "This saved card could not be opened."))?;
        let card_number = map
            .get("cardNumber")
            .and_then(Value::as_str)
            .filter(|value| {
                (12..=19).contains(&value.len())
                    && value.chars().all(|character| character.is_ascii_digit())
            })
            .ok_or_else(|| VaultFailure::new(500, "This saved card could not be opened."))?;
        let expiry_month = map
            .get("expiryMonth")
            .and_then(Value::as_i64)
            .filter(|value| (1..=12).contains(value))
            .ok_or_else(|| VaultFailure::new(500, "This saved card could not be opened."))?;
        let expiry_year = map
            .get("expiryYear")
            .and_then(Value::as_i64)
            .filter(|value| (2000..=9999).contains(value))
            .ok_or_else(|| VaultFailure::new(500, "This saved card could not be opened."))?;
        return Ok(CardSecret {
            cardholder: cardholder.to_string(),
            card_number: card_number.to_string(),
            expiry_month,
            expiry_year,
        });
    }
    let card_number = decrypt_secret(
        &place(ENTRIES, id, "cardNumberEnc"),
        &text_of(entry, "cardNumberEnc"),
    )
    .map_err(|_| VaultFailure::new(500, "This saved card could not be opened."))?;
    if !card_number
        .chars()
        .all(|character| character.is_ascii_digit())
        || !(12..=19).contains(&card_number.len())
    {
        return Err(VaultFailure::new(
            500,
            "This saved card could not be opened.",
        ));
    }
    Ok(CardSecret {
        cardholder: text_of(entry, "cardholder"),
        card_number,
        expiry_month: value_any(entry, "expiryMonth", "expiry_month")
            .and_then(Value::as_i64)
            .unwrap_or(1),
        expiry_year: value_any(entry, "expiryYear", "expiry_year")
            .and_then(Value::as_i64)
            .unwrap_or(2030),
    })
}

fn seal_card(id: &str, secret: &CardSecret) -> Result<String, VaultFailure> {
    encrypt_secret(
        &place(ENTRIES, id, "ciphertext"),
        &json!({
            "cardholder": secret.cardholder,
            "cardNumber": secret.card_number,
            "expiryMonth": secret.expiry_month,
            "expiryYear": secret.expiry_year,
        })
        .to_string(),
    )
    .map_err(|_| VaultFailure::new(500, "The Vault could not save this card."))
}

fn normalized_card_number(value: &str) -> Result<String, VaultFailure> {
    let invalid = || {
        VaultFailure::new(
            400,
            "The card number is not valid. Check that all digits match your card.",
        )
    };
    if value.is_empty()
        || !value
            .chars()
            .all(|character| character.is_ascii_digit() || matches!(character, ' ' | '-'))
    {
        return Err(invalid());
    }
    let number: String = value
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    if !(12..=19).contains(&number.len()) {
        return Err(invalid());
    }
    let first = number.as_bytes()[0];
    if number.as_bytes().iter().all(|byte| *byte == first) {
        return Err(invalid());
    }
    let mut sum = 0_u32;
    let mut double = false;
    for byte in number.as_bytes().iter().rev() {
        let mut digit = u32::from(byte - b'0');
        if double {
            digit *= 2;
            if digit > 9 {
                digit -= 9;
            }
        }
        sum += digit;
        double = !double;
    }
    if !sum.is_multiple_of(10) {
        return Err(invalid());
    }
    Ok(number)
}

fn validate_card_expiry(month: i64, year: i64) -> Result<(), VaultFailure> {
    let current = Utc::now();
    let current_year = i64::from(current.year());
    let current_month = i64::from(current.month());
    if year > current_year + 30 {
        return Err(VaultFailure::new(
            400,
            "The expiry year is too far in the future. Enter the year shown on your card.",
        ));
    }
    if year < current_year || (year == current_year && month < current_month) {
        return Err(VaultFailure::new(
            400,
            "This card has expired. Use a card that has not expired.",
        ));
    }
    Ok(())
}

fn card_brand(number: &str) -> &'static str {
    if number.starts_with('4') {
        return "Visa";
    }
    if number.starts_with("34") || number.starts_with("37") {
        return "American Express";
    }
    let prefix = number
        .get(..4)
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    if number.starts_with("51")
        || number.starts_with("52")
        || number.starts_with("53")
        || number.starts_with("54")
        || number.starts_with("55")
        || (2221..=2720).contains(&prefix)
    {
        return "Mastercard";
    }
    if number.starts_with("6011")
        || number.starts_with("65")
        || number.starts_with("644")
        || number.starts_with("645")
        || number.starts_with("646")
        || number.starts_with("647")
        || number.starts_with("648")
        || number.starts_with("649")
    {
        return "Discover";
    }
    "Card"
}

pub(crate) struct SecretLogin {
    username: String,
    password: String,
    authenticator: Option<String>,
}

impl SecretLogin {
    pub(crate) fn username(&self) -> &str {
        &self.username
    }

    pub(crate) fn password(&self) -> &str {
        &self.password
    }

    pub(crate) fn authenticator(&self) -> Option<&str> {
        self.authenticator.as_deref()
    }
}

impl std::fmt::Debug for SecretLogin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SecretLogin")
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SavedLogin {
    pub id: String,
    pub label: String,
    pub hint: String,
}

fn saved_login(key: &str, entry: &Value) -> SavedLogin {
    let metadata = login_metadata(key, entry, None);
    SavedLogin {
        id: text_of(&metadata, "id"),
        label: text_of(&metadata, "label"),
        hint: text_of(&metadata, "usernameHint"),
    }
}

pub(crate) fn logins_for_origin(store: &Store, owner: &str, origin: &str) -> Vec<SavedLogin> {
    let wanted = origin.to_ascii_lowercase();
    login_pairs(store, owner)
        .into_iter()
        .filter(|(_, entry)| text_of(entry, "origin").to_ascii_lowercase() == wanted)
        .map(|(key, entry)| saved_login(&key, &entry))
        .collect()
}

pub(crate) fn login_for_use(
    store: &Store,
    owner: &str,
    id: &str,
    origin: &str,
) -> Result<(SavedLogin, SecretLogin), String> {
    let (key, entry) = login_pairs(store, owner)
        .into_iter()
        .find(|(key, entry)| saved_login(key, entry).id == id)
        .ok_or_else(|| "That saved login is no longer in the Vault.".to_string())?;
    if !text_of(&entry, "origin").eq_ignore_ascii_case(origin) {
        return Err("That saved login belongs to a different website.".to_string());
    }
    let secret = open_login(ENTRIES, &key, &entry).map_err(|failure| failure.message)?;
    Ok((
        saved_login(&key, &entry),
        SecretLogin {
            username: secret.username,
            password: secret.password,
            authenticator: secret.authenticator,
        },
    ))
}

pub(crate) fn claim_sign_in(
    store: &Store,
    owner: &str,
    turn_id: &str,
    origin: &str,
    kind: &str,
    item_id: &str,
) -> Result<bool, String> {
    let id = sha256_hex(format!("{turn_id}\n{origin}\n{kind}\n{item_id}").as_bytes());
    let doc = json!({
        "id": id,
        "ownerId": owner,
        "rootTurnId": turn_id,
        "turnId": turn_id,
        "origin": origin,
        "kind": kind,
        "itemId": item_id,
        "status": "submitted",
        "createdAt": iso_now(),
    });
    store.put_once(USES, &id, &doc)
}

pub(crate) fn note_sign_in(store: &Store, owner: &str, origin: &str, item_id: &str) {
    record_activity(
        store,
        owner,
        "sign_in",
        origin,
        item_id,
        "login",
        "Signed in with a saved login",
    );
}

#[allow(clippy::too_many_arguments)]
fn record_activity(
    store: &Store,
    owner: &str,
    action: &str,
    origin: &str,
    item_id: &str,
    item_kind: &str,
    task: &str,
) {
    let id = uuid();
    let doc = json!({
        "id": id,
        "ownerId": owner,
        "at": iso_now(),
        "action": action,
        "origin": origin,
        "itemId": item_id,
        "itemKind": item_kind,
        "task": task,
        "reason": "owner",
    });
    let _ = store.put("vault_activity", &id, &doc);
}

fn notify_vault(ctx: &Ctx) {
    ctx.live.notify("vault");
    ctx.refresh();
}

fn reply(result: Result<Value, VaultFailure>) -> Reply {
    match result {
        Ok(body) => Reply::ok(body),
        Err(failure) => Reply::error(failure.status, failure.message),
    }
}

fn entry_pairs(store: &Store, owner: &str) -> Vec<(String, Value)> {
    owned_pairs(store, ENTRIES, owner)
}

fn login_pairs(store: &Store, owner: &str) -> Vec<(String, Value)> {
    entry_pairs(store, owner)
        .into_iter()
        .filter(|(_, entry)| is_login(entry))
        .collect()
}

fn updated_at(entry: &Value) -> String {
    normalized_iso(&text_any(entry, "updatedAt", "updated_at"))
}

fn list_entries(ctx: &Ctx) -> Result<Value, VaultFailure> {
    let mut all = entry_pairs(ctx.store, ctx.owner);
    all.sort_by(|left, right| {
        updated_at(&right.1)
            .cmp(&updated_at(&left.1))
            .then_with(|| right.0.cmp(&left.0))
    });
    all.truncate(MAX_LIST);
    let mut entries = Vec::with_capacity(all.len());
    for (key, entry) in all {
        if is_login(&entry) {
            match open_login(ENTRIES, &key, &entry) {
                Ok(secret) => {
                    let mut view = login_metadata(&key, &entry, Some(&secret.username));
                    if let Some(object) = view.as_object_mut() {
                        object.insert("username".to_string(), json!(secret.username));
                    }
                    entries.push(view);
                }
                Err(_) => {
                    let mut view = login_metadata(&key, &entry, None);
                    if let Some(object) = view.as_object_mut() {
                        object.insert("username".to_string(), json!(""));
                        object.insert("unreadable".to_string(), json!(true));
                    }
                    entries.push(view);
                }
            }
        } else {
            entries.push(card_metadata(&key, &entry));
        }
    }
    Ok(Value::Array(entries))
}

fn save_login(store: &Store, owner: &str, raw: &Value) -> Result<Value, VaultFailure> {
    let map = raw.as_object().ok_or_else(schema_error)?;
    strict_keys(
        map,
        &[
            "kind",
            "label",
            "origin",
            "username",
            "password",
            "authenticatorKey",
        ],
    )?;
    if let Some(kind) = map.get("kind")
        && kind.as_str() != Some("login")
    {
        return Err(schema_error());
    }
    let label = required_trimmed(map, "label", MAX_LABEL)?;
    let origin_raw = required_string(map, "origin", MAX_ORIGIN)?;
    let username = optional_string(map, "username", MAX_USERNAME)?.unwrap_or_default();
    let password = optional_string(map, "password", MAX_PASSWORD)?.unwrap_or_default();
    if username.trim().is_empty() && password.is_empty() {
        return Err(schema_error());
    }
    let authenticator =
        saved_authenticator(optional_string(map, "authenticatorKey", MAX_AUTHENTICATOR)?)?;
    let origin = saved_credential_origin(&origin_raw)?;
    let matching: Vec<(String, Value, LoginSecret)> = login_pairs(store, owner)
        .into_iter()
        .filter(|(_, entry)| text_of(entry, "origin") == origin)
        .filter_map(|(key, entry)| {
            let secret = open_login(ENTRIES, &key, &entry).ok()?;
            if secret.username == username {
                Some((key, entry, secret))
            } else {
                None
            }
        })
        .collect();
    let current = matching
        .iter()
        .find(|(_, _, secret)| !secret.password.is_empty())
        .or_else(|| matching.first());
    if let Some((key, entry, secret)) = current {
        let password = if password.is_empty() {
            secret.password.clone()
        } else {
            password
        };
        let key_value = authenticator
            .clone()
            .or_else(|| secret.authenticator.clone());
        if password == secret.password && key_value == secret.authenticator {
            return Ok(login_metadata(key, entry, Some(&username)));
        }
        let ciphertext = seal_login(
            ENTRIES,
            &key,
            &LoginSecret {
                username: username.clone(),
                password,
                authenticator: key_value,
            },
        )?;
        let mut updated = entry.clone();
        if let Some(object) = updated.as_object_mut() {
            object.insert("kind".to_string(), json!("login"));
            object.insert("label".to_string(), json!(label));
            object.insert("origin".to_string(), json!(origin));
            object.insert("usernameHint".to_string(), json!(username_hint(&username)));
            object.insert("ciphertext".to_string(), json!(ciphertext));
            object.insert("updatedAt".to_string(), json!(iso_now()));
            object.remove("username");
            object.remove("passwordEnc");
            object.remove("authenticatorEnc");
        }
        store
            .put(ENTRIES, key, &updated)
            .map_err(|error| VaultFailure::new(500, error))?;
        record_activity(
            store,
            owner,
            "sign_in",
            &origin,
            key,
            "login",
            "Updated saved login in Vault",
        );
        return Ok(login_metadata(key, &updated, Some(&username)));
    }
    let id = uuid();
    let ciphertext = seal_login(
        ENTRIES,
        &id,
        &LoginSecret {
            username: username.clone(),
            password,
            authenticator,
        },
    )?;
    let entry = json!({
        "id": id,
        "ownerId": owner,
        "kind": "login",
        "label": label,
        "origin": origin,
        "usernameHint": username_hint(&username),
        "ciphertext": ciphertext,
        "updatedAt": iso_now(),
    });
    store
        .put(ENTRIES, &id, &entry)
        .map_err(|error| VaultFailure::new(500, error))?;
    record_activity(
        store,
        owner,
        "sign_in",
        &origin,
        &id,
        "login",
        "Saved login in Vault",
    );
    Ok(login_metadata(&id, &entry, Some(&username)))
}

fn create_entry(ctx: &Ctx) -> Reply {
    if ctx.body_bytes.len() > VAULT_BODY {
        return too_large();
    }
    let result = (|| {
        let kind = body_kind(&ctx.body)?;
        if kind.as_deref() == Some("card") {
            return save_card(ctx);
        }
        let origin = ctx
            .body
            .get("origin")
            .and_then(Value::as_str)
            .ok_or_else(schema_error)?;
        require_full_host(origin)?;
        save_login(ctx.store, ctx.owner, &ctx.body)
    })();
    if result.is_ok() {
        notify_vault(ctx);
    }
    reply(result)
}

fn save_card(ctx: &Ctx) -> Result<Value, VaultFailure> {
    let map = ctx.body.as_object().ok_or_else(schema_error)?;
    strict_keys(
        map,
        &[
            "kind",
            "label",
            "cardholder",
            "expiryMonth",
            "expiryYear",
            "cardNumber",
        ],
    )?;
    if map.get("kind").and_then(Value::as_str) != Some("card") {
        return Err(schema_error());
    }
    let label = required_trimmed(map, "label", MAX_LABEL)?;
    let cardholder = required_trimmed(map, "cardholder", 200)?;
    let expiry_month = int_field(map, "expiryMonth", 1, 12)?;
    let expiry_year = int_field(map, "expiryYear", 2000, 9999)?;
    let raw_number = required_string(map, "cardNumber", 40)?;
    validate_card_expiry(expiry_month, expiry_year)?;
    let number = normalized_card_number(&raw_number)?;
    let id = uuid();
    let ciphertext = seal_card(
        &id,
        &CardSecret {
            cardholder: cardholder.clone(),
            card_number: number.clone(),
            expiry_month,
            expiry_year,
        },
    )?;
    let entry = json!({
        "id": id,
        "ownerId": ctx.owner,
        "kind": "card",
        "label": label,
        "brand": card_brand(&number),
        "last4": &number[number.len() - 4..],
        "expiryMonth": expiry_month,
        "expiryYear": expiry_year,
        "ciphertext": ciphertext,
        "updatedAt": iso_now(),
    });
    ctx.store
        .put(ENTRIES, &id, &entry)
        .map_err(|error| VaultFailure::new(500, error))?;
    record_activity(
        ctx.store,
        ctx.owner,
        "card",
        "nod:vault",
        &id,
        "card",
        "Saved payment card in Vault",
    );
    Ok(card_metadata(&id, &entry))
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        let hyphen = matches!(index, 8 | 13 | 18 | 23);
        if hyphen {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn owned_entry(store: &Store, owner: &str, id: &str) -> Result<(String, Value), VaultFailure> {
    let entry = store.get(ENTRIES, id).filter(|doc| owned_by(doc, owner));
    entry
        .map(|doc| (id.to_string(), doc))
        .ok_or_else(|| VaultFailure::new(404, "This saved login could not be found."))
}

fn get_entry(ctx: &Ctx, id: &str) -> Result<Value, VaultFailure> {
    if !is_uuid(id) {
        return Err(schema_error());
    }
    let (key, entry) = owned_entry(ctx.store, ctx.owner, id)?;
    if is_login(&entry) {
        Ok(match open_login(ENTRIES, &key, &entry) {
            Ok(secret) => {
                let mut view = login_metadata(&key, &entry, Some(&secret.username));
                if let Some(object) = view.as_object_mut() {
                    object.insert("username".to_string(), json!(secret.username));
                }
                view
            }
            Err(_) => {
                let mut view = login_metadata(&key, &entry, None);
                if let Some(object) = view.as_object_mut() {
                    object.insert("username".to_string(), json!(""));
                    object.insert("unreadable".to_string(), json!(true));
                }
                view
            }
        })
    } else {
        Ok(card_metadata(&key, &entry))
    }
}

fn entry_details(ctx: &Ctx, id: &str) -> Result<Value, VaultFailure> {
    if !ctx.body.is_null() {
        let map = ctx.body.as_object().ok_or_else(schema_error)?;
        if !map.is_empty() {
            return Err(schema_error());
        }
    }
    if !is_uuid(id) {
        return Err(schema_error());
    }
    let (key, entry) = owned_entry(ctx.store, ctx.owner, id)?;
    if !is_login(&entry) {
        let secret = open_card(&key, &entry)?;
        let mut view = card_metadata(&key, &entry);
        if let Some(object) = view.as_object_mut() {
            object.insert("cardholder".to_string(), json!(secret.cardholder));
        }
        return Ok(view);
    }
    let secret = open_login(ENTRIES, &key, &entry)?;
    let mut view = login_metadata(&key, &entry, Some(&secret.username));
    if let Some(object) = view.as_object_mut() {
        object.insert("username".to_string(), json!(secret.username));
        object.insert(
            "hasPassword".to_string(),
            json!(!secret.password.is_empty()),
        );
        object.insert(
            "hasAuthenticator".to_string(),
            json!(secret.authenticator.is_some()),
        );
    }
    Ok(view)
}

fn reveal_password(ctx: &Ctx, id: &str) -> Result<Value, VaultFailure> {
    if !ctx.body.is_null() {
        let map = ctx.body.as_object().ok_or_else(schema_error)?;
        if !map.is_empty() {
            return Err(schema_error());
        }
    }
    if !is_uuid(id) {
        return Err(schema_error());
    }
    let (key, entry) = owned_entry(ctx.store, ctx.owner, id)?;
    if !is_login(&entry) {
        return Err(VaultFailure::new(
            404,
            "This saved login could not be found.",
        ));
    }
    let secret = open_login(ENTRIES, &key, &entry)?;
    record_activity(
        ctx.store,
        ctx.owner,
        "reveal",
        &text_of(&entry, "origin"),
        &key,
        "login",
        "Viewed saved password",
    );
    Ok(json!({ "password": secret.password }))
}

fn reveal_card_number(ctx: &Ctx, id: &str) -> Result<Value, VaultFailure> {
    if !ctx.body.is_null() {
        let map = ctx.body.as_object().ok_or_else(schema_error)?;
        if !map.is_empty() {
            return Err(schema_error());
        }
    }
    if !is_uuid(id) {
        return Err(schema_error());
    }
    let (key, entry) = owned_entry(ctx.store, ctx.owner, id)?;
    if is_login(&entry) {
        return Err(VaultFailure::new(
            404,
            "This saved card could not be found.",
        ));
    }
    let secret = open_card(&key, &entry)?;
    record_activity(
        ctx.store,
        ctx.owner,
        "reveal",
        "nod:vault",
        &key,
        "card",
        "Viewed saved card number",
    );
    Ok(json!({ "cardNumber": secret.card_number }))
}

fn update_entry(ctx: &Ctx, id: &str) -> Reply {
    if ctx.body_bytes.len() > VAULT_BODY {
        return too_large();
    }
    let result = (|| {
        let kind = body_kind(&ctx.body)?;
        if kind.as_deref() == Some("card") {
            return update_card(ctx, id);
        }
        update_login(ctx, id)
    })();
    if result.is_ok() {
        notify_vault(ctx);
    }
    reply(result)
}

fn update_login(ctx: &Ctx, id: &str) -> Result<Value, VaultFailure> {
    if !is_uuid(id) {
        return Err(schema_error());
    }
    let map = ctx.body.as_object().ok_or_else(schema_error)?;
    strict_keys(
        map,
        &["kind", "label", "username", "password", "authenticatorKey"],
    )?;
    if let Some(kind) = map.get("kind")
        && kind.as_str() != Some("login")
    {
        return Err(schema_error());
    }
    let label = required_trimmed(map, "label", MAX_LABEL)?;
    let username = required_string(map, "username", MAX_USERNAME)?;
    let password = optional_string(map, "password", MAX_PASSWORD)?;
    let authenticator_provided = map.contains_key("authenticatorKey");
    let authenticator =
        saved_authenticator(optional_string(map, "authenticatorKey", MAX_AUTHENTICATOR)?)?;
    let (key, entry) = owned_entry(ctx.store, ctx.owner, id)?;
    if !is_login(&entry) {
        return Err(VaultFailure::new(
            404,
            "This saved login could not be found.",
        ));
    }
    let secret = open_login(ENTRIES, &key, &entry)?;
    if username.trim().is_empty()
        && password.as_deref().unwrap_or_default().is_empty()
        && secret.password.is_empty()
    {
        return Err(VaultFailure::new(
            400,
            "Add a username, email or password for this login.",
        ));
    }
    let key_value = if authenticator_provided {
        authenticator
    } else {
        secret.authenticator.clone()
    };
    let password_value = match password.as_deref() {
        Some(value) if !value.is_empty() => value.to_string(),
        _ => secret.password.clone(),
    };
    let changed = label != text_of(&entry, "label")
        || username != secret.username
        || password
            .as_deref()
            .is_some_and(|value| !value.is_empty() && value != secret.password)
        || key_value != secret.authenticator;
    let ciphertext = seal_login(
        ENTRIES,
        &key,
        &LoginSecret {
            username: username.clone(),
            password: password_value,
            authenticator: key_value,
        },
    )?;
    let mut updated = entry.clone();
    if let Some(object) = updated.as_object_mut() {
        object.insert("kind".to_string(), json!("login"));
        object.insert("label".to_string(), json!(label));
        object.insert("usernameHint".to_string(), json!(username_hint(&username)));
        object.insert("ciphertext".to_string(), json!(ciphertext));
        object.insert("updatedAt".to_string(), json!(iso_now()));
        object.remove("username");
        object.remove("passwordEnc");
        object.remove("authenticatorEnc");
    }
    ctx.store
        .put(ENTRIES, &key, &updated)
        .map_err(|error| VaultFailure::new(500, error))?;
    if changed {
        record_activity(
            ctx.store,
            ctx.owner,
            "sign_in",
            &text_of(&updated, "origin"),
            &key,
            "login",
            "Updated saved login in Vault",
        );
    }
    Ok(login_metadata(&key, &updated, Some(&username)))
}

fn update_card(ctx: &Ctx, id: &str) -> Result<Value, VaultFailure> {
    if !is_uuid(id) {
        return Err(schema_error());
    }
    let map = ctx.body.as_object().ok_or_else(schema_error)?;
    strict_keys(
        map,
        &[
            "kind",
            "label",
            "cardholder",
            "expiryMonth",
            "expiryYear",
            "cardNumber",
        ],
    )?;
    if map.get("kind").and_then(Value::as_str) != Some("card") {
        return Err(schema_error());
    }
    let label = required_trimmed(map, "label", MAX_LABEL)?;
    let cardholder = required_trimmed(map, "cardholder", 200)?;
    let expiry_month = int_field(map, "expiryMonth", 1, 12)?;
    let expiry_year = int_field(map, "expiryYear", 2000, 9999)?;
    let replacement = match optional_string(map, "cardNumber", 40)? {
        Some(value) => Some(normalized_card_number(&value)?),
        None => None,
    };
    validate_card_expiry(expiry_month, expiry_year)?;
    let (key, entry) = owned_entry(ctx.store, ctx.owner, id)?;
    if is_login(&entry) {
        return Err(VaultFailure::new(
            404,
            "This saved card could not be found.",
        ));
    }
    let secret = open_card(&key, &entry)?;
    let number = replacement.unwrap_or_else(|| secret.card_number.clone());
    let changed = label != text_of(&entry, "label")
        || cardholder != secret.cardholder
        || number != secret.card_number
        || expiry_month != secret.expiry_month
        || expiry_year != secret.expiry_year;
    let ciphertext = seal_card(
        &key,
        &CardSecret {
            cardholder: cardholder.clone(),
            card_number: number.clone(),
            expiry_month,
            expiry_year,
        },
    )?;
    let mut updated = entry.clone();
    if let Some(object) = updated.as_object_mut() {
        object.insert("kind".to_string(), json!("card"));
        object.insert("label".to_string(), json!(label));
        object.insert("brand".to_string(), json!(card_brand(&number)));
        object.insert("last4".to_string(), json!(&number[number.len() - 4..]));
        object.insert("expiryMonth".to_string(), json!(expiry_month));
        object.insert("expiryYear".to_string(), json!(expiry_year));
        object.insert("ciphertext".to_string(), json!(ciphertext));
        object.insert("updatedAt".to_string(), json!(iso_now()));
        object.remove("cardholder");
        object.remove("cardNumberEnc");
    }
    ctx.store
        .put(ENTRIES, &key, &updated)
        .map_err(|error| VaultFailure::new(500, error))?;
    if changed {
        record_activity(
            ctx.store,
            ctx.owner,
            "card",
            "nod:vault",
            &key,
            "card",
            "Updated saved card in Vault",
        );
    }
    Ok(card_metadata(&key, &updated))
}

fn delete_entry(ctx: &Ctx, id: &str) -> Result<Value, VaultFailure> {
    if !is_uuid(id) {
        return Err(schema_error());
    }
    if let Some(entry) = ctx
        .store
        .get(ENTRIES, id)
        .filter(|doc| owned_by(doc, ctx.owner))
    {
        let kind = if is_login(&entry) { "login" } else { "card" };
        let origin = if kind == "card" {
            "nod:vault".to_string()
        } else {
            text_of(&entry, "origin")
        };
        ctx.store.delete(ENTRIES, id);
        record_activity(
            ctx.store,
            ctx.owner,
            kind,
            &origin,
            id,
            kind,
            "Removed saved item from Vault",
        );
    }
    notify_vault(ctx);
    Ok(json!({ "ok": true }))
}

fn entry_icon(ctx: &Ctx, id: &str) -> Reply {
    let entry = if is_uuid(id) {
        ctx.store.get(ENTRIES, id)
    } else {
        None
    };
    let Some(entry) = entry
        .filter(|doc| owned_by(doc, ctx.owner))
        .filter(is_login)
    else {
        return Reply::error(404, "The website icon is unavailable.");
    };
    let label = text_of(&entry, "label");
    let character = label
        .chars()
        .find(|character| character.is_alphanumeric())
        .map(|character| character.to_ascii_uppercase())
        .unwrap_or('N');
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 32 32\"><rect width=\"32\" height=\"32\" rx=\"8\" fill=\"#27272a\"/><text x=\"16\" y=\"21\" text-anchor=\"middle\" font-family=\"system-ui,sans-serif\" font-size=\"15\" font-weight=\"600\" fill=\"#fafafa\">{character}</text></svg>"
    );
    Reply::bytes(200, svg.into_bytes(), "image/svg+xml".to_string())
        .with_header("X-Content-Type-Options", "nosniff")
        .with_header("Content-Security-Policy", "default-src 'none'; sandbox")
        .with_header("Cross-Origin-Resource-Policy", "same-origin")
}

fn import_logins(ctx: &Ctx) -> Reply {
    if ctx.body_bytes.len() > IMPORT_BODY {
        return too_large();
    }
    let result = (|| {
        let map = ctx.body.as_object().ok_or_else(schema_error)?;
        strict_keys(map, &["logins"])?;
        let logins = map
            .get("logins")
            .and_then(Value::as_array)
            .ok_or_else(schema_error)?;
        if logins.is_empty() {
            return Err(schema_error());
        }
        if logins.len() > MAX_IMPORT {
            return Err(VaultFailure::new(
                413,
                "This is too large. Import fewer logins at a time.",
            ));
        }
        let mut known: HashMap<String, (String, LoginSecret)> = HashMap::new();
        for (key, entry) in login_pairs(ctx.store, ctx.owner) {
            if let Ok(secret) = open_login(ENTRIES, &key, &entry) {
                known.insert(
                    format!("{}\u{0}{}", text_of(&entry, "origin"), secret.username),
                    (key, secret),
                );
            }
        }
        let mut imported = 0_u64;
        let mut existing = 0_u64;
        let mut skipped = 0_u64;
        let mut authenticator_keys = 0_u64;
        for item in logins {
            let Some(item) = item.as_object() else {
                skipped += 1;
                continue;
            };
            if strict_keys(
                item,
                &[
                    "label",
                    "origin",
                    "username",
                    "password",
                    "authenticatorKey",
                ],
            )
            .is_err()
            {
                skipped += 1;
                continue;
            }
            let label = match required_string(item, "label", 4096) {
                Ok(value) => value,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let origin_raw = match required_string(item, "origin", MAX_ORIGIN) {
                Ok(value) => value,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let username = match required_string(item, "username", MAX_USERNAME) {
                Ok(value) => value,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let password = match required_string(item, "password", MAX_PASSWORD) {
                Ok(value) if !value.is_empty() => value,
                _ => {
                    skipped += 1;
                    continue;
                }
            };
            let authenticator_raw =
                match optional_string(item, "authenticatorKey", MAX_AUTHENTICATOR) {
                    Ok(value) => value,
                    Err(_) => {
                        skipped += 1;
                        continue;
                    }
                };
            let authenticator = match saved_authenticator(authenticator_raw) {
                Ok(value) => value,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let origin = match credential_origin(&origin_raw) {
                Ok(origin) => origin,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            if require_full_host(&origin).is_err() {
                skipped += 1;
                continue;
            }
            let account = format!("{origin}\u{0}{username}");
            if let Some((key, secret)) = known.get_mut(&account) {
                existing += 1;
                if let Some(authenticator) = authenticator.clone()
                    && secret.authenticator.is_none()
                {
                    secret.authenticator = Some(authenticator);
                    if let Ok(ciphertext) = seal_login(ENTRIES, key, secret) {
                        let key = key.clone();
                        let mut doc = ctx.store.get(ENTRIES, &key).unwrap_or_else(|| json!({}));
                        if let Some(object) = doc.as_object_mut() {
                            object.insert("ciphertext".to_string(), json!(ciphertext));
                            object.insert("updatedAt".to_string(), json!(iso_now()));
                        }
                        let _ = ctx.store.put(ENTRIES, &key, &doc);
                        authenticator_keys += 1;
                    }
                }
                continue;
            }
            let id = uuid();
            let secret = LoginSecret {
                username: username.clone(),
                password,
                authenticator: authenticator.clone(),
            };
            let Ok(ciphertext) = seal_login(ENTRIES, &id, &secret) else {
                skipped += 1;
                continue;
            };
            let label = {
                let trimmed = label.trim();
                if trimmed.is_empty() {
                    host_label(&origin)
                } else {
                    trimmed.chars().take(MAX_LABEL).collect::<String>()
                }
            };
            let entry = json!({
                "id": id,
                "ownerId": ctx.owner,
                "kind": "login",
                "label": label,
                "origin": origin,
                "usernameHint": username_hint(&username),
                "ciphertext": ciphertext,
                "updatedAt": iso_now(),
            });
            if ctx.store.put(ENTRIES, &id, &entry).is_err() {
                skipped += 1;
                continue;
            }
            known.insert(account, (id, secret));
            imported += 1;
            if authenticator.is_some() {
                authenticator_keys += 1;
            }
        }
        if imported > 0 {
            record_activity(
                ctx.store,
                ctx.owner,
                "sign_in",
                "vault-import",
                "import",
                "login",
                &format!("Imported {imported} logins"),
            );
            notify_vault(ctx);
        }
        Ok(json!({
            "imported": imported,
            "existing": existing,
            "skipped": skipped,
            "authenticatorKeys": authenticator_keys,
        }))
    })();
    reply(result)
}

fn host_label(origin: &str) -> String {
    let parsed = parse_url(origin);
    parsed
        .map(|parsed| parsed.host.trim_start_matches("www.").to_string())
        .unwrap_or_default()
}

fn request_pairs(store: &Store, owner: &str) -> Vec<RequestRow> {
    owned_pairs(store, REQUESTS, owner)
        .into_iter()
        .map(|(key, doc)| RequestRow::parse(key, doc))
        .collect()
}

fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn find_request(store: &Store, owner: &str, token: &str) -> Result<RequestRow, VaultFailure> {
    if !valid_token(token) {
        return Err(VaultFailure::new(404, "Credential request not found."));
    }
    let hash = sha256_hex(token.as_bytes());
    request_pairs(store, owner)
        .into_iter()
        .find(|row| row.token_hash == hash || (!row.token.is_empty() && row.token == token))
        .ok_or_else(|| VaultFailure::new(404, "Credential request not found."))
}

fn use_status(store: &Store, owner: &str, request: &RequestRow) -> Option<String> {
    if request.status != "consumed" {
        return None;
    }
    store
        .get(USES, &request.id())
        .filter(|doc| owned_by(doc, owner))
        .map(|doc| text_any(&doc, "status", "status"))
        .filter(|status| !status.is_empty())
}

fn request_key_place() -> String {
    place(
        super::vault_key::REQUEST_KEY,
        "",
        super::vault_key::REQUEST_KEY_FIELD,
    )
}

fn request_key(store: &Store) -> Option<Vec<u8>> {
    let existing = store.setting(REQUEST_KEY);
    let value = match existing {
        Some(Value::String(value)) if !value.is_empty() => {
            decrypt_secret(&request_key_place(), &value).ok()?
        }
        Some(_) => return None,
        None => {
            let key = try_random_base64url(32).ok()?;
            let encrypted = encrypt_secret(&request_key_place(), &key).ok()?;
            store.set_setting(REQUEST_KEY, &json!(encrypted));
            key
        }
    };
    Some(value.into_bytes())
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut normalized = [0_u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        normalized[..32].copy_from_slice(&digest);
    } else {
        normalized[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + message.len());
    for byte in &normalized {
        inner.push(byte ^ 0x36);
    }
    inner.extend_from_slice(message);
    let inner_digest = Sha256::digest(&inner);
    let mut outer = Vec::with_capacity(64 + 32);
    for byte in &normalized {
        outer.push(byte ^ 0x5c);
    }
    outer.extend_from_slice(&inner_digest);
    Sha256::digest(&outer).into()
}

fn request_token(id: &str, owner: &str, key: &[u8]) -> String {
    let canonical = json!(["nod-sign-in", owner, id]).to_string();
    base64url_encode(&hmac_sha256(key, canonical.as_bytes()))
}

fn turn_superseded(store: &Store, owner: &str, turn: &Value) -> bool {
    let current_id = text_of(turn, "id");
    let session = {
        let session = text_any(turn, "sessionId", "session_id");
        if session.is_empty() {
            text_any(turn, "threadId", "thread_id")
        } else {
            session
        }
    };
    let Some(started) = parse_iso(&text_any(turn, "startedAt", "started_at")) else {
        return false;
    };
    owned_pairs(store, "turns", owner)
        .into_iter()
        .take(5_000)
        .filter(|(key, other)| *key != current_id && text_of(other, "id") != current_id)
        .any(|(_, other)| {
            let other_session = {
                let value = text_any(&other, "sessionId", "session_id");
                if value.is_empty() {
                    text_any(&other, "threadId", "thread_id")
                } else {
                    value
                }
            };
            other_session == session
                && parse_iso(&text_any(&other, "startedAt", "started_at"))
                    .is_some_and(|other_started| other_started >= started)
        })
}

fn turn_waiting(store: &Store, owner: &str, turn_id: &str, thread_id: &str) -> bool {
    let Some(turn) = store
        .get("turns", turn_id)
        .filter(|doc| owned_by(doc, owner))
    else {
        return false;
    };
    if text_any(&turn, "threadId", "thread_id") != thread_id
        || text_of(&turn, "status") != "waiting"
        || text_any(&turn, "waitingReason", "waiting_reason") != "credentials"
    {
        return false;
    }
    let Some(thread) = store
        .get("threads", thread_id)
        .filter(|doc| owned_by(doc, owner))
    else {
        return false;
    };
    if thread
        .get("archivedAt")
        .is_some_and(|value| !value.is_null())
    {
        return false;
    }
    !turn_superseded(store, owner, &turn)
}

fn method_fresh(row: &RequestRow) -> bool {
    row.kind != "method" || row.created_at > Utc::now() - Duration::minutes(METHOD_MINUTES)
}

fn current_step(store: &Store, owner: &str, row: &RequestRow) -> bool {
    row.status == "pending"
        && method_fresh(row)
        && turn_waiting(store, owner, &row.turn_id, &row.thread_id)
}

fn status_of(store: &Store, owner: &str, row: &RequestRow) -> String {
    let operation = if row.status == "consumed" {
        use_status(store, owner, row)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| row.operation_status.clone())
    } else {
        String::new()
    };
    if operation == "submitted" {
        return "filled".to_string();
    }
    if operation == "uncertain" {
        return "uncertain".to_string();
    }
    if operation == "running" {
        return "entering".to_string();
    }
    if current_step(store, owner, row) {
        "pending".to_string()
    } else {
        "expired".to_string()
    }
}

fn not_entered(store: &Store, owner: &str, row: &RequestRow) -> bool {
    if row.status != "consumed" {
        return false;
    }
    use_status(store, owner, row)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| row.operation_status.clone())
        == "not_entered"
}

fn forget_expired_holds(store: &Store, owner: &str) {
    let current = now();
    for (key, selection) in owned_pairs(store, SELECTIONS, owner) {
        if text_any(&selection, "loginLabel", "login_label").is_empty() {
            continue;
        }
        let expired = parse_iso(&text_any(&selection, "expiresAt", "expires_at"))
            .is_none_or(|expires| expires <= current);
        if expired {
            patch_logged(
                store,
                SELECTIONS,
                &key,
                &json!({ "ciphertext": "", "blocked": true, "loginLabel": "" }),
            );
        }
    }
}

fn selection_for(
    store: &Store,
    owner: &str,
    root_turn_id: &str,
    origin: &str,
) -> Option<(String, Value)> {
    owned_pairs(store, SELECTIONS, owner)
        .into_iter()
        .take(1_000)
        .find(|(_, selection)| {
            text_any(selection, "rootTurnId", "root_turn_id") == root_turn_id
                && text_of(selection, "origin") == origin
        })
}

fn selection_username(selection: &Value) -> Option<String> {
    let expires = parse_iso(&text_any(selection, "expiresAt", "expires_at"))?;
    if expires <= Utc::now() {
        return None;
    }
    open_login(SELECTIONS, &text_of(selection, "id"), selection)
        .ok()
        .map(|secret| secret.username)
}

fn inspection_fields(inspection: &Value) -> Vec<Value> {
    inspection
        .get("fields")
        .and_then(Value::as_array)
        .map(|fields| {
            fields
                .iter()
                .take(MAX_FIELDS)
                .filter_map(|field| {
                    let map = field.as_object()?;
                    let kind = map.get("kind").and_then(Value::as_str)?;
                    if !matches!(kind, "identifier" | "password" | "otp") {
                        return None;
                    }
                    let selector = map.get("selector").and_then(Value::as_str)?;
                    if selector.is_empty() || selector.chars().count() > MAX_SELECTOR {
                        return None;
                    }
                    let label = map.get("label").and_then(Value::as_str).unwrap_or_default();
                    Some(json!({
                        "kind": kind,
                        "selector": selector,
                        "label": label.chars().take(200).collect::<String>(),
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn inspection_methods(inspection: &Value) -> Vec<Value> {
    inspection
        .get("methods")
        .and_then(Value::as_array)
        .map(|methods| {
            methods
                .iter()
                .take(MAX_METHODS)
                .filter_map(|method| {
                    let map = method.as_object()?;
                    let id = map.get("id").and_then(Value::as_str)?;
                    let label = map.get("label").and_then(Value::as_str)?;
                    if id.is_empty() || id.chars().count() > 200 {
                        return None;
                    }
                    let label = label.trim();
                    if label.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "id": id,
                        "label": label.chars().take(MAX_LABEL).collect::<String>(),
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn saved_entries(store: &Store, owner: &str, row: &RequestRow) -> Vec<Value> {
    let Ok(origins) = credential_origins(&row.origin) else {
        return Vec::new();
    };
    let selected = selection_for(store, owner, &row.root_turn_id, &row.origin)
        .map(|(_, selection)| selection)
        .filter(|selection| text_any(selection, "kind", "kind") == "identifier");
    let username = selected.as_ref().and_then(selection_username);
    if row.kind == "password" && selected.is_some() && username.is_none() {
        return Vec::new();
    }
    let mut entries = login_pairs(store, owner);
    entries.retain(|(_, entry)| {
        let origin = text_of(entry, "origin");
        origins.iter().any(|candidate| candidate == &origin)
    });
    entries.sort_by(|left, right| {
        updated_at(&right.1)
            .cmp(&updated_at(&left.1))
            .then_with(|| right.0.cmp(&left.0))
    });
    entries.truncate(MAX_SAVED);
    let mut out = Vec::new();
    for (key, entry) in entries {
        let Ok(secret) = open_login(ENTRIES, &key, &entry) else {
            continue;
        };
        if row.kind == "password"
            && (secret.password.is_empty()
                || username
                    .as_deref()
                    .is_some_and(|expected| expected != secret.username))
        {
            continue;
        }
        let mut view = login_metadata(&key, &entry, Some(&secret.username));
        if let Some(object) = view.as_object_mut() {
            object.insert("username".to_string(), json!(secret.username));
        }
        out.push(view);
    }
    out
}

fn describe(ctx: &Ctx, token: &str) -> Result<Value, VaultFailure> {
    forget_expired_holds(ctx.store, ctx.owner);
    let row = find_request(ctx.store, ctx.owner, token)?;
    let status = status_of(ctx.store, ctx.owner, &row);
    let saved = if status == "pending" && (row.kind == "identifier" || row.kind == "password") {
        Some(saved_entries(ctx.store, ctx.owner, &row))
    } else {
        None
    };
    let username = if status == "pending" && row.kind == "password" && saved.is_some() {
        let selected = selection_for(ctx.store, ctx.owner, &row.root_turn_id, &row.origin)
            .map(|(_, selection)| selection)
            .filter(|selection| text_any(selection, "kind", "kind") == "identifier");
        selected.as_ref().and_then(selection_username)
    } else {
        None
    };
    let mut view = json!({
        "id": token,
        "turnId": row.turn_id,
        "origin": row.origin,
        "label": row.label,
        "kind": row.kind,
        "fields": inspection_fields(&row.inspection),
        "status": status,
    });
    if let Some(object) = view.as_object_mut() {
        if row.kind == "method" {
            object.insert(
                "methods".to_string(),
                Value::Array(inspection_methods(&row.inspection)),
            );
        }
        if not_entered(ctx.store, ctx.owner, &row) {
            object.insert("notEntered".to_string(), json!(true));
        }
        if let Some(saved) = saved {
            object.insert("savedEntries".to_string(), Value::Array(saved));
        }
        if let Some(username) = username {
            object.insert("username".to_string(), json!(username));
        }
    }
    Ok(view)
}

fn request_status(ctx: &Ctx, token: &str) -> Result<Value, VaultFailure> {
    let row = find_request(ctx.store, ctx.owner, token)?;
    let mut view = json!({ "status": status_of(ctx.store, ctx.owner, &row) });
    if not_entered(ctx.store, ctx.owner, &row)
        && let Some(object) = view.as_object_mut()
    {
        object.insert("notEntered".to_string(), json!(true));
    }
    Ok(view)
}

fn flow(ctx: &Ctx, token: &str) -> Result<Value, VaultFailure> {
    let source = find_request(ctx.store, ctx.owner, token)?;
    let operation = use_status(ctx.store, ctx.owner, &source)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| source.operation_status.clone());
    let completed = (source.status == "consumed" && operation == "submitted")
        || source.status == "retried"
        || source.status == "superseded";
    let expires = source
        .flow_expires_at
        .is_some_and(|value| value > Utc::now());
    if !completed || !expires || source.flow_id.is_empty() {
        return Ok(json!({}));
    }
    let browser = source.browser();
    let mut candidates: Vec<RequestRow> = request_pairs(ctx.store, ctx.owner)
        .into_iter()
        .filter(|row| {
            row.key != source.key
                && row.status == "pending"
                && row.flow_id == source.flow_id
                && row.root_turn_id == source.root_turn_id
                && row.thread_id == source.thread_id
                && row.browser() == browser
                && row.flow_expires_at.is_some_and(|value| value > Utc::now())
                && current_step(ctx.store, ctx.owner, row)
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.id().cmp(&left.id()))
    });
    let Some(next) = candidates.into_iter().next() else {
        return Ok(json!({}));
    };
    let Some(key) = request_key(ctx.store) else {
        return Ok(json!({}));
    };
    let next_token = request_token(&next.id(), ctx.owner, &key);
    if sha256_hex(next_token.as_bytes()) == next.token_hash && next_token != token {
        Ok(json!({ "nextId": next_token }))
    } else {
        Ok(json!({}))
    }
}

fn ensure_unused(store: &Store, owner: &str, row: &RequestRow) -> Result<(), VaultFailure> {
    if store
        .get(USES, &row.id())
        .filter(|doc| owned_by(doc, owner))
        .is_some()
    {
        return Err(VaultFailure::new(
            409,
            "This private operation was already used. Check its result before entering fresh credentials.",
        ));
    }
    Ok(())
}

fn claim_use(
    store: &Store,
    owner: &str,
    row: &RequestRow,
    kind: &str,
    item_id: Option<&str>,
) -> Result<(), VaultFailure> {
    ensure_unused(store, owner, row)?;
    let use_doc = json!({
        "id": row.id(),
        "ownerId": owner,
        "rootTurnId": row.root_turn_id,
        "turnId": row.turn_id,
        "origin": row.origin,
        "kind": kind,
        "itemId": item_id,
        "status": "submitted",
        "createdAt": iso_now(),
    });
    store
        .put(USES, &row.id(), &use_doc)
        .map_err(|error| VaultFailure::new(500, error))?;
    store
        .patch(REQUESTS, &row.key, &json!({ "status": "consumed" }))
        .map_err(|error| VaultFailure::new(500, error))?;
    Ok(())
}

fn patch_logged(store: &Store, collection: &str, key: &str, patch: &Value) {
    if let Err(error) = store.patch(collection, key, patch) {
        eprintln!("Vault could not update a {collection} record: {error}");
    }
}

fn mark_failed(store: &Store, row: &RequestRow) {
    if row.status == "pending" {
        patch_logged(store, REQUESTS, &row.key, &json!({ "failedAt": iso_now() }));
    }
}

#[allow(clippy::too_many_arguments)]
fn remember_selection(
    store: &Store,
    owner: &str,
    row: &RequestRow,
    entry_id: Option<&str>,
    username: &str,
    password: &str,
    login_label: &str,
    kind: &str,
    blocked: bool,
) -> Result<(), VaultFailure> {
    let existing = selection_for(store, owner, &row.root_turn_id, &row.origin);
    let id = existing.map(|(key, _)| key).unwrap_or_else(uuid);
    let ciphertext = seal_login(
        SELECTIONS,
        &id,
        &LoginSecret {
            username: username.to_string(),
            password: password.to_string(),
            authenticator: None,
        },
    )?;
    let doc = json!({
        "id": id,
        "rootTurnId": row.root_turn_id,
        "ownerId": owner,
        "origin": row.origin,
        "entryId": entry_id,
        "ciphertext": ciphertext,
        "blocked": blocked,
        "expiresAt": iso(Utc::now() + Duration::minutes(SELECTION_MINUTES)),
        "loginLabel": login_label,
        "credentialEnteredAt": iso_now(),
        "kind": kind,
    });
    store
        .put(SELECTIONS, &id, &doc)
        .map_err(|error| VaultFailure::new(500, error))
}

fn parse_credential_input(raw: &Value) -> Result<CredentialInput, VaultFailure> {
    let map = raw.as_object().ok_or_else(|| {
        VaultFailure::new(
            409,
            "Choose a visible sign-in field from the current browser page.",
        )
    })?;
    if strict_keys(
        map,
        &[
            "origin",
            "label",
            "kind",
            "usernameSelector",
            "passwordSelector",
            "submitSelector",
            "emailCode",
            "emailRecipient",
        ],
    )
    .is_err()
    {
        return Err(VaultFailure::new(
            409,
            "Choose a visible sign-in field from the current browser page.",
        ));
    }
    let origin = required_string(map, "origin", MAX_ORIGIN)
        .map_err(|_| {
            VaultFailure::new(
                409,
                "Choose a visible sign-in field from the current browser page.",
            )
        })
        .and_then(|value| {
            credential_origin(&value).map_err(|_| {
                VaultFailure::new(
                    409,
                    "Choose a visible sign-in field from the current browser page.",
                )
            })
        })?;
    let label = required_trimmed(map, "label", MAX_LABEL).map_err(|_| {
        VaultFailure::new(
            409,
            "Choose a visible sign-in field from the current browser page.",
        )
    })?;
    if let Some(kind) = map.get("kind")
        && !matches!(kind.as_str(), Some("identifier" | "password" | "otp"))
    {
        return Err(VaultFailure::new(
            409,
            "Choose a visible sign-in field from the current browser page.",
        ));
    }
    let username_selector = match map.get("usernameSelector") {
        None => None,
        Some(Value::String(value))
            if !value.is_empty() && value.chars().count() <= MAX_SELECTOR =>
        {
            Some(value.clone())
        }
        _ => {
            return Err(VaultFailure::new(
                409,
                "Choose a visible sign-in field from the current browser page.",
            ));
        }
    };
    let password_selectors = match map.get("passwordSelector") {
        None => Vec::new(),
        Some(Value::String(value))
            if !value.is_empty() && value.chars().count() <= MAX_SELECTOR =>
        {
            vec![value.clone()]
        }
        Some(Value::Array(values)) if !values.is_empty() && values.len() <= MAX_FIELDS => {
            let mut selectors = Vec::with_capacity(values.len());
            for value in values {
                match value.as_str() {
                    Some(value) if !value.is_empty() && value.chars().count() <= MAX_SELECTOR => {
                        selectors.push(value.to_string());
                    }
                    _ => {
                        return Err(VaultFailure::new(
                            409,
                            "Choose a visible sign-in field from the current browser page.",
                        ));
                    }
                }
            }
            selectors
        }
        _ => {
            return Err(VaultFailure::new(
                409,
                "Choose a visible sign-in field from the current browser page.",
            ));
        }
    };
    let _submit_selector = match map.get("submitSelector") {
        None => None,
        Some(Value::String(value))
            if !value.is_empty() && value.chars().count() <= MAX_SELECTOR =>
        {
            Some(value.clone())
        }
        _ => {
            return Err(VaultFailure::new(
                409,
                "Choose a visible sign-in field from the current browser page.",
            ));
        }
    };
    let _email_code = match map.get("emailCode") {
        None => None,
        Some(Value::Bool(value)) => Some(*value),
        _ => {
            return Err(VaultFailure::new(
                409,
                "Choose a visible sign-in field from the current browser page.",
            ));
        }
    };
    let _email_recipient = match map.get("emailRecipient") {
        None => None,
        Some(Value::String(value)) if (3..=320).contains(&value.trim().chars().count()) => {
            Some(value.trim().to_string())
        }
        _ => {
            return Err(VaultFailure::new(
                409,
                "Choose a visible sign-in field from the current browser page.",
            ));
        }
    };
    let kind = match map.get("kind").and_then(Value::as_str) {
        Some("otp") => "otp",
        _ if !password_selectors.is_empty() => "password",
        _ => "identifier",
    };
    let target = if kind == "identifier" {
        username_selector.clone().unwrap_or_default()
    } else {
        password_selectors.first().cloned().unwrap_or_default()
    };
    if target.is_empty() {
        return Err(VaultFailure::new(
            409,
            "Choose a visible sign-in field from the current browser page.",
        ));
    }
    if kind == "otp" {
        let unique: HashSet<&String> = password_selectors.iter().collect();
        if unique.len() != password_selectors.len() {
            return Err(VaultFailure::new(
                409,
                "Choose each code field once, in code order.",
            ));
        }
    } else if password_selectors.len() > 1 {
        return Err(VaultFailure::new(
            409,
            "Choose each code field once, in code order.",
        ));
    }
    if kind == "password" && username_selector.as_deref() == Some(target.as_str()) {
        return Err(VaultFailure::new(
            409,
            "Choose different fields for the username and password.",
        ));
    }
    Ok(CredentialInput {
        origin,
        label,
        kind: kind.to_string(),
        username_selector,
    })
}

fn parse_selection(entry: &Value) -> Result<LoginSecret, VaultFailure> {
    open_login(SELECTIONS, &text_of(entry, "id"), entry)
}

fn submit_saved(ctx: &Ctx, token: &str) -> Result<Value, VaultFailure> {
    let input = ctx.body.as_object().ok_or_else(schema_error)?;
    strict_keys(input, &["entryId"])?;
    let entry_id = required_string(input, "entryId", 100)?;
    let row = find_request(ctx.store, ctx.owner, token)?;
    if row.status != "pending" || row.kind == "method" || !current_step(ctx.store, ctx.owner, &row)
    {
        mark_failed(ctx.store, &row);
        return Err(VaultFailure::new(
            409,
            "This request is expired, already used, or belongs to an earlier task step.",
        ));
    }
    ensure_unused(ctx.store, ctx.owner, &row)?;
    let parsed = parse_credential_input(&row.selectors)?;
    let origins = credential_origins(&row.origin)?;
    let entry = ctx
        .store
        .get(ENTRIES, &entry_id)
        .filter(|doc| owned_by(doc, ctx.owner))
        .filter(is_login)
        .filter(|doc| {
            origins
                .iter()
                .any(|origin| origin == &text_of(doc, "origin"))
        });
    let Some(entry) = entry else {
        let retry_url = begin_fresh_request(ctx.store, ctx.owner, &row)?;
        let mut body = json!({
            "ok": false,
            "error": "That saved login is no longer available. Enter a new login.",
        });
        if let Some(url) = retry_url
            && let Some(object) = body.as_object_mut()
        {
            object.insert("retryUrl".to_string(), json!(url));
        }
        return Ok(body);
    };
    let secret = open_login(ENTRIES, &entry_id, &entry)?;
    let selection = selection_for(ctx.store, ctx.owner, &row.root_turn_id, &row.origin);
    if parsed.kind == "password"
        && let Some((_, selected)) = selection.as_ref()
        && selection_username(selected).as_deref() != Some(secret.username.as_str())
    {
        return Err(VaultFailure::new(
            409,
            "Choose the saved login that matches the account already entered.",
        ));
    }
    if parsed.kind == "password" && secret.password.is_empty() {
        return Err(VaultFailure::new(
            409,
            "Enter the password in the secure form.",
        ));
    }
    if parsed.kind == "identifier" && secret.username.is_empty() {
        return Err(VaultFailure::new(
            409,
            "This login has no username. Enter it in the form.",
        ));
    }
    claim_use(ctx.store, ctx.owner, &row, &parsed.kind, Some(&entry_id))?;
    if parsed.kind != "otp" {
        remember_selection(
            ctx.store,
            ctx.owner,
            &row,
            Some(&entry_id),
            &secret.username,
            "",
            "",
            &parsed.kind,
            false,
        )?;
    }
    record_activity(
        ctx.store,
        ctx.owner,
        "sign_in",
        &row.origin,
        &entry_id,
        "login",
        "Used saved login in Vault",
    );
    Ok(json!({ "ok": true }))
}

fn begin_fresh_request(
    store: &Store,
    owner: &str,
    row: &RequestRow,
) -> Result<Option<String>, VaultFailure> {
    let Some(key) = request_key(store) else {
        return Ok(None);
    };
    let id = uuid();
    let next_token = request_token(&id, owner, &key);
    let flow_expires = row
        .flow_expires_at
        .filter(|value| *value > Utc::now())
        .unwrap_or_else(|| Utc::now() + Duration::minutes(FLOW_MINUTES));
    let flow_id = if row.flow_id.is_empty() {
        id.clone()
    } else {
        row.flow_id.clone()
    };
    let fresh = json!({
        "id": id,
        "tokenHash": sha256_hex(next_token.as_bytes()),
        "ownerId": owner,
        "threadId": row.thread_id,
        "turnId": row.turn_id,
        "rootTurnId": row.root_turn_id,
        "origin": row.origin,
        "label": row.label,
        "kind": row.kind,
        "status": "pending",
        "selectors": row.selectors,
        "inspection": row.inspection,
        "browserId": row.browser_id,
        "flowId": flow_id,
        "flowExpiresAt": iso(flow_expires),
        "createdAt": iso_now(),
    });
    store
        .put(REQUESTS, &id, &fresh)
        .map_err(|error| VaultFailure::new(500, error))?;
    store
        .patch(REQUESTS, &row.key, &json!({ "status": "superseded" }))
        .map_err(|error| VaultFailure::new(500, error))?;
    if let Some((selection_key, _)) = selection_for(store, owner, &row.root_turn_id, &row.origin) {
        patch_logged(
            store,
            SELECTIONS,
            &selection_key,
            &json!({ "ciphertext": "", "blocked": true, "loginLabel": "" }),
        );
    }
    Ok(Some(format!("/vault/{next_token}")))
}

fn submit_form(ctx: &Ctx, token: &str) -> Result<Value, VaultFailure> {
    let input = ctx.body.as_object().ok_or_else(schema_error)?;
    strict_keys(input, &["username", "password", "code"])?;
    let username_value = optional_string(input, "username", MAX_USERNAME)?.unwrap_or_default();
    let password_value = match input.get("password") {
        None => String::new(),
        Some(Value::String(value))
            if !value.is_empty() && value.chars().count() <= MAX_PASSWORD =>
        {
            value.clone()
        }
        _ => return Err(schema_error()),
    };
    let code_value = match input.get("code") {
        None => None,
        Some(Value::String(value)) if !value.is_empty() && value.chars().count() <= 32 => {
            Some(value.clone())
        }
        _ => return Err(schema_error()),
    };
    let row = find_request(ctx.store, ctx.owner, token)?;
    if row.status != "pending" || row.kind == "method" || !current_step(ctx.store, ctx.owner, &row)
    {
        mark_failed(ctx.store, &row);
        return Err(VaultFailure::new(
            409,
            "This request is expired, already used, or belongs to an earlier task step.",
        ));
    }
    ensure_unused(ctx.store, ctx.owner, &row)?;
    let parsed = parse_credential_input(&row.selectors)?;
    if parsed.origin != row.origin {
        mark_failed(ctx.store, &row);
        return Err(VaultFailure::new(
            409,
            "The login page origin changed. Request a new secure sign-in step.",
        ));
    }
    let selection = selection_for(ctx.store, ctx.owner, &row.root_turn_id, &row.origin);
    let staged = selection
        .as_ref()
        .filter(|(_, doc)| text_any(doc, "kind", "kind") == "identifier")
        .and_then(|(_, doc)| parse_selection(doc).ok());
    if parsed.kind == "password"
        && parsed.username_selector.is_none()
        && !username_value.is_empty()
        && staged
            .as_ref()
            .is_some_and(|secret| secret.username != username_value)
    {
        mark_failed(ctx.store, &row);
        return Err(VaultFailure::new(
            409,
            "This password step belongs to the login you already chose.",
        ));
    }
    let username = if !username_value.is_empty() {
        username_value
    } else {
        staged
            .as_ref()
            .map(|secret| secret.username.clone())
            .unwrap_or_default()
    };
    let mut entry_id: Option<String> = None;
    let mut held_password = String::new();
    match parsed.kind.as_str() {
        "otp" => {
            if code_value.as_deref().unwrap_or_default().is_empty() {
                mark_failed(ctx.store, &row);
                return Err(VaultFailure::new(400, "Enter the verification code."));
            }
        }
        "password" => {
            if username.is_empty() {
                mark_failed(ctx.store, &row);
                return Err(VaultFailure::new(
                    400,
                    "Enter the email, phone number or username.",
                ));
            }
            if password_value.is_empty() {
                mark_failed(ctx.store, &row);
                return Err(VaultFailure::new(400, "Enter the password."));
            }
            let saved = save_login(
                ctx.store,
                ctx.owner,
                &json!({
                    "label": parsed.label,
                    "origin": row.origin,
                    "username": username,
                    "password": password_value,
                }),
            )?;
            entry_id = saved.get("id").and_then(Value::as_str).map(str::to_string);
        }
        _ => {
            if username.is_empty() {
                mark_failed(ctx.store, &row);
                return Err(VaultFailure::new(
                    400,
                    "Enter the email, phone number or username.",
                ));
            }
            let saved = save_login(
                ctx.store,
                ctx.owner,
                &json!({
                    "label": parsed.label,
                    "origin": row.origin,
                    "username": username,
                    "password": "",
                }),
            )?;
            entry_id = saved.get("id").and_then(Value::as_str).map(str::to_string);
            held_password = password_value;
        }
    }
    claim_use(
        ctx.store,
        ctx.owner,
        &row,
        &parsed.kind,
        entry_id.as_deref(),
    )?;
    if parsed.kind != "otp" {
        remember_selection(
            ctx.store,
            ctx.owner,
            &row,
            entry_id.as_deref(),
            &username,
            &held_password,
            if parsed.kind == "identifier" {
                &parsed.label
            } else {
                ""
            },
            &parsed.kind,
            parsed.kind == "password",
        )?;
    }
    record_activity(
        ctx.store,
        ctx.owner,
        if parsed.kind == "otp" {
            "code"
        } else {
            "sign_in"
        },
        &row.origin,
        entry_id.as_deref().unwrap_or(&row.key),
        if parsed.kind == "otp" {
            "session"
        } else {
            "login"
        },
        if parsed.kind == "otp" {
            "Entered a verification code in Vault"
        } else {
            "Entered sign-in details in Vault"
        },
    );
    Ok(json!({ "ok": true }))
}

fn select_method(ctx: &Ctx, token: &str) -> Result<Value, VaultFailure> {
    let input = ctx.body.as_object().ok_or_else(schema_error)?;
    strict_keys(input, &["methodId"])?;
    let method_id = required_string(input, "methodId", 200)?;
    if method_id.is_empty() {
        return Err(schema_error());
    }
    let row = find_request(ctx.store, ctx.owner, token)?;
    let method_known = inspection_methods(&row.inspection)
        .iter()
        .any(|method| method.get("id").and_then(Value::as_str) == Some(method_id.as_str()));
    let document = row
        .inspection
        .get("document")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    if row.kind != "method" || !method_known || document.is_none() {
        return Err(VaultFailure::new(
            409,
            "This sign-in method is unavailable. Request a fresh step.",
        ));
    }
    if !current_step(ctx.store, ctx.owner, &row) {
        return Err(VaultFailure::new(
            409,
            "This sign-in request is expired or already used.",
        ));
    }
    claim_use(ctx.store, ctx.owner, &row, "method", None)?;
    record_activity(
        ctx.store,
        ctx.owner,
        "sign_in",
        &row.origin,
        &row.key,
        "login",
        "Selected a sign-in method in Vault",
    );
    Ok(json!({ "ok": true }))
}

fn retry_request(ctx: &Ctx, token: &str) -> Result<Value, VaultFailure> {
    let row = find_request(ctx.store, ctx.owner, token)?;
    let operation = use_status(ctx.store, ctx.owner, &row);
    let retryable = (row.status == "consumed" && operation.as_deref() == Some("uncertain"))
        || (row.status == "pending"
            && (row.failed_at.is_some()
                || (row.kind == "method"
                    && row.created_at <= Utc::now() - Duration::minutes(METHOD_MINUTES))));
    if !retryable {
        return Err(VaultFailure::new(
            409,
            "This request can no longer be retried. Return to the latest task step.",
        ));
    }
    let expires = iso(Utc::now() + Duration::minutes(FLOW_MINUTES));
    for other in request_pairs(ctx.store, ctx.owner) {
        if other.turn_id != row.turn_id {
            continue;
        }
        let operation = use_status(ctx.store, ctx.owner, &other);
        let should_retry = other.status == "pending"
            || (other.status == "consumed" && operation.as_deref() == Some("uncertain"));
        if should_retry {
            patch_logged(
                ctx.store,
                REQUESTS,
                &other.key,
                &json!({ "status": "retried", "flowExpiresAt": expires }),
            );
        }
    }
    Ok(json!({ "ok": true }))
}

fn managed_unavailable() -> Reply {
    Reply::error(404, "No password manager is available here.")
}

fn managed_logins(ctx: &Ctx) -> Reply {
    if ctx.body_bytes.len() > VAULT_BODY {
        return too_large();
    }
    let parsed: Result<(), VaultFailure> = (|| {
        let input = ctx.body.as_object().ok_or_else(schema_error)?;
        strict_keys(input, &["account"])?;
        let _account = required_trimmed(input, "account", 200)?;
        Ok(())
    })();
    match parsed {
        Ok(()) => managed_unavailable(),
        Err(failure) => Reply::error(failure.status, failure.message),
    }
}

fn managed_use(ctx: &Ctx) -> Reply {
    if ctx.body_bytes.len() > VAULT_BODY {
        return too_large();
    }
    let parsed: Result<(), VaultFailure> = (|| {
        let input = ctx.body.as_object().ok_or_else(schema_error)?;
        strict_keys(input, &["account", "id"])?;
        let _account = required_trimmed(input, "account", 200)?;
        let id = required_string(input, "id", 300)?;
        if id.is_empty() {
            return Err(schema_error());
        }
        Ok(())
    })();
    match parsed {
        Ok(()) => managed_unavailable(),
        Err(failure) => Reply::error(failure.status, failure.message),
    }
}

fn credential_request_route(ctx: &Ctx, rest: &str) -> Option<Reply> {
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    match (ctx.method, parts.as_slice()) {
        ("GET", [token]) => Some(reply(describe(ctx, token))),
        ("GET", [token, "status"]) => Some(reply(request_status(ctx, token))),
        ("GET", [token, "flow"]) => Some(reply(flow(ctx, token))),
        ("POST", [token, "method"]) => Some(reply(select_method(ctx, token))),
        ("POST", [token, "saved"]) => Some(reply(submit_saved(ctx, token))),
        ("POST", [token, "retry"]) => Some(reply(retry_request(ctx, token))),
        ("POST", [_, "password-manager"]) => Some(managed_logins(ctx)),
        ("GET", [_, "password-manager"]) => Some(managed_unavailable()),
        ("POST", [_, "password-manager", "use"]) => Some(managed_use(ctx)),
        ("GET", [_, "password-manager", "use"]) => Some(managed_unavailable()),
        ("POST", [token]) => Some(reply(submit_form(ctx, token))),
        _ => None,
    }
}

fn vault_route(ctx: &Ctx, rest: &str) -> Option<Reply> {
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    match (ctx.method, parts.as_slice()) {
        ("POST", [id, "details"]) | ("GET", [id, "details"]) => Some(reply(entry_details(ctx, id))),
        ("POST", [id, "password"]) | ("GET", [id, "password"]) => {
            Some(reply(reveal_password(ctx, id)))
        }
        ("POST", [id, "card-number"]) | ("GET", [id, "card-number"]) => {
            Some(reply(reveal_card_number(ctx, id)))
        }
        ("GET", [id, "icon"]) => Some(entry_icon(ctx, id)),
        ("DELETE", ["sessions", id]) => Some(delete_session(ctx, id)),
        ("PATCH", [id]) => Some(update_entry(ctx, id)),
        ("DELETE", [id]) => Some(reply(delete_entry(ctx, id))),
        ("GET", [id]) => Some(reply(get_entry(ctx, id))),
        ("POST", [id]) => Some(reply(entry_details(ctx, id))),
        _ => None,
    }
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    route(ctx).map(|reply| reply.with_header("Referrer-Policy", "no-referrer"))
}

fn route(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if path == "/api/credential-requests" && method == "GET" {
        return Some(Reply::ok(json!([])));
    }
    if path == "/api/payment-requests" && method == "GET" {
        return Some(Reply::ok(json!([])));
    }

    if path == "/api/vault" {
        return match method {
            "GET" => Some(reply(list_entries(ctx))),
            "POST" => Some(create_entry(ctx)),
            _ => None,
        };
    }
    if path == "/api/vault/import" && method == "POST" {
        return Some(import_logins(ctx));
    }
    if path == "/api/vault/sessions" && method == "GET" {
        return Some(list_sessions(ctx));
    }
    if path == "/api/vault/activity" && method == "GET" {
        return Some(list_activity(ctx));
    }
    if let Some(rest) = path.strip_prefix("/api/credential-requests/") {
        return credential_request_route(ctx, rest);
    }
    let rest = path.strip_prefix("/api/vault/")?;
    vault_route(ctx, rest)
}

fn list_sessions(ctx: &Ctx) -> Reply {
    let sessions: Vec<Value> = ctx
        .store
        .all("vault_sessions")
        .into_iter()
        .filter(|doc| owned_by(doc, ctx.owner))
        .take(MAX_LIST)
        .collect();
    Reply::ok(Value::Array(sessions))
}

fn delete_session(ctx: &Ctx, id: &str) -> Reply {
    if ctx
        .store
        .get("vault_sessions", id)
        .is_some_and(|doc| owned_by(&doc, ctx.owner))
    {
        ctx.store.delete("vault_sessions", id);
        notify_vault(ctx);
    }
    Reply::ok(json!({ "ok": true }))
}

fn list_activity(ctx: &Ctx) -> Reply {
    let filter_item = ctx.param("item").unwrap_or_default();
    let filter_origin = ctx.param("origin").unwrap_or_default().to_ascii_lowercase();
    let cutoff = (now() - Duration::days(7)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut entries: Vec<Value> = ctx
        .store
        .all("vault_activity")
        .into_iter()
        .filter(|doc| owned_by(doc, ctx.owner))
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(text_of(entry, "at")));
    let mut sign_ins = 0_u64;
    let mut payments = 0_u64;
    let mut held = 0_u64;
    for entry in &entries {
        if text_of(entry, "at") < cutoff {
            continue;
        }
        match text_of(entry, "action").as_str() {
            "sign_in" | "session" | "code" => sign_ins += 1,
            "card" => payments += 1,
            "held" | "asked" => held += 1,
            _ => {}
        }
    }
    let filtered: Vec<Value> = entries
        .into_iter()
        .filter(|entry| filter_item.is_empty() || text_of(entry, "itemId") == filter_item)
        .filter(|entry| {
            filter_origin.is_empty()
                || text_of(entry, "origin")
                    .to_ascii_lowercase()
                    .contains(&filter_origin)
        })
        .take(50)
        .collect();
    Reply::ok(json!({
        "week": {
            "signIns": sign_ins,
            "payments": payments,
            "held": held,
        },
        "entries": filtered,
        "next": Value::Null,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn call(
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
        method: &str,
        path: &str,
        body: Value,
    ) -> Reply {
        let query = HashMap::new();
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
            owner: "owner",
        };
        handle(&ctx).expect("handled")
    }

    fn seed_waiting_turn(store: &Store, thread: &str, turn: &str) {
        store
            .put(
                "threads",
                thread,
                &json!({ "id": thread, "owner": "owner", "archivedAt": Value::Null }),
            )
            .unwrap();
        store
            .put(
                "turns",
                turn,
                &json!({
                    "id": turn,
                    "owner": "owner",
                    "threadId": thread,
                    "sessionId": thread,
                    "status": "waiting",
                    "waitingReason": "credentials",
                    "startedAt": iso_now(),
                    "parentTurnId": Value::Null
                }),
            )
            .unwrap();
    }

    fn seed_login(store: &Store, id: &str, origin: &str, username: &str, password: &str) -> Value {
        let ciphertext = seal_login(
            ENTRIES,
            id,
            &LoginSecret {
                username: username.to_string(),
                password: password.to_string(),
                authenticator: None,
            },
        )
        .unwrap();
        let entry = json!({
            "id": id,
            "ownerId": "owner",
            "kind": "login",
            "label": "Example",
            "origin": origin,
            "usernameHint": username_hint(username),
            "ciphertext": ciphertext,
            "updatedAt": iso_now(),
        });
        store.put(ENTRIES, id, &entry).unwrap();
        entry
    }

    #[allow(clippy::too_many_arguments)]
    fn seed_request(
        store: &Store,
        token: &str,
        id: &str,
        kind: &str,
        status: &str,
        flow_id: &str,
        created_at: DateTime<Utc>,
        inspection: Value,
    ) -> Value {
        let token_hash = sha256_hex(token.as_bytes());
        let selectors = if kind == "method" {
            json!({
                "origin": "https://example.com",
                "label": "Example",
                "kind": "method",
                "methods": [{ "label": "Google", "selector": "#google" }]
            })
        } else {
            json!({
                "origin": "https://example.com",
                "label": "Example",
                "kind": kind,
                "usernameSelector": "#user",
                "passwordSelector": "#password"
            })
        };
        let request = json!({
            "id": id,
            "tokenHash": token_hash,
            "ownerId": "owner",
            "threadId": "thread-cred",
            "turnId": "turn-cred",
            "rootTurnId": "turn-cred",
            "origin": "https://example.com",
            "label": "Example",
            "kind": kind,
            "status": status,
            "selectors": selectors,
            "inspection": inspection,
            "browserId": Value::Null,
            "flowId": flow_id,
            "flowExpiresAt": iso(Utc::now() + Duration::minutes(30)),
            "createdAt": iso(created_at)
        });
        store.put(REQUESTS, id, &request).unwrap();
        request
    }

    #[test]
    fn vault_crud_details_and_list_never_return_stored_secrets() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));

        let created = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/vault",
            json!({
                "label": "GitHub",
                "origin": "github.com",
                "username": "amr@example.com",
                "password": "super-secret-password"
            }),
        );
        assert_eq!(created.status, 200);
        assert_eq!(created.body["origin"], json!("https://github.com"));
        assert_eq!(created.body["identifierLabel"], json!("Email"));
        let login_id = created.body["id"].as_str().unwrap().to_string();

        let card_year = i64::from(Utc::now().year()) + 2;
        let card = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/vault",
            json!({
                "kind": "card",
                "label": "Everyday card",
                "cardholder": "Example Owner",
                "expiryMonth": 1,
                "expiryYear": card_year,
                "cardNumber": "4242 4242 4242 4242"
            }),
        );
        assert_eq!(card.status, 200);
        assert_eq!(card.body["kind"], json!("card"));
        assert_eq!(card.body["brand"], json!("Visa"));
        assert_eq!(card.body["last4"], json!("4242"));
        assert!(card.body.get("cardNumber").is_none());
        let card_id = card.body["id"].as_str().unwrap().to_string();

        let list = call(&store, &live, &runtime, "GET", "/api/vault", Value::Null);
        assert_eq!(list.status, 200);
        assert_eq!(list.body.as_array().unwrap().len(), 2);
        let listed = list.body.to_string();
        assert!(!listed.contains("super-secret-password"));
        assert!(!listed.contains("4242424242424242"));
        assert!(!listed.contains("4242 4242 4242 4242"));

        let login_details = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/vault/{login_id}/details"),
            json!({}),
        );
        assert_eq!(login_details.status, 200);
        assert_eq!(login_details.body["username"], json!("amr@example.com"));
        assert_eq!(login_details.body["hasPassword"], json!(true));
        assert!(login_details.body.get("password").is_none());

        let card_details = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/vault/{card_id}/details"),
            Value::Null,
        );
        assert_eq!(card_details.status, 200);
        assert_eq!(card_details.body["cardholder"], json!("Example Owner"));
        assert!(card_details.body.get("cardNumber").is_none());

        let single = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/vault/{login_id}"),
            Value::Null,
        );
        assert_eq!(single.status, 200);
        assert_eq!(single.body["username"], json!("amr@example.com"));
        assert!(single.body.get("password").is_none());

        let password = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/vault/{login_id}/password"),
            json!({}),
        );
        assert_eq!(password.body["password"], json!("super-secret-password"));

        let number = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/vault/{card_id}/card-number"),
            Value::Null,
        );
        assert_eq!(number.body["cardNumber"], json!("4242424242424242"));

        let updated = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            &format!("/api/vault/{login_id}"),
            json!({
                "kind": "login",
                "label": "GitHub work",
                "username": "amr@example.com",
                "password": "replacement-secret"
            }),
        );
        assert_eq!(updated.status, 200);
        assert_eq!(updated.body["label"], json!("GitHub work"));
        let list = call(&store, &live, &runtime, "GET", "/api/vault", Value::Null);
        assert!(!list.body.to_string().contains("replacement-secret"));

        let updated_card = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            &format!("/api/vault/{card_id}"),
            json!({
                "kind": "card",
                "label": "Renamed card",
                "cardholder": "Example Owner",
                "expiryMonth": 2,
                "expiryYear": card_year
            }),
        );
        assert_eq!(updated_card.status, 200);
        assert_eq!(updated_card.body["label"], json!("Renamed card"));
        assert_eq!(updated_card.body["expiryMonth"], json!(2));

        let removed = call(
            &store,
            &live,
            &runtime,
            "DELETE",
            &format!("/api/vault/{card_id}"),
            Value::Null,
        );
        assert_eq!(removed.body["ok"], json!(true));
        let gone = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/vault/{card_id}/details"),
            json!({}),
        );
        assert_eq!(gone.status, 404);

        let missing = call(
            &store,
            &live,
            &runtime,
            "DELETE",
            "/api/vault/00000000-0000-4000-8000-000000000099",
            Value::Null,
        );
        assert_eq!(missing.body["ok"], json!(true));

        let foreign_id = "10000000-0000-4000-8000-000000000077";
        let foreign_secret = seal_login(
            ENTRIES,
            foreign_id,
            &LoginSecret {
                username: "someone@example.com".to_string(),
                password: "foreign-password".to_string(),
                authenticator: None,
            },
        )
        .unwrap();
        store
            .put(
                ENTRIES,
                foreign_id,
                &json!({
                    "id": foreign_id,
                    "ownerId": "another-owner",
                    "kind": "login",
                    "label": "Foreign",
                    "origin": "https://example.com",
                    "ciphertext": foreign_secret,
                    "updatedAt": iso_now()
                }),
            )
            .unwrap();
        let list = call(&store, &live, &runtime, "GET", "/api/vault", Value::Null);
        assert!(!list.body.to_string().contains("someone@example.com"));
        let foreign = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/vault/{foreign_id}"),
            Value::Null,
        );
        assert_eq!(foreign.status, 404);
    }

    #[test]
    fn vault_rejects_invalid_urls_cards_and_bodies() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));

        let invalid_logins = [
            json!({ "label": "Site", "origin": "http://example.com", "username": "a" }),
            json!({ "label": "Site", "origin": "https://", "username": "a" }),
            json!({ "label": "Site", "origin": "https://user:pass@example.com", "username": "a" }),
            json!({ "label": "   ", "origin": "https://example.com", "username": "a" }),
            json!({ "label": "Site", "origin": "https://example.com", "username": "a", "extra": true }),
            json!({ "label": "Site", "origin": "https://example.com" }),
        ];
        for (index, body) in invalid_logins.into_iter().enumerate() {
            let reply = call(&store, &live, &runtime, "POST", "/api/vault", body);
            assert_eq!(reply.status, 400, "case {index}: {}", reply.body);
        }

        let card_year = i64::from(Utc::now().year()) + 2;
        for body in [
            json!({
                "kind": "card",
                "label": "Card",
                "cardholder": "Owner",
                "expiryMonth": 1,
                "expiryYear": card_year,
                "cardNumber": "4242424242424241"
            }),
            json!({
                "kind": "card",
                "label": "Card",
                "cardholder": "Owner",
                "expiryMonth": 13,
                "expiryYear": card_year,
                "cardNumber": "4242424242424242"
            }),
            json!({
                "kind": "card",
                "label": "Card",
                "cardholder": "Owner",
                "expiryMonth": 1,
                "expiryYear": 2000,
                "cardNumber": "4242424242424242"
            }),
        ] {
            let reply = call(&store, &live, &runtime, "POST", "/api/vault", body);
            assert_eq!(reply.status, 400);
        }

        assert_eq!(
            call(
                &store,
                &live,
                &runtime,
                "PATCH",
                "/api/vault/not-a-uuid",
                json!({
                    "label": "Site",
                    "username": "a"
                })
            )
            .status,
            400
        );
        assert_eq!(
            call(
                &store,
                &live,
                &runtime,
                "POST",
                "/api/vault/00000000-0000-4000-8000-000000000001/details",
                json!({ "unexpected": true })
            )
            .status,
            400
        );
        assert_eq!(
            call(
                &store,
                &live,
                &runtime,
                "GET",
                "/api/vault/00000000-0000-4000-8000-000000000001/icon",
                Value::Null
            )
            .status,
            404
        );
        assert_eq!(
            call(
                &store,
                &live,
                &runtime,
                "GET",
                "/api/credential-requests/not-a-token",
                Value::Null
            )
            .status,
            404
        );
        assert_eq!(
            call(
                &store,
                &live,
                &runtime,
                "POST",
                "/api/vault/import",
                json!({ "logins": [] })
            )
            .status,
            400
        );
    }

    #[test]
    fn credential_request_describes_only_safe_fields_and_is_consumed_once() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        seed_waiting_turn(&store, "thread-cred", "turn-cred");
        let entry = seed_login(
            &store,
            "20000000-0000-4000-8000-000000000001",
            "https://example.com",
            "saved@example.com",
            "saved-password",
        );
        let entry_id = text_of(&entry, "id");
        let token = "A".repeat(43);
        seed_request(
            &store,
            &token,
            "req-1",
            "password",
            "pending",
            "flow-1",
            Utc::now(),
            json!({
                "origin": "https://example.com",
                "fields": [
                    { "kind": "identifier", "selector": "#user", "label": "Email" },
                    { "kind": "password", "selector": "#password", "label": "Password" }
                ]
            }),
        );

        let described = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{token}"),
            Value::Null,
        );
        assert_eq!(described.status, 200);
        assert_eq!(described.body["status"], json!("pending"));
        assert_eq!(described.body["kind"], json!("password"));
        assert_eq!(described.body["fields"].as_array().unwrap().len(), 2);
        let saved = described.body["savedEntries"].as_array().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0]["id"], json!(entry_id));
        assert_eq!(saved[0]["username"], json!("saved@example.com"));
        assert!(!described.body.to_string().contains("saved-password"));

        let status = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{token}/status"),
            Value::Null,
        );
        assert_eq!(status.body["status"], json!("pending"));

        let used = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{token}/saved"),
            json!({ "entryId": entry_id }),
        );
        assert_eq!(used.status, 200);
        assert_eq!(used.body["ok"], json!(true));

        let status = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{token}/status"),
            Value::Null,
        );
        assert_eq!(status.body["status"], json!("filled"));

        let again = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{token}/saved"),
            json!({ "entryId": entry_id }),
        );
        assert_eq!(again.status, 409);

        let key = request_key(&store).unwrap();
        let next_token = "B".repeat(43);
        assert_eq!(request_token("req-2", "owner", &key).len(), 43);
        seed_request(
            &store,
            &next_token,
            "req-2",
            "identifier",
            "pending",
            "flow-1",
            Utc::now() + Duration::seconds(1),
            json!({ "origin": "https://example.com", "fields": [] }),
        );
        let next = request_token("req-2", "owner", &key);
        let mut next_doc = store.get(REQUESTS, "req-2").unwrap();
        next_doc["tokenHash"] = json!(sha256_hex(next.as_bytes()));
        store.put(REQUESTS, "req-2", &next_doc).unwrap();
        let flow = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{token}/flow"),
            Value::Null,
        );
        assert_eq!(flow.body["nextId"], json!(next));

        let missing_token = "I".repeat(43);
        seed_request(
            &store,
            &missing_token,
            "req-missing",
            "identifier",
            "pending",
            "flow-missing",
            Utc::now(),
            json!({ "origin": "https://example.com", "fields": [] }),
        );
        let missing = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{missing_token}/saved"),
            json!({ "entryId": "30000000-0000-4000-8000-000000000001" }),
        );
        assert_eq!(missing.status, 200);
        assert_eq!(missing.body["ok"], json!(false));
        assert!(
            missing.body["retryUrl"]
                .as_str()
                .is_some_and(|url| url.starts_with("/vault/"))
        );
        assert!(!missing.body.to_string().contains("saved-password"));

        let unknown_owner = "C".repeat(43);
        let mut foreign = seed_request(
            &store,
            &unknown_owner,
            "req-foreign",
            "identifier",
            "pending",
            "flow-foreign",
            Utc::now(),
            json!({ "origin": "https://example.com", "fields": [] }),
        );
        foreign["ownerId"] = json!("another-owner");
        store.put(REQUESTS, "req-foreign", &foreign).unwrap();
        let foreign = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{unknown_owner}"),
            Value::Null,
        );
        assert_eq!(foreign.status, 404);
    }

    #[test]
    fn credential_request_method_window_retry_and_manager_rules_hold() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        seed_waiting_turn(&store, "thread-cred", "turn-cred");

        let method_token = "D".repeat(43);
        seed_request(
            &store,
            &method_token,
            "req-method",
            "method",
            "pending",
            "flow-method",
            Utc::now(),
            json!({
                "origin": "https://example.com",
                "fields": [],
                "document": "document-1",
                "methods": [{ "id": "method-1", "label": "Google" }]
            }),
        );
        let described = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{method_token}"),
            Value::Null,
        );
        assert_eq!(described.body["methods"][0]["id"], json!("method-1"));
        assert!(!described.body.to_string().contains("document-1"));

        let chosen = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{method_token}/method"),
            json!({ "methodId": "method-1" }),
        );
        assert_eq!(chosen.body["ok"], json!(true));
        let status = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{method_token}/status"),
            Value::Null,
        );
        assert_eq!(status.body["status"], json!("filled"));

        let old_token = "E".repeat(43);
        seed_request(
            &store,
            &old_token,
            "req-old-method",
            "method",
            "pending",
            "flow-old",
            Utc::now() - Duration::minutes(31),
            json!({
                "origin": "https://example.com",
                "fields": [],
                "document": "document-2",
                "methods": [{ "id": "method-2", "label": "Email" }]
            }),
        );
        let status = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{old_token}/status"),
            Value::Null,
        );
        assert_eq!(status.body["status"], json!("expired"));
        let refused = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{old_token}/method"),
            json!({ "methodId": "method-2" }),
        );
        assert_eq!(refused.status, 409);

        let retry_token = "F".repeat(43);
        seed_request(
            &store,
            &retry_token,
            "req-retry",
            "identifier",
            "consumed",
            "flow-retry",
            Utc::now(),
            json!({ "origin": "https://example.com", "fields": [] }),
        );
        store
            .put(
                USES,
                "req-retry",
                &json!({
                    "id": "req-retry",
                    "ownerId": "owner",
                    "status": "uncertain"
                }),
            )
            .unwrap();
        let retried = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{retry_token}/retry"),
            json!({}),
        );
        assert_eq!(retried.body["ok"], json!(true));
        assert_eq!(
            store.get(REQUESTS, "req-retry").unwrap()["status"],
            json!("retried")
        );

        let manager = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{method_token}/password-manager"),
            Value::Null,
        );
        assert_eq!(manager.status, 404);
        let manager = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{method_token}/password-manager"),
            json!({ "account": "Owner" }),
        );
        assert_eq!(manager.status, 404);
        let invalid = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{method_token}/password-manager"),
            json!({ "account": "" }),
        );
        assert_eq!(invalid.status, 400);

        let expired_flow_token = "G".repeat(43);
        let mut expired = seed_request(
            &store,
            &expired_flow_token,
            "req-expired-flow",
            "identifier",
            "superseded",
            "flow-expired",
            Utc::now(),
            json!({ "origin": "https://example.com", "fields": [] }),
        );
        expired["flowExpiresAt"] = json!(iso(Utc::now() - Duration::minutes(1)));
        store.put(REQUESTS, "req-expired-flow", &expired).unwrap();
        let flow = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/credential-requests/{expired_flow_token}/flow"),
            Value::Null,
        );
        assert_eq!(flow.body, json!({}));
    }

    #[test]
    fn credential_request_form_entry_never_echoes_the_password() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        seed_waiting_turn(&store, "thread-cred", "turn-cred");
        let token = "H".repeat(43);
        seed_request(
            &store,
            &token,
            "req-form",
            "password",
            "pending",
            "flow-form",
            Utc::now(),
            json!({ "origin": "https://example.com", "fields": [] }),
        );

        let wrong = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{token}"),
            json!({ "username": "new@example.com" }),
        );
        assert_eq!(wrong.status, 400);

        let used = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/credential-requests/{token}"),
            json!({ "username": "new@example.com", "password": "typed-password" }),
        );
        assert_eq!(used.status, 200);
        assert_eq!(used.body["ok"], json!(true));
        assert!(!used.body.to_string().contains("typed-password"));

        let list = call(&store, &live, &runtime, "GET", "/api/vault", Value::Null);
        assert!(!list.body.to_string().contains("typed-password"));
        let saved = list.body.as_array().unwrap()[0].clone();
        let password = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/vault/{}/password", text_of(&saved, "id")),
            json!({}),
        );
        assert_eq!(password.body["password"], json!("typed-password"));
    }
}
