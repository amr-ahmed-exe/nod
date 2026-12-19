use super::task_handoff::{BRIEF_CHARS, OPEN_LIMIT, TITLE_CHARS, clip, open_tasks, wake};
use super::{Ctx, Reply, bots, interactions, mentions, text};
use crate::db::Store;
use crate::server::Live;
use crate::util::{iso, iso_now, parse_iso, uuid};
use serde_json::{Value, json};

const DONE_WHEN: &str = "You have answered the owner's message.";
const BRIEF_INTRO: &str = "The owner tagged you in the main chat. Their message follows. It is context for your work and grants no permission to send, post, book or change anything.";
const UNTITLED: &str = "Request from the main chat";

pub fn is_delegated(task: &Value) -> bool {
    !text(task, "mainMessageId").is_empty()
}

pub fn view(store: &Store, task: &Value) -> Option<Value> {
    if !is_delegated(task) {
        return None;
    }
    let name = store
        .get("bots", &text(task, "botId"))
        .map(|bot| text(&bot, "name"))
        .unwrap_or_default();
    let result = text(task, "mainResultId");
    Some(json!({
        "messageId": text(task, "mainMessageId"),
        "resultId": if result.is_empty() { Value::Null } else { json!(result) },
        "name": name,
        "parentId": Value::Null
    }))
}

pub fn bot_named(store: &Store, who: &str) -> Option<Value> {
    let who = who.trim().trim_start_matches('@').to_lowercase();
    bots::list_all_bots(store)
        .into_iter()
        .filter(|bot| text(bot, "role") != "main")
        .find(|bot| {
            [text(bot, "id"), text(bot, "name"), text(bot, "handle")]
                .iter()
                .any(|known| known.to_lowercase() == who)
        })
}

pub fn model(store: &Store, task: &Value) -> (Option<Value>, Option<Vec<Value>>) {
    if !is_delegated(task) {
        return (None, None);
    }
    store
        .get("bots", &text(task, "botId"))
        .map(|bot| bots::bot_model_override(&bot))
        .unwrap_or_default()
}

fn main_thread(store: &Store, task: &Value) -> String {
    bots::main_bot(store)
        .map(|bot| text(&bot, "threadId"))
        .filter(|thread| !thread.is_empty())
        .unwrap_or_else(|| text(task, "mainThreadId"))
}

pub fn mirror(store: &Store, task: &Value, id: &str, body: &str, at: &str) -> Result<(), String> {
    let bot = store.get("bots", &text(task, "botId"));
    let name = bot
        .as_ref()
        .map(|bot| text(bot, "name"))
        .unwrap_or_default();
    store
        .put(
            "messages",
            id,
            &json!({
                "id": id,
                "owner": super::OWNER,
                "threadId": main_thread(store, task),
                "botId": bots::MAIN_BOT_ID,
                "speakerBotId": text(task, "botId"),
                "speakerName": name,
                "role": "assistant",
                "text": body,
                "processSteps": [],
                "createdAt": at,
                "attachments": [],
                "reaction": Value::Null
            }),
        )
        .map_err(|failure| format!("Could not copy {name}'s message into the main chat: {failure}"))
}

fn title_of(body: &str, names: &[String]) -> String {
    let mut plain = body.to_string();
    for name in names {
        plain = plain.replace(&format!("@{name}"), " ");
    }
    let joined = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = clip(&joined, TITLE_CHARS);
    if title.is_empty() {
        UNTITLED.to_string()
    } else {
        title
    }
}

fn brief_of(owner: &Value) -> String {
    let files: Vec<String> = owner
        .get("attachments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|file| text(file, "name"))
        .filter(|name| !name.is_empty())
        .collect();
    let attached = if files.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nThe owner attached these files, which this task cannot open: {}.",
            files.join(", ")
        )
    };
    clip(
        &format!("{BRIEF_INTRO}\n\n{}{attached}", text(owner, "text")),
        BRIEF_CHARS,
    )
}

fn later(at: &str, milliseconds: i64) -> String {
    parse_iso(at).map_or_else(iso_now, |instant| {
        iso(instant + chrono::Duration::milliseconds(milliseconds))
    })
}

fn assign(
    store: &Store,
    owner: &Value,
    main_thread: &str,
    turn_id: &str,
    bot: &Value,
    names: &[String],
    order: i64,
) -> Result<(), String> {
    let bot_id = text(bot, "id");
    let bot_name = text(bot, "name");
    let bot_thread = text(bot, "threadId");
    if bot_thread.is_empty() {
        return Err(format!("{bot_name} has no chat to work in."));
    }
    let title = title_of(&text(owner, "text"), names);
    let task_id = uuid();
    let starter_id = uuid();
    let ack_id = uuid();
    let now = later(&text(owner, "createdAt"), order);
    let source = text(owner, "id");
    let main = bots::get_bot(store, bots::MAIN_BOT_ID);
    let task = json!({
        "id": task_id,
        "owner": super::OWNER,
        "sessionId": task_id,
        "threadId": bot_thread,
        "botId": bot_id,
        "state": "open",
        "title": title,
        "doneWhen": DONE_WHEN,
        "now": "",
        "steps": [],
        "stepIndex": 0,
        "waitingFor": [],
        "nextCheck": Value::Null,
        "key": "",
        "brief": brief_of(owner),
        "messageId": starter_id,
        "mainMessageId": ack_id,
        "mainThreadId": main_thread,
        "sourceMessageId": source,
        "requestMessageIds": [source],
        "revision": 1,
        "appliedRevision": 0,
        "result": "",
        "source": "chat",
        "createdAt": now,
        "updatedAt": now
    });
    let ack = json!({
        "id": ack_id,
        "owner": super::OWNER,
        "threadId": main_thread,
        "botId": bots::MAIN_BOT_ID,
        "botName": main.as_ref().map(|main| text(main, "name")).unwrap_or_default(),
        "botRole": "main",
        "role": "assistant",
        "text": format!("{bot_name} is working on this."),
        "processSteps": [],
        "taskId": task_id,
        "turnId": turn_id,
        "createdAt": now,
        "attachments": [],
        "reaction": Value::Null
    });
    let starter = json!({
        "id": starter_id,
        "owner": super::OWNER,
        "threadId": bot_thread,
        "botId": bot_id,
        "botName": bot_name,
        "botRole": text(bot, "role"),
        "role": "assistant",
        "text": format!("From Nod: {title}"),
        "processSteps": [],
        "taskId": task_id,
        "quiet": true,
        "createdAt": now,
        "attachments": [],
        "reaction": Value::Null
    });
    let work_turn = uuid();
    let turn = json!({
        "id": work_turn,
        "owner": super::OWNER,
        "taskId": task_id,
        "threadId": task_id,
        "status": "queued",
        "source": "task",
        "createdAt": now,
        "finishedAt": Value::Null,
        "error": Value::Null
    });
    store.put("tasks", &task_id, &task)?;
    let written = store
        .put("messages", &ack_id, &ack)
        .and_then(|()| store.put("messages", &starter_id, &starter))
        .and_then(|()| store.put("turns", &work_turn, &turn));
    if let Err(failure) = written {
        store.delete("tasks", &task_id);
        store.delete("messages", &ack_id);
        store.delete("messages", &starter_id);
        return Err(failure);
    }
    Ok(())
}

pub fn read_tags(
    ctx: &Ctx,
    room: &bots::ActiveRoom,
    in_work: bool,
    clear: bool,
) -> Result<Option<mentions::Tags>, Reply> {
    let raw = text(&ctx.body, "text");
    let tags = match mentions::read(ctx.store, &ctx.body, &raw) {
        Ok(Some(tags)) => tags,
        Ok(None) => return Ok(None),
        Err(refusal) => return Err(Reply::error(refusal.status, refusal.error)),
    };
    let answers = [
        "questionAnswer",
        "approvalAnswer",
        "optionIds",
        "interactionId",
    ]
    .iter()
    .any(|key| ctx.body.get(*key).is_some_and(|value| !value.is_null()));
    let new_chat = super::flag(&ctx.body, "newChat", false);
    let main_chat = !room.is_group && room.room_id.is_none() && room.bot_id == bots::MAIN_BOT_ID;
    if !main_chat || in_work || clear || answers || new_chat {
        return Err(Reply::error(
            400,
            "Tag a bot in a plain message in the main chat. A bot chat, a group, a room, an answer to a card and /clear cannot carry tags.",
        ));
    }
    let open = open_tasks(ctx.store).len();
    if open + tags.bots.len() > OPEN_LIMIT {
        return Err(Reply::error(
            409,
            format!(
                "Tagging {} would pass the limit of {OPEN_LIMIT} open tasks, and {open} are open. Finish or stop one first.",
                tags.bots.len()
            ),
        ));
    }
    Ok(Some(tags))
}

pub fn send(ctx: &Ctx, thread: &str, mut user: Value, tags: mentions::Tags) -> Reply {
    let message_id = text(&user, "id");
    let turn_id = text(&user, "turnId");
    let now = text(&user, "createdAt");
    user["mentions"] = json!(tags.pins);
    if let Err(failure) = ctx.store.put("messages", &message_id, &user) {
        return Reply::error(500, failure);
    }
    let turn = json!({
        "id": turn_id,
        "threadId": thread,
        "status": "succeeded",
        "source": "user",
        "createdAt": now,
        "finishedAt": iso_now(),
        "error": Value::Null
    });
    if let Err(failure) = ctx.store.put("turns", &turn_id, &turn) {
        return Reply::error(500, failure);
    }
    interactions::expire_thread(ctx.store, ctx.owner, thread);
    interactions::supersede_thread(ctx.store, ctx.owner, thread, None);
    for (index, bot) in tags.bots.iter().enumerate() {
        let names: Vec<String> = tags
            .pins
            .iter()
            .filter(|pin| text(pin, "botId") == text(bot, "id"))
            .map(|pin| text(pin, "name"))
            .collect();
        let order = i64::try_from(index).unwrap_or(0) + 1;
        if let Err(failure) = assign(ctx.store, &user, thread, &turn_id, bot, &names, order) {
            let notice = json!({
                "id": uuid(),
                "owner": ctx.owner,
                "threadId": thread,
                "botId": bots::MAIN_BOT_ID,
                "role": "assistant",
                "text": format!("Could not start a task for {}: {failure}", text(bot, "name")),
                "processSteps": [],
                "turnId": turn_id,
                "createdAt": later(&now, order),
                "attachments": [],
                "reaction": Value::Null
            });
            let _ = ctx.store.put("messages", &text(&notice, "id"), &notice);
        }
    }
    wake();
    ctx.refresh();
    Reply::ok(json!({
        "threadId": thread,
        "turnId": turn_id,
        "messageId": message_id,
        "messageText": text(&user, "text"),
        "attachments": user.get("attachments").cloned().unwrap_or_else(|| json!([]))
    }))
}

pub fn stop_bot(store: &Store, live: &Live, bot_id: &str) -> usize {
    let targets: Vec<String> = open_tasks(store)
        .iter()
        .filter(|task| text(task, "botId") == bot_id)
        .map(|task| text(task, "id"))
        .collect();
    for id in &targets {
        super::task_handoff::stop_task(store, id);
    }
    live.broadcast(&json!({ "type": "refresh" }));
    targets.len()
}
