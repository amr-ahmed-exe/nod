use super::{bots, text};
use crate::db::Store;
use serde_json::{Value, json};

pub const MAX_TAGS: usize = 100;
pub const MAX_BOTS: usize = 5;
const NAME_CHARS: usize = 100;

pub struct Refusal {
    pub status: u16,
    pub error: String,
}

pub struct Tags {
    pub pins: Vec<Value>,
    pub bots: Vec<Value>,
}

fn refuse(status: u16, error: impl Into<String>) -> Refusal {
    Refusal {
        status,
        error: error.into(),
    }
}

fn is_at_sign(raw: &str, offset: usize) -> bool {
    let mut unit = 0;
    for ch in raw.chars() {
        if unit > offset {
            return false;
        }
        if unit == offset {
            return ch == '@';
        }
        unit += ch.len_utf16();
    }
    false
}

fn leading_units(raw: &str) -> usize {
    raw.chars()
        .take_while(|ch| ch.is_whitespace())
        .map(char::len_utf16)
        .sum()
}

fn whole(item: &Value, key: &str, tag: usize) -> Result<Option<usize>, Refusal> {
    match item.get(key).filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
            .map(Some)
            .ok_or_else(|| {
                refuse(
                    400,
                    format!("Tag {tag} needs {key} to be a whole number from 0 up."),
                )
            }),
    }
}

pub fn read(store: &Store, body: &Value, raw: &str) -> Result<Option<Tags>, Refusal> {
    let Some(value) = body.get("mentions").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Some(items) = value.as_array() else {
        return Err(refuse(400, "mentions must be a list of tags."));
    };
    if items.is_empty() {
        return Ok(None);
    }
    if items.len() > MAX_TAGS {
        return Err(refuse(
            400,
            format!(
                "A message can carry at most {MAX_TAGS} tags; this one has {}.",
                items.len()
            ),
        ));
    }
    let trimmed = leading_units(raw);
    let mut pins: Vec<Value> = Vec::with_capacity(items.len());
    let mut found: Vec<Value> = Vec::new();
    let mut offsets: Vec<usize> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let tag = index + 1;
        let bot_id = text(item, "botId").trim().to_string();
        let name = text(item, "name");
        let length = name.chars().count();
        if bot_id.is_empty() || length == 0 || length > NAME_CHARS {
            return Err(refuse(
                400,
                format!("Tag {tag} needs a botId and a name of 1 to {NAME_CHARS} characters."),
            ));
        }
        let Some(offset) = whole(item, "offset", tag)? else {
            return Err(refuse(400, format!("Tag {tag} needs an offset.")));
        };
        let display_offset = whole(item, "displayOffset", tag)?;
        let Some(bot) = bots::get_bot(store, &bot_id).filter(|bot| text(bot, "role") != "main")
        else {
            return Err(refuse(
                409,
                format!(
                    "The tagged bot {name} is not available. Remove the tag or select the bot again."
                ),
            ));
        };
        let current = text(&bot, "name");
        if current.to_lowercase() != name.to_lowercase() {
            return Err(refuse(
                409,
                format!(
                    "The tag {name} no longer matches the bot named {current}. Select the bot again."
                ),
            ));
        }
        if !is_at_sign(raw, offset) {
            return Err(refuse(
                400,
                format!(
                    "Tag {tag} ({name}) points at offset {offset}, which is not an @ in the message text."
                ),
            ));
        }
        if offsets.contains(&offset) {
            return Err(refuse(
                400,
                format!("Tag {tag} ({name}) points at the same @ as an earlier tag."),
            ));
        }
        offsets.push(offset);
        let mut pin = json!({ "botId": bot_id, "name": name, "offset": offset - trimmed });
        if let Some(display) = display_offset {
            pin["displayOffset"] = json!(display);
        }
        pins.push(pin);
        if !found
            .iter()
            .any(|known| text(known, "id") == text(&bot, "id"))
        {
            found.push(bot);
        }
    }
    if found.len() > MAX_BOTS {
        return Err(refuse(
            400,
            format!(
                "Tag at most {MAX_BOTS} different bots in one message; this one tags {}.",
                found.len()
            ),
        ));
    }
    Ok(Some(Tags { pins, bots: found }))
}
