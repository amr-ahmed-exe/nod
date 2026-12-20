use super::commands::{self, Command};
use super::split::split_reply;
use super::*;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

const LONGEST_TURN: StdDuration = StdDuration::from_secs(6 * 60 * 60);
const POLL: StdDuration = StdDuration::from_millis(250);
const TYPING_EVERY: u32 = 16;
const TYPING_FOR: u32 = 1_200;
const MOST_PARTS: usize = 6;
const RESUME_MINUTES: i64 = 30;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Message,
    Choice { number: usize },
}

struct Job {
    store: Arc<Store>,
    live: Arc<Live>,
    inbound: Inbound,
    kind: Kind,
}

#[derive(Default)]
struct Line {
    jobs: VecDeque<Job>,
    #[cfg(not(test))]
    running: bool,
}

fn lines() -> &'static Mutex<HashMap<usize, Arc<Mutex<Line>>>> {
    static LINES: OnceLock<Mutex<HashMap<usize, Arc<Mutex<Line>>>>> = OnceLock::new();
    LINES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn line_of(store: &Arc<Store>) -> Arc<Mutex<Line>> {
    let key = Arc::as_ptr(store) as usize;
    let mut all = lines()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(all.entry(key).or_default())
}

fn locked(line: &Mutex<Line>) -> std::sync::MutexGuard<'_, Line> {
    line.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn submit(store: &Arc<Store>, live: &Arc<Live>, inbound: Inbound, kind: Kind) {
    let line = line_of(store);
    locked(&line).jobs.push_back(Job {
        store: Arc::clone(store),
        live: Arc::clone(live),
        inbound,
        kind,
    });
    #[cfg(not(test))]
    if !std::mem::replace(&mut locked(&line).running, true) {
        thread::spawn(move || work(&line));
    }
}

#[cfg(not(test))]
fn work(line: &Mutex<Line>) {
    loop {
        let job = {
            let mut state = locked(line);
            match state.jobs.pop_front() {
                Some(job) => job,
                None => {
                    state.running = false;
                    return;
                }
            }
        };
        run(job);
    }
}

#[cfg(test)]
pub(super) fn drain(store: &Arc<Store>) {
    let line = line_of(store);
    loop {
        let job = locked(&line).jobs.pop_front();
        match job {
            Some(job) => run(job),
            None => return,
        }
    }
}

pub(super) fn drop_waiting(store: &Arc<Store>) -> usize {
    let line = line_of(store);
    let dropped: Vec<Job> = locked(&line).jobs.drain(..).collect();
    for job in &dropped {
        settle_inbound(store, &job.inbound.source_id, "cancelled");
    }
    dropped.len()
}

pub(super) fn accept(store: &Arc<Store>, live: &Arc<Live>, doc: &Value, inbound: &Inbound) {
    let handle = doc_text(doc, "accountHandle");
    if let Some(command) = commands::parse(inbound, &handle) {
        command_reply(store, live, command, inbound);
        settle_inbound(store, &inbound.source_id, "submitted");
        return;
    }
    if !inbound.forwarded
        && let Some(reply) =
            answer_approval_text(store, live, &inbound.text, inbound.reply_to.as_deref())
    {
        send_reply(store, live, inbound, &reply);
        settle_inbound(store, &inbound.source_id, "submitted");
        return;
    }
    submit(store, live, inbound.clone(), Kind::Message);
}

fn command_reply(store: &Arc<Store>, live: &Arc<Live>, command: Command, inbound: &Inbound) {
    let text = match command {
        Command::Stop => commands::stop(store, live),
        Command::Tasks => commands::tasks(store),
        Command::Help => commands::help(store),
        Command::Clear => {
            drop_waiting(store);
            let sent = chat::send_from_phone(
                store,
                live,
                &chat::PhoneMessage {
                    id: &inbound_uuid(crate::api::OWNER, &inbound.source_id),
                    text: "/clear",
                    provider: &inbound.provider,
                    source_id: &inbound.source_id,
                    attachment_ids: &[],
                    forwarded: false,
                },
            );
            match sent {
                Ok(turn) => deliver_turn(store, live, inbound, &turn),
                Err(error) => notice(
                    store,
                    live,
                    inbound,
                    &owner_lang(store).say("chat.cannot_answer", &[("error", &error)]),
                ),
            }
            return;
        }
    };
    notice(store, live, inbound, &text);
}

fn limit_of(target: &Inbound) -> usize {
    if target.provider == "telegram" {
        TELEGRAM_LIMIT
    } else {
        WHATSAPP_LIMIT
    }
}

fn notice(store: &Arc<Store>, live: &Arc<Live>, target: &Inbound, text: &str) {
    let body = fit_reply(owner_lang(store), text, limit_of(target));
    if body.is_empty() {
        return;
    }
    let id = uuid();
    let queued = QueuedReply {
        text: &body,
        keyboard: &Value::Null,
        approval_id: None,
        card_id: None,
        existing_message: Some(&id),
        dispatch: "inline",
    };
    if let Some(row) = queue_outbound(store, target, &queued) {
        deliver_outbox(store, live, &row);
    }
}

fn run(job: Job) {
    let Job {
        store,
        live,
        inbound,
        kind,
    } = job;
    match kind {
        Kind::Message => {
            let waiting = store
                .get(INBOX, &inbound.source_id)
                .is_some_and(|row| pointer_text(&row, "/state") == RECEIVED);
            if waiting {
                message(&store, &live, &inbound);
            }
        }
        Kind::Choice { number } => {
            if let Some(turn) =
                chat::accept_channel_reply(&store, &live, &number.to_string(), &inbound.provider)
            {
                deliver_turn(&store, &live, &inbound, &turn);
            }
        }
    }
}

fn message(store: &Arc<Store>, live: &Arc<Live>, inbound: &Inbound) {
    let Some(doc) = config(store, &inbound.provider).filter(enabled) else {
        settle_inbound(store, &inbound.source_id, "interrupted");
        return;
    };
    let lang = owner_lang(store);
    let pictures = inbound_pictures(store, &doc, inbound, lang);
    if inbound.text.trim().is_empty() && pictures.ids.is_empty() && !inbound.attachments.is_empty()
    {
        let text = if pictures.failures.is_empty() {
            media_note(lang, inbound)
        } else {
            pictures.failures.join(" ")
        };
        notice(store, live, inbound, &text);
        settle_inbound(store, &inbound.source_id, "submitted");
        return;
    }
    if !inbound.forwarded
        && inbound.attachments.is_empty()
        && let Some(turn) =
            chat::accept_channel_reply(store, live, &inbound.text, &inbound.provider)
    {
        deliver_turn(store, live, inbound, &turn);
        settle_inbound(store, &inbound.source_id, "submitted");
        return;
    }
    let mut body = vec![inbound.text.clone()];
    body.extend(pictures.failures.iter().map(|line| format!("[{line}]")));
    let sent = chat::send_from_phone(
        store,
        live,
        &chat::PhoneMessage {
            id: &inbound_uuid(crate::api::OWNER, &inbound.source_id),
            text: body.join("\n").trim(),
            provider: &inbound.provider,
            source_id: &inbound.source_id,
            attachment_ids: &pictures.ids,
            forwarded: inbound.forwarded,
        },
    );
    match sent {
        Ok(turn) => deliver_turn(store, live, inbound, &turn),
        Err(error) => notice(
            store,
            live,
            inbound,
            &lang.say("chat.cannot_answer", &[("error", &error)]),
        ),
    }
    settle_inbound(store, &inbound.source_id, "submitted");
}

fn finished(turn: &Value) -> bool {
    !matches!(pointer_text(turn, "/status").as_str(), "queued" | "running")
}

fn wait_for_turn(store: &Store, turn_id: &str, mut still_working: impl FnMut()) -> Option<Value> {
    let started = std::time::Instant::now();
    loop {
        let turn = store.get("turns", turn_id)?;
        if finished(&turn) {
            return Some(turn);
        }
        if started.elapsed() > LONGEST_TURN {
            return None;
        }
        still_working();
        thread::sleep(POLL);
    }
}

fn replies_of(store: &Store, thread: &str, turn_id: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = store
        .newest_in_thread("messages", thread, 30)
        .into_iter()
        .filter(|message| {
            pointer_text(message, "/role") == "assistant"
                && pointer_text(message, "/turnId") == turn_id
                && pointer_text(message, "/approvalId").is_empty()
        })
        .collect();
    rows.reverse();
    rows
}

pub(super) fn deliver_turn(store: &Arc<Store>, live: &Arc<Live>, target: &Inbound, turn_id: &str) {
    let mut waited = 0u32;
    let turn = wait_for_turn(store, turn_id, || {
        waited += 1;
        if target.provider == "telegram" && waited % TYPING_EVERY == 1 && waited < TYPING_FOR {
            typing(store, target);
        }
    });
    let Some(turn) = turn else {
        return;
    };
    let thread = pointer_text(&turn, "/threadId");
    let replies = replies_of(store, &thread, turn_id);
    if replies.is_empty() {
        if pointer_text(&turn, "/status") == "failed" {
            let error = channel_text(&pointer_text(&turn, "/error")).text;
            notice(
                store,
                live,
                target,
                &owner_lang(store).say("chat.cannot_answer", &[("error", &error)]),
            );
        }
        return;
    }
    for (index, reply) in replies.iter().enumerate() {
        let id = pointer_text(reply, "/id");
        if let Err(error) = store.patch("messages", &id, &json!({ "channel": target.provider })) {
            eprintln!("[Channels] Could not mark a reply with where it was sent: {error}");
        }
        deliver_message(
            store,
            live,
            target,
            &thread,
            reply,
            index + 1 == replies.len(),
        );
    }
}

fn parts_of(store: &Store, target: &Inbound, reply: &Value) -> Vec<String> {
    let lang = owner_lang(store);
    let limit = limit_of(target);
    let raw = pointer_text(reply, "/text");
    let failure = pointer_text(reply, "/streamId").starts_with("model-failure:");
    let mut text = if failure {
        channel_text(&raw).text
    } else {
        safe_reply_text(store, &raw)
    };
    let has_files = reply
        .get("attachments")
        .and_then(Value::as_array)
        .is_some_and(|files| !files.is_empty());
    if has_files {
        let note = lang.say("phone.open_for_file", &[]);
        if !text.contains(&note) {
            text = format!("{text}\n\n{note}").trim().to_string();
        }
    }
    let mut parts = split_reply(&text, limit);
    if parts.len() > MOST_PARTS {
        let rest = parts.split_off(MOST_PARTS - 1).join("\n\n");
        parts.push(fit_reply(lang, &rest, limit));
    }
    parts
}

fn deliver_message(
    store: &Arc<Store>,
    live: &Arc<Live>,
    target: &Inbound,
    thread: &str,
    reply: &Value,
    last: bool,
) {
    let id = pointer_text(reply, "/id");
    let limit = limit_of(target);
    let mut parts = parts_of(store, target, reply);
    let extras = reply_extras(store, last.then_some(thread), target.provider == "telegram");
    let extra_text = fit_reply(owner_lang(store), &extras.text, limit - REPLY_ROOM);
    let attach_extras = !extra_text.is_empty();
    if attach_extras {
        match parts.last_mut() {
            Some(tail)
                if tail.encode_utf16().count() + 2 + extra_text.encode_utf16().count() <= limit =>
            {
                tail.push_str("\n\n");
                tail.push_str(&extra_text);
            }
            _ => parts.push(extra_text),
        }
    }
    if parts.is_empty() {
        return;
    }
    if target.provider == "telegram" {
        typing(store, target);
    }
    let count = parts.len();
    let mut rows: Vec<String> = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let closing = attach_extras && index + 1 == count;
        let queued = QueuedReply {
            text: part,
            keyboard: if closing {
                &extras.keyboard
            } else {
                &Value::Null
            },
            approval_id: if closing {
                extras.approval_id.as_deref()
            } else {
                None
            },
            card_id: if closing {
                extras.card_id.as_deref()
            } else {
                None
            },
            existing_message: Some(&id),
            dispatch: "inline",
        };
        let after = rows.last().map(String::as_str);
        match queue_part(store, target, &queued, index, after) {
            Some(row) => rows.push(row),
            None => return,
        }
    }
    for row in &rows {
        if deliver_outbox(store, live, row).as_deref() != Some("sent") {
            wake_outbox();
            return;
        }
    }
}

pub(super) fn recover(store: &Arc<Store>, live: &Arc<Live>) {
    let mut rows = store.matching_field(INBOX, "state", &[RECEIVED.to_string()]);
    rows.sort_by_key(|row| (pointer_text(row, "/receivedAt"), pointer_text(row, "/id")));
    let oldest = iso(now() - Duration::minutes(RESUME_MINUTES));
    for row in rows {
        let id = pointer_text(&row, "/id");
        if pointer_text(&row, "/owner") != crate::api::OWNER {
            settle_inbound(store, &id, "interrupted");
            continue;
        }
        let started = store.exists("messages", &pointer_text(&row, "/message_id"));
        let fresh = pointer_text(&row, "/receivedAt") >= oldest;
        let channel_on =
            config(store, &pointer_text(&row, "/provider")).is_some_and(|doc| enabled(&doc));
        if !started && fresh && channel_on {
            submit(store, live, inbound_from_inbox(&row), Kind::Message);
            continue;
        }
        settle_inbound(store, &id, "interrupted");
        let quote = clip(&pointer_text(&row, "/text"), UNANSWERED_QUOTE_CHARS);
        let body = owner_lang(store).say("phone.unanswered", &[("quote", &quote)]);
        let queued = QueuedReply {
            text: &body,
            keyboard: &Value::Null,
            approval_id: None,
            card_id: None,
            existing_message: None,
            dispatch: "background",
        };
        queue_outbound(store, &inbound_from_inbox(&row), &queued);
    }
}
