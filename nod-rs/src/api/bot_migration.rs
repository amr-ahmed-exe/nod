use super::{avatar, bots, text};
use crate::db::Store;
use crate::util::iso_now;
use serde_json::{Value, json};
use std::collections::HashSet;

pub const SCHEMA: i64 = 3;
const SCHEMA_KEY: &str = "bots_schema";
const BACKUP_KEY: &str = "bots_backup_v1";
const LINKS_BACKUP_KEY: &str = "bots_backup_v3";
const JOB_LIMIT: usize = 80;

fn collapse(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fallback_accent(id: &str) -> &'static str {
    let seed = id
        .bytes()
        .fold(0_usize, |total, byte| total.wrapping_add(byte as usize));
    bots::ACCENTS[seed % bots::ACCENTS.len()]
}

fn unique_name(taken: &mut HashSet<String>, name: &str) -> (String, bool) {
    let base = collapse(name);
    let mut candidate = base.clone();
    let mut changed = base != name;
    let mut suffix = 2;
    while taken.contains(&candidate.to_lowercase()) || candidate.eq_ignore_ascii_case("nod") {
        candidate = format!("{base} {suffix}");
        suffix += 1;
        changed = true;
    }
    taken.insert(candidate.to_lowercase());
    (candidate, changed)
}

fn secondary(store: &Store, bot: &mut Value, used_avatars: &mut Vec<String>) {
    if bot.get("job").is_none() {
        let description = text(bot, "description").trim().to_string();
        if description.chars().count() > JOB_LIMIT {
            let job: String = description.chars().take(JOB_LIMIT).collect();
            let instructions = text(bot, "instructions");
            if !instructions.contains(&description) {
                bot["instructions"] = json!(if instructions.is_empty() {
                    description.clone()
                } else {
                    format!("{description}\n\n{instructions}")
                });
            }
            bot["job"] = json!(job.trim_end());
        } else {
            bot["job"] = json!(description);
        }
    }
    let current = text(bot, "avatar");
    if current.is_empty() || avatar::validate(store, &current).is_err() {
        let image = text(bot, "imageId");
        let emoji = text(bot, "emoji");
        let chosen = if !image.is_empty() && store.exists("artifacts", &image) {
            format!("/api/artifacts/{image}")
        } else if avatar::is_emoji(&emoji) {
            emoji
        } else {
            avatar::pick_clay_avatar(used_avatars)
        };
        bot["avatar"] = json!(chosen);
    }
    used_avatars.push(text(bot, "avatar"));
    if !bots::ACCENTS.contains(&text(bot, "accent").as_str()) {
        let color = text(bot, "color");
        let accent = if bots::ACCENTS.contains(&color.as_str()) {
            color
        } else {
            fallback_accent(&text(bot, "id")).to_string()
        };
        bot["accent"] = json!(accent);
    }
    if text(bot, "memoryMode").is_empty() {
        let mode = bots::memory_mode(bot);
        bot["memoryMode"] = json!(mode);
    }
    for key in ["apps", "skills"] {
        if !bot.get(key).is_some_and(Value::is_array) {
            bot[key] = json!([]);
        }
    }
    if bot.get("revision").and_then(Value::as_i64).is_none() {
        bot["revision"] = json!(1);
    }
    for key in ["archivedAt", "retiredAt"] {
        if bot.get(key).is_none() {
            bot[key] = Value::Null;
        }
    }
}

pub fn run(store: &Store) {
    let version = store
        .setting(SCHEMA_KEY)
        .and_then(|value| value.as_i64())
        .unwrap_or(1);
    if version >= SCHEMA {
        return;
    }
    if store.setting(BACKUP_KEY).is_none() {
        store.set_setting(
            BACKUP_KEY,
            &json!({
                "at": iso_now(),
                "bots": store.all("bots"),
                "agents": store.all("agents"),
                "rooms": store.all("rooms"),
            }),
        );
    }
    let mut failures: Vec<String> = Vec::new();
    for (id, agent) in store.pairs("agents") {
        if !store.exists("bots", &id)
            && let Err(error) = store.put("bots", &id, &agent)
        {
            failures.push(format!("agent {id}: {error}"));
        }
    }
    if store.setting(LINKS_BACKUP_KEY).is_none() {
        store.set_setting(
            LINKS_BACKUP_KEY,
            &json!({
                "at": iso_now(),
                "agents": store.all("agents"),
                "schedules": store
                    .all("schedules")
                    .into_iter()
                    .filter(|schedule| schedule.get("agentId").is_some() || schedule.get("useAgentModel").is_some())
                    .collect::<Vec<_>>(),
            }),
        );
    }
    let mut rows = store.pairs("bots");
    rows.sort_by(|(_, a), (_, b)| {
        text(a, "createdAt")
            .cmp(&text(b, "createdAt"))
            .then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
    let mut taken: HashSet<String> = HashSet::new();
    let mut used_avatars: Vec<String> = Vec::new();
    let mut uid = rows
        .iter()
        .filter_map(|(_, bot)| bot.get("uid").and_then(Value::as_u64))
        .max()
        .map_or(bots::FIRST_UID - 1, |highest| {
            highest.max(bots::FIRST_UID - 1)
        });
    let mut renamed = 0_usize;
    for (id, original) in rows {
        let mut bot = original.clone();
        if text(&bot, "role") == "main" {
            bot["hidden"] = json!(true);
        } else {
            let (name, changed) = unique_name(&mut taken, &text(&bot, "name"));
            if changed {
                bot["name"] = json!(name);
                renamed += 1;
            }
            secondary(store, &mut bot, &mut used_avatars);
            if bot.get("uid").and_then(Value::as_u64).is_none() {
                uid += 1;
                bot["uid"] = json!(uid);
            }
        }
        if bot != original
            && let Err(error) = store.put("bots", &id, &bot)
        {
            failures.push(format!("bot {id}: {error}"));
        }
    }
    let existing: HashSet<String> = store
        .all("bots")
        .iter()
        .filter(|bot| !bots::is_archived(bot))
        .map(|bot| text(bot, "id"))
        .collect();
    let mut dropped = 0_usize;
    for mut room in store.all("rooms") {
        if let Some(members) = room.get_mut("members").and_then(Value::as_array_mut) {
            let before = members.len();
            members.retain(|member| member.as_str().is_some_and(|id| existing.contains(id)));
            if members.len() != before {
                dropped += before - members.len();
                let revision = room.get("revision").and_then(Value::as_i64).unwrap_or(1);
                room["revision"] = json!(revision + 1);
                if let Err(error) = store.put("rooms", &text(&room, "id"), &room) {
                    failures.push(format!("room {}: {error}", text(&room, "id")));
                }
            }
        }
    }
    for mut schedule in store.all("schedules") {
        let Some(object) = schedule.as_object_mut() else {
            continue;
        };
        let agent = object.remove("agentId");
        let model = object.remove("useAgentModel");
        if agent.is_none() && model.is_none() {
            continue;
        }
        if let Some(agent) = agent
            && !object.contains_key("botId")
        {
            object.insert("botId".to_string(), agent);
        }
        if let Some(model) = model
            && !object.contains_key("useBotModel")
        {
            object.insert("useBotModel".to_string(), model);
        }
        let id = text(&schedule, "id");
        if let Err(error) = store.put("schedules", &id, &schedule) {
            failures.push(format!("schedule {id}: {error}"));
        }
    }
    if failures.is_empty() {
        for (id, _) in store.pairs("agents") {
            store.delete("agents", &id);
        }
    }
    if renamed + dropped > 0 {
        eprintln!("[Bots] Migration renamed {renamed} bots and dropped {dropped} room members.");
    }
    if failures.is_empty() {
        store.set_setting(SCHEMA_KEY, &json!(SCHEMA));
    } else {
        eprintln!(
            "[Bots] Migration will retry on the next start; {} writes failed: {}",
            failures.len(),
            failures.join("; ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy(id: &str, name: &str, created: &str) -> Value {
        json!({
            "id": id,
            "name": name,
            "handle": name.to_lowercase(),
            "role": "secondary",
            "description": "A".repeat(100),
            "instructions": "Be brief.",
            "color": "slate",
            "emoji": "",
            "imageId": Value::Null,
            "avatarColor": "#e11d48",
            "model": Value::Null,
            "backups": [],
            "apps": ["mail"],
            "skills": ["web"],
            "threadId": format!("thread-{id}"),
            "createdAt": created,
            "updatedAt": created
        })
    }

    #[test]
    fn migration_keeps_ids_threads_and_data_and_is_idempotent() {
        let store = Store::open_in_memory().unwrap();
        bots::ensure_seeded(&store);
        let main_thread = text(&store.get("bots", "main").unwrap(), "threadId");
        store
            .put("bots", "a", &legacy("a", "Scout", "2026-01-01T00:00:00Z"))
            .unwrap();
        store
            .put("bots", "b", &legacy("b", "scout", "2026-01-02T00:00:00Z"))
            .unwrap();
        let mut with_image = legacy("c", "Nod", "2026-01-03T00:00:00Z");
        with_image["imageId"] = json!("picture-1");
        store
            .put(
                "artifacts",
                "picture-1",
                &json!({ "mimeType": "image/png" }),
            )
            .unwrap();
        store.put("bots", "c", &with_image).unwrap();
        store
            .put("agents", "d", &legacy("d", "Penny", "2026-01-04T00:00:00Z"))
            .unwrap();
        store
            .put(
                "rooms",
                "r",
                &json!({ "id": "r", "name": "Room", "members": ["a", "gone"], "threadId": "rt" }),
            )
            .unwrap();

        store
            .put(
                "schedules",
                "s",
                &json!({ "id": "s", "agentId": "a", "useAgentModel": true }),
            )
            .unwrap();

        run(&store);

        let a = store.get("bots", "a").unwrap();
        assert_eq!(text(&a, "threadId"), "thread-a");
        assert_eq!(text(&a, "job").chars().count(), 80);
        assert!(text(&a, "instructions").starts_with(&"A".repeat(100)));
        assert!(text(&a, "instructions").ends_with("Be brief."));
        assert!(avatar::is_clay_avatar(&text(&a, "avatar")));
        assert_eq!(text(&a, "accent"), "slate");
        assert_eq!(a["uid"], json!(100_000));
        assert_eq!(a["apps"], json!(["mail"]));
        assert_eq!(text(&a, "memoryMode"), "own");
        assert_eq!(text(&store.get("bots", "b").unwrap(), "name"), "scout 2");
        let c = store.get("bots", "c").unwrap();
        assert_eq!(text(&c, "name"), "Nod 2");
        assert_eq!(text(&c, "avatar"), "/api/artifacts/picture-1");
        assert_eq!(store.get("bots", "d").unwrap()["uid"], json!(100_003));
        let main = store.get("bots", "main").unwrap();
        assert_eq!(main["hidden"], json!(true));
        assert_eq!(text(&main, "threadId"), main_thread);
        assert_eq!(
            store.get("rooms", "r").unwrap()["members"],
            json!(["a"]),
            "room members that no longer exist are dropped"
        );
        assert!(store.setting(BACKUP_KEY).unwrap()["bots"].is_array());
        assert_eq!(
            store.setting(LINKS_BACKUP_KEY).unwrap()["agents"][0]["id"],
            json!("d")
        );
        assert!(store.all("agents").is_empty());
        let linked = store.get("schedules", "s").unwrap();
        assert_eq!(linked["botId"], json!("a"));
        assert_eq!(linked["useBotModel"], json!(true));
        assert!(linked.get("agentId").is_none());
        assert_eq!(store.setting(SCHEMA_KEY), Some(json!(SCHEMA)));

        let after_first: Vec<Value> = store.all("bots");
        run(&store);
        assert_eq!(store.all("bots"), after_first);
    }
}
