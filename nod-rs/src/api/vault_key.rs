use crate::db::Store;
use crate::util::{base64_decode, base64_encode, iso_now, secure_random_bytes};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::sync::RwLock;

pub const KEY_VARIABLE: &str = "NOD_VAULT_KEY";
pub const NEW_KEY_VARIABLE: &str = "NOD_NEW_VAULT_KEY";

const PREFIX: &str = "nod:v1:k";
const AAD_LABEL: &str = "nod-vault-v1";
const SEPARATOR: char = '\u{1f}';
const CHECK_TEXT: &str = "nod-vault-check";
const CHECK_PLACE: &str = "vault_key";
const RECORD: &str = "vault_key";
const SEALED_PATTERN: &str = "%nod:v1:k%";
const NONCE_BYTES: usize = 12;

pub const MODELS: &str = "settings/models";
pub const SIGN_INS: &str = "settings/model_sign_ins";
pub const REQUEST_KEY: &str = "settings/vault_request_key";
pub const REQUEST_KEY_FIELD: &str = "value";

const SECRET_FIELDS: &[(&str, &[&str])] = &[
    (
        "vault_entries",
        &[
            "ciphertext",
            "passwordEnc",
            "authenticatorEnc",
            "cardNumberEnc",
        ],
    ),
    ("credential_account_selections", &["ciphertext"]),
    ("apps", &["tokenEnc"]),
    ("app_discovery_grants", &["grantEnc"]),
    (MODELS, &["keyEnc"]),
    (SIGN_INS, &["oauthEnc"]),
    ("settings/composio_proxy_identity", &["seedEnc"]),
    ("settings/phone", &["keyEnc"]),
    (
        "settings/channel_telegram",
        &["tokenEnc", "webhookSecretEnc"],
    ),
    (
        "settings/channel_whatsapp",
        &["accessTokenEnc", "appSecretEnc", "verifyTokenEnc"],
    ),
    (REQUEST_KEY, &[REQUEST_KEY_FIELD]),
];

const PLAIN_PATTERNS: &[&str] = &["%Enc\"%", "%\"ciphertext\"%"];

const INVALID_KEY: &str = "NOD_VAULT_KEY must be 32 random bytes written as base64, for example the output of: openssl rand -base64 32";

#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl std::fmt::Debug for Key {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Key(..)")
    }
}

#[derive(Debug)]
pub struct Ready {
    key: Key,
    version: u32,
}

static ACTIVE: RwLock<Option<Ready>> = RwLock::new(None);

pub fn parse_key(text: &str) -> Result<Key, String> {
    let bytes = base64_decode(text.trim()).ok_or_else(|| INVALID_KEY.to_string())?;
    let key: [u8; 32] = bytes.try_into().map_err(|_| INVALID_KEY.to_string())?;
    Ok(Key(key))
}

pub fn is_sealed(value: &str) -> bool {
    value.starts_with(PREFIX)
}

pub fn place(collection: &str, id: &str, field: &str) -> String {
    format!("{collection}{SEPARATOR}{id}{SEPARATOR}{field}")
}

fn secret_fields(collection: &str) -> Option<&'static [&'static str]> {
    SECRET_FIELDS
        .iter()
        .find(|(name, _)| *name == collection)
        .map(|(_, fields)| *fields)
}

pub fn registered(place: &str) -> Result<(), String> {
    let mut parts = place.split(SEPARATOR);
    let (collection, _, field) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    if secret_fields(collection).is_some_and(|fields| fields.contains(&field)) {
        Ok(())
    } else {
        Err(format!(
            "{field} in {collection} is not a registered place for a saved secret. Add it to the secret fields in vault_key.rs so it is sealed, bound to its record and rotated."
        ))
    }
}

fn aad(place: &str) -> Vec<u8> {
    format!("{AAD_LABEL}{SEPARATOR}{place}").into_bytes()
}

pub fn seal_with(key: &Key, version: u32, place: &str, plain: &str) -> Result<String, String> {
    let nonce = secure_random_bytes::<NONCE_BYTES>()
        .map_err(|_| "Nod could not get random bytes to seal a saved secret.".to_string())?;
    let sealed = Aes256Gcm::new((&key.0).into())
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plain.as_bytes(),
                aad: &aad(place),
            },
        )
        .map_err(|_| "Nod could not seal a saved secret.".to_string())?;
    let mut bytes = nonce.to_vec();
    bytes.extend_from_slice(&sealed);
    Ok(format!("{PREFIX}{version}:{}", base64_encode(&bytes)))
}

pub fn open_with(key: &Key, place: &str, sealed: &str) -> Result<String, String> {
    let unreadable = || "A saved secret could not be opened with NOD_VAULT_KEY.".to_string();
    let rest = sealed.strip_prefix(PREFIX).ok_or_else(unreadable)?;
    let (version, body) = rest.split_once(':').ok_or_else(unreadable)?;
    version.parse::<u32>().map_err(|_| unreadable())?;
    let bytes = base64_decode(body).ok_or_else(unreadable)?;
    if bytes.len() < NONCE_BYTES + 16 {
        return Err(unreadable());
    }
    let (nonce, data) = bytes.split_at(NONCE_BYTES);
    let plain = Aes256Gcm::new((&key.0).into())
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: data,
                aad: &aad(place),
            },
        )
        .map_err(|_| unreadable())?;
    String::from_utf8(plain).map_err(|_| unreadable())
}

fn active() -> std::sync::RwLockReadGuard<'static, Option<Ready>> {
    ACTIVE
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg_attr(windows, allow(dead_code))]
pub fn seal(place: &str, plain: &str) -> Result<String, String> {
    registered(place)?;
    match active().as_ref() {
        Some(ready) => seal_with(&ready.key, ready.version, place, plain),
        None => Ok(plain.to_string()),
    }
}

#[cfg_attr(windows, allow(dead_code))]
pub fn open(place: &str, value: &str) -> Result<String, String> {
    if !is_sealed(value) {
        return Ok(value.to_string());
    }
    match active().as_ref() {
        Some(ready) => open_with(&ready.key, place, value),
        None => Err(format!(
            "A saved secret is sealed, and {KEY_VARIABLE} is not set."
        )),
    }
}

fn record_version(record: &Value) -> u32 {
    record
        .get("version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .unwrap_or(1)
}

fn check_of(key: &Key, version: u32) -> Result<String, String> {
    seal_with(key, version, CHECK_PLACE, CHECK_TEXT)
}

fn record_for(key: &Key, version: u32) -> Result<Value, String> {
    Ok(json!({ "version": version, "check": check_of(key, version)?, "sealedAt": iso_now() }))
}

fn verified(key: &Key, record: &Value) -> Result<u32, String> {
    let version = record_version(record);
    let check = record
        .get("check")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if open_with(key, CHECK_PLACE, check).as_deref() == Ok(CHECK_TEXT) {
        Ok(version)
    } else {
        Err(format!(
            "{KEY_VARIABLE} is not the key that sealed this server's saved secrets (key version {version}). Set the original key and start again. To change the key on purpose, stop the server, set {KEY_VARIABLE} to the old key and {NEW_KEY_VARIABLE} to the new one, and run: nod --rotate-vault-key. Nod changed nothing."
        ))
    }
}

fn missing_key(record: &Value) -> String {
    let version = record_version(record);
    format!(
        "{KEY_VARIABLE} is not set, but this server's saved secrets (logins, cards, model keys, app grants and channel tokens) are sealed with it (key version {version}). Set {KEY_VARIABLE} to the key they were sealed with and start again. Nod changed nothing."
    )
}

pub fn prepare(store: &Store, configured: Option<&str>) -> Result<Option<Ready>, String> {
    let key = configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(parse_key)
        .transpose()?;
    let record = store.try_setting(RECORD)?;
    match (key, record) {
        (None, None) => Ok(None),
        (None, Some(record)) => Err(missing_key(&record)),
        (Some(key), Some(record)) => {
            let version = verified(&key, &record)?;
            Ok(Some(Ready { key, version }))
        }
        (Some(key), None) => {
            seal_existing(store, &key)?;
            Ok(Some(Ready { key, version: 1 }))
        }
    }
}

pub fn install(store: &Store) -> Result<(), String> {
    if cfg!(windows) {
        return Ok(());
    }
    let configured = std::env::var(KEY_VARIABLE).ok();
    let ready = prepare(store, configured.as_deref())?;
    *ACTIVE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = ready;
    Ok(())
}

type Visit<'a> = dyn FnMut(&str, &mut String) -> Result<bool, String> + 'a;

fn visit_fields(
    collection: &str,
    id: &str,
    object: &mut Map<String, Value>,
    visit: &mut Visit,
) -> Result<bool, String> {
    let mut changed = false;
    for field in secret_fields(collection).unwrap_or_default() {
        if let Some(Value::String(text)) = object.get_mut(*field) {
            changed |= visit(&place(collection, id, field), text)?;
        }
    }
    Ok(changed)
}

fn walk_secrets(
    collection: &str,
    id: &str,
    body: &mut Value,
    visit: &mut Visit,
) -> Result<bool, String> {
    if collection == REQUEST_KEY {
        return match body {
            Value::String(text) => visit(&place(collection, "", REQUEST_KEY_FIELD), text),
            _ => Ok(false),
        };
    }
    if collection == MODELS || collection == SIGN_INS {
        let mut changed = false;
        if let Some(connections) = body.get_mut("connections").and_then(Value::as_array_mut) {
            for connection in connections {
                if let Some(object) = connection.as_object_mut() {
                    let own = object
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    changed |= visit_fields(collection, &own, object, visit)?;
                }
            }
        }
        return Ok(changed);
    }
    match body.as_object_mut() {
        Some(object) => visit_fields(collection, id, object, visit),
        None => Ok(false),
    }
}

fn plain_secret(text: &str) -> bool {
    !text.is_empty() && !is_sealed(text) && !text.starts_with("dpapi:")
}

struct Sealed {
    place: String,
    plain: String,
    sealed: String,
}

fn describe(place: &str) -> String {
    place.replace(SEPARATOR, "/")
}

fn verify_sealed(key: &Key, entries: &[Sealed]) -> Result<(), String> {
    for entry in entries {
        match open_with(key, &entry.place, &entry.sealed) {
            Ok(opened) if opened == entry.plain => {}
            Ok(_) => {
                return Err(format!(
                    "A secret in {} opened to a different value than the one Nod sealed. Nod changed nothing.",
                    describe(&entry.place)
                ));
            }
            Err(error) => {
                return Err(format!(
                    "A secret in {} could not be opened again after sealing: {error} Nod changed nothing.",
                    describe(&entry.place)
                ));
            }
        }
    }
    Ok(())
}

fn seal_existing(store: &Store, key: &Key) -> Result<(), String> {
    let entries: RefCell<Vec<Sealed>> = RefCell::new(Vec::new());
    let record = record_for(key, 1)?;
    let sealed = store.rewrite_json(
        PLAIN_PATTERNS,
        (RECORD, &record),
        |collection, id, body| {
            walk_secrets(collection, id, body, &mut |place, text| {
                if is_sealed(text) {
                    open_with(key, place, text).map_err(|_| {
                        format!("{KEY_VARIABLE} cannot open a value already sealed in {}. Nod changed nothing.", describe(place))
                    })?;
                    return Ok(false);
                }
                if !plain_secret(text) {
                    return Ok(false);
                }
                let sealed = seal_with(key, 1, place, text)?;
                entries.borrow_mut().push(Sealed {
                    place: place.to_string(),
                    plain: std::mem::replace(text, sealed.clone()),
                    sealed,
                });
                Ok(true)
            })
        },
        || verify_sealed(key, &entries.borrow()),
    )?;
    if sealed > 0 {
        eprintln!(
            "[Vault] Sealed the saved secrets in {sealed} records with {KEY_VARIABLE} (key version 1). Every sealed value was opened again and matched its source before the change was saved. Database backups taken before this start still hold the plain values."
        );
    }
    Ok(())
}

pub fn rotate(store: &Store, old: &str, new: &str) -> Result<usize, String> {
    let old = parse_key(old)?;
    let new =
        parse_key(new.trim()).map_err(|_| INVALID_KEY.replace(KEY_VARIABLE, NEW_KEY_VARIABLE))?;
    if old == new {
        return Err(format!(
            "{NEW_KEY_VARIABLE} must be a different key from {KEY_VARIABLE}."
        ));
    }
    let Some(record) = store.try_setting(RECORD)? else {
        return Err(format!(
            "No saved secret is sealed yet, so there is nothing to rotate. Start the server once with {KEY_VARIABLE} set; it seals the saved secrets at that start."
        ));
    };
    let version = verified(&old, &record)? + 1;
    let next = record_for(&new, version)?;
    store.rewrite_json(
        &[SEALED_PATTERN],
        (RECORD, &next),
        |collection, id, body| {
            walk_secrets(collection, id, body, &mut |place, text| {
                if !is_sealed(text) {
                    return Ok(false);
                }
                let plain = open_with(&old, place, text).map_err(|_| {
                    format!("A saved secret in {} could not be opened with {KEY_VARIABLE}. Nod changed nothing.", describe(place))
                })?;
                *text = seal_with(&new, version, place, &plain)?;
                Ok(true)
            })
        },
        || Ok(()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::uuid;
    use std::path::PathBuf;

    const KEY_A: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const KEY_B: &str = "Hx4dHBsaGRgXFhUUExIREA8ODQwLCgkIBwYFBAMCAQA=";
    const TELEGRAM: &str = "settings/channel_telegram";

    fn key(text: &str) -> Key {
        parse_key(text).unwrap()
    }

    fn token_place() -> String {
        place(TELEGRAM, "", "tokenEnc")
    }

    #[test]
    fn a_sealed_secret_opens_only_with_its_key_and_uses_a_fresh_nonce_each_time() {
        let a = key(KEY_A);
        let at = token_place();
        let first = seal_with(&a, 3, &at, "synthetic-secret").unwrap();
        let second = seal_with(&a, 3, &at, "synthetic-secret").unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with("nod:v1:k3:"));
        assert!(!first.contains("synthetic-secret"));
        assert_eq!(open_with(&a, &at, &first).unwrap(), "synthetic-secret");
        assert!(open_with(&key(KEY_B), &at, &first).is_err());
        let mut tampered = first.clone();
        tampered.pop();
        tampered.push(if first.ends_with('A') { 'B' } else { 'A' });
        assert!(open_with(&a, &at, &tampered).is_err());
        assert!(open_with(&a, &at, "nod:v1:k3:").is_err());
        assert!(open_with(&a, &at, "plain").is_err());
    }

    #[test]
    fn a_sealed_value_opens_only_in_the_collection_record_and_field_that_sealed_it() {
        let a = key(KEY_A);
        let sealed =
            seal_with(&a, 1, &place("vault_entries", "one", "ciphertext"), "login").unwrap();
        for moved in [
            place("vault_entries", "two", "ciphertext"),
            place("vault_entries", "one", "passwordEnc"),
            place("credential_account_selections", "one", "ciphertext"),
            place("apps", "one", "tokenEnc"),
        ] {
            assert!(open_with(&a, &moved, &sealed).is_err(), "{moved:?}");
        }
        assert_eq!(
            open_with(&a, &place("vault_entries", "one", "ciphertext"), &sealed).unwrap(),
            "login"
        );
    }

    #[test]
    fn only_registered_secret_places_can_be_sealed() {
        assert!(registered(&place("vault_entries", "one", "ciphertext")).is_ok());
        assert!(registered(&place(MODELS, "c", "keyEnc")).is_ok());
        assert!(registered(&place("messages", "one", "bodyEnc")).is_err());
        assert!(registered(&place("vault_entries", "one", "label")).is_err());
        assert!(seal(&place("messages", "one", "bodyEnc"), "x").is_err());
    }

    #[test]
    fn a_key_must_be_exactly_thirty_two_bytes_of_base64() {
        for bad in [
            "",
            "short",
            "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8",
            "!!!!",
        ] {
            assert!(parse_key(bad).is_err(), "{bad}");
        }
        assert!(format!("{:?}", key(KEY_A)).find("AAEC").is_none());
    }

    #[test]
    fn a_value_without_the_prefix_passes_through_so_older_data_still_reads() {
        let at = token_place();
        assert_eq!(
            open(&at, "legacy-plain-token").unwrap(),
            "legacy-plain-token"
        );
        assert_eq!(
            seal(&at, "legacy-plain-token").unwrap(),
            "legacy-plain-token"
        );
        assert!(open(&at, "nod:v1:k1:AAAA").is_err());
    }

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch_store() -> (Store, Scratch) {
        let folder = std::env::temp_dir().join(format!("nod-vault-test-{}", uuid()));
        std::fs::create_dir_all(&folder).unwrap();
        (Store::open_at(folder.clone()).unwrap(), Scratch(folder))
    }

    fn secrets_store() -> (Store, Scratch) {
        let (store, scratch) = scratch_store();
        store.set_setting(
            "channel_telegram",
            &json!({ "id": "tg", "tokenEnc": "123:plain-token", "note": "tokenEnc" }),
        );
        store
            .put(
                "vault_entries",
                "v1",
                &json!({ "id": "v1", "passwordEnc": "dpapi:00ff", "ciphertext": "{\"username\":\"u\"}", "emptyEnc": "" }),
            )
            .unwrap();
        store.set_setting(
            "models",
            &json!({ "connections": [{ "id": "c", "keyEnc": "sk-model" }] }),
        );
        store.set_setting("vault_request_key", &json!("request-key-plain"));
        (store, scratch)
    }

    fn telegram_token(store: &Store) -> String {
        store.setting("channel_telegram").unwrap()["tokenEnc"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn the_first_start_with_a_key_seals_every_plain_secret_once_and_writes_no_plain_copy() {
        let (store, _scratch) = secrets_store();
        let ready = prepare(&store, Some(KEY_A)).unwrap().unwrap();
        assert_eq!(ready.version, 1);
        let a = key(KEY_A);
        let token = telegram_token(&store);
        assert!(is_sealed(&token));
        assert_eq!(
            open_with(&a, &token_place(), &token).unwrap(),
            "123:plain-token"
        );
        let entry = store.get("vault_entries", "v1").unwrap();
        assert_eq!(entry["passwordEnc"], json!("dpapi:00ff"));
        assert_eq!(entry["emptyEnc"], json!(""));
        assert_eq!(
            open_with(
                &a,
                &place("vault_entries", "v1", "ciphertext"),
                entry["ciphertext"].as_str().unwrap()
            )
            .unwrap(),
            "{\"username\":\"u\"}"
        );
        assert_eq!(
            store.setting("channel_telegram").unwrap()["note"],
            json!("tokenEnc")
        );
        let models = store.setting("models").unwrap();
        assert_eq!(
            open_with(
                &a,
                &place(MODELS, "c", "keyEnc"),
                models["connections"][0]["keyEnc"].as_str().unwrap()
            )
            .unwrap(),
            "sk-model"
        );
        let request = store.setting("vault_request_key").unwrap();
        assert_eq!(
            open_with(
                &a,
                &place(REQUEST_KEY, "", REQUEST_KEY_FIELD),
                request.as_str().unwrap()
            )
            .unwrap(),
            "request-key-plain"
        );
        assert!(!store.directory.join("vault").exists());
        let again = prepare(&store, Some(KEY_A)).unwrap().unwrap();
        assert_eq!(again.version, 1);
        assert_eq!(telegram_token(&store), token);
    }

    #[test]
    fn a_missing_or_wrong_key_stops_the_start_and_changes_nothing() {
        let (store, _scratch) = secrets_store();
        prepare(&store, Some(KEY_A)).unwrap();
        let sealed = store.setting("channel_telegram").unwrap();
        let missing = prepare(&store, None).unwrap_err();
        assert!(missing.contains("NOD_VAULT_KEY is not set"), "{missing}");
        let wrong = prepare(&store, Some(KEY_B)).unwrap_err();
        assert!(wrong.contains("not the key that sealed"), "{wrong}");
        for message in [&missing, &wrong] {
            assert!(!message.contains(KEY_A) && !message.contains(KEY_B));
            assert!(!message.contains("plain-token"));
        }
        assert!(prepare(&store, Some("nonsense")).is_err());
        assert_eq!(store.setting("channel_telegram").unwrap(), sealed);
    }

    #[test]
    fn sealed_values_without_a_key_record_are_checked_against_the_key_before_one_is_written() {
        let (store, _scratch) = scratch_store();
        let a = key(KEY_A);
        let sealed = seal_with(&a, 1, &token_place(), "synthetic").unwrap();
        store.set_setting("channel_telegram", &json!({ "tokenEnc": sealed }));
        assert!(prepare(&store, Some(KEY_A)).is_ok());
        let (other, _scratch_other) = scratch_store();
        other.set_setting("channel_telegram", &json!({ "tokenEnc": sealed }));
        let error = prepare(&other, Some(KEY_B)).unwrap_err();
        assert!(error.contains("cannot open"), "{error}");
        assert!(other.setting(RECORD).is_none());
    }

    #[test]
    fn a_secret_moved_to_another_record_stops_the_start_instead_of_opening() {
        let (store, _scratch) = scratch_store();
        let a = key(KEY_A);
        let sealed =
            seal_with(&a, 1, &place("vault_entries", "one", "ciphertext"), "login").unwrap();
        store
            .put(
                "vault_entries",
                "two",
                &json!({ "id": "two", "ciphertext": sealed }),
            )
            .unwrap();
        let error = prepare(&store, Some(KEY_A)).unwrap_err();
        assert!(error.contains("cannot open"), "{error}");
        assert!(store.setting(RECORD).is_none());
    }

    #[test]
    fn a_server_with_nothing_to_protect_and_no_key_starts_as_before() {
        let (store, _scratch) = scratch_store();
        assert!(prepare(&store, None).unwrap().is_none());
        assert!(prepare(&store, Some("   ")).unwrap().is_none());
        assert!(store.setting(RECORD).is_none());
        let with_key = prepare(&store, Some(KEY_A)).unwrap().unwrap();
        assert_eq!(with_key.version, 1);
        assert!(store.setting(RECORD).is_some());
    }

    #[test]
    fn rotation_reseals_every_value_in_one_step_and_the_old_key_stops_working() {
        let (store, _scratch) = secrets_store();
        prepare(&store, Some(KEY_A)).unwrap();
        let before = telegram_token(&store);
        let changed = rotate(&store, KEY_A, KEY_B).unwrap();
        assert!(changed >= 4);
        let after = telegram_token(&store);
        assert_ne!(before, after);
        assert!(after.starts_with("nod:v1:k2:"));
        let b = key(KEY_B);
        assert_eq!(
            open_with(&b, &token_place(), &after).unwrap(),
            "123:plain-token"
        );
        assert!(open_with(&key(KEY_A), &token_place(), &after).is_err());
        let request = store.setting("vault_request_key").unwrap();
        assert_eq!(
            open_with(
                &b,
                &place(REQUEST_KEY, "", REQUEST_KEY_FIELD),
                request.as_str().unwrap()
            )
            .unwrap(),
            "request-key-plain"
        );
        assert!(prepare(&store, Some(KEY_A)).is_err());
        assert_eq!(prepare(&store, Some(KEY_B)).unwrap().unwrap().version, 2);
        assert!(rotate(&store, KEY_A, KEY_B).is_err());
    }

    #[test]
    fn a_rotation_that_cannot_open_one_secret_changes_none() {
        let (store, _scratch) = secrets_store();
        prepare(&store, Some(KEY_A)).unwrap();
        let stranger =
            seal_with(&key(KEY_B), 1, &place("apps", "odd", "tokenEnc"), "other").unwrap();
        store
            .put("apps", "odd", &json!({ "id": "odd", "tokenEnc": stranger }))
            .unwrap();
        let before = store.setting("channel_telegram").unwrap();
        let error = rotate(&store, KEY_A, KEY_B).unwrap_err();
        assert!(error.contains("apps/odd/tokenEnc"), "{error}");
        assert_eq!(store.setting("channel_telegram").unwrap(), before);
        assert_eq!(record_version(&store.setting(RECORD).unwrap()), 1);
        assert!(
            rotate(&store, KEY_A, KEY_A)
                .unwrap_err()
                .contains("different")
        );
        let (empty, _scratch_empty) = scratch_store();
        assert!(
            rotate(&empty, KEY_A, KEY_B)
                .unwrap_err()
                .contains("nothing to rotate")
        );
    }

    #[test]
    fn a_received_message_that_looks_sealed_cannot_block_a_rotation() {
        let (store, _scratch) = secrets_store();
        prepare(&store, Some(KEY_A)).unwrap();
        let lookalike = "nod:v1:k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        store
            .put(
                "messages",
                "m1",
                &json!({ "id": "m1", "text": lookalike, "fakeEnc": lookalike, "tokenEnc": lookalike,
                         "nested": { "keyEnc": lookalike, "ciphertext": lookalike } }),
            )
            .unwrap();
        store
            .put(
                "apps",
                "a1",
                &json!({ "id": "a1", "name": lookalike, "toolSchemas": [{ "keyEnc": lookalike }] }),
            )
            .unwrap();
        let before = (
            store.get("messages", "m1").unwrap(),
            store.get("apps", "a1").unwrap(),
        );
        rotate(&store, KEY_A, KEY_B).unwrap();
        assert_eq!(store.get("messages", "m1").unwrap(), before.0);
        assert_eq!(store.get("apps", "a1").unwrap(), before.1);
        assert_eq!(prepare(&store, Some(KEY_B)).unwrap().unwrap().version, 2);
    }

    #[test]
    fn a_sealed_value_that_does_not_open_to_its_source_stops_the_save() {
        let a = key(KEY_A);
        let at = place("apps", "tg", "tokenEnc");
        let good = Sealed {
            place: at.clone(),
            plain: "token".to_string(),
            sealed: seal_with(&a, 1, &at, "token").unwrap(),
        };
        assert!(verify_sealed(&a, std::slice::from_ref(&good)).is_ok());
        let different = Sealed {
            place: at.clone(),
            plain: "other".to_string(),
            sealed: good.sealed.clone(),
        };
        let error = verify_sealed(&a, &[different]).unwrap_err();
        assert!(error.contains("apps/tg/tokenEnc") && error.contains("different value"));
        let broken = Sealed {
            place: place(REQUEST_KEY, "", REQUEST_KEY_FIELD),
            plain: "token".to_string(),
            sealed: "nod:v1:k1:AAAA".to_string(),
        };
        assert!(
            verify_sealed(&a, &[broken])
                .unwrap_err()
                .contains("could not be opened")
        );
    }

    #[test]
    fn a_failed_verification_rolls_every_change_back() {
        let (store, _scratch) = secrets_store();
        let before = store.setting("channel_telegram").unwrap();
        let record = json!({ "version": 1 });
        let result = store.rewrite_json(
            PLAIN_PATTERNS,
            (RECORD, &record),
            |collection, id, body| {
                walk_secrets(collection, id, body, &mut |_, text| {
                    if plain_secret(text) {
                        *text = "changed".to_string();
                        return Ok(true);
                    }
                    Ok(false)
                })
            },
            || Err("verification failed".to_string()),
        );
        assert_eq!(result.unwrap_err(), "verification failed");
        assert_eq!(store.setting("channel_telegram").unwrap(), before);
        assert!(store.try_setting(RECORD).unwrap().is_none());
    }
}
