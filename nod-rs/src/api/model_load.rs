use crate::db::Store;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const FRESH: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(300);
const USABLE: Duration = Duration::from_secs(300);
const CONNECT: Duration = Duration::from_secs(2);
const READ: Duration = Duration::from_secs(3);
const MAX_BODY: usize = 262_144;
pub const AT_CAPACITY: f64 = 90.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub percent: Option<f64>,
    pub state: &'static str,
}

struct Slot {
    base: String,
    at: Option<Instant>,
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
    let url = format!("{base}/models/utilization");
    let target = crate::runtime::outbound::resolve_and_validate(
        &url,
        crate::runtime::outbound::RequestClass::ModelProvider,
        true,
        true,
    )
    .ok()?;
    let agent = target.pinned_agent(CONNECT, READ);
    let mut request = agent.get(&url).set("Accept", "application/json");
    if !key.trim().is_empty() {
        request = request.set("Authorization", &format!("Bearer {}", key.trim()));
    }
    let body =
        crate::runtime::outbound::read_bounded_string(request.call().ok()?, MAX_BODY).ok()?;
    parse(&serde_json::from_str(&body).ok()?)
}

fn locked() -> MutexGuard<'static, HashMap<String, Slot>> {
    slots().lock().unwrap_or_else(PoisonError::into_inner)
}

fn stale(slot: &Slot) -> bool {
    let limit = if slot.loads.is_some() { FRESH } else { RETRY };
    slot.at.is_none_or(|at| at.elapsed() >= limit)
}

struct Reading {
    id: String,
    loads: Option<HashMap<String, Load>>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        if let Some(slot) = locked().get_mut(&self.id) {
            slot.at = Some(Instant::now());
            slot.loads = self.loads.take();
            slot.reading = false;
        }
    }
}

fn claim(connection: &Value) -> Option<(Reading, String)> {
    let base = base_of(connection)?;
    let id = text(connection, "id").to_string();
    let mut held = locked();
    let slot = held.entry(id.clone()).or_insert_with(|| Slot {
        base: base.clone(),
        at: None,
        loads: None,
        reading: false,
    });
    if slot.reading || (slot.base == base && !stale(slot)) {
        return None;
    }
    slot.base.clone_from(&base);
    slot.reading = true;
    Some((Reading { id, loads: None }, base))
}

fn read(connection: &Value, mut reading: Reading, base: &str) {
    let key = crate::api::model_connection_key(connection).unwrap_or_default();
    reading.loads = fetch(base, &key);
}

pub fn refresh(connection: &Value) {
    if let Some((reading, base)) = claim(connection) {
        read(connection, reading, &base);
    }
}

pub fn warm(connection: &Value) {
    if let Some((reading, base)) = claim(connection) {
        let copy = connection.clone();
        let _ = std::thread::Builder::new()
            .name("model-load".to_string())
            .spawn(move || read(&copy, reading, &base));
    }
}

#[cfg(test)]
static ISOLATION: Mutex<()> = Mutex::new(());

#[cfg(test)]
thread_local! {
    static ISOLATING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub struct Isolation {
    _guard: MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for Isolation {
    fn drop(&mut self) {
        ISOLATING.with(|flag| flag.set(false));
    }
}

#[cfg(test)]
pub fn isolate() -> Isolation {
    let guard = ISOLATION.lock().unwrap_or_else(PoisonError::into_inner);
    ISOLATING.with(|flag| flag.set(true));
    Isolation { _guard: guard }
}

pub fn forget_others(connections: &[Value]) {
    #[cfg(test)]
    if !ISOLATING.with(std::cell::Cell::get)
        && matches!(
            ISOLATION.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
    {
        return;
    }
    let live: HashSet<&str> = connections
        .iter()
        .filter(|connection| base_of(connection).is_some())
        .map(|connection| text(connection, "id"))
        .collect();
    locked().retain(|id, _| live.contains(id.as_str()));
}

fn known(connection_id: &str) -> Option<(HashMap<String, Load>, Duration)> {
    let held = locked();
    let slot = held.get(connection_id)?;
    let age = slot.at?.elapsed();
    (age < USABLE).then(|| slot.loads.clone().map(|loads| (loads, age)))?
}

pub fn published(connection_id: &str, model_id: &str) -> Option<super::model_health::Provider> {
    let (loads, age) = known(connection_id)?;
    let load = loads.get(&model_id.to_ascii_lowercase())?;
    Some(super::model_health::Provider::new(
        load.state,
        load.percent,
        age,
    ))
}

pub fn at_capacity(connection: &Value, model_id: &str) -> bool {
    base_of(connection).is_some()
        && published(text(connection, "id"), model_id)
            .is_some_and(|provider| provider.is_full())
}

pub fn overlay(store: &Store, state: &mut Value) {
    let connections = state
        .get("connections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    forget_others(&connections);
    let mut found = Map::new();
    let mut due = Vec::new();
    for connection in &connections {
        if base_of(connection).is_none() {
            continue;
        }
        let id = text(connection, "id");
        if let Some((loads, age)) = known(id) {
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
                        json!({ "percent": load.percent, "state": load.state, "ageSeconds": age.as_secs() }),
                    );
                }
            }
        }
        due.push(id.to_string());
    }
    state["load"] = Value::Object(found);
    if due.is_empty() {
        return;
    }
    let internal = crate::api::models_internal(store);
    for connection in internal
        .get("connections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|connection| due.iter().any(|id| id == text(connection, "id")))
    {
        warm(connection);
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

    fn compatible(id: &str, url: &str) -> Value {
        json!({ "id": id, "provider": "compatible", "status": "connected", "url": url })
    }

    fn put(id: &str, base: &str, age: u64, reading: bool, state: &'static str) {
        locked().insert(
            id.to_string(),
            Slot {
                base: base.to_string(),
                at: Some(Instant::now() - Duration::from_secs(age)),
                loads: Some(HashMap::from([(
                    "m".to_string(),
                    Load {
                        percent: Some(100.0),
                        state,
                    },
                )])),
                reading,
            },
        );
    }

    #[test]
    fn a_load_older_than_five_minutes_is_ignored_and_a_deleted_connection_loses_its_slot() {
        put("load-fresh", "http://a/v1", 10, false, "full");
        put("load-old", "http://b/v1", 400, false, "full");
        put("load-gone", "http://c/v1", 10, false, "full");
        let fresh = compatible("load-fresh", "http://a/v1");
        let old = compatible("load-old", "http://b/v1");
        assert!(at_capacity(&fresh, "M"));
        assert!(!at_capacity(&old, "M"));
        let _alone = isolate();
        forget_others(&[fresh, old]);
        assert!(locked().get("load-gone").is_none());
        assert!(locked().get("load-fresh").is_some());
    }

    #[test]
    fn a_read_that_panics_does_not_leave_the_slot_reading_for_ever() {
        let _alone = isolate();
        put("load-panic", "http://p/v1", 100, false, "busy");
        let connection = compatible("load-panic", "http://p/v1");
        let result = std::panic::catch_unwind(|| {
            let (_reading, _) = claim(&compatible("load-panic", "http://p/v1")).unwrap();
            assert!(locked().get("load-panic").unwrap().reading);
            panic!("the read failed");
        });
        assert!(result.is_err());
        assert!(!locked().get("load-panic").unwrap().reading);
        assert!(
            claim(&connection).is_none(),
            "just tried, so not due again yet"
        );
    }
}
