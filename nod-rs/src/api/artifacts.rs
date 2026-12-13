use super::pages::{
    artifact_type, convertible_download_formats, derive_title_from_html, normalize_title, owner_ok,
    publication_mime,
};
use super::{Ctx, Reply, text};
use crate::db::Store;
use crate::util::iso_now;
use serde_json::{Value, json};
use std::collections::HashMap;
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

fn suffix_of(file: &str) -> &str {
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
        return Err("Only files inside this workspace can be published.".to_string());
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

fn members(store: &Store, owner: &str) -> Vec<Member> {
    let mut legacy: HashMap<String, (String, u64)> = HashMap::new();
    let mut page_titles: HashMap<String, String> = HashMap::new();
    for page in store.all("pages") {
        if !owner_ok(&page, owner) {
            continue;
        }
        let id = text(&page, "id");
        page_titles.insert(id.clone(), text(&page, "title"));
        let artifact = text(&page, "artifactId");
        if !artifact.is_empty() {
            let revision = page.get("revision").and_then(Value::as_u64).unwrap_or(1);
            legacy.insert(artifact, (id, revision));
        }
    }
    for version in store.all("page_versions") {
        if owner_ok(&version, owner) {
            let revision = version.get("revision").and_then(Value::as_u64).unwrap_or(1);
            legacy.insert(
                text(&version, "artifactId"),
                (text(&version, "pageId"), revision),
            );
        }
    }
    let mut out = Vec::new();
    for doc in store.all("artifacts") {
        if !owner_ok(&doc, owner) {
            continue;
        }
        let id = text(&doc, "id");
        let name = text(&doc, "name");
        let mime = doc
            .get("mimeType")
            .or_else(|| doc.get("contentType"))
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream");
        if id.is_empty() {
            continue;
        }
        let Some(kind) = artifact_type(mime, &name) else {
            continue;
        };
        let linked = legacy.get(&id);
        let group = Some(text(&doc, "groupId"))
            .filter(|group| !group.is_empty())
            .or_else(|| linked.map(|(page, _)| page.clone()))
            .unwrap_or_else(|| id.clone());
        let version = doc
            .get("version")
            .and_then(Value::as_u64)
            .or_else(|| linked.map(|(_, revision)| *revision))
            .unwrap_or(1);
        let title = Some(text(&doc, "title"))
            .filter(|title| !title.is_empty())
            .or_else(|| {
                linked
                    .and_then(|(page, _)| page_titles.get(page))
                    .filter(|title| !title.is_empty())
                    .cloned()
            })
            .unwrap_or_else(|| normalize_title(strip_suffix(&name)));
        out.push(Member {
            doc,
            group,
            version,
            kind,
            title,
        });
    }
    out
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

fn group_members(store: &Store, owner: &str, id: &str) -> Vec<Member> {
    let all = members(store, owner);
    let group = all
        .iter()
        .find(|member| text(&member.doc, "id") == id)
        .map(|member| member.group.clone())
        .or_else(|| {
            all.iter()
                .any(|member| member.group == id)
                .then(|| id.to_string())
        });
    let Some(group) = group else {
        return Vec::new();
    };
    let mut found: Vec<Member> = all
        .into_iter()
        .filter(|member| member.group == group)
        .collect();
    found.sort_by_key(|member| std::cmp::Reverse(member.version));
    found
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

    let mut latest: HashMap<String, Member> = HashMap::new();
    for member in members(ctx.store.as_ref(), ctx.owner) {
        match latest.get(&member.group) {
            Some(current) if current.version >= member.version => {}
            _ => {
                latest.insert(member.group.clone(), member);
            }
        }
    }
    let mut rows: Vec<(String, String, Member)> = latest
        .into_values()
        .filter(|member| kind.as_deref().is_none_or(|kind| member.kind == kind))
        .filter(|member| {
            query.as_deref().is_none_or(|query| {
                member.title.to_ascii_lowercase().contains(query)
                    || text(&member.doc, "name")
                        .to_ascii_lowercase()
                        .contains(query)
            })
        })
        .map(|member| {
            let key = if sort == "title" {
                member.title.to_lowercase()
            } else {
                text(&member.doc, "createdAt")
            };
            (key, member.group.clone(), member)
        })
        .collect();
    rows.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    if sort == "newest" {
        rows.reverse();
    }
    if let Some((key, group)) = &cursor {
        rows.retain(|(row_key, row_group, _)| {
            let order = (row_key.as_str(), row_group.as_str()).cmp(&(key.as_str(), group.as_str()));
            if sort == "newest" {
                order.is_lt()
            } else {
                order.is_gt()
            }
        });
    }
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
    let found = members(ctx.store.as_ref(), ctx.owner)
        .into_iter()
        .find(|member| text(&member.doc, "id") == id);
    match found {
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

fn scrub_messages(store: &Store, ids: &[String]) {
    for mut message in store.messages_mentioning(ids) {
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
        let _ = store.put("messages", &message_id, &message);
    }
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
    for page in ctx.store.all("pages") {
        if owner_ok(&page, ctx.owner) && ids.contains(&text(&page, "artifactId")) {
            let page_id = text(&page, "id");
            for version in ctx.store.all("page_versions") {
                if text(&version, "pageId") == page_id {
                    ctx.store.delete("page_versions", &text(&version, "id"));
                }
            }
            ctx.store.delete("pages", &page_id);
        }
    }
    scrub_messages(ctx.store.as_ref(), &ids);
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
    let _guard = PUBLISH_LOCK
        .lock()
        .map_err(|_| "Publishing is unavailable.".to_string())?;
    let all = members(store, owner);
    let group = match artifact {
        Some(requested) => {
            let requested = requested.trim().to_ascii_lowercase();
            if !valid_group(&requested) || !all.iter().any(|member| member.group == requested) {
                return Err("The artifact is unavailable.".to_string());
            }
            Some(requested)
        }
        None => all
            .iter()
            .filter(|member| {
                text(&member.doc, "threadId") == thread
                    && text(&member.doc, "sourcePath") == resolved.source_path
            })
            .max_by_key(|member| (text(&member.doc, "createdAt"), member.version))
            .map(|member| member.group.clone()),
    };
    let latest = group.as_ref().and_then(|group| {
        all.iter()
            .filter(|member| &member.group == group)
            .max_by_key(|member| member.version)
    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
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
        assert_eq!(store.count("artifacts"), 0);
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
}
