use crate::db::Store;
use crate::util::{now, sha256_hex};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const SETTING: &str = "model_sight";
const KEPT_MS: i64 = 30 * 24 * 3600 * 1000;
const ENTRIES: usize = 120;
const TRY_AGAIN: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sight {
    Sees,
    Blind,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    Listed,
    Tested,
    Used,
    Refused,
    Nothing,
}

impl Basis {
    fn id(self) -> &'static str {
        match self {
            Basis::Listed => "listed",
            Basis::Tested => "tested",
            Basis::Used => "used",
            Basis::Refused => "refused",
            Basis::Nothing => "none",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Basis::Tested, Basis::Used, Basis::Refused]
            .into_iter()
            .find(|basis| basis.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Known {
    pub sight: Sight,
    pub basis: Basis,
}

impl Known {
    pub fn sends_pictures(self) -> bool {
        self.sight != Sight::Blind
    }
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

pub fn list_signature(connection: &Value) -> String {
    let mut ids: Vec<&str> = connection
        .get("models")
        .and_then(Value::as_array)
        .map(|models| models.iter().map(|model| text(model, "id")).collect())
        .unwrap_or_default();
    ids.sort_unstable();
    sha256_hex(ids.join("\n").as_bytes())[..16].to_string()
}

fn entry_key(connection: &Value, model_id: &str) -> String {
    format!("{}:{model_id}", text(connection, "id"))
}

fn first_party(provider: &str, model_id: &str) -> Option<bool> {
    let id = model_id.to_ascii_lowercase();
    match provider {
        "google" => Some(!id.contains("embedding") && !id.contains("aqa")),
        "anthropic" => Some(!id.contains("claude-2") && !id.contains("instant")),
        _ => None,
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    static GUARD: Mutex<()> = Mutex::new(());
    GUARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn memory(store: &Store) -> Map<String, Value> {
    match store.setting(SETTING) {
        Some(Value::Object(stored)) => stored,
        _ => Map::new(),
    }
}

pub fn settles(model_id: &str, sees: bool, basis: Basis) -> bool {
    sees || basis != Basis::Tested || !crate::images::name_hints_at_sight(model_id)
}

fn fresh(entry: &Value, signature: &str, model_id: &str) -> Option<Known> {
    let at = entry.get("at").and_then(Value::as_i64)?;
    if now().timestamp_millis() - at > KEPT_MS
        || entry.get("list").and_then(Value::as_str) != Some(signature)
    {
        return None;
    }
    let sees = entry.get("sees").and_then(Value::as_bool)?;
    let basis = Basis::from_id(entry.get("how").and_then(Value::as_str)?)?;
    settles(model_id, sees, basis).then_some(Known {
        sight: if sees { Sight::Sees } else { Sight::Blind },
        basis,
    })
}

fn remembered(store: &Store, connection: &Value, model_id: &str) -> Option<Known> {
    fresh(
        memory(store).get(&entry_key(connection, model_id))?,
        &list_signature(connection),
        model_id,
    )
}

pub fn of(store: &Store, connection: &Value, model_id: &str) -> Known {
    let listed = connection
        .get("models")
        .and_then(Value::as_array)
        .and_then(|models| models.iter().find(|model| text(model, "id") == model_id))
        .and_then(|model| model.get("vision"))
        .and_then(Value::as_bool)
        .or_else(|| first_party(text(connection, "provider"), model_id));
    if let Some(sees) = listed {
        return Known {
            sight: if sees { Sight::Sees } else { Sight::Blind },
            basis: Basis::Listed,
        };
    }
    remembered(store, connection, model_id).unwrap_or(Known {
        sight: Sight::Unknown,
        basis: Basis::Nothing,
    })
}

pub fn remember(store: &Store, connection: &Value, model_id: &str, sees: bool, basis: Basis) {
    let _held = lock();
    let mut stored = memory(store);
    let at = now().timestamp_millis();
    stored.retain(|_, entry| {
        entry
            .get("at")
            .and_then(Value::as_i64)
            .is_some_and(|then| at - then <= KEPT_MS)
    });
    stored.insert(
        entry_key(connection, model_id),
        json!({
            "sees": sees,
            "how": basis.id(),
            "at": at,
            "list": list_signature(connection)
        }),
    );
    if stored.len() > ENTRIES {
        let mut oldest: Vec<(i64, String)> = stored
            .iter()
            .map(|(key, entry)| (entry["at"].as_i64().unwrap_or(0), key.clone()))
            .collect();
        oldest.sort();
        for (_, key) in oldest.into_iter().take(stored.len() - ENTRIES) {
            stored.remove(&key);
        }
    }
    store.set_setting(SETTING, &Value::Object(stored));
}

pub fn overlay(store: &Store, state: &mut Value) {
    let stored = memory(store);
    let mut found = Map::new();
    if !stored.is_empty() {
        for connection in state
            .get("connections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let signature = list_signature(connection);
            let prefix = format!("{}:", text(connection, "id"));
            for (key, entry) in &stored {
                let Some(model_id) = key.strip_prefix(&prefix) else {
                    continue;
                };
                let listed = connection
                    .get("models")
                    .and_then(Value::as_array)
                    .is_some_and(|models| {
                        models.iter().any(|model| {
                            text(model, "id") == model_id
                                && model.get("vision").is_some_and(Value::is_boolean)
                        })
                    });
                if let Some(known) = fresh(entry, &signature, model_id).filter(|_| !listed) {
                    found.insert(
                        key.clone(),
                        json!({ "sees": known.sight == Sight::Sees, "how": known.basis.id() }),
                    );
                }
            }
        }
    }
    for connection in state
        .get("connections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let provider = text(connection, "provider");
        for model in connection
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|model| model.get("vision").is_none())
        {
            let id = text(model, "id");
            if let Some(sees) = first_party(provider, id) {
                found.insert(
                    entry_key(connection, id),
                    json!({ "sees": sees, "how": "listed" }),
                );
            }
        }
    }
    state["sight"] = Value::Object(found);
}

fn tried() -> &'static Mutex<HashMap<String, Instant>> {
    static TRIED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    TRIED.get_or_init(Default::default)
}

pub fn tried_lately(connection: &Value, model_id: &str) -> bool {
    let key = entry_key(connection, model_id);
    tried()
        .lock()
        .ok()
        .is_some_and(|held| held.get(&key).is_some_and(|at| at.elapsed() < TRY_AGAIN))
}

pub fn note_tried(connection: &Value, model_id: &str) {
    if let Ok(mut held) = tried().lock() {
        held.retain(|_, at| at.elapsed() < TRY_AGAIN);
        held.insert(entry_key(connection, model_id), Instant::now());
    }
}

pub fn purpose_of<'a>(connection: &'a Value, model_id: &str) -> Option<&'a str> {
    connection
        .get("models")?
        .as_array()?
        .iter()
        .find(|model| text(model, "id") == model_id)?
        .get("purpose")?
        .as_str()
}

pub fn refusal(connection: &Value, model_id: &str) -> Option<String> {
    let purpose = purpose_of(connection, model_id)?;
    let name = connection
        .get("models")?
        .as_array()?
        .iter()
        .find(|model| text(model, "id") == model_id)
        .map(|model| text(model, "name"))
        .filter(|name| !name.is_empty())
        .unwrap_or(model_id);
    Some(format!(
        "{name} is {} and cannot chat. Choose a chat model.",
        crate::model_facts::purpose_label(purpose)
    ))
}

pub fn seeing_models(store: &Store, connections: &[Value]) -> Vec<String> {
    let mut found = Vec::new();
    for connection in connections {
        if text(connection, "status") != "connected" {
            continue;
        }
        let provider = text(connection, "provider");
        for model in connection
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = text(model, "id");
            if id.is_empty() || model.get("purpose").is_some() {
                continue;
            }
            let known = of(store, connection, id);
            let likely = known.sight == Sight::Unknown && crate::images::name_hints_at_sight(id);
            if known.sight != Sight::Sees && !likely {
                continue;
            }
            let name = Some(text(model, "name")).filter(|name| !name.is_empty());
            found.push(format!(
                "{} ({})",
                name.unwrap_or(id),
                crate::api::provider_name(provider)
            ));
            if found.len() == 4 {
                return found;
            }
        }
    }
    found
}

fn find<'a>(connections: &'a [Value], id: &str) -> Option<&'a Value> {
    connections.iter().find(|connection| {
        text(connection, "id") == id && text(connection, "status") == "connected"
    })
}

pub fn selection_known(store: &Store, connections: &[Value], selection: &Value) -> Known {
    let unknown = Known {
        sight: Sight::Blind,
        basis: Basis::Nothing,
    };
    find(connections, text(selection, "connectionId")).map_or(unknown, |connection| {
        of(store, connection, text(selection, "modelId"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(vision: Option<bool>) -> Value {
        let mut model = json!({ "id": "mimo", "name": "MiMo" });
        if let Some(vision) = vision {
            model["vision"] = json!(vision);
        }
        json!({ "id": "c1", "provider": "compatible", "status": "connected", "models": [model] })
    }

    #[test]
    fn the_providers_own_list_comes_first_then_what_was_remembered_then_unknown() {
        let store = Store::open_in_memory().unwrap();
        let listed = of(&store, &connection(Some(true)), "mimo");
        assert_eq!((listed.sight, listed.basis), (Sight::Sees, Basis::Listed));
        remember(
            &store,
            &connection(Some(true)),
            "mimo",
            false,
            Basis::Tested,
        );
        assert_eq!(
            of(&store, &connection(Some(true)), "mimo").sight,
            Sight::Sees
        );
        let store = Store::open_in_memory().unwrap();
        let silent = connection(None);
        assert_eq!(of(&store, &silent, "mimo").sight, Sight::Unknown);
        assert!(of(&store, &silent, "mimo").sends_pictures());
        remember(&store, &silent, "mimo", false, Basis::Tested);
        let blind = of(&store, &silent, "mimo");
        assert_eq!((blind.sight, blind.basis), (Sight::Blind, Basis::Tested));
        remember(&store, &silent, "mimo", true, Basis::Used);
        let seen = of(&store, &silent, "mimo");
        assert_eq!((seen.sight, seen.basis), (Sight::Sees, Basis::Used));
    }

    #[test]
    fn a_new_model_list_makes_the_connection_forget_what_it_learned() {
        let store = Store::open_in_memory().unwrap();
        let silent = connection(None);
        remember(&store, &silent, "mimo", true, Basis::Tested);
        assert_eq!(of(&store, &silent, "mimo").sight, Sight::Sees);
        let mut changed = silent.clone();
        changed["models"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": "other", "name": "Other" }));
        assert_eq!(of(&store, &changed, "mimo").sight, Sight::Unknown);
    }

    #[test]
    fn what_was_learned_is_kept_for_thirty_days_only() {
        let store = Store::open_in_memory().unwrap();
        let silent = connection(None);
        let old = now().timestamp_millis() - KEPT_MS - 1000;
        store.set_setting(
            SETTING,
            &json!({ "c1:mimo": { "sees": true, "how": "tested", "at": old, "list": list_signature(&silent) } }),
        );
        assert_eq!(of(&store, &silent, "mimo").sight, Sight::Unknown);
        remember(&store, &silent, "mimo", true, Basis::Tested);
        assert_eq!(of(&store, &silent, "mimo").sight, Sight::Sees);
        let mut state = json!({ "connections": [silent] });
        overlay(&store, &mut state);
        assert_eq!(state["sight"]["c1:mimo"]["how"], "tested");
    }

    #[test]
    fn a_model_that_cannot_chat_is_refused_with_its_kind_in_plain_words() {
        let mut decider = connection(None);
        decider["models"][0]["purpose"] = json!("decision");
        let reason = refusal(&decider, "mimo").unwrap();
        assert_eq!(
            reason,
            "MiMo is a decision or classifier model and cannot chat. Choose a chat model."
        );
        assert!(refusal(&connection(None), "mimo").is_none());
    }

    #[test]
    fn first_party_lists_keep_their_family_rules_and_unknown_models_are_not_offered_as_blind() {
        let store = Store::open_in_memory().unwrap();
        let claude = json!({ "id": "a", "provider": "anthropic", "status": "connected",
            "models": [{ "id": "claude-sonnet-5-5", "name": "Claude Sonnet" }, { "id": "claude-2.1" }] });
        assert_eq!(of(&store, &claude, "claude-sonnet-5-5").sight, Sight::Sees);
        assert_eq!(of(&store, &claude, "claude-2.1").sight, Sight::Blind);
        let mut state = json!({ "connections": [claude.clone()] });
        overlay(&store, &mut state);
        assert_eq!(state["sight"]["a:claude-2.1"]["sees"], false);
        assert_eq!(state["sight"]["a:claude-sonnet-5-5"]["how"], "listed");
        let connections = vec![
            claude,
            json!({ "id": "b", "provider": "openai", "status": "needs_reconnect",
                "models": [{ "id": "gpt-5", "name": "GPT-5" }] }),
            json!({ "id": "c", "provider": "deepseek", "status": "connected",
                "models": [{ "id": "deepseek-chat", "name": "DeepSeek" }, { "id": "qwen3-vl", "name": "Qwen VL" }] }),
        ];
        assert_eq!(
            seeing_models(&store, &connections),
            vec![
                "Claude Sonnet (Anthropic)".to_string(),
                "Qwen VL (deepseek)".to_string()
            ]
        );
    }
}
