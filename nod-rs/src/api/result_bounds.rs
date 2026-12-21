use serde_json::{Value, json};

const STRING_CHARS: usize = 2_000;
const ARRAY_ITEMS: usize = 50;
const SMALLEST_STRING: usize = 40;
const SMALLEST_ARRAY: usize = 2;
const HEAD_SLACK: usize = 200;

fn size(value: &Value) -> usize {
    value.to_string().chars().count()
}

fn shrink(value: &Value, string_chars: usize, array_items: usize) -> Value {
    match value {
        Value::String(text) => {
            let total = text.chars().count();
            if total <= string_chars {
                return value.clone();
            }
            let head: String = text.chars().take(string_chars).collect();
            Value::String(format!(
                "{head} [{} characters left out]",
                total - string_chars
            ))
        }
        Value::Array(items) => {
            let mut kept: Vec<Value> = items
                .iter()
                .take(array_items)
                .map(|item| shrink(item, string_chars, array_items))
                .collect();
            if items.len() > array_items {
                kept.push(json!({ "_left_out": items.len() - array_items }));
            }
            Value::Array(kept)
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), shrink(item, string_chars, array_items)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn bounded_json(value: &Value, max_chars: usize) -> Value {
    if size(value) <= max_chars {
        return value.clone();
    }
    let (mut string_chars, mut array_items) = (STRING_CHARS, ARRAY_ITEMS);
    loop {
        let shrunk = shrink(value, string_chars, array_items);
        if size(&shrunk) <= max_chars {
            return shrunk;
        }
        if string_chars <= SMALLEST_STRING && array_items <= SMALLEST_ARRAY {
            break;
        }
        string_chars = (string_chars / 2).max(SMALLEST_STRING);
        array_items = (array_items / 2).max(SMALLEST_ARRAY);
    }
    let whole = value.to_string();
    let mut kept = max_chars.saturating_sub(HEAD_SLACK);
    loop {
        let cut =
            json!({ "_truncated": true, "head": whole.chars().take(kept).collect::<String>() });
        if kept == 0 || size(&cut) <= max_chars {
            return cut;
        }
        kept /= 2;
    }
}

pub fn bounded_json_with_note(value: &Value, max_chars: usize, note: &str) -> Value {
    if size(value) <= max_chars {
        return value.clone();
    }
    let room = max_chars.saturating_sub(size(&json!({ "note": note, "result": null })));
    json!({ "note": note, "result": bounded_json(value, room) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_result_is_still_valid_json_within_the_limit() {
        let small = json!({ "ok": true, "items": [1, 2, 3] });
        assert_eq!(bounded_json(&small, 1_000), small);

        let long_text = json!({ "body": "x".repeat(10_000), "id": 7 });
        let cut = bounded_json(&long_text, 3_000);
        assert!(size(&cut) <= 3_000);
        assert_eq!(cut["id"], json!(7));
        assert!(
            cut["body"]
                .as_str()
                .unwrap()
                .ends_with("[8000 characters left out]")
        );

        let many = json!({ "rows": (0..500).map(|n| json!({ "n": n })).collect::<Vec<_>>() });
        let cut = bounded_json(&many, 600);
        assert!(size(&cut) <= 600);
        let rows = cut["rows"].as_array().unwrap();
        assert_eq!(rows[0]["n"], json!(0));
        assert!(rows.last().unwrap().get("_left_out").is_some());

        let wide = json!({ "rows": (0..400).map(|n| json!({ "name": "y".repeat(300), "n": n })).collect::<Vec<_>>() });
        for limit in [500, 5_000, 20_000] {
            let cut = bounded_json(&wide, limit);
            assert!(size(&cut) <= limit, "{limit}");
            assert!(serde_json::from_str::<Value>(&cut.to_string()).is_ok());
        }

        let flat: serde_json::Map<String, Value> = (0..5_000)
            .map(|n| (format!("key{n}"), json!("value \"quoted\"")))
            .collect();
        let cut = bounded_json(&Value::Object(flat), 1_000);
        assert!(size(&cut) <= 1_000);
        assert_eq!(cut["_truncated"], json!(true));
    }

    #[test]
    fn a_long_app_result_keeps_its_note_and_stays_valid_json() {
        let small = json!({ "messages": [1, 2] });
        assert_eq!(bounded_json_with_note(&small, 1_000, "note"), small);

        let long = json!({ "messages": (0..200).map(|n| json!({ "id": n, "body": "z".repeat(900) })).collect::<Vec<_>>() });
        let cut = bounded_json_with_note(&long, 8_000, "Ask for fewer items.");
        assert!(size(&cut) <= 8_000);
        assert_eq!(cut["note"], json!("Ask for fewer items."));
        assert!(cut["result"]["messages"].as_array().unwrap().len() < 200);
        assert!(serde_json::from_str::<Value>(&cut.to_string()).is_ok());
    }
}
