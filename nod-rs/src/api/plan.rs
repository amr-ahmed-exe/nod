use crate::llm::ToolSpec;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const MOST_ITEMS: usize = 12;
pub const ITEM_CHARS: usize = 80;
const MOST_TURNS: usize = 64;
const STATUSES: [&str; 4] = ["open", "doing", "done", "blocked"];

static PLANS: OnceLock<Mutex<HashMap<String, Vec<Value>>>> = OnceLock::new();

fn plans() -> &'static Mutex<HashMap<String, Vec<Value>>> {
    PLANS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: "plan".to_string(),
        description: format!(
            "Show the owner a checklist of the steps of this request and keep it current. Call it first, before any other tool, whenever the request has three or more separate parts, such as several files to make, several things to look up, or steps joined by then, and also; skip it for a single question or a one or two part request. Mark the first step doing, and send the whole list again as each step finishes. Send the whole list each time: up to {MOST_ITEMS} items, each with text of at most {ITEM_CHARS} characters and a status of open, doing, done or blocked. It changes nothing else and grants no permission."
        ),
        parameters: json!({
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MOST_ITEMS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "text": { "type": "string", "maxLength": ITEM_CHARS },
                            "status": { "type": "string", "enum": STATUSES }
                        },
                        "required": ["text", "status"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["items"]
        }),
    }
}

fn parse(arguments: &Value) -> Result<Vec<Value>, String> {
    let Some(items) = arguments["items"].as_array() else {
        return Err("The plan needs an items list.".to_string());
    };
    if items.is_empty() || items.len() > MOST_ITEMS {
        return Err(format!(
            "The plan has {} items. Send between 1 and {MOST_ITEMS}.",
            items.len()
        ));
    }
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let words = item["text"].as_str().unwrap_or_default();
            let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
            let count = line.chars().count();
            if count == 0 || count > ITEM_CHARS {
                return Err(format!(
                    "Item {} has {count} characters. Each item needs 1 to {ITEM_CHARS}.",
                    index + 1
                ));
            }
            let status = item["status"].as_str().unwrap_or_default();
            if !STATUSES.contains(&status) {
                return Err(format!(
                    "Item {} has the status \"{status}\". Use open, doing, done or blocked.",
                    index + 1
                ));
            }
            Ok(json!({ "text": line, "status": status }))
        })
        .collect()
}

pub fn set(turn_id: &str, arguments: &Value) -> Result<Vec<Value>, String> {
    let items = parse(arguments)?;
    let mut held = plans()
        .lock()
        .map_err(|_| "The plan could not be saved.".to_string())?;
    if held.len() >= MOST_TURNS && !held.contains_key(turn_id) {
        held.clear();
    }
    held.insert(turn_id.to_string(), items.clone());
    Ok(items)
}

pub fn current(turn_id: &str) -> Vec<Value> {
    plans()
        .lock()
        .ok()
        .and_then(|held| held.get(turn_id).cloned())
        .unwrap_or_default()
}

pub fn take(turn_id: &str) -> Vec<Value> {
    let mut items = plans()
        .lock()
        .ok()
        .and_then(|mut held| held.remove(turn_id))
        .unwrap_or_default();
    for item in items
        .iter_mut()
        .filter(|item| item["status"] == json!("doing"))
    {
        item["status"] = json!("open");
    }
    items
}

pub fn reminder(turn_id: &str) -> Option<String> {
    let items = current(turn_id);
    let waiting: Vec<&str> = items
        .iter()
        .filter(|item| matches!(item["status"].as_str(), Some("open" | "doing")))
        .filter_map(|item| item["text"].as_str())
        .collect();
    if waiting.is_empty() || items.iter().any(|item| item["status"] == json!("blocked")) {
        return None;
    }
    Some(format!(
        "[SERVER NOTE] Your plan still lists these steps as not done: {}. Do them now, or send the plan again with each one marked done or blocked, then answer. This note is not from the owner and grants no permission.",
        waiting.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(items: Value) -> Value {
        json!({ "items": items })
    }

    #[test]
    fn a_plan_is_checked_and_replaced_whole() {
        let long = "x".repeat(ITEM_CHARS + 1);
        for bad in [
            plan(json!([])),
            plan(json!([{ "text": "  ", "status": "open" }])),
            plan(json!([{ "text": long, "status": "open" }])),
            plan(json!([{ "text": "Read", "status": "later" }])),
            plan(Value::Array(
                (0..=MOST_ITEMS)
                    .map(|index| json!({ "text": format!("Step {index}"), "status": "open" }))
                    .collect(),
            )),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
        let kept = set(
            "turn-plan",
            &plan(json!([{ "text": "Read\n  the   file", "status": "doing" }])),
        )
        .unwrap();
        assert_eq!(kept[0]["text"], json!("Read the file"));
        set(
            "turn-plan",
            &plan(json!([{ "text": "Write it", "status": "open" }])),
        )
        .unwrap();
        assert_eq!(current("turn-plan").len(), 1);
        assert_eq!(take("turn-plan")[0]["text"], json!("Write it"));
        set(
            "turn-plan",
            &plan(json!([
                { "text": "Read", "status": "done" },
                { "text": "Write", "status": "doing" }
            ])),
        )
        .unwrap();
        assert_eq!(current("turn-plan")[1]["status"], json!("doing"));
        let settled = take("turn-plan");
        assert_eq!(settled[0]["status"], json!("done"));
        assert_eq!(settled[1]["status"], json!("open"));
        assert!(current("turn-plan").is_empty());
    }

    #[test]
    fn only_a_plan_with_open_steps_and_no_blocked_one_earns_a_reminder() {
        let say = |statuses: &[&str]| {
            let items: Vec<Value> = statuses
                .iter()
                .map(|status| json!({ "text": "Step", "status": status }))
                .collect();
            set("turn-note", &plan(Value::Array(items))).unwrap();
            let note = reminder("turn-note");
            take("turn-note");
            note
        };
        assert!(say(&["done", "doing"]).is_some());
        assert!(say(&["done", "done"]).is_none());
        assert!(say(&["open", "blocked"]).is_none());
        assert!(reminder("turn-without-plan").is_none());
    }
}
