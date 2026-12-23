use crate::db::Store;
use crate::util::{base64_encode, sha256_hex};
use serde_json::{Value, json};

const COLLECTION: &str = "opencode_sessions";
const EARLIER_CHARS: usize = 12_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub session: String,
    pub sent: String,
    pub cost: f64,
    pub at: String,
}

fn rows(store: &Store, thread: Option<&str>) -> Vec<Value> {
    match thread {
        Some(thread) => store.matching_field(COLLECTION, "threadId", &[thread.to_string()]),
        None => store.all(COLLECTION),
    }
}

fn is_gone(row: &Value) -> bool {
    row["gone"] == json!(true)
}

pub fn load(store: &Store, thread: &str) -> Option<Saved> {
    let row = rows(store, Some(thread))
        .into_iter()
        .find(|row| !is_gone(row) && row["sent"] != json!(""))?;
    let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
    Some(Saved {
        session: text("sessionId")?,
        sent: text("sent")?,
        cost: row.get("cost").and_then(Value::as_f64).unwrap_or(0.0),
        at: text("at").unwrap_or_default(),
    })
}

fn row(thread: &str, saved: &Saved) -> Value {
    json!({
        "owner": crate::api::OWNER,
        "threadId": thread,
        "sessionId": saved.session,
        "sent": saved.sent,
        "cost": saved.cost,
        "at": saved.at,
        "gone": false,
    })
}

pub fn opened(store: &Store, thread: &str, session: &str) {
    forget(store, Some(thread));
    let new = Saved {
        session: session.to_string(),
        sent: String::new(),
        cost: 0.0,
        at: String::new(),
    };
    if let Err(error) = store.put(COLLECTION, session, &row(thread, &new)) {
        eprintln!("Could not remember the OpenCode session of this chat: {error}");
    }
}

pub fn save(store: &Store, thread: &str, saved: &Saved) {
    let kept = store.transition_doc_tx(COLLECTION, &saved.session, |current| {
        Ok((!is_gone(current)).then(|| row(thread, saved)))
    });
    if let Err((_, error)) = kept {
        eprintln!("Could not remember the OpenCode session of this chat: {error}");
    }
}

pub fn forget(store: &Store, thread: Option<&str>) -> bool {
    let live: Vec<Value> = rows(store, thread)
        .into_iter()
        .filter(|row| !is_gone(row))
        .collect();
    for mut row in live.iter().cloned() {
        row["gone"] = json!(true);
        let id = row["sessionId"].as_str().unwrap_or_default().to_string();
        if let Err(error) = store.put(COLLECTION, &id, &row) {
            eprintln!("Could not mark an OpenCode session for deletion: {error}");
        }
    }
    !live.is_empty()
}

pub fn gone(store: &Store) -> Vec<String> {
    rows(store, None)
        .iter()
        .filter(|row| is_gone(row))
        .filter_map(|row| row["sessionId"].as_str().map(str::to_string))
        .collect()
}

pub fn erase(store: &Store, session: &str) {
    store.delete(COLLECTION, session);
}

pub fn fingerprint(message: &str) -> String {
    sha256_hex(message.as_bytes())
}

pub fn continues(history: &[(String, String)], saved: &Saved) -> Option<usize> {
    let current = history.len().checked_sub(1)?;
    (0..current).rev().find(|&index| {
        history[index].0 == "user"
            && fingerprint(&history[index].1) == saved.sent
            && index + 1 < current
            && history[index + 1].0 == "assistant"
    })
}

fn transcript(messages: &[(String, String)]) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0;
    for (role, text) in messages.iter().rev() {
        let speaker = if role == "assistant" {
            "Assistant"
        } else {
            "Owner"
        };
        let line = format!("{speaker}: {}", crate::images::without_pictures(text));
        used += line.chars().count();
        if used > EARLIER_CHARS && !kept.is_empty() {
            break;
        }
        kept.push(line.chars().take(EARLIER_CHARS).collect());
    }
    kept.reverse();
    kept.join("\n\n")
}

fn block(text: impl Into<String>) -> Value {
    json!({ "type": "text", "text": text.into() })
}

pub fn prompt(
    history: &[(String, String)],
    resumed_from: Option<usize>,
    share_earlier: bool,
    context: &str,
) -> Vec<Value> {
    let Some((current, before)) = history.split_last() else {
        return Vec::new();
    };
    let mut blocks = Vec::new();
    match resumed_from {
        Some(index) => {
            let since = before.get(index + 2..).unwrap_or_default();
            if share_earlier && !since.is_empty() {
                blocks.push(block(format!(
                    "Messages in this chat since your last answer, for context only:\n{}",
                    transcript(since)
                )));
            }
        }
        None if share_earlier && !before.is_empty() => blocks.push(block(format!(
            "Earlier messages of this chat, for context only:\n{}",
            transcript(before)
        ))),
        None => {}
    }
    if !context.is_empty() {
        blocks.push(block(context));
    }
    let (text, pictures) = crate::images::tool_result_text(&current.1);
    blocks.push(block(text));
    blocks.extend(pictures.iter().map(|picture| {
        json!({ "type": "image", "data": base64_encode(&picture.data), "mimeType": picture.mime })
    }));
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(rows: &[(&str, &str)]) -> Vec<(String, String)> {
        rows.iter()
            .map(|(role, text)| (role.to_string(), text.to_string()))
            .collect()
    }

    fn saved(sent: &str) -> Saved {
        Saved {
            session: "ses_1".into(),
            sent: fingerprint(sent),
            cost: 0.0,
            at: String::new(),
        }
    }

    #[test]
    fn a_session_resumes_only_after_the_message_it_answered_and_never_after_an_edit_or_a_retry() {
        let answered = history(&[("user", "first"), ("assistant", "one"), ("user", "second")]);
        assert_eq!(continues(&answered, &saved("first")), Some(0));
        let regenerated = history(&[("user", "first")]);
        assert_eq!(continues(&regenerated, &saved("first")), None);
        let edited = history(&[("user", "start"), ("assistant", "ok"), ("user", "changed")]);
        assert_eq!(continues(&edited, &saved("original")), None);
        let unanswered = history(&[("user", "first"), ("user", "second")]);
        assert_eq!(continues(&unanswered, &saved("first")), None);
    }

    #[test]
    fn earlier_messages_are_left_out_when_the_chat_read_private_data() {
        let rows = history(&[
            ("user", "read my mail"),
            ("assistant", "the code is 991"),
            ("user", "open example.com"),
        ]);
        let shared = serde_json::to_string(&prompt(&rows, None, true, "")).unwrap();
        assert!(shared.contains("991") && shared.contains("open example.com"));
        let held = serde_json::to_string(&prompt(&rows, None, false, "")).unwrap();
        assert!(
            !held.contains("991") && !held.contains("read my mail"),
            "{held}"
        );
        assert!(held.contains("open example.com"));
    }
}
