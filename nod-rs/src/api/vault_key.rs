use crate::db::Store;
use crate::util::{base64_decode, base64_encode, iso_now, secure_random_bytes};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::sync::RwLock;

pub const KEY_VARIABLE: &str = "NOD_VAULT_KEY";
pub const NEW_KEY_VARIABLE: &str = "NOD_NEW_VAULT_KEY";

const PREFIX: &str = "nod:v1:k";
const AAD: &[u8] = b"nod-vault-v1";
const CHECK_TEXT: &str = "nod-vault-check";
const RECORD: &str = "vault_key";
const SEALED_PATTERN: &str = "%nod:v1:k%";
const PLAIN_PATTERN: &str = "%Enc\"%";
const REQUEST_KEY: &str = "settings/vault_request_key";
const NONCE_BYTES: usize = 12;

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

pub fn seal_with(key: &Key, version: u32, plain: &str) -> Result<String, String> {
    let nonce = secure_random_bytes::<NONCE_BYTES>()
        .map_err(|_| "Nod could not get random bytes to seal a saved secret.".to_string())?;
    let sealed = Aes256Gcm::new((&key.0).into())
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plain.as_bytes(),
                aad: AAD,
            },
        )
        .map_err(|_| "Nod could not seal a saved secret.".to_string())?;
    let mut bytes = nonce.to_vec();
    bytes.extend_from_slice(&sealed);
    Ok(format!("{PREFIX}{version}:{}", base64_encode(&bytes)))
}

pub fn open_with(key: &Key, sealed: &str) -> Result<String, String> {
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
                aad: AAD,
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
pub fn seal(plain: &str) -> Result<String, String> {
    match active().as_ref() {
        Some(ready) => seal_with(&ready.key, ready.version, plain),
        None => Ok(plain.to_string()),
    }
}

#[cfg_attr(windows, allow(dead_code))]
pub fn open(value: &str) -> Result<String, String> {
    if !is_sealed(value) {
        return Ok(value.to_string());
    }
    match active().as_ref() {
        Some(ready) => open_with(&ready.key, value),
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
    seal_with(key, version, CHECK_TEXT)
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
    if open_with(key, check).as_deref() == Ok(CHECK_TEXT) {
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

fn walk_encrypted(
    value: &mut Value,
    visit: &mut dyn FnMut(&str, &mut String) -> Result<bool, String>,
) -> Result<bool, String> {
    let mut changed = false;
    match value {
        Value::Object(map) => {
            for (name, inner) in map.iter_mut() {
                match inner {
                    Value::String(text) if name.ends_with("Enc") => {
                        changed |= visit(name, text)?;
                    }
                    other => changed |= walk_encrypted(other, visit)?,
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                changed |= walk_encrypted(item, visit)?;
            }
        }
        _ => {}
    }
    Ok(changed)
}

fn walk_sealed(
    value: &mut Value,
    visit: &mut dyn FnMut(&mut String) -> Result<bool, String>,
) -> Result<bool, String> {
    let mut changed = false;
    match value {
        Value::String(text) if is_sealed(text) => changed |= visit(text)?,
        Value::Object(map) => {
            for inner in map.values_mut() {
                changed |= walk_sealed(inner, visit)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                changed |= walk_sealed(item, visit)?;
            }
        }
        _ => {}
    }
    Ok(changed)
}

fn plain_secret(text: &str) -> bool {
    !text.is_empty() && !is_sealed(text) && !text.starts_with("dpapi:")
}

struct Sealed {
    location: String,
    plain: String,
    sealed: String,
}

fn verify_sealed(key: &Key, entries: &[Sealed]) -> Result<(), String> {
    for entry in entries {
        match open_with(key, &entry.sealed) {
            Ok(opened) if opened == entry.plain => {}
            Ok(_) => {
                return Err(format!(
                    "A secret in {} opened to a different value than the one Nod sealed. Nod changed nothing.",
                    entry.location
                ));
            }
            Err(error) => {
                return Err(format!(
                    "A secret in {} could not be opened again after sealing: {error} Nod changed nothing.",
                    entry.location
                ));
            }
        }
    }
    Ok(())
}

fn seal_existing(store: &Store, key: &Key) -> Result<(), String> {
    let entries: RefCell<Vec<Sealed>> = RefCell::new(Vec::new());
    let record = record_for(key, 1)?;
    let seal_plain = |location: &str, text: &mut String| -> Result<(), String> {
        let sealed = seal_with(key, 1, text)?;
        entries.borrow_mut().push(Sealed {
            location: location.to_string(),
            plain: std::mem::replace(text, sealed.clone()),
            sealed,
        });
        Ok(())
    };
    let sealed = store.rewrite_json(
        PLAIN_PATTERN,
        (RECORD, &record),
        |location, body| {
            if let Value::String(text) = body {
                if location == REQUEST_KEY && plain_secret(text) {
                    seal_plain(location, text)?;
                    return Ok(true);
                }
                return Ok(false);
            }
            walk_encrypted(body, &mut |_, text| {
                if is_sealed(text) {
                    open_with(key, text).map_err(|_| {
                        format!("{KEY_VARIABLE} cannot open a value already sealed in {location}. Nod changed nothing.")
                    })?;
                    return Ok(false);
                }
                if !plain_secret(text) {
                    return Ok(false);
                }
                seal_plain(location, text)?;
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
        SEALED_PATTERN,
        (RECORD, &next),
        |location, body| {
            walk_sealed(body, &mut |text| {
                let plain = open_with(&old, text).map_err(|_| {
                    format!("A saved secret in {location} could not be opened with {KEY_VARIABLE}. Nod changed nothing.")
                })?;
                *text = seal_with(&new, version, &plain)?;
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

    fn key(text: &str) -> Key {
        parse_key(text).unwrap()
    }

    #[test]
    fn a_sealed_secret_opens_only_with_its_key_and_uses_a_fresh_nonce_each_time() {
        let a = key(KEY_A);
        let first = seal_with(&a, 3, "synthetic-secret").unwrap();
        let second = seal_with(&a, 3, "synthetic-secret").unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with("nod:v1:k3:"));
        assert!(!first.contains("synthetic-secret"));
        assert_eq!(open_with(&a, &first).unwrap(), "synthetic-secret");
        assert!(open_with(&key(KEY_B), &first).is_err());
        let mut tampered = first.clone();
        tampered.pop();
        tampered.push(if first.ends_with('A') { 'B' } else { 'A' });
        assert!(open_with(&a, &tampered).is_err());
        assert!(open_with(&a, "nod:v1:k3:").is_err());
        assert!(open_with(&a, "plain").is_err());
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
        assert_eq!(open("legacy-plain-token").unwrap(), "legacy-plain-token");
        assert_eq!(seal("legacy-plain-token").unwrap(), "legacy-plain-token");
        assert!(open("nod:v1:k1:AAAA").is_err());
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
        store
            .put(
                "channels",
                "tg",
                &json!({ "id": "tg", "tokenEnc": "123:plain-token", "note": "tokenEnc" }),
            )
            .unwrap();
        store
            .put(
                "vault_entries",
                "v1",
                &json!({ "id": "v1", "passwordEnc": "dpapi:00ff", "nested": { "keyEnc": "sk-plain", "emptyEnc": "" } }),
            )
            .unwrap();
        store.set_setting(
            "models",
            &json!({ "connections": [{ "id": "c", "keyEnc": "sk-model" }] }),
        );
        store.set_setting("vault_request_key", &json!("request-key-plain"));
        (store, scratch)
    }

    #[test]
    fn the_first_start_with_a_key_seals_every_plain_secret_once_and_writes_no_plain_copy() {
        let (store, _scratch) = secrets_store();
        let ready = prepare(&store, Some(KEY_A)).unwrap().unwrap();
        assert_eq!(ready.version, 1);
        let a = key(KEY_A);
        let token = store.get("channels", "tg").unwrap()["tokenEnc"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(is_sealed(&token));
        assert_eq!(open_with(&a, &token).unwrap(), "123:plain-token");
        let entry = store.get("vault_entries", "v1").unwrap();
        assert_eq!(entry["passwordEnc"], json!("dpapi:00ff"));
        assert_eq!(entry["nested"]["emptyEnc"], json!(""));
        assert_eq!(
            open_with(&a, entry["nested"]["keyEnc"].as_str().unwrap()).unwrap(),
            "sk-plain"
        );
        assert_eq!(
            store.get("channels", "tg").unwrap()["note"],
            json!("tokenEnc")
        );
        let request = store.setting("vault_request_key").unwrap();
        assert_eq!(
            open_with(&a, request.as_str().unwrap()).unwrap(),
            "request-key-plain"
        );
        assert!(!store.directory.join("vault").exists());
        let again = prepare(&store, Some(KEY_A)).unwrap().unwrap();
        assert_eq!(again.version, 1);
        assert_eq!(
            store.get("channels", "tg").unwrap()["tokenEnc"],
            json!(token)
        );
    }

    #[test]
    fn a_missing_or_wrong_key_stops_the_start_and_changes_nothing() {
        let (store, _scratch) = secrets_store();
        prepare(&store, Some(KEY_A)).unwrap();
        let sealed = store.get("channels", "tg").unwrap();
        let missing = prepare(&store, None).unwrap_err();
        assert!(missing.contains("NOD_VAULT_KEY is not set"), "{missing}");
        let wrong = prepare(&store, Some(KEY_B)).unwrap_err();
        assert!(wrong.contains("not the key that sealed"), "{wrong}");
        for message in [&missing, &wrong] {
            assert!(!message.contains(KEY_A) && !message.contains(KEY_B));
            assert!(!message.contains("plain-token"));
        }
        assert!(prepare(&store, Some("nonsense")).is_err());
        assert_eq!(store.get("channels", "tg").unwrap(), sealed);
    }

    #[test]
    fn sealed_values_without_a_key_record_are_checked_against_the_key_before_one_is_written() {
        let (store, _scratch) = scratch_store();
        let a = key(KEY_A);
        let sealed = seal_with(&a, 1, "synthetic").unwrap();
        store
            .put("channels", "tg", &json!({ "tokenEnc": sealed }))
            .unwrap();
        assert!(prepare(&store, Some(KEY_A)).is_ok());
        let (other, _scratch_other) = scratch_store();
        other
            .put("channels", "tg", &json!({ "tokenEnc": sealed }))
            .unwrap();
        let error = prepare(&other, Some(KEY_B)).unwrap_err();
        assert!(error.contains("cannot open"), "{error}");
        assert!(other.setting(RECORD).is_none());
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
        let before = store.get("channels", "tg").unwrap()["tokenEnc"].clone();
        let changed = rotate(&store, KEY_A, KEY_B).unwrap();
        assert!(changed >= 3);
        let after = store.get("channels", "tg").unwrap()["tokenEnc"].clone();
        assert_ne!(before, after);
        assert!(after.as_str().unwrap().starts_with("nod:v1:k2:"));
        let b = key(KEY_B);
        assert_eq!(
            open_with(&b, after.as_str().unwrap()).unwrap(),
            "123:plain-token"
        );
        assert!(open_with(&key(KEY_A), after.as_str().unwrap()).is_err());
        let request = store.setting("vault_request_key").unwrap();
        assert_eq!(
            open_with(&b, request.as_str().unwrap()).unwrap(),
            "request-key-plain"
        );
        assert!(prepare(&store, Some(KEY_A)).is_err());
        assert_eq!(prepare(&store, Some(KEY_B)).unwrap().unwrap().version, 2);
        assert!(rotate(&store, KEY_A, KEY_B).is_err());
    }

    #[test]
    fn a_rotation_that_cannot_open_one_value_changes_none() {
        let (store, _scratch) = secrets_store();
        prepare(&store, Some(KEY_A)).unwrap();
        let stranger = seal_with(&key(KEY_B), 1, "other").unwrap();
        store
            .put("channels", "odd", &json!({ "tokenEnc": stranger }))
            .unwrap();
        let before = store.get("channels", "tg").unwrap();
        let error = rotate(&store, KEY_A, KEY_B).unwrap_err();
        assert!(error.contains("channels/odd"), "{error}");
        assert_eq!(store.get("channels", "tg").unwrap(), before);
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
    fn a_sealed_value_that_does_not_open_to_its_source_stops_the_save() {
        let a = key(KEY_A);
        let good = Sealed {
            location: "docs/channels/tg".to_string(),
            plain: "token".to_string(),
            sealed: seal_with(&a, 1, "token").unwrap(),
        };
        assert!(verify_sealed(&a, std::slice::from_ref(&good)).is_ok());
        let different = Sealed {
            location: "docs/channels/tg".to_string(),
            plain: "other".to_string(),
            sealed: good.sealed.clone(),
        };
        let error = verify_sealed(&a, &[different]).unwrap_err();
        assert!(error.contains("docs/channels/tg") && error.contains("different value"));
        let broken = Sealed {
            location: "settings/vault_request_key".to_string(),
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
        let before = store.get("channels", "tg").unwrap();
        let record = json!({ "version": 1 });
        let result = store.rewrite_json(
            PLAIN_PATTERN,
            (RECORD, &record),
            |_, body| {
                walk_encrypted(body, &mut |_, text| {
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
        assert_eq!(store.get("channels", "tg").unwrap(), before);
        assert!(store.try_setting(RECORD).unwrap().is_none());
    }
}
