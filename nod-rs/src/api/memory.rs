//! Owner-scoped memory view, notes, and preferences matching `shared/memory.ts`.

use super::{Ctx, Reply, bots, text};
use crate::db::Store;
use crate::util::{iso_now, parse_date, today, uuid};
use serde_json::{Value, json};

const NOTE_CHARS: usize = 4000;
const MAX_IMPORT: usize = 500;
const ARCHIVE_LIMIT: usize = 500;
const MEMORY_MISSING: &str = "Memory not found.";
const ARCHIVE_MISSING: &str = "This note is no longer in the archive.";
const ARCHIVE: &str = "memory_archive";
const AREAS: [&str; 5] = ["about", "preferences", "people", "routines", "lessons"];

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;

    match (method, path) {
        ("GET", "/api/memory/agents") => Some(agents(ctx)),
        ("GET", "/api/memory") => Some(view_reply(ctx)),
        ("PATCH", "/api/memory") => Some(patch_settings(ctx)),
        ("GET", "/api/memory/export") => Some(export_markdown(ctx)),
        ("POST", "/api/memory" | "/api/memory/notes") => Some(create(ctx)),
        ("POST", "/api/memory/import") => Some(import(ctx)),
        _ => path
            .strip_prefix("/api/memory/")
            .map(|rest| by_subpath(ctx, rest)),
    }
}

fn agents(ctx: &Ctx) -> Reply {
    let rows: Vec<Value> = bots::list_all_bots(ctx.store)
        .into_iter()
        .map(|bot| {
            json!({
                "id": text(&bot, "id"),
                "name": text(&bot, "name"),
                "role": text(&bot, "role")
            })
        })
        .collect();
    Reply::ok(Value::Array(rows))
}

fn by_subpath(ctx: &Ctx, rest: &str) -> Reply {
    match (ctx.method, rest) {
        ("POST", "archive/restore") => restore(ctx),
        ("POST", "archive/forget") => forget_archived(ctx),
        _ => match note_route(rest) {
            Some((path, None)) => match ctx.method {
                "GET" => read(ctx, &path),
                "PATCH" => change(ctx, &path),
                "DELETE" => forget(ctx, &path),
                _ => Reply::error(404, MEMORY_MISSING),
            },
            Some((path, Some("archive"))) if ctx.method == "POST" => archive_note(ctx, &path),
            Some((path, Some("share"))) if ctx.method == "POST" => share(ctx, &path),
            _ => Reply::error(404, MEMORY_MISSING),
        },
    }
}

fn note_route(rest: &str) -> Option<(String, Option<&'static str>)> {
    let rest = rest.strip_prefix("notes/")?;
    let (path, action) = match rest.rsplit_once('/') {
        Some((path, "archive")) => (path, Some("archive")),
        Some((path, "share")) => (path, Some("share")),
        _ => (rest, None),
    };
    split_path(path)?;
    Some((path.to_string(), action))
}

fn split_path(path: &str) -> Option<(&str, &str)> {
    let (area, id) = path.split_once('/')?;
    if !AREAS.contains(&area) || !is_slug(id) {
        return None;
    }
    Some((area, id))
}

fn is_slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn note_row_id(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, id)| id).unwrap_or(path)
}

fn active_note(store: &Store, path: &str) -> Option<Value> {
    store
        .get("memories", note_row_id(path))
        .filter(|note| text(note, "path") == path)
}

fn validate_note_text(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("Enter a note.".to_string());
    }
    if trimmed.chars().count() > NOTE_CHARS {
        return Err(format!("A note can be at most {NOTE_CHARS} characters."));
    }
    if trimmed
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
    {
        return Err("A note can't contain control characters.".to_string());
    }
    Ok(trimmed.to_string())
}

fn requested_expires(body: &Value) -> Result<Option<String>, String> {
    match body.get("expires") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            let value = value.trim();
            if value.is_empty() {
                return Ok(None);
            }
            if parse_date(value).is_none() {
                return Err("Use a date like 2026-01-31 for the end date.".to_string());
            }
            if value < today().as_str() {
                return Err("Choose an end date today or later.".to_string());
            }
            Ok(Some(value.to_string()))
        }
        Some(_) => Err("The end date must be a date.".to_string()),
    }
}

fn record_version(
    store: &Store,
    note: &Value,
    reason: &str,
    by: Option<&str>,
) -> Result<(), String> {
    let path = text(note, "path");
    let entry = json!({
        "path": path,
        "area": text(note, "area"),
        "text": text(note, "text"),
        "reason": reason,
        "by": by,
        "archived": iso_now(),
        "botId": note.get("botId").cloned().unwrap_or(Value::Null),
        "expires": note.get("expires").cloned().unwrap_or(Value::Null),
        "sources": note.get("sources").cloned().unwrap_or_else(|| json!([])),
        "fact": note.get("fact").cloned().unwrap_or(Value::Null)
    });
    store.put(ARCHIVE, &format!("{path}@{}", uuid()), &entry)?;
    trim_archive(store);
    Ok(())
}

fn trim_archive(store: &Store) {
    let mut rows = store.pairs(ARCHIVE);
    if rows.len() <= ARCHIVE_LIMIT {
        return;
    }
    rows.sort_by_key(|(_, entry)| text(entry, "archived"));
    let excess = rows.len() - ARCHIVE_LIMIT;
    for (key, _) in rows.into_iter().take(excess) {
        store.delete(ARCHIVE, &key);
    }
}

fn archive_current(
    store: &Store,
    note: &Value,
    reason: &str,
    by: Option<&str>,
) -> Result<(), String> {
    record_version(store, note, reason, by)?;
    store.delete("memories", note_row_id(&text(note, "path")));
    Ok(())
}

fn sweep_expired(store: &Store, bot_id: &str) {
    let today_key = today();
    let expired: Vec<Value> = store
        .all("memories")
        .into_iter()
        .filter(|note| bots::note_belongs_to_bot(note, bot_id))
        .filter(|note| bots::note_expired(note, &today_key))
        .collect();
    for note in expired {
        let _ = archive_current(store, &note, "expired", None);
    }
}

fn archived_view(entry: &Value) -> Value {
    let reason = text(entry, "reason");
    let mut view = json!({
        "path": text(entry, "path"),
        "area": text(entry, "area"),
        "text": text(entry, "text"),
        "reason": if reason.is_empty() { "manual".to_string() } else { reason },
        "by": entry.get("by").cloned().unwrap_or(Value::Null),
        "archived": text(entry, "archived"),
        "botId": entry.get("botId").cloned().unwrap_or(Value::Null),
        "sources": entry.get("sources").cloned().unwrap_or_else(|| json!([]))
    });
    if let Some(fact) = entry.get("fact").filter(|value| !value.is_null()) {
        view["fact"] = fact.clone();
    }
    view
}

fn target_bot_id(ctx: &Ctx) -> String {
    let requested = ctx.param("botId").or_else(|| {
        ctx.body
            .get("botId")
            .and_then(Value::as_str)
            .map(String::from)
    });
    bots::resolve_memory_bot_id(ctx.store, requested.as_deref())
}

fn memory_settings(ctx: &Ctx, bot_id: &str) -> (bool, bool) {
    bots::bot_memory_settings(ctx.store, bot_id)
}

fn to_memory_note(raw: &Value) -> Option<Value> {
    let id = raw
        .get("path")
        .or_else(|| raw.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let area = raw
        .get("area")
        .and_then(Value::as_str)
        .filter(|a| AREAS.contains(a))
        .unwrap_or("about");
    let text_val = raw
        .get("text")
        .or_else(|| raw.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let status = raw
        .get("status")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "stated" | "observed" | "tentative"))
        .unwrap_or("stated");
    let updated = raw
        .get("updated")
        .or_else(|| raw.get("updatedAt"))
        .or_else(|| raw.get("createdAt"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(iso_now);
    let path = if id.contains('/') {
        id.to_string()
    } else {
        format!("{area}/{id}")
    };
    let bot_id = raw
        .get("botId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(bots::MAIN_BOT_ID);
    let mut note = json!({
        "path": path,
        "area": area,
        "text": text_val,
        "status": status,
        "updated": updated,
        "botId": bot_id,
        "edited": raw.get("edited").cloned().unwrap_or(Value::Null),
        "expires": raw.get("expires").cloned().unwrap_or(Value::Null),
        "learnedFrom": raw.get("learnedFrom").cloned().unwrap_or(Value::Null),
        "sources": raw.get("sources").cloned().unwrap_or_else(|| json!([]))
    });
    if let Some(fact) = raw.get("fact").filter(|value| !value.is_null()) {
        note["fact"] = fact.clone();
    }
    Some(note)
}

fn build_view(ctx: &Ctx) -> Value {
    let bot_id = target_bot_id(ctx);
    let (saving, sensitive) = memory_settings(ctx, &bot_id);
    sweep_expired(ctx.store, &bot_id);

    let mut notes: Vec<Value> = ctx
        .store
        .all("memories")
        .iter()
        .filter(|raw| bots::note_belongs_to_bot(raw, &bot_id))
        .filter_map(to_memory_note)
        .collect();
    notes.sort_by(|left, right| {
        text(right, "updated")
            .cmp(&text(left, "updated"))
            .then_with(|| text(left, "path").cmp(&text(right, "path")))
    });

    let mut archive: Vec<Value> = ctx
        .store
        .pairs(ARCHIVE)
        .into_iter()
        .filter(|(_, entry)| bots::note_belongs_to_bot(entry, &bot_id))
        .map(|(_, entry)| archived_view(&entry))
        .collect();
    archive.sort_by_key(|entry| std::cmp::Reverse(text(entry, "archived")));

    let visible_bots_memories = if bot_id == bots::MAIN_BOT_ID {
        bots::context_snapshot(ctx.store, &bot_id)
            .and_then(|snap| snap.get("visibleBots").cloned())
            .unwrap_or_else(|| json!([]))
    } else {
        json!([])
    };

    json!({
        "botId": bot_id,
        "saving": saving,
        "sensitive": sensitive,
        "notes": notes,
        "visibleBotsMemories": visible_bots_memories,
        "archive": archive,
        "skills": []
    })
}

fn view_reply(ctx: &Ctx) -> Reply {
    Reply::ok(build_view(ctx))
}

fn patch_settings(ctx: &Ctx) -> Reply {
    let bot_id = target_bot_id(ctx);
    bots::update_bot_memory_settings(ctx.store, &bot_id, &ctx.body);
    ctx.refresh();
    Reply::ok(build_view(ctx))
}

fn export_markdown(ctx: &Ctx) -> Reply {
    let view = build_view(ctx);
    let mut out = String::from("# Nod Memory\n\n");
    if let Some(notes) = view.get("notes").and_then(Value::as_array) {
        for note in notes {
            let area = note.get("area").and_then(Value::as_str).unwrap_or("about");
            let body = note.get("text").and_then(Value::as_str).unwrap_or("");
            if !body.is_empty() {
                out.push_str(&format!("- [{area}] {body}\n"));
            }
        }
    }
    Reply::text(200, out, "text/markdown; charset=utf-8")
}

fn create(ctx: &Ctx) -> Reply {
    let primary = text(&ctx.body, "text");
    let raw = if primary.trim().is_empty() {
        text(&ctx.body, "content")
    } else {
        primary
    };
    let content = match validate_note_text(&raw) {
        Ok(content) => content,
        Err(error) => return Reply::error(400, error),
    };
    let raw_area = text(&ctx.body, "area");
    let area = if AREAS.contains(&raw_area.as_str()) {
        raw_area.as_str()
    } else {
        "about"
    };
    let expires = match requested_expires(&ctx.body) {
        Ok(expires) => expires,
        Err(error) => return Reply::error(400, error),
    };
    let bot_id = target_bot_id(ctx);
    let id = uuid();
    let path = format!("{area}/{id}");
    let now = iso_now();
    let memory = json!({
        "id": id,
        "botId": bot_id,
        "path": path,
        "area": area,
        "text": content,
        "content": content,
        "status": "stated",
        "source": "manual",
        "expires": expires,
        "updated": now,
        "createdAt": now,
        "updatedAt": now,
        "edited": now,
        "sources": []
    });
    if let Err(error) = ctx.store.put("memories", &id, &memory) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    let mut update = build_view(ctx);
    if let Some(obj) = update.as_object_mut() {
        obj.insert("path".to_string(), json!(path));
    }
    Reply::ok(update)
}

fn fold_note(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn import(ctx: &Ctx) -> Reply {
    let bot_id = target_bot_id(ctx);
    let items = ctx
        .body
        .get("items")
        .or_else(|| ctx.body.get("notes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut known: Vec<String> = ctx
        .store
        .all("memories")
        .into_iter()
        .filter(|note| bots::is_note_accessible_to_bot(note, &bot_id))
        .map(|note| fold_note(&text(&note, "text")))
        .collect();
    let mut added = 0;
    let mut existing = 0;
    let mut skipped = 0;
    for item in items.iter().take(MAX_IMPORT) {
        let raw = item
            .get("text")
            .or_else(|| item.get("content"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Ok(content) = validate_note_text(raw) else {
            skipped += 1;
            continue;
        };
        let folded = fold_note(&content);
        if known.contains(&folded) {
            existing += 1;
            continue;
        }
        known.push(folded);
        let id = uuid();
        let now = iso_now();
        let memory = json!({
            "id": id,
            "botId": bot_id,
            "path": format!("about/{id}"),
            "area": "about",
            "text": content,
            "content": content,
            "status": "stated",
            "source": "import",
            "updated": now,
            "createdAt": now,
            "updatedAt": now,
            "edited": now,
            "sources": []
        });
        if ctx.store.put("memories", &id, &memory).is_ok() {
            added += 1;
        } else {
            skipped += 1;
        }
    }
    skipped += items.len().saturating_sub(MAX_IMPORT);
    if added > 0 {
        ctx.refresh();
    }
    let mut update = build_view(ctx);
    if let Some(obj) = update.as_object_mut() {
        obj.insert(
            "imported".to_string(),
            json!({ "added": added, "existing": existing, "skipped": skipped }),
        );
    }
    Reply::ok(update)
}

fn read(ctx: &Ctx, path: &str) -> Reply {
    let bot_id = target_bot_id(ctx);
    match active_note(ctx.store, path).filter(|note| bots::is_note_accessible_to_bot(note, &bot_id))
    {
        Some(note) => Reply::ok(note),
        None => Reply::error(404, MEMORY_MISSING),
    }
}

fn change(ctx: &Ctx, path: &str) -> Reply {
    let bot_id = target_bot_id(ctx);
    let Some(note) =
        active_note(ctx.store, path).filter(|note| bots::is_note_accessible_to_bot(note, &bot_id))
    else {
        return Reply::error(404, MEMORY_MISSING);
    };
    let requested_text = match ctx.body.get("text") {
        None => None,
        Some(Value::String(value)) => match validate_note_text(value) {
            Ok(value) => Some(value),
            Err(error) => return Reply::error(400, error),
        },
        Some(_) => return Reply::error(400, "The note text must be a string."),
    };
    let requested_expires = match ctx.body.get("expires") {
        None => None,
        Some(_) => match requested_expires(&ctx.body) {
            Ok(value) => Some(value),
            Err(error) => return Reply::error(400, error),
        },
    };
    let confirm = ctx
        .body
        .get("confirm")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if requested_text.is_none() && requested_expires.is_none() && !confirm {
        return Reply::error(400, "Choose what to change in this note.");
    }
    let current_text = text(&note, "text");
    let current_expires = note
        .get("expires")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let next_text = requested_text.unwrap_or_else(|| current_text.clone());
    let next_expires = match requested_expires {
        Some(value) => value,
        None => current_expires.clone(),
    };
    let rewritten = next_text != current_text;
    if !rewritten
        && next_expires == current_expires
        && (!confirm || text(&note, "status") == "stated")
    {
        return Reply::ok(build_view(ctx));
    }
    if rewritten && let Err(error) = record_version(ctx.store, &note, "superseded", Some(path)) {
        return Reply::error(500, error);
    }
    let now = iso_now();
    let mut next = note.clone();
    if let Some(object) = next.as_object_mut() {
        object.insert("text".to_string(), Value::String(next_text.clone()));
        object.insert("content".to_string(), Value::String(next_text));
        object.insert(
            "expires".to_string(),
            next_expires.map(Value::String).unwrap_or(Value::Null),
        );
        object.insert("updated".to_string(), json!(now));
        object.insert("updatedAt".to_string(), json!(now));
        object.insert("edited".to_string(), json!(now));
        if rewritten {
            object.insert("sources".to_string(), json!([]));
        }
        if rewritten || confirm {
            object.insert("status".to_string(), json!("stated"));
        }
    }
    if let Err(error) = ctx.store.put("memories", note_row_id(path), &next) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(build_view(ctx))
}

fn archive_note(ctx: &Ctx, path: &str) -> Reply {
    let bot_id = target_bot_id(ctx);
    let Some(note) =
        active_note(ctx.store, path).filter(|note| bots::is_note_accessible_to_bot(note, &bot_id))
    else {
        return Reply::error(404, MEMORY_MISSING);
    };
    if let Err(error) = archive_current(ctx.store, &note, "manual", None) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(build_view(ctx))
}

fn restore(ctx: &Ctx) -> Reply {
    let bot_id = target_bot_id(ctx);
    let path = text(&ctx.body, "path");
    let archived = text(&ctx.body, "archived");
    let Some((key, item)) = ctx.store.pairs(ARCHIVE).into_iter().find(|(_, entry)| {
        text(entry, "path") == path
            && text(entry, "archived") == archived
            && bots::note_belongs_to_bot(entry, &bot_id)
    }) else {
        return Reply::error(404, ARCHIVE_MISSING);
    };
    let Some((area, id)) = split_path(&path) else {
        return Reply::error(404, ARCHIVE_MISSING);
    };
    let current = active_note(ctx.store, &path);
    if let Some(current) = &current
        && let Err(error) = record_version(ctx.store, current, "superseded", Some(&path))
    {
        return Reply::error(500, error);
    }
    let now = iso_now();
    let restored = text(&item, "text");
    let expires = text(&item, "expires");
    let mut row = current.unwrap_or_else(|| {
        json!({
            "id": id,
            "path": path,
            "area": area,
            "botId": item.get("botId").cloned().unwrap_or(Value::Null),
            "source": "restored",
            "createdAt": now
        })
    });
    if let Some(object) = row.as_object_mut() {
        object.insert("text".to_string(), Value::String(restored.clone()));
        object.insert("content".to_string(), Value::String(restored));
        object.insert("status".to_string(), json!("stated"));
        object.insert("edited".to_string(), json!(now));
        object.insert("updated".to_string(), json!(now));
        object.insert("updatedAt".to_string(), json!(now));
        object.insert(
            "sources".to_string(),
            item.get("sources").cloned().unwrap_or_else(|| json!([])),
        );
        object.insert(
            "expires".to_string(),
            if !expires.is_empty() && expires.as_str() >= today().as_str() {
                Value::String(expires)
            } else {
                Value::Null
            },
        );
    }
    if let Err(error) = ctx.store.put("memories", id, &row) {
        return Reply::error(500, error);
    }
    ctx.store.delete(ARCHIVE, &key);
    ctx.refresh();
    let mut view = build_view(ctx);
    if let Some(object) = view.as_object_mut() {
        object.insert("path".to_string(), json!(path));
    }
    Reply::ok(view)
}

fn forget_archived(ctx: &Ctx) -> Reply {
    let bot_id = target_bot_id(ctx);
    let path = text(&ctx.body, "path");
    let archived = text(&ctx.body, "archived");
    let key = ctx
        .store
        .pairs(ARCHIVE)
        .into_iter()
        .find_map(|(key, entry)| {
            (text(&entry, "path") == path
                && text(&entry, "archived") == archived
                && bots::note_belongs_to_bot(&entry, &bot_id))
            .then_some(key)
        });
    let Some(key) = key else {
        return Reply::error(404, ARCHIVE_MISSING);
    };
    ctx.store.delete(ARCHIVE, &key);
    ctx.refresh();
    Reply::ok(build_view(ctx))
}

fn forget(ctx: &Ctx, path: &str) -> Reply {
    let bot_id = target_bot_id(ctx);
    let versions: Vec<String> = ctx
        .store
        .pairs(ARCHIVE)
        .into_iter()
        .filter(|(_, entry)| {
            text(entry, "path") == path && bots::is_note_accessible_to_bot(entry, &bot_id)
        })
        .map(|(key, _)| key)
        .collect();
    let removed = active_note(ctx.store, path)
        .filter(|note| bots::is_note_accessible_to_bot(note, &bot_id))
        .map(|_| ctx.store.delete("memories", note_row_id(path)))
        .unwrap_or(false);
    if !removed && versions.is_empty() {
        return Reply::error(404, MEMORY_MISSING);
    }
    for key in versions {
        ctx.store.delete(ARCHIVE, &key);
    }
    ctx.refresh();
    Reply::ok(build_view(ctx))
}

fn share(ctx: &Ctx, path: &str) -> Reply {
    let bot_id = target_bot_id(ctx);
    if bot_id == bots::MAIN_BOT_ID {
        return Reply::error(400, "This note is already shared.");
    }
    let Some(note) =
        active_note(ctx.store, path).filter(|note| bots::is_note_accessible_to_bot(note, &bot_id))
    else {
        return Reply::error(404, MEMORY_MISSING);
    };
    let now = iso_now();
    let mut shared = note.clone();
    if let Some(object) = shared.as_object_mut() {
        object.insert("botId".to_string(), json!(bots::MAIN_BOT_ID));
        object.insert("updated".to_string(), json!(now));
        object.insert("updatedAt".to_string(), json!(now));
    }
    if let Err(error) = ctx.store.put("memories", note_row_id(path), &shared) {
        return Reply::error(500, error);
    }
    for (key, mut entry) in ctx.store.pairs(ARCHIVE) {
        if text(&entry, "path") != path || !bots::is_note_accessible_to_bot(&entry, &bot_id) {
            continue;
        }
        if let Some(object) = entry.as_object_mut() {
            object.insert("botId".to_string(), json!(bots::MAIN_BOT_ID));
        }
        if let Err(error) = ctx.store.put(ARCHIVE, &key, &entry) {
            return Reply::error(500, error);
        }
    }
    ctx.refresh();
    Reply::ok(build_view(ctx))
}

#[cfg(test)]
mod tests {
    use super::note_route;
    use crate::api::bots::note_expired;
    use serde_json::json;

    #[test]
    fn note_routes_are_exact() {
        assert_eq!(
            note_route("notes/about/abc"),
            Some(("about/abc".to_string(), None))
        );
        assert_eq!(
            note_route("notes/people/abc/archive"),
            Some(("people/abc".to_string(), Some("archive")))
        );
        assert_eq!(
            note_route("notes/routines/abc/share"),
            Some(("routines/abc".to_string(), Some("share")))
        );
        assert!(note_route("notes/about").is_none());
        assert!(note_route("notes/about/abc/other").is_none());
        assert!(note_route("notes/about/abc/archive/share").is_none());
        assert!(note_route("notes/unknown/abc").is_none());
        assert!(note_route("notes/about/../abc").is_none());
        assert!(note_route("archive/restore").is_none());
        assert!(note_route("skills/abc").is_none());
    }

    #[test]
    fn old_versions_are_dropped_past_the_cap() {
        let store = crate::db::Store::open_in_memory().unwrap();
        for index in 0..super::ARCHIVE_LIMIT + 5 {
            let note = json!({
                "path": format!("about/{index}"),
                "area": "about",
                "text": "note",
                "botId": "main",
                "sources": [],
                "updated": "2026-01-01T00:00:00.000Z"
            });
            super::record_version(&store, &note, "superseded", None).unwrap();
        }
        assert_eq!(store.count(super::ARCHIVE), super::ARCHIVE_LIMIT);
    }

    #[test]
    fn end_dates_only_hide_notes_after_the_day() {
        let note = json!({ "expires": "2026-03-04" });
        assert!(!note_expired(&note, "2026-03-04"));
        assert!(!note_expired(&note, "2026-03-03"));
        assert!(note_expired(&note, "2026-03-05"));
        assert!(!note_expired(&json!({}), "2026-03-05"));
        assert!(!note_expired(&json!({ "expires": null }), "2026-03-05"));
        assert!(!note_expired(&json!({ "expires": "soon" }), "2026-03-05"));
    }
}
