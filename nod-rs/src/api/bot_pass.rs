use super::{Ctx, OWNER, Reply, bot_view, bots, chat, interactions, text};
use crate::db::Store;
use crate::util::{derived_uuid, is_uuid, iso_now};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const BODY_LIMIT: usize = 8000;
const PENDING_LIMIT: usize = 64;
const COLLECTION: &str = "passes";

static PENDING: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();

fn pending() -> &'static Mutex<HashMap<String, Value>> {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.method != "POST" {
        return None;
    }
    let rest = ctx.path.strip_prefix("/api/messages/")?;
    let (id, action) = rest.split_once('/')?;
    match action {
        "pass" => Some(pass(ctx, id)),
        "dismiss" => Some(dismiss(ctx, id)),
        _ => None,
    }
}

pub fn queue_draft(
    store: &Store,
    from_bot: &str,
    turn_id: &str,
    args: &Value,
) -> Result<Value, String> {
    let target = text(args, "botId");
    let body = text(args, "body");
    if !is_uuid(&target) {
        return Err("botId must be the id of another bot.".to_string());
    }
    if target == from_bot {
        return Err("A bot cannot pass a draft to its own chat.".to_string());
    }
    if bots::get_bot(store, &target).is_none_or(|bot| text(&bot, "role") == "main") {
        return Err("That bot was removed.".to_string());
    }
    let body = body.trim().to_string();
    if body.is_empty() {
        return Err("Write the draft text to hand over.".to_string());
    }
    if body.chars().count() > BODY_LIMIT {
        return Err(format!("A draft is at most {BODY_LIMIT} characters."));
    }
    let mut slot = pending()
        .lock()
        .map_err(|_| "The draft could not be saved.".to_string())?;
    if slot.contains_key(turn_id) {
        return Err("One draft is already waiting in this reply.".to_string());
    }
    if slot.len() >= PENDING_LIMIT {
        slot.clear();
    }
    slot.insert(
        turn_id.to_string(),
        json!({ "type": "pass", "botId": target, "body": body }),
    );
    Ok(json!({
        "ok": true,
        "note": "The owner sees the draft with a Send to button. You do not send it. Say in one line what the draft is for."
    }))
}

pub fn queue_card(turn_id: &str, card: Value) -> Result<(), String> {
    let mut slot = pending()
        .lock()
        .map_err(|_| "The card could not be saved.".to_string())?;
    if slot.contains_key(turn_id) {
        return Err("One card or draft is already waiting in this reply.".to_string());
    }
    if slot.len() >= PENDING_LIMIT {
        slot.clear();
    }
    slot.insert(turn_id.to_string(), card);
    Ok(())
}

pub fn has_card(turn_id: &str) -> bool {
    pending()
        .lock()
        .is_ok_and(|slot| slot.contains_key(turn_id))
}

pub fn take_draft(turn_id: &str) -> Option<Value> {
    pending().lock().ok()?.remove(turn_id)
}

fn not_found() -> Reply {
    Reply::json(
        404,
        json!({ "error": "Message not found.", "code": "pass_not_found" }),
    )
}

fn visible_source(store: &Store, message: &Value) -> bool {
    if text(message, "role") != "assistant"
        || message
            .get("hiddenAt")
            .is_some_and(|value| !value.is_null())
    {
        return false;
    }
    let thread = text(message, "threadId");
    let bot = text(message, "botId");
    if bot.is_empty() || bot == bots::MAIN_BOT_ID {
        let main_thread = bots::main_bot(store)
            .map(|main| text(&main, "threadId"))
            .unwrap_or_default();
        if thread != main_thread {
            return false;
        }
        let cleared = text(&chat::thread_meta(store, &thread), "chatClearedAt");
        return cleared.is_empty() || text(message, "createdAt") >= cleared;
    }
    bots::get_bot(store, &bot).is_some_and(|source| text(&source, "threadId") == thread)
}

fn waiting(store: &Store, thread: &str) -> bool {
    let Some(latest) = store
        .newest_in_thread("turns", thread, 1)
        .into_iter()
        .next()
    else {
        return false;
    };
    match text(&latest, "status").as_str() {
        "waiting" => true,
        "running" => store
            .matching_field("approvals", "threadId", &[thread.to_string()])
            .iter()
            .any(|approval| text(approval, "status") == "pending"),
        _ => false,
    }
}

fn pass(ctx: &Ctx, id: &str) -> Reply {
    if ctx.owner != OWNER || !is_uuid(id) {
        return not_found();
    }
    let Some(message) = ctx.store.get("messages", id) else {
        return not_found();
    };
    let draft = message.get("presentation").cloned().unwrap_or(Value::Null);
    if text(&draft, "type") != "pass" || !visible_source(ctx.store, &message) {
        return not_found();
    }
    let target_id = text(&draft, "botId");
    if let Some(prior) = ctx.store.get(COLLECTION, id) {
        return Reply::ok(json!({
            "botId": target_id,
            "alreadySent": true,
            "submitted": prior.get("submitted").cloned().unwrap_or(Value::Null)
        }));
    }
    let Some(target) =
        bots::get_bot(ctx.store, &target_id).filter(|bot| text(bot, "role") != "main")
    else {
        return Reply::json(
            404,
            json!({ "error": "This bot was removed.", "code": "bot_removed" }),
        );
    };
    let thread = text(&target, "threadId");
    if waiting(ctx.store, &thread) {
        return Reply::json(
            409,
            json!({
                "error": format!("{} is waiting for your answer in its chat.", text(&target, "name")),
                "code": "bot_waiting"
            }),
        );
    }
    let ready = super::configuration_for_bot(ctx.store, ctx.runtime.is_ready(), Some(&target_id));
    if ready.get("llmReady").and_then(Value::as_bool) != Some(true) {
        return Reply::json(
            503,
            json!({
                "error": "Choose a model in Models before sending a message.",
                "code": "model_required"
            }),
        );
    }
    let claim = json!({ "id": id, "botId": target_id, "at": iso_now(), "submitted": Value::Null });
    let claimed = match ctx.store.put_once(COLLECTION, id, &claim) {
        Ok(claimed) => claimed,
        Err(error) => {
            return Reply::error(500, format!("Could not claim the pass: {error}"));
        }
    };
    if !claimed {
        return Reply::ok(json!({
            "botId": target_id,
            "alreadySent": true,
            "submitted": ctx
                .store
                .get(COLLECTION, id)
                .and_then(|prior| prior.get("submitted").cloned())
                .unwrap_or(Value::Null)
        }));
    }
    let send = Ctx {
        body: json!({
            "text": text(&draft, "body"),
            "botId": target_id,
            "clientMessageId": derived_uuid("pass", id),
        }),
        ..*ctx
    };
    let sent = chat::send_for_room(&send, false);
    if sent.status != 200 {
        ctx.store.delete(COLLECTION, id);
        return sent;
    }
    let submitted = json!({
        "threadId": text(&sent.body, "threadId"),
        "turnId": text(&sent.body, "turnId"),
        "messageId": text(&sent.body, "messageId"),
    });
    let mut record = claim;
    record["submitted"] = submitted.clone();
    let _ = ctx.store.put(COLLECTION, id, &record);
    if let Err(error) = ctx.store.patch("messages", id, &json!({ "passed": true })) {
        return Reply::error(
            500,
            format!("The pass was sent but the card could not be marked: {error}"),
        );
    }
    ctx.refresh();
    Reply::ok(json!({ "botId": target_id, "alreadySent": false, "submitted": submitted }))
}

fn dismiss(ctx: &Ctx, id: &str) -> Reply {
    let unavailable = |status: u16, code: &str, error: &str| {
        Reply::json(status, json!({ "error": error, "code": code }))
    };
    if ctx.owner != OWNER || !is_uuid(id) {
        return unavailable(404, "question_not_found", "Question not found.");
    }
    let Some(message) = ctx
        .store
        .get("messages", id)
        .filter(|message| text(message, "role") == "assistant")
    else {
        return unavailable(404, "question_not_found", "Question not found.");
    };
    let thread = text(&message, "threadId");
    let known = bot_view::thread_bot_map(ctx.store).contains_key(&thread)
        || bots::main_bot(ctx.store).is_some_and(|main| text(&main, "threadId") == thread);
    if !known || message.get("answerChoices").is_none_or(Value::is_null) {
        return unavailable(404, "question_not_found", "Question not found.");
    }
    let Some(interaction) = interactions::open_for_message(ctx.store, ctx.owner, id) else {
        return unavailable(
            409,
            "question_unavailable",
            "This question is no longer open.",
        );
    };
    if let Err((status, body)) = interactions::dismiss(ctx.store, ctx.owner, &interaction) {
        return Reply::json(status, body);
    }
    let turn_id = text(&message, "turnId");
    if let Some(mut turn) = ctx.store.get("turns", &turn_id)
        && text(&turn, "status") == "waiting"
    {
        turn["status"] = json!("cancelled");
        turn["finishedAt"] = json!(iso_now());
        turn["error"] = json!("Dismissed.");
        let _ = ctx.store.put("turns", &turn_id, &turn);
    }
    ctx.refresh();
    Reply::ok(json!({ "messageId": id, "status": "cancelled" }))
}
