use crate::db::Store;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const FRESH: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(300);
const WAIT: Duration = Duration::from_millis(2500);
const AT_CAPACITY: f64 = 90.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub percent: Option<f64>,
    pub state: &'static str,
}

struct Slot {
    base: String,
    at: Instant,
    loads: Option<HashMap<String, Load>>,
    reading: bool,
}

fn slots() -> &'static Mutex<HashMap<String, Slot>> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    SLOTS.get_or_init(Default::default)
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

fn base_of(connection: &Value) -> Option<String> {
    if text(connection, "provider") != "compatible" || text(connection, "status") != "connected" {
        return None;
    }
    let base = crate::llm::normalize_base(text(connection, "url"));
    (!base.is_empty()).then_some(base)
}

fn state_of(percent: Option<f64>, said: &str) -> &'static str {
    match said {
        "idle" => "idle",
        "busy" => "busy",
        "full" => "full",
        _ => match percent {
            Some(value) if value >= AT_CAPACITY => "full",
            Some(value) if value >= 50.0 => "busy",
            Some(_) => "idle",
            None => "unknown",
        },
    }
}

pub fn parse(value: &Value) -> Option<HashMap<String, Load>> {
    let rows = value.get("data")?.as_array()?;
    if !rows.iter().all(|row| row.get("utilization").is_some()) {
        return None;
    }
    Some(
        rows.iter()
            .filter_map(|row| {
                let id = row.get("id")?.as_str()?.to_ascii_lowercase();
                let percent = row
                    .get("utilization")
                    .and_then(Value::as_f64)
                    .filter(|value| (0.0..=100.0).contains(value));
                let said = row.get("state").and_then(Value::as_str).unwrap_or_default();
                Some((
                    id,
                    Load {
                        percent,
                        state: state_of(percent, said),
                    },
                ))
            })
            .collect(),
    )
}

fn fetch(base: &str, key: &str) -> Option<HashMap<String, Load>> {
    let value = crate::llm::fetch_json(&format!("{base}/models/utilization"), key).ok()?;
    parse(&value)
}

fn stale(slot: &Slot) -> bool {
    let limit = if slot.loads.is_some() { FRESH } else { RETRY };
    slot.at.elapsed() >= limit
}

pub fn refresh(connection: &Value) {
    let Some(base) = base_of(connection) else {
        return;
    };
    let id = text(connection, "id").to_string();
    {
        let Ok(mut held) = slots().lock() else {
            return;
        };
        let slot = held.entry(id.clone()).or_insert_with(|| Slot {
            base: base.clone(),
            at: Instant::now() - RETRY,
            loads: None,
            reading: false,
        });
        if slot.reading || (slot.base == base && !stale(slot)) {
            return;
        }
        slot.base.clone_from(&base);
        slot.reading = true;
    }
    let key = match crate::api::model_connection_key(connection) {
        Ok(key) => key,
        Err(_) => text(connection, "key").to_string(),
    };
    let loads = fetch(&base, &key);
    if let Ok(mut held) = slots().lock()
        && let Some(slot) = held.get_mut(&id)
    {
        slot.at = Instant::now();
        slot.loads = loads;
        slot.reading = false;
    }
}

fn known(connection_id: &str) -> Option<HashMap<String, Load>> {
    slots().lock().ok()?.get(connection_id)?.loads.clone()
}

pub fn of(connection: &Value, model_id: &str) -> Option<Load> {
    let id = text(connection, "id").to_string();
    let reading = {
        let waiting = slots().lock().ok().is_none_or(|held| {
            held.get(&id).is_none_or(|slot| {
                slot.base != base_of(connection).unwrap_or_default() || stale(slot)
            })
        });
        waiting.then(|| {
            let (sender, receiver) = std::sync::mpsc::channel();
            let copy = connection.clone();
            std::thread::spawn(move || {
                refresh(&copy);
                let _ = sender.send(());
            });
            receiver
        })
    };
    if let Some(receiver) = reading {
        let _ = receiver.recv_timeout(WAIT);
    }
    known(&id)?.get(&model_id.to_ascii_lowercase()).cloned()
}

pub fn at_capacity(connection: &Value, model_id: &str) -> bool {
    base_of(connection).is_some()
        && of(connection, model_id).is_some_and(|load| load.state == "full")
}

pub fn overlay(store: &Store, state: &mut Value) {
    let connections = state
        .get("connections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut found = Map::new();
    let mut stale_ones = Vec::new();
    for connection in &connections {
        if base_of(connection).is_none() {
            continue;
        }
        let id = text(connection, "id");
        if let Some(loads) = known(id) {
            for model in connection
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let model_id = text(model, "id");
                if let Some(load) = loads.get(&model_id.to_ascii_lowercase()) {
                    found.insert(
                        format!("{id}:{model_id}"),
                        json!({ "percent": load.percent, "state": load.state }),
                    );
                }
            }
        }
        stale_ones.push(id.to_string());
    }
    state["load"] = Value::Object(found);
    let due: Vec<String> = stale_ones
        .into_iter()
        .filter(|id| {
            slots()
                .lock()
                .ok()
                .is_none_or(|held| held.get(id).is_none_or(|slot| !slot.reading && stale(slot)))
        })
        .collect();
    if due.is_empty() {
        return;
    }
    let internal = crate::api::models_internal(store);
    let secret: Vec<Value> = internal
        .get("connections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|connection| due.iter().any(|id| id == text(connection, "id")))
        .cloned()
        .collect();
    for connection in secret {
        std::thread::spawn(move || refresh(&connection));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_documented_load_answer_is_read_in_all_its_states() {
        let loads = parse(&json!({ "object": "list", "data": [
            { "id": "DeepSeek-V4.1-Flash", "utilization": 89.6, "state": "busy", "partial": false },
            { "id": "Qwen3.8-27B", "utilization": 100, "state": "full" },
            { "id": "Qwen4-35B-A3B", "utilization": 3.2, "state": "idle" },
            { "id": "Clef", "utilization": null, "state": "unknown", "partial": true }
        ]}))
        .unwrap();
        assert_eq!(loads["deepseek-v4.1-flash"].state, "busy");
        assert_eq!(loads["deepseek-v4.1-flash"].percent, Some(89.6));
        assert_eq!(loads["qwen3.8-27b"].state, "full");
        assert_eq!(loads["qwen4-35b-a3b"].state, "idle");
        assert_eq!(loads["clef"].state, "unknown");
        assert_eq!(loads["clef"].percent, None);
        assert!(parse(&json!({ "data": [{ "id": "x" }] })).is_none());
        assert!(parse(&json!({ "models": [] })).is_none());
    }

    #[test]
    fn a_number_without_a_state_word_still_has_a_state() {
        let loads = parse(&json!({ "data": [
            { "id": "a", "utilization": 95 }, { "id": "b", "utilization": 60 }, { "id": "c", "utilization": 5 }
        ]}))
        .unwrap();
        assert_eq!(
            (loads["a"].state, loads["b"].state, loads["c"].state),
            ("full", "busy", "idle")
        );
    }
}
