use super::{Ctx, Reply, text};
use crate::db::Store;
use crate::util::{iso_now, uuid};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
const KEPT_VERSIONS: usize = 10;
const KEPT_FORMER_TITLES: usize = 10;
const MAX_TITLE_CHARS: usize = 120;

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    if path == "/api/artifacts" && method == "GET" {
        return Some(super::artifacts::list(ctx));
    }
    if let Some(rest) = path.strip_prefix("/api/artifacts/") {
        let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
        return match (method, parts.as_slice()) {
            ("GET", [id, "download"]) => Some(download_artifact(ctx, id)),
            ("GET", [id, "versions"]) => Some(super::artifacts::versions(ctx, id)),
            ("GET", [id, "metadata"]) => Some(super::artifacts::metadata(ctx, id)),
            ("PUT", [id]) => Some(super::artifacts::save_version(ctx, id)),
            ("DELETE", [id]) => Some(super::artifacts::delete(ctx, id)),
            _ => None,
        };
    }

    if path == "/api/pages" {
        return match method {
            "GET" => Some(list_pages(ctx)),
            "POST" => Some(create_page(ctx)),
            _ => None,
        };
    }

    let rest = path.strip_prefix("/api/pages/")?;
    let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    match (method, parts.as_slice()) {
        ("GET", [id]) => Some(get_page(ctx, id)),
        ("PATCH", [id]) => Some(rename_page(ctx, id)),
        ("DELETE", [id]) => Some(delete_page(ctx, id)),
        ("GET", [id, "versions"]) => Some(list_versions(ctx, id)),
        ("POST", [id, "versions", rev, "restore"]) => Some(restore_version(ctx, id, rev)),
        ("POST", [id, "archive"]) => Some(set_archived(ctx, id, true)),
        ("POST", [id, "unarchive"]) => Some(set_archived(ctx, id, false)),
        _ => None,
    }
}

pub(super) fn normalize_title(raw: &str) -> String {
    let collapsed: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .collect();
    collapsed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn decode_html_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(semi) = raw[i..].find(';')
            && semi <= 12
        {
            let entity = &raw[i + 1..i + semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                other if other.starts_with("#x") || other.starts_with("#X") => {
                    u32::from_str_radix(&other[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                other if other.starts_with('#') => {
                    other[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i += semi + 1;
                continue;
            }
        }
        if let Some(ch) = raw[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub(super) fn derive_title_from_html(html: &str, fallback_name: &str) -> String {
    let lower = html.to_ascii_lowercase();
    if let Some(start) = lower.find("<title")
        && let Some(tag_end) = lower[start..].find('>')
    {
        let content_start = start + tag_end + 1;
        if let Some(end) = lower[content_start..].find("</title>") {
            let decoded = decode_html_entities(&html[content_start..content_start + end]);
            let candidate = normalize_title(&decoded);
            if !candidate.is_empty() {
                return candidate;
            }
        }
    }
    let stem = fallback_name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(fallback_name);
    let candidate = normalize_title(stem);
    if candidate.is_empty() {
        "Untitled page".to_string()
    } else {
        candidate
    }
}

pub(super) fn artifact_type(mime: &str, name: &str) -> Option<&'static str> {
    let lower_mime = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let lower_name = name.to_ascii_lowercase();
    if lower_mime == "text/vcard" || lower_name.ends_with(".vcf") || lower_name == "location.json" {
        return None;
    }
    Some(if lower_mime.starts_with("image/") {
        "images"
    } else if lower_mime.contains("presentation") || lower_name.ends_with(".pptx") {
        "slides"
    } else if lower_mime.contains("spreadsheet")
        || lower_mime.contains("csv")
        || lower_name.ends_with(".csv")
        || lower_name.ends_with(".xlsx")
    {
        "data"
    } else if lower_mime.contains("html")
        || lower_mime.contains("pdf")
        || lower_mime.contains("markdown")
        || lower_mime.contains("document")
        || lower_mime.starts_with("text/")
        || lower_name.ends_with(".md")
        || lower_name.ends_with(".txt")
        || lower_name.ends_with(".html")
    {
        "docs"
    } else {
        "files"
    })
}

pub(super) fn publication_mime(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        "text/html".to_string()
    } else if lower.ends_with(".svg") {
        "image/svg+xml".to_string()
    } else if lower.ends_with(".vcf") {
        "text/vcard".to_string()
    } else {
        super::local_files::mime_for_name(name)
            .unwrap_or("application/octet-stream")
            .to_string()
    }
}

pub(super) fn convertible_download_formats(mime: &str, name: &str) -> Vec<&'static str> {
    let lower_mime = mime.to_ascii_lowercase();
    let lower_name = name.to_ascii_lowercase();
    if lower_mime.contains("html") || lower_name.ends_with(".html") || lower_name.ends_with(".htm")
    {
        vec!["html", "txt"]
    } else if lower_mime.contains("markdown") || lower_name.ends_with(".md") {
        vec!["md", "txt"]
    } else if lower_mime.contains("json") || lower_name.ends_with(".json") {
        vec!["json", "txt"]
    } else if lower_mime.contains("csv") || lower_name.ends_with(".csv") {
        vec!["csv", "txt"]
    } else if lower_mime.starts_with("text/") || lower_name.ends_with(".txt") {
        vec!["txt"]
    } else {
        vec!["original"]
    }
}

fn strip_html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn owner_ok(doc: &Value, owner: &str) -> bool {
    doc.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|stored| stored == owner)
}

fn download_artifact(ctx: &Ctx, id: &str) -> Reply {
    let Some(artifact) = ctx.store.get("artifacts", id) else {
        return Reply::error(404, "Artifact not found.");
    };
    if !owner_ok(&artifact, ctx.owner) {
        return Reply::error(404, "Artifact not found.");
    }
    let name = text(&artifact, "name");
    let mime = artifact
        .get("mimeType")
        .or_else(|| artifact.get("contentType"))
        .and_then(Value::as_str)
        .unwrap_or("application/octet-stream");
    let allowed = convertible_download_formats(mime, &name);
    let requested = ctx
        .query
        .get("format")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| allowed[0].to_string());
    if !allowed.iter().any(|fmt| *fmt == requested) {
        return Reply::error(
            400,
            format!("Download format '{requested}' is not supported for this artifact."),
        );
    }
    let bytes = ctx
        .store
        .get_blob(id)
        .or_else(|| {
            artifact
                .get("content")
                .and_then(Value::as_str)
                .map(|content| content.as_bytes().to_vec())
        })
        .unwrap_or_default();
    if requested == "txt" {
        let content = String::from_utf8_lossy(&bytes).into_owned();
        let payload = if mime.contains("html") || name.ends_with(".html") || name.ends_with(".htm")
        {
            strip_html_to_text(&content)
        } else {
            content
        };
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        return super::browser::file_reply(
            payload.into_bytes(),
            "text/plain; charset=utf-8".to_string(),
            &format!("{stem}.txt"),
            false,
        );
    }
    super::browser::file_reply(bytes, mime.to_string(), &name, false)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn artifact_summary(artifact: &Value) -> Value {
    let mut map = artifact.as_object().cloned().unwrap_or_default();
    map.remove("owner");
    Value::Object(map)
}

fn file_view(store: &Store, artifact_id: &str) -> Value {
    let Some(artifact) = store.get("artifacts", artifact_id) else {
        return Value::Null;
    };
    let size = artifact.get("size").and_then(Value::as_u64).unwrap_or(0);
    let url = artifact
        .get("url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("/api/artifacts/{artifact_id}"));
    json!({
        "id": artifact_id,
        "url": url,
        "size": size
    })
}

fn page_view(store: &Store, row: &Value) -> Value {
    let artifact_id = text(row, "artifactId");
    json!({
        "id": text(row, "id"),
        "title": text(row, "title"),
        "revision": row.get("revision").and_then(Value::as_i64).unwrap_or(1),
        "file": if artifact_id.is_empty() { Value::Null } else { file_view(store, &artifact_id) },
        "source": row.get("source").cloned().unwrap_or_else(|| json!({ "kind": "owner" })),
        "createdAt": text(row, "createdAt"),
        "updatedAt": text(row, "updatedAt"),
        "archivedAt": row.get("archivedAt").cloned().unwrap_or(Value::Null),
    })
}

fn sort_pages(rows: &mut [Value]) {
    rows.sort_by(|a, b| {
        let a_arch = a.get("archivedAt").and_then(Value::as_str).is_some();
        let b_arch = b.get("archivedAt").and_then(Value::as_str).is_some();
        a_arch
            .cmp(&b_arch)
            .then_with(|| text(b, "updatedAt").cmp(&text(a, "updatedAt")))
            .then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
}

fn notify_pages(ctx: &Ctx) {
    ctx.live.broadcast(&json!({ "type": "pages" }));
    ctx.refresh();
}

fn sanitize_html_filename(raw: &str, fallback_title: &str) -> String {
    let base = raw.trim().rsplit(['/', '\\']).next().unwrap_or("");
    let stem = if base.is_empty() {
        fallback_title
    } else {
        base
    };
    let clean: String = stem
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean.trim_matches(['-', '.']);
    let base_name = if trimmed.is_empty() { "page" } else { trimmed };
    if base_name.ends_with(".html") || base_name.ends_with(".htm") {
        base_name.to_string()
    } else {
        format!("{base_name}.html")
    }
}

fn former_titles(page: &Value) -> Vec<Value> {
    page.get("formerTitles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn titles_after_rename(page: &Value, title: &str, now: &str) -> Vec<Value> {
    let previous = text(page, "title");
    let mut former = former_titles(page);
    former.retain(|entry| {
        let kept = text(entry, "title");
        !kept.eq_ignore_ascii_case(&previous) && !kept.eq_ignore_ascii_case(title)
    });
    if !previous.eq_ignore_ascii_case(title) {
        former.push(json!({ "title": previous, "until": now }));
    }
    let surplus = former.len().saturating_sub(KEPT_FORMER_TITLES);
    former.drain(..surplus);
    former
}

fn page_to_update(store: &Store, owner: &str, title: &str) -> Option<Value> {
    let open: Vec<Value> = store
        .all("pages")
        .into_iter()
        .filter(|page| {
            owner_ok(page, owner) && page.get("archivedAt").and_then(Value::as_str).is_none()
        })
        .collect();
    if let Some(page) = open
        .iter()
        .find(|page| text(page, "title").eq_ignore_ascii_case(title))
    {
        return Some(page.clone());
    }
    open.into_iter()
        .filter_map(|page| {
            let until = former_titles(&page)
                .iter()
                .find(|entry| text(entry, "title").eq_ignore_ascii_case(title))
                .map(|entry| text(entry, "until"))?;
            Some((until, page))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, page)| page)
}

pub fn save_generated_page(
    store: &Store,
    live: &crate::server::Live,
    raw_title: &str,
    raw_filename: &str,
    html: &str,
    from_schedule: bool,
    schedule_id: Option<&str>,
) -> Result<(Value, Value), String> {
    save_generated_page_for_owner(
        store,
        live,
        super::OWNER,
        raw_title,
        raw_filename,
        html,
        from_schedule,
        schedule_id,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn save_generated_page_for_owner(
    store: &Store,
    live: &crate::server::Live,
    owner: &str,
    raw_title: &str,
    raw_filename: &str,
    html: &str,
    from_schedule: bool,
    schedule_id: Option<&str>,
) -> Result<(Value, Value), String> {
    let bytes = html.as_bytes();
    if bytes.is_empty() {
        return Err("Page HTML cannot be empty.".to_string());
    }
    if bytes.len() > MAX_PAGE_BYTES {
        return Err("Pages cannot be larger than 2 MiB.".to_string());
    }

    let derived = derive_title_from_html(html, raw_filename);
    let title = {
        let norm = normalize_title(raw_title);
        if norm.is_empty() { derived } else { norm }
    };
    let filename = sanitize_html_filename(raw_filename, &title);
    let digest = sha256_hex(bytes);
    let source = if from_schedule {
        json!({
            "kind": "schedule",
            "id": schedule_id.unwrap_or("schedule"),
            "title": schedule_id
                .and_then(|id| store.get("schedules", id))
                .filter(|schedule| owner_ok(schedule, owner))
                .map(|schedule| text(&schedule, "title"))
                .filter(|title| !title.is_empty())
        })
    } else {
        json!({ "kind": "chat", "current": true })
    };
    let now = iso_now();

    if let Some(found) = page_to_update(store, owner, &title) {
        let mut existing = found.clone();
        let page_id = text(&existing, "id");
        if text(&existing, "digest") == digest {
            let prev_id = text(&existing, "artifactId");
            if let Some(prev_artifact) = (!prev_id.is_empty())
                .then(|| store.get("artifacts", &prev_id))
                .flatten()
                .filter(|art| owner_ok(art, owner))
            {
                live.broadcast(&json!({ "type": "pages" }));
                return Ok((
                    artifact_summary(&prev_artifact),
                    page_view(store, &existing),
                ));
            }
        }
        let next_rev = existing
            .get("revision")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            + 1;
        let artifact_id = store.put_blob(bytes)?;
        let artifact_url = format!("/api/artifacts/{artifact_id}");
        let artifact = json!({
            "id": artifact_id,
            "owner": owner,
            "name": filename,
            "mimeType": "text/html",
            "size": bytes.len(),
            "url": artifact_url,
            "groupId": page_id,
            "version": next_rev,
            "title": text(&existing, "title"),
            "createdAt": now
        });
        store.put("artifacts", &artifact_id, &artifact)?;
        if let Some(obj) = existing.as_object_mut() {
            obj.insert("owner".to_string(), json!(owner));
            obj.insert("artifactId".to_string(), json!(artifact_id));
            obj.insert("digest".to_string(), json!(digest));
            obj.insert("revision".to_string(), json!(next_rev));
            obj.insert("source".to_string(), source.clone());
            obj.insert("updatedAt".to_string(), json!(now));
        }
        store.save_changes("pages", &page_id, &found, &existing)?;
        let ver_key = format!("{page_id}:{next_rev}");
        let ver_doc = json!({
            "id": ver_key,
            "owner": owner,
            "pageId": page_id,
            "revision": next_rev,
            "artifactId": artifact_id,
            "digest": digest,
            "source": source,
            "createdAt": now,
        });
        store.put("page_versions", &ver_key, &ver_doc)?;
        for old in page_versions_for(store, &page_id)
            .into_iter()
            .skip(KEPT_VERSIONS)
        {
            let key = text(&old, "id");
            if !key.is_empty() {
                let _ = store.delete("page_versions", &key);
            }
        }
        live.broadcast(&json!({ "type": "pages" }));
        return Ok((artifact_summary(&artifact), page_view(store, &existing)));
    }

    let id = uuid();
    let artifact_id = store.put_blob(bytes)?;
    let artifact_url = format!("/api/artifacts/{artifact_id}");
    let artifact = json!({
        "id": artifact_id,
        "owner": owner,
        "name": filename,
        "mimeType": "text/html",
        "size": bytes.len(),
        "url": artifact_url,
        "groupId": id,
        "version": 1,
        "title": title,
        "createdAt": now
    });
    store.put("artifacts", &artifact_id, &artifact)?;

    let doc = json!({
        "id": id,
        "owner": owner,
        "title": title,
        "artifactId": artifact_id,
        "digest": digest,
        "revision": 1,
        "source": source,
        "createdAt": now,
        "updatedAt": now,
        "archivedAt": Value::Null,
    });
    store.put("pages", &id, &doc)?;
    let ver_key = format!("{id}:1");
    let ver_doc = json!({
        "id": ver_key,
        "owner": owner,
        "pageId": id,
        "revision": 1,
        "artifactId": artifact_id,
        "digest": digest,
        "source": source,
        "createdAt": now,
    });
    store.put("page_versions", &ver_key, &ver_doc)?;
    live.broadcast(&json!({ "type": "pages" }));
    Ok((artifact_summary(&artifact), page_view(store, &doc)))
}

pub fn parse_tag_attr(attrs: &str, name: &str) -> String {
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(start) = attrs.find(&needle) {
            let rest = &attrs[start + needle.len()..];
            if let Some(end) = rest.find(quote) {
                return rest[..end].trim().to_string();
            }
        }
    }
    String::new()
}

fn unwrap_html_fence(body: &str) -> &str {
    let trimmed = body.trim();
    if let Some(after_open) = trimmed.strip_prefix("```") {
        let inner = after_open
            .split_once('\n')
            .map(|(_, rest)| rest)
            .unwrap_or(after_open);
        if let Some(stripped) = inner.trim_end().strip_suffix("```") {
            return stripped.trim();
        }
    }
    trimmed
}

pub fn extract_and_save_pages(
    store: &Store,
    live: &crate::server::Live,
    raw: &str,
    from_schedule: bool,
    schedule_id: Option<&str>,
) -> (String, Vec<Value>, Vec<Value>) {
    let mut text_out = String::with_capacity(raw.len());
    let mut artifacts = Vec::new();
    let mut pages = Vec::new();
    let mut cursor = 0;

    while cursor < raw.len() {
        let rest = &raw[cursor..];
        let Some(rel_start) = rest.find("<nod-page") else {
            text_out.push_str(rest);
            break;
        };
        text_out.push_str(&rest[..rel_start]);
        let tag_slice = &rest[rel_start..];
        let Some(gt_pos) = tag_slice.find('>') else {
            text_out.push_str(tag_slice);
            break;
        };
        let attrs = &tag_slice[..gt_pos];
        let after_gt = &tag_slice[gt_pos + 1..];
        let Some(close_pos) = after_gt.find("</nod-page>") else {
            text_out.push_str(tag_slice);
            break;
        };
        let inner = &after_gt[..close_pos];
        cursor += rel_start + gt_pos + 1 + close_pos + "</nod-page>".len();

        let title = parse_tag_attr(attrs, "title");
        let filename = parse_tag_attr(attrs, "filename");
        let html = unwrap_html_fence(inner);
        if let Ok((artifact, page)) = save_generated_page(
            store,
            live,
            &title,
            &filename,
            html,
            from_schedule,
            schedule_id,
        ) {
            artifacts.push(artifact);
            pages.push(page);
        }
    }

    (text_out, artifacts, pages)
}

fn list_pages(ctx: &Ctx) -> Reply {
    let mut rows: Vec<Value> = ctx
        .store
        .all("pages")
        .into_iter()
        .filter(|row| owner_ok(row, ctx.owner))
        .collect();
    sort_pages(&mut rows);
    let views: Vec<Value> = rows
        .iter()
        .map(|row| page_view(ctx.store.as_ref(), row))
        .collect();
    Reply::ok(Value::Array(views))
}

fn get_page(ctx: &Ctx, id: &str) -> Reply {
    let Some(row) = ctx
        .store
        .get("pages", id)
        .filter(|r| owner_ok(r, ctx.owner))
    else {
        return Reply::error(404, "Page not found.");
    };
    Reply::ok(page_view(ctx.store.as_ref(), &row))
}

fn create_page(ctx: &Ctx) -> Reply {
    let artifact_id = text(&ctx.body, "artifactId");
    if artifact_id.is_empty() {
        return Reply::error(400, "Select an HTML artifact to save as a page.");
    }
    let Some(artifact) = ctx
        .store
        .get("artifacts", &artifact_id)
        .filter(|a| owner_ok(a, ctx.owner))
    else {
        return Reply::error(404, "HTML artifact not found.");
    };
    let Some(bytes) = ctx.store.get_blob(&artifact_id) else {
        return Reply::error(404, "HTML file content is no longer available.");
    };
    if bytes.is_empty() {
        return Reply::error(400, "An empty HTML file cannot be saved as a page.");
    }
    if bytes.len() > MAX_PAGE_BYTES {
        return Reply::error(400, "Pages cannot be larger than 2 MiB.");
    }
    let Ok(html) = std::str::from_utf8(&bytes) else {
        return Reply::error(400, "Page HTML must be valid UTF-8 text.");
    };
    let digest = sha256_hex(&bytes);
    if let Some(existing) = ctx.store.all("pages").into_iter().find(|p| {
        owner_ok(p, ctx.owner)
            && p.get("archivedAt").and_then(Value::as_str).is_none()
            && text(p, "digest") == digest
    }) {
        return Reply::error(
            409,
            format!(
                "This HTML file is already kept in Pages as “{}”.",
                text(&existing, "title")
            ),
        );
    }

    let raw_title = ctx
        .body
        .get("title")
        .and_then(Value::as_str)
        .map(normalize_title)
        .unwrap_or_default();
    let title = if raw_title.is_empty() {
        derive_title_from_html(html, &text(&artifact, "name"))
    } else {
        raw_title
    };
    let now = iso_now();
    let id = uuid();
    let source = json!({ "kind": "owner" });
    let doc = json!({
        "id": id,
        "owner": ctx.owner,
        "title": title,
        "artifactId": artifact_id,
        "digest": digest,
        "revision": 1,
        "source": source,
        "createdAt": now,
        "updatedAt": now,
        "archivedAt": Value::Null,
    });
    if let Err(err) = ctx.store.put("pages", &id, &doc) {
        return Reply::error(500, err);
    }
    let ver_key = format!("{id}:1");
    let ver_doc = json!({
        "id": ver_key,
        "owner": ctx.owner,
        "pageId": id,
        "revision": 1,
        "artifactId": artifact_id,
        "digest": digest,
        "source": { "kind": "owner" },
        "createdAt": now,
    });
    if let Err(err) = ctx.store.put("page_versions", &ver_key, &ver_doc) {
        return Reply::error(500, err);
    }
    notify_pages(ctx);
    Reply::ok(page_view(ctx.store.as_ref(), &doc))
}

fn page_versions_for(store: &Store, page_id: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = store
        .all("page_versions")
        .into_iter()
        .filter(|v| text(v, "pageId") == page_id)
        .collect();
    rows.sort_by(|a, b| {
        let ra = a.get("revision").and_then(Value::as_i64).unwrap_or(0);
        let rb = b.get("revision").and_then(Value::as_i64).unwrap_or(0);
        rb.cmp(&ra)
    });
    rows
}

fn list_versions(ctx: &Ctx, id: &str) -> Reply {
    if ctx
        .store
        .get("pages", id)
        .filter(|p| owner_ok(p, ctx.owner))
        .is_none()
    {
        return Reply::error(404, "Page not found.");
    }
    let list: Vec<Value> = page_versions_for(ctx.store.as_ref(), id)
        .into_iter()
        .map(|v| {
            let aid = text(&v, "artifactId");
            json!({
                "revision": v.get("revision").and_then(Value::as_i64).unwrap_or(1),
                "file": if aid.is_empty() { Value::Null } else { file_view(ctx.store.as_ref(), &aid) },
                "source": v.get("source").cloned().unwrap_or_else(|| json!({ "kind": "owner" })),
                "createdAt": text(&v, "createdAt"),
            })
        })
        .collect();
    Reply::ok(Value::Array(list))
}

fn restore_version(ctx: &Ctx, id: &str, rev_str: &str) -> Reply {
    let Ok(target_rev) = rev_str.parse::<i64>() else {
        return Reply::error(400, "Invalid version number.");
    };
    let Some(mut page) = ctx
        .store
        .get("pages", id)
        .filter(|p| owner_ok(p, ctx.owner))
    else {
        return Reply::error(404, "Page not found.");
    };
    let current_rev = page.get("revision").and_then(Value::as_i64).unwrap_or(1);
    let expected_rev = ctx
        .body
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(current_rev);
    if expected_rev != current_rev {
        return Reply::error(
            409,
            "This page changed while you were restoring a version. Reload and try again.",
        );
    }

    let versions = page_versions_for(ctx.store.as_ref(), id);
    let Some(target) = versions
        .iter()
        .find(|v| v.get("revision").and_then(Value::as_i64) == Some(target_rev))
    else {
        return Reply::error(404, "Version not found.");
    };

    let artifact_id = text(target, "artifactId");
    let digest = text(target, "digest");
    let next_rev = current_rev + 1;
    let now = iso_now();

    if let Some(obj) = page.as_object_mut() {
        obj.insert("artifactId".to_string(), json!(artifact_id));
        obj.insert("digest".to_string(), json!(digest));
        obj.insert("revision".to_string(), json!(next_rev));
        obj.insert("updatedAt".to_string(), json!(now));
        obj.insert("source".to_string(), json!({ "kind": "owner" }));
    }
    if let Err(err) = ctx.store.put("pages", id, &page) {
        return Reply::error(500, err);
    }
    let ver_key = format!("{id}:{next_rev}");
    let ver_doc = json!({
        "id": ver_key,
        "pageId": id,
        "revision": next_rev,
        "artifactId": artifact_id,
        "digest": digest,
        "source": { "kind": "owner" },
        "createdAt": now,
    });
    if let Err(err) = ctx.store.put("page_versions", &ver_key, &ver_doc) {
        return Reply::error(500, err);
    }

    let updated_versions = page_versions_for(ctx.store.as_ref(), id);
    for old in updated_versions.into_iter().skip(KEPT_VERSIONS) {
        let key = text(&old, "id");
        if !key.is_empty() {
            let _ = ctx.store.delete("page_versions", &key);
        }
    }

    notify_pages(ctx);
    Reply::ok(page_view(ctx.store.as_ref(), &page))
}

fn rename_page(ctx: &Ctx, id: &str) -> Reply {
    let title = normalize_title(&text(&ctx.body, "title"));
    if title.is_empty() {
        return Reply::error(400, "A page title needs at least one visible character.");
    }
    let current = text(&ctx.body, "current");
    let Some(found) = ctx
        .store
        .get("pages", id)
        .filter(|p| owner_ok(p, ctx.owner))
    else {
        return Reply::error(404, "Page not found.");
    };
    let mut page = found.clone();
    let existing_title = text(&page, "title");
    if !current.is_empty() && existing_title != current {
        return Reply::error(
            409,
            format!(
                "This page was renamed to “{existing_title}” while you were renaming it. Rename it again."
            ),
        );
    }
    if existing_title != title
        && let Some(obj) = page.as_object_mut()
    {
        let now = iso_now();
        obj.insert(
            "formerTitles".to_string(),
            json!(titles_after_rename(&found, &title, &now)),
        );
        obj.insert("title".to_string(), json!(title));
        obj.insert("updatedAt".to_string(), json!(now));
        if let Err(err) = ctx.store.save_changes("pages", id, &found, &page) {
            return Reply::error(500, err);
        }
        notify_pages(ctx);
    }
    Reply::ok(page_view(ctx.store.as_ref(), &page))
}

fn set_archived(ctx: &Ctx, id: &str, archived: bool) -> Reply {
    let Some(mut page) = ctx
        .store
        .get("pages", id)
        .filter(|p| owner_ok(p, ctx.owner))
    else {
        return Reply::error(404, "Page not found.");
    };
    if let Some(obj) = page.as_object_mut() {
        let next = if archived {
            obj.get("archivedAt")
                .and_then(Value::as_str)
                .map(|s| json!(s))
                .unwrap_or_else(|| json!(iso_now()))
        } else {
            Value::Null
        };
        obj.insert("archivedAt".to_string(), next);
    }
    if let Err(err) = ctx.store.put("pages", id, &page) {
        return Reply::error(500, err);
    }
    notify_pages(ctx);
    Reply::ok(page_view(ctx.store.as_ref(), &page))
}

fn delete_page(ctx: &Ctx, id: &str) -> Reply {
    if ctx
        .store
        .get("pages", id)
        .filter(|p| owner_ok(p, ctx.owner))
        .is_none()
    {
        return Reply::error(404, "Page not found.");
    }
    for ver in page_versions_for(ctx.store.as_ref(), id) {
        let key = text(&ver, "id");
        if !key.is_empty() {
            let _ = ctx.store.delete("page_versions", &key);
        }
    }
    let _ = ctx.store.delete("pages", id);
    notify_pages(ctx);
    Reply::ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn test_env() -> (Arc<Store>, Arc<Live>, Arc<RuntimeManager>) {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(Arc::clone(&live));
        (store, live, runtime)
    }

    fn call(
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
        method: &str,
        path: &str,
        body: Value,
    ) -> Reply {
        let query = HashMap::new();
        let ctx = Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner: crate::api::OWNER,
        };
        handle(&ctx).expect("handled")
    }

    #[test]
    fn pages_crud_duplicate_and_versions_work() {
        let (store, live, runtime) = test_env();
        let html = b"<!doctype html><html><head><title>  Revenue   Report </title></head><body>Hi</body></html>";
        let aid = store.put_blob(html).expect("blob");
        store
            .put(
                "artifacts",
                &aid,
                &json!({
                    "id": aid,
                    "name": "report.html",
                    "mimeType": "text/html",
                    "size": html.len(),
                    "url": format!("/api/artifacts/{aid}")
                }),
            )
            .expect("artifact");

        let created = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/pages",
            json!({ "artifactId": aid }),
        );
        assert_eq!(created.status, 200);
        assert_eq!(created.body["title"], "Revenue Report");
        let page_id = created.body["id"].as_str().unwrap().to_string();

        let dup = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/pages",
            json!({ "artifactId": aid }),
        );
        assert_eq!(dup.status, 409);

        let renamed = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            &format!("/api/pages/{page_id}"),
            json!({ "title": "Q4 Board", "current": "Revenue Report" }),
        );
        assert_eq!(renamed.status, 200);
        assert_eq!(renamed.body["title"], "Q4 Board");

        let conflict = call(
            &store,
            &live,
            &runtime,
            "PATCH",
            &format!("/api/pages/{page_id}"),
            json!({ "title": "Other", "current": "Revenue Report" }),
        );
        assert_eq!(conflict.status, 409);

        let archived = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/pages/{page_id}/archive"),
            json!({}),
        );
        assert_eq!(archived.status, 200);
        assert!(archived.body["archivedAt"].as_str().is_some());

        let restored = call(
            &store,
            &live,
            &runtime,
            "POST",
            &format!("/api/pages/{page_id}/versions/1/restore"),
            json!({ "revision": 1 }),
        );
        assert_eq!(restored.status, 200);
        assert_eq!(restored.body["revision"], 2);

        let versions = call(
            &store,
            &live,
            &runtime,
            "GET",
            &format!("/api/pages/{page_id}/versions"),
            Value::Null,
        );
        assert_eq!(versions.body.as_array().unwrap().len(), 2);

        let deleted = call(
            &store,
            &live,
            &runtime,
            "DELETE",
            &format!("/api/pages/{page_id}"),
            Value::Null,
        );
        assert_eq!(deleted.status, 200);
        assert!(store.get("pages", &page_id).is_none());

        let (art1, pg1) = save_generated_page(
            &store,
            &live,
            "Dashboard",
            "dash.html",
            "<!doctype html><html><body>v1</body></html>",
            false,
            None,
        )
        .expect("save 1");
        let (art2, pg2) = save_generated_page(
            &store,
            &live,
            "Dashboard",
            "dash.html",
            "<!doctype html><html><body>v1</body></html>",
            false,
            None,
        )
        .expect("save 2");
        assert_eq!(art1["id"], art2["id"]);
        assert_eq!(pg1["id"], pg2["id"]);
        assert_eq!(pg2["file"]["id"], art2["id"]);

        store
            .put(
                "schedules",
                "sched-1",
                &json!({ "id": "sched-1", "owner": crate::api::OWNER, "title": "Morning numbers" }),
            )
            .expect("schedule");
        let (_, scheduled) = save_generated_page(
            &store,
            &live,
            "Dashboard",
            "dash.html",
            "<!doctype html><html><body>v2</body></html>",
            true,
            Some("sched-1"),
        )
        .expect("save 3");
        assert_eq!(scheduled["id"], pg1["id"]);
        assert_eq!(
            scheduled["source"],
            json!({ "kind": "schedule", "id": "sched-1", "title": "Morning numbers" })
        );

        let mut edition = 0;
        let mut publish = |owner: &str, title: &str| {
            edition += 1;
            save_generated_page_for_owner(
                &store,
                &live,
                owner,
                title,
                "",
                &format!("<!doctype html><html><body>edition {edition}</body></html>"),
                true,
                Some("sched-1"),
            )
            .expect("publish")
        };
        let rename = |id: &Value, title: &str| {
            std::thread::sleep(std::time::Duration::from_millis(3));
            let renamed = call(
                &store,
                &live,
                &runtime,
                "PATCH",
                &format!("/api/pages/{}", id.as_str().unwrap()),
                json!({ "title": title }),
            );
            assert_eq!(renamed.status, 200);
        };
        let act = |id: &Value, method: &str, action: &str| {
            let path = format!("/api/pages/{}{action}", id.as_str().unwrap());
            assert_eq!(
                call(&store, &live, &runtime, method, &path, json!({})).status,
                200
            );
        };
        let owner = crate::api::OWNER;

        let first = pg1["id"].clone();
        rename(&first, "Sales");
        let (file, kept) = publish(owner, "  dashboard ");
        assert_eq!(kept["id"], first);
        assert_eq!(kept["title"], "Sales");
        assert_eq!(kept["revision"], 3);
        assert_eq!(file["title"], "Sales");
        assert_eq!(store.all("pages").len(), 1);

        rename(&first, "Dashboard");
        assert_eq!(publish(owner, "Dashboard").1["id"], first);
        let back = publish(owner, "Sales").1;
        assert_eq!(back["id"], first);
        assert_eq!(back["title"], "Dashboard");

        rename(&first, "Team");
        let html = b"<!doctype html><html><head><title>Dashboard</title></head></html>";
        let aid = store.put_blob(html).expect("blob");
        store
            .put(
                "artifacts",
                &aid,
                &json!({ "id": aid, "name": "dashboard.html", "mimeType": "text/html" }),
            )
            .expect("artifact");
        let second = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/pages",
            json!({ "artifactId": aid }),
        )
        .body["id"]
            .clone();
        assert_ne!(second, first);
        assert_eq!(publish(owner, "Dashboard").1["id"], second);

        rename(&second, "Finance");
        assert_eq!(publish(owner, "Dashboard").1["id"], second);
        rename(&first, "Dashboard");
        rename(&first, "Team");
        assert_eq!(publish(owner, "Dashboard").1["id"], first);

        assert_eq!(publish("someone-else", "Finance").1["title"], "Finance");
        let foreign = publish("someone-else", "Dashboard").1;
        assert_eq!(foreign["title"], "Dashboard");
        assert_eq!(foreign["revision"], 1);

        act(&first, "POST", "/archive");
        assert_eq!(publish(owner, "Dashboard").1["id"], second);
        act(&second, "POST", "/archive");
        let third = publish(owner, "Dashboard").1["id"].clone();
        assert!(third != first && third != second);
        act(&first, "POST", "/unarchive");
        act(&third, "DELETE", "");
        assert_eq!(publish(owner, "Dashboard").1["id"], first);
        act(&first, "DELETE", "");
        let fresh = publish(owner, "Dashboard").1;
        assert_eq!(fresh["title"], "Dashboard");
        assert_eq!(fresh["revision"], 1);

        for step in 0..=KEPT_FORMER_TITLES {
            rename(&fresh["id"], &format!("Step {step}"));
        }
        assert_eq!(publish(owner, "Step 0").1["id"], fresh["id"]);
        assert_ne!(publish(owner, "Dashboard").1["id"], fresh["id"]);
    }

    #[test]
    fn artifacts_library_decodes_html_titles_sorts_and_validates_download_formats() {
        assert_eq!(
            derive_title_from_html(
                "<title>Q1 &amp; Q2 &lt;Report&gt; &#39;26</title>",
                "a.html"
            ),
            "Q1 & Q2 <Report> '26"
        );
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let (art, _) = save_generated_page(
            &store,
            &live,
            "",
            "brief.html",
            "<!doctype html><html><head><title>Ops &amp; Status</title></head><body><h1>All Green</h1></body></html>",
            false,
            None,
        )
        .unwrap();
        let art_id = art["id"].as_str().unwrap().to_string();

        let listed = call(
            &store,
            &live,
            &runtime,
            "GET",
            "/api/artifacts",
            Value::Null,
        );
        assert_eq!(listed.status, 200);
        assert_eq!(listed.body["artifacts"].as_array().unwrap().len(), 1);
        assert_eq!(listed.body["artifacts"][0]["title"], json!("Ops & Status"));
        assert_eq!(
            listed.body["artifacts"][0]["downloadFormats"],
            json!(["html", "txt"])
        );

        let mut bad_query = HashMap::new();
        bad_query.insert("format".to_string(), "pdf".to_string());
        let bad = handle(&Ctx {
            method: "GET",
            path: &format!("/api/artifacts/{art_id}/download"),
            query: &bad_query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        })
        .unwrap();
        assert_eq!(bad.status, 400);

        let mut txt_query = HashMap::new();
        txt_query.insert("format".to_string(), "txt".to_string());
        let txt = handle(&Ctx {
            method: "GET",
            path: &format!("/api/artifacts/{art_id}/download"),
            query: &txt_query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        })
        .unwrap();
        assert_eq!(txt.status, 200);
        let (text_bytes, _) = txt.raw.as_ref().unwrap();
        assert!(String::from_utf8_lossy(text_bytes).contains("All Green"));
        let mut original_query = HashMap::new();
        original_query.insert("format".to_string(), "html".to_string());
        let original = handle(&Ctx {
            method: "GET",
            path: &format!("/api/artifacts/{art_id}/download"),
            query: &original_query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        })
        .unwrap();
        let headers: HashMap<String, String> = original
            .extra_headers
            .iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
            .collect();
        assert!(headers["content-disposition"].starts_with("attachment;"));
        assert_eq!(
            headers["content-security-policy"],
            "default-src 'none'; sandbox"
        );
        assert_eq!(headers["x-content-type-options"], "nosniff");
    }

    #[test]
    fn owner_isolation_and_multi_version_and_binary_downloads_work() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let (art1, page1) = save_generated_page_for_owner(
            &store,
            &live,
            "owner-a",
            "Report",
            "report.html",
            "<!doctype html><html><body>v1</body></html>",
            false,
            None,
        )
        .unwrap();
        let (art2, page2) = save_generated_page_for_owner(
            &store,
            &live,
            "owner-a",
            "Report",
            "report.html",
            "<!doctype html><html><body>v2</body></html>",
            false,
            None,
        )
        .unwrap();
        assert_eq!(page2["id"], page1["id"]);
        let art2_id = art2["id"].as_str().unwrap().to_string();
        assert_ne!(art2_id, art1["id"].as_str().unwrap());
        let versions = handle(&Ctx {
            method: "GET",
            path: &format!("/api/artifacts/{art2_id}/versions"),
            query: &HashMap::new(),
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-a",
        })
        .unwrap();
        assert_eq!(versions.status, 200);
        assert_eq!(versions.body["versions"].as_array().unwrap().len(), 2);

        let foreign_versions = handle(&Ctx {
            method: "GET",
            path: &format!("/api/artifacts/{art2_id}/versions"),
            query: &HashMap::new(),
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-b",
        })
        .unwrap();
        assert_eq!(foreign_versions.status, 404);

        let foreign_page = handle(&Ctx {
            method: "GET",
            path: &format!("/api/pages/{}", page1["id"].as_str().unwrap()),
            query: &HashMap::new(),
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-b",
        })
        .unwrap();
        assert_eq!(foreign_page.status, 404);

        let foreign_blob = super::super::browser::handle(&Ctx {
            method: "GET",
            path: &format!("/api/artifacts/{art2_id}"),
            query: &HashMap::new(),
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-b",
        })
        .unwrap();
        assert_eq!(foreign_blob.status, 404);

        let png_bytes = vec![0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0xff, 0x00];
        let bin_id = store.put_blob(&png_bytes).unwrap();
        store
            .put(
                "artifacts",
                &bin_id,
                &json!({
                    "id": bin_id,
                    "owner": "owner-a",
                    "name": "photo.png",
                    "mimeType": "image/png",
                    "size": png_bytes.len(),
                    "createdAt": iso_now()
                }),
            )
            .unwrap();
        let mut orig_q = HashMap::new();
        orig_q.insert("format".to_string(), "original".to_string());
        let downloaded = handle(&Ctx {
            method: "GET",
            path: &format!("/api/artifacts/{bin_id}/download"),
            query: &orig_q,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-a",
        })
        .unwrap();
        assert_eq!(downloaded.status, 200);
        assert_eq!(
            downloaded.raw.as_ref().map(|(bytes, _)| bytes.as_slice()),
            Some(png_bytes.as_slice())
        );
    }
}
