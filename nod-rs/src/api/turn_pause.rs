use crate::db::Store;
use crate::util::{iso, iso_now, now, uuid};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const HANDOFF_MINUTES: i64 = 30;

pub struct PendingPause {
    pub text: String,
    pub browser_id: String,
    pub by_owner: bool,
    pub resume: bool,
}

pub struct Speaker<'a> {
    pub owner: &'a str,
    pub thread: &'a str,
    pub turn_id: &'a str,
    pub bot_id: &'a str,
    pub bot_name: &'a str,
    pub bot_role: &'a str,
    pub stream_id: &'a str,
}

fn slots() -> &'static Mutex<HashMap<String, PendingPause>> {
    static SLOTS: OnceLock<Mutex<HashMap<String, PendingPause>>> = OnceLock::new();
    SLOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn set(turn_id: &str, pause: PendingPause) -> bool {
    let Ok(mut slots) = slots().lock() else {
        return false;
    };
    if slots.contains_key(turn_id) {
        return false;
    }
    slots.insert(turn_id.to_string(), pause);
    true
}

pub fn waiting(turn_id: &str) -> bool {
    slots()
        .lock()
        .is_ok_and(|slots| slots.contains_key(turn_id))
}

pub fn take(turn_id: &str) -> Option<PendingPause> {
    slots().lock().ok()?.remove(turn_id)
}

fn pausable_turns() -> &'static Mutex<HashMap<String, String>> {
    static TURNS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    TURNS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct Pausable(String);

impl Drop for Pausable {
    fn drop(&mut self) {
        if let Ok(mut turns) = pausable_turns().lock() {
            turns.remove(&self.0);
        }
    }
}

pub fn pausable(turn_id: &str, thread: &str) -> Pausable {
    if let Ok(mut turns) = pausable_turns().lock() {
        turns.insert(turn_id.to_string(), thread.to_string());
    }
    Pausable(turn_id.to_string())
}

pub fn ask(turn_id: &str, pause: PendingPause) -> bool {
    let Ok(turns) = pausable_turns().lock() else {
        return false;
    };
    turns.contains_key(turn_id) && set(turn_id, pause)
}

pub fn pausable_turn(thread: &str) -> Option<String> {
    let turns = pausable_turns().lock().ok()?;
    turns
        .iter()
        .find(|(_, running)| *running == thread)
        .map(|(turn_id, _)| turn_id.clone())
}

pub fn owner_asked(turn_id: &str) -> bool {
    slots()
        .lock()
        .is_ok_and(|slots| slots.get(turn_id).is_some_and(|pause| pause.by_owner))
}

pub fn withdraw_owner_requests(thread: &str) -> Vec<PendingPause> {
    let Ok(mut slots) = slots().lock() else {
        return Vec::new();
    };
    let asked: Vec<String> = slots
        .iter()
        .filter(|(_, pause)| pause.by_owner && pause.browser_id == thread)
        .map(|(turn_id, _)| turn_id.clone())
        .collect();
    asked
        .iter()
        .filter_map(|turn_id| slots.remove(turn_id))
        .collect()
}

pub fn message(
    pause: &PendingPause,
    speaker: &Speaker<'_>,
    process_steps: &[Value],
    attachments: Vec<Value>,
) -> Value {
    json!({
        "id": uuid(),
        "owner": speaker.owner,
        "threadId": speaker.thread,
        "botId": speaker.bot_id,
        "botName": speaker.bot_name,
        "botRole": speaker.bot_role,
        "role": "assistant",
        "text": pause.text,
        "processSteps": process_steps,
        "streamId": speaker.stream_id,
        "turnId": speaker.turn_id,
        "createdAt": iso_now(),
        "attachments": attachments,
        "reaction": Value::Null
    })
}

pub fn open_handoff(
    store: &Store,
    speaker: &Speaker<'_>,
    pause: &PendingPause,
    message: &Value,
) -> Result<(), String> {
    let turn = store
        .get("turns", speaker.turn_id)
        .ok_or_else(|| "The turn for this handoff is unavailable.".to_string())?;
    let message_id = message["id"].as_str().unwrap_or_default().to_string();
    super::browser_handoff::supersede_thread(
        store,
        None,
        speaker.thread,
        super::browser_handoff::Ending::Superseded,
    );
    store.put("messages", &message_id, message)?;
    let record = json!({
        "id": speaker.turn_id,
        "owner": speaker.owner,
        "threadId": speaker.thread,
        "browserId": pause.browser_id,
        "byOwner": pause.by_owner,
        "resume": pause.resume,
        "status": "pending",
        "createdAt": iso_now(),
        "expiresAt": iso(now() + chrono::Duration::minutes(HANDOFF_MINUTES))
    });
    if let Err(error) = store.put("browser_handoffs", speaker.turn_id, &record) {
        let _ = store.delete("messages", &message_id);
        return Err(error);
    }
    let mut waiting = turn;
    if let Some(object) = waiting.as_object_mut() {
        object.insert("status".to_string(), json!("waiting"));
        object.insert("waitingReason".to_string(), json!("question"));
        object.insert("handoffBrowserId".to_string(), json!(pause.browser_id));
        object.insert("handoffMessageId".to_string(), json!(message_id));
        object.insert("finishedAt".to_string(), Value::Null);
        object.insert("error".to_string(), Value::Null);
    }
    if let Err(error) = store.put("turns", speaker.turn_id, &waiting) {
        let _ = store.delete("browser_handoffs", speaker.turn_id);
        let _ = store.delete("messages", &message_id);
        return Err(error);
    }
    Ok(())
}
