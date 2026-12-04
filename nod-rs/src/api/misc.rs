use super::{Ctx, Reply, chat, text};
use crate::util::iso_now;
use serde_json::{Value, json};
use std::io::Write;

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    match (method, path) {
        ("POST", "/api/log-error") => Some(log_error(ctx)),
        ("GET", "/api/onboarding/introduction") => Some(onboarding(ctx)),
        ("GET", "/api/onboarding/suggestions") => Some(Reply::ok(json!({ "suggestions": [] }))),
        ("POST", "/api/link-preview/opened") => Some(link_opened(ctx)),
        ("GET", "/api/surveys") => Some(Reply::ok(json!({ "surveys": [] }))),
        ("POST", "/api/surveys") => Some(Reply::ok(json!({ "ok": true }))),
        ("GET", "/api/skills") => Some(Reply::ok(json!([]))),
        ("GET", "/api/prepared") => Some(prepared_index(ctx)),
        ("GET", "/api/access") => Some(Reply::ok(json!({ "rules": [], "enabled": true }))),
        ("POST", "/api/messages/audio") => Some(audio(ctx)),
        ("GET", "/api/artifacts") => Some(artifacts(ctx)),
        ("POST", "/api/uploads") => Some(uploads(ctx)),
        ("POST", "/api/uploads/renew") => Some(renew_upload(ctx)),
        ("GET", "/api/discovered") => Some(discovered(ctx)),
        _ => {
            if let Some(id) = path.strip_prefix("/api/artifacts/")
                && method == "GET"
            {
                return Some(artifact_blob(ctx, id));
            }
            if let Some(id) = path.strip_prefix("/api/prepared/")
                && method == "GET"
            {
                return Some(prepared_item(ctx, id.trim_matches('/')));
            }
            None
        }
    }
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.as_bytes()[8] == b'-'
        && value.as_bytes()[13] == b'-'
        && value.as_bytes()[18] == b'-'
        && value.as_bytes()[23] == b'-'
        && value
            .chars()
            .all(|character| character == '-' || character.is_ascii_hexdigit())
}

fn owned(value: &Value, owner: &str) -> bool {
    value
        .get("owner")
        .and_then(Value::as_str)
        .is_none_or(|stored| stored == owner)
}

fn prepared_documents(ctx: &Ctx) -> Vec<Value> {
    let mut documents = ctx
        .store
        .all("prepared")
        .into_iter()
        .filter(|document| owned(document, ctx.owner))
        .filter(|document| valid_uuid(&text(document, "id")))
        .collect::<Vec<_>>();
    documents.sort_by(|a, b| {
        let a_open = matches!(text(a, "state").as_str(), "open" | "offered");
        let b_open = matches!(text(b, "state").as_str(), "open" | "offered");
        b_open
            .cmp(&a_open)
            .then_with(|| prepared_updated(b).cmp(&prepared_updated(a)))
            .then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
    documents
}

fn prepared_proposal(document: &Value) -> &Value {
    document
        .get("proposal")
        .filter(|value| value.is_object())
        .unwrap_or(document)
}

fn prepared_updated(document: &Value) -> String {
    ["updatedAt", "createdAt"]
        .iter()
        .find_map(|key| {
            document
                .get(*key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(iso_now)
}

fn prepared_sources(document: &Value) -> Vec<Value> {
    document
        .get("sources")
        .and_then(Value::as_array)
        .map(|sources| {
            sources
                .iter()
                .filter(|source| source.is_object())
                .take(6)
                .map(|source| {
                    let mut value = json!({
                        "sourceId": text(source, "sourceId"),
                        "id": text(source, "id"),
                        "version": text(source, "version"),
                        "label": text(source, "label"),
                        "checkedAt": text(source, "checkedAt")
                    });
                    if let Some(url) = source
                        .get("url")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                    {
                        value["url"] = json!(url);
                    }
                    value
                })
                .collect()
        })
        .unwrap_or_default()
}

fn prepared_text(value: &Value, key: &str, limit: usize) -> String {
    text(value, key).chars().take(limit).collect()
}

fn prepared_unknowns(proposal: &Value) -> Vec<Value> {
    proposal
        .get("unknowns")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .take(8)
                .map(|value| json!(value.chars().take(500).collect::<String>()))
                .collect()
        })
        .unwrap_or_default()
}

fn prepared_issue(document: &Value, full: bool) -> Value {
    let proposal = prepared_proposal(document);
    let id = text(document, "id");
    let mut issue = json!({
        "id": id,
        "url": format!("/prepared/{id}"),
        "matterKey": prepared_text(proposal, "matterKey", 200),
        "primary": proposal.get("primary").filter(|value| value.is_object()).cloned().unwrap_or_else(|| json!({ "sourceId": "", "id": "" })),
        "category": prepared_text(proposal, "category", 60),
        "title": prepared_text(proposal, "title", 120),
        "summary": prepared_text(proposal, "summary", 600),
        "sources": prepared_sources(document),
        "state": text(document, "state"),
        "impact": text(proposal, "impact"),
        "deadline": proposal.get("deadline").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "nextCheck": document.get("nextCheck").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "snoozedUntil": document.get("snoozedUntil").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "notifiedAt": document.get("notifiedAt").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "feedback": document.get("feedback").and_then(Value::as_str).map(|value| json!(value)).unwrap_or(Value::Null),
        "updatedAt": prepared_updated(document)
    });
    if full {
        issue["benefit"] = json!(prepared_text(proposal, "benefit", 600));
        issue["delayCost"] = json!(prepared_text(proposal, "delayCost", 600));
        issue["draft"] = json!(prepared_text(proposal, "draft", 20_000));
        issue["unknowns"] = json!(prepared_unknowns(proposal));
    }
    issue
}

fn prepared_index_view(document: &Value) -> Value {
    let full = prepared_issue(document, false);
    json!({
        "id": full["id"].clone(),
        "url": full["url"].clone(),
        "matterKey": full["matterKey"].clone(),
        "primary": full["primary"].clone(),
        "category": full["category"].clone(),
        "title": full["title"].clone(),
        "summary": full["summary"].clone(),
        "state": full["state"].clone(),
        "feedback": full["feedback"].clone(),
        "sources": full["sources"].clone(),
        "deadline": full["deadline"].clone(),
        "nextCheck": full["nextCheck"].clone(),
        "snoozedUntil": full["snoozedUntil"].clone()
    })
}

fn prepared_filter(ctx: &Ctx) -> Result<(Option<String>, Option<String>), String> {
    let id = match ctx.param("id") {
        None => None,
        Some(value) if valid_uuid(&value) => Some(value),
        Some(_) => return Err("Check the prepared work identifier.".to_string()),
    };
    let query = match ctx.param("query") {
        None => None,
        Some(value) => {
            let value = value.trim().to_string();
            if value.is_empty() || value.chars().count() > 200 {
                return Err("Check the prepared work search.".to_string());
            }
            Some(value)
        }
    };
    Ok((id, query))
}

fn prepared_index(ctx: &Ctx) -> Reply {
    let (id, query) = match prepared_filter(ctx) {
        Ok(filter) => filter,
        Err(error) => return Reply::error(400, error),
    };
    let documents = prepared_documents(ctx);
    if id.is_none() && query.is_none() {
        let index = documents
            .iter()
            .filter(|document| {
                matches!(text(document, "state").as_str(), "open" | "offered")
                    || !text(document, "feedback").is_empty()
            })
            .take(30)
            .map(prepared_index_view)
            .collect::<Vec<_>>();
        return Reply::ok(Value::Array(index));
    }
    let matches = documents
        .into_iter()
        .filter(|document| id.as_deref().is_none_or(|id| text(document, "id") == id))
        .filter(|document| {
            query.as_deref().is_none_or(|query| {
                text(prepared_proposal(document), "title")
                    .to_lowercase()
                    .contains(&query.to_lowercase())
            })
        })
        .take(3)
        .map(|document| prepared_issue(&document, true))
        .collect::<Vec<_>>();
    Reply::ok(Value::Array(matches))
}

fn prepared_item(ctx: &Ctx, id: &str) -> Reply {
    if !valid_uuid(id) {
        return Reply::error(400, "Check the prepared work identifier.");
    }
    let item = prepared_documents(ctx)
        .into_iter()
        .find(|document| text(document, "id") == id);
    match item {
        Some(document) => Reply::ok(prepared_issue(&document, true)),
        None => Reply::error(404, "This prepared work is unavailable."),
    }
}

fn log_error(ctx: &Ctx) -> Reply {
    let content = ctx.body.to_string();
    eprintln!("[FRONTEND ERROR] {content}");
    let log_path = ctx.store.document_path("frontend-error.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        let _ = writeln!(file, "{content}");
    }
    Reply::ok(json!({ "ok": true }))
}

fn onboarding(_ctx: &Ctx) -> Reply {
    Reply::ok(json!({ "messageId": null }))
}

fn link_opened(ctx: &Ctx) -> Reply {
    let Some(object) = ctx.body.as_object() else {
        return Reply::error(400, "Send the opened link as an object.");
    };
    const KEYS: [&str; 3] = ["url", "source", "position"];
    if let Some(key) = object.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Reply::error(400, format!("Unknown link field '{key}'."));
    }
    let Some(url) = object.get("url").and_then(Value::as_str) else {
        return Reply::error(400, "Send the opened link url.");
    };
    if url.chars().count() > 2048 {
        return Reply::error(400, "The link url is too long.");
    }
    let source = object
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !matches!(source, "text" | "preview" | "tooltip" | "player") {
        return Reply::error(400, "Choose where the link was opened.");
    }
    if let Some(position) = object.get("position") {
        let Some(position) = position.as_i64() else {
            return Reply::error(400, "The link position must be a whole number.");
        };
        if !(1..=100).contains(&position) {
            return Reply::error(400, "The link position is out of range.");
        }
    }
    Reply::text(204, String::new(), "application/json; charset=utf-8")
}

fn audio(ctx: &Ctx) -> Reply {
    let parts = match crate::multipart::parse(ctx.body_bytes, ctx.content_type, 34 * 1024 * 1024) {
        Ok(parts) => parts,
        Err(error) => return Reply::error(400, error),
    };
    let mut recording = None;
    let mut message = None;
    for part in parts {
        match part.name.as_str() {
            "file" => {
                let mime = part.content_type.unwrap_or_default();
                if !mime.starts_with("audio/") {
                    return Reply::error(400, "Choose an audio recording.");
                }
                if part.body.is_empty() || part.body.len() > 25 * 1024 * 1024 {
                    return Reply::error(400, "Choose an audio recording smaller than 25 MB.");
                }
                recording = Some((
                    part.body,
                    mime,
                    part.filename.unwrap_or_else(|| "voice.webm".to_string()),
                ));
            }
            "message" => {
                let Ok(raw) = String::from_utf8(part.body) else {
                    return Reply::error(400, "Check the voice message details.");
                };
                let Ok(value) = serde_json::from_str::<Value>(&raw) else {
                    return Reply::error(400, "Check the voice message details.");
                };
                message = Some(value);
            }
            _ => return Reply::error(400, "Check the voice message details."),
        }
    }
    let (Some((bytes, mime, name)), Some(mut body)) = (recording, message) else {
        return Reply::error(400, "Choose an audio recording.");
    };
    let text = match crate::speech::transcribe(ctx.store, &bytes, &mime, &name) {
        Ok(text) => text,
        Err(error) => return Reply::error(400, error),
    };
    if text.trim().eq_ignore_ascii_case("/clear") {
        return Reply::error(400, "Send /clear as a text message without a recording.");
    }
    body["text"] = json!(text);
    let api = Ctx {
        method: "POST",
        path: "/api/messages",
        query: ctx.query,
        body,
        body_bytes: &[],
        content_type: "application/json",
        store: ctx.store,
        live: ctx.live,
        runtime: ctx.runtime,
        owner: ctx.owner,
    };
    chat::send_for_room(&api, false)
}

fn artifacts(ctx: &Ctx) -> Reply {
    let rows = ctx.store.all("artifacts");
    Reply::ok(serde_json::Value::Array(rows))
}

fn uploads(ctx: &Ctx) -> Reply {
    let (name, mime, bytes) = if let Some((file_name, file_mime, raw)) =
        parse_multipart_file(ctx.content_type, ctx.body_bytes)
    {
        (file_name, file_mime, raw)
    } else if !ctx.body_bytes.is_empty() {
        let suffix = match crate::runtime::storage::try_random_hex(4) {
            Ok(suffix) => suffix,
            Err(error) => {
                return Reply::error(500, format!("Could not name the upload: {error}"));
            }
        };
        (
            format!("upload-{suffix}.bin"),
            if ctx.content_type.is_empty() {
                "application/octet-stream".to_string()
            } else {
                ctx.content_type.to_string()
            },
            ctx.body_bytes.to_vec(),
        )
    } else {
        return Reply::error(400, "Choose a file to upload.");
    };

    let blob_id = match ctx.store.put_blob(&bytes) {
        Ok(id) => id,
        Err(err) => return Reply::error(500, err),
    };
    let artifact = json!({
        "id": blob_id,
        "name": name,
        "mimeType": mime,
        "size": bytes.len(),
        "url": format!("/api/artifacts/{blob_id}")
    });
    if let Err(err) = ctx.store.put("artifacts", &blob_id, &artifact) {
        return Reply::error(500, err);
    }
    Reply::ok(artifact)
}

fn renew_upload(ctx: &Ctx) -> Reply {
    let id = super::text(&ctx.body, "id");
    match ctx.store.get("artifacts", &id) {
        Some(item) => Reply::ok(item),
        None => Reply::error(404, "Uploaded file not found."),
    }
}

fn artifact_blob(ctx: &Ctx, raw_id: &str) -> Reply {
    let id = raw_id.split('/').next().unwrap_or("");
    let Some(bytes) = ctx.store.get_blob(id) else {
        return Reply::error(404, "Artifact not found.");
    };
    let mime = ctx
        .store
        .get("artifacts", id)
        .and_then(|v| {
            v.get("mimeType")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .map(|m| {
            if m == "text/html" {
                "text/html; charset=utf-8".to_string()
            } else {
                m
            }
        })
        .unwrap_or_else(|| "application/octet-stream".to_string());
    Reply::bytes(200, bytes, mime)
}

fn parse_multipart_file(content_type: &str, body: &[u8]) -> Option<(String, String, Vec<u8>)> {
    let boundary = content_type
        .split(';')
        .find_map(|part| part.trim().strip_prefix("boundary="))?
        .trim_matches('"');
    let marker = format!("--{boundary}").into_bytes();
    let end_headers = b"\r\n\r\n";

    let mut pos = find_subslice(body, &marker)?;
    pos += marker.len();
    while pos < body.len() {
        if body[pos..].starts_with(b"--") {
            break;
        }
        if body[pos..].starts_with(b"\r\n") {
            pos += 2;
        }
        let header_end = find_subslice(&body[pos..], end_headers)?;
        let header_str = String::from_utf8_lossy(&body[pos..pos + header_end]);
        let content_start = pos + header_end + end_headers.len();
        let next_boundary = find_subslice(&body[content_start..], &marker)?;
        let mut content_end = content_start + next_boundary;
        if content_end >= 2 && &body[content_end - 2..content_end] == b"\r\n" {
            content_end -= 2;
        }
        if header_str.contains("filename=") {
            let name = header_str
                .split("filename=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .unwrap_or("upload.bin")
                .to_string();
            let mime = header_str
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("content-type:"))
                .and_then(|l| l.split(':').nth(1))
                .map(str::trim)
                .unwrap_or("application/octet-stream")
                .to_string();
            return Some((name, mime, body[content_start..content_end].to_vec()));
        }
        pos = content_start + next_boundary + marker.len();
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn discovered(ctx: &Ctx) -> Reply {
    Reply::ok(json!({ "connections": [], "ready": ctx.runtime.is_ready() }))
}

#[cfg(test)]
mod tests {
    use crate::api::Ctx;
    use crate::api::dispatch;
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn send(body: Value) -> crate::api::Reply {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        dispatch(&Ctx {
            method: "POST",
            path: "/api/link-preview/opened",
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        })
    }

    #[test]
    fn an_opened_link_is_accepted_without_a_body() {
        let reply = send(json!({
            "url": "https://example.com/a",
            "source": "tooltip",
            "position": 20
        }));
        assert_eq!(reply.status, 204);
        assert_eq!(reply.body, Value::Null);
        assert!(reply.raw.unwrap().0.is_empty());
        assert_eq!(
            send(json!({ "url": "https://example.com", "source": "text" })).status,
            204
        );
        assert_eq!(
            send(json!({ "url": "", "source": "preview", "position": 1 })).status,
            204
        );
    }

    #[test]
    fn every_link_source_and_boundary_is_accepted() {
        for source in ["text", "preview", "tooltip", "player"] {
            assert_eq!(
                send(json!({ "url": "https://example.com", "source": source })).status,
                204
            );
        }
        assert_eq!(
            send(json!({ "url": "https://example.com", "source": "text", "position": 100 })).status,
            204
        );
        let longest = "x".repeat(2048);
        assert_eq!(
            send(json!({ "url": longest, "source": "text" })).status,
            204
        );
    }

    #[test]
    fn malformed_opened_links_are_refused() {
        for body in [
            json!({ "url": "https://example.com", "source": "email" }),
            json!({ "url": "https://example.com", "source": "text", "position": 0 }),
            json!({ "url": "https://example.com", "source": "text", "position": 101 }),
            json!({ "url": "https://example.com", "source": "text", "position": 1.5 }),
            json!({ "url": "https://example.com", "source": "text", "position": null }),
            json!({ "url": "https://example.com", "source": "text", "extra": true }),
            json!({ "source": "text" }),
            json!(["https://example.com", "text"]),
        ] {
            let reply = send(body);
            assert_eq!(reply.status, 400, "{:?}", reply.body);
        }
        let too_long = "x".repeat(2049);
        assert_eq!(
            send(json!({ "url": too_long, "source": "text" })).status,
            400
        );
    }

    fn request(store: &Arc<Store>, method: &str, path: &str, body: Value) -> crate::api::Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let (path, raw_query) = path.split_once('?').unwrap_or((path, ""));
        let query = raw_query
            .split('&')
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect::<HashMap<_, _>>();
        dispatch(&Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        })
    }

    #[test]
    fn prepared_items_use_the_upstream_payload_and_stay_owner_scoped() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let id = "11111111-1111-4111-8111-111111111111";
        let hot = json!({
            "id": id,
            "owner": "owner-test",
            "state": "open",
            "updatedAt": "2026-01-02T08:00:00.000Z",
            "nextCheck": "2026-01-03T08:00:00.000Z",
            "proposal": {
                "matterKey": "invoice",
                "primary": { "sourceId": "mail", "id": "m1" },
                "category": "Payment",
                "title": "Review the invoice",
                "summary": "A payment is due.",
                "benefit": "Avoid a late fee",
                "delayCost": "A late fee",
                "draft": "Hello",
                "unknowns": ["Due date"],
                "impact": "high",
                "deadline": "2026-01-04T08:00:00.000Z"
            },
            "sources": [{
                "sourceId": "mail",
                "id": "m1",
                "version": "v1",
                "revision": "mail-v1",
                "label": "Mail",
                "checkedAt": "2026-01-02T08:00:00.000Z"
            }]
        });
        store.put("prepared", id, &hot).unwrap();
        store
            .put(
                "prepared",
                "22222222-2222-4222-8222-222222222222",
                &json!({
                    "id": "22222222-2222-4222-8222-222222222222",
                    "owner": "other-owner",
                    "state": "open",
                    "updatedAt": "2026-01-03T08:00:00.000Z",
                    "title": "Foreign"
                }),
            )
            .unwrap();

        let index = request(&store, "GET", "/api/prepared", Value::Null);
        assert_eq!(index.status, 200);
        assert_eq!(index.body.as_array().unwrap().len(), 1);
        assert_eq!(index.body[0]["id"], json!(id));
        assert_eq!(index.body[0]["url"], json!(format!("/prepared/{id}")));
        assert!(index.body[0].get("draft").is_none());

        let item = request(&store, "GET", &format!("/api/prepared/{id}"), Value::Null);
        assert_eq!(item.status, 200);
        assert_eq!(item.body["title"], json!("Review the invoice"));
        assert_eq!(item.body["draft"], json!("Hello"));
        assert_eq!(item.body["unknowns"], json!(["Due date"]));
        assert_eq!(item.body["sources"][0]["label"], json!("Mail"));
        assert!(item.body["sources"][0].get("revision").is_none());

        assert_eq!(
            request(
                &store,
                "GET",
                "/api/prepared/22222222-2222-4222-8222-222222222222",
                Value::Null
            )
            .status,
            404
        );
        assert_eq!(
            request(&store, "GET", "/api/prepared/not-an-id", Value::Null).status,
            400
        );
        let search = request(&store, "GET", "/api/prepared?query=invoice", Value::Null);
        assert_eq!(search.status, 200);
        assert_eq!(search.body.as_array().unwrap().len(), 1);
        assert_eq!(search.body[0]["draft"], json!("Hello"));
    }
}
