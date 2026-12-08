use super::{Ctx, Reply, chat, text};
use crate::util::{iso_now, sha256_hex};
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
        ("POST", "/api/uploads") => Some(uploads(ctx)),
        ("POST", "/api/uploads/renew") => Some(renew_upload(ctx)),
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
        Err(error) => return Reply::json(400, json!({ "error": error, "retryable": false })),
    };
    let mut recording = None;
    let mut message = None;
    for part in parts {
        match part.name.as_str() {
            "file" => {
                let raw_mime = part.content_type.unwrap_or_default();
                let base_mime = raw_mime
                    .split(';')
                    .next()
                    .unwrap_or(&raw_mime)
                    .trim()
                    .to_ascii_lowercase();
                if !base_mime.starts_with("audio/") {
                    return Reply::json(
                        400,
                        json!({ "error": "Choose an audio recording.", "retryable": false }),
                    );
                }
                if part.body.is_empty() || part.body.len() > 25 * 1024 * 1024 {
                    return Reply::json(
                        400,
                        json!({ "error": "Choose an audio recording smaller than 25 MB.", "retryable": false }),
                    );
                }
                recording = Some((
                    part.body,
                    base_mime,
                    part.filename.unwrap_or_else(|| "voice.webm".to_string()),
                ));
            }
            "message" => {
                let Ok(raw) = String::from_utf8(part.body) else {
                    return Reply::json(
                        400,
                        json!({ "error": "Check the voice message details.", "retryable": false }),
                    );
                };
                let Ok(value) = serde_json::from_str::<Value>(&raw) else {
                    return Reply::json(
                        400,
                        json!({ "error": "Check the voice message details.", "retryable": false }),
                    );
                };
                if !value.is_object() {
                    return Reply::json(
                        400,
                        json!({ "error": "Check the voice message details.", "retryable": false }),
                    );
                }
                message = Some(value);
            }
            _ => {
                return Reply::json(
                    400,
                    json!({ "error": "Check the voice message details.", "retryable": false }),
                );
            }
        }
    }
    let (Some((bytes, mime, name)), Some(mut body)) = (recording, message) else {
        return Reply::json(
            400,
            json!({ "error": "Choose an audio recording.", "retryable": false }),
        );
    };
    let caption = text(&body, "text").trim().to_string();
    let client_id = text(&body, "clientMessageId").trim().to_string();
    let audio_key = if client_id.is_empty() {
        String::new()
    } else {
        format!("{}:{client_id}", ctx.owner)
    };
    let fingerprint = if !audio_key.is_empty() {
        let mut raw = Vec::with_capacity(bytes.len() + 256);
        raw.extend_from_slice(body.to_string().as_bytes());
        raw.push(0);
        raw.extend_from_slice(mime.as_bytes());
        raw.push(0);
        raw.extend_from_slice(name.as_bytes());
        raw.push(0);
        raw.extend_from_slice(&bytes);
        sha256_hex(&raw)
    } else {
        String::new()
    };
    if !audio_key.is_empty()
        && let Some(existing) = ctx.store.get("audio_messages", &audio_key)
    {
        if text(&existing, "fingerprint") != fingerprint {
            return Reply::json(
                409,
                json!({
                    "error": "This message ID belongs to another audio recording.",
                    "retryable": false
                }),
            );
        }
        if let Some(saved_response) = existing.get("response").filter(|v| v.is_object()) {
            return Reply::ok(saved_response.clone());
        }
    }

    let transcript = match crate::speech::transcribe(ctx.store, &bytes, &mime, &name) {
        Ok(value) => value,
        Err(error) => return Reply::json(502, json!({ "error": error, "retryable": true })),
    };
    if caption.is_empty() && transcript.trim().eq_ignore_ascii_case("/clear") {
        return Reply::json(
            400,
            json!({
                "error": "Send /clear as a text message without a recording.",
                "retryable": false
            }),
        );
    }
    let combined = match (caption.is_empty(), transcript.trim().is_empty()) {
        (true, _) => transcript.clone(),
        (false, true) => caption.clone(),
        (false, false) => format!("{caption}\n\n{transcript}"),
    };
    let clip_id = match ctx.store.put_blob(&bytes) {
        Ok(id) => id,
        Err(error) => return Reply::json(500, json!({ "error": error, "retryable": false })),
    };
    let clip_doc = json!({
        "id": clip_id,
        "owner": ctx.owner,
        "name": name,
        "mimeType": mime,
        "size": bytes.len(),
        "url": format!("/api/artifacts/{clip_id}"),
        "createdAt": iso_now()
    });
    if let Err(error) = ctx.store.put("artifacts", &clip_id, &clip_doc) {
        return Reply::json(500, json!({ "error": error, "retryable": false }));
    }
    let mut ids: Vec<Value> = body
        .get("attachmentIds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    ids.push(json!(clip_id));
    body["attachmentIds"] = Value::Array(ids);
    body["text"] = json!(combined);
    body["audioCaption"] = json!(caption);
    body["fromAudio"] = json!(true);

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
    let mut reply = chat::send_for_room(&api, false);
    if reply.status == 200 {
        reply.body["audioCaption"] = json!(caption);
        if !audio_key.is_empty() {
            let _ = ctx.store.put(
                "audio_messages",
                &audio_key,
                &json!({
                    "owner": ctx.owner,
                    "fingerprint": fingerprint,
                    "response": reply.body
                }),
            );
        }
    }
    reply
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
    let artifact_url = format!("/api/artifacts/{blob_id}");
    let doc = json!({
        "id": blob_id,
        "owner": ctx.owner,
        "name": name,
        "mimeType": mime,
        "size": bytes.len(),
        "url": artifact_url,
        "createdAt": iso_now()
    });
    if let Err(err) = ctx.store.put("artifacts", &blob_id, &doc) {
        return Reply::error(500, err);
    }
    Reply::ok(json!({
        "id": blob_id,
        "name": name,
        "mimeType": mime,
        "size": bytes.len(),
        "url": artifact_url
    }))
}

fn renew_upload(ctx: &Ctx) -> Reply {
    if let Some(ids) = ctx.body.get("ids").and_then(Value::as_array) {
        let mut renewed = Vec::new();
        for value in ids {
            let Some(id) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(item) = ctx.store.get("artifacts", id)
                && owned(&item, ctx.owner)
            {
                let id_str = text(&item, "id");
                let url = {
                    let existing = text(&item, "url");
                    if existing.is_empty() {
                        format!("/api/artifacts/{id_str}")
                    } else {
                        existing
                    }
                };
                renewed.push(json!({
                    "id": id_str,
                    "name": text(&item, "name"),
                    "mimeType": item.get("mimeType").or_else(|| item.get("contentType")).cloned().unwrap_or_else(|| json!("application/octet-stream")),
                    "size": item.get("size").cloned().unwrap_or_else(|| json!(0)),
                    "url": url
                }));
            }
        }
        return Reply::ok(Value::Array(renewed));
    }
    let id = super::text(&ctx.body, "id");
    if id.trim().is_empty() {
        return Reply::error(400, "Specify uploaded files to renew.");
    }
    match ctx.store.get("artifacts", &id) {
        Some(item) if owned(&item, ctx.owner) => Reply::ok(item),
        _ => Reply::error(404, "Uploaded file not found."),
    }
}

fn artifact_blob(ctx: &Ctx, raw_id: &str) -> Reply {
    let id = raw_id.split('/').next().unwrap_or("");
    if let Some(doc) = ctx.store.get("artifacts", id)
        && !owned(&doc, ctx.owner)
    {
        return Reply::error(404, "Artifact not found.");
    }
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

    #[test]
    fn upload_renew_returns_owned_batch_array() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let id1 = store.put_blob(b"hello").unwrap();
        let id2 = store.put_blob(b"secret").unwrap();
        store
            .put(
                "artifacts",
                &id1,
                &json!({
                    "id": id1,
                    "owner": "owner-test",
                    "name": "hello.txt",
                    "mimeType": "text/plain",
                    "size": 5,
                    "url": format!("/api/artifacts/{id1}")
                }),
            )
            .unwrap();
        store
            .put(
                "artifacts",
                &id2,
                &json!({
                    "id": id2,
                    "owner": "other-owner",
                    "name": "secret.txt",
                    "mimeType": "text/plain",
                    "size": 6,
                    "url": format!("/api/artifacts/{id2}")
                }),
            )
            .unwrap();

        let res = request(
            &store,
            "POST",
            "/api/uploads/renew",
            json!({ "ids": [id1, id2, "missing-id"] }),
        );
        assert_eq!(res.status, 200);
        let items = res.body.as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], json!(id1));
    }

    #[test]
    fn audio_message_preserves_caption_attaches_clip_and_deduplicates() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            let req = server.recv().unwrap();
            let mut res = tiny_http::Response::from_string("{\"text\":\"voice transcript\"}");
            res.add_header(
                tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap(),
            );
            let _ = req.respond(res);
        });

        let store = Arc::new(Store::open_in_memory().unwrap());
        crate::api::seed(&store);
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "c1",
                    "provider": "openai",
                    "url": format!("http://127.0.0.1:{port}/v1"),
                    "key": "sk-test",
                    "status": "connected",
                    "models": []
                }],
                "selection": null,
                "routes": {},
                "backups": [],
                "light": null
            }),
        );
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let thread_id = crate::api::chat::current_thread(&store);
        let boundary = "nodboundary123";
        let mut mp = Vec::new();
        mp.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"message\"\r\nContent-Type: application/json\r\n\r\n{{\"threadId\":\"{thread_id}\",\"text\":\"my caption\",\"clientMessageId\":\"c-audio-1\"}}\r\n"
            )
            .as_bytes(),
        );
        mp.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"clip.wav\"\r\nContent-Type: audio/wav\r\n\r\nWAVEBYTES\r\n--{boundary}--\r\n"
            )
            .as_bytes(),
        );

        let query = HashMap::new();
        let ct = format!("multipart/form-data; boundary={boundary}");
        let res1 = dispatch(&Ctx {
            method: "POST",
            path: "/api/messages/audio",
            query: &query,
            body: Value::Null,
            body_bytes: &mp,
            content_type: &ct,
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        });
        handle.join().unwrap();
        assert_eq!(res1.status, 200, "{:?}", res1.body);
        assert_eq!(
            res1.body["messageText"],
            json!("my caption\n\nvoice transcript")
        );
        assert_eq!(res1.body["audioCaption"], json!("my caption"));
        assert_eq!(res1.body["attachments"].as_array().unwrap().len(), 1);

        let res2 = dispatch(&Ctx {
            method: "POST",
            path: "/api/messages/audio",
            query: &query,
            body: Value::Null,
            body_bytes: &mp,
            content_type: &ct,
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        });
        assert_eq!(res2.status, 200);
        assert_eq!(res2.body["messageId"], res1.body["messageId"]);

        let mut mp_conflict = Vec::new();
        mp_conflict.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"message\"\r\nContent-Type: application/json\r\n\r\n{{\"threadId\":\"{thread_id}\",\"text\":\"different\",\"clientMessageId\":\"c-audio-1\"}}\r\n"
            )
            .as_bytes(),
        );
        mp_conflict.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"clip.wav\"\r\nContent-Type: audio/wav\r\n\r\nOTHER\r\n--{boundary}--\r\n"
            )
            .as_bytes(),
        );
        let conflict = dispatch(&Ctx {
            method: "POST",
            path: "/api/messages/audio",
            query: &query,
            body: Value::Null,
            body_bytes: &mp_conflict,
            content_type: &ct,
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        });
        assert_eq!(conflict.status, 409);
    }
}
