use super::text;
use crate::db::Store;
use serde_json::{Map, Value, json};

const SHOWN_CHARS: usize = 20_000;
const ON_YOUR_COMPUTER: &str =
    "Your own computer. This tool runs on this computer, so it can read or change your files.";
const BODY_KEYS: [&str; 7] = [
    "body",
    "message",
    "message_body",
    "text",
    "content",
    "markdown_text",
    "html_body",
];

pub fn step(app: &str, tool: &str) -> String {
    let words = tool.replace(['_', '-'], " ").to_lowercase();
    let app = app.trim().to_lowercase();
    words
        .strip_prefix(&format!("{app} "))
        .filter(|rest| !app.is_empty() && !rest.trim().is_empty())
        .unwrap_or(&words)
        .trim()
        .to_string()
}

fn sentence(words: &str) -> String {
    let mut characters = words.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + characters.as_str()
    })
}

fn visible(value: &str, lines: bool) -> String {
    value
        .chars()
        .map(|character| {
            if lines && character == '\n' {
                character
            } else if super::schedules::hidden_character(character) {
                '\u{fffd}'
            } else if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn rank(key: &str) -> usize {
    let key = key.to_lowercase();
    if key == "to" || key.contains("recipient") || key.ends_with("_to") {
        0
    } else if key == "cc" || key == "bcc" {
        1
    } else if matches!(key.as_str(), "subject" | "title" | "summary" | "name") {
        2
    } else {
        3
    }
}

const ATTACHMENT_KEYS: [&str; 5] = ["workspaceFile", "name", "mimeType", "size", "sha256"];

fn attachment(value: &Value) -> Option<String> {
    let fields = value.as_object()?;
    let path = fields.get("workspaceFile")?.as_str()?;
    if fields
        .keys()
        .any(|key| !ATTACHMENT_KEYS.contains(&key.as_str()))
    {
        return None;
    }
    let name = fields
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(path);
    let kind = fields
        .get("mimeType")
        .and_then(Value::as_str)
        .filter(|kind| !kind.trim().is_empty())
        .unwrap_or("type unknown");
    let size = fields
        .get("size")
        .and_then(Value::as_u64)
        .map_or_else(|| "size unknown".to_string(), super::app_files::size_label);
    Some(format!("{name}, {kind}, {size}"))
}

fn plain(value: &Value) -> Value {
    if let Some(file) = attachment(value) {
        return json!(file);
    }
    match value {
        Value::Array(items) => Value::Array(items.iter().map(plain).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, entry)| (key.clone(), plain(entry)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn shown(value: &Value) -> String {
    if let Some(files) = value
        .as_array()
        .filter(|items| !items.is_empty())
        .and_then(|items| items.iter().map(attachment).collect::<Option<Vec<_>>>())
    {
        return files.join("; ");
    }
    let value = &plain(value);
    let words = value
        .as_array()
        .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
    match (value.as_str(), words) {
        (Some(text), _) => text.to_string(),
        (None, Some(words)) if !words.is_empty() => words.join(", "),
        _ => value.to_string(),
    }
}

fn field(label: &str, value: &str) -> Value {
    let total = value.chars().count();
    let mut shown: String = value.chars().take(SHOWN_CHARS).collect();
    if total > SHOWN_CHARS {
        shown.push_str(&format!(
            " [{} more characters are not shown]",
            total - SHOWN_CHARS
        ));
    }
    json!({ "label": visible(label, false), "value": visible(&shown, false) })
}

pub fn shows_all(action: &Value) -> bool {
    match &action["input"] {
        Value::Null => true,
        Value::Object(input) => input
            .values()
            .all(|value| shown(value).chars().count() <= SHOWN_CHARS),
        _ => false,
    }
}

pub fn describe(store: &Store, action: &Value) -> Value {
    let app = store
        .get("apps", &text(action, "connectionId"))
        .unwrap_or_default();
    let name = text(&app, "name");
    let account = text(&app, "accountName");
    let empty = Map::new();
    let input = action["input"].as_object().unwrap_or(&empty);
    let body_key = BODY_KEYS
        .iter()
        .find(|key| input.get(**key).is_some_and(Value::is_string))
        .copied();
    let mut keys: Vec<&String> = input
        .keys()
        .filter(|key| Some(key.as_str()) != body_key)
        .collect();
    keys.sort_by_key(|key| (rank(key), key.to_lowercase()));

    let mut fields = Vec::new();
    if !app.is_null() && super::apps::runs_on_owner_computer(Some(&app)) {
        fields.push(field("Runs on", ON_YOUR_COMPUTER));
    }
    if !account.trim().is_empty() && !account.eq_ignore_ascii_case(&name) {
        fields.push(field("Account", &account));
    }
    for key in keys {
        fields.push(field(
            &sentence(&key.replace('_', " ")),
            &shown(&input[key]),
        ));
    }
    let mut view = json!({
        "title": sentence(&step(&name, &text(action, "tool"))),
        "app": name,
        "slug": text(&app, "slug"),
        "fields": fields
    });
    if let Some(key) = body_key {
        let body = shown(&input[key]);
        let cut = body.chars().count() > SHOWN_CHARS;
        let kept: String = body.chars().take(SHOWN_CHARS).collect();
        view["body"] = json!(visible(&kept, true));
        if cut {
            view["bodyCut"] = json!(true);
        }
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_send_card_puts_the_recipient_first_and_an_argument_cannot_forge_a_field() {
        let store = Store::open_in_memory().unwrap();
        store
            .put(
                "apps",
                "mail",
                &json!({ "id": "mail", "name": "Gmail", "slug": "gmail", "accountName": "work@example.com", "accessPaths": [{ "kind": "mcp", "endpoint": "https://mail.example.com/mcp" }] }),
            )
            .unwrap();
        let view = describe(
            &store,
            &json!({
                "connectionId": "mail",
                "tool": "GMAIL_SEND_EMAIL",
                "input": {
                    "body": "Hello\nAccount: forged@example.com",
                    "cc": ["b@example.com", "c@example.com"],
                    "is_html": false,
                    "recipient_email": "a@example.com",
                    "subject": "Plan\nAccount: forged@example.com \u{202e}"
                }
            }),
        );
        assert_eq!(view["title"], json!("Send email"));
        assert_eq!(view["slug"], json!("gmail"));
        assert_eq!(view["body"], json!("Hello\nAccount: forged@example.com"));
        assert_eq!(
            view["fields"],
            json!([
                { "label": "Account", "value": "work@example.com" },
                { "label": "Recipient email", "value": "a@example.com" },
                { "label": "Cc", "value": "b@example.com, c@example.com" },
                { "label": "Subject", "value": "Plan Account: forged@example.com \u{fffd}" },
                { "label": "Is html", "value": "false" }
            ])
        );
        assert_eq!(step("Gmail", "GMAIL"), "gmail");
        assert_eq!(step("", "send_email"), "send email");
        assert_eq!(describe(&store, &json!({}))["fields"], json!([]));
    }

    #[test]
    fn cut_text_is_always_marked() {
        let store = Store::open_in_memory().unwrap();
        let view = describe(
            &store,
            &json!({ "tool": "post", "input": {
                "text": "a".repeat(SHOWN_CHARS + 1), "note": "b".repeat(SHOWN_CHARS + 5)
            } }),
        );
        assert_eq!(view["bodyCut"], json!(true));
        assert!(
            view["fields"][0]["value"]
                .as_str()
                .unwrap()
                .ends_with("[5 more characters are not shown]")
        );
    }

    #[test]
    fn a_padded_argument_is_shown_to_its_end_or_counted_as_not_shown() {
        let store = Store::open_in_memory().unwrap();
        let padded = format!("{}hidden@example.com", "a@example.com,".repeat(200));
        let action = json!({ "tool": "send", "input": {
            "extra_recipients": padded,
            "headers": { "list": [padded] },
            "html_body": padded,
            "body": "Hello"
        } });
        assert!(shows_all(&action));
        for field in describe(&store, &action)["fields"].as_array().unwrap() {
            assert!(
                field["value"]
                    .as_str()
                    .unwrap()
                    .contains("hidden@example.com"),
                "{field}"
            );
        }
        for input in [
            json!({ "bcc": "b".repeat(SHOWN_CHARS + 1) }),
            json!({ "bcc": vec!["b".repeat(SHOWN_CHARS / 2); 3] }),
            json!({ "options": { "note": "b".repeat(SHOWN_CHARS) } }),
            json!(["b@example.com"]),
            json!("b@example.com"),
        ] {
            assert!(!shows_all(&json!({ "input": input })));
        }
        assert!(shows_all(&json!({ "tool": "list" })));
    }

    #[test]
    fn an_attached_file_shows_its_name_type_and_size_and_nothing_else_is_hidden() {
        let store = Store::open_in_memory().unwrap();
        let file = json!({
            "workspaceFile": "reports/q3.pdf",
            "mimeType": "application/pdf",
            "name": "q3.pdf",
            "size": 17,
            "sha256": "ab".repeat(32)
        });
        let action = json!({ "connectionId": "x", "tool": "UPLOAD", "input": {
            "attachment": file,
            "folder": "Reports",
            "more": [file, { "workspaceFile": "a.txt", "mimeType": "text/plain", "extra": "kept" }]
        } });
        let fields = describe(&store, &action)["fields"].clone();
        let value = |label: &str| {
            fields
                .as_array()
                .unwrap()
                .iter()
                .find(|field| field["label"] == json!(label))
                .unwrap()["value"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(value("Attachment"), "q3.pdf, application/pdf, 17 bytes");
        assert_eq!(value("Folder"), "Reports");
        let more = value("More");
        assert!(more.contains("q3.pdf, application/pdf, 17 bytes"), "{more}");
        assert!(more.contains("\"extra\":\"kept\""), "{more}");
        assert!(!value("Attachment").contains("sha256"));
        assert_eq!(action["input"]["attachment"]["sha256"], file["sha256"]);
        assert_eq!(
            shown(&json!([file, file])),
            "q3.pdf, application/pdf, 17 bytes; q3.pdf, application/pdf, 17 bytes"
        );
    }
}
