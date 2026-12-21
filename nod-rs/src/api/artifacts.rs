use super::pages::{
    artifact_type, convertible_download_formats, derive_title_from_html, normalize_title, owner_ok,
    publication_mime,
};
use super::sheet_guard;
use super::{Ctx, Reply, text};
use crate::db::Store;
use crate::util::iso_now;
use serde_json::{Value, json};
use std::sync::Mutex;

pub const PUBLISH_BYTES: usize = 6 * 1024 * 1024;
const LIST_LIMIT: usize = 50;
const TITLE_CHARS: usize = 200;
const TYPES: [&str; 5] = ["docs", "slides", "data", "images", "files"];

static PUBLISH_LOCK: Mutex<()> = Mutex::new(());

pub struct Publication {
    pub source_path: String,
    pub relative_path: String,
    pub file_name: String,
    pub mime: String,
    pub kind: Option<&'static str>,
}

struct Member {
    doc: Value,
    group: String,
    version: u64,
    kind: &'static str,
    title: String,
}

fn strip_suffix(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for suffix in [".n8n.json", ".tar.gz"] {
        if lower.ends_with(suffix) {
            return &name[..name.len() - suffix.len()];
        }
    }
    match name.rfind('.') {
        Some(index) if index > 0 && name.len() - index <= 11 => &name[..index],
        _ => name,
    }
}

pub(super) fn suffix_of(file: &str) -> &str {
    let lower = file.to_ascii_lowercase();
    for suffix in [".n8n.json", ".tar.gz"] {
        if lower.ends_with(suffix) {
            return &file[file.len() - suffix.len()..];
        }
    }
    match file.rfind('.') {
        Some(index) if index > 0 => &file[index..],
        _ => "",
    }
}

fn stored_name(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    let clean: String = base
        .chars()
        .filter(|ch| !ch.is_control())
        .take(TITLE_CHARS)
        .collect();
    let clean = clean.trim().to_string();
    if clean.is_empty() || clean == "." || clean == ".." {
        "file".to_string()
    } else {
        clean
    }
}

pub fn resolve_publication(
    thread: &str,
    path: &str,
    name: Option<&str>,
    artifact: Option<&str>,
) -> Result<Publication, String> {
    if path.is_empty() || path.len() > 4096 || path.contains('\0') || path.contains('\\') {
        return Err("A workspace file path is required.".to_string());
    }
    let base = format!("/workspace/{thread}");
    let joined = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("{base}/{path}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let actual = format!("/{}", parts.join("/"));
    let Some(relative) = actual.strip_prefix(&format!("{base}/")) else {
        return Err(format!(
            "Only files inside {base} can be published, and {actual} is not. Copy the file into this chat's workspace first."
        ));
    };
    let file = parts.last().copied().unwrap_or_default();
    let suffix = suffix_of(file);
    let mime = publication_mime(file);
    let kind = artifact_type(&mime, file);
    if artifact.is_some() && kind.is_none() {
        return Err("This file cannot update an artifact.".to_string());
    }
    let file_name = match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name)
            if !name
                .to_ascii_lowercase()
                .ends_with(&suffix.to_ascii_lowercase()) =>
        {
            stored_name(&format!("{name}{suffix}"))
        }
        Some(name) => stored_name(name),
        None => stored_name(file),
    };
    Ok(Publication {
        relative_path: relative.to_string(),
        source_path: actual.clone(),
        file_name,
        mime,
        kind,
    })
}

fn member_of(doc: Value) -> Option<Member> {
    let id = text(&doc, "id");
    let name = text(&doc, "name");
    let mime = doc
        .get("mimeType")
        .or_else(|| doc.get("contentType"))
        .and_then(Value::as_str)
        .unwrap_or("application/octet-stream");
    if id.is_empty() {
        return None;
    }
    let kind = artifact_type(mime, &name)?;
    let group = Some(text(&doc, "groupId"))
        .filter(|group| !group.is_empty())
        .unwrap_or_else(|| id.clone());
    let version = doc.get("version").and_then(Value::as_u64).unwrap_or(1);
    let title = Some(text(&doc, "title"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| normalize_title(strip_suffix(&name)));
    Some(Member {
        doc,
        group,
        version,
        kind,
        title,
    })
}

fn latest_members(store: &Store, owner: &str) -> Vec<Member> {
    store
        .latest_per_group("artifacts", owner)
        .into_iter()
        .filter_map(member_of)
        .collect()
}

fn view(member: &Member) -> Value {
    let id = text(&member.doc, "id");
    json!({
        "id": id,
        "name": text(&member.doc, "name"),
        "mimeType": text(&member.doc, "mimeType"),
        "size": member.doc.get("size").and_then(Value::as_u64).unwrap_or(0),
        "url": format!("/api/artifacts/{id}"),
        "version": {
            "id": member.group,
            "version": member.version,
            "title": member.title,
            "type": member.kind
        }
    })
}

pub(super) fn attachment_view(stored: Value) -> Value {
    if !stored.get("version").is_some_and(Value::is_number) {
        return stored;
    }
    member_of(stored.clone()).map_or(stored, |member| view(&member))
}

fn group_members(store: &Store, owner: &str, id: &str) -> Vec<Member> {
    let group = store
        .get("artifacts", id)
        .filter(|doc| owner_ok(doc, owner))
        .map(|doc| {
            Some(text(&doc, "groupId"))
                .filter(|group| !group.is_empty())
                .unwrap_or_else(|| id.to_string())
        })
        .unwrap_or_else(|| id.to_string());
    let mut found: Vec<Member> = store
        .matching_field("artifacts", "groupId", std::slice::from_ref(&group))
        .into_iter()
        .chain(store.get("artifacts", &group))
        .filter(|doc| owner_ok(doc, owner))
        .filter_map(member_of)
        .filter(|member| member.group == group)
        .collect();
    found.sort_by_key(|member| std::cmp::Reverse(member.version));
    found.dedup_by(|a, b| text(&a.doc, "id") == text(&b.doc, "id"));
    found
}

type Row = (String, String, Member);

const PAGE_BATCH: i64 = 100;

fn dated_rows(
    ctx: &Ctx,
    matches: &dyn Fn(&Member) -> bool,
    newest: bool,
    cursor: Option<&(String, String)>,
    wanted: usize,
) -> Result<Vec<Row>, String> {
    let mut found: Vec<Row> = Vec::new();
    let mut after = cursor.cloned();
    loop {
        let batch = ctx.store.latest_artifacts_page(
            ctx.owner,
            newest,
            after
                .as_ref()
                .map(|(key, group)| (key.as_str(), group.as_str())),
            PAGE_BATCH,
        )?;
        let exhausted = (batch.len() as i64) < PAGE_BATCH;
        let last = batch.last().map(|doc| {
            let group = Some(text(doc, "groupId"))
                .filter(|group| !group.is_empty())
                .unwrap_or_else(|| text(doc, "id"));
            (text(doc, "createdAt"), group)
        });
        for member in batch.into_iter().filter_map(member_of) {
            if matches(&member) {
                found.push((text(&member.doc, "createdAt"), member.group.clone(), member));
                if found.len() >= wanted {
                    return Ok(found);
                }
            }
        }
        match last {
            Some(last) if !exhausted => after = Some(last),
            _ => return Ok(found),
        }
    }
}

fn titled_rows(
    ctx: &Ctx,
    matches: &dyn Fn(&Member) -> bool,
    cursor: Option<&(String, String)>,
    wanted: usize,
) -> Result<Vec<Row>, String> {
    let mut rows: Vec<Row> = latest_members(ctx.store.as_ref(), ctx.owner)
        .into_iter()
        .filter(|member| matches(member))
        .map(|member| (member.title.to_lowercase(), member.group.clone(), member))
        .collect();
    rows.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    if let Some((key, group)) = cursor {
        rows.retain(|(row_key, row_group, _)| {
            (row_key.as_str(), row_group.as_str()) > (key.as_str(), group.as_str())
        });
    }
    rows.truncate(wanted);
    Ok(rows)
}

pub fn list(ctx: &Ctx) -> Reply {
    let param = |name: &str| {
        ctx.query
            .get(name)
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
    };
    let kind = param("type").filter(|value| value != "all");
    if kind.as_deref().is_some_and(|kind| !TYPES.contains(&kind)) {
        return Reply::error(400, "Check the supplied values.");
    }
    let sort = param("sort").unwrap_or_else(|| "newest".to_string());
    if !["newest", "oldest", "title"].contains(&sort.as_str()) {
        return Reply::error(400, "Check the supplied values.");
    }
    let query = param("q");
    let limit = ctx
        .query
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(LIST_LIMIT)
        .clamp(1, LIST_LIMIT);
    let cursor = ctx
        .query
        .get("before")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .and_then(|value| value.rsplit_once('_'))
        .map(|(key, group)| (key.to_string(), group.to_string()));

    let matches = |member: &Member| {
        kind.as_deref().is_none_or(|kind| member.kind == kind)
            && query.as_deref().is_none_or(|query| {
                member.title.to_ascii_lowercase().contains(query)
                    || text(&member.doc, "name")
                        .to_ascii_lowercase()
                        .contains(query)
            })
    };
    let rows = if sort == "title" {
        titled_rows(ctx, &matches, cursor.as_ref(), limit + 1)
    } else {
        dated_rows(ctx, &matches, sort == "newest", cursor.as_ref(), limit + 1)
    };
    let mut rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            return Reply::error(500, format!("Could not read the artifacts: {error}"));
        }
    };
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = more
        .then(|| rows.last().map(|(key, group, _)| format!("{key}_{group}")))
        .flatten();
    let items: Vec<Value> = rows
        .iter()
        .map(|(_, group, member)| {
            let mime = text(&member.doc, "mimeType");
            let name = text(&member.doc, "name");
            json!({
                "id": group,
                "title": member.title,
                "type": member.kind,
                "version": member.version,
                "createdAt": text(&member.doc, "createdAt"),
                "downloadFormats": convertible_download_formats(&mime, &name),
                "artifact": view(member)
            })
        })
        .collect();
    let mut body = json!({ "artifacts": items });
    if let Some(next) = next {
        body["next"] = json!(next);
    }
    Reply::ok(body)
}

pub fn versions(ctx: &Ctx, id: &str) -> Reply {
    let found = group_members(ctx.store.as_ref(), ctx.owner, id);
    if found.is_empty() {
        return Reply::error(404, "Artifact not found.");
    }
    let versions: Vec<Value> = found
        .iter()
        .map(|member| {
            json!({
                "version": member.version,
                "createdAt": text(&member.doc, "createdAt"),
                "artifact": view(member)
            })
        })
        .collect();
    Reply::ok(json!({ "versions": versions }))
}

pub fn metadata(ctx: &Ctx, id: &str) -> Reply {
    let Some(doc) = ctx
        .store
        .get("artifacts", id)
        .filter(|doc| owner_ok(doc, ctx.owner))
    else {
        return Reply::error(404, "File not found.");
    };
    match member_of(doc.clone()) {
        Some(member) => Reply::ok(view(&member)),
        None => Reply::ok(json!({
            "id": id,
            "name": text(&doc, "name"),
            "mimeType": text(&doc, "mimeType"),
            "size": doc.get("size").and_then(Value::as_u64).unwrap_or(0),
            "url": format!("/api/artifacts/{id}")
        })),
    }
}

fn strip_links(input: &str, ids: &[String]) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '[' {
            let mut end = index + 1;
            while end < chars.len() && chars[end] != ']' {
                end += if chars[end] == '\\' { 2 } else { 1 };
            }
            if end < chars.len() {
                let rest: String = chars[end + 1..].iter().take(100).collect();
                let hit = ids.iter().find_map(|id| {
                    let link = format!("(/api/artifacts/{id})");
                    rest.starts_with(&link).then(|| link.chars().count())
                });
                if let Some(length) = hit {
                    out.extend(&chars[index + 1..end]);
                    index = end + 1 + length;
                    continue;
                }
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn scrub_messages(store: &Store, ids: &[String]) -> Result<(), String> {
    for mut message in store.messages_mentioning(ids)? {
        let message_id = text(&message, "id");
        if message_id.is_empty() {
            continue;
        }
        let attachments: Vec<Value> = message
            .get("attachments")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| !ids.contains(&text(item, "id")))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let body = strip_links(&text(&message, "text"), ids);
        let empty = body.trim().is_empty()
            && attachments.is_empty()
            && message.get("presentation").is_none_or(Value::is_null)
            && message.get("answerChoices").is_none_or(Value::is_null);
        message["attachments"] = json!(attachments);
        message["text"] = json!(body);
        if empty && message.get("hiddenAt").is_none_or(Value::is_null) {
            message["hiddenAt"] = json!(iso_now());
        }
        store.put("messages", &message_id, &message)?;
    }
    Ok(())
}

pub fn delete(ctx: &Ctx, id: &str) -> Reply {
    let found = group_members(ctx.store.as_ref(), ctx.owner, id);
    if found.is_empty() {
        return Reply::error(404, "Artifact not found.");
    }
    let ids: Vec<String> = found.iter().map(|member| text(&member.doc, "id")).collect();
    for artifact in &ids {
        ctx.store.delete("artifacts", artifact);
        ctx.store.delete_blob(artifact);
    }
    let pages = match ctx.store.try_matching_field("pages", "artifactId", &ids) {
        Ok(pages) => pages,
        Err(error) => {
            return Reply::error(500, format!("Could not read the artifact's pages: {error}"));
        }
    };
    for page in pages {
        if owner_ok(&page, ctx.owner) {
            let page_id = text(&page, "id");
            let versions = match ctx.store.try_matching_field(
                "page_versions",
                "pageId",
                std::slice::from_ref(&page_id),
            ) {
                Ok(versions) => versions,
                Err(error) => {
                    return Reply::error(500, format!("Could not read the page versions: {error}"));
                }
            };
            for version in versions {
                ctx.store.delete("page_versions", &text(&version, "id"));
            }
            ctx.store.delete("pages", &page_id);
        }
    }
    if let Err(error) = scrub_messages(ctx.store.as_ref(), &ids) {
        return Reply::error(
            500,
            format!("Could not remove the artifact from messages: {error}"),
        );
    }
    ctx.refresh();
    Reply::ok(json!({ "ok": true, "id": id }))
}

fn valid_group(value: &str) -> bool {
    value.len() == 36
        && value.char_indices().all(|(index, ch)| match index {
            8 | 13 | 18 | 23 => ch == '-',
            _ => ch.is_ascii_hexdigit(),
        })
}

pub fn publish(
    store: &Store,
    owner: &str,
    thread: &str,
    resolved: &Publication,
    bytes: &[u8],
    artifact: Option<&str>,
) -> Result<Value, String> {
    if bytes.is_empty() {
        return Err("The file is empty.".to_string());
    }
    if bytes.len() > PUBLISH_BYTES {
        return Err(format!(
            "Files up to {} MB can be published.",
            PUBLISH_BYTES / (1024 * 1024)
        ));
    }
    super::document_format::check(&[&resolved.file_name, &resolved.relative_path], bytes)?;
    let _guard = PUBLISH_LOCK
        .lock()
        .map_err(|_| "Publishing is unavailable.".to_string())?;
    publish_locked(store, owner, thread, resolved, bytes, artifact)
}

fn publish_locked(
    store: &Store,
    owner: &str,
    thread: &str,
    resolved: &Publication,
    bytes: &[u8],
    artifact: Option<&str>,
) -> Result<Value, String> {
    let group = match artifact {
        Some(requested) => {
            let requested = requested.trim().to_ascii_lowercase();
            if !valid_group(&requested) || group_members(store, owner, &requested).is_empty() {
                return Err("The artifact is unavailable.".to_string());
            }
            Some(requested)
        }
        None => store
            .matching_pair(
                "artifacts",
                ("threadId", thread),
                ("sourcePath", &resolved.source_path),
            )
            .into_iter()
            .filter(|doc| owner_ok(doc, owner))
            .filter_map(member_of)
            .max_by_key(|member| (text(&member.doc, "createdAt"), member.version))
            .map(|member| member.group),
    };
    let members = group
        .as_ref()
        .map(|group| group_members(store, owner, group))
        .unwrap_or_default();
    let latest = members.first();
    if let (Some(latest), Some(kind)) = (latest, resolved.kind)
        && latest.kind != kind
    {
        return Err(format!(
            "This artifact is kept under {}, so a {kind} file cannot replace it.",
            latest.kind
        ));
    }
    if let Some(latest) = latest
        && (artifact.is_some() || text(&latest.doc, "threadId") == thread)
        && latest.doc.get("size").and_then(Value::as_u64) == Some(bytes.len() as u64)
        && store
            .get_blob(&text(&latest.doc, "id"))
            .is_some_and(|stored| stored == bytes)
    {
        return Ok(view(latest));
    }
    let version = latest.map_or(1, |latest| latest.version + 1);
    let title = if resolved.mime == "text/html" {
        let head = &bytes[..bytes.len().min(8192)];
        derive_title_from_html(&String::from_utf8_lossy(head), &resolved.file_name)
    } else {
        normalize_title(strip_suffix(&resolved.file_name))
    };
    let title: String = if title.is_empty() {
        resolved.file_name.chars().take(TITLE_CHARS).collect()
    } else {
        title.chars().take(TITLE_CHARS).collect()
    };
    let blob = store.put_blob(bytes)?;
    let mut doc = json!({
        "id": blob,
        "owner": owner,
        "name": resolved.file_name,
        "mimeType": resolved.mime,
        "size": bytes.len(),
        "url": format!("/api/artifacts/{blob}"),
        "threadId": thread,
        "sourcePath": resolved.source_path,
        "createdAt": iso_now()
    });
    let Some(kind) = resolved.kind else {
        store.put("artifacts", &blob, &doc)?;
        return Ok(json!({
            "id": blob,
            "name": resolved.file_name,
            "mimeType": resolved.mime,
            "size": bytes.len(),
            "url": format!("/api/artifacts/{blob}")
        }));
    };
    let group = group.unwrap_or_else(|| blob.clone());
    doc["groupId"] = json!(group);
    doc["version"] = json!(version);
    doc["title"] = json!(title);
    doc["type"] = json!(kind);
    store.put("artifacts", &blob, &doc)?;
    Ok(view(&Member {
        doc,
        group,
        version,
        kind,
        title,
    }))
}

const NEWER_VERSION: &str =
    "A newer version of this file exists. Open the latest version before saving.";

pub fn save_version(ctx: &Ctx, id: &str) -> Reply {
    let parts =
        match crate::multipart::parse(ctx.body_bytes, ctx.content_type, PUBLISH_BYTES + 65_536) {
            Ok(parts) => parts,
            Err(_) => return Reply::error(400, "Send the edited file as one multipart form file."),
        };
    let Some(file) = parts.into_iter().find(|part| part.name == "file") else {
        return Reply::error(400, "Send the edited file as one multipart form file.");
    };
    let bytes = file.body;
    if bytes.is_empty() {
        return Reply::error(400, "The file is empty.");
    }
    if bytes.len() > PUBLISH_BYTES {
        return Reply::error(
            400,
            format!(
                "Files up to {} MB can be saved.",
                PUBLISH_BYTES / (1024 * 1024)
            ),
        );
    }
    let Some(doc) = ctx
        .store
        .get("artifacts", id)
        .filter(|doc| owner_ok(doc, ctx.owner))
    else {
        return Reply::error(404, "File not found.");
    };
    let name = text(&doc, "name");
    let mime = text(&doc, "mimeType");
    let Some(kind) = sheet_guard::kind_of(&name, &mime) else {
        return Reply::error(400, "This file type cannot be edited.");
    };
    if let Err(reason) = sheet_guard::check(kind, &bytes) {
        return Reply::error(400, reason);
    }
    let Some(member) = member_of(doc.clone()) else {
        return Reply::error(400, "This file type cannot be edited.");
    };
    let guard = match PUBLISH_LOCK.lock() {
        Ok(guard) => guard,
        Err(_) => return Reply::error(500, "Saving is unavailable."),
    };
    let group = group_members(ctx.store.as_ref(), ctx.owner, &member.group);
    if group
        .first()
        .is_none_or(|latest| text(&latest.doc, "id") != id)
    {
        return Reply::error(409, NEWER_VERSION);
    }
    let resolved = Publication {
        source_path: text(&doc, "sourcePath"),
        relative_path: String::new(),
        file_name: name,
        mime,
        kind: Some(member.kind),
    };
    let saved = publish_locked(
        ctx.store.as_ref(),
        ctx.owner,
        &text(&doc, "threadId"),
        &resolved,
        &bytes,
        Some(&member.group),
    );
    drop(guard);
    match saved {
        Ok(view) => {
            let wrote = write_back(ctx, &doc, &bytes);
            if let Err(error) = ctx.store.patch(
                "artifacts",
                &text(&view, "id"),
                &json!({ "ownerEditedAt": iso_now(), "wroteBack": wrote }),
            ) {
                eprintln!("Could not mark the owner's edit of an artifact: {error}");
            }
            ctx.refresh();
            Reply::ok(view)
        }
        Err(error) => Reply::error(500, format!("Could not save the new version: {error}")),
    }
}

fn write_back(ctx: &Ctx, doc: &Value, bytes: &[u8]) -> bool {
    let thread = text(doc, "threadId");
    let Some(path) = text(doc, "sourcePath")
        .strip_prefix(&format!("/workspace/{thread}/"))
        .map(str::to_string)
        .filter(|path| !thread.is_empty() && !path.is_empty())
    else {
        return false;
    };
    match ctx.runtime.run_workspace(
        &thread,
        crate::runtime::workspace::WorkspaceQuery::Copy {
            path: &path,
            content: bytes,
        },
        std::time::Duration::from_secs(60),
    ) {
        Ok(_) => true,
        Err(error) => {
            eprintln!("Could not write the owner's edit back to the workspace file: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    const THREAD: &str = "10000000-0000-4000-8000-000000000001";

    fn call(
        store: &Arc<Store>,
        method: &'static str,
        path: &str,
        query: &HashMap<String, String>,
    ) -> Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        super::super::pages::handle(&Ctx {
            method,
            path,
            query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        })
        .unwrap()
    }

    fn publish_at(
        store: &Store,
        path: &str,
        bytes: &[u8],
        artifact: Option<&str>,
    ) -> Result<Value, String> {
        let resolved = resolve_publication(THREAD, path, None, artifact)?;
        publish(store, crate::api::OWNER, THREAD, &resolved, bytes, artifact)
    }

    #[test]
    fn paths_outside_the_chat_workspace_are_refused() {
        for path in [
            "",
            "../other/a.md",
            "/etc/passwd",
            "a\\b.md",
            "docs/../../x.md",
        ] {
            assert!(
                resolve_publication(THREAD, path, None, None).is_err(),
                "{path}"
            );
        }
        let long = "a".repeat(4097);
        assert!(resolve_publication(THREAD, &long, None, None).is_err());
        let ok = resolve_publication(THREAD, "reports/./q1.n8n.json", Some("Flow"), None).unwrap();
        assert_eq!(ok.relative_path, "reports/q1.n8n.json");
        assert_eq!(ok.file_name, "Flow.n8n.json");
        assert!(resolve_publication(THREAD, "contact.vcf", None, Some("x")).is_err());
    }

    #[test]
    fn a_text_file_named_as_a_document_is_refused_and_a_real_one_is_published() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let notes = b"# Notes\nplain text";
        for path in ["notes.pdf", "NOTES.DOCX", "sheet.xlsx", "deck.pptx"] {
            let refused = publish_at(&store, path, notes, None).unwrap_err();
            assert!(
                refused.contains("is not a real") && refused.contains("workspace_write"),
                "{path}: {refused}"
            );
        }
        assert!(store.all("artifacts").is_empty());
        assert!(publish_at(&store, "notes.pdf", b"%PDF-1.7 body", None).is_ok());
        assert!(publish_at(&store, "letter.docx", b"PK\x03\x04 body", None).is_ok());
        let ole = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 protected body";
        for path in ["locked.docx", "locked.xlsx", "locked.pptx"] {
            assert!(publish_at(&store, path, ole, None).is_ok(), "{path}");
        }
        let mut late = vec![b'x'; 1019];
        late.extend_from_slice(b"%PDF-1.7 body");
        assert!(publish_at(&store, "late.pdf", &late, None).is_ok());
        let mut too_late = vec![b'x'; 1025];
        too_late.extend_from_slice(b"%PDF-1.7 body");
        let refused = publish_at(&store, "later.pdf", &too_late, None).unwrap_err();
        assert!(refused.contains("does not match") && !refused.contains("copied"));
        assert!(publish_at(&store, "notes.pdf", ole, None).is_err());
        assert!(publish_at(&store, "notes.md", notes, None).is_ok());
    }

    #[test]
    fn the_same_path_publishes_new_versions_and_identical_bytes_dedupe() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let first = publish_at(&store, "notes/plan.md", b"# Plan\none", None).unwrap();
        let again = publish_at(&store, "notes/plan.md", b"# Plan\none", None).unwrap();
        assert_eq!(first["id"], again["id"]);
        let second = publish_at(&store, "notes/plan.md", b"# Plan\ntwo", None).unwrap();
        assert_eq!(second["version"]["version"], json!(2));
        assert_eq!(second["version"]["id"], first["version"]["id"]);
        let group = first["version"]["id"].as_str().unwrap().to_string();

        let listed = call(&store, "GET", "/api/artifacts", &HashMap::new());
        let items = listed.body["artifacts"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], json!(group));
        assert_eq!(items[0]["version"], json!(2));
        assert_eq!(items[0]["artifact"]["id"], second["id"]);
        let versions = call(
            &store,
            "GET",
            &format!("/api/artifacts/{group}/versions"),
            &HashMap::new(),
        );
        assert_eq!(versions.body["versions"].as_array().unwrap().len(), 2);

        let by_id = publish_at(&store, "other/renamed.md", b"# Plan\nthree", Some(&group)).unwrap();
        assert_eq!(by_id["version"]["version"], json!(3));
        let foreign = publish_at(
            &store,
            "x.md",
            b"x",
            Some("20000000-0000-4000-8000-000000000002"),
        );
        assert_eq!(foreign.unwrap_err(), "The artifact is unavailable.");
        let mismatch = publish_at(&store, "chart.png", b"png", Some(&group));
        assert_eq!(
            mismatch.unwrap_err(),
            "This artifact is kept under docs, so a images file cannot replace it."
        );
    }

    #[test]
    fn contact_cards_are_not_artifacts_and_pages_use_a_stable_cursor() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        publish_at(&store, "card.vcf", b"BEGIN:VCARD", None).unwrap();
        for name in ["a", "b", "c"] {
            publish_at(&store, &format!("{name}.md"), name.as_bytes(), None).unwrap();
        }
        let same = iso_now();
        for mut artifact in store.all("artifacts") {
            artifact["createdAt"] = json!(same);
            store
                .put("artifacts", &text(&artifact, "id"), &artifact)
                .unwrap();
        }
        let mut query = HashMap::new();
        query.insert("limit".to_string(), "2".to_string());
        let first = call(&store, "GET", "/api/artifacts", &query);
        let page = first.body["artifacts"].as_array().unwrap();
        assert_eq!(page.len(), 2);
        let next = first.body["next"].as_str().unwrap().to_string();
        query.insert("before".to_string(), next);
        let second = call(&store, "GET", "/api/artifacts", &query);
        let rest = second.body["artifacts"].as_array().unwrap();
        assert_eq!(rest.len(), 1);
        assert!(second.body.get("next").is_none());
        let mut seen: Vec<&str> = page
            .iter()
            .chain(rest)
            .map(|item| item["title"].as_str().unwrap())
            .collect();
        seen.sort();
        assert_eq!(seen, ["a", "b", "c"]);
    }

    #[test]
    fn deleting_an_artifact_scrubs_links_and_attachments_from_messages() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let one = publish_at(&store, "r.md", b"one", None).unwrap();
        let two = publish_at(&store, "r.md", b"two", None).unwrap();
        let group = one["version"]["id"].as_str().unwrap().to_string();
        let link = format!(
            "[the report](/api/artifacts/{})",
            two["id"].as_str().unwrap()
        );
        store
            .put(
                "messages",
                "m1",
                &json!({ "id": "m1", "role": "assistant", "text": link, "attachments": [one], "createdAt": iso_now() }),
            )
            .unwrap();
        store
            .put(
                "messages",
                "m2",
                &json!({ "id": "m2", "role": "assistant", "text": "see [the report](/api/artifacts/zzz) here", "attachments": [], "createdAt": iso_now() }),
            )
            .unwrap();
        let removed = call(
            &store,
            "DELETE",
            &format!("/api/artifacts/{group}"),
            &HashMap::new(),
        );
        assert_eq!(removed.status, 200);
        assert_eq!(store.count("artifacts").unwrap(), 0);
        let first = store.get("messages", "m1").unwrap();
        assert_eq!(first["text"], json!("the report"));
        assert_eq!(first["attachments"], json!([]));
        assert_eq!(
            store.get("messages", "m2").unwrap()["text"],
            json!("see [the report](/api/artifacts/zzz) here")
        );
        let gone = call(
            &store,
            "DELETE",
            &format!("/api/artifacts/{group}"),
            &HashMap::new(),
        );
        assert_eq!(gone.status, 404);
    }

    #[test]
    fn a_page_attachment_shows_its_version_the_way_the_app_reads_it() {
        let shown = attachment_view(json!({
            "id": "a1", "groupId": "page-1", "name": "list.html", "mimeType": "text/html",
            "size": 10, "title": "Reading list", "version": 3
        }));
        assert_eq!(shown["version"]["version"], json!(3));
        assert_eq!(shown["version"]["id"], json!("page-1"));
        assert_eq!(attachment_view(shown.clone()), shown);
        let plain = json!({ "id": "a2", "name": "photo.png", "mimeType": "image/png" });
        assert_eq!(attachment_view(plain.clone()), plain);
    }

    fn multipart_ctx<'a>(
        store: &'a Arc<Store>,
        owner: &'a str,
        path: &'a str,
        body: &'a [u8],
        live: &'a Arc<Live>,
        runtime: &'a Arc<RuntimeManager>,
        query: &'a HashMap<String, String>,
    ) -> Reply {
        super::super::pages::handle(&Ctx {
            method: "PUT",
            path,
            query,
            body: Value::Null,
            body_bytes: body,
            content_type: "multipart/form-data; boundary=x",
            store,
            live,
            runtime,
            owner,
        })
        .unwrap()
    }

    fn form(bytes: &[u8]) -> Vec<u8> {
        let mut body = b"--x\r\nContent-Disposition: form-data; name=\"file\"; filename=\"../../evil.csv\"\r\nContent-Type: text/csv\r\n\r\n".to_vec();
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n--x--\r\n");
        body
    }

    fn put(store: &Arc<Store>, owner: &str, id: &str, bytes: &[u8]) -> Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        multipart_ctx(
            store,
            owner,
            &format!("/api/artifacts/{id}"),
            &form(bytes),
            &live,
            &runtime,
            &HashMap::new(),
        )
    }

    #[test]
    fn saving_an_edit_makes_a_new_version_and_refuses_a_stale_or_foreign_one() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let first = publish_at(&store, "data/sales.csv", b"name,total\nAnna,10\n", None).unwrap();
        let first_id = first["id"].as_str().unwrap().to_string();
        let group = first["version"]["id"].as_str().unwrap().to_string();

        let saved = put(
            &store,
            crate::api::OWNER,
            &first_id,
            b"name,total\nAnna,12\n",
        );
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        assert_eq!(saved.body["version"]["version"], json!(2));
        assert_eq!(saved.body["name"], json!("sales.csv"));
        let second_id = saved.body["id"].as_str().unwrap().to_string();
        assert_ne!(second_id, first_id);
        assert_eq!(
            store.get_blob(&second_id).unwrap(),
            b"name,total\nAnna,12\n"
        );
        let doc = store.get("artifacts", &second_id).unwrap();
        assert_eq!(
            doc["sourcePath"],
            json!(format!("/workspace/{THREAD}/data/sales.csv"))
        );
        assert_eq!(doc["threadId"], json!(THREAD));

        let same = put(
            &store,
            crate::api::OWNER,
            &second_id,
            b"name,total\nAnna,12\n",
        );
        assert_eq!(same.status, 200);
        assert_eq!(same.body["id"], json!(second_id));
        let versions = call(
            &store,
            "GET",
            &format!("/api/artifacts/{group}/versions"),
            &HashMap::new(),
        );
        assert_eq!(versions.body["versions"].as_array().unwrap().len(), 2);

        let stale = put(
            &store,
            crate::api::OWNER,
            &first_id,
            b"name,total\nAnna,99\n",
        );
        assert_eq!(stale.status, 409);
        assert_eq!(
            stale.body["error"],
            json!("A newer version of this file exists. Open the latest version before saving.")
        );
        assert_eq!(store.count("artifacts").unwrap(), 2);

        let foreign = put(&store, "someone-else", &second_id, b"a,b\n");
        assert_eq!(foreign.status, 404);
        let missing = put(
            &store,
            crate::api::OWNER,
            "20000000-0000-4000-8000-000000000002",
            b"a,b\n",
        );
        assert_eq!(missing.status, 404);
        assert_eq!(store.count("artifacts").unwrap(), 2);
    }

    #[test]
    fn a_saved_edit_must_be_a_small_valid_editable_file() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let sheet = publish_at(&store, "sales.csv", b"a,b\n1,2\n", None).unwrap();
        let sheet_id = sheet["id"].as_str().unwrap();
        let note = publish_at(&store, "note.md", b"# hi", None).unwrap();
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let path = format!("/api/artifacts/{sheet_id}");
        let query = HashMap::new();

        let empty = multipart_ctx(
            &store,
            crate::api::OWNER,
            &path,
            &form(b""),
            &live,
            &runtime,
            &query,
        );
        assert_eq!(empty.status, 400);
        let not_form = super::super::pages::handle(&Ctx {
            method: "PUT",
            path: &path,
            query: &query,
            body: Value::Null,
            body_bytes: b"a,b\n",
            content_type: "text/csv",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        })
        .unwrap();
        assert_eq!(not_form.status, 400);
        let big = vec![b'a'; PUBLISH_BYTES + 1];
        let oversize = multipart_ctx(
            &store,
            crate::api::OWNER,
            &path,
            &form(&big),
            &live,
            &runtime,
            &query,
        );
        assert_eq!(oversize.status, 400);
        let untyped = put(
            &store,
            crate::api::OWNER,
            note["id"].as_str().unwrap(),
            b"# changed",
        );
        assert_eq!(untyped.status, 400);
        assert_eq!(
            untyped.body["error"],
            json!("This file type cannot be edited.")
        );
        let binary = put(&store, crate::api::OWNER, sheet_id, &[0x61, 0xFF, 0xFE]);
        assert_eq!(binary.status, 400);
        let hostile = put(
            &store,
            crate::api::OWNER,
            sheet_id,
            b"a,=HYPERLINK(\"https://example.com\")\n",
        );
        assert_eq!(hostile.status, 400);
        assert!(
            hostile.body["error"]
                .as_str()
                .unwrap()
                .contains("HYPERLINK")
        );
        assert_eq!(store.count("artifacts").unwrap(), 2);
    }

    #[test]
    fn a_saved_workbook_is_checked_for_links_and_macros_and_a_wide_csv_round_trips() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let plain = "<sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData>";
        let good = sheet_guard::tests::zip(&[
            ("[Content_Types].xml", "<Types/>"),
            ("xl/workbook.xml", "<workbook/>"),
            ("xl/worksheets/sheet1.xml", plain),
        ]);
        let published = publish_at(&store, "book.xlsx", &good, None).unwrap();
        let id = published["id"].as_str().unwrap();
        let linked = sheet_guard::tests::zip(&[
            ("[Content_Types].xml", "<Types/>"),
            ("xl/workbook.xml", "<workbook/>"),
            ("xl/worksheets/sheet1.xml", plain),
            ("xl/externalLinks/externalLink1.xml", "<x/>"),
        ]);
        let refused = put(&store, crate::api::OWNER, id, &linked);
        assert_eq!(refused.status, 400);
        let changed = sheet_guard::tests::zip(&[
            ("[Content_Types].xml", "<Types/>"),
            ("xl/workbook.xml", "<workbook/>"),
            (
                "xl/worksheets/sheet1.xml",
                "<sheetData><row r=\"1\"><c r=\"A1\"><v>2</v></c></row></sheetData>",
            ),
        ]);
        let saved = put(&store, crate::api::OWNER, id, &changed);
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        assert_eq!(saved.body["version"]["version"], json!(2));

        let rows: String = (0..210).map(|row| format!("r{row},{row}\n")).collect();
        let csv = publish_at(&store, "long.csv", b"a,b\n", None).unwrap();
        let wrote = put(
            &store,
            crate::api::OWNER,
            csv["id"].as_str().unwrap(),
            rows.as_bytes(),
        );
        assert_eq!(wrote.status, 200);
        let stored = store.get_blob(wrote.body["id"].as_str().unwrap()).unwrap();
        assert_eq!(String::from_utf8(stored).unwrap().lines().count(), 210);
        assert_eq!(
            super::super::pages::publication_mime("notes.markdown"),
            "text/markdown"
        );
    }

    #[test]
    fn a_saved_edit_is_marked_and_the_next_turn_is_told_it_is_the_owners_edit() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let first = publish_at(&store, "data/sales.csv", b"name,total\nAnna,10\n", None).unwrap();
        let saved = put(
            &store,
            crate::api::OWNER,
            first["id"].as_str().unwrap(),
            b"name,total\nAnna,12\n",
        );
        assert_eq!(saved.status, 200, "{:?}", saved.body);
        let doc = store
            .get("artifacts", saved.body["id"].as_str().unwrap())
            .unwrap();
        assert_eq!(doc["wroteBack"], json!(false));
        assert!(!text(&doc, "ownerEditedAt").is_empty());
        let system = format!("{} base", crate::llm::CURRENT_CONTEXT);
        let shown = super::super::turn_state::with_state(&store, THREAD, "turn-1", &system);
        assert!(shown.contains("[FILES THE OWNER EDITED]"), "{shown}");
        assert!(shown.contains("sales.csv (version 2)"), "{shown}");
        assert!(shown.contains("your copy there is out of date"), "{shown}");
        assert!(
            !super::super::turn_state::with_state(&store, "another-chat", "turn-2", &system)
                .contains("FILES THE OWNER EDITED")
        );
    }
}
