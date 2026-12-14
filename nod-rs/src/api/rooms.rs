use super::{Ctx, Reply, bots, text};
use crate::db::Store;
use crate::util::{iso_now, uuid};
use serde_json::{Value, json};
use std::collections::HashSet;

const ROOM_MEMBER_LIMIT: usize = 8;
const ROOM_NAME_LIMIT: usize = 160;

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.path == "/api/rooms" {
        return match ctx.method {
            "GET" => Some(rooms_list(ctx)),
            "POST" => Some(create_room(ctx)),
            _ => None,
        };
    }
    let rest = ctx.path.strip_prefix("/api/rooms/")?;
    room_action(ctx, rest)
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

pub(crate) fn room_view(store: &Store, room: &Value) -> Value {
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

fn room_member_ids(room: &Value) -> Vec<String> {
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
    let members_value = ctx.body.get("bots").and_then(Value::as_array);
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
            if let Some(candidate) = item.as_str()
                && bots::get_bot(ctx.store, candidate).is_some()
                && !members.iter().any(|member| member == candidate)
            {
                members.push(candidate.to_string());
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
            owner: crate::api::OWNER,
        })
    }

    fn model_store() -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        store
    }

    #[test]
    fn rooms_hold_bots_select_their_thread_and_drop_archived_members() {
        let store = model_store();
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let mut ids = Vec::new();
        for name in ["Ops", "QA"] {
            let created = call(
                "POST",
                "/api/bots",
                json!({ "name": name, "memoryMode": "own" }),
                &store,
                &live,
                &runtime,
            );
            assert_eq!(created.status, 200, "{:?}", created.body);
            ids.push(created.body["id"].as_str().unwrap().to_string());
        }

        let none = call(
            "POST",
            "/api/rooms",
            json!({ "name": "Empty", "bots": [] }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(none.status, 400);

        let room = call(
            "POST",
            "/api/rooms",
            json!({ "name": "Ops Room", "bots": ids }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(room.status, 200, "{:?}", room.body);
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
        assert_eq!(state.body["roomId"], json!(room_id));
        assert!(state.body.get("agents").is_none());
        assert_eq!(state.body["rooms"].as_array().unwrap().len(), 1);

        let back = call(
            "POST",
            "/api/bots/main/select",
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(back.status, 200);
        let state = call("GET", "/api/state", Value::Null, &store, &live, &runtime);
        assert!(state.body["roomId"].is_null());
        assert_eq!(state.body["botId"], json!("main"));

        let conflict = call(
            "PATCH",
            &format!("/api/rooms/{room_id}"),
            json!({ "name": "Renamed", "revision": 99 }),
            &store,
            &live,
            &runtime,
        );
        assert_eq!(conflict.status, 409);

        let deleted = call(
            "DELETE",
            &format!("/api/bots/{}", ids[0]),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(deleted.status, 200);
        let after = call(
            "GET",
            &format!("/api/rooms/{room_id}"),
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert_eq!(after.body["members"].as_array().unwrap().len(), 1);

        assert_eq!(
            call("GET", "/api/agents", Value::Null, &store, &live, &runtime).status,
            404
        );
    }
}
