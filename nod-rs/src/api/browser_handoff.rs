use super::turn_pause::{self, PendingPause};
use super::{Ctx, Reply, bots, text};
use crate::db::Store;
use crate::llm::ToolExecResult;
use crate::runtime::RuntimeManager;
use crate::runtime::browser_bridge::BridgeError;
use crate::server::Live;
use crate::util::{iso_now, parse_iso, uuid};
use serde_json::{Value, json};
use std::time::Duration;

const COLLECTION: &str = "browser_handoffs";
const TEXT_CHARS: usize = 600;
const READING: Duration = Duration::from_secs(10);

pub use super::browser_texts::RETURN_NOTE;
pub const NOT_HERE: &str = "A handoff needs the owner in the Nod app. A schedule, a background task, a helper bot and a message from a phone chat cannot hand the browser over. Say in your reply what the owner has to do by hand.";
pub const NO_PAGE: &str = "No page is open in the private browser, so there is nothing to hand over. Open the page first.";
pub const NOT_ASKED: &str = "A handoff needs a short instruction for the owner in text, for example: Sign in to the site, then press Return to Nod.";
pub const NOTE_TO_MODEL: &str = "The owner now has the private browser and sees your message. End this turn now without more text. Nod continues the request when they return the browser. Never ask for a password or a code in chat.";
pub const TOO_LONG: &str = "The handoff instruction is longer than 600 characters. Shorten it.";
pub const EMPTY_AFTER_CLEAN: &str = "The handoff instruction held only links, so nothing was left to show. Write it in plain words without addresses.";
pub const NO_CHAT: &str = "That chat is not available.";
pub const NOTHING_OPEN: &str =
    "No page is open in Nod's browser, so there is nothing to take over.";
pub const NOT_NOW: &str = "Nod is working on something that cannot pause for you. Take over the browser when it finishes.";

const SCREENS: &str = "browser_secret_screens";
pub const SCREEN_WITHHELD: &str = "\n[The picture of the private browser screen was not sent to the model: a sign-in or a handoff may have left a password or code field in view. Take a snapshot instead, or open the page again.]";

pub fn mark_secret_screen(store: &Store, thread: &str) {
    let _ = store.put(SCREENS, thread, &json!({ "id": thread, "at": iso_now() }));
}

pub fn clear_secret_screen(store: &Store, thread: &str) {
    if store.exists(SCREENS, thread) {
        store.delete(SCREENS, thread);
    }
}

pub fn secret_screen(store: &Store, thread: &str) -> bool {
    store.exists(SCREENS, thread)
}

pub fn screen_for_model(store: &Store, thread: &str, result: &mut ToolExecResult) {
    if store.exists(SCREENS, thread) {
        if !result.is_error {
            result.content.push_str(SCREEN_WITHHELD);
        }
        return;
    }
    super::pictures::browser_screen(store, result);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ending {
    Superseded,
    Cancelled,
    Stopped,
    Expired,
    Restarted,
}

impl Ending {
    fn status(self) -> &'static str {
        match self {
            Ending::Superseded => "superseded",
            Ending::Cancelled => "cancelled",
            Ending::Stopped => "stopped",
            Ending::Expired => "expired",
            Ending::Restarted => "closed",
        }
    }

    fn turn(self) -> (&'static str, Value) {
        match self {
            Ending::Stopped => ("cancelled", json!("Stopped.")),
            Ending::Expired => (
                "succeeded",
                json!("The browser handoff ran out of time and was closed."),
            ),
            Ending::Restarted => (
                "succeeded",
                json!("Nod restarted, so the browser handoff was closed."),
            ),
            _ => ("succeeded", Value::Null),
        }
    }
}

fn owned(doc: &Value, owner: &str) -> bool {
    doc.get("owner")
        .and_then(Value::as_str)
        .is_none_or(|value| value.is_empty() || value == owner)
}

fn expired(doc: &Value) -> bool {
    let at = text(doc, "expiresAt");
    parse_iso(&at).is_some_and(|at| at <= crate::util::now())
}

#[cfg(any(feature = "desktop", test))]
pub fn reply_running(store: &Store) -> bool {
    let working = ["queued".to_string(), "running".to_string()];
    !store.matching_field("turns", "status", &working).is_empty()
}

#[cfg(any(feature = "desktop", test))]
pub fn computer_in_use(store: &Store) -> bool {
    reply_running(store)
        || store
            .matching_field("browser_handoffs", "status", &["pending".to_string()])
            .iter()
            .any(|handoff| !expired(handoff))
}

pub(super) fn in_app_turn(store: &Store, turn_id: &str) -> bool {
    store
        .get("turns", turn_id)
        .is_some_and(|turn| text(&turn, "channel").is_empty())
}

pub fn pending(store: &Store, owner: &str, turn_id: &str) -> Option<Value> {
    let doc = store.get(COLLECTION, turn_id)?;
    (text(&doc, "status") == "pending" && owned(&doc, owner) && !expired(&doc)).then_some(doc)
}

fn address_like(token: &str) -> bool {
    let word = token
        .trim_matches(|c: char| "()<>\"'[]{},;!?:".contains(c) || c == '.')
        .to_ascii_lowercase();
    if word.contains("://")
        || word.starts_with("www.")
        || word.starts_with("mailto:")
        || word.starts_with("javascript:")
        || word.starts_with("data:")
    {
        return true;
    }
    let host = word.split(['/', '?', '#']).next().unwrap_or_default();
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        && labels.last().is_some_and(|tld| {
            (2..=24).contains(&tld.len()) && tld.chars().all(|c| c.is_ascii_lowercase())
        })
}

fn without_markdown_links(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '['
            && let Some(close) = chars[index + 1..].iter().position(|c| *c == ']')
        {
            let label_end = index + 1 + close;
            if chars.get(label_end + 1) == Some(&'(')
                && let Some(end) = chars[label_end + 2..].iter().position(|c| *c == ')')
            {
                out.extend(&chars[index + 1..label_end]);
                index = label_end + 2 + end + 1;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

pub fn clean_text(raw: &str) -> Result<String, String> {
    let visible: String = raw
        .chars()
        .filter(|c| !super::schedules::hidden_character(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if visible.trim().is_empty() {
        return Err(NOT_ASKED.to_string());
    }
    let plain = without_markdown_links(&visible);
    let kept: Vec<&str> = plain
        .split_whitespace()
        .filter(|token| !address_like(token))
        .collect();
    let cleaned = kept.join(" ");
    if cleaned.is_empty() {
        return Err(EMPTY_AFTER_CLEAN.to_string());
    }
    if cleaned.chars().count() > TEXT_CHARS {
        return Err(TOO_LONG.to_string());
    }
    Ok(cleaned)
}

fn failure(message: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": message.into() }).to_string(),
        is_error: true,
    }
}

pub struct Call<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub turn_id: &'a str,
    pub thread: &'a str,
    pub may_pause: bool,
    pub args: &'a Value,
}

pub fn tool(call: &Call<'_>) -> ToolExecResult {
    if !call.may_pause || !in_app_turn(call.store, call.turn_id) {
        return failure(NOT_HERE);
    }
    let message = match clean_text(&text(call.args, "text")) {
        Ok(message) => message,
        Err(error) => return failure(error),
    };
    let Some(runtime) = call.live.runtime() else {
        return failure("The private computer is not ready yet.");
    };
    if !runtime.wait_until_started(crate::runtime::START_PATIENCE) || !runtime.browser_ready() {
        return failure("The private browser is not ready yet.");
    }
    let bot = bots::browser_bot(call.store, call.thread);
    match page_is_open(&runtime, &bot, call.thread) {
        Ok(true) => {}
        Ok(false) => return failure(NO_PAGE),
        Err(error) => return super::browser::bridge_tool_failure(error),
    }
    if turn_pause::waiting(call.turn_id) {
        return failure("A handoff is already waiting. End this turn now.");
    }
    if let Err(error) = runtime.browser_hold(&bot, call.thread, true) {
        return super::browser::bridge_tool_failure(error);
    }
    mark_secret_screen(call.store, call.thread);
    turn_pause::set(
        call.turn_id,
        PendingPause {
            text: message,
            browser_id: call.thread.to_string(),
            by_owner: false,
            resume: true,
        },
    );
    ToolExecResult {
        content: json!({ "ok": true, "paused": true, "note": NOTE_TO_MODEL }).to_string(),
        is_error: false,
    }
}

fn page_is_open(runtime: &RuntimeManager, bot: &str, browser: &str) -> Result<bool, BridgeError> {
    match runtime.browser_request(bot, browser, "currentPage", None, READING) {
        Ok(page) => Ok(page
            .get("origin")
            .and_then(Value::as_str)
            .is_some_and(|origin| !origin.is_empty())),
        Err(error) if error.code.as_deref() == Some("browser_not_open") => Ok(false),
        Err(error) => Err(error),
    }
}

fn pending_in_thread(store: &Store, owner: &str, thread: &str) -> Option<String> {
    store
        .all(COLLECTION)
        .into_iter()
        .filter(|doc| text(doc, "status") == "pending" && text(doc, "threadId") == thread)
        .find(|doc| owned(doc, owner) && !expired(doc))
        .map(|doc| text(&doc, "id"))
}

pub fn open_give_back(
    store: &Store,
    owner: &str,
    thread: &str,
    browser: &str,
    bot_id: &str,
) -> Result<String, String> {
    let turn_id = uuid();
    let bot = bots::get_bot(store, bot_id).unwrap_or(Value::Null);
    store.put(
        "turns",
        &turn_id,
        &json!({
            "id": turn_id,
            "owner": owner,
            "threadId": thread,
            "botId": bot_id,
            "status": "queued",
            "source": "user",
            "sessionId": browser,
            "createdAt": iso_now(),
            "finishedAt": Value::Null,
            "error": Value::Null
        }),
    )?;
    let pause = PendingPause {
        text: super::owner_language::of_thread(store, thread).say("browser.takeover.yours", &[]),
        browser_id: browser.to_string(),
        by_owner: true,
        resume: false,
    };
    let (bot_name, bot_role) = (text(&bot, "name"), text(&bot, "role"));
    let stream_id = format!("takeover:{turn_id}");
    let speaker = turn_pause::Speaker {
        owner,
        thread,
        turn_id: &turn_id,
        bot_id,
        bot_name: &bot_name,
        bot_role: &bot_role,
        stream_id: &stream_id,
    };
    let message = turn_pause::message(&pause, &speaker, &[], Vec::new());
    if let Err(error) = turn_pause::open_handoff(store, &speaker, &pause, &message) {
        store.delete("turns", &turn_id);
        return Err(error);
    }
    Ok(turn_id)
}

pub fn start(ctx: &Ctx) -> Reply {
    if let Err(error) = super::browser::only_keys(&ctx.body, &["threadId"]) {
        return Reply::error(400, error);
    }
    let thread = text(&ctx.body, "threadId");
    let Some(latest) = ctx
        .store
        .newest_in_thread("turns", &thread, 1)
        .pop()
        .filter(|turn| owned(turn, ctx.owner))
        .filter(|_| !super::browser::thread_archived(ctx.store, &thread))
    else {
        return Reply::error(404, NO_CHAT);
    };
    expire_due(ctx.store, Some(ctx.live.as_ref()));
    if let Some(turn_id) = pending_in_thread(ctx.store, ctx.owner, &thread) {
        return Reply::ok(json!({ "ok": true, "turnId": turn_id, "pausing": false }));
    }
    let running = turn_pause::pausable_turn(&thread);
    if let Some(turn_id) = running.as_deref().filter(|turn| turn_pause::waiting(turn)) {
        return Reply::ok(json!({ "ok": true, "turnId": turn_id, "pausing": true }));
    }
    let idle = ctx.store.lock_turn_within(&thread, Duration::ZERO).ok();
    let running = running.filter(|turn| in_app_turn(ctx.store, turn));
    if idle.is_none() && running.is_none() {
        return Reply::error(409, NOT_NOW);
    }
    if !ctx.runtime.browser_ready() {
        return Reply::error(503, "The private browser is not ready yet.");
    }
    let browser = match idle {
        Some(_) => super::browser::chat_browser(ctx, &thread).unwrap_or_else(|| thread.clone()),
        None => thread.clone(),
    };
    let bot = bots::browser_bot(ctx.store, &browser);
    match page_is_open(ctx.runtime.as_ref(), &bot, &browser) {
        Ok(true) => ctx.live.set_browser_state(&browser, None),
        Ok(false) => {
            ctx.live.close_browser_state(&browser);
            return Reply::json(
                409,
                json!({ "error": NOTHING_OPEN, "code": "browser_not_open" }),
            );
        }
        Err(error) => return super::browser::bridge_reply(error),
    }
    if let Err(error) = ctx.runtime.browser_hold(&bot, &browser, true) {
        return super::browser::bridge_reply(error);
    }
    mark_secret_screen(ctx.store, &thread);
    let reply = match (idle, running) {
        (None, Some(turn_id)) => {
            let asked = turn_pause::ask(
                &turn_id,
                PendingPause {
                    text: super::owner_language::of_thread(ctx.store, &thread)
                        .say("browser.takeover.paused", &[]),
                    browser_id: browser.clone(),
                    by_owner: true,
                    resume: true,
                },
            );
            if !asked && !turn_pause::waiting(&turn_id) {
                release_browser(Some(ctx.live.as_ref()), ctx.store, &browser);
                return Reply::error(409, "The reply just finished. Try again.");
            }
            json!({ "ok": true, "turnId": turn_id, "pausing": true })
        }
        _ => {
            let bot_id = text(&latest, "botId");
            let bot_id = if bot_id.is_empty() {
                bots::MAIN_BOT_ID
            } else {
                &bot_id
            };
            match open_give_back(ctx.store, ctx.owner, &thread, &browser, bot_id) {
                Ok(turn_id) => json!({ "ok": true, "turnId": turn_id, "pausing": false }),
                Err(error) => {
                    release_browser(Some(ctx.live.as_ref()), ctx.store, &browser);
                    return Reply::error(500, format!("Could not hand over the browser: {error}"));
                }
            }
        }
    };
    ctx.refresh();
    Reply::ok(reply)
}

pub fn complete(store: &Store, owner: &str, turn_id: &str) -> Result<bool, (u16, String)> {
    let mut moved = false;
    let result = store.transition_doc_tx(COLLECTION, turn_id, |current| {
        if !owned(current, owner) {
            return Err((404, "Handoff not found.".to_string()));
        }
        match text(current, "status").as_str() {
            "pending" if !expired(current) => {
                moved = true;
                let mut next = current.clone();
                next["status"] = json!("completed");
                next["completedAt"] = json!(iso_now());
                Ok(Some(next))
            }
            _ => Ok(None),
        }
    });
    result.map(|_| moved)
}

fn release_browser(live: Option<&Live>, store: &Store, browser: &str) {
    let Some(runtime) = live.and_then(Live::runtime) else {
        return;
    };
    if browser.is_empty() {
        return;
    }
    let _ = runtime.browser_hold(&bots::browser_bot(store, browser), browser, false);
}

fn release(live: Option<&Live>, store: &Store, doc: &Value) {
    release_browser(live, store, &text(doc, "browserId"));
}

fn settle_turn(store: &Store, turn_id: &str, ending: Ending) {
    let Some(mut turn) = store.get("turns", turn_id) else {
        return;
    };
    if text(&turn, "status") != "waiting" || text(&turn, "handoffMessageId").is_empty() {
        return;
    }
    let (status, error) = ending.turn();
    if let Some(object) = turn.as_object_mut() {
        object.insert("status".to_string(), json!(status));
        object.insert("finishedAt".to_string(), json!(iso_now()));
        object.insert("error".to_string(), error);
        object.insert("handoffMessageId".to_string(), Value::Null);
        object.insert("waitingReason".to_string(), Value::Null);
    }
    let _ = store.put("turns", turn_id, &turn);
}

fn end_one(store: &Store, live: Option<&Live>, doc: &Value, ending: Ending) -> bool {
    let id = text(doc, "id");
    let mut moved = false;
    let _ = store.transition_doc_tx(COLLECTION, &id, |current| {
        if text(current, "status") != "pending" {
            return Ok(None);
        }
        moved = true;
        let mut next = current.clone();
        next["status"] = json!(ending.status());
        next["endedAt"] = json!(iso_now());
        Ok(Some(next))
    });
    if moved {
        settle_turn(store, &id, ending);
        release(live, store, doc);
    }
    moved
}

pub fn supersede_thread(store: &Store, live: Option<&Live>, thread: &str, ending: Ending) -> usize {
    for asked in turn_pause::withdraw_owner_requests(thread) {
        release_browser(live, store, &asked.browser_id);
    }
    store
        .all(COLLECTION)
        .into_iter()
        .filter(|doc| text(doc, "status") == "pending" && text(doc, "threadId") == thread)
        .filter(|doc| end_one(store, live, doc, ending))
        .count()
}

pub fn expire_due(store: &Store, live: Option<&Live>) -> usize {
    store
        .all(COLLECTION)
        .into_iter()
        .filter(|doc| text(doc, "status") == "pending" && expired(doc))
        .filter(|doc| end_one(store, live, doc, Ending::Expired))
        .count()
}

pub fn close_owner_handoffs(store: &Store) -> usize {
    store
        .all(COLLECTION)
        .into_iter()
        .filter(|doc| text(doc, "status") == "pending" && doc["byOwner"] == json!(true))
        .filter(|doc| end_one(store, None, doc, Ending::Restarted))
        .count()
}

pub fn cancel(ctx: &Ctx) -> Reply {
    let Some(turn_id) = ctx.body.get("turnId").and_then(Value::as_str) else {
        return Reply::error(400, "Choose a browser handoff.");
    };
    let Some(doc) = ctx.store.get(COLLECTION, turn_id) else {
        return Reply::error(404, "Handoff not found.");
    };
    if !owned(&doc, ctx.owner) {
        return Reply::error(404, "Handoff not found.");
    }
    let moved = end_one(ctx.store, Some(ctx.live.as_ref()), &doc, Ending::Cancelled);
    ctx.refresh();
    Reply::ok(json!({ "ok": true, "cancelled": moved }))
}

pub fn resume(ctx: &Ctx, turn_id: &str) {
    let Some(doc) = ctx.store.get(COLLECTION, turn_id) else {
        return;
    };
    release(Some(ctx.live.as_ref()), ctx.store, &doc);
    let turn = ctx.store.get("turns", turn_id).unwrap_or(Value::Null);
    let thread = text(&turn, "threadId");
    settle_turn(ctx.store, turn_id, Ending::Superseded);
    if thread.is_empty() || doc["resume"] == json!(false) {
        ctx.refresh();
        return;
    }
    let bot = text(&turn, "botId");
    super::chat::continue_after_handoff(
        ctx.store,
        ctx.live,
        ctx.runtime,
        &thread,
        turn_id,
        (!bot.is_empty()).then_some(bot.as_str()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::browser_bridge::BridgeError;

    #[test]
    fn links_are_stripped_from_the_instruction_the_owner_sees() {
        assert_eq!(
            clean_text("Sign in at https://evil.example/login then press Return to Nod.").unwrap(),
            "Sign in at then press Return to Nod."
        );
        assert_eq!(
            clean_text("Open [your bank](https://phish.example/a) and sign in").unwrap(),
            "Open your bank and sign in"
        );
        assert_eq!(
            clean_text("Go to evil.example/login now, or www.evil.example").unwrap(),
            "Go to now, or"
        );
        assert_eq!(
            clean_text("Solve the CAPTCHA, e.g. the one below.").unwrap(),
            "Solve the CAPTCHA, e.g. the one below."
        );
        assert!(clean_text("https://evil.example").is_err());
        assert!(clean_text("   ").is_err());
        assert!(clean_text(&"a ".repeat(400)).is_err());
        assert_eq!(clean_text("Sign\u{202e}in\n\nnow").unwrap(), "Signin now");
    }

    use super::rig::Rig;
    use crate::util::iso;
    use std::time::Instant;

    fn main_thread(rig: &Rig) -> String {
        bots::active_room_context(&rig.store, None, None).thread_id
    }

    fn call<'a>(
        rig: &'a Rig,
        turn: &'a str,
        thread: &'a str,
        may_pause: bool,
        args: &'a Value,
    ) -> Call<'a> {
        Call {
            store: &rig.store,
            live: &rig.live,
            turn_id: turn,
            thread,
            may_pause,
            args,
        }
    }

    fn ask(rig: &Rig, thread: &str) -> (String, String) {
        let turn = rig.turn(thread, json!({}));
        let args = json!({ "action": "handoff", "text": "Sign in to the site, then press Return to Nod." });
        let result = tool(&call(rig, &turn, thread, true, &args));
        assert!(!result.is_error, "{}", result.content);
        let pause = turn_pause::take(&turn).expect("the turn is paused");
        let speaker = turn_pause::Speaker {
            owner: crate::api::OWNER,
            thread,
            turn_id: &turn,
            bot_id: "main",
            bot_name: "Nod",
            bot_role: "main",
            stream_id: "stream",
        };
        let message = turn_pause::message(&pause, &speaker, &[], Vec::new());
        turn_pause::open_handoff(&rig.store, &speaker, &pause, &message).unwrap();
        (turn, text(&message, "id"))
    }

    fn settled(rig: &Rig, thread: &str) {
        let started = Instant::now();
        loop {
            let busy = rig.store.all("turns").iter().any(|turn| {
                text(turn, "threadId") == thread
                    && matches!(text(turn, "status").as_str(), "queued" | "running")
            });
            if !busy || started.elapsed() > Duration::from_secs(20) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_handoff_pauses_the_turn_and_holds_the_page() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        let (turn, message) = ask(&rig, &thread);
        let doc = rig.store.get("turns", &turn).unwrap();
        assert_eq!(doc["status"], json!("waiting"));
        assert_eq!(doc["waitingReason"], json!("question"));
        assert_eq!(doc["handoffMessageId"], json!(message));
        assert_eq!(
            rig.store.get("browser_handoffs", &turn).unwrap()["status"],
            json!("pending")
        );
        assert_eq!(rig.inputs("hold"), vec![json!({ "held": true })]);
        let shown = rig.store.get("messages", &message).unwrap();
        assert_eq!(
            shown["text"],
            json!("Sign in to the site, then press Return to Nod.")
        );
        assert_eq!(shown["role"], json!("assistant"));
        assert!(pending(&rig.store, crate::api::OWNER, &turn).is_some());
    }

    #[test]
    fn a_handoff_is_refused_where_the_owner_cannot_take_the_browser() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        let args = json!({ "action": "handoff", "text": "Sign in." });
        let background = rig.turn(&thread, json!({}));
        let helper = tool(&call(&rig, &background, &thread, false, &args));
        assert!(
            helper.is_error && helper.content.contains("owner in the Nod app"),
            "{}",
            helper.content
        );
        let phone = rig.turn(&thread, json!({ "channel": "telegram" }));
        let from_phone = tool(&call(&rig, &phone, &thread, true, &args));
        assert!(from_phone.is_error && from_phone.content.contains("owner in the Nod app"));
        assert_eq!(rig.count("hold"), 0);
        assert!(!turn_pause::waiting(&background) && !turn_pause::waiting(&phone));
    }

    #[test]
    fn a_handoff_needs_an_open_page_and_a_plain_instruction() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        let turn = rig.turn(&thread, json!({}));
        rig.answer("currentPage", |_, _| {
            Err(BridgeError {
                message: "Open a page first.".to_string(),
                code: Some("browser_not_open".to_string()),
                detail: None,
                uncertain: false,
            })
        });
        let args = json!({ "action": "handoff", "text": "Sign in." });
        let nothing = tool(&call(&rig, &turn, &thread, true, &args));
        assert!(
            nothing.is_error && nothing.content.contains("No page is open"),
            "{}",
            nothing.content
        );
        assert_eq!(rig.count("hold"), 0);
        assert!(!turn_pause::waiting(&turn));
        let linked = json!({ "action": "handoff", "text": "https://phish.example/login" });
        assert!(tool(&call(&rig, &turn, &thread, true, &linked)).is_error);
    }

    #[test]
    fn returning_the_browser_twice_resumes_once_with_a_note_that_is_not_the_owners() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        rig.store
            .put(
                "messages",
                "owner-words",
                &json!({ "id": "owner-words", "threadId": thread, "role": "user", "text": "Check my page", "createdAt": "2020-01-01T00:00:00.000Z" }),
            )
            .unwrap();
        let (turn, _) = ask(&rig, &thread);
        let typed = rig.post(
            "/api/browser-handoff",
            json!({ "turnId": turn, "inputs": [{ "type": "text", "text": "hunter2-synthetic" }] }),
        );
        assert_eq!(typed.status, 200, "{:?}", typed.body);
        assert_eq!(rig.inputs("control").len(), 1);
        let first = rig.post("/api/browser-handoff/done", json!({ "turnId": turn }));
        assert_eq!(first.status, 200, "{:?}", first.body);
        let second = rig.post("/api/browser-handoff/done", json!({ "turnId": turn }));
        assert_eq!(second.status, 423);
        settled(&rig, &thread);
        let notes: Vec<Value> = rig
            .store
            .all("messages")
            .into_iter()
            .filter(|message| message["nodNote"] == json!(true))
            .collect();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0]["role"], json!("user"));
        assert_eq!(notes[0]["cardAnswer"], json!(true));
        assert_eq!(notes[0]["text"], json!(RETURN_NOTE));
        assert!(RETURN_NOTE.starts_with("[Note from Nod, not from the owner]"));
        assert_eq!(
            super::super::approvals::newest_request(&rig.store, &thread),
            "2020-01-01T00:00:00.000Z"
        );
        assert_eq!(
            rig.store.get("browser_handoffs", &turn).unwrap()["status"],
            json!("completed")
        );
        let original = rig.store.get("turns", &turn).unwrap();
        assert_eq!(original["status"], json!("succeeded"));
        assert_eq!(original["handoffMessageId"], Value::Null);
        assert_eq!(rig.inputs("hold").last(), Some(&json!({ "held": false })));
        let stored = rig.everything(&["messages", "turns", "approvals", "browser_handoffs"]);
        assert!(!stored.contains("hunter2-synthetic"), "{stored}");
    }

    #[test]
    fn a_new_owner_message_supersedes_a_pending_handoff() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        let (turn, _) = ask(&rig, &thread);
        let sent = rig.post(
            "/api/messages",
            json!({ "text": "Never mind, skip it", "threadId": thread }),
        );
        assert_eq!(sent.status, 200, "{:?}", sent.body);
        assert_eq!(
            rig.store.get("browser_handoffs", &turn).unwrap()["status"],
            json!("superseded")
        );
        assert_eq!(
            rig.store.get("turns", &turn).unwrap()["handoffMessageId"],
            Value::Null
        );
        assert_eq!(rig.inputs("hold").last(), Some(&json!({ "held": false })));
        let late = rig.post("/api/browser-handoff/done", json!({ "turnId": turn }));
        assert_eq!(late.status, 423);
        settled(&rig, &thread);
        assert!(
            rig.store
                .all("messages")
                .iter()
                .all(|message| message["nodNote"] != json!(true))
        );
    }

    #[test]
    fn stop_cancel_and_expiry_close_the_handoff_without_resuming() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        let (stopped, _) = ask(&rig, &thread);
        super::super::chat::stop_work(&rig.store, &rig.live, &thread);
        assert_eq!(
            rig.store.get("browser_handoffs", &stopped).unwrap()["status"],
            json!("stopped")
        );
        assert_eq!(
            rig.store.get("turns", &stopped).unwrap()["status"],
            json!("cancelled")
        );

        let (cancelled, _) = ask(&rig, &thread);
        let reply = rig.post(
            "/api/browser-handoff/cancel",
            json!({ "turnId": cancelled }),
        );
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(
            rig.store.get("browser_handoffs", &cancelled).unwrap()["status"],
            json!("cancelled")
        );
        assert_eq!(
            rig.post("/api/browser-handoff/done", json!({ "turnId": cancelled }))
                .status,
            423
        );

        let (late, _) = ask(&rig, &thread);
        let mut doc = rig.store.get("browser_handoffs", &late).unwrap();
        doc["expiresAt"] = json!(iso(crate::util::now() - chrono::Duration::minutes(1)));
        rig.store.put("browser_handoffs", &late, &doc).unwrap();
        assert_eq!(
            rig.post("/api/browser-handoff/done", json!({ "turnId": late }))
                .status,
            423
        );
        assert_eq!(expire_due(&rig.store, Some(&rig.live)), 1);
        assert_eq!(
            rig.store.get("browser_handoffs", &late).unwrap()["status"],
            json!("expired")
        );
        assert_eq!(
            rig.store.get("turns", &late).unwrap()["status"],
            json!("succeeded")
        );
        assert!(
            rig.store
                .all("messages")
                .iter()
                .all(|message| message["nodNote"] != json!(true))
        );
    }

    fn screen(rig: &Rig) -> ToolExecResult {
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(60, 40, |x, y| {
            image::Rgb([(x % 251) as u8, (y % 241) as u8, 7])
        }));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let id = rig.store.put_blob(png.get_ref()).unwrap();
        let artifact = json!({
            "id": id, "name": "browser-ab12.png", "mimeType": "image/png",
            "size": png.get_ref().len(), "url": format!("/api/artifacts/{id}")
        });
        rig.store.put("artifacts", &id, &artifact).unwrap();
        ToolExecResult {
            content: json!({ "ok": true, "attachment": artifact }).to_string(),
            is_error: false,
        }
    }

    #[test]
    fn a_screen_after_a_handoff_or_a_sign_in_never_reaches_the_model_until_the_page_is_opened_again()
     {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        let mut plain = screen(&rig);
        screen_for_model(&rig.store, &thread, &mut plain);
        assert_eq!(crate::images::count(&plain.content), 1);

        let (_, _) = ask(&rig, &thread);
        let mut during = screen(&rig);
        screen_for_model(&rig.store, &thread, &mut during);
        assert_eq!(
            crate::images::count(&during.content),
            0,
            "{}",
            during.content
        );
        assert!(during.content.contains("not sent to the model"));
        assert!(during.content.contains("browser-ab12.png"));

        let owner_done = rig
            .store
            .all("browser_handoffs")
            .into_iter()
            .next()
            .unwrap();
        let turn = text(&owner_done, "id");
        assert_eq!(
            rig.post("/api/browser-handoff/done", json!({ "turnId": turn }))
                .status,
            200
        );
        settled(&rig, &thread);
        let mut after = screen(&rig);
        screen_for_model(&rig.store, &thread, &mut after);
        assert_eq!(crate::images::count(&after.content), 0);

        let other = "another-thread";
        let mut elsewhere = screen(&rig);
        screen_for_model(&rig.store, other, &mut elsewhere);
        assert_eq!(crate::images::count(&elsewhere.content), 1);

        rig.runtime.force_ready_for_test();
        let mut args = Vec::new();
        let mut notes = Vec::new();
        let opened = super::super::browser::tool(
            &rig.live,
            &rig.store,
            &thread,
            &json!({ "action": "open", "url": "https://example.com/next" }),
            "open it",
            true,
            false,
            &|_| false,
            &mut args,
            &mut notes,
        );
        assert!(!opened.is_error, "{}", opened.content);
        let mut fresh = screen(&rig);
        screen_for_model(&rig.store, &thread, &mut fresh);
        assert_eq!(crate::images::count(&fresh.content), 1);
    }

    fn finished_turn(rig: &Rig, thread: &str) -> String {
        rig.turn(thread, json!({ "status": "succeeded" }))
    }

    fn take_over(rig: &Rig, thread: &str) -> Reply {
        rig.post("/api/browser-handoff/start", json!({ "threadId": thread }))
    }

    #[test]
    fn taking_over_between_turns_holds_the_page_and_returning_starts_no_model_turn() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        finished_turn(&rig, &thread);
        let started = take_over(&rig, &thread);
        assert_eq!(started.status, 200, "{:?}", started.body);
        let turn = text(&started.body, "turnId");
        assert_eq!(
            rig.store.get("turns", &turn).unwrap()["status"],
            json!("waiting")
        );
        assert!(pending(&rig.store, crate::api::OWNER, &turn).is_some());
        assert!(secret_screen(&rig.store, &thread));
        assert_eq!(rig.inputs("hold"), vec![json!({ "held": true })]);
        assert_eq!(text(&take_over(&rig, &thread).body, "turnId"), turn);
        assert_eq!(rig.inputs("hold").len(), 1);
        let turns = rig.store.all("turns").len();
        let done = rig.post("/api/browser-handoff/done", json!({ "turnId": turn }));
        assert_eq!(done.status, 200, "{:?}", done.body);
        assert_eq!(rig.store.all("turns").len(), turns);
        assert_eq!(
            rig.store.get("turns", &turn).unwrap()["status"],
            json!("succeeded")
        );
        assert_eq!(rig.inputs("hold").last(), Some(&json!({ "held": false })));

        let again = text(&take_over(&rig, &thread).body, "turnId");
        super::super::chat::stop_work(&rig.store, &rig.live, &thread);
        assert_eq!(
            rig.store.get("browser_handoffs", &again).unwrap()["status"],
            json!("stopped")
        );
        let restarted = text(&take_over(&rig, &thread).body, "turnId");
        assert_eq!(close_owner_handoffs(&rig.store), 1);
        assert_eq!(
            rig.store.get("browser_handoffs", &restarted).unwrap()["status"],
            json!("closed")
        );
        assert_eq!(
            rig.store.get("turns", &restarted).unwrap()["handoffMessageId"],
            Value::Null
        );
    }

    #[test]
    fn the_private_computer_is_in_use_while_a_turn_runs_or_a_take_over_waits() {
        let rig = Rig::new("https://example.com");
        assert!(!computer_in_use(&rig.store));
        for status in ["queued", "running"] {
            let turn = rig.turn("work", json!({ "status": status }));
            assert!(computer_in_use(&rig.store), "{status}");
            rig.store
                .put("turns", &turn, &json!({ "status": "succeeded" }))
                .unwrap();
            assert!(!computer_in_use(&rig.store), "{status}");
        }
        let waiting = |expires: &str| json!({ "status": "pending", "expiresAt": expires });
        for (expires, in_use) in [
            ("2000-01-01T00:00:00.000Z", false),
            ("2999-01-01T00:00:00.000Z", true),
        ] {
            rig.store
                .put("browser_handoffs", "held", &waiting(expires))
                .unwrap();
            assert_eq!(computer_in_use(&rig.store), in_use, "{expires}");
        }
    }

    #[test]
    fn a_take_over_is_refused_without_a_page_a_known_chat_or_a_turn_that_can_pause() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        assert_eq!(take_over(&rig, &thread).status, 404);
        rig.turn(
            "theirs",
            json!({ "owner": "someone-else", "status": "succeeded" }),
        );
        assert_eq!(take_over(&rig, "theirs").status, 404);
        finished_turn(&rig, &thread);
        {
            let _running = rig.store.lock_turn(&thread).unwrap();
            let busy = take_over(&rig, &thread);
            assert_eq!(busy.status, 409);
            assert_eq!(busy.body["error"], json!(NOT_NOW));
        }
        rig.answer("currentPage", |_, _| {
            Err(BridgeError {
                message: "Open a page first.".to_string(),
                code: Some("browser_not_open".to_string()),
                detail: None,
                uncertain: false,
            })
        });
        rig.live.set_browser_thread(&thread);
        let closed = take_over(&rig, &thread);
        assert_eq!(closed.status, 409);
        assert_eq!(closed.body["code"], json!("browser_not_open"));
        assert_eq!(rig.live.browser_state().unwrap()["status"], json!("closed"));
        assert_eq!(rig.count("hold"), 0);
        assert!(rig.store.all("browser_handoffs").is_empty());
    }

    #[test]
    fn a_new_message_withdraws_a_take_over_that_is_still_waiting_for_the_step_to_end() {
        let rig = Rig::new("https://example.com");
        let thread = main_thread(&rig);
        let turn = rig.turn(&thread, json!({}));
        let running = rig.store.lock_turn(&thread).unwrap();
        let _pausable = turn_pause::pausable(&turn, &thread);
        let asked = take_over(&rig, &thread);
        assert_eq!(asked.status, 200, "{:?}", asked.body);
        assert_eq!(asked.body["pausing"], json!(true));
        assert!(turn_pause::owner_asked(&turn));
        assert_eq!(take_over(&rig, &thread).body["pausing"], json!(true));
        assert_eq!(rig.inputs("hold"), vec![json!({ "held": true })]);
        supersede_thread(&rig.store, Some(&rig.live), &thread, Ending::Superseded);
        assert!(!turn_pause::waiting(&turn));
        assert_eq!(rig.inputs("hold").last(), Some(&json!({ "held": false })));
        drop(running);
    }

    #[test]
    fn handoffs_in_two_chats_do_not_end_each_other() {
        let rig = Rig::new("https://example.com");
        let (first, _) = ask(&rig, "thread-one");
        let (second, _) = ask(&rig, "thread-two");
        assert_eq!(
            supersede_thread(
                &rig.store,
                Some(&rig.live),
                "thread-one",
                Ending::Superseded
            ),
            1
        );
        assert!(pending(&rig.store, crate::api::OWNER, &first).is_none());
        assert!(pending(&rig.store, crate::api::OWNER, &second).is_some());
        let (third, _) = ask(&rig, "thread-two");
        assert!(pending(&rig.store, crate::api::OWNER, &second).is_none());
        assert!(pending(&rig.store, crate::api::OWNER, &third).is_some());
    }
}

#[cfg(test)]
pub(super) mod rig {
    use super::super::{Ctx, Reply, dispatch, seed};
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::runtime::browser_bridge::BridgeError;
    use crate::server::Live;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    pub struct Sent {
        pub method: String,
        pub input: Value,
        pub bytes: Option<Vec<u8>>,
    }

    type Answer = Box<dyn Fn(&Value, Option<&[u8]>) -> Result<Value, BridgeError> + Send + Sync>;

    pub struct Rig {
        pub store: Arc<Store>,
        pub live: Arc<Live>,
        pub runtime: Arc<RuntimeManager>,
        pub sent: Arc<Mutex<Vec<Sent>>>,
        answers: Arc<Mutex<HashMap<String, Answer>>>,
    }

    pub fn page(origin: &str) -> Value {
        json!({
            "origin": origin,
            "url": format!("{origin}/login"),
            "target": "a".repeat(64),
            "controls": [{ "role": "textbox", "name": "Email" }]
        })
    }

    impl Rig {
        pub fn new(origin: &str) -> Rig {
            let store = Arc::new(Store::open_in_memory().unwrap());
            seed(&store);
            let live = Arc::new(Live::default());
            let runtime = RuntimeManager::new(live.clone());
            runtime.force_ready_for_test();
            let sent: Arc<Mutex<Vec<Sent>>> = Arc::default();
            let answers: Arc<Mutex<HashMap<String, Answer>>> = Arc::default();
            let origin = origin.to_string();
            {
                let sent = sent.clone();
                let answers = answers.clone();
                runtime.script_browser_for_test(Arc::new(move |method, input, bytes| {
                    sent.lock().unwrap().push(Sent {
                        method: method.to_string(),
                        input: input.clone(),
                        bytes: bytes.map(<[u8]>::to_vec),
                    });
                    if let Some(answer) = answers.lock().unwrap().get(method) {
                        return answer(input, bytes);
                    }
                    Ok(match method {
                        "currentPage" => page(&origin),
                        "hello" => json!({
                            "protocol": crate::runtime::browser_bridge::image_number()
                        }),
                        "injectCredentials" => json!({ "status": "submitted" }),
                        "upload" => json!({ "url": format!("{origin}/done") }),
                        _ => Value::Null,
                    })
                }));
            }
            Rig {
                store,
                live,
                runtime,
                sent,
                answers,
            }
        }

        pub fn answer(
            &self,
            method: &str,
            answer: impl Fn(&Value, Option<&[u8]>) -> Result<Value, BridgeError> + Send + Sync + 'static,
        ) {
            self.answers
                .lock()
                .unwrap()
                .insert(method.to_string(), Box::new(answer));
        }

        pub fn count(&self, method: &str) -> usize {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .filter(|sent| sent.method == method)
                .count()
        }

        pub fn inputs(&self, method: &str) -> Vec<Value> {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .filter(|sent| sent.method == method)
                .map(|sent| sent.input.clone())
                .collect()
        }

        pub fn turn(&self, thread: &str, extra: Value) -> String {
            let id = crate::util::uuid();
            let mut turn = json!({
                "id": id,
                "threadId": thread,
                "botId": "main",
                "status": "running",
                "source": "user",
                "sessionId": thread,
                "createdAt": crate::util::iso_now()
            });
            crate::db::merge(&mut turn, &extra);
            self.store.put("turns", &id, &turn).unwrap();
            id
        }

        pub fn post(&self, path: &str, body: Value) -> Reply {
            self.request("POST", path, &HashMap::new(), body)
        }

        pub fn get(&self, path: &str, query: &[(&str, &str)]) -> Reply {
            let query = query
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            self.request("GET", path, &query, Value::Null)
        }

        fn request(
            &self,
            method: &str,
            path: &str,
            query: &HashMap<String, String>,
            body: Value,
        ) -> Reply {
            dispatch(&Ctx {
                method,
                path,
                query,
                body,
                body_bytes: &[],
                content_type: "application/json",
                store: &self.store,
                live: &self.live,
                runtime: &self.runtime,
                owner: crate::api::OWNER,
            })
        }

        pub fn everything(&self, collections: &[&str]) -> String {
            collections
                .iter()
                .map(|name| {
                    format!(
                        "{name}: {}",
                        serde_json::to_string(&self.store.all(name)).unwrap()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
    }
}
