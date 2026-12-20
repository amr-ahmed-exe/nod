use super::presentation_schema as schema;
use crate::util::is_uuid;
use serde_json::{Map, Value, json};

const APP_PAGES: [&str; 16] = [
    "/",
    "/tasks",
    "/apps",
    "/channels",
    "/usage",
    "/vault",
    "/jobs",
    "/pages",
    "/artifacts",
    "/settings",
    "/settings/notifications",
    "/settings/models",
    "/settings/voice",
    "/settings/memory",
    "/settings/computer-use",
    "/settings/privacy",
];
const BLOCKED_URL_PARTS: [&str; 30] = [
    "token",
    "secret",
    "password",
    "passcode",
    "credential",
    "signature",
    "session",
    "authorization",
    "api_key",
    "api-key",
    "apikey",
    "/vault",
    "/login",
    "/signin",
    "/oauth",
    "/auth",
    "/approval",
    "/payment",
    "/unsubscribe",
    "/reset",
    "/invite",
    "/consent",
    "/logout",
    "/api/artifacts",
    "key=",
    "code=",
    "sig=",
    "jwt=",
    "state=",
    "nonce=",
];
const MAX_ITEMS: usize = 20;
const MAX_CARD_BYTES: usize = 24 * 1024;
const MAX_SENTENCES: usize = 3;

pub(super) struct Check<'a> {
    problems: &'a mut Vec<String>,
}

impl Check<'_> {
    pub(super) fn problem(&mut self, path: &str, message: &str) {
        self.problems.push(format!("{path}: {message}"));
    }

    pub(super) fn keys(&mut self, path: &str, object: &Map<String, Value>, allowed: &[&str]) {
        for key in object.keys() {
            if !allowed.contains(&key.as_str()) {
                self.problem(&format!("{path}.{key}"), "is not a field of this card");
            }
        }
    }

    pub(super) fn object<'v>(
        &mut self,
        path: &str,
        value: &'v Value,
    ) -> Option<&'v Map<String, Value>> {
        let object = value.as_object();
        if object.is_none() {
            self.problem(path, "must be an object");
        }
        object
    }

    fn string(
        &mut self,
        path: &str,
        object: &Map<String, Value>,
        key: &str,
        max: usize,
        required: bool,
    ) -> Option<String> {
        let full = format!("{path}.{key}");
        match object.get(key) {
            None | Some(Value::Null) => {
                if required {
                    self.problem(&full, "is required");
                }
                None
            }
            Some(Value::String(value)) => {
                let value = value.trim();
                if value.is_empty() {
                    self.problem(&full, "must not be empty");
                    None
                } else if value.chars().count() > max {
                    self.problem(&full, &format!("must be at most {max} characters"));
                    None
                } else if value.chars().any(char::is_control) {
                    self.problem(&full, "must not contain control characters");
                    None
                } else {
                    Some(value.to_string())
                }
            }
            Some(_) => {
                self.problem(&full, "must be text");
                None
            }
        }
    }

    fn short_text(
        &mut self,
        path: &str,
        object: &Map<String, Value>,
        key: &str,
        max: usize,
    ) -> Option<String> {
        let value = self.string(path, object, key, max, false)?;
        if sentences(&value) > MAX_SENTENCES {
            self.problem(
                &format!("{path}.{key}"),
                "must be at most 3 short sentences",
            );
            return None;
        }
        Some(value)
    }

    fn flag(&mut self, path: &str, object: &Map<String, Value>, key: &str) -> Option<bool> {
        match object.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::Bool(value)) => Some(*value),
            Some(_) => {
                self.problem(&format!("{path}.{key}"), "must be true or false");
                None
            }
        }
    }

    fn link(
        &mut self,
        path: &str,
        object: &Map<String, Value>,
        key: &str,
        required: bool,
        allow_page: bool,
    ) -> Option<String> {
        let value = self.string(path, object, key, 2048, required)?;
        if allow_page && APP_PAGES.contains(&value.as_str()) {
            return Some(value);
        }
        if !public_https(&value) {
            self.problem(
                &format!("{path}.{key}"),
                "must be a public HTTPS link without credentials or private paths",
            );
            return None;
        }
        Some(value)
    }

    fn status(&mut self, path: &str, value: &Value) -> Option<Value> {
        let object = self.object(path, value)?;
        self.keys(path, object, &["label", "tone"]);
        let label = self.string(path, object, "label", 40, true);
        if let Some(label) = &label
            && label.split_whitespace().count() > 2
        {
            self.problem(&format!("{path}.label"), "must be one or two words");
        }
        let tone = object
            .get("tone")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !["new", "waiting", "done", "failed"].contains(&tone) {
            self.problem(
                &format!("{path}.tone"),
                "must be new, waiting, done or failed",
            );
        }
        Some(json!({ "label": label?, "tone": tone }))
    }

    fn list<'v>(
        &mut self,
        path: &str,
        object: &'v Map<String, Value>,
        key: &str,
        min: usize,
        max: usize,
    ) -> Vec<&'v Value> {
        let full = format!("{path}.{key}");
        match object.get(key) {
            None | Some(Value::Null) => {
                if min > 0 {
                    self.problem(&full, "is required");
                }
                Vec::new()
            }
            Some(Value::Array(list)) => {
                if list.len() < min || list.len() > max {
                    self.problem(&full, &format!("needs {min} to {max} entries"));
                    return Vec::new();
                }
                list.iter().collect()
            }
            Some(_) => {
                self.problem(&full, "must be a list");
                Vec::new()
            }
        }
    }
}

const LINK_HOLDERS: [&str; 5] = ["sub", "detail", "valueSub", "value", "badge"];

fn take_link(check: &mut Check, path: &str, entry: &mut Map<String, Value>) -> Option<String> {
    for key in LINK_HOLDERS {
        let Some(text) = entry.get(key).and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        let Some(word) = text
            .split_whitespace()
            .find(|word| word.starts_with("https://") || word.starts_with("http://"))
        else {
            continue;
        };
        let link = word.trim_end_matches(['.', ',', ';', ')', ']', '>']);
        if !public_https(link) {
            check.problem(
                &format!("{path}.{key}"),
                "holds a link that is not a public HTTPS link; put the item's own public HTTPS page in url or leave the link out",
            );
            return None;
        }
        let link = link.to_string();
        let rest = text
            .replace(word, " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let rest = rest.trim_matches([' ', '·', '-', ':', '|', '(', ')', ',']);
        if rest.is_empty() {
            entry.remove(key);
        } else {
            entry.insert(key.to_string(), json!(rest));
        }
        return Some(link);
    }
    None
}

fn sentences(value: &str) -> usize {
    let count = value
        .split(['.', '!', '?'])
        .filter(|part| !part.trim().is_empty())
        .count();
    count.max(1)
}

pub(super) fn public_https(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains(['@', ':', '[', ']']) {
        return false;
    }
    let host = authority.to_ascii_lowercase();
    let labels: Vec<&str> = host.trim_end_matches('.').split('.').collect();
    if labels.len() < 2
        || labels.iter().any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        || labels
            .iter()
            .all(|label| label.chars().all(|c| c.is_ascii_digit()))
        || labels
            .last()
            .is_some_and(|last| last.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    if matches!(
        labels.last().copied(),
        Some("local" | "localhost" | "internal" | "lan" | "home" | "corp" | "test" | "invalid")
    ) || ["auth.", "login.", "accounts."]
        .iter()
        .any(|prefix| host.starts_with(prefix))
    {
        return false;
    }
    let tail = rest[end..].to_ascii_lowercase();
    !BLOCKED_URL_PARTS.iter().any(|part| tail.contains(part))
}

fn common(check: &mut Check, object: &Map<String, Value>, card: &mut Map<String, Value>) {
    match object.get("version") {
        None | Some(Value::Null) => {}
        Some(version) if version == &json!(1) => {}
        Some(_) => check.problem("card.version", "must be 1"),
    }
    card.insert("version".to_string(), json!(1));
    if let Some(title) = check.string("card", object, "title", 120, true) {
        card.insert("title".to_string(), json!(title));
    }
    if let Some(caption) = check.short_text("card", object, "caption", 600) {
        card.insert("caption".to_string(), json!(caption));
    }
    if let Some(as_of) = check.string("card", object, "asOf", 120, false) {
        card.insert("asOf".to_string(), json!(as_of));
    }
    let mut sources = Vec::new();
    for (index, source) in check
        .list("card", object, "sources", 0, 8)
        .into_iter()
        .enumerate()
    {
        let path = format!("card.sources[{index}]");
        let Some(source) = check.object(&path, source) else {
            continue;
        };
        check.keys(&path, source, &["label", "url"]);
        let label = check.string(&path, source, "label", 100, true);
        let url = check.link(&path, source, "url", true, false);
        if let (Some(label), Some(url)) = (label, url) {
            sources.push(json!({ "label": label, "url": url }));
        }
    }
    card.insert("sources".to_string(), Value::Array(sources));
}

fn facts(check: &mut Check, object: &Map<String, Value>, card: &mut Map<String, Value>) {
    check.keys(
        "card",
        object,
        &[
            "type",
            "version",
            "title",
            "caption",
            "sources",
            "asOf",
            "status",
            "reference",
            "stats",
            "items",
            "action",
            "note",
        ],
    );
    common(check, object, card);
    let mut detail = 0;
    if let Some(status) = object.get("status").filter(|value| !value.is_null())
        && let Some(status) = check.status("card.status", status)
    {
        card.insert("status".to_string(), status);
    }
    if let Some(reference) = object.get("reference").filter(|value| !value.is_null())
        && let Some(reference) = check.object("card.reference", reference)
    {
        check.keys("card.reference", reference, &["label", "value"]);
        let label = check.string("card.reference", reference, "label", 40, true);
        let value = check.string("card.reference", reference, "value", 80, true);
        if let Some(value) = &value
            && (is_uuid(value) || value.split(['-', ' ']).any(is_uuid))
        {
            check.problem(
                "card.reference.value",
                "must be an external confirmation code, booking reference or order number, never an internal Nod id",
            );
        } else if let (Some(label), Some(value)) = (label, value) {
            detail += 1;
            card.insert(
                "reference".to_string(),
                json!({ "label": label, "value": value }),
            );
        }
    }
    let mut stats = Vec::new();
    for (index, stat) in check
        .list("card", object, "stats", 0, 4)
        .into_iter()
        .enumerate()
    {
        let path = format!("card.stats[{index}]");
        let Some(stat) = check.object(&path, stat) else {
            continue;
        };
        check.keys(&path, stat, &["label", "value", "sub"]);
        let label = check.string(&path, stat, "label", 40, true);
        let value = check.string(&path, stat, "value", 24, true);
        let sub = check.string(&path, stat, "sub", 60, false);
        if let (Some(label), Some(value)) = (label, value) {
            let mut entry = json!({ "label": label, "value": value });
            if let Some(sub) = sub {
                entry["sub"] = json!(sub);
            }
            stats.push(entry);
        }
    }
    if !stats.is_empty() {
        detail += 1;
        card.insert("stats".to_string(), Value::Array(stats));
    }
    let mut items = Vec::new();
    for (index, item) in check
        .list("card", object, "items", 0, MAX_ITEMS)
        .into_iter()
        .enumerate()
    {
        let path = format!("card.items[{index}]");
        let Some(item) = check.object(&path, item) else {
            continue;
        };
        check.keys(&path, item, &["label", "value", "strong", "copy"]);
        let label = check.string(&path, item, "label", 80, true);
        let value = check.string(&path, item, "value", 400, true);
        let strong = check.flag(&path, item, "strong");
        let copy = check.flag(&path, item, "copy");
        if let (Some(label), Some(value)) = (label, value) {
            let mut entry = json!({ "label": label, "value": value });
            if let Some(strong) = strong {
                entry["strong"] = json!(strong);
            }
            if let Some(copy) = copy {
                entry["copy"] = json!(copy);
            }
            items.push(entry);
        }
    }
    if !items.is_empty() {
        detail += 1;
        card.insert("items".to_string(), Value::Array(items));
    }
    if detail == 0 {
        check.problem("card", "needs a reference, stats or items");
    }
    if let Some(action) = object.get("action").filter(|value| !value.is_null())
        && let Some(action) = check.object("card.action", action)
    {
        check.keys("card.action", action, &["label", "url"]);
        let label = check.string("card.action", action, "label", 60, false);
        if let Some(url) = check.link("card.action", action, "url", true, true) {
            let mut entry = json!({ "url": url });
            if let Some(label) = label {
                entry["label"] = json!(label);
            }
            card.insert("action".to_string(), entry);
        }
    }
    if let Some(note) = check.short_text("card", object, "note", 220) {
        card.insert("note".to_string(), json!(note));
    }
}

fn items(check: &mut Check, object: &Map<String, Value>, card: &mut Map<String, Value>) {
    check.keys(
        "card",
        object,
        &[
            "type", "version", "title", "caption", "sources", "asOf", "label", "layout", "ranked",
            "items", "note",
        ],
    );
    common(check, object, card);
    if let Some(label) = check.string("card", object, "label", 80, false) {
        card.insert("label".to_string(), json!(label));
    }
    match object.get("layout").and_then(Value::as_str) {
        None => {}
        Some(layout @ ("list" | "tiles")) => {
            card.insert("layout".to_string(), json!(layout));
        }
        Some(_) => check.problem("card.layout", "must be list or tiles"),
    }
    if let Some(ranked) = check.flag("card", object, "ranked") {
        card.insert("ranked".to_string(), json!(ranked));
    }
    let mut rows = Vec::new();
    for (index, row) in check
        .list("card", object, "items", 1, MAX_ITEMS)
        .into_iter()
        .enumerate()
    {
        let path = format!("card.items[{index}]");
        let Some(row) = check.object(&path, row) else {
            continue;
        };
        check.keys(
            &path,
            row,
            &[
                "title", "sub", "badge", "tags", "status", "value", "valueSub", "detail",
                "warning", "url", "route", "location", "facts", "journeys", "image",
            ],
        );
        let mut entry = Map::new();
        if let Some(title) = check.string(&path, row, "title", 120, true) {
            entry.insert("title".to_string(), json!(title));
        }
        for (key, max) in [("sub", 160), ("badge", 24), ("value", 40), ("valueSub", 48)] {
            if let Some(value) = check.string(&path, row, key, max, false) {
                entry.insert(key.to_string(), json!(value));
            }
        }
        for (key, max) in [("detail", 360), ("warning", 200)] {
            if let Some(value) = check.short_text(&path, row, key, max) {
                entry.insert(key.to_string(), json!(value));
            }
        }
        let tags: Vec<Value> = check
            .list(&path, row, "tags", 0, 3)
            .into_iter()
            .enumerate()
            .filter_map(|(tag_index, tag)| {
                let wrapper = Map::from_iter([("tag".to_string(), tag.clone())]);
                check
                    .string(
                        &format!("{path}.tags[{tag_index}]"),
                        &wrapper,
                        "tag",
                        24,
                        true,
                    )
                    .map(Value::from)
            })
            .collect();
        if !tags.is_empty() {
            entry.insert("tags".to_string(), Value::Array(tags));
        }
        if let Some(status) = row.get("status").filter(|value| !value.is_null())
            && let Some(status) = check.status(&format!("{path}.status"), status)
        {
            entry.insert("status".to_string(), status);
        }
        let own_link = row.get("url").is_some_and(|value| !value.is_null());
        if let Some(url) = check.link(&path, row, "url", false, false) {
            entry.insert("url".to_string(), json!(url));
        } else if !own_link && let Some(url) = take_link(check, &path, &mut entry) {
            entry.insert("url".to_string(), json!(url));
        }
        check.fields(&path, row, schema::ITEM_EXTRA, &mut entry);
        rows.push(Value::Object(entry));
    }
    card.insert("items".to_string(), Value::Array(rows));
    if let Some(note) = check.short_text("card", object, "note", 220) {
        card.insert("note".to_string(), json!(note));
    }
}

pub fn validate(value: &Value) -> Result<Value, String> {
    let mut problems = Vec::new();
    let mut card = Map::new();
    let mut check = Check {
        problems: &mut problems,
    };
    let Some(object) = value.as_object() else {
        return Err(format!(
            "The card must be an object with a type of {}.",
            schema::CARD_TYPES.join(", ")
        ));
    };
    match object.get("type").and_then(Value::as_str) {
        Some("facts") => {
            card.insert("type".to_string(), json!("facts"));
            facts(&mut check, object, &mut card);
        }
        Some("items") => {
            card.insert("type".to_string(), json!("items"));
            items(&mut check, object, &mut card);
        }
        Some(other) if schema::fields_of(other).is_some() => {
            let fields = schema::fields_of(other).unwrap_or_default();
            let mut allowed: Vec<&str> = schema::COMMON_KEYS.to_vec();
            allowed.extend(fields.iter().map(|field| field.name));
            check.keys("card", object, &allowed);
            card.insert("type".to_string(), json!(other));
            common(&mut check, object, &mut card);
            check.fields("card", object, fields, &mut card);
            schema::relations(&mut check, other, &card);
        }
        _ => check.problem(
            "card.type",
            &format!("must be one of {}", schema::CARD_TYPES.join(", ")),
        ),
    }
    if problems.is_empty() && Value::Object(card.clone()).to_string().len() > MAX_CARD_BYTES {
        problems.push("card: must fit within 24 KB".to_string());
    }
    if problems.is_empty() {
        Ok(Value::Object(card))
    } else {
        Err(format!("The card was dropped: {}", problems.join("; ")))
    }
}

pub fn pick_choices(card: &Value) -> Vec<Value> {
    if card.get("type").and_then(Value::as_str) == Some("compare") {
        return card
            .get("columns")
            .and_then(Value::as_array)
            .map(|columns| {
                columns
                    .iter()
                    .map(|column| {
                        let label = column
                            .as_str()
                            .or_else(|| column.get("label").and_then(Value::as_str))
                            .unwrap_or_default();
                        let mut choice = json!({ "label": label });
                        if let Some(sub) = column.get("sub").and_then(Value::as_str) {
                            choice["description"] = json!(sub);
                        }
                        choice
                    })
                    .collect()
            })
            .unwrap_or_default();
    }
    if card.get("type").and_then(Value::as_str) != Some("items") {
        return Vec::new();
    }
    card.get("items")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    let field = |key: &str| {
                        row.get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string()
                    };
                    let description = [field("value"), field("sub")]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let mut choice = json!({ "label": field("title") });
                    if !description.is_empty() {
                        choice["description"] =
                            json!(description.chars().take(400).collect::<String>());
                    }
                    choice
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn tool_parameters() -> Value {
    let mut properties = json!({
        "type": { "type": "string", "enum": ["facts", "items", "compare", "draft", "diagram", "chart", "map", "booking", "flights"] },
        "version": { "type": "integer", "enum": [1] },
        "title": { "type": "string" },
        "caption": { "type": "string" },
        "asOf": { "type": "string" },
        "sources": { "type": "array", "maxItems": 8, "items": { "type": "object", "properties": { "label": { "type": "string" }, "url": { "type": "string" } }, "required": ["label", "url"] } },
        "status": { "type": "object", "properties": { "label": { "type": "string" }, "tone": { "type": "string", "enum": ["new", "waiting", "done", "failed"] } }, "required": ["label", "tone"] },
        "reference": { "type": "object", "properties": { "label": { "type": "string" }, "value": { "type": "string" } }, "required": ["label", "value"] },
        "stats": { "type": "array", "maxItems": 4, "items": { "type": "object", "properties": { "label": { "type": "string" }, "value": { "type": "string" }, "sub": { "type": "string" } }, "required": ["label", "value"] } },
        "items": { "type": "array", "maxItems": 20, "items": { "type": "object" }, "description": "facts: [{label, value, strong?, copy?}]. items: [{title, sub?, badge?, tags?, status?, value?, valueSub?, detail?, warning?, url?}]. For each found offer, job, event or course put its own public HTTPS page in url, never in sub or detail; badge is the end date or deadline (such as Ends 30 Jun), value the price or worth, valueSub the condition, sub the place or organizer. When something is not shown on its page, write unknown in that field." },
        "layout": { "type": "string", "enum": ["list", "tiles"] },
        "ranked": { "type": "boolean" },
        "label": { "type": "string" },
        "action": { "type": "object", "properties": { "label": { "type": "string" }, "url": { "type": "string" } }, "required": ["url"] },
        "note": { "type": "string" },
        "columns": { "type": "array", "description": "compare: 2 to 4 columns, each a label string or {label, sub?, image?, url?}" },
        "winner": { "type": "integer", "description": "compare: column index of the recommended option" },
        "rows": { "type": "array", "description": "compare: [{label, values (one per column), best? (column index), amounts? (one number per column)}]" },
        "verdict": { "type": "string", "description": "compare: the one-line recommendation" },
        "via": { "type": "string" },
        "from": { "type": "string" }
    });
    let rest = json!({
        "to": { "type": "array", "items": { "type": "string" }, "description": "draft: recipients" },
        "cc": { "type": "array", "items": { "type": "string" } },
        "subject": { "type": "string" },
        "body": { "type": "string", "description": "draft: the message exactly as written" },
        "attachments": { "type": "array", "items": { "type": "string" } },
        "when": { "type": "string" },
        "open": { "type": "string", "description": "draft: public HTTPS link that opens the draft in its app" },
        "nodes": { "type": "array", "description": "diagram: [{id, label, detail?}]" },
        "edges": { "type": "array", "description": "diagram: [{from, to, label?}] using node ids" },
        "chart": { "type": "string", "enum": ["bar", "line", "pie", "donut"] },
        "xLabel": { "type": "string" },
        "yLabel": { "type": "string" },
        "unit": { "type": "string" },
        "series": { "type": "array", "description": "chart: 1 to 3 series [{id, label, points: [{label, value}]}]" },
        "places": { "type": "array", "description": "map: [{id, name, latitude, longitude, description?, url?}]" },
        "name": { "type": "string", "description": "booking: the stay, venue or reservation" },
        "facts": { "type": "array", "description": "booking: [{label, value}]" },
        "photos": { "type": "array" },
        "notes": { "type": "array", "items": { "type": "string" } },
        "rating": { "type": "object", "description": "booking: {value, scale, count?, sourceLabel, url, summary?}" },
        "alternatives": { "type": "array", "description": "booking: up to 3 other options with the same fields" },
        "options": { "type": "array", "description": "flights: [{id, label?, status?, bookingReference?, price?, baggage?, url?, recommended?, journeys: [{id, label, duration?, segments: [...]}]}]" }
    });
    if let (Some(base), Some(extra)) = (properties.as_object_mut(), rest.as_object()) {
        base.extend(extra.clone());
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": ["type", "title"]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_card_names_every_problem_at_once() {
        let error = validate(&json!({
            "type": "facts",
            "title": "",
            "reference": { "label": "Booking", "value": "d0000001-0000-4000-8000-000000000001" },
            "action": { "url": "http://intranet.local/vault" },
            "pick": true,
            "items": [{ "label": "Date", "value": "5 May" }]
        }))
        .unwrap_err();
        assert!(error.contains("card.title: must not be empty"));
        assert!(error.contains("card.reference.value"));
        assert!(error.contains("card.action.url"));
        assert!(error.contains("card.pick: is not a field"));
    }

    #[test]
    fn a_verified_facts_card_keeps_its_content_and_an_items_card_becomes_choices() {
        let card = validate(&json!({
            "type": "facts",
            "title": "Hotel booked",
            "status": { "label": "Confirmed", "tone": "done" },
            "reference": { "label": "Booking ref", "value": "XK92PL" },
            "items": [{ "label": "Check-in", "value": "5 May", "strong": true }],
            "sources": [{ "label": "Hotel", "url": "https://hotel.example.com/booking" }],
            "action": { "label": "Open Scheduled", "url": "/tasks" }
        }))
        .unwrap();
        assert_eq!(card["reference"]["value"], "XK92PL");
        assert_eq!(card["action"]["url"], "/tasks");
        let options = validate(&json!({
            "type": "items",
            "title": "Flights",
            "items": [
                { "title": "BA 977 on 5 May, return 9 May", "sub": "10:05 to 13:40", "value": "EUR 210" },
                { "title": "LH 400 on 5 May, return 9 May" }
            ]
        }))
        .unwrap();
        let choices = pick_choices(&options);
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0]["label"], "BA 977 on 5 May, return 9 May");
        assert_eq!(choices[0]["description"], "EUR 210 · 10:05 to 13:40");
    }

    #[test]
    fn a_link_written_in_another_field_moves_to_url_or_is_refused_with_its_reason() {
        let card = validate(&json!({
            "type": "items",
            "title": "Jobs",
            "items": [{ "title": "Rust engineer", "sub": "Cairo, hybrid https://jobs.example.com/rust-1", "badge": "Ends 30 Jun" }]
        }))
        .unwrap();
        assert_eq!(card["items"][0]["url"], "https://jobs.example.com/rust-1");
        assert_eq!(card["items"][0]["sub"], "Cairo, hybrid");
        assert_eq!(card["items"][0]["badge"], "Ends 30 Jun");
        let only = validate(&json!({
            "type": "items",
            "title": "Offers",
            "items": [{ "title": "Credits", "sub": "https://ai.example.com/credits." }]
        }))
        .unwrap();
        assert_eq!(only["items"][0]["url"], "https://ai.example.com/credits");
        assert!(only["items"][0].get("sub").is_none());
        let error = validate(&json!({
            "type": "items",
            "title": "Offers",
            "items": [{ "title": "Credits", "sub": "see http://127.0.0.1/credits" }]
        }))
        .unwrap_err();
        assert!(error.contains("card.items[0].sub: holds a link that is not a public HTTPS link"));
    }

    #[test]
    fn private_links_and_long_prose_are_refused() {
        assert!(!public_https("https://127.0.0.1/a"));
        assert!(!public_https("https://example.com/reset?token=abc"));
        assert!(!public_https("https://user@example.com/"));
        assert!(public_https("https://example.com/orders/12"));
        let error = validate(&json!({
            "type": "items",
            "title": "Options",
            "caption": "One. Two. Three. Four.",
            "items": [{ "title": "A" }]
        }))
        .unwrap_err();
        assert!(error.contains("at most 3 short sentences"));
    }

    #[test]
    fn a_compare_card_needs_one_value_per_column_and_columns_become_choices() {
        let card = validate(&json!({
            "type": "compare",
            "title": "Laptops",
            "columns": ["Air", { "label": "Pro", "sub": "EUR 2400", "url": "https://example.com/pro" }],
            "winner": 1,
            "rows": [{ "label": "Battery", "values": ["18 h", "22 h"], "best": 1, "amounts": [18, 22] }],
            "verdict": "The Pro lasts longer."
        }))
        .unwrap();
        let choices = pick_choices(&card);
        assert_eq!(choices[1]["label"], "Pro");
        assert_eq!(choices[1]["description"], "EUR 2400");
        let error = validate(&json!({
            "type": "compare",
            "title": "Laptops",
            "columns": ["Air", "Pro"],
            "winner": 2,
            "rows": [{ "label": "Battery", "values": ["18 h"], "pick": true }]
        }))
        .unwrap_err();
        assert!(error.contains("card.winner: must point to a column"));
        assert!(error.contains("needs 2 to 4 entries"));
        assert!(error.contains("card.rows[0].pick: is not a field"));
    }

    #[test]
    fn a_draft_keeps_its_line_breaks_and_refuses_an_unknown_status() {
        let card = validate(&json!({
            "type": "draft",
            "title": "Reply to Sam",
            "status": "draft",
            "to": ["sam@example.com"],
            "body": "Hi Sam,\n\nThursday works."
        }))
        .unwrap();
        assert_eq!(card["body"], "Hi Sam,\n\nThursday works.");
        let error = validate(&json!({
            "type": "draft",
            "title": "Reply",
            "status": "queued",
            "to": [],
            "body": "x",
            "open": "http://example.com/draft"
        }))
        .unwrap_err();
        assert!(error.contains("card.status: must be one of draft, sent, scheduled"));
        assert!(error.contains("card.to: needs 1 to 20 entries"));
        assert!(error.contains("card.open: must be a public HTTPS link"));
    }

    #[test]
    fn diagram_and_map_cards_check_their_ids_and_coordinates() {
        assert!(
            validate(&json!({
                "type": "diagram",
                "title": "Flow",
                "nodes": [{ "id": "a", "label": "A" }, { "id": "b", "label": "B" }],
                "edges": [{ "from": "a", "to": "b" }]
            }))
            .is_ok()
        );
        let error = validate(&json!({
            "type": "diagram",
            "title": "Flow",
            "nodes": [{ "id": "a", "label": "A" }, { "id": "a", "label": "B" }],
            "edges": [{ "from": "a", "to": "zzz" }]
        }))
        .unwrap_err();
        assert!(error.contains("node ids must be unique"));
        assert!(error.contains("every edge must join two existing node ids"));
        let error = validate(&json!({
            "type": "map",
            "title": "Cafes",
            "places": [{ "id": "p", "name": "Cafe", "latitude": 91, "longitude": 10 }]
        }))
        .unwrap_err();
        assert!(error.contains("latitude"));
    }

    #[test]
    fn chart_and_booking_cards_enforce_their_cross_field_rules() {
        let error = validate(&json!({
            "type": "chart",
            "title": "Spend",
            "chart": "pie",
            "series": [{ "id": "s", "label": "Spend", "points": [{ "label": "A", "value": -1 }] }]
        }))
        .unwrap_err();
        assert!(error.contains("cannot be negative"));
        assert!(error.contains("needs a positive value"));
        let error = validate(&json!({
            "type": "booking",
            "title": "Hotel",
            "name": "Hotel Nod",
            "status": "confirmed",
            "facts": [{ "label": "Night", "value": "5 May" }],
            "rating": { "value": 9, "scale": 5, "sourceLabel": "Reviews", "url": "https://example.com/r" }
        }))
        .unwrap_err();
        assert!(error.contains("cannot exceed its source scale"));
    }

    #[test]
    fn a_flight_connection_must_be_described_on_every_segment_but_the_last() {
        let airport = |code: &str| json!({ "airport": code, "time": "10:00" });
        let segment = |connection: bool| {
            let mut segment =
                json!({ "airline": "BA", "departure": airport("LHR"), "arrival": airport("JFK") });
            if connection {
                segment["connectionAfter"] = json!({ "airportChange": "no", "selfTransfer": "no" });
            }
            segment
        };
        let flights = |segments: Vec<Value>| {
            validate(&json!({
                "type": "flights",
                "title": "Trip",
                "options": [{ "id": "o", "journeys": [{ "id": "j", "label": "Out", "segments": segments }] }]
            }))
        };
        assert!(flights(vec![segment(true), segment(false)]).is_ok());
        let error = flights(vec![segment(false), segment(false)]).unwrap_err();
        assert!(error.contains("every connecting segment"));
        let error = flights(vec![segment(true)]).unwrap_err();
        assert!(error.contains("final segment cannot"));
    }
}
