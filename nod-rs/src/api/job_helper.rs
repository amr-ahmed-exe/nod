use super::job_openings;
use super::jobs;
use super::{Ctx, Reply, text};
use crate::db::Store;
use crate::runtime::RuntimeManager;
use crate::server::{Live, constant_time_eq};
use crate::util::{
    base64_encode, base64url_decode, base64url_encode, iso_now, secure_random_bytes, sha256_hex,
    url_encode_component, uuid,
};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use cbc::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use hmac::{Hmac, Mac};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

type HmacSha256 = Hmac<Sha256>;

const SETTING: &str = "job_helper";
const PAIRING_ITERATIONS: u32 = 210_000;
const PAIRING_MINUTES: i64 = 10;
const PAIRING_TRIES: u8 = 5;
const CHALLENGE_MS: i64 = 120_000;
const MAX_CHALLENGES: usize = 5;
const CLOCK_SKEW_MS: i64 = 60_000;
const CODE_LETTERS: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
const DAILY_COMPANIES: usize = 30;
const DAILY_APPLY_CHATS: usize = 5;
const SECRET_FILE: &str = "job-helper.key";
const MAX_WINDOWS: usize = 5000;
const MAX_REPLAYS: usize = 10_000;
const PAIRING_BODY_LIMIT: usize = 2048;
pub const HELPER_BODY_LIMIT: usize = 160 * 1024;
const REQUEST_LIMIT: u32 = 240;
const PEER_LIMIT: u32 = 1200;
const PAIRING_LIMIT: u32 = 30;

struct Pairing {
    serial: u64,
    code: String,
    expires: i64,
    tries: u8,
}

struct Challenge {
    client_nonce: String,
    extension_id: String,
    expires: i64,
}

#[derive(Default)]
struct OwnerState {
    pairing: Option<Pairing>,
    challenges: HashMap<String, Challenge>,
}

#[derive(Default)]
struct State {
    serial: u64,
    owners: HashMap<String, OwnerState>,
    replays: HashMap<String, i64>,
    windows: HashMap<String, (u32, i64)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static WRITES: Mutex<()> = Mutex::new(());
static SECRET: Mutex<()> = Mutex::new(());

fn with_state<T>(run: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    run(guard.get_or_insert_with(State::default))
}

pub(super) fn write_lock() -> MutexGuard<'static, ()> {
    WRITES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn stamp(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn load(store: &Store) -> Value {
    let mut state = store
        .setting(SETTING)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if !state["helpers"].is_array() {
        state["helpers"] = json!([]);
    }
    if !state["uses"].is_array() {
        state["uses"] = json!([]);
    }
    if let Some(object) = state.as_object_mut()
        && object.remove("pairing").is_some()
    {
        store.set_setting(SETTING, &state);
    }
    state
}

fn helper_view(helper: &Value) -> Value {
    json!({
        "id": text(helper, "id"),
        "extensionId": text(helper, "extensionId"),
        "pairedAt": text(helper, "pairedAt"),
        "lastUsedAt": helper.get("lastUsedAt").cloned().unwrap_or(Value::Null)
    })
}

fn owner_helpers(state: &Value, owner: &str) -> Vec<Value> {
    state["helpers"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|helper| text(helper, "owner") == owner)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    match (ctx.method, ctx.path) {
        ("GET", "/api/jobs/helper") => Some(get_helper(ctx)),
        ("POST", "/api/jobs/helper/pairing") => Some(create_pairing(ctx)),
        ("DELETE", "/api/jobs/helper/pairing") => Some(cancel_pairing(ctx)),
        ("POST", path) => path
            .strip_prefix("/api/jobs/helper/")
            .and_then(|rest| rest.strip_suffix("/revoke"))
            .map(|id| revoke_helper(ctx, id.trim_matches('/'))),
        _ => None,
    }
}

fn get_helper(ctx: &Ctx) -> Reply {
    let _ = migrate_helpers(ctx.store);
    let _guard = write_lock();
    let state = load(ctx.store);
    let now = now_ms();
    let pairing = with_state(|shared| {
        let owner = shared.owners.entry(ctx.owner.to_string()).or_default();
        if owner.pairing.as_ref().is_some_and(|p| p.expires <= now) {
            owner.pairing = None;
        }
        owner.pairing.as_ref().map(|p| p.expires)
    });
    Reply::ok(json!({
        "helpers": owner_helpers(&state, ctx.owner).iter().map(helper_view).collect::<Vec<Value>>(),
        "pairing": pairing.map(|expires| json!({ "expiresAt": stamp(expires) })).unwrap_or(Value::Null)
    }))
}

fn pairing_code() -> Result<String, String> {
    let mut code = String::with_capacity(8);
    while code.len() < 8 {
        let bytes = secure_random_bytes::<16>()
            .map_err(|_| "Nod could not get random bytes for a pairing code.".to_string())?;
        for byte in bytes {
            if code.len() < 8 && (byte as usize) < CODE_LETTERS.len() * 8 {
                code.push(CODE_LETTERS[byte as usize % CODE_LETTERS.len()] as char);
            }
        }
    }
    Ok(code)
}

fn create_pairing(ctx: &Ctx) -> Reply {
    let _guard = write_lock();
    load(ctx.store);
    let code = match pairing_code() {
        Ok(code) => code,
        Err(error) => return Reply::error(500, error),
    };
    let expires = now_ms() + PAIRING_MINUTES * 60_000;
    with_state(|shared| {
        shared.serial += 1;
        let serial = shared.serial;
        let owner = shared.owners.entry(ctx.owner.to_string()).or_default();
        owner.challenges.clear();
        owner.pairing = Some(Pairing {
            serial,
            code: code.clone(),
            expires,
            tries: 0,
        });
    });
    ctx.live.notify("jobs");
    Reply::ok(json!({
        "code": format!("{}-{}", &code[..4], &code[4..]),
        "expiresAt": stamp(expires)
    }))
}

fn cancel_pairing(ctx: &Ctx) -> Reply {
    with_state(|shared| {
        let owner = shared.owners.entry(ctx.owner.to_string()).or_default();
        owner.pairing = None;
        owner.challenges.clear();
    });
    ctx.live.notify("jobs");
    Reply::ok(json!({ "ok": true }))
}

fn revoke_helper(ctx: &Ctx, id: &str) -> Reply {
    let _guard = write_lock();
    let mut state = load(ctx.store);
    let Some(helpers) = state["helpers"].as_array_mut() else {
        return Reply::error(404, "That helper is not paired.");
    };
    let before = helpers.len();
    helpers.retain(|helper| !(text(helper, "id") == id && text(helper, "owner") == ctx.owner));
    if helpers.len() == before {
        return Reply::error(404, "That helper is not paired.");
    }
    if let Err(error) = ctx.store.try_set_setting(SETTING, &state) {
        return Reply::error(500, error);
    }
    ctx.live.notify("jobs");
    Reply::ok(json!({ "ok": true }))
}

pub fn is_route(path: &str) -> bool {
    matches!(
        path,
        "/api/helper-pairing/start"
            | "/api/helper-pairing/finish"
            | "/api/helper/hello"
            | "/api/helper/company"
            | "/api/helper/invites"
            | "/api/helper/accepted"
            | "/api/helper/profile"
            | "/api/helper/connections"
            | "/api/helper/cv"
    ) || person_status_id(path).is_some()
        || company_no_luck_id(path).is_some()
        || company_opening_id(path).is_some()
}

pub fn body_limit(path: &str) -> usize {
    if path.starts_with("/api/helper-pairing/") {
        PAIRING_BODY_LIMIT
    } else {
        HELPER_BODY_LIMIT
    }
}

fn person_status_id(path: &str) -> Option<&str> {
    path.strip_prefix("/api/helper/people/")
        .and_then(|rest| rest.strip_suffix("/status"))
        .filter(|id| !id.is_empty() && !id.contains('/'))
}

fn company_opening_id(path: &str) -> Option<&str> {
    path.strip_prefix("/api/helper/companies/")
        .and_then(|rest| rest.strip_suffix("/opening"))
        .filter(|id| !id.is_empty() && !id.contains('/'))
}

fn company_no_luck_id(path: &str) -> Option<&str> {
    path.strip_prefix("/api/helper/companies/")
        .and_then(|rest| rest.strip_suffix("/no-luck"))
        .filter(|id| !id.is_empty() && !id.contains('/'))
}

pub struct Incoming<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub host: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub fetch_site: Option<&'a str>,
    pub helper: Option<&'a str>,
    pub time: Option<&'a str>,
    pub signature: Option<&'a str>,
    pub peer: &'a str,
    pub peer_is_loopback: bool,
    pub port: u16,
    pub body: &'a [u8],
}

struct Services<'a> {
    store: &'a Arc<Store>,
    live: &'a Arc<Live>,
    runtime: &'a Arc<RuntimeManager>,
    owner: &'a str,
}

struct Out {
    status: u16,
    content_type: String,
    disposition: String,
    retry_after: String,
    body: Vec<u8>,
}

impl Out {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8".to_string(),
            disposition: String::new(),
            retry_after: String::new(),
            body: value.to_string().into_bytes(),
        }
    }

    fn fail(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, json!({ "error": message.into() }))
    }

    fn retry(mut self, seconds: i64) -> Self {
        self.retry_after = seconds.to_string();
        self
    }
}

fn plain(out: Out) -> Reply {
    Reply::bytes(out.status, out.body, out.content_type)
}

fn mac_text(key: &[u8], parts: &[&str]) -> String {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(parts.join("\n").as_bytes());
    base64url_encode(&mac.finalize().into_bytes())
}

fn labelled(base: &[u8], label: &str) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(base).expect("HMAC takes any key length");
    mac.update(label.as_bytes());
    mac.finalize().into_bytes().into()
}

struct Keys {
    mac: [u8; 32],
    encrypt: [u8; 32],
}

fn helper_keys(base: &[u8]) -> Keys {
    Keys {
        mac: labelled(base, "nod-helper-mac"),
        encrypt: labelled(base, "nod-helper-encrypt"),
    }
}

fn storage_secret(store: &Store) -> Result<[u8; 32], String> {
    let _guard = SECRET
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = store.directory.join(SECRET_FILE);
    let read = |path: &std::path::Path| -> Result<Option<[u8; 32]>, String> {
        match std::fs::read(path) {
            Ok(bytes) => <[u8; 32]>::try_from(bytes.as_slice()).map(Some).map_err(|_| {
                format!(
                    "Nod's helper key file {SECRET_FILE} holds {} bytes instead of 32. Remove it and pair the helper again.",
                    bytes.len()
                )
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!(
                "Nod could not read its helper key file {SECRET_FILE}: {error}"
            )),
        }
    };
    if let Some(secret) = read(&path)? {
        return Ok(secret);
    }
    let fresh = secure_random_bytes::<32>()
        .map_err(|_| "Nod could not get random bytes for its helper key file.".to_string())?;
    std::fs::create_dir_all(&store.directory).map_err(|error| {
        format!("Nod could not prepare the folder for its helper key file: {error}")
    })?;
    let temporary = store
        .directory
        .join(format!("{SECRET_FILE}.{}.tmp", uuid()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&temporary)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &fresh));
    let linked = written.and_then(|_| std::fs::hard_link(&temporary, &path));
    let _ = std::fs::remove_file(&temporary);
    match linked {
        Ok(()) => Ok(fresh),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            read(&path)?.ok_or_else(|| {
                format!(
                    "Nod's helper key file {SECRET_FILE} disappeared while it was being created."
                )
            })
        }
        Err(error) => Err(format!(
            "Nod could not write its helper key file {SECRET_FILE}: {error}"
        )),
    }
}

fn storage_context(owner: &str, id: &str) -> String {
    format!("nod-helper-key\n{owner}\n{id}")
}

fn seal_base(store: &Store, owner: &str, id: &str, base: &[u8]) -> Result<Value, String> {
    let wrap = labelled(&storage_secret(store)?, "nod-helper-store");
    let sealed = seal(&wrap, base, &storage_context(owner, id))?;
    serde_json::from_str(&sealed)
        .map_err(|error| format!("Nod could not save a helper key: {error}"))
}

fn open_base(store: &Store, helper: &Value) -> Result<Vec<u8>, Out> {
    if helper.get("sealedKey").is_none() {
        return Err(Out::fail(
            401,
            "This helper's saved key is damaged. Pair it again on the Jobs page.",
        ));
    }
    let wrap = labelled(
        &storage_secret(store).map_err(|error| Out::fail(500, error))?,
        "nod-helper-store",
    );
    open(
        &wrap,
        &helper["sealedKey"],
        &storage_context(&text(helper, "owner"), &text(helper, "id")),
    )
    .filter(|base| base.len() == 32)
    .ok_or_else(|| {
        Out::fail(
            401,
            "This helper's saved key cannot be opened with the helper key file on this computer. Pair it again on the Jobs page.",
        )
    })
}

fn migrate_helpers(store: &Store) -> Result<(), String> {
    let legacy = |helper: &Value| helper.get("tokenHash").is_some();
    let pending = store.setting(SETTING).is_some_and(|state| {
        state["helpers"]
            .as_array()
            .is_some_and(|items| items.iter().any(legacy))
    });
    if !pending {
        return Ok(());
    }
    storage_secret(store)?;
    let _guard = write_lock();
    let mut state = load(store);
    let mut changed = false;
    if let Some(items) = state["helpers"].as_array_mut() {
        for helper in items.iter_mut().filter(|helper| legacy(helper)) {
            let hash = text(helper, "tokenHash");
            if let Some(base) = hex_decode(&hash) {
                helper["sealedKey"] =
                    seal_base(store, &text(helper, "owner"), &text(helper, "id"), &base)?;
            }
            if let Some(object) = helper.as_object_mut() {
                object.remove("tokenHash");
            }
            changed = true;
        }
    }
    if changed {
        store.try_set_setting(SETTING, &state)?;
    }
    Ok(())
}

fn seal(key: &[u8; 32], plain: &[u8], context: &str) -> Result<String, String> {
    let iv = secure_random_bytes::<12>()
        .map_err(|_| "Nod could not get random bytes to seal a helper reply.".to_string())?;
    let cipher = Aes256Gcm::new(key.into());
    let data = cipher
        .encrypt(
            Nonce::from_slice(&iv),
            Payload {
                msg: plain,
                aad: context.as_bytes(),
            },
        )
        .map_err(|_| "Nod could not seal a helper reply.".to_string())?;
    Ok(json!({ "iv": base64url_encode(&iv), "data": base64url_encode(&data) }).to_string())
}

fn url_alphabet(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn open(key: &[u8; 32], value: &Value, context: &str) -> Option<Vec<u8>> {
    let object = value.as_object()?;
    if object.len() != 2 {
        return None;
    }
    let iv = object.get("iv")?.as_str()?;
    let data = object.get("data")?.as_str()?;
    if iv.len() != 16 || data.len() < 22 || data.len() > 120_000 {
        return None;
    }
    if !url_alphabet(iv) || !url_alphabet(data) {
        return None;
    }
    let iv = base64url_decode(iv)?;
    let data = base64url_decode(data)?;
    if iv.len() != 12 || data.len() < 16 {
        return None;
    }
    Aes256Gcm::new(key.into())
        .decrypt(
            Nonce::from_slice(&iv),
            Payload {
                msg: &data,
                aad: context.as_bytes(),
            },
        )
        .ok()
}

fn within(name: &str, max: u32) -> Result<(), Out> {
    let now = now_ms();
    with_state(|shared| {
        if shared.windows.len() > 1000 {
            shared.windows.retain(|_, window| window.1 > now);
        }
        if shared.windows.len() > MAX_WINDOWS && !shared.windows.contains_key(name) {
            return Err(too_many());
        }
        let window = shared
            .windows
            .entry(name.to_string())
            .or_insert((0, now + 60_000));
        if window.1 <= now {
            *window = (0, now + 60_000);
        }
        window.0 += 1;
        if window.0 > max {
            return Err(too_many());
        }
        Ok(())
    })
}

fn too_many() -> Out {
    Out::fail(
        429,
        "Nod is getting too many helper requests. Wait a minute.",
    )
}

fn is_extension_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

fn is_nonce(value: &str) -> bool {
    value.len() == 43 && url_alphabet(value)
}

fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.char_indices().all(|(index, character)| {
            if [8, 13, 18, 23].contains(&index) {
                character == '-'
            } else {
                character.is_ascii_digit() || ('a'..='f').contains(&character)
            }
        })
}

pub fn handle_helper(
    store: &Arc<Store>,
    live: &Arc<Live>,
    runtime: &Arc<RuntimeManager>,
    owner: &str,
    request: &Incoming,
) -> Reply {
    let services = Services {
        store,
        live,
        runtime,
        owner,
    };
    let path = request.url.split('?').next().unwrap_or("");
    if !is_route(path) {
        return plain(Out::fail(404, "Helper route not found."));
    }
    if request.method != "POST" {
        return plain(Out::fail(405, "Helper routes take only POST requests."));
    }
    let local = format!("127.0.0.1:{}", request.port);
    if !request.peer_is_loopback || request.host != Some(local.as_str()) {
        return plain(Out::fail(
            403,
            "Helper requests must reach Nod at its 127.0.0.1 address, by that address.",
        ));
    }
    if let Err(out) = within(&format!("remote:{}", request.peer), PEER_LIMIT) {
        return plain(out);
    }
    if path.starts_with("/api/helper-pairing/") {
        return plain(pairing_step(&services, path, request));
    }
    paired_request(&services, path, request)
}

fn pairing_step(services: &Services, path: &str, request: &Incoming) -> Out {
    if request.origin.is_some() || request.fetch_site.is_some_and(|site| site != "none") {
        return Out::fail(
            403,
            "Pairing takes requests only from the pairing script, not a browser.",
        );
    }
    if let Err(out) = within(&format!("pairing:{}", services.owner), PAIRING_LIMIT) {
        return out;
    }
    let body: Value = match serde_json::from_slice(request.body) {
        Ok(body) => body,
        Err(_) => return Out::fail(400, "The pairing request isn't JSON."),
    };
    if path.ends_with("/start") {
        start_pairing(services, &body)
    } else {
        finish_pairing(services, &body)
    }
}

fn strings<'a>(body: &'a Value, keys: &[&str], what: &str) -> Result<Vec<&'a str>, String> {
    let object = body
        .as_object()
        .ok_or_else(|| format!("{what} needs a JSON object."))?;
    if let Some(extra) = object.keys().find(|key| !keys.contains(&key.as_str())) {
        return Err(format!("{what} has an unexpected field '{extra}'."));
    }
    keys.iter()
        .map(|key| {
            object
                .get(*key)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{what} needs {key} as text."))
        })
        .collect()
}

fn pairing_input<'a>(body: &'a Value, keys: &[&str]) -> Result<Vec<&'a str>, Out> {
    let values =
        strings(body, keys, "The pairing request").map_err(|error| Out::fail(400, error))?;
    for (key, value) in keys.iter().zip(&values) {
        let valid = if *key == "extensionId" {
            is_extension_id(value)
        } else {
            is_nonce(value)
        };
        if !valid {
            return Err(Out::fail(
                400,
                if *key == "extensionId" {
                    "The pairing request's extensionId needs the browser extension id, 32 letters from a to p.".to_string()
                } else {
                    format!("The pairing request's {key} needs 32 random bytes in base64url.")
                },
            ));
        }
    }
    Ok(values)
}

fn no_code() -> Out {
    Out::fail(
        410,
        "No pairing code is waiting. On the Jobs page, open Helper, select Pair a helper, then run the pairing script again.",
    )
}

fn start_pairing(services: &Services, body: &Value) -> Out {
    let values = match pairing_input(body, &["extensionId", "clientNonce"]) {
        Ok(values) => values,
        Err(out) => return out,
    };
    let Ok(random) = secure_random_bytes::<32>() else {
        return Out::fail(500, "Nod could not get random bytes for a pairing step.");
    };
    let server_nonce = base64url_encode(&random);
    let now = now_ms();
    let started = with_state(|shared| {
        let owner = shared.owners.entry(services.owner.to_string()).or_default();
        if owner.pairing.as_ref().is_none_or(|p| p.expires <= now) {
            owner.pairing = None;
            return false;
        }
        owner
            .challenges
            .retain(|_, challenge| challenge.expires >= now);
        while owner.challenges.len() >= MAX_CHALLENGES {
            let Some(oldest) = owner
                .challenges
                .iter()
                .min_by_key(|(_, challenge)| challenge.expires)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            owner.challenges.remove(&oldest);
        }
        owner.challenges.insert(
            server_nonce.clone(),
            Challenge {
                client_nonce: values[1].to_string(),
                extension_id: values[0].to_string(),
                expires: now + CHALLENGE_MS,
            },
        );
        true
    });
    if !started {
        return no_code();
    }
    Out::json(200, json!({ "serverNonce": server_nonce }))
}

struct Waiting {
    serial: u64,
    code: String,
}

fn finish_pairing(services: &Services, body: &Value) -> Out {
    let values = match pairing_input(
        body,
        &["extensionId", "clientNonce", "proof", "serverNonce"],
    ) {
        Ok(values) => values,
        Err(out) => return out,
    };
    let (extension_id, client_nonce, proof, server_nonce) =
        (values[0], values[1], values[2], values[3]);
    let now = now_ms();
    let taken = with_state(|shared| {
        let owner = shared.owners.entry(services.owner.to_string()).or_default();
        let waiting = match owner.pairing.as_ref() {
            Some(pairing) if pairing.expires > now => Waiting {
                serial: pairing.serial,
                code: pairing.code.clone(),
            },
            _ => {
                owner.pairing = None;
                return Err(no_code());
            }
        };
        let challenge = owner.challenges.remove(server_nonce);
        match challenge {
            Some(challenge)
                if challenge.expires >= now
                    && challenge.client_nonce == client_nonce
                    && challenge.extension_id == extension_id =>
            {
                Ok(waiting)
            }
            _ => Err(Out::fail(
                409,
                "This pairing attempt expired or was already used. Run the pairing script again.",
            )),
        }
    });
    let waiting = match taken {
        Ok(waiting) => waiting,
        Err(out) => return out,
    };
    let mut root = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(
        waiting.code.as_bytes(),
        format!("nod-helper-pairing\n{client_nonce}\n{server_nonce}").as_bytes(),
        PAIRING_ITERATIONS,
        &mut root,
    );
    let proof_key = labelled(&root, "proof");
    let expected = mac_text(&proof_key, &[extension_id, client_nonce, server_nonce]);
    let outcome = with_state(|shared| {
        let owner = shared.owners.entry(services.owner.to_string()).or_default();
        let Some(pairing) = owner.pairing.as_mut() else {
            return Err(no_code());
        };
        if pairing.serial != waiting.serial {
            return Err(no_code());
        }
        if constant_time_eq(proof, &expected) {
            owner.pairing = None;
            return Ok(());
        }
        pairing.tries += 1;
        let left = PAIRING_TRIES.saturating_sub(pairing.tries);
        if left == 0 {
            owner.pairing = None;
        }
        Err(Out::fail(
            403,
            if left > 0 {
                format!(
                    "That pairing code is wrong. {left} {} left.",
                    if left == 1 { "try" } else { "tries" }
                )
            } else {
                "That pairing code is wrong, and that was the last try. Make a new code on the Jobs page.".to_string()
            },
        ))
    });
    if let Err(out) = outcome {
        return out;
    }
    let encrypt = labelled(&root, "encrypt");
    let mac_key = labelled(&root, "mac");
    let (Ok(token_bytes), Ok(iv)) = (secure_random_bytes::<32>(), secure_random_bytes::<16>())
    else {
        return Out::fail(500, "Nod could not get random bytes for the helper's key.");
    };
    let token = base64url_encode(&token_bytes);
    let id = uuid();
    let origin_id = extension_id.to_string();
    let Some(base) = hex_decode(&sha256_hex(token.as_bytes())) else {
        return Out::fail(500, "Nod could not derive the helper's key.");
    };
    let sealed_key = match seal_base(services.store, services.owner, &id, &base) {
        Ok(sealed) => sealed,
        Err(error) => return Out::fail(500, error),
    };
    {
        let _guard = write_lock();
        let mut state = load(services.store);
        if let Some(helpers) = state["helpers"].as_array_mut() {
            helpers.retain(|helper| {
                !(text(helper, "owner") == services.owner
                    && text(helper, "extensionId") == origin_id)
            });
            helpers.push(json!({
                "id": id,
                "owner": services.owner,
                "extensionId": origin_id,
                "sealedKey": sealed_key,
                "pairedAt": iso_now(),
                "lastUsedAt": Value::Null
            }));
        }
        if let Err(error) = services.store.try_set_setting(SETTING, &state) {
            return Out::fail(500, error);
        }
    }
    services.live.notify("jobs");
    let sealed_plain = json!({ "id": id, "token": token }).to_string();
    let sealed = cbc::Encryptor::<aes::Aes256>::new(&encrypt.into(), &iv.into())
        .encrypt_padded_vec_mut::<Pkcs7>(sealed_plain.as_bytes());
    let iv_text = base64_encode(&iv);
    let sealed_text = base64_encode(&sealed);
    let mac = mac_text(&mac_key, &[extension_id, &iv_text, &sealed_text]);
    Out::json(
        200,
        json!({ "iv": iv_text, "sealed": sealed_text, "mac": mac }),
    )
}

struct Verified {
    id: String,
    keys: Keys,
    signature: String,
    body: Value,
}

fn paired_request(services: &Services, path: &str, request: &Incoming) -> Reply {
    let Some(origin) = request.origin.filter(|origin| {
        origin
            .strip_prefix("chrome-extension://")
            .is_some_and(is_extension_id)
    }) else {
        return plain(Out::fail(
            403,
            "Helper requests must come from a paired extension.",
        ));
    };
    let unsigned = || {
        plain(Out::fail(
            401,
            "This helper request is not signed. Pair the helper again on the Jobs page.",
        ))
    };
    let (Some(id), Some(time), Some(signature)) = (request.helper, request.time, request.signature)
    else {
        return unsigned();
    };
    if !is_uuid(id)
        || time.len() != 13
        || !time.bytes().all(|byte| byte.is_ascii_digit())
        || signature.len() != 43
        || !url_alphabet(signature)
    {
        return unsigned();
    }
    if let Err(out) = within(&format!("key:{id}"), REQUEST_LIMIT) {
        return plain(out);
    }
    let sent: i64 = time.parse().unwrap_or(0);
    if (now_ms() - sent).abs() > CLOCK_SKEW_MS {
        return plain(Out::fail(
            401,
            "This helper request's time is more than a minute away from Nod's clock. Check the computer's time.",
        ));
    }
    if let Err(error) = migrate_helpers(services.store) {
        return plain(Out::fail(500, error));
    }
    let state = load(services.store);
    let helper = owner_helpers(&state, services.owner)
        .into_iter()
        .find(|helper| text(helper, "id") == id);
    let Some(helper) = helper
        .filter(|helper| format!("chrome-extension://{}", text(helper, "extensionId")) == origin)
    else {
        return plain(Out::fail(
            401,
            "This helper is not paired, or its pairing was revoked. Pair it again on the Jobs page.",
        ));
    };
    let base = match open_base(services.store, &helper) {
        Ok(base) => base,
        Err(out) => return plain(out),
    };
    let keys = helper_keys(&base);
    let context = [
        "nod-helper-request",
        request.method,
        request.host.unwrap_or(""),
        request.url,
        time,
    ]
    .join("\n");
    let Ok(body_text) = std::str::from_utf8(request.body) else {
        return plain(Out::fail(400, "This helper request's body isn't text."));
    };
    let expected = mac_text(&keys.mac, &[&context, &sha256_hex(body_text.as_bytes())]);
    if !constant_time_eq(signature, &expected) {
        return plain(Out::fail(
            401,
            "This helper request's signature doesn't match. Pair the helper again on the Jobs page.",
        ));
    }
    let sealed = |out: Out| seal_reply(&keys, signature, out);
    let now = now_ms();
    let replayed = with_state(|shared| {
        if shared.replays.len() > 1000 {
            shared.replays.retain(|_, expires| *expires >= now);
        }
        if shared.replays.len() > MAX_REPLAYS {
            return Some(too_many());
        }
        if shared.replays.contains_key(signature) {
            return Some(Out::fail(
                401,
                "This helper request was already received once.",
            ));
        }
        shared
            .replays
            .insert(signature.to_string(), now + 2 * CLOCK_SKEW_MS);
        None
    });
    if let Some(out) = replayed {
        return sealed(out);
    }
    let envelope: Value = match serde_json::from_str(body_text) {
        Ok(value) => value,
        Err(_) => return sealed(Out::fail(400, "This helper request's body isn't JSON.")),
    };
    let Some(plain_body) = open(&keys.encrypt, &envelope, &context) else {
        return sealed(Out::fail(
            400,
            "This helper request's body couldn't be decrypted.",
        ));
    };
    let body: Value = match serde_json::from_slice(&plain_body) {
        Ok(value) => value,
        Err(_) => return sealed(Out::fail(400, "This helper request's body isn't JSON.")),
    };
    if contains_nul(&body) {
        return sealed(Out::fail(
            400,
            "Text cannot contain a null character (U+0000). Remove it and try again.",
        ));
    }
    touch(services, id, &helper);
    let verified = Verified {
        id: id.to_string(),
        keys,
        signature: signature.to_string(),
        body,
    };
    let out = route(services, path, &verified);
    seal_reply(&verified.keys, &verified.signature, out)
}

fn contains_nul(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(contains_nul),
        Value::Object(map) => map
            .iter()
            .any(|(key, item)| key.contains('\0') || contains_nul(item)),
        _ => false,
    }
}

fn hex_decode(value: &str) -> Option<Vec<u8>> {
    if value.len() != 64 || !value.is_ascii() {
        return None;
    }
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).ok())
        .collect()
}

fn touch(services: &Services, id: &str, helper: &Value) {
    let recent = helper
        .get("lastUsedAt")
        .and_then(Value::as_str)
        .and_then(crate::util::parse_iso)
        .is_some_and(|used| Utc::now() - used < Duration::minutes(1));
    if recent {
        return;
    }
    let _guard = write_lock();
    let mut state = load(services.store);
    if let Some(entry) = state["helpers"]
        .as_array_mut()
        .and_then(|items| items.iter_mut().find(|item| text(item, "id") == id))
    {
        entry["lastUsedAt"] = json!(iso_now());
        services.store.set_setting(SETTING, &state);
    }
}

fn seal_reply(keys: &Keys, signature: &str, out: Out) -> Reply {
    let status = out.status;
    let payload = json!({
        "type": out.content_type,
        "disposition": out.disposition,
        "retryAfter": out.retry_after,
        "body": base64_encode(&out.body)
    })
    .to_string();
    let sealed = match seal(
        &keys.encrypt,
        payload.as_bytes(),
        &format!("nod-helper-response\n{signature}"),
    ) {
        Ok(sealed) => sealed,
        Err(error) => return Reply::error(500, error),
    };
    let reply_mac = mac_text(
        &keys.mac,
        &[
            "nod-helper-response",
            signature,
            &status.to_string(),
            &sha256_hex(sealed.as_bytes()),
        ],
    );
    let mut reply = Reply::bytes(
        status,
        sealed.into_bytes(),
        "application/json; charset=utf-8".to_string(),
    );
    reply
        .extra_headers
        .push(("x-nod-signature".to_string(), reply_mac));
    reply
}

fn route(services: &Services, path: &str, request: &Verified) -> Out {
    let body = &request.body;
    let result = match path {
        "/api/helper/hello" => empty(body).map(|_| Out::json(200, json!({ "ok": true }))),
        "/api/helper/company" => company(services, body),
        "/api/helper/invites" => invites(services, &request.id, body),
        "/api/helper/accepted" => empty(body).and_then(|_| accepted(services)),
        "/api/helper/profile" => profile(services, body),
        "/api/helper/connections" => connections(services, body),
        "/api/helper/cv" => empty(body).and_then(|_| cv(services)),
        other => match (
            person_status_id(other),
            company_no_luck_id(other),
            company_opening_id(other),
        ) {
            (Some(id), _, _) => person_status(services, id, body),
            (None, Some(id), _) => no_luck(services, &request.id, id, body),
            (None, None, Some(id)) => company_opening(services, id, body),
            _ => Err(Out::fail(404, "Helper route not found.")),
        },
    };
    result.unwrap_or_else(|out| out)
}

type Done = Result<Out, Out>;

fn bad(message: impl Into<String>) -> Out {
    Out::fail(400, message)
}

fn object<'a>(
    body: &'a Value,
    allowed: &[&str],
    what: &str,
) -> Result<&'a Map<String, Value>, Out> {
    let map = body
        .as_object()
        .ok_or_else(|| bad(format!("{what} needs a JSON object.")))?;
    if let Some(extra) = map.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(bad(format!("{what} has an unexpected field '{extra}'.")));
    }
    Ok(map)
}

fn empty(body: &Value) -> Result<(), Out> {
    if body.is_null() {
        return Ok(());
    }
    object(body, &[], "The request").map(|_| ())
}

fn field<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    what: &str,
    max: usize,
) -> Result<&'a str, Out> {
    let value = map
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(format!("{what}: {key} needs text.")))?;
    if value.chars().count() > max {
        return Err(bad(format!("{what}: {key} is too long.")));
    }
    Ok(value)
}

fn slug_of(value: &str, what: &str) -> Result<String, Out> {
    let mut characters = value.chars();
    let valid = value.chars().count() <= 100
        && characters.next().is_some_and(char::is_alphanumeric)
        && characters.all(|c| c.is_alphanumeric() || "._-".contains(c));
    if !valid {
        return Err(bad(format!(
            "{what}: slug needs the company part of a linkedin.com/company/<name> address."
        )));
    }
    Ok(value.to_lowercase())
}

fn company_name(value: &str, what: &str) -> Result<String, Out> {
    let name = super::job_sources::clean(value, 160);
    if name.is_empty() {
        return Err(bad(format!("{what}: name needs the company name.")));
    }
    Ok(name)
}

struct Profile {
    key: String,
    urn: Option<String>,
}

fn is_member_id(value: &str) -> bool {
    value.starts_with("ACoAA")
        && (15..=125).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = value.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn linked_in_person(raw: &str) -> Option<Profile> {
    let rest = raw.strip_prefix("https://www.linkedin.com/in/")?;
    let segment = rest.strip_suffix('/').unwrap_or(rest);
    if segment.is_empty() || segment.contains(['/', '?', '#', '@', ':']) {
        return None;
    }
    let slug = percent_decode(segment)?.trim().to_string();
    if is_member_id(&slug) {
        return Some(Profile {
            key: slug.clone(),
            urn: Some(slug),
        });
    }
    let mut characters = slug.chars();
    let valid = (2..=100).contains(&slug.chars().count())
        && characters.next().is_some_and(char::is_alphanumeric)
        && characters.all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    valid.then(|| Profile {
        key: slug.to_lowercase(),
        urn: None,
    })
}

fn profile_url(map: &Map<String, Value>, what: &str) -> Result<Profile, Out> {
    let raw = field(map, "profileUrl", what, 300)?;
    linked_in_person(raw).ok_or_else(|| {
        bad(format!(
            "{what}: profileUrl needs a link of the form https://www.linkedin.com/in/<name>."
        ))
    })
}

fn member_urn(map: &Map<String, Value>, what: &str) -> Result<Option<String>, Out> {
    match map.get("memberUrn") {
        None => Ok(None),
        Some(Value::String(value)) if is_member_id(value) => Ok(Some(value.clone())),
        Some(_) => Err(bad(format!(
            "{what}: memberUrn isn't a LinkedIn member id."
        ))),
    }
}

fn lean(mut person: Value) -> Value {
    if let Some(info) = person.get_mut("draftInfo").and_then(Value::as_object_mut) {
        for key in ["raw", "templateRevision", "languageBy", "at"] {
            info.remove(key);
        }
    }
    person
}

fn find_company(services: &Services, slug: Option<&str>, name: Option<&str>) -> Option<String> {
    let companies = jobs::owned_docs(services.store, "job_companies", services.owner);
    if let Some(slug) = slug.filter(|slug| !slug.is_empty())
        && let Some(found) = companies
            .iter()
            .find(|company| text(company, "linkedinSlug") == slug)
    {
        return Some(text(found, "id"));
    }
    let key = jobs::company_key(name?);
    if key.is_empty() {
        return None;
    }
    companies
        .iter()
        .find(|company| text(company, "key") == key)
        .map(|company| text(company, "id"))
}

fn company(services: &Services, body: &Value) -> Done {
    let map = object(body, &["slug", "name"], "The company page")?;
    let slug = match map.get("slug") {
        None => None,
        Some(_) => Some(slug_of(
            field(map, "slug", "The company page", 100)?,
            "The company page",
        )?),
    };
    let name = match map.get("name") {
        None => None,
        Some(_) => Some(company_name(
            field(map, "name", "The company page", 200)?,
            "The company page",
        )?),
    };
    let view = if slug.is_some() || name.is_some() {
        find_company(services, slug.as_deref(), name.as_deref())
            .and_then(|id| jobs::company_detail(services.store, services.owner, &id))
            .map(|mut detail| {
                if let Some(object) = detail.as_object_mut() {
                    object.remove("postings");
                    let people = object
                        .get("people")
                        .and_then(Value::as_array)
                        .map(|items| items.iter().cloned().map(lean).collect())
                        .unwrap_or_default();
                    object.insert("people".to_string(), Value::Array(people));
                }
                detail
            })
    } else {
        None
    };
    let (today, week) = jobs::invite_counts(services.store, services.owner);
    let (daily, weekly) = jobs::invite_limits(services.store);
    Ok(Out::json(
        200,
        json!({
            "company": view.unwrap_or(Value::Null),
            "invites": { "today": today, "week": week, "daily": daily, "weekly": weekly }
        }),
    ))
}

fn conflict(message: String) -> Out {
    Out::fail(409, message)
}

fn seen_person(
    people: &[Value],
    key: &str,
    urn: Option<&str>,
    label: &str,
) -> Result<Option<Value>, Out> {
    let matches: Vec<&Value> = people
        .iter()
        .filter(|person| {
            let stored = text(person, "profileKey");
            stored == key
                || urn.is_some_and(|urn| text(person, "memberUrn") == urn || stored == urn)
        })
        .collect();
    if matches.len() > 1 {
        return Err(conflict(format!(
            "{label}: the profile {key} and the member id {} belong to different people in the job search, so Nod changed neither.",
            urn.unwrap_or("")
        )));
    }
    let Some(person) = matches.first() else {
        return Ok(None);
    };
    let stored_urn = text(person, "memberUrn");
    if let Some(urn) = urn
        && !stored_urn.is_empty()
        && stored_urn != urn
    {
        return Err(conflict(format!(
            "{label}: {} already has another member id, so Nod kept it.",
            text(person, "profileKey")
        )));
    }
    let stored_key = text(person, "profileKey");
    if !is_member_id(key) && !is_member_id(&stored_key) && stored_key != key {
        return Err(conflict(format!(
            "{label}: the member id {} belongs to {stored_key}, not {key}, so Nod changed neither.",
            urn.unwrap_or("")
        )));
    }
    Ok(Some((*person).clone()))
}

fn save(store: &Store, person: &Value) -> Result<(), Out> {
    store
        .put("job_people", &text(person, "id"), person)
        .map_err(|error| Out::fail(500, error))
}

fn bump(person: &mut Value) {
    let revision = person.get("revision").and_then(Value::as_i64).unwrap_or(0);
    person["revision"] = json!(revision + 1);
    person["updatedAt"] = json!(iso_now());
}

fn parse_page(map: &Map<String, Value>) -> Result<(String, String), Out> {
    let page = map
        .get("company")
        .ok_or_else(|| bad("The invites: company needs the company page."))?;
    let page = object(page, &["slug", "name"], "The invites' company")?;
    Ok((
        slug_of(
            field(page, "slug", "The invites' company", 100)?,
            "The invites' company",
        )?,
        company_name(
            field(page, "name", "The invites' company", 200)?,
            "The invites' company",
        )?,
    ))
}

fn invites(services: &Services, helper: &str, body: &Value) -> Done {
    let map = object(body, &["company", "people"], "The invites")?;
    let (slug, name) = parse_page(map)?;
    let entries = map
        .get("people")
        .and_then(Value::as_array)
        .filter(|items| (1..=20).contains(&items.len()))
        .ok_or_else(|| bad("The invites: people needs 1 to 20 people."))?;
    let mut seen = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let label = format!("people.{index}");
        let person = object(
            entry,
            &["profileUrl", "memberUrn", "name", "headline"],
            &label,
        )?;
        let profile = profile_url(person, &label)?;
        let urn = member_urn(person, &label)?.or(profile.urn.clone());
        let person_name = super::job_sources::clean(field(person, "name", &label, 200)?, 160);
        if person_name.is_empty() {
            return Err(bad(format!(
                "{label}: name needs the name shown on the card."
            )));
        }
        let headline = match person.get("headline") {
            None => String::new(),
            Some(_) => super::job_sources::clean(field(person, "headline", &label, 400)?, 300),
        };
        seen.push((profile, urn, person_name, headline));
    }
    let _guard = write_lock();
    let mut state = load(services.store);
    let known = find_company(services, Some(&slug), Some(&name));
    let was_known = known.is_some();
    if !was_known {
        let cutoff = Utc::now() - Duration::days(1);
        let mut recent: Vec<DateTime<Utc>> = state["uses"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter(|item| text(item, "helper") == helper && text(item, "kind") != "apply")
                    .filter_map(|item| crate::util::parse_iso(&text(item, "at")))
                    .filter(|at| *at > cutoff)
                    .collect()
            })
            .unwrap_or_default();
        recent.sort();
        if recent.len() >= DAILY_COMPANIES {
            let frees = recent[recent.len() - DAILY_COMPANIES] + Duration::days(1);
            let seconds = (frees - Utc::now()).num_seconds().max(1);
            return Err(Out::fail(
                429,
                format!(
                    "The helper added {DAILY_COMPANIES} new companies in the last day. It can save this invite once the limit frees up; add the company in Nod's chat to save it sooner."
                ),
            )
            .retry(seconds));
        }
    }
    let company_id = match known {
        Some(id) => id,
        None => super::job_sources::ensure_company(services.store, services.owner, &name)
            .ok_or_else(|| {
                bad(format!(
                    "\"{name}\" isn't a company name Nod can use, so the invite wasn't saved."
                ))
            })?,
    };
    let mut company_doc =
        jobs::owned_get(services.store, "job_companies", services.owner, &company_id)
            .ok_or_else(|| Out::fail(404, "Company not found."))?;
    let slug_taken = jobs::owned_docs(services.store, "job_companies", services.owner)
        .iter()
        .any(|other| text(other, "linkedinSlug") == slug);
    if text(&company_doc, "linkedinSlug").is_empty() && !slug_taken {
        company_doc["linkedinSlug"] = json!(slug);
        services
            .store
            .put("job_companies", &company_id, &company_doc)
            .map_err(|error| Out::fail(500, error))?;
    }
    let mut people = jobs::owned_docs(services.store, "job_people", services.owner);
    let mut saved = Vec::new();
    for (index, (profile, urn, person_name, headline)) in seen.into_iter().enumerate() {
        let label = format!("people.{index}");
        let known_person = seen_person(&people, &profile.key, urn.as_deref(), &label)?;
        let (person, created) = match known_person {
            Some(mut person) => {
                let mut changed = false;
                if let Some(urn) = urn.as_deref()
                    && text(&person, "memberUrn").is_empty()
                {
                    person["memberUrn"] = json!(urn);
                    changed = true;
                }
                if text(&person, "name").is_empty() {
                    person["name"] = json!(person_name);
                    changed = true;
                }
                if text(&person, "headline").is_empty() && !headline.is_empty() {
                    person["headline"] = json!(headline);
                    changed = true;
                }
                if changed {
                    bump(&mut person);
                    save(services.store, &person)?;
                }
                (person, false)
            }
            None => {
                let now = iso_now();
                let opening =
                    job_openings::for_company(services.store, services.owner, &company_id);
                let person = json!({
                    "id": uuid(),
                    "owner": services.owner,
                    "companyId": company_id,
                    "profileKey": profile.key,
                    "memberUrn": urn,
                    "name": person_name,
                    "headline": headline,
                    "language": "",
                    "status": "invited",
                    "opening": opening.map_or(Value::Null, |opening| opening.value()),
                    "times": { "invited": now },
                    "revision": 0,
                    "createdAt": now,
                    "updatedAt": now
                });
                save(services.store, &person)?;
                (person, true)
            }
        };
        people.retain(|other| text(other, "id") != text(&person, "id"));
        saved.push(json!({
            "id": text(&person, "id"),
            "created": created,
            "status": text(&person, "status"),
            "companyId": text(&person, "companyId")
        }));
        people.push(person);
    }
    if !was_known {
        let cutoff = Utc::now() - Duration::days(1);
        if let Some(uses) = state["uses"].as_array_mut() {
            uses.retain(|item| {
                crate::util::parse_iso(&text(item, "at")).is_some_and(|at| at > cutoff)
            });
            uses.push(json!({ "helper": helper, "kind": "company", "at": iso_now() }));
        }
        services
            .store
            .try_set_setting(SETTING, &state)
            .map_err(|error| Out::fail(500, error))?;
    }
    services.live.notify("jobs");
    Ok(Out::json(
        200,
        json!({ "companyId": company_id, "saved": saved }),
    ))
}

fn helper_apply_chats(state: &Value, helper: &str) -> Vec<DateTime<Utc>> {
    let cutoff = Utc::now() - Duration::days(1);
    let mut recent: Vec<DateTime<Utc>> = state["uses"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|item| text(item, "helper") == helper && text(item, "kind") == "apply")
                .filter_map(|item| crate::util::parse_iso(&text(item, "at")))
                .filter(|at| *at > cutoff)
                .collect()
        })
        .unwrap_or_default();
    recent.sort();
    recent
}

fn no_luck_apply(services: &Services, helper: &str, id: &str) -> Result<Value, Out> {
    let mut state = load(services.store);
    let recent = helper_apply_chats(&state, helper);
    if recent.len() >= DAILY_APPLY_CHATS {
        let frees = recent[recent.len() - DAILY_APPLY_CHATS] + Duration::days(1);
        let reason = format!(
            "Automatic apply did not start: this helper already started {DAILY_APPLY_CHATS} apply chats in the last day. Tick No luck, apply here on the company in Nod's Jobs page, or wait until {}.",
            stamp(frees.timestamp_millis())
        );
        super::job_apply::record_refused(services.store, &reason);
        return Ok(json!({ "state": "refused", "reason": reason }));
    }
    let apply = super::job_apply::helper_apply(services.store, services.live, services.owner, id);
    if text(&apply, "state") == "started" {
        let cutoff = Utc::now() - Duration::days(1);
        if let Some(uses) = state["uses"].as_array_mut() {
            uses.retain(|item| {
                crate::util::parse_iso(&text(item, "at")).is_some_and(|at| at > cutoff)
            });
            uses.push(json!({ "helper": helper, "kind": "apply", "at": iso_now() }));
        }
        services
            .store
            .try_set_setting(SETTING, &state)
            .map_err(|error| Out::fail(500, error))?;
    }
    Ok(apply)
}

fn no_luck(services: &Services, helper: &str, id: &str, body: &Value) -> Done {
    let choice = jobs::parse_no_luck(body).map_err(bad)?;
    if !is_uuid(id) {
        return Err(bad("The company id must be a UUID."));
    }
    let id = id.to_ascii_lowercase();
    let _guard = write_lock();
    jobs::mark_no_luck(services.store, services.owner, &id, &choice, "helper")
        .map_err(|(status, message)| Out::fail(status, message))?;
    let apply = if choice.marked == Some(true) {
        no_luck_apply(services, helper, &id)?
    } else {
        Value::Null
    };
    services.live.notify("jobs");
    let company = jobs::company_detail(services.store, services.owner, &id).unwrap_or(Value::Null);
    Ok(Out::json(
        200,
        json!({ "company": company, "apply": apply }),
    ))
}

fn helper_choice(value: &Value) -> Result<job_openings::OpeningChoice, Out> {
    job_openings::opening_choice(value)
        .and_then(|choice| choice.typed_names(job_openings::from_posting))
        .map_err(bad)
}

fn company_opening(services: &Services, id: &str, body: &Value) -> Done {
    let map = object(body, &["opening"], "The position")?;
    let choice = match map.get("opening") {
        None => return Err(bad("The position needs opening.")),
        Some(Value::Null) => None,
        Some(value) => Some(helper_choice(value)?),
    };
    if !is_uuid(id) {
        return Err(bad("The company id must be a UUID."));
    }
    let id = id.to_ascii_lowercase();
    let _guard = write_lock();
    jobs::choose_opening(services.store, services.owner, &id, choice.as_ref())
        .map_err(|(status, message)| Out::fail(status, message))?;
    services.live.notify("jobs");
    Ok(Out::json(200, json!({ "ok": true })))
}

fn accepted(services: &Services) -> Done {
    let mut people: Vec<Value> = jobs::owned_docs(services.store, "job_people", services.owner)
        .into_iter()
        .filter(|person| text(person, "status") == "accepted")
        .collect();
    people.sort_by(|left, right| {
        jobs::person_time(right, "accepted")
            .cmp(&jobs::person_time(left, "accepted"))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    people.truncate(50);
    let companies = jobs::owned_docs(services.store, "job_companies", services.owner);
    let waves = jobs::company_waves_by_id(services.store, services.owner);
    let mut openings = Map::new();
    let listed: Vec<Value> = jobs::people_views(services.store, services.owner, &people)
        .into_iter()
        .filter_map(|view| {
            let id = text(&view, "companyId");
            let company = companies.iter().find(|company| text(company, "id") == id)?;
            let mut view = lean(view);
            view["company"] = json!(text(company, "name"));
            view["waves"] = waves.get(&id).cloned().unwrap_or(Value::Null);
            openings.entry(id.clone()).or_insert_with(|| {
                Value::Array(job_openings::choices(services.store, services.owner, &id))
            });
            Some(view)
        })
        .collect();
    Ok(Out::json(
        200,
        json!({
            "people": listed,
            "openings": openings,
            "languages": jobs::template_languages(services.store)
        }),
    ))
}

fn person_status(services: &Services, id: &str, body: &Value) -> Done {
    let map = object(
        body,
        &["status", "language", "opening", "make", "revision"],
        "The status change",
    )?;
    let revision = map
        .get("revision")
        .and_then(Value::as_i64)
        .filter(|revision| *revision >= 0)
        .ok_or_else(|| bad("The status change needs revision as a whole number of 0 or more."))?;
    let make = match map.get("make") {
        None => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(bad("The status change's make can only be true.")),
    };
    if !["status", "language", "opening"]
        .iter()
        .any(|key| map.contains_key(*key))
        && !make
    {
        return Err(bad(
            "Send a status, a language, an opening, make: true or more than one.",
        ));
    }
    if !is_uuid(id) {
        return Err(bad("The person id isn't valid."));
    }
    let _guard = write_lock();
    let mut change = Map::new();
    for key in ["status", "language"] {
        if let Some(value) = map.get(key) {
            change.insert(key.to_string(), value.clone());
        }
    }
    if let Some(value) = map.get("opening") {
        let opening = match helper_choice(value)? {
            job_openings::OpeningChoice::Posting(id) => json!({ "postingId": id }),
            job_openings::OpeningChoice::Position(position) => json!({ "position": position }),
            job_openings::OpeningChoice::Programme {
                programme,
                track: None,
            } => json!({ "programme": programme }),
            job_openings::OpeningChoice::Programme {
                programme,
                track: Some(track),
            } => json!({ "programme": programme, "track": track }),
        };
        change.insert("opening".to_string(), opening);
    }
    let current = jobs::owned_get(services.store, "job_people", services.owner, id)
        .ok_or_else(|| Out::fail(404, "Person not found."))?;
    if change.is_empty() {
        if current.get("revision").and_then(Value::as_i64).unwrap_or(0) != revision {
            return Err(conflict(
                "This person changed since you loaded the company. Reload it, then make your change again."
                    .to_string(),
            ));
        }
    } else {
        change.insert("revision".to_string(), json!(revision));
        let query = HashMap::new();
        let ctx = Ctx {
            method: "PATCH",
            path: "",
            query: &query,
            body: Value::Object(change),
            body_bytes: &[],
            content_type: "application/json",
            store: services.store,
            live: services.live,
            runtime: services.runtime,
            owner: services.owner,
        };
        let reply = jobs::update_person(&ctx, id, false);
        if reply.status >= 400 {
            return Err(Out::fail(reply.status, text(&reply.body, "error")));
        }
    }
    let mut person = jobs::owned_get(services.store, "job_people", services.owner, id)
        .ok_or_else(|| Out::fail(404, "Person not found."))?;
    if make && text(&person, "draft").is_empty() {
        jobs::make_draft(
            services.store,
            services.owner,
            &person,
            false,
            false,
            Map::new(),
        )
        .map_err(|reply| Out::fail(reply.status, text(&reply.body, "error")))?;
        person = jobs::owned_get(services.store, "job_people", services.owner, id)
            .ok_or_else(|| Out::fail(404, "Person not found."))?;
    }
    services.live.notify("jobs");
    Ok(Out::json(
        200,
        lean(jobs::person_view(services.store, &person)),
    ))
}

fn profile(services: &Services, body: &Value) -> Done {
    let map = object(body, &["profileUrl", "memberUrn"], "The profile page")?;
    let profile = profile_url(map, "The profile page")?;
    if profile.urn.is_some() {
        return Err(bad(
            "profileUrl needs the readable profile link, such as https://www.linkedin.com/in/example-name.",
        ));
    }
    let urn = member_urn(map, "The profile page")?
        .ok_or_else(|| bad("The profile page: memberUrn needs a LinkedIn member id."))?;
    let _guard = write_lock();
    let people = jobs::owned_docs(services.store, "job_people", services.owner);
    let Some(mut person) = seen_person(&people, &profile.key, Some(&urn), "The profile")? else {
        return Ok(Out::json(200, json!({ "person": Value::Null })));
    };
    if text(&person, "memberUrn").is_empty() {
        person["memberUrn"] = json!(urn);
        bump(&mut person);
        save(services.store, &person)?;
        services.live.notify("jobs");
    }
    Ok(Out::json(200, json!({ "person": text(&person, "id") })))
}

fn connections(services: &Services, body: &Value) -> Done {
    let map = object(body, &["people"], "The connections")?;
    let entries = map
        .get("people")
        .and_then(Value::as_array)
        .filter(|items| (1..=100).contains(&items.len()))
        .ok_or_else(|| bad("The connections: people needs 1 to 100 people."))?;
    let mut keys = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let label = format!("people.{index}");
        let person = object(entry, &["profileUrl"], &label)?;
        keys.push(profile_url(person, &label)?.key);
    }
    let _guard = write_lock();
    let mut waiting: Vec<Value> = jobs::owned_docs(services.store, "job_people", services.owner)
        .into_iter()
        .filter(|person| text(person, "status") == "invited")
        .filter(|person| {
            keys.contains(&text(person, "profileKey")) || keys.contains(&text(person, "memberUrn"))
        })
        .collect();
    waiting.sort_by(|left, right| {
        text(left, "createdAt")
            .cmp(&text(right, "createdAt"))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    let mut accepted = Vec::new();
    for mut person in waiting {
        let now = iso_now();
        person["status"] = json!("accepted");
        let mut times = person
            .get("times")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        times.insert("accepted".to_string(), json!(now));
        person["times"] = Value::Object(times);
        bump(&mut person);
        save(services.store, &person)?;
        super::job_accepts::forget_accept(services.store, services.owner, &person);
        jobs::maybe_make_draft(services.store, services.owner, &person, true, Map::new());
        accepted.push(text(&person, "id"));
    }
    if !accepted.is_empty() {
        services.live.notify("jobs");
    }
    Ok(Out::json(200, json!({ "accepted": accepted })))
}

fn cv(services: &Services) -> Done {
    let (name, bytes) =
        jobs::main_cv_pdf(services.store, services.owner).map_err(|error| Out::fail(404, error))?;
    Ok(Out {
        status: 200,
        content_type: "application/pdf".to_string(),
        disposition: format!(
            "attachment; filename*=UTF-8''{}",
            url_encode_component(&name)
        ),
        retry_after: String::new(),
        body: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockDecryptMut;

    const EXTENSION: &str = "abcdefghijklmnopabcdefghijklmnop";

    struct Env {
        store: Arc<Store>,
        live: Arc<Live>,
        runtime: Arc<RuntimeManager>,
        port: u16,
    }

    struct Paired {
        id: String,
        base: Vec<u8>,
        keys: Keys,
    }

    fn env() -> Env {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        Env {
            store,
            live,
            runtime,
            port: 41_000,
        }
    }

    fn owner_call(env: &Env, owner: &str, method: &str, path: &str) -> Reply {
        let query = HashMap::new();
        let ctx = Ctx {
            method,
            path,
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &env.store,
            live: &env.live,
            runtime: &env.runtime,
            owner,
        };
        crate::api::dispatch(&ctx)
    }

    fn fresh_code(env: &Env, owner: &str) -> String {
        let reply = owner_call(env, owner, "POST", "/api/jobs/helper/pairing");
        assert_eq!(reply.status, 200);
        text(&reply.body, "code").replace('-', "")
    }

    fn plain_request<'a>(env: &Env, path: &'a str, body: &'a [u8]) -> Incoming<'a> {
        let _ = env;
        Incoming {
            method: "POST",
            url: path,
            host: None,
            origin: None,
            fetch_site: None,
            helper: None,
            time: None,
            signature: None,
            peer: "127.0.0.1",
            peer_is_loopback: true,
            port: 41_000,
            body,
        }
    }

    fn pairing_call(env: &Env, owner: &str, step: &str, body: &Value) -> Reply {
        let bytes = body.to_string().into_bytes();
        let path = format!("/api/helper-pairing/{step}");
        let host = format!("127.0.0.1:{}", env.port);
        let mut request = plain_request(env, &path, &bytes);
        request.host = Some(&host);
        handle_helper(&env.store, &env.live, &env.runtime, owner, &request)
    }

    fn reply_json(reply: &Reply) -> Value {
        match &reply.raw {
            Some((bytes, _)) => serde_json::from_slice(bytes).unwrap_or(Value::Null),
            None => reply.body.clone(),
        }
    }

    fn nonce() -> String {
        base64url_encode(&secure_random_bytes::<32>().unwrap())
    }

    fn root_for(code: &str, client: &str, server: &str) -> [u8; 32] {
        let mut root = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(
            code.as_bytes(),
            format!("nod-helper-pairing\n{client}\n{server}").as_bytes(),
            PAIRING_ITERATIONS,
            &mut root,
        );
        root
    }

    fn attempt(env: &Env, owner: &str, code: &str, extension: &str) -> (Reply, Option<Paired>) {
        let client = nonce();
        let start = pairing_call(
            env,
            owner,
            "start",
            &json!({ "extensionId": extension, "clientNonce": client }),
        );
        if start.status != 200 {
            return (start, None);
        }
        let server = text(&reply_json(&start), "serverNonce");
        let root = root_for(code, &client, &server);
        let proof = mac_text(&labelled(&root, "proof"), &[extension, &client, &server]);
        let finish = pairing_call(
            env,
            owner,
            "finish",
            &json!({
                "extensionId": extension,
                "clientNonce": client,
                "serverNonce": server,
                "proof": proof
            }),
        );
        if finish.status != 200 {
            return (finish, None);
        }
        let sealed = reply_json(&finish);
        let (iv, data, mac) = (
            text(&sealed, "iv"),
            text(&sealed, "sealed"),
            text(&sealed, "mac"),
        );
        assert_eq!(
            mac,
            mac_text(&labelled(&root, "mac"), &[extension, &iv, &data])
        );
        let key = labelled(&root, "encrypt");
        let iv_bytes: [u8; 16] = base64_decode_array(&iv);
        let plain = cbc::Decryptor::<aes::Aes256>::new(&key.into(), &iv_bytes.into())
            .decrypt_padded_vec_mut::<Pkcs7>(&crate::util::base64_decode(&data).unwrap())
            .unwrap();
        let opened: Value = serde_json::from_slice(&plain).unwrap();
        let base = hex_decode(&sha256_hex(text(&opened, "token").as_bytes())).unwrap();
        (
            finish,
            Some(Paired {
                id: text(&opened, "id"),
                keys: helper_keys(&base),
                base,
            }),
        )
    }

    fn base64_decode_array(value: &str) -> [u8; 16] {
        crate::util::base64_decode(value)
            .unwrap()
            .try_into()
            .unwrap()
    }

    fn pair(env: &Env, owner: &str) -> Paired {
        let code = fresh_code(env, owner);
        let (reply, paired) = attempt(env, owner, &code, EXTENSION);
        assert_eq!(reply.status, 200, "{:?}", reply_json(&reply));
        paired.unwrap()
    }

    #[derive(Default)]
    struct Change {
        origin: Option<String>,
        host: Option<String>,
        time: Option<i64>,
        secret: Option<[u8; 32]>,
        signed_body: Option<String>,
        helper: Option<String>,
    }

    struct Answer {
        status: u16,
        genuine: bool,
        body: Value,
        raw: Vec<u8>,
        disposition: String,
        retry_after: String,
        signature: String,
    }

    fn send(
        env: &Env,
        owner: &str,
        paired: &Paired,
        route: &str,
        body: &Value,
        change: Change,
    ) -> Answer {
        let time = change.time.unwrap_or_else(now_ms).to_string();
        let host = change
            .host
            .clone()
            .unwrap_or_else(|| format!("127.0.0.1:{}", env.port));
        let url = format!("/api/helper/{route}");
        let context = ["nod-helper-request", "POST", &host, &url, &time].join("\n");
        let sealed = seal(&paired.keys.encrypt, body.to_string().as_bytes(), &context).unwrap();
        let hashed = sha256_hex(change.signed_body.as_deref().unwrap_or(&sealed).as_bytes());
        let key = change.secret.unwrap_or(paired.keys.mac);
        let signature = mac_text(&key, &[&context, &hashed]);
        let origin = change
            .origin
            .clone()
            .unwrap_or_else(|| format!("chrome-extension://{EXTENSION}"));
        let helper = change.helper.clone().unwrap_or_else(|| paired.id.clone());
        let request = Incoming {
            method: "POST",
            url: &url,
            host: Some(&host),
            origin: Some(&origin),
            fetch_site: None,
            helper: Some(&helper),
            time: Some(&time),
            signature: Some(&signature),
            peer: "127.0.0.1",
            peer_is_loopback: true,
            port: env.port,
            body: sealed.as_bytes(),
        };
        let reply = handle_helper(&env.store, &env.live, &env.runtime, owner, &request);
        let (raw, _) = reply.raw.clone().unwrap();
        let genuine = reply
            .extra_headers
            .iter()
            .find(|(name, _)| name == "x-nod-signature")
            .is_some_and(|(_, value)| {
                *value
                    == mac_text(
                        &paired.keys.mac,
                        &[
                            "nod-helper-response",
                            &signature,
                            &reply.status.to_string(),
                            &sha256_hex(&raw),
                        ],
                    )
            });
        if !genuine {
            return Answer {
                status: reply.status,
                genuine,
                body: serde_json::from_slice(&raw).unwrap_or(Value::Null),
                raw,
                disposition: String::new(),
                retry_after: String::new(),
                signature,
            };
        }
        let envelope: Value = serde_json::from_slice(&raw).unwrap();
        let opened = open(
            &paired.keys.encrypt,
            &envelope,
            &format!("nod-helper-response\n{signature}"),
        )
        .unwrap();
        let wrapper: Value = serde_json::from_slice(&opened).unwrap();
        let content = crate::util::base64_decode(&text(&wrapper, "body")).unwrap();
        Answer {
            status: reply.status,
            genuine,
            body: serde_json::from_slice(&content).unwrap_or(Value::Null),
            raw: content,
            disposition: text(&wrapper, "disposition"),
            retry_after: text(&wrapper, "retryAfter"),
            signature,
        }
    }

    fn page() -> Value {
        json!({ "slug": "helper-example", "name": "Helper Example Co" })
    }

    fn person(name: &str, key: &str) -> Value {
        json!({
            "profileUrl": format!("https://www.linkedin.com/in/{key}/"),
            "name": name,
            "headline": "Engineer"
        })
    }

    #[test]
    fn a_full_pairing_lets_the_helper_log_invites_accepts_and_the_cv() {
        let env = env();
        let owner = "owner-full";
        let paired = pair(&env, owner);
        let stored = env.store.setting(SETTING).unwrap();
        let dump = stored.to_string();
        assert!(dump.contains("sealedKey"));
        assert!(!dump.contains("tokenHash"));
        assert!(stored.get("pairing").is_none());
        let view = owner_call(&env, owner, "GET", "/api/jobs/helper");
        assert_eq!(view.body["helpers"][0]["extensionId"], json!(EXTENSION));
        assert_eq!(view.body["helpers"][0].get("tokenHash"), None);
        assert_eq!(view.body["helpers"][0].get("sealedKey"), None);
        assert_eq!(view.body["pairing"], Value::Null);

        let hello = send(&env, owner, &paired, "hello", &json!({}), Change::default());
        assert_eq!((hello.status, hello.genuine), (200, true));
        assert_eq!(hello.body, json!({ "ok": true }));

        let invited = send(
            &env,
            owner,
            &paired,
            "invites",
            &json!({ "company": page(), "people": [person("Sam Helper", "sam-helper"), person("Kim Helper", "kim-helper")] }),
            Change::default(),
        );
        assert_eq!(invited.status, 200, "{}", invited.body);
        assert_eq!(invited.body["saved"][0]["created"], json!(true));
        let again = send(
            &env,
            owner,
            &paired,
            "invites",
            &json!({ "company": page(), "people": [person("Sam Helper", "sam-helper")] }),
            Change::default(),
        );
        assert_eq!(again.body["saved"][0]["created"], json!(false));

        let company = send(&env, owner, &paired, "company", &page(), Change::default());
        assert_eq!(
            company.body["company"]["people"].as_array().unwrap().len(),
            2
        );
        assert!(company.body["company"].get("postings").is_none());
        assert_eq!(company.body["invites"]["today"], json!(2));

        let by_name = send(
            &env,
            owner,
            &paired,
            "company",
            &json!({ "name": "Helper Example" }),
            Change::default(),
        );
        assert!(by_name.body["company"].is_object());

        for name in ["Sam", "Dana"] {
            let at = crate::util::iso_now();
            crate::api::job_accepts::keep_accept(&env.store, owner, name, name, &at, &[]);
        }
        let accepted = send(
            &env,
            owner,
            &paired,
            "connections",
            &json!({ "people": [{ "profileUrl": "https://www.linkedin.com/in/sam-helper" }] }),
            Change::default(),
        );
        assert_eq!(accepted.body["accepted"].as_array().unwrap().len(), 1);
        let unmatched: Vec<Value> = crate::api::job_accepts::waiting(&env.store, owner)
            .iter()
            .map(|accept| accept["name"].clone())
            .collect();
        assert_eq!(unmatched, [json!("Dana")]);
        let listed = send(
            &env,
            owner,
            &paired,
            "accepted",
            &json!({}),
            Change::default(),
        );
        let people = listed.body["people"].as_array().unwrap();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0]["company"], json!("Helper Example Co"));
        assert!(people[0]["draftInfo"].get("raw").is_none());

        let member = "ACoAASyntheticMemberAAAA01";
        let tracked = send(
            &env,
            owner,
            &paired,
            "profile",
            &json!({ "profileUrl": "https://www.linkedin.com/in/kim-helper/", "memberUrn": member }),
            Change::default(),
        );
        assert!(tracked.body["person"].is_string());
        let stranger = send(
            &env,
            owner,
            &paired,
            "profile",
            &json!({ "profileUrl": "https://www.linkedin.com/in/nobody-here/", "memberUrn": "ACoAASyntheticMemberBBBB02" }),
            Change::default(),
        );
        assert_eq!(stranger.body["person"], Value::Null);

        let id = people[0]["id"].as_str().unwrap().to_string();
        let revision = people[0]["revision"].clone();
        let asked = send(
            &env,
            owner,
            &paired,
            &format!("people/{id}/status"),
            &json!({ "status": "asked", "revision": revision }),
            Change::default(),
        );
        assert_eq!(asked.body["status"], json!("asked"));
        let stale = send(
            &env,
            owner,
            &paired,
            &format!("people/{id}/status"),
            &json!({ "status": "replied", "revision": revision }),
            Change::default(),
        );
        assert_eq!(stale.status, 409);

        let no_cv = send(&env, owner, &paired, "cv", &json!({}), Change::default());
        assert_eq!(no_cv.status, 404);
        env.store.put_blob(b"%PDF-1.4 synthetic").unwrap();
        let blob = env.store.put_blob(b"%PDF-1.4 synthetic").unwrap();
        env.store
            .put("artifacts", &blob, &json!({ "id": blob, "owner": owner, "name": "cv.pdf", "mimeType": "application/pdf" }))
            .unwrap();
        env.store
            .put(
                "cvs",
                "cv-1",
                &json!({ "id": "cv-1", "owner": owner, "label": "Main", "isMain": true, "artifactId": blob, "markdown": "x", "revision": 0 }),
            )
            .unwrap();
        let cv = send(&env, owner, &paired, "cv", &json!({}), Change::default());
        assert_eq!(cv.status, 200);
        assert_eq!(cv.raw, b"%PDF-1.4 synthetic");
        assert!(cv.disposition.contains("cv.pdf"));
    }

    #[test]
    fn a_helper_chooses_openings_without_replacing_an_edited_message() {
        let env = env();
        let owner = "owner-openings";
        let paired = pair(&env, owner);
        let ask =
            |route: &str, body: Value| send(&env, owner, &paired, route, &body, Change::default());
        ask(
            "invites",
            json!({ "company": page(), "people": [person("Sam Helper", "sam-helper"), person("Kim Helper", "kim-helper")] }),
        );
        let company = ask("company", page()).body["company"].clone();
        assert_eq!(company["opening"], Value::Null);
        assert_eq!(company["openings"], json!([]));
        let id = text(&company, "id");
        let route = format!("companies/{id}/opening");

        let chosen = ask(
            &route,
            json!({ "opening": { "position": "Work Experience" } }),
        );
        assert_eq!(chosen.status, 200, "{}", chosen.body);
        for refused in [
            json!({ "opening": { "postingId": "x" } }),
            json!({ "opening": { "position": "https://jobs.example.test/apply" } }),
            json!({ "opening": { "position": "Analyst", "track": "Data" } }),
            json!({}),
        ] {
            assert_eq!(ask(&route, refused.clone()).status, 400, "{refused}");
        }
        let about = ask("company", page()).body["company"].clone();
        assert_eq!(about["opening"]["name"], json!("Work Experience"));
        let people = about["people"].as_array().unwrap();
        assert_eq!(people.len(), 2);
        for entry in people {
            assert_eq!(entry["opening"]["name"], json!("Work Experience"));
        }

        let sam = people
            .iter()
            .find(|entry| entry["name"] == json!("Sam Helper"))
            .unwrap();
        let sam_id = text(sam, "id");
        let status = format!("people/{sam_id}/status");
        let accepted = ask(
            &status,
            json!({ "status": "accepted", "revision": sam["revision"] }),
        );
        assert_eq!(accepted.status, 200, "{}", accepted.body);
        let mut stored = env.store.get("job_people", &sam_id).unwrap();
        stored["draft"] = json!("My own words about Work Experience.");
        stored["draftState"] = json!("edited");
        stored["draftEditedBy"] = json!("owner");
        env.store.put("job_people", &sam_id, &stored).unwrap();
        let other = ask(
            &status,
            json!({ "opening": { "position": "Data Intern see www.example.test" }, "revision": accepted.body["revision"] }),
        );
        assert_eq!(
            other.body["opening"]["name"],
            json!("Data Intern see"),
            "{}",
            other.body
        );
        assert_eq!(
            other.body["draftInfo"]["text"],
            json!("My own words about Work Experience.")
        );
        assert_eq!(other.body["draftInfo"]["otherPosition"], json!(true));
        let listed = ask("accepted", json!({}));
        assert!(listed.body["openings"][&id].is_array(), "{}", listed.body);

        let elsewhere = pair(&env, "owner-elsewhere");
        let taken = send(
            &env,
            "owner-elsewhere",
            &elsewhere,
            &route,
            &json!({ "opening": { "position": "Taken" } }),
            Change::default(),
        );
        assert_eq!(taken.status, 404, "{}", taken.body);
    }

    #[test]
    fn a_wrong_signature_stale_clock_or_foreign_origin_is_refused() {
        let env = env();
        let owner = "owner-signature";
        let paired = pair(&env, owner);
        let forged = send(
            &env,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change {
                secret: Some([7u8; 32]),
                ..Change::default()
            },
        );
        assert_eq!((forged.status, forged.genuine), (401, false));
        let swapped = send(
            &env,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change {
                signed_body: Some("{\"other\":true}".to_string()),
                ..Change::default()
            },
        );
        assert_eq!(swapped.status, 401);
        let stale = send(
            &env,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change {
                time: Some(now_ms() - 120_000),
                ..Change::default()
            },
        );
        assert_eq!(stale.status, 401);
        let site = send(
            &env,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change {
                origin: Some("https://www.linkedin.com".to_string()),
                ..Change::default()
            },
        );
        assert_eq!(site.status, 403);
        let other = send(
            &env,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change {
                origin: Some(format!("chrome-extension://{}", "b".repeat(32))),
                ..Change::default()
            },
        );
        assert_eq!(other.status, 401);
        let wrong_host = send(
            &env,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change {
                host: Some("localhost:41000".to_string()),
                ..Change::default()
            },
        );
        assert_eq!(wrong_host.status, 403);
        assert_eq!(
            send(&env, owner, &paired, "hello", &json!({}), Change::default()).status,
            200
        );
    }

    #[test]
    fn a_replayed_request_is_refused_the_second_time() {
        let env = env();
        let owner = "owner-replay";
        let paired = pair(&env, owner);
        let time = now_ms().to_string();
        let host = format!("127.0.0.1:{}", env.port);
        let url = "/api/helper/hello";
        let context = ["nod-helper-request", "POST", &host, url, &time].join("\n");
        let sealed = seal(&paired.keys.encrypt, b"{}", &context).unwrap();
        let signature = mac_text(
            &paired.keys.mac,
            &[&context, &sha256_hex(sealed.as_bytes())],
        );
        let origin = format!("chrome-extension://{EXTENSION}");
        let request = || Incoming {
            method: "POST",
            url,
            host: Some(&host),
            origin: Some(&origin),
            fetch_site: None,
            helper: Some(&paired.id),
            time: Some(&time),
            signature: Some(&signature),
            peer: "127.0.0.1",
            peer_is_loopback: true,
            port: env.port,
            body: sealed.as_bytes(),
        };
        let first = handle_helper(&env.store, &env.live, &env.runtime, owner, &request());
        let second = handle_helper(&env.store, &env.live, &env.runtime, owner, &request());
        assert_eq!((first.status, second.status), (200, 401));
    }

    #[test]
    fn a_revoked_helper_and_another_owner_are_refused() {
        let env = env();
        let paired = pair(&env, "owner-one");
        let before = send(
            &env,
            "owner-one",
            &paired,
            "company",
            &page(),
            Change::default(),
        );
        assert_eq!(before.status, 200);
        let foreign = send(
            &env,
            "owner-two",
            &paired,
            "hello",
            &json!({}),
            Change::default(),
        );
        assert_eq!(foreign.status, 401);
        let list = owner_call(&env, "owner-two", "GET", "/api/jobs/helper");
        assert_eq!(list.body["helpers"], json!([]));
        let denied = owner_call(
            &env,
            "owner-two",
            "POST",
            &format!("/api/jobs/helper/{}/revoke", paired.id),
        );
        assert_eq!(denied.status, 404);
        let revoked = owner_call(
            &env,
            "owner-one",
            "POST",
            &format!("/api/jobs/helper/{}/revoke", paired.id),
        );
        assert_eq!(revoked.status, 200);
        let after = send(
            &env,
            "owner-one",
            &paired,
            "hello",
            &json!({}),
            Change::default(),
        );
        assert_eq!(after.status, 401);
    }

    #[test]
    fn a_wrong_code_runs_out_of_tries_and_a_browser_cannot_pair() {
        let env = env();
        let owner = "owner-tries";
        let code = fresh_code(&env, owner);
        let mut last = 0;
        for _ in 0..PAIRING_TRIES {
            let (reply, paired) = attempt(&env, owner, "WRONGCODE", EXTENSION);
            assert!(paired.is_none());
            last = reply.status;
        }
        assert_eq!(last, 403);
        let (spent, _) = attempt(&env, owner, &code, EXTENSION);
        assert_eq!(spent.status, 410);

        let fresh = fresh_code(&env, owner);
        let bytes = json!({ "extensionId": EXTENSION, "clientNonce": nonce() })
            .to_string()
            .into_bytes();
        let host = format!("127.0.0.1:{}", env.port);
        let origin = format!("chrome-extension://{EXTENSION}");
        let mut request = plain_request(&env, "/api/helper-pairing/start", &bytes);
        request.host = Some(&host);
        request.origin = Some(&origin);
        let browser = handle_helper(&env.store, &env.live, &env.runtime, owner, &request);
        assert_eq!(browser.status, 403);
        let (paired_reply, paired) = attempt(&env, owner, &fresh, EXTENSION);
        assert_eq!(paired_reply.status, 200);
        assert!(paired.is_some());
        let reused = attempt(&env, owner, &fresh, EXTENSION).0;
        assert_eq!(reused.status, 410);
    }

    #[test]
    fn an_old_plain_text_pairing_record_is_removed_and_the_code_is_never_saved() {
        let env = env();
        let owner = "owner-migrate";
        env.store.set_setting(
            SETTING,
            &json!({
                "helpers": [],
                "pairing": { "code": "ABCD-EFGH", "expiresAt": "2099-01-01T00:00:00.000Z" }
            }),
        );
        let view = owner_call(&env, owner, "GET", "/api/jobs/helper");
        assert_eq!(view.body["pairing"], Value::Null);
        assert!(
            !env.store
                .setting(SETTING)
                .unwrap()
                .to_string()
                .contains("ABCD")
        );
        let code = fresh_code(&env, owner);
        assert!(
            !env.store
                .setting(SETTING)
                .unwrap()
                .to_string()
                .contains(&code)
        );
        let waiting = owner_call(&env, owner, "GET", "/api/jobs/helper");
        assert!(waiting.body["pairing"]["expiresAt"].is_string());
        let cancelled = owner_call(&env, owner, "DELETE", "/api/jobs/helper/pairing");
        assert_eq!(cancelled.status, 200);
        let (late, _) = attempt(&env, owner, &code, EXTENSION);
        assert_eq!(late.status, 410);
    }

    #[test]
    fn helper_text_never_counts_as_owner_words_and_unknown_fields_are_refused() {
        let env = env();
        let owner = "owner-untrusted";
        let paired = pair(&env, owner);
        let extra = send(
            &env,
            owner,
            &paired,
            "invites",
            &json!({ "company": page(), "people": [person("Sam Helper", "sam-helper")], "approve": true }),
            Change::default(),
        );
        assert_eq!(extra.status, 400);
        let member_link = send(
            &env,
            owner,
            &paired,
            "invites",
            &json!({ "company": page(), "people": [{ "profileUrl": "https://evil.example/in/sam-helper/", "name": "Sam" }] }),
            Change::default(),
        );
        assert_eq!(member_link.status, 400);
        let id = uuid();
        let none = send(
            &env,
            owner,
            &paired,
            &format!("people/{id}/status"),
            &json!({ "status": "asked", "revision": 0 }),
            Change::default(),
        );
        assert_eq!(none.status, 404);
        assert_eq!(none.signature.len(), 43);
        assert_eq!(none.retry_after, "");
        assert!(env.store.all("approvals").is_empty());
    }

    fn company_fixture(env: &Env, owner: &str, name: &str) -> String {
        let id = uuid();
        env.store
            .put(
                "job_companies",
                &id,
                &json!({ "id": id, "owner": owner, "name": name, "key": name.to_lowercase(), "status": "auto", "revision": 1, "updatedAt": iso_now() }),
            )
            .unwrap();
        let posting = uuid();
        env.store
            .put(
                "job_postings",
                &posting,
                &json!({ "id": posting, "owner": owner, "companyId": id, "status": "new", "title": "Engineer" }),
            )
            .unwrap();
        id
    }

    fn no_luck_route(id: &str) -> String {
        format!("companies/{id}/no-luck")
    }

    fn legacy_row(env: &Env, paired: &Paired) {
        let mut state = env.store.setting(SETTING).unwrap();
        for helper in state["helpers"].as_array_mut().unwrap() {
            if text(helper, "id") == paired.id {
                helper.as_object_mut().unwrap().remove("sealedKey");
                helper["tokenHash"] = json!(crate::util::hex_encode(&paired.base));
            }
        }
        env.store.set_setting(SETTING, &state);
    }

    #[test]
    fn a_database_row_alone_cannot_sign_helper_requests() {
        let first = env();
        let owner = "owner-row";
        let paired = pair(&first, owner);
        let stored = first.store.setting(SETTING).unwrap();
        let dump = stored.to_string();
        assert!(!dump.contains(&crate::util::hex_encode(&paired.base)));
        assert!(!dump.contains(&base64url_encode(&paired.base)));
        assert!(!dump.contains("tokenHash"));
        let hello = send(
            &first,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change::default(),
        );
        assert_eq!((hello.status, hello.genuine), (200, true));

        let directory = std::env::temp_dir().join(format!("nod-helper-copy-{}", uuid()));
        let copy = Env {
            store: Arc::new(Store::open_at(directory.clone()).expect("store")),
            live: Arc::clone(&first.live),
            runtime: Arc::clone(&first.runtime),
            port: first.port,
        };
        copy.store.set_setting(SETTING, &stored);
        let refused = send(
            &copy,
            owner,
            &paired,
            "hello",
            &json!({}),
            Change::default(),
        );
        assert_eq!((refused.status, refused.genuine), (401, false));
        assert!(
            text(&refused.body, "error").contains("cannot be opened with the helper key file"),
            "{}",
            refused.body
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn existing_pairings_keep_working_after_the_key_moves_out_of_the_row() {
        let env = env();
        let owner = "owner-legacy-key";
        let paired = pair(&env, owner);
        legacy_row(&env, &paired);
        let listed = owner_call(&env, owner, "GET", "/api/jobs/helper");
        assert_eq!(listed.status, 200);
        let migrated = env.store.setting(SETTING).unwrap().to_string();
        assert!(migrated.contains("sealedKey"));
        assert!(!migrated.contains("tokenHash"));
        assert!(!migrated.contains(&crate::util::hex_encode(&paired.base)));

        legacy_row(&env, &paired);
        let hello = send(&env, owner, &paired, "hello", &json!({}), Change::default());
        assert_eq!((hello.status, hello.genuine), (200, true));
        let after = env.store.setting(SETTING).unwrap().to_string();
        assert!(after.contains("sealedKey"));
        assert!(!after.contains("tokenHash"));
        let again = send(&env, owner, &paired, "hello", &json!({}), Change::default());
        assert_eq!((again.status, again.genuine), (200, true));
    }

    #[test]
    fn the_helper_no_luck_tick_marks_the_company_but_starts_a_chat_only_under_the_apply_rule() {
        let env = env();
        let owner = crate::api::OWNER;
        let paired = pair(&env, owner);
        env.store.set_setting(
            "job_profile",
            &json!({ "profile": { "applyLimits": { "daily": 10, "perCompany": 2 } }, "revision": 1 }),
        );
        let first = company_fixture(&env, owner, "Tick Alpha");
        let route = no_luck_route(&first);

        let extra = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": true, "note": "apply to everything" }),
            Change::default(),
        );
        assert_eq!(extra.status, 400, "{}", extra.body);

        let uncovered = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": true }),
            Change::default(),
        );
        assert_eq!(uncovered.status, 200, "{}", uncovered.body);
        assert_eq!(uncovered.body["company"]["noLuck"]["by"], json!("helper"));
        assert_eq!(uncovered.body["company"]["noLuck"]["value"], json!(true));
        assert_eq!(uncovered.body["apply"]["state"], json!("refused"));
        assert!(
            text(&uncovered.body["apply"], "reason").contains("rules or schedule instructions")
        );
        assert!(env.store.all("tasks").is_empty());
        assert!(env.store.all("turns").is_empty());
        let status = crate::api::job_apply::auto_status(&env.store);
        assert_eq!(status["state"], json!("refused"));

        env.store.update_setting(
            "preferences",
            &json!({ "rules": "When a company is marked no luck, apply to its matching jobs. Ask me before the final Submit.", "proactivePaused": true }),
        );
        let paused = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": true }),
            Change::default(),
        );
        assert_eq!(paused.body["apply"]["state"], json!("refused"));
        assert!(text(&paused.body["apply"], "reason").contains("paused"));
        assert!(env.store.all("tasks").is_empty());

        env.store
            .update_setting("preferences", &json!({ "proactivePaused": false }));
        let started = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": true }),
            Change::default(),
        );
        assert_eq!(
            started.body["apply"]["state"],
            json!("started"),
            "{}",
            started.body
        );
        let stored = env.store.get("job_companies", &first).unwrap();
        assert_eq!(stored["applyBy"], json!("rule"));
        let task = env
            .store
            .get("tasks", &text(&stored, "applySessionId"))
            .unwrap();
        let brief = text(&task, "brief");
        assert!(brief.contains("nobody asked for it in chat"));
        assert!(!brief.contains("Ask me before you submit"));
        let again = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": true }),
            Change::default(),
        );
        assert_eq!(again.body["apply"]["state"], json!("reused"));
        assert_eq!(env.store.all("tasks").len(), 1);

        let mut started_count = 1;
        for index in 0..6 {
            let company = company_fixture(&env, owner, &format!("Tick Beta {index}"));
            let answer = send(
                &env,
                owner,
                &paired,
                &no_luck_route(&company),
                &json!({ "noLuck": true }),
                Change::default(),
            );
            assert_eq!(answer.status, 200, "{}", answer.body);
            if text(&answer.body["apply"], "state") == "started" {
                started_count += 1;
            } else {
                assert_eq!(answer.body["apply"]["state"], json!("refused"));
                assert!(
                    text(&answer.body["apply"], "reason").contains("this helper already started")
                );
                assert_eq!(answer.body["company"]["noLuck"]["value"], json!(true));
            }
        }
        assert_eq!(started_count, DAILY_APPLY_CHATS);
        assert_eq!(env.store.all("tasks").len(), DAILY_APPLY_CHATS);
    }

    #[test]
    fn the_helper_no_luck_choice_is_checked_owner_scoped_and_needs_a_revision_to_undo() {
        let env = env();
        let owner = "owner-no-luck";
        let paired = pair(&env, owner);
        let company = company_fixture(&env, owner, "Scoped Co");
        let foreign = company_fixture(&env, "owner-someone-else", "Foreign Co");
        let route = no_luck_route(&company);

        let missing = send(
            &env,
            owner,
            &paired,
            &no_luck_route(&foreign),
            &json!({ "noLuck": true }),
            Change::default(),
        );
        assert_eq!(missing.status, 404);
        assert_eq!(
            env.store.get("job_companies", &foreign).unwrap()["status"],
            json!("auto")
        );
        let malformed = send(
            &env,
            owner,
            &paired,
            "companies/not-an-id/no-luck",
            &json!({ "noLuck": true }),
            Change::default(),
        );
        assert_eq!(malformed.status, 400);
        let text_choice = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": "yes" }),
            Change::default(),
        );
        assert_eq!(text_choice.status, 400);

        let marked = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": true }),
            Change::default(),
        );
        assert_eq!(marked.status, 200, "{}", marked.body);
        assert_eq!(marked.body["apply"]["state"], json!("refused"));
        let revision = marked.body["company"]["revision"].clone();

        let no_revision = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": false }),
            Change::default(),
        );
        assert_eq!(no_revision.status, 400);
        let stale = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": false, "revision": 0 }),
            Change::default(),
        );
        assert_eq!(stale.status, 409);
        let undone = send(
            &env,
            owner,
            &paired,
            &route,
            &json!({ "noLuck": null, "revision": revision }),
            Change::default(),
        );
        assert_eq!(undone.status, 200, "{}", undone.body);
        assert_eq!(undone.body["apply"], Value::Null);
        assert_eq!(
            env.store.get("job_companies", &company).unwrap()["status"],
            json!("auto")
        );
    }
}
