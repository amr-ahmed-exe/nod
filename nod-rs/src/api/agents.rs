use super::{Ctx, Reply, bots, text};
use crate::db::Store;
use crate::util::{iso_now, uuid};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const AGENT_NAME_LIMIT: usize = 60;
const AGENT_DESCRIPTION_LIMIT: usize = 200;
const AGENT_INSTRUCTIONS_LIMIT: usize = 4000;
const AGENT_ALLOWLIST_LIMIT: usize = 50;
const AGENT_PICTURE_BYTES: u64 = 2 * 1024 * 1024;
const ROOM_MEMBER_LIMIT: usize = 8;
const ROOM_NAME_LIMIT: usize = 160;

const AGENT_COLORS: [&str; 8] = [
    "blush", "rose", "pink", "berry", "mist", "stone", "slate", "ink",
];

const AGENT_SKILLS: [(&str, &str); 6] = [
    ("web", "Read public web pages"),
    ("pages", "Make and update Pages"),
    ("schedules", "Set reminders and recurring runs"),
    ("memory", "Read and save notes with you"),
    ("jobs", "Use the job search tools"),
    ("files", "Work with attached files"),
];

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let method = ctx.method;
    let path = ctx.path;
    if path == "/api/agents/choices" && method == "GET" {
        return Some(choices(ctx));
    }
    if path == "/api/agents/schedules" {
        return match method {
            "GET" => Some(schedules(ctx)),
            "PUT" | "PATCH" => Some(update_schedules(ctx)),
            _ => None,
        };
    }
    if let Some(schedule_id) = path.strip_prefix("/api/agents/schedules/") {
        return match method {
            "PUT" | "PATCH" => Some(update_schedule_link(ctx, schedule_id)),
            _ => None,
        };
    }
    if path == "/api/agents" {
        return match method {
            "GET" => Some(list(ctx)),
            "POST" => Some(create(ctx)),
            _ => None,
        };
    }
    if let Some(rest) = path.strip_prefix("/api/agents/") {
        return agent_action(ctx, rest);
    }
    if path == "/api/rooms" {
        return match method {
            "GET" => Some(rooms_list(ctx)),
            "POST" => Some(create_room(ctx)),
            _ => None,
        };
    }
    if let Some(rest) = path.strip_prefix("/api/rooms/") {
        return room_action(ctx, rest);
    }
    None
}

fn agent_action(ctx: &Ctx, rest: &str) -> Option<Reply> {
    let mut parts = rest.split('/').filter(|part| !part.is_empty());
    let id = parts.next()?;
    let action = parts.next();
    match (ctx.method, action) {
        ("GET", None) => Some(get_agent(ctx, id)),
        ("PATCH", None) | ("PUT", None) => Some(update_agent(ctx, id)),
        ("DELETE", None) => Some(delete_agent(ctx, id)),
        ("GET", Some("context")) => Some(agent_context(ctx, id)),
        ("POST", Some("select")) => Some(select_agent(ctx, id)),
        ("POST", Some("chat")) if parts.next() == Some("new") => Some(new_agent_chat(ctx, id)),
        _ => None,
    }
}

fn list(ctx: &Ctx) -> Reply {
    let meta = bots::meta(ctx.store);
    let active = text(&meta, "activeBotId");
    let active = if text(&meta, "activeRoom") == "room" {
        text(&meta, "activeRoomId")
    } else if text(&meta, "activeRoom") == "group" || active == bots::GROUP_ROOM_ID {
        bots::GROUP_ROOM_ID.to_string()
    } else {
        active
    };
    Reply::ok(json!({
        "agents": agent_views(ctx.store),
        "rooms": room_views(ctx.store),
        "mainAgentId": bots::MAIN_BOT_ID,
        "activeAgentId": active,
        "activeRoomId": text(&meta, "activeRoomId"),
    }))
}

fn get_agent(ctx: &Ctx, id: &str) -> Reply {
    match bots::get_bot(ctx.store, id) {
        Some(bot) => Reply::ok(agent_view(&bot)),
        None => Reply::error(404, "Bot not found."),
    }
}

fn agent_context(ctx: &Ctx, id: &str) -> Reply {
    match bots::context_snapshot(ctx.store, id) {
        Some(snapshot) => Reply::ok(snapshot),
        None => Reply::error(404, "Bot not found."),
    }
}

pub(crate) fn agent_views(store: &Store) -> Vec<Value> {
    bots::list_all_bots(store).iter().map(agent_view).collect()
}

fn agent_view(bot: &Value) -> Value {
    let thread = text(bot, "threadId");
    let memory_mode = {
        let saved = text(bot, "memoryMode");
        if saved.is_empty() {
            if text(bot, "role") == "main" {
                "shared".to_string()
            } else {
                "own".to_string()
            }
        } else {
            saved
        }
    };
    let image_id = text(bot, "imageId");
    let image_url = if image_id.is_empty() {
        Value::Null
    } else {
        json!(format!("/api/artifacts/{image_id}"))
    };
    let mut view = bot.clone();
    if let Some(object) = view.as_object_mut() {
        object.insert("memoryMode".to_string(), json!(memory_mode));
        object.insert(
            "chatId".to_string(),
            if thread.is_empty() {
                Value::Null
            } else {
                json!(thread)
            },
        );
        object.insert("emoji".to_string(), json!(""));
        object.insert("color".to_string(), json!(fallback_color(bot)));
        object.insert(
            "imageId".to_string(),
            if image_id.is_empty() {
                Value::Null
            } else {
                json!(image_id)
            },
        );
        object.insert("imageUrl".to_string(), image_url);
        object.insert(
            "apps".to_string(),
            bot.get("apps").cloned().unwrap_or_else(|| json!([])),
        );
        object.insert(
            "skills".to_string(),
            bot.get("skills").cloned().unwrap_or_else(|| json!([])),
        );
        object.insert(
            "revision".to_string(),
            bot.get("revision").cloned().unwrap_or(json!(1)),
        );
        object.insert(
            "lastActiveAt".to_string(),
            bot.get("updatedAt").cloned().unwrap_or(Value::Null),
        );
    }
    view
}

fn fallback_color(bot: &Value) -> String {
    let saved = text(bot, "color");
    if AGENT_COLORS.contains(&saved.as_str()) {
        return saved;
    }
    let seed = hash_seed(&text(bot, "id"));
    AGENT_COLORS[seed % AGENT_COLORS.len()].to_string()
}

fn hash_seed(value: &str) -> usize {
    value
        .bytes()
        .fold(0_usize, |total, byte| total.wrapping_add(byte as usize))
}

pub(crate) fn room_views(store: &Store) -> Vec<Value> {
    let mut rooms: Vec<Value> = store
        .all("rooms")
        .iter()
        .map(|room| room_view(store, room))
        .collect();
    rooms.sort_by_key(|room| text(room, "name").to_lowercase());
    rooms
}

fn room_view(store: &Store, room: &Value) -> Value {
    let member_ids = room_member_ids(room);
    let members: Vec<Value> = member_ids
        .iter()
        .filter_map(|id| bots::get_bot(store, id))
        .map(|bot| json!({ "id": text(&bot, "id"), "name": text(&bot, "name") }))
        .collect();
    json!({
        "id": text(room, "id"),
        "name": text(room, "name"),
        "threadId": text(room, "threadId"),
        "revision": room.get("revision").cloned().unwrap_or(json!(1)),
        "members": members,
        "costUsd": Value::Null,
    })
}

pub(crate) fn room_member_ids(room: &Value) -> Vec<String> {
    room.get("members")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn validate_name(store: &Store, name: &str, self_id: Option<&str>) -> Result<(), String> {
    if name.is_empty() {
        return Err("Give this bot a name.".to_string());
    }
    if name.chars().count() > AGENT_NAME_LIMIT {
        return Err(format!(
            "A bot name is at most {AGENT_NAME_LIMIT} characters."
        ));
    }
    if name.chars().any(char::is_control) || name.contains('\n') || name.contains('\r') {
        return Err("Use one readable line for the bot name.".to_string());
    }
    let lower = name.to_lowercase();
    let taken = bots::list_all_bots(store).iter().any(|bot| {
        text(bot, "id") != self_id.unwrap_or("") && text(bot, "name").to_lowercase() == lower
    });
    if taken {
        return Err("Another bot already has this name.".to_string());
    }
    Ok(())
}

fn validate_text_field(
    value: &str,
    label: &str,
    limit: usize,
    one_line: bool,
) -> Result<(), String> {
    if value.chars().count() > limit {
        return Err(format!("{label} is at most {limit} characters."));
    }
    if one_line && (value.contains('\n') || value.contains('\r')) {
        return Err(format!("Use one line for {label}."));
    }
    Ok(())
}

fn valid_memory_mode(body: &Value) -> String {
    let value = text(body, "memoryMode").trim().to_string();
    if matches!(value.as_str(), "shared" | "own" | "own_and_shared") {
        value
    } else {
        "shared".to_string()
    }
}

fn string_list(body: &Value, key: &str) -> Vec<Value> {
    let mut seen = HashSet::new();
    body.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty() && item.chars().count() <= 200)
                .filter(|item| seen.insert(item.to_string()))
                .take(AGENT_ALLOWLIST_LIMIT)
                .map(|item| json!(item))
                .collect()
        })
        .unwrap_or_default()
}

fn model_selection(value: Option<&Value>) -> Value {
    let Some(value) = value else {
        return Value::Null;
    };
    let connection = value
        .get("connectionId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let model = value.get("modelId").and_then(Value::as_str).unwrap_or("");
    if connection.is_empty() || model.is_empty() {
        return Value::Null;
    }
    let effort = value
        .get("effort")
        .and_then(Value::as_str)
        .filter(|level| {
            matches!(
                *level,
                "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            )
        })
        .unwrap_or("high");
    json!({ "connectionId": connection, "modelId": model, "effort": effort })
}

fn validate_agent_body(store: &Store, body: &Value) -> Result<(), String> {
    validate_text_field(
        &text(body, "description"),
        "The description",
        AGENT_DESCRIPTION_LIMIT,
        true,
    )?;
    validate_text_field(
        &text(body, "instructions"),
        "The instructions",
        AGENT_INSTRUCTIONS_LIMIT,
        false,
    )?;
    let mode = text(body, "memoryMode");
    if !mode.is_empty() && !matches!(mode.as_str(), "shared" | "own" | "own_and_shared") {
        return Err("Choose a memory setting of shared, own, or own and shared.".to_string());
    }
    let emoji = text(body, "emoji");
    if !emoji.is_empty() && emoji.chars().count() > 16 {
        return Err("Choose a shorter bot picture.".to_string());
    }
    let color = text(body, "color");
    if !color.is_empty() && !AGENT_COLORS.contains(&color.as_str()) {
        return Err("Choose a bot picture color.".to_string());
    }
    let image_id = text(body, "imageId");
    if !image_id.trim().is_empty() {
        let Some(artifact) = store.get("artifacts", image_id.trim()) else {
            return Err("The bot picture was not uploaded.".to_string());
        };
        let mime = text(&artifact, "mimeType");
        let supported = matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        );
        if !supported {
            return Err("Use a PNG, JPEG, WebP, or GIF picture.".to_string());
        }
        if artifact.get("size").and_then(Value::as_u64).unwrap_or(0) > AGENT_PICTURE_BYTES {
            return Err("The bot picture is larger than 2 MB.".to_string());
        }
    }
    Ok(())
}

fn create(ctx: &Ctx) -> Reply {
    let name = text(&ctx.body, "name").trim().to_string();
    if let Err(error) = validate_name(ctx.store, &name, None) {
        return Reply::error(400, error);
    }
    if let Err(error) = validate_agent_body(ctx.store, &ctx.body) {
        return Reply::error(400, error);
    }
    let id = uuid();
    let now = iso_now();
    let thread = uuid();
    let description = text(&ctx.body, "description").trim().to_string();
    let instructions = text(&ctx.body, "instructions").trim().to_string();
    let memory_mode = valid_memory_mode(&ctx.body);
    let apps = string_list(&ctx.body, "apps");
    let skills = string_list(&ctx.body, "skills");
    let emoji = "";
    let color = text(&ctx.body, "color").trim().to_string();
    let color = if AGENT_COLORS.contains(&color.as_str()) {
        color
    } else {
        "rose".to_string()
    };
    let image_id = text(&ctx.body, "imageId").trim().to_string();
    let handle = bots::unique_handle(ctx.store, "", &name, None);
    let bot = json!({
        "id": id,
        "name": name,
        "handle": handle,
        "role": "secondary",
        "description": description,
        "instructions": instructions,
        "memoryMode": memory_mode,
        "apps": apps,
        "skills": skills,
        "emoji": emoji,
        "color": color,
        "imageId": if image_id.is_empty() { Value::Null } else { json!(image_id) },
        "avatarColor": "#e11d48",
        "model": model_selection(ctx.body.get("model")),
        "backups": [],
        "memorySettings": { "saving": true, "sensitive": false },
        "threadId": thread,
        "revision": 1,
        "createdAt": now,
        "updatedAt": now,
    });
    if let Err(error) = ctx.store.put("bots", &id, &bot) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(agent_view(&bot))
}

fn update_agent(ctx: &Ctx, id: &str) -> Reply {
    let Some(mut bot) = bots::get_bot(ctx.store, id) else {
        return Reply::error(404, "Bot not found.");
    };
    let current_revision = bot.get("revision").and_then(Value::as_i64).unwrap_or(1);
    if let Some(revision) = ctx.body.get("revision").and_then(Value::as_i64)
        && revision != current_revision
    {
        return Reply::error(409, "This bot changed elsewhere. Reload it and try again.");
    }
    if let Err(error) = validate_agent_body(ctx.store, &ctx.body) {
        return Reply::error(400, error);
    }
    if let Some(name) = ctx.body.get("name").and_then(Value::as_str) {
        let name = name.trim();
        if let Err(error) = validate_name(ctx.store, name, Some(id)) {
            return Reply::error(400, error);
        }
        bot["name"] = json!(name);
    }
    for key in ["description", "instructions"] {
        if let Some(value) = ctx.body.get(key).and_then(Value::as_str) {
            bot[key] = json!(value.trim());
        }
    }
    if let Some(mode) = ctx.body.get("memoryMode").and_then(Value::as_str)
        && matches!(mode, "shared" | "own" | "own_and_shared")
    {
        bot["memoryMode"] = json!(mode);
    }
    if ctx.body.get("apps").is_some() {
        bot["apps"] = json!(string_list(&ctx.body, "apps"));
    }
    if ctx.body.get("skills").is_some() {
        bot["skills"] = json!(string_list(&ctx.body, "skills"));
    }
    if let Some(color) = ctx.body.get("color").and_then(Value::as_str)
        && AGENT_COLORS.contains(&color)
    {
        bot["color"] = json!(color);
    }
    if ctx.body.get("imageId").is_some() {
        let image = text(&ctx.body, "imageId");
        bot["imageId"] = if image.trim().is_empty() {
            Value::Null
        } else {
            json!(image.trim())
        };
    }
    if ctx.body.get("model").is_some() {
        bot["model"] = model_selection(ctx.body.get("model"));
    }
    bot["revision"] = json!(current_revision + 1);
    bot["updatedAt"] = json!(iso_now());
    if let Err(error) = ctx.store.put("bots", id, &bot) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(agent_view(&bot))
}

fn choices(ctx: &Ctx) -> Reply {
    let mut apps: Map<String, Value> = Map::new();
    for app in ctx.store.all("apps") {
        let slug = {
            let value = text(&app, "slug");
            if value.is_empty() {
                text(&app, "service")
            } else {
                value
            }
        };
        if slug.is_empty() {
            continue;
        }
        let entry = apps
            .entry(slug.clone())
            .or_insert_with(|| json!({ "slug": slug, "name": text(&app, "name"), "accounts": [] }));
        if let Some(accounts) = entry.get_mut("accounts").and_then(Value::as_array_mut)
            && let Some(connection_id) = app.get("connectionId").and_then(Value::as_str)
            && !connection_id.is_empty()
        {
            let label = {
                let name = text(&app, "accountName");
                if name.is_empty() {
                    text(&app, "accountEmail")
                } else {
                    name
                }
            };
            accounts.push(json!({
                "id": connection_id,
                "label": if label.is_empty() { text(&app, "name") } else { label }
            }));
        }
    }
    let skills: Vec<Value> = AGENT_SKILLS
        .iter()
        .map(|(name, description)| json!({ "name": name, "description": description, "learned": false }))
        .collect();
    Reply::ok(json!({ "apps": apps.values().collect::<Vec<_>>(), "skills": skills }))
}

fn schedules(ctx: &Ctx) -> Reply {
    let links: Vec<Value> = ctx
        .store
        .all("schedules")
        .iter()
        .filter_map(|schedule| {
            let agent = schedule.get("agentId").and_then(Value::as_str)?;
            if agent.is_empty() {
                return None;
            }
            Some(json!({
                "scheduleId": text(schedule, "id"),
                "agentId": agent,
                "useAgentModel": schedule
                    .get("useAgentModel")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                "title": text(schedule, "title")
            }))
        })
        .collect();
    let agents: Vec<Value> = bots::list_all_bots(ctx.store)
        .iter()
        .filter(|bot| text(bot, "role") != "main")
        .map(|bot| json!({ "id": text(bot, "id"), "name": text(bot, "name") }))
        .collect();
    Reply::ok(json!({ "agents": agents, "links": links }))
}

fn update_schedules(ctx: &Ctx) -> Reply {
    let Some(links) = ctx.body.get("links").and_then(Value::as_array) else {
        return Reply::error(400, "links must be a list.");
    };
    let mut clean: Map<String, Value> = Map::new();
    for link in links {
        let Some(schedule_id) = link.get("scheduleId").and_then(Value::as_str) else {
            continue;
        };
        let Some(agent_id) = link.get("agentId").and_then(Value::as_str) else {
            continue;
        };
        if ctx.store.get("schedules", schedule_id).is_none()
            || bots::get_bot(ctx.store, agent_id).is_none()
        {
            continue;
        }
        clean.insert(
            schedule_id.to_string(),
            json!({
                "agentId": agent_id,
                "useAgentModel": link
                    .get("useAgentModel")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            }),
        );
    }
    for mut schedule in ctx.store.all("schedules") {
        if let Some(id) = schedule
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            if let Some(link) = clean.get(&id) {
                schedule["agentId"] = link["agentId"].clone();
                schedule["useAgentModel"] = link["useAgentModel"].clone();
            } else {
                schedule["agentId"] = Value::Null;
                schedule["useAgentModel"] = json!(false);
            }
            let _ = ctx.store.put("schedules", &id, &schedule);
        }
    }
    ctx.refresh();
    schedules(ctx)
}

fn update_schedule_link(ctx: &Ctx, schedule_id: &str) -> Reply {
    let Some(mut schedule) = ctx.store.get("schedules", schedule_id) else {
        return Reply::error(404, "Schedule not found.");
    };
    let agent = text(&ctx.body, "agentId");
    if !agent.is_empty() && bots::get_bot(ctx.store, &agent).is_none() {
        return Reply::error(404, "Bot not found.");
    }
    schedule["agentId"] = if agent.is_empty() {
        Value::Null
    } else {
        json!(agent)
    };
    schedule["useAgentModel"] = json!(
        ctx.body
            .get("useAgentModel")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    );
    if let Err(error) = ctx.store.put("schedules", schedule_id, &schedule) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    schedules(ctx)
}

fn select_agent(ctx: &Ctx, id: &str) -> Reply {
    bots::select_bot(ctx, id)
}

fn new_agent_chat(ctx: &Ctx, id: &str) -> Reply {
    bots::new_bot_chat(ctx, id)
}

fn delete_agent(ctx: &Ctx, id: &str) -> Reply {
    if id == bots::MAIN_BOT_ID {
        return Reply::error(400, "The Main Bot cannot be deleted.");
    }
    let Some(bot) = bots::get_bot(ctx.store, id) else {
        return Reply::error(404, "Bot not found.");
    };
    let _ = ctx.store.delete("bots", id);
    for memory in ctx.store.all("memories") {
        if text(&memory, "botId") == id {
            let _ = ctx.store.delete("memories", &text(&memory, "id"));
        }
    }
    for mut room in ctx.store.all("rooms") {
        if let Some(members) = room.get_mut("members").and_then(Value::as_array_mut) {
            members.retain(|member| member.as_str() != Some(id));
            let revision = room.get("revision").and_then(Value::as_i64).unwrap_or(1);
            room["revision"] = json!(revision + 1);
            let _ = ctx.store.put("rooms", &text(&room, "id"), &room);
        }
    }
    let mut meta = bots::meta(ctx.store);
    if text(&meta, "activeBotId") == id {
        meta["activeBotId"] = json!(bots::MAIN_BOT_ID);
        meta["activeRoom"] = json!("1on1");
        ctx.store.set_setting("bots_meta", &meta);
        let thread = text(&bot, "threadId");
        ctx.store
            .set_setting("thread", &json!({ "id": thread, "createdAt": iso_now() }));
    }
    ctx.refresh();
    Reply::ok(json!({ "ok": true, "id": id }))
}

fn room_action(ctx: &Ctx, rest: &str) -> Option<Reply> {
    let mut parts = rest.split('/').filter(|part| !part.is_empty());
    let id = parts.next()?;
    let action = parts.next();
    match (ctx.method, action) {
        ("GET", None) => Some(get_room(ctx, id)),
        ("PATCH", None) | ("PUT", None) => Some(update_room(ctx, id)),
        ("DELETE", None) => Some(delete_room(ctx, id)),
        ("POST", Some("select")) => Some(select_room(ctx, id)),
        ("POST", Some("chat")) if parts.next() == Some("new") => Some(new_room_chat(ctx, id)),
        _ => None,
    }
}

fn rooms_list(ctx: &Ctx) -> Reply {
    Reply::ok(json!({ "rooms": room_views(ctx.store) }))
}

fn get_room(ctx: &Ctx, id: &str) -> Reply {
    match ctx.store.get("rooms", id) {
        Some(room) => Reply::ok(room_view(ctx.store, &room)),
        None => Reply::error(404, "Room not found."),
    }
}

fn create_room(ctx: &Ctx) -> Reply {
    let name = text(&ctx.body, "name").trim().to_string();
    if name.is_empty() {
        return Reply::error(400, "Name the room.");
    }
    if name.chars().count() > ROOM_NAME_LIMIT {
        return Reply::error(
            400,
            format!("A room name is at most {ROOM_NAME_LIMIT} characters."),
        );
    }
    let members_value = ctx.body.get("agents").and_then(Value::as_array);
    let Some(members_value) = members_value else {
        return Reply::error(400, "Choose at least one bot.");
    };
    let mut members: Vec<String> = Vec::new();
    for member in members_value {
        let Some(id) = member.as_str() else {
            continue;
        };
        if bots::get_bot(ctx.store, id).is_some() && !members.contains(&id.to_string()) {
            members.push(id.to_string());
        }
    }
    if members.is_empty() {
        return Reply::error(400, "Choose at least one bot.");
    }
    if members.len() > ROOM_MEMBER_LIMIT {
        return Reply::error(
            400,
            format!("A room holds at most {ROOM_MEMBER_LIMIT} bots."),
        );
    }
    let id = uuid();
    let now = iso_now();
    let room = json!({
        "id": id,
        "name": name,
        "threadId": uuid(),
        "members": members,
        "revision": 1,
        "createdAt": now,
        "updatedAt": now,
    });
    if let Err(error) = ctx.store.put("rooms", &id, &room) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(room_view(ctx.store, &room))
}

fn update_room(ctx: &Ctx, id: &str) -> Reply {
    let Some(mut room) = ctx.store.get("rooms", id) else {
        return Reply::error(404, "Room not found.");
    };
    let revision = room.get("revision").and_then(Value::as_i64).unwrap_or(1);
    if let Some(given) = ctx.body.get("revision").and_then(Value::as_i64)
        && given != revision
    {
        return Reply::error(409, "This room changed elsewhere. Reload it and try again.");
    }
    let mut members = room_member_ids(&room);
    if let Some(add) = ctx.body.get("add").and_then(Value::as_array) {
        for item in add {
            if let Some(agent) = item.as_str()
                && bots::get_bot(ctx.store, agent).is_some()
                && !members.iter().any(|member| member == agent)
            {
                members.push(agent.to_string());
            }
        }
    }
    if let Some(remove) = ctx.body.get("remove").and_then(Value::as_array) {
        let removed: HashSet<String> = remove
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        members.retain(|member| !removed.contains(member));
    }
    if members.is_empty() {
        return Reply::error(400, "A room needs at least one bot.");
    }
    if members.len() > ROOM_MEMBER_LIMIT {
        return Reply::error(
            400,
            format!("A room holds at most {ROOM_MEMBER_LIMIT} bots."),
        );
    }
    if let Some(name) = ctx.body.get("name").and_then(Value::as_str) {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > ROOM_NAME_LIMIT {
            return Reply::error(400, "Name the room in one line.");
        }
        room["name"] = json!(name);
    }
    room["members"] = json!(members);
    room["revision"] = json!(revision + 1);
    room["updatedAt"] = json!(iso_now());
    if let Err(error) = ctx.store.put("rooms", id, &room) {
        return Reply::error(500, error);
    }
    ctx.refresh();
    Reply::ok(room_view(ctx.store, &room))
}

fn delete_room(ctx: &Ctx, id: &str) -> Reply {
    if ctx.store.get("rooms", id).is_none() {
        return Reply::error(404, "Room not found.");
    }
    let _ = ctx.store.delete("rooms", id);
    let mut meta = bots::meta(ctx.store);
    if text(&meta, "activeRoomId") == id {
        meta["activeRoomId"] = json!("");
        meta["activeRoom"] = json!("1on1");
        meta["activeBotId"] = json!(bots::MAIN_BOT_ID);
    }
    ctx.store.set_setting("bots_meta", &meta);
    ctx.refresh();
    Reply::ok(json!({ "ok": true, "id": id }))
}

fn select_room(ctx: &Ctx, id: &str) -> Reply {
    let Some(room) = ctx.store.get("rooms", id) else {
        return Reply::error(404, "Room not found.");
    };
    let thread = text(&room, "threadId");
    let mut meta = bots::meta(ctx.store);
    meta["activeRoom"] = json!("room");
    meta["activeRoomId"] = json!(id);
    meta["activeBotId"] = json!(bots::GROUP_ROOM_ID);
    ctx.store.set_setting("bots_meta", &meta);
    if !thread.is_empty() {
        ctx.store
            .set_setting("thread", &json!({ "id": thread, "createdAt": iso_now() }));
    }
    ctx.refresh();
    Reply::ok(room_view(ctx.store, &room))
}

fn new_room_chat(ctx: &Ctx, id: &str) -> Reply {
    let Some(mut room) = ctx.store.get("rooms", id) else {
        return Reply::error(404, "Room not found.");
    };
    let thread = uuid();
    room["threadId"] = json!(thread);
    room["revision"] = json!(room.get("revision").and_then(Value::as_i64).unwrap_or(1) + 1);
    room["updatedAt"] = json!(iso_now());
    if let Err(error) = ctx.store.put("rooms", id, &room) {
        return Reply::error(500, error);
    }
    let mut meta = bots::meta(ctx.store);
    meta["activeRoom"] = json!("room");
    meta["activeRoomId"] = json!(id);
    meta["activeBotId"] = json!(bots::GROUP_ROOM_ID);
    ctx.store.set_setting("bots_meta", &meta);
    ctx.store
        .set_setting("thread", &json!({ "id": thread, "createdAt": iso_now() }));
    ctx.refresh();
    Reply::ok(json!({ "threadId": thread, "room": room_view(ctx.store, &room) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Ctx, dispatch, seed as seed_all};
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn call(
        method: &str,
        path: &str,
        body: Value,
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
    ) -> Reply {
        dispatch(&Ctx {
            method,
            path,
            query: &HashMap::new(),
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner: "owner-test",
        })
    }

    #[test]
    fn bot_identity_ignores_emoji_on_create_and_update() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let created = call(
            "POST",
            "/api/agents",
            json!({ "name": "Analyst", "emoji": "\u{1f916}" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(created.status, 200);
        assert_eq!(created.body["emoji"], json!(""));
        let id = created.body["id"].as_str().unwrap().to_string();
        let revision = created.body["revision"].clone();

        let updated = call(
            "PATCH",
            &format!("/api/agents/{id}"),
            json!({ "emoji": "\u{2728}", "revision": revision }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(updated.status, 200);
        assert_eq!(updated.body["emoji"], json!(""));
    }

    #[test]
    fn agents_and_rooms_lifecycle_is_owner_scoped() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());

        let created = call(
            "POST",
            "/api/agents",
            json!({ "name": "Researcher", "description": "Finds sources", "memoryMode": "own" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(created.status, 200);
        let id = created.body["id"].as_str().unwrap().to_string();
        assert_eq!(created.body["memoryMode"], json!("own"));
        assert_eq!(created.body["emoji"], json!(""));
        assert!(created.body["chatId"].as_str().is_some());

        let list = call("GET", "/api/agents", Value::Null, &store, &live, &runtime);
        assert_eq!(list.status, 200);
        assert_eq!(list.body["agents"].as_array().unwrap().len(), 2);
        assert_eq!(list.body["agents"][0]["id"], json!("main"));

        let room = call(
            "POST",
            "/api/rooms",
            json!({ "name": "Research room", "agents": [id.clone(), "main".to_string()] }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(room.status, 200);
        let room_id = room.body["id"].as_str().unwrap().to_string();
        assert_eq!(room.body["members"].as_array().unwrap().len(), 2);

        let selected = call(
            "POST",
            &format!("/api/rooms/{room_id}/select"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(selected.status, 200);
        let state = call("GET", "/api/state", Value::Null, &store, &live, &runtime);
        assert_eq!(state.status, 200);
        assert_eq!(state.body["roomId"], json!(room_id));

        let thread_id = state.body["threadId"].as_str().unwrap().to_string();
        let sent = call(
            "POST",
            "/api/messages",
            json!({ "text": "Hello room" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(sent.status, 200);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while std::time::Instant::now() < deadline {
            let replies = store
                .all("messages")
                .iter()
                .filter(|message| {
                    message.get("threadId").and_then(Value::as_str) == Some(thread_id.as_str())
                        && message.get("role").and_then(Value::as_str) == Some("assistant")
                        && message.get("botId").and_then(Value::as_str).is_some()
                })
                .count();
            if replies >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let replies = store
            .all("messages")
            .iter()
            .filter(|message| {
                message.get("threadId").and_then(Value::as_str) == Some(thread_id.as_str())
                    && message.get("role").and_then(Value::as_str) == Some("assistant")
                    && message.get("botId").and_then(Value::as_str).is_some()
            })
            .count();
        assert_eq!(replies, 2);

        let schedule = call(
            "POST",
            "/api/schedules",
            json!({ "title": "Morning scan", "prompt": "Scan the sources", "kind": "recurring", "cron": "0 8 * * *" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(schedule.status, 200);
        let schedule_id = schedule.body["id"].as_str().unwrap().to_string();
        let linked = call(
            "PUT",
            &format!("/api/agents/schedules/{schedule_id}"),
            json!({ "agentId": id, "useAgentModel": true }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(linked.status, 200);
        assert_eq!(linked.body["links"].as_array().unwrap().len(), 1);
        assert_eq!(linked.body["links"][0]["useAgentModel"], json!(true));

        let conflict = call(
            "PATCH",
            &format!("/api/agents/{id}"),
            json!({ "name": "Changed", "revision": 2 }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(conflict.status, 409);

        let deleted = call(
            "DELETE",
            &format!("/api/agents/{id}"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(deleted.status, 200);
        let after = call("GET", "/api/agents", Value::Null, &store, &live, &runtime);
        assert_eq!(after.body["agents"].as_array().unwrap().len(), 1);
        let room_after = call(
            "GET",
            &format!("/api/rooms/{room_id}"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(room_after.body["members"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn switching_between_main_new_bot_and_room_updates_active_thread_and_isolates_memory() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        crate::api::seed(&store);

        let created = call(
            "POST",
            "/api/agents",
            json!({ "name": "Ops Bot", "memoryMode": "own" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(created.status, 200);
        let bot_id = created.body["id"].as_str().unwrap().to_string();
        let bot_chat_id = created.body["chatId"].as_str().unwrap().to_string();

        let created_b = call(
            "POST",
            "/api/agents",
            json!({ "name": "QA Bot", "memoryMode": "own" }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(created_b.status, 200);
        let bot_b_id = created_b.body["id"].as_str().unwrap().to_string();

        let room = call(
            "POST",
            "/api/rooms",
            json!({ "name": "Ops Room", "agents": [bot_id.clone(), bot_b_id] }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(room.status, 200);
        let room_id = room.body["id"].as_str().unwrap().to_string();

        let sel_room = call(
            "POST",
            &format!("/api/rooms/{room_id}/select"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(sel_room.status, 200);
        let s1 = call("GET", "/api/state", Value::Null, &store, &live, &runtime);
        assert_eq!(s1.body["roomId"], json!(room_id));

        let sel_main = call(
            "POST",
            "/api/agents/main/select",
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(sel_main.status, 200);
        let s2 = call("GET", "/api/state", Value::Null, &store, &live, &runtime);
        assert!(s2.body["roomId"].is_null());
        assert_eq!(s2.body["botId"], json!("main"));

        let sel_bot_by_id = call(
            "POST",
            &format!("/api/agents/{bot_id}/select"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(sel_bot_by_id.status, 200);
        let s3 = call("GET", "/api/state", Value::Null, &store, &live, &runtime);
        assert!(s3.body["roomId"].is_null());
        assert_eq!(s3.body["botId"], json!(bot_id));
        assert_eq!(s3.body["threadId"], json!(bot_chat_id));

        let sel_bot_by_chat_id = call(
            "POST",
            &format!("/api/agents/{bot_chat_id}/select"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(sel_bot_by_chat_id.status, 200);
        let s4 = call("GET", "/api/state", Value::Null, &store, &live, &runtime);
        assert_eq!(s4.body["botId"], json!(bot_id));
    }
}
