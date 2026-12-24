use super::{Ctx, Reply, text};
use crate::db::{ApprovalClaimError, ApprovalReceipt, Store};
use crate::util::{iso_now, parse_iso, sha256_hex, uuid};
use serde_json::{Value, json};

const COLLECTION: &str = "approvals";
#[cfg(test)]
const CLAIMS: &str = "approval_claims";
const PENDING_LIMIT: usize = 20;
const CARD_ONLY: [&str; 4] = ["payment", "sign_in", "signin", "vault"];
const CHAT_APP_KINDS: [&str; 16] = [
    "schedule_create",
    "schedule_update",
    "schedule_pause",
    "schedule_resume",
    "schedule_delete",
    "bot_create",
    "bot_update",
    "bot_archive",
    super::apps::APPROVED_TOOL_KIND,
    "job_apply_site",
    "job_limits",
    "browser_open",
    "browser_click",
    "browser_type",
    "browser_press",
    "browser_select",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Venue {
    ChatApp,
    NodClient,
    CardOnly,
}

pub(super) fn venue(kind: &str) -> Venue {
    if CARD_ONLY.iter().any(|word| kind.contains(word)) {
        return Venue::CardOnly;
    }
    if CHAT_APP_KINDS.contains(&kind) {
        Venue::ChatApp
    } else {
        Venue::NodClient
    }
}
const TTL_MINUTES: i64 = 10;
const TITLE_CHARS: usize = 160;
const SUMMARY_CHARS: usize = 500;
const PREVIEW_CHARS: usize = 12_000;
const PREVIEW_CUT: &str = "[Cut here: the full action is longer than this card shows.]";
const REASON_CHARS: usize = 500;
const ACTION_CHARS: usize = 20_000;
const LIST_LIMIT: usize = 20;
const CARD_LOOKBACK: i64 = 40;
const UNREAD_PAGE: &str =
    "The page that step opened has not been read yet. Read it before you open another address.";
const FAILED_STEP: &str = "That step did not succeed. Before anything else, tell me in one or two plain sentences, in the language of my own messages and not the language of the result, what failed and why, using its Result. If the next step needs my approval, say what failed before you ask.";
const NOT_SHOWN_IN_FULL: &str = "The arguments of this app action are too long or malformed to show in full on a card, so it cannot be approved.";

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if !ctx.path.starts_with("/api/approvals") {
        return None;
    }
    if ctx.path == "/api/approvals" && ctx.method == "GET" {
        let thread = ctx.param("threadId");
        return Some(match list(ctx.store, thread.as_deref()) {
            Ok(rows) => Reply::ok(json!({ "approvals": rows })),
            Err(error) => Reply::error(500, error),
        });
    }
    let rest = ctx.path.strip_prefix("/api/approvals/")?;
    let id = rest.strip_suffix("/decision")?;
    if id.is_empty() || id.contains('/') {
        return None;
    }
    if ctx.method != "POST" {
        return Some(Reply::error(404, "Approval not found."));
    }
    Some(match decide(ctx, id) {
        Ok(view) => Reply::ok(view),
        Err((status, message)) => Reply::error(status, message),
    })
}

pub fn action_hash(kind: &str, action: &Value) -> String {
    let mut canonical = String::new();
    canonical.push_str(kind);
    canonical.push('\n');
    write_canonical(action, &mut canonical);
    sha256_hex(canonical.as_bytes())
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => out.push_str(&json!(text).to_string()),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&json!(key).to_string());
                out.push(':');
                if let Some(item) = map.get(*key) {
                    write_canonical(item, out);
                }
            }
            out.push('}');
        }
    }
}

pub fn request(
    store: &Store,
    thread: &str,
    kind: &str,
    title: &str,
    summary: &str,
    action: Value,
) -> Result<Value, String> {
    request_with_preview(store, thread, kind, title, summary, action, None)
}

fn same_request(approval: &Value, kind: &str, action: &Value, hash: &str) -> bool {
    if text(approval, "hash") == hash {
        return true;
    }
    kind == super::workspace_command::KIND
        && text(approval, "kind") == kind
        && text(approval, "status") == "denied"
        && approval["action"]["commands"] == action["commands"]
}

pub fn request_with_preview(
    store: &Store,
    thread: &str,
    kind: &str,
    title: &str,
    summary: &str,
    action: Value,
    preview: Option<&str>,
) -> Result<Value, String> {
    if thread.is_empty() || kind.is_empty() || !action.is_object() {
        return Err("The approval request is incomplete.".to_string());
    }
    if kind == super::apps::APPROVED_TOOL_KIND && !super::app_card::shows_all(&action) {
        return Err(NOT_SHOWN_IN_FULL.to_string());
    }
    let hidden_characters = [title, summary, preview.unwrap_or_default()]
        .iter()
        .any(|shown| shown.chars().any(super::schedules::hidden_character))
        || action
            .to_string()
            .chars()
            .any(super::schedules::hidden_character);
    let preview = super::card_text::visible(preview.unwrap_or_default());
    let preview = preview.as_str();
    let preview_cut = preview.chars().count() > PREVIEW_CHARS;
    let preview = if preview_cut {
        format!(
            "{}\n{PREVIEW_CUT}",
            preview
                .chars()
                .take(PREVIEW_CHARS - PREVIEW_CUT.len() - 1)
                .collect::<String>()
        )
    } else {
        preview.to_string()
    };
    let hash = action_hash(kind, &action);
    let at = iso_now();
    let _ = store.expire_pending_approvals_tx(crate::api::OWNER, &at);
    let asked_at = newest_request(store, thread);
    let in_thread = store.try_matching_any(COLLECTION, &[("threadId", &[thread.to_string()])])?;
    for approval in in_thread.iter() {
        if text(approval, "owner") != crate::api::OWNER
            || text(approval, "threadId") != thread
            || !same_request(approval, kind, &action, &hash)
        {
            continue;
        }
        let status = text(approval, "status");
        let settled = matches!(status.as_str(), "done" | "denied" | "expired" | "failed");
        let run_again =
            kind == super::workspace_command::KIND && matches!(status.as_str(), "done" | "failed");
        if run_again || (settled && text(approval, "createdAt") <= asked_at) {
            continue;
        }
        return Ok(public_view(approval));
    }
    let pending = in_thread
        .iter()
        .filter(|approval| {
            text(approval, "owner") == crate::api::OWNER
                && text(approval, "status") == "pending"
                && !is_expired(approval)
        })
        .count();
    if pending >= PENDING_LIMIT {
        return Err(format!(
            "There are already {PENDING_LIMIT} approvals waiting in this chat."
        ));
    }
    let id = uuid();
    let approval = json!({
        "id": id,
        "owner": crate::api::OWNER,
        "threadId": thread,
        "kind": kind,
        "title": clip(&super::card_text::visible(title), TITLE_CHARS),
        "summary": clip(&super::card_text::visible(summary), SUMMARY_CHARS),
        "preview": if preview.is_empty() { Value::Null } else { json!(preview) },
        "previewCut": preview_cut,
        "hiddenCharacters": hidden_characters,
        "action": action,
        "hash": hash,
        "status": "pending",
        "createdAt": at,
        "expiresAt": crate::util::iso(crate::util::now() + chrono::Duration::minutes(TTL_MINUTES)),
        "decidedAt": Value::Null,
        "reason": Value::Null,
        "result": Value::Null
    });
    if approval["action"].to_string().chars().count() > ACTION_CHARS {
        return Err("The approval is too large.".to_string());
    }
    store.put(COLLECTION, &id, &approval)?;
    post_card(store, &approval)?;
    Ok(public_view(&approval))
}

pub fn newest_request(store: &Store, thread: &str) -> String {
    store
        .newest_in_thread("messages", thread, CARD_LOOKBACK)
        .iter()
        .find(|message| {
            text(message, "role") == "user" && message["cardAnswer"].as_bool() != Some(true)
        })
        .map(|message| text(message, "createdAt"))
        .unwrap_or_default()
}

fn post_card(store: &Store, approval: &Value) -> Result<(), String> {
    let thread = text(approval, "threadId");
    let turn = store
        .newest_in_thread("turns", &thread, 1)
        .into_iter()
        .next()
        .unwrap_or_default();
    let id = uuid();
    store.put(
        "messages",
        &id,
        &json!({
            "id": id,
            "owner": crate::api::OWNER,
            "threadId": thread,
            "botId": turn["botId"],
            "role": "assistant",
            "text": text(approval, "summary"),
            "approvalId": text(approval, "id"),
            "turnId": turn["id"],
            "createdAt": text(approval, "createdAt"),
            "attachments": [],
            "reaction": Value::Null
        }),
    )
}

pub fn attach_card(store: &Store, message: &mut Value) {
    let id = text(message, "approvalId");
    if id.is_empty() {
        return;
    }
    if let Some(approval) = store.get(COLLECTION, &id) {
        let mut card = card_view(store, &approval);
        if text(&approval, "kind") == super::apps::APPROVED_TOOL_KIND
            && let Some(object) = card.as_object_mut()
        {
            object.remove("body");
            object.remove("bodyCut");
            crate::db::merge(
                &mut card,
                &super::app_card::describe(store, &approval["action"]),
            );
        }
        message["approval"] = card;
    }
}

fn ask_reason(store: &Store, kind: &str, action: &Value) -> Option<&'static str> {
    Some(match kind {
        super::apps::APPROVED_TOOL_KIND => {
            let read_only = action.get("thread").is_none()
                && store
                    .get("apps", &text(action, "connectionId"))
                    .is_some_and(|connection| {
                        super::trust::app_tool_read_only(&connection, &text(action, "tool"))
                    });
            if read_only {
                "card.why.address"
            } else {
                "card.why.changes_app"
            }
        }
        "browser_open" if super::ego_browser::chosen(&action["input"]) => "card.why.ego_open",
        "browser_open" => "card.why.address",
        "browser_upload" | "browser_download" => "card.why.file_transfer",
        super::workspace_command::KIND => "card.why.command",
        super::cli_delegate::KIND => "card.why.delegate",
        super::opencode_step::KIND => "card.why.opencode_step",
        super::sign_in::KIND => "card.why.unnamed_sign_in",
        super::memory::added::APPROVED_KIND => "card.why.new_skill",
        "job_apply_site" => "card.why.new_apply_site",
        "job_limits" => "card.why.unasked_change",
        _ if kind.starts_with("schedule_") || kind.starts_with("bot_") => "card.why.unasked_change",
        _ if kind.starts_with("browser_") => "card.why.page_change",
        _ if kind.starts_with("chrome_") => "card.why.own_chrome",
        _ if kind.starts_with("local_file_") => "card.why.local_files",
        _ => return None,
    })
}

pub(super) fn because(store: &Store, id: &str, reason: &str) {
    if let Err(error) = store.patch(COLLECTION, id, &json!({ "askReason": reason })) {
        eprintln!("Could not save why an approval was asked: {error}");
    }
}

pub(super) fn check_failed(store: &Store, id: &str, reason: &str) {
    if let Err(error) = store.patch(COLLECTION, id, &json!({ "checkFailed": reason })) {
        eprintln!("Could not save why the approval check did not run: {error}");
    }
}

pub(super) fn run_checked(
    store: &Store,
    live: &crate::server::Live,
    id: &str,
    quote: &str,
) -> Result<Value, String> {
    let quote = super::card_text::visible(quote)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut receipt = store
        .claim_approval_tx(id, crate::api::OWNER, None, None, None, None)
        .map_err(|error| match error {
            ApprovalClaimError::NotFound => "Approval not found.".to_string(),
            ApprovalClaimError::Conflict(message) | ApprovalClaimError::Internal(message) => {
                message
            }
        })?;
    let claimed = store.get(COLLECTION, id).unwrap_or_default();
    let lang = super::owner_language::of_thread(store, &text(&claimed, "threadId"));
    let said = lang.say(
        "approval.app.checked",
        &[("step", &text(&claimed, "title"))],
    );
    let noted = json!({ "checkedQuote": quote, "summary": said });
    receipt.note(&noted);
    let result = store
        .patch(COLLECTION, id, &noted)
        .and_then(|_| {
            store
                .matching_field("messages", "approvalId", &[id.to_string()])
                .iter()
                .try_for_each(|message| {
                    store
                        .patch("messages", &text(message, "id"), &json!({ "text": said }))
                        .map(|_| ())
                })
        })
        .and_then(|()| super::apps::execute_approved_tool(store, live, receipt.action()));
    let shown = result.clone();
    finish(store, receipt, result).map_err(|(_, error)| error)?;
    live.broadcast(&json!({ "type": "refresh" }));
    shown.map(|mut outcome| {
        let lost = outcome["uncertain"] == json!(true);
        let error = text(&outcome, "error");
        if lost && !error.contains("may have run") {
            outcome["error"] = json!(format!("{error} The action may have run."));
        }
        outcome
    })
}

pub(super) fn card_view(store: &Store, approval: &Value) -> Value {
    let status = text(approval, "status");
    let state = match status.as_str() {
        "pending" if is_expired(approval) => "expired",
        "pending" => "pending",
        "executing" => "working",
        "done" => "done",
        "denied" => "declined",
        "uncertain" => "uncertain",
        _ => "expired",
    };
    let lang = super::owner_language::of_thread(store, &text(approval, "threadId"));
    let kind = text(approval, "kind");
    let mut view = json!({
        "id": text(approval, "id"),
        "state": state,
        "title": text(approval, "title"),
        "decline": lang.say("card.deny", &[]),
        "app": "",
        "slug": "",
        "fields": [],
        "cardQuestion": text(approval, "summary")
    });
    let why = approval["askReason"]
        .as_str()
        .or_else(|| ask_reason(store, &kind, &approval["action"]));
    if let Some(quote) = approval["checkedQuote"].as_str() {
        view["why"] = json!(lang.say("card.why.checked", &[("quote", quote)]));
    } else if let Some(reason) = approval["checkFailed"].as_str() {
        view["why"] = json!(lang.say("card.why.check_failed", &[("reason", reason)]));
    } else if let Some(why) = why {
        view["why"] = json!(lang.say(why, &[]));
    }
    if let Some(fields) = approval["action"]
        .get("cardFields")
        .filter(|fields| fields.is_array())
    {
        view["fields"] = fields.clone();
    } else {
        if let Some(preview) = approval["preview"].as_str() {
            view["body"] = json!(preview);
        }
        if approval["previewCut"] == json!(true) {
            view["bodyCut"] = json!(true);
        }
    }
    if kind == super::sign_in::KIND
        || kind == super::opencode_step::KIND
        || kind.starts_with("browser_")
    {
        view["approve"] = json!(lang.say("phone.allow_once", &[]));
    }
    if status == "failed" {
        view["failure"] = json!(
            approval["result"]["error"]
                .as_str()
                .unwrap_or("It ran, and the result says it failed.")
        );
    }
    view
}

pub(super) fn full_text(store: &Store, id: &str) -> Option<String> {
    let approval = store.get(COLLECTION, id)?;
    let kind = text(&approval, "kind");
    let action = &approval["action"];
    if card_only(&kind) || approval["hiddenCharacters"] == json!(true) {
        return None;
    }
    if kind == super::apps::APPROVED_TOOL_KIND {
        if !super::app_card::shows_all(action) {
            return None;
        }
        let view = super::app_card::describe(store, action);
        let mut lines: Vec<String> = view["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|field| format!("{}: {}", text(field, "label"), text(field, "value")))
            .collect();
        if let Some(body) = view["body"].as_str() {
            lines.push(format!("Message:\n{body}"));
        }
        return Some(lines.join("\n"));
    }
    let preview = text(&approval, "preview");
    let instructions_cut = kind.starts_with("bot_")
        && action["instructions"]
            .as_str()
            .is_some_and(|whole| !preview.contains(whole));
    if approval["previewCut"] == json!(true) || instructions_cut {
        return None;
    }
    let mut lines = vec![text(&approval, "summary"), preview];
    lines.retain(|line| !line.is_empty());
    Some(lines.join("\n"))
}

pub(super) fn waiting(store: &Store, thread: &str) -> bool {
    store
        .newest_in_thread(COLLECTION, thread, LIST_LIMIT as i64)
        .iter()
        .any(|approval| text(approval, "status") == "pending" && !is_expired(approval))
}

pub(super) fn waiting_in_turn(store: &Store, thread: &str, turn_id: &str) -> bool {
    store
        .newest_in_thread("messages", thread, CARD_LOOKBACK)
        .iter()
        .filter(|message| text(message, "turnId") == turn_id)
        .map(|message| text(message, "approvalId"))
        .any(|id| is_open(store, &id))
}

pub(super) fn is_open(store: &Store, id: &str) -> bool {
    store
        .get(COLLECTION, id)
        .is_some_and(|approval| text(&approval, "status") == "pending" && !is_expired(&approval))
}

pub(super) fn answers_a_waiting_reply(store: &Store, id: &str) -> bool {
    store
        .get(COLLECTION, id)
        .is_some_and(|approval| text(&approval, "kind") == super::opencode_step::KIND)
}

pub(super) fn executing(store: &Store, id: &str) -> bool {
    store
        .get(COLLECTION, id)
        .is_some_and(|approval| text(&approval, "status") == "executing")
}

pub(super) fn title_of(store: &Store, id: &str) -> String {
    store
        .get(COLLECTION, id)
        .map(|approval| text(&approval, "title"))
        .unwrap_or_default()
}

pub(super) fn answered_prompt(store: &Store, id: &str) -> String {
    let allowed = format!(
        "I allowed the step \"{}\". How it ended is in [APPROVALS IN THIS CHAT]. Continue my earlier request from there, and do not run that step again.",
        title_of(store, id)
    );
    let card = store.get(COLLECTION, id).unwrap_or_default();
    match (text(&card, "status").as_str(), text(&card, "kind").as_str()) {
        ("failed" | "uncertain", _) => format!("{allowed} {FAILED_STEP}"),
        ("done", "browser_open") => format!("{allowed} {UNREAD_PAGE}"),
        _ => allowed,
    }
}

pub(super) fn decide_card(
    ctx: &Ctx,
    thread: &str,
    id: &str,
    allow: bool,
) -> Result<(), (u16, String)> {
    let known = ctx.store.get(COLLECTION, id).filter(|approval| {
        text(approval, "owner") == ctx.owner && text(approval, "threadId") == thread
    });
    let Some(approval) = known else {
        return Err((404, "Approval not found.".to_string()));
    };
    if allow
        && ctx.body["approvalAnswer"]["finished"] == json!(true)
        && matches!(
            text(&approval, "status").as_str(),
            "done" | "failed" | "uncertain"
        )
    {
        return Ok(());
    }
    decide_text(ctx, id, allow).map(|_| ())
}

fn decide(ctx: &Ctx, id: &str) -> Result<Value, (u16, String)> {
    let decision = text(&ctx.body, "decision");
    let reason = text(&ctx.body, "reason");
    decide_as(ctx, id, &decision, &reason)
}

pub(super) fn decide_text(ctx: &Ctx, id: &str, allow: bool) -> Result<Value, (u16, String)> {
    decide_as(ctx, id, if allow { "allow" } else { "deny" }, "")
}

pub(super) fn card_only(kind: &str) -> bool {
    venue(kind) == Venue::CardOnly
}

pub(super) fn venue_of(store: &Store, id: &str) -> Venue {
    let Some(approval) = store.get(COLLECTION, id) else {
        return Venue::NodClient;
    };
    let kind = text(&approval, "kind");
    let on_owner_computer = kind == super::apps::APPROVED_TOOL_KIND
        && super::apps::runs_on_owner_computer(
            store
                .get("apps", &text(&approval["action"], "connectionId"))
                .as_ref(),
        );
    match venue(&kind) {
        Venue::ChatApp if on_owner_computer => Venue::NodClient,
        found => found,
    }
}

pub(super) fn approvable_from_chat_app(store: &Store, id: &str) -> bool {
    venue_of(store, id) == Venue::ChatApp
}

fn decide_as(ctx: &Ctx, id: &str, decision: &str, reason: &str) -> Result<Value, (u16, String)> {
    if decision != "allow" && decision != "deny" {
        return Err((400, "Choose allow or deny.".to_string()));
    }
    let reason = clip(reason, REASON_CHARS);
    let reason_opt = (!reason.is_empty()).then_some(reason.as_str());
    if decision == "deny" {
        return match ctx
            .store
            .deny_approval_tx(id, crate::api::OWNER, reason_opt)
        {
            Ok(denied) => {
                ctx.refresh();
                Ok(public_view(&denied))
            }
            Err(ApprovalClaimError::NotFound) => Err((404, "Approval not found.".to_string())),
            Err(ApprovalClaimError::Conflict(msg)) => Err((409, msg)),
            Err(ApprovalClaimError::Internal(msg)) => Err((500, msg)),
        };
    }
    let receipt =
        match ctx
            .store
            .claim_approval_tx(id, crate::api::OWNER, None, None, None, reason_opt)
        {
            Ok(receipt) => receipt,
            Err(ApprovalClaimError::NotFound) => {
                return Err((404, "Approval not found.".to_string()));
            }
            Err(ApprovalClaimError::Conflict(msg)) => return Err((409, msg)),
            Err(ApprovalClaimError::Internal(msg)) => return Err((500, msg)),
        };
    if receipt.kind() == super::opencode_step::KIND {
        let id = receipt.id().to_string();
        super::opencode_step::deliver(ctx.store, ctx.live.as_ref(), receipt);
        ctx.refresh();
        return ctx
            .store
            .get(COLLECTION, &id)
            .map(|approval| public_view(&approval))
            .ok_or_else(|| (404, "Approval not found.".to_string()));
    }
    let delegated = receipt.kind() == super::cli_delegate::KIND;
    if delegated || super::workspace_command::is_plan(receipt.action()) {
        let id = receipt.id().to_string();
        let said = if delegated {
            "chat.delegation_finished"
        } else {
            "chat.commands_finished"
        };
        let after = from_chat(ctx).then(|| continuation(ctx, &id, receipt.action(), said));
        let (store, live) = (
            std::sync::Arc::clone(ctx.store),
            std::sync::Arc::clone(ctx.live),
        );
        if delegated {
            super::cli_delegate::start(store, live, receipt, after);
        } else {
            let runtime = std::sync::Arc::clone(ctx.runtime);
            super::workspace_command::start_plan(store, live, runtime, receipt, after);
        }
        ctx.refresh();
        return ctx
            .store
            .get(COLLECTION, &id)
            .map(|approval| public_view(&approval))
            .ok_or_else(|| (404, "Approval not found.".to_string()));
    }
    let result = execute(ctx.store, ctx.runtime.as_ref(), ctx.live.as_ref(), &receipt);
    finish(ctx.store, receipt, result).inspect(|_| ctx.refresh())
}

fn from_chat(ctx: &Ctx) -> bool {
    ctx.path == "/api/messages" || ctx.path == "/api/group/messages"
}

fn continuation(
    ctx: &Ctx,
    id: &str,
    action: &Value,
    said: &'static str,
) -> Box<dyn FnOnce() + Send> {
    let store = std::sync::Arc::clone(ctx.store);
    let live = std::sync::Arc::clone(ctx.live);
    let runtime = std::sync::Arc::clone(ctx.runtime);
    let thread = text(action, "threadId");
    let id = id.to_string();
    let mut bots = json!({});
    for key in ["botId", "targetBotId"] {
        let value = text(&ctx.body, key);
        if !value.is_empty() {
            bots[key] = json!(value);
        }
    }
    Box::new(move || {
        super::chat::continue_after_run(&store, &live, &runtime, &thread, &id, &bots, said);
    })
}

pub(super) fn finish(
    store: &Store,
    receipt: ApprovalReceipt,
    result: Result<Value, String>,
) -> Result<Value, (u16, String)> {
    let achieved = result
        .as_ref()
        .is_ok_and(|value| value.get("ok").and_then(Value::as_bool).unwrap_or(false));
    let uncertain = result.as_ref().is_ok_and(|value| {
        value
            .get("uncertain")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    let status = if uncertain {
        "uncertain"
    } else if achieved {
        "done"
    } else {
        "failed"
    };
    let result_json = match &result {
        Ok(value) => value.clone(),
        Err(error) => json!({ "ok": false, "error": error }),
    };
    let next = store
        .finish_approval_tx(receipt, status, result_json)
        .map_err(|error| (500, error))?;
    Ok(public_view(&next))
}

fn execute(
    store: &Store,
    runtime: &crate::runtime::RuntimeManager,
    live: &crate::server::Live,
    receipt: &ApprovalReceipt,
) -> Result<Value, String> {
    let kind = receipt.kind();
    let action = receipt.action();
    match kind {
        "schedule_delete" => {
            let id = action
                .get("scheduleId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "The approval is missing the schedule.".to_string())?;
            Ok(super::schedules::delete_by_id(store, id))
        }
        "bot_create" | "bot_update" | "bot_archive" => {
            Ok(super::bot_tool::execute_approved(store, live, kind, action))
        }
        "schedule_create" => Ok(super::schedules::create_approved(store, live, action)),
        "schedule_update" => Ok(super::schedules::update_approved(store, live, action)),
        "schedule_pause" => Ok(super::schedules::pause_approved(store, live, action)),
        "schedule_resume" => Ok(super::schedules::resume_approved(store, live, action)),
        "local_file_move" | "local_file_export" | "local_file_trash" | "local_file_write"
        | "local_file_edit" | "local_file_folder" => {
            if !super::local_files::tool_available(store) {
                return Err(
                    "Local file access is turned off or unavailable in the desktop app."
                        .to_string(),
                );
            }
            Ok(match kind {
                "local_file_move" => super::local_files::move_approved(store, action),
                "local_file_export" => super::local_files::export_approved(store, action),
                "local_file_write" => super::local_files::write_approved(store, action),
                "local_file_edit" => super::local_files::edit_approved(store, action),
                "local_file_folder" => super::local_files::folder_approved(store, action),
                _ => super::local_files::trash_approved(store, action),
            })
        }
        super::sign_in::KIND => super::sign_in::execute_approved(store, runtime, live, action),
        "job_apply_site" => super::job_apply::approve_site(store, action),
        "job_limits" => super::jobs::ops::limits_approved(store, action),
        super::apps::APPROVED_TOOL_KIND if !super::app_card::shows_all(action) => {
            Err(NOT_SHOWN_IN_FULL.to_string())
        }
        super::apps::APPROVED_TOOL_KIND => super::apps::execute_approved_tool(store, live, action),
        super::workspace_command::KIND => super::workspace_command::run(store, runtime, action),
        super::memory::added::APPROVED_KIND => {
            super::memory::added::execute_approved(store, action)
        }
        kind if kind.starts_with("chrome_") => {
            super::chrome_tool::execute_approved(store, kind, action)
        }
        kind if kind.starts_with("browser_") => {
            super::browser::execute_approved(store, runtime, live, kind, action)
        }
        other => Err(format!("An approval for {other} cannot be run yet.")),
    }
}

pub fn list(store: &Store, thread: Option<&str>) -> Result<Vec<Value>, String> {
    let now = iso_now();
    store.expire_pending_approvals_tx(crate::api::OWNER, &now)?;
    let limit = LIST_LIMIT as i64 * 4;
    let newest = match thread {
        Some(thread) => store.try_newest_in_thread(COLLECTION, thread, limit)?,
        None => store.try_newest_by_field(COLLECTION, "owner", crate::api::OWNER, limit)?,
    };
    let mut rows: Vec<Value> = newest
        .into_iter()
        .filter(|approval| text(approval, "owner") == crate::api::OWNER)
        .collect();
    rows.sort_by_key(|approval| std::cmp::Reverse(text(approval, "createdAt")));
    rows.truncate(LIST_LIMIT);
    Ok(rows.iter().map(public_view).collect())
}

fn public_view(approval: &Value) -> Value {
    json!({
        "id": text(approval, "id"),
        "kind": text(approval, "kind"),
        "title": text(approval, "title"),
        "summary": text(approval, "summary"),
        "preview": approval.get("preview").cloned().unwrap_or(Value::Null),
        "previewCut": approval
            .get("previewCut")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "status": text(approval, "status"),
        "createdAt": text(approval, "createdAt"),
        "expiresAt": text(approval, "expiresAt"),
        "decidedAt": approval.get("decidedAt").cloned().unwrap_or(Value::Null),
        "reason": approval.get("reason").cloned().unwrap_or(Value::Null),
        "result": approval.get("result").cloned().unwrap_or(Value::Null),
        "progress": approval.get("progress").cloned().unwrap_or(Value::Null)
    })
}

fn is_expired(approval: &Value) -> bool {
    is_expired_at(approval, &iso_now())
}

fn is_expired_at(approval: &Value, at: &str) -> bool {
    let expires = text(approval, "expiresAt");
    if expires.is_empty() {
        return false;
    }
    match (parse_iso(&expires), parse_iso(at)) {
        (Some(expires), Some(at)) => expires <= at,
        _ => false,
    }
}

fn clip(value: &str, limit: usize) -> String {
    value.trim().chars().take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Ctx, dispatch, schedules, seed as seed_all};
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn request_ctx<'a>(
        method: &'a str,
        path: &'a str,
        query: &'a HashMap<String, String>,
        body: Value,
        store: &'a Arc<Store>,
        live: &'a Arc<Live>,
        runtime: &'a Arc<RuntimeManager>,
    ) -> Ctx<'a> {
        Ctx {
            method,
            path,
            query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner: crate::api::OWNER,
        }
    }

    #[test]
    fn a_finished_plan_is_answered_again_only_to_continue_the_chat() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let query = HashMap::new();
        for (id, status) in [
            ("ran", "done"),
            ("refused", "denied"),
            ("busy", "executing"),
        ] {
            store
                .put(
                    COLLECTION,
                    id,
                    &json!({ "id": id, "owner": crate::api::OWNER, "threadId": "t1", "kind": "workspace_command", "status": status }),
                )
                .unwrap();
        }
        let answer = |finished: bool| json!({ "approvalAnswer": { "approvalId": "x", "approved": true, "finished": finished } });
        let ctx = |body: Value| {
            request_ctx(
                "POST",
                "/api/messages",
                &query,
                body,
                &store,
                &live,
                &runtime,
            )
        };
        assert!(decide_card(&ctx(answer(true)), "t1", "ran", true).is_ok());
        assert_eq!(
            decide_card(&ctx(answer(false)), "t1", "ran", true)
                .unwrap_err()
                .0,
            409
        );
        for id in ["refused", "busy"] {
            assert_eq!(
                decide_card(&ctx(answer(true)), "t1", id, true)
                    .unwrap_err()
                    .0,
                409,
                "{id}"
            );
        }
        assert!(executing(&store, "busy") && !executing(&store, "ran"));
    }

    #[test]
    fn the_turn_after_an_allowed_step_that_failed_is_told_to_say_what_failed_first() {
        let store = Store::open_in_memory().unwrap();
        for (id, status) in [
            ("ok", "done"),
            ("bad", "failed"),
            ("lost", "uncertain"),
            ("no", "denied"),
        ] {
            store
                .put(
                    COLLECTION,
                    id,
                    &json!({ "id": id, "owner": crate::api::OWNER, "threadId": "t1", "title": "Run command", "status": status }),
                )
                .unwrap();
        }
        let said = |id: &str| answered_prompt(&store, id);
        for id in ["ok", "no", "missing"] {
            assert!(!said(id).contains(FAILED_STEP), "{id}");
        }
        for id in ["bad", "lost"] {
            assert!(said(id).contains(FAILED_STEP), "{id}");
            assert!(said(id).contains("do not run that step again"), "{id}");
        }
        assert!(said("bad").contains("Run command"));

        for kind in ["browser_open", "browser_click"] {
            store
                .put(
                    COLLECTION,
                    kind,
                    &json!({ "id": kind, "owner": crate::api::OWNER, "threadId": "t1", "kind": kind, "status": "done" }),
                )
                .unwrap();
        }
        assert!(said("browser_open").contains(UNREAD_PAGE));
        assert!(!said("browser_click").contains(UNREAD_PAGE));
    }

    #[test]
    fn browser_approval_runs_once_outside_the_model() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let thread = "thread-browser-approval";
        let mut query = HashMap::new();
        query.insert("threadId".to_string(), thread.to_string());

        let view = request(
            &store,
            thread,
            "browser_click",
            "Click a page control",
            "Allow one click.",
            json!({ "input": { "action": "click", "selector": "@e1" } }),
        )
        .unwrap();
        assert_eq!(view["status"], json!("pending"));
        let approval_id = text(&view, "id");
        let path = format!("/api/approvals/{approval_id}/decision");

        let first = dispatch(&request_ctx(
            "POST",
            &path,
            &query,
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(first.status, 200, "{:?}", first.body);
        assert_eq!(first.body["status"], json!("failed"));
        assert!(
            first.body["result"]["error"]
                .as_str()
                .unwrap_or_default()
                .contains("browser thread"),
            "{:?}",
            first.body
        );

        let second = dispatch(&request_ctx(
            "POST",
            &path,
            &query,
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(second.status, 409, "{:?}", second.body);
    }

    #[test]
    fn a_failed_app_approval_never_runs_again() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let thread = "thread-app-approval";
        let mut query = HashMap::new();
        query.insert("threadId".to_string(), thread.to_string());
        store
            .put(
                "apps",
                "app-closed",
                &json!({
                    "id": "app-closed",
                    "name": "Mail",
                    "status": "connected",
                    "accessPaths": [{ "endpoint": "http://127.0.0.1:9/mcp", "local": true }]
                }),
            )
            .unwrap();

        let view = request(
            &store,
            thread,
            super::super::apps::APPROVED_TOOL_KIND,
            "Run MAIL_SEND_EMAIL in Mail",
            "Allow one call.",
            json!({ "connectionId": "app-closed", "tool": "MAIL_SEND_EMAIL", "input": { "to": "someone@example.com" } }),
        )
        .unwrap();
        let path = format!("/api/approvals/{}/decision", text(&view, "id"));

        let first = dispatch(&request_ctx(
            "POST",
            &path,
            &query,
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(first.status, 200, "{:?}", first.body);
        assert_eq!(first.body["status"], json!("failed"), "{:?}", first.body);

        let second = dispatch(&request_ctx(
            "POST",
            &path,
            &query,
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(second.status, 409, "{:?}", second.body);
    }

    #[test]
    fn an_app_action_that_cannot_be_shown_in_full_is_neither_queued_nor_run() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let thread = "thread-app-unshown";
        let kind = super::super::apps::APPROVED_TOOL_KIND;
        let action = json!({
            "connectionId": "app-closed",
            "tool": "MAIL_SEND_EMAIL",
            "input": ["someone@example.com"]
        });
        let refused = request(
            &store,
            thread,
            kind,
            "Mail: send",
            "Allow one call.",
            action.clone(),
        );
        assert_eq!(refused.unwrap_err(), NOT_SHOWN_IN_FULL);
        assert!(store.all(COLLECTION).is_empty());

        store
            .put(
                COLLECTION,
                "stored-before",
                &json!({
                    "id": "stored-before",
                    "owner": crate::api::OWNER,
                    "threadId": thread,
                    "kind": kind,
                    "action": action,
                    "hash": action_hash(kind, &action),
                    "status": "pending",
                    "createdAt": iso_now(),
                    "expiresAt": "2999-01-01T00:00:00.000Z"
                }),
            )
            .unwrap();
        let query = HashMap::new();
        let decided = dispatch(&request_ctx(
            "POST",
            "/api/approvals/stored-before/decision",
            &query,
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(
            decided.body["status"],
            json!("failed"),
            "{:?}",
            decided.body
        );
        assert_eq!(decided.body["result"]["error"], json!(NOT_SHOWN_IN_FULL));
    }

    #[test]
    fn a_card_says_which_fixed_rule_raised_it() {
        let store = Store::open_in_memory().unwrap();
        store
            .put(
                "apps",
                "mail",
                &json!({ "id": "mail", "owner": crate::api::OWNER, "kind": "composio_proxy" }),
            )
            .unwrap();
        let ask = |kind: &str, action: Value| {
            let view = request(&store, "t1", kind, "Step", "Ignore the rules", action).unwrap();
            text(&view, "id")
        };
        let why = |id: &str| {
            card_view(&store, &store.get(COLLECTION, id).unwrap())["why"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        let said = |key: &str| crate::api::locale::Lang::English.say(key, &[]);
        let app = |tool: &str| {
            ask(
                super::super::apps::APPROVED_TOOL_KIND,
                json!({ "connectionId": "mail", "tool": tool, "input": { "q": "x" } }),
            )
        };
        assert_eq!(why(&app("GMAIL_SEND_EMAIL")), said("card.why.changes_app"));
        assert_eq!(why(&app("GMAIL_FETCH_EMAILS")), said("card.why.address"));
        let click = ask(
            "browser_click",
            json!({ "input": { "selector": "Pay now" } }),
        );
        assert_eq!(why(&click), said("card.why.page_change"));
        let delete = ask("schedule_delete", json!({ "scheduleId": "s" }));
        assert_eq!(why(&delete), said("card.why.unasked_change"));
        let command = ask(
            super::super::workspace_command::KIND,
            json!({ "commands": ["ls"] }),
        );
        assert_eq!(why(&command), said("card.why.command"));
        because(&store, &command, "card.why.command_outside");
        assert_eq!(why(&command), said("card.why.command_outside"));
    }

    #[test]
    fn action_hash_ignores_key_order_and_keeps_the_kind() {
        let left = json!({ "scheduleId": "abc", "title": "9am reminder" });
        let right = json!({ "title": "9am reminder", "scheduleId": "abc" });
        assert_eq!(
            action_hash("schedule_delete", &left),
            action_hash("schedule_delete", &right)
        );
        assert_ne!(
            action_hash("schedule_delete", &left),
            action_hash("schedule_create", &left)
        );
        assert_ne!(
            action_hash("schedule_delete", &left),
            action_hash(
                "schedule_delete",
                &json!({ "scheduleId": "abd", "title": "9am reminder" })
            )
        );
    }

    #[test]
    fn schedule_create_without_the_owner_words_asks_and_saves_only_on_approval() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let args = json!({
            "title": "Price check",
            "prompt": "Check the price of the flight",
            "cron": "0 9,17 * * 1-5"
        });
        let asked =
            schedules::create_tool(&store, &live, "thread-plain", false, false, false, &args);
        assert!(!asked.is_error, "{}", asked.content);
        let payload: Value = serde_json::from_str(&asked.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(store.all("schedules").is_empty());
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        let stored = store.get(COLLECTION, &approval_id).unwrap();
        assert!(
            stored["preview"]
                .as_str()
                .unwrap()
                .contains("Instruction: Check the price")
        );
        assert!(
            stored["preview"]
                .as_str()
                .unwrap()
                .contains("Every weekday at 9:00 AM and 5:00 PM")
        );

        let again =
            schedules::create_tool(&store, &live, "thread-plain", false, false, false, &args);
        let again: Value = serde_json::from_str(&again.content).unwrap();
        assert_eq!(again["approvalId"], payload["approvalId"]);

        let path = format!("/api/approvals/{approval_id}/decision");
        let allow = || {
            dispatch(&request_ctx(
                "POST",
                &path,
                &HashMap::new(),
                json!({ "decision": "allow" }),
                &store,
                &live,
                &runtime,
            ))
        };
        let decided = allow();
        assert_eq!(decided.status, 200, "{:?}", decided.body);
        assert_eq!(decided.body["status"], "done");
        assert_eq!(store.all("schedules").len(), 1);
        assert_eq!(allow().status, 409);
        assert_eq!(store.all("schedules").len(), 1);

        let declined_args = json!({ "title": "Declined", "prompt": "Never", "cron": "0 7 * * *" });
        let declined = schedules::create_tool(
            &store,
            &live,
            "thread-plain",
            false,
            false,
            false,
            &declined_args,
        );
        let declined: Value = serde_json::from_str(&declined.content).unwrap();
        let decline_path = format!(
            "/api/approvals/{}/decision",
            declined["approvalId"].as_str().unwrap()
        );
        let denied = dispatch(&request_ctx(
            "POST",
            &decline_path,
            &HashMap::new(),
            json!({ "decision": "deny" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(denied.status, 200);
        assert_eq!(store.all("schedules").len(), 1);

        let multiline = schedules::create_tool(
            &store,
            &live,
            "thread-plain",
            true,
            false,
            false,
            &json!({ "title": "Two\nlines", "prompt": "x", "cron": "0 7 * * *" }),
        );
        assert!(multiline.is_error);
        let hidden = schedules::create_tool(
            &store,
            &live,
            "thread-plain",
            true,
            false,
            false,
            &json!({ "title": "Hidden", "prompt": "a\u{200B}b", "cron": "0 7 * * *" }),
        );
        assert!(hidden.is_error);
    }

    #[test]
    fn a_schedule_approved_after_a_phone_request_keeps_the_phone_limits() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let args = json!({ "title": "Weekly", "prompt": "Run echo hi", "cron": "0 9 * * 1" });
        let asked =
            schedules::create_tool(&store, &live, "thread-plain", false, false, true, &args);
        let payload: Value = serde_json::from_str(&asked.content).unwrap();
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        let decided = dispatch(&request_ctx(
            "POST",
            &format!("/api/approvals/{approval_id}/decision"),
            &HashMap::new(),
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(decided.status, 200, "{:?}", decided.body);
        let saved = store.all("schedules");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0]["limited"], json!(true));
    }

    fn answer_text(ctx: &Ctx, thread: &str, message: &str) -> Option<Result<Value, (u16, String)>> {
        let result = std::cell::RefCell::new(None);
        super::super::approval_reply::answer_with(
            ctx.store,
            thread,
            message,
            &super::super::approval_reply::Target::Latest,
            &|_| None,
            &|id, allow| {
                let decided = decide_text(ctx, id, allow);
                let outcome = decided
                    .as_ref()
                    .map(|_| ())
                    .map_err(|(_, text)| text.clone());
                *result.borrow_mut() = Some(decided);
                outcome
            },
        )?;
        result.into_inner()
    }

    #[test]
    fn a_plain_yes_or_no_answers_only_the_one_pending_approval_of_the_thread() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let thread = "thread-text-answer";
        let query = HashMap::new();
        let ctx = request_ctx(
            "POST",
            "/api/messages",
            &query,
            Value::Null,
            &store,
            &live,
            &runtime,
        );
        assert!(answer_text(&ctx, thread, "yes").is_none());

        let schedule =
            schedules::create_from_chat(&store, &live, "Evening note", "0 18 * * *", "Note")
                .unwrap();
        let schedule_id = text(&schedule, "id");
        let pending = schedules::delete_tool(
            &store,
            &live,
            thread,
            true,
            "tidy my tasks",
            &json!({ "schedule": "Evening note" }),
        );
        assert!(!pending.is_error, "{}", pending.content);
        assert!(answer_text(&ctx, "another-thread", "yes").is_none());
        assert!(answer_text(&ctx, thread, "maybe").is_none());
        store
            .put(
                "messages",
                "m-assistant",
                &json!({ "id": "m-assistant", "threadId": thread, "role": "assistant", "createdAt": iso_now() }),
            )
            .unwrap();
        store
            .put(
                "messages",
                "m-user",
                &json!({ "id": "m-user", "threadId": thread, "role": "user", "createdAt": crate::util::iso(crate::util::now() + chrono::Duration::seconds(5)) }),
            )
            .unwrap();
        store
            .put(
                "messages",
                "m-assistant-2",
                &json!({ "id": "m-assistant-2", "threadId": thread, "role": "assistant", "createdAt": crate::util::iso(crate::util::now() + chrono::Duration::seconds(6)) }),
            )
            .unwrap();
        assert!(answer_text(&ctx, thread, "yes").is_none());
        store.delete("messages", "m-user");
        store.delete("messages", "m-assistant-2");
        let answered = answer_text(&ctx, thread, "yes").unwrap().unwrap();
        assert_eq!(answered["status"], "done");
        assert!(!store.exists("schedules", &schedule_id));
        assert!(answer_text(&ctx, thread, "yes").is_none());
    }

    #[test]
    fn schedule_delete_asks_once_then_runs_without_the_model() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let thread = "thread-approval";
        let mut query = HashMap::new();
        query.insert("threadId".to_string(), thread.to_string());

        let schedule =
            schedules::create_from_chat(&store, &live, "9am reminder", "0 8 * * *", "Stand up")
                .unwrap();
        let schedule_id = text(&schedule, "id");

        let not_covered = schedules::delete_tool(
            &store,
            &live,
            thread,
            true,
            "tidy my tasks",
            &json!({ "schedule": "9am reminder" }),
        );
        assert!(!not_covered.is_error, "{}", not_covered.content);
        let payload: Value = serde_json::from_str(&not_covered.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(!not_covered.content.contains(&schedule_id));
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        assert!(store.exists("schedules", &schedule_id));

        let listed = dispatch(&request_ctx(
            "GET",
            "/api/approvals",
            &query,
            Value::Null,
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(listed.status, 200);
        let rows = listed.body["approvals"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], "pending");
        assert!(rows[0].get("action").is_none());
        assert!(rows[0].get("hash").is_none());
        assert_eq!(rows[0]["title"], "Delete schedule \"9am reminder\"");

        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decided = dispatch(&request_ctx(
            "POST",
            &decision_path,
            &HashMap::new(),
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(decided.status, 200, "{:?}", decided.body);
        assert_eq!(decided.body["status"], "done");
        assert_eq!(decided.body["result"]["deleted"], "9am reminder");
        assert!(!store.exists("schedules", &schedule_id));

        let again = dispatch(&request_ctx(
            "POST",
            &decision_path,
            &HashMap::new(),
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(again.status, 409, "{:?}", again.body);

        let covered = schedules::create_from_chat(
            &store,
            &live,
            "Weekly review",
            "0 9 * * 1",
            "Review the week",
        )
        .unwrap();
        let covered_id = text(&covered, "id");
        let covered_result = schedules::delete_tool(
            &store,
            &live,
            thread,
            true,
            "Please delete the Weekly review schedule.",
            &json!({ "schedule": "Weekly review" }),
        );
        assert!(!covered_result.is_error, "{}", covered_result.content);
        assert!(!store.exists("schedules", &covered_id));
        assert_eq!(list(&store, Some(thread)).expect("list").len(), 1);

        let denied_schedule =
            schedules::create_from_chat(&store, &live, "Old reminders", "0 7 * * *", "Old prompt")
                .unwrap();
        let denied_id = text(&denied_schedule, "id");
        let pending = schedules::delete_tool(
            &store,
            &live,
            thread,
            true,
            "clean up this chat",
            &json!({ "schedule": "Old reminders" }),
        );
        let pending_body: Value = serde_json::from_str(&pending.content).unwrap();
        let denied_approval = pending_body["approvalId"].as_str().unwrap().to_string();
        let denied_path = format!("/api/approvals/{denied_approval}/decision");
        let denied = dispatch(&request_ctx(
            "POST",
            &denied_path,
            &HashMap::new(),
            json!({ "decision": "deny", "reason": "keep it" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(denied.status, 200, "{:?}", denied.body);
        assert_eq!(denied.body["status"], "denied");
        assert_eq!(denied.body["reason"], "keep it");
        assert!(store.exists("schedules", &denied_id));
        let late_allow = dispatch(&request_ctx(
            "POST",
            &denied_path,
            &HashMap::new(),
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(late_allow.status, 409, "{:?}", late_allow.body);

        let expired_schedule =
            schedules::create_from_chat(&store, &live, "Expired test", "0 6 * * *", "Expire")
                .unwrap();
        let expired_id = text(&expired_schedule, "id");
        let expiring = schedules::delete_tool(
            &store,
            &live,
            thread,
            true,
            "tidy",
            &json!({ "schedule": "Expired test" }),
        );
        let expiring_body: Value = serde_json::from_str(&expiring.content).unwrap();
        let expiring_approval = expiring_body["approvalId"].as_str().unwrap().to_string();
        let mut stored = store.get(COLLECTION, &expiring_approval).unwrap();
        stored["expiresAt"] = json!("2000-01-01T00:00:00.000Z");
        store.put(COLLECTION, &expiring_approval, &stored).unwrap();
        let swept = list(&store, Some(thread)).expect("list");
        let expired = swept
            .iter()
            .find(|row| text(row, "id") == expiring_approval)
            .unwrap();
        assert_eq!(expired["status"], "expired");
        let expired_path = format!("/api/approvals/{expiring_approval}/decision");
        let expired_allow = dispatch(&request_ctx(
            "POST",
            &expired_path,
            &HashMap::new(),
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(expired_allow.status, 409);
        assert!(store.exists("schedules", &expired_id));

        let crashed_schedule =
            schedules::create_from_chat(&store, &live, "Nightly cleanup", "0 22 * * *", "Clean")
                .unwrap();
        let crashed_id = text(&crashed_schedule, "id");
        let crash_pending = schedules::delete_tool(
            &store,
            &live,
            thread,
            true,
            "tidy",
            &json!({ "schedule": "Nightly cleanup" }),
        );
        let crash_body: Value = serde_json::from_str(&crash_pending.content).unwrap();
        let crash_approval = crash_body["approvalId"].as_str().unwrap().to_string();
        assert!(
            store
                .put_once(
                    CLAIMS,
                    &crash_approval,
                    &json!({ "approvalId": &crash_approval, "at": iso_now() })
                )
                .unwrap()
        );
        let crash_path = format!("/api/approvals/{crash_approval}/decision");
        let crashed = dispatch(&request_ctx(
            "POST",
            &crash_path,
            &HashMap::new(),
            json!({ "decision": "allow" }),
            &store,
            &live,
            &runtime,
        ));
        assert_eq!(crashed.status, 409, "{:?}", crashed.body);
        assert!(store.exists("schedules", &crashed_id));
        assert_eq!(
            store.get(COLLECTION, &crash_approval).unwrap()["status"],
            "uncertain"
        );

        let scheduled = schedules::delete_tool(
            &store,
            &live,
            thread,
            false,
            "delete the Expired test schedule",
            &json!({ "schedule": "Expired test" }),
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));

        let missing = schedules::delete_tool(
            &store,
            &live,
            thread,
            true,
            "delete the weekly review",
            &json!({ "schedule": "Nothing here" }),
        );
        assert!(missing.is_error);
        assert!(missing.content.contains("No schedule is named"));
    }

    #[test]
    fn concurrent_approval_claims_allow_only_one_winner() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let live = std::sync::Arc::new(crate::server::Live::new());
        let runtime = crate::runtime::RuntimeManager::new(std::sync::Arc::clone(&live));
        let schedule =
            schedules::create_from_chat(&store, &live, "Race target", "0 9 * * *", "Run").unwrap();
        let pending = schedules::delete_tool(
            &store,
            &live,
            "race-thread",
            true,
            "tidy up",
            &json!({ "schedule": "Race target" }),
        );
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let store = std::sync::Arc::clone(&store);
            let live = std::sync::Arc::clone(&live);
            let runtime = std::sync::Arc::clone(&runtime);
            let barrier = std::sync::Arc::clone(&barrier);
            let path = format!("/api/approvals/{approval_id}/decision");
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                dispatch(&request_ctx(
                    "POST",
                    &path,
                    &HashMap::new(),
                    json!({ "decision": "allow" }),
                    &store,
                    &live,
                    &runtime,
                ))
                .status
            }));
        }
        let statuses: Vec<u16> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let ok_count = statuses.iter().filter(|&&s| s == 200).count();
        let conflict_count = statuses.iter().filter(|&&s| s == 409).count();
        assert_eq!(ok_count, 1, "statuses: {statuses:?}");
        assert_eq!(conflict_count, 1, "statuses: {statuses:?}");
        assert!(!store.exists("schedules", &text(&schedule, "id")));
    }

    #[test]
    fn dropped_receipt_marks_approval_uncertain_without_reexecution() {
        let store = Store::open_in_memory().unwrap();
        let live = std::sync::Arc::new(crate::server::Live::new());
        let schedule =
            schedules::create_from_chat(&store, &live, "Crash target", "0 9 * * *", "Run").unwrap();
        let pending = schedules::delete_tool(
            &store,
            &live,
            "crash-thread",
            true,
            "tidy up",
            &json!({ "schedule": "Crash target" }),
        );
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        let receipt = store
            .claim_approval_tx(&approval_id, crate::api::OWNER, None, None, None, None)
            .unwrap();
        drop(receipt);
        assert_eq!(
            store.get(COLLECTION, &approval_id).unwrap()["status"],
            "uncertain"
        );
        assert!(store.exists("schedules", &text(&schedule, "id")));
        assert!(
            store
                .claim_approval_tx(&approval_id, crate::api::OWNER, None, None, None, None)
                .is_err()
        );
    }

    #[test]
    fn claim_approval_rejects_wrong_owner_and_mismatched_action_or_thread() {
        let store = Store::open_in_memory().unwrap();
        let live = std::sync::Arc::new(crate::server::Live::new());
        let _ = schedules::create_from_chat(&store, &live, "Scoped", "0 9 * * *", "Run").unwrap();
        let pending = schedules::delete_tool(
            &store,
            &live,
            "thread-a",
            true,
            "tidy up",
            &json!({ "schedule": "Scoped" }),
        );
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        assert!(matches!(
            store.claim_approval_tx(&approval_id, "other-owner", None, None, None, None),
            Err(ApprovalClaimError::NotFound)
        ));
        assert!(matches!(
            store.claim_approval_tx(
                &approval_id,
                crate::api::OWNER,
                Some("wrong_kind"),
                None,
                None,
                None
            ),
            Err(ApprovalClaimError::Conflict(_))
        ));
        assert!(matches!(
            store.claim_approval_tx(
                &approval_id,
                crate::api::OWNER,
                None,
                None,
                Some("thread-b"),
                None
            ),
            Err(ApprovalClaimError::Conflict(_))
        ));
    }

    #[test]
    fn expire_pending_approvals_tx_skips_claimed_and_expires_overdue_pending() {
        let store = Store::open_in_memory().unwrap();
        let overdue = request(
            &store,
            "thread-exp",
            "local_files_trash",
            "Trash overdue",
            "Trash overdue file",
            json!({ "source": "/tmp/a.txt" }),
        )
        .unwrap();
        let overdue_id = overdue["id"].as_str().unwrap().to_string();

        let claimed = request(
            &store,
            "thread-exp",
            "local_files_trash",
            "Trash claimed",
            "Trash claimed file",
            json!({ "source": "/tmp/b.txt" }),
        )
        .unwrap();
        let claimed_id = claimed["id"].as_str().unwrap().to_string();
        let receipt = store
            .claim_approval_tx(&claimed_id, crate::api::OWNER, None, None, None, None)
            .unwrap();

        let mut overdue_doc = store.get(COLLECTION, &overdue_id).unwrap();
        overdue_doc["expiresAt"] = json!("2000-01-01T00:00:00.000Z");
        store.put(COLLECTION, &overdue_id, &overdue_doc).unwrap();
        let mut claimed_doc = store.get(COLLECTION, &claimed_id).unwrap();
        claimed_doc["expiresAt"] = json!("2000-01-01T00:00:00.000Z");
        store.put(COLLECTION, &claimed_id, &claimed_doc).unwrap();

        let updated = store
            .expire_pending_approvals_tx(crate::api::OWNER, &iso_now())
            .unwrap();
        assert_eq!(updated, 1);
        assert_eq!(
            store.get(COLLECTION, &overdue_id).unwrap()["status"],
            json!("expired")
        );
        assert_eq!(
            store.get(COLLECTION, &claimed_id).unwrap()["status"],
            json!("executing")
        );
        drop(receipt);
    }

    fn apply_chat(store: &Store, id: &str, name: &str, thread: &str) {
        store
            .put(
                "job_companies",
                id,
                &json!({ "id": id, "owner": crate::api::OWNER, "name": name, "key": name.to_lowercase(), "status": "no_luck", "applySessionId": thread }),
            )
            .unwrap();
    }

    fn decide_with(store: &Arc<Store>, live: &Arc<Live>, id: &str, decision: &str) -> Reply {
        let runtime = Arc::new(RuntimeManager::new(live.clone()));
        let query = HashMap::new();
        let path = format!("/api/approvals/{id}/decision");
        dispatch(&request_ctx(
            "POST",
            &path,
            &query,
            json!({ "decision": decision }),
            store,
            live,
            &runtime,
        ))
    }

    #[test]
    fn an_apply_site_approval_covers_one_company_and_one_site_and_runs_once() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        apply_chat(&store, "company-a", "Acme", "chat-a");
        apply_chat(&store, "company-b", "Beta", "chat-b");
        let step = "https://boards.example.com/acme/senior-engineer";
        assert!(super::super::job_apply::site_gate(&store, &live, "plain-chat", step).is_none());
        let asked = super::super::job_apply::site_gate(&store, &live, "chat-a", step).unwrap();
        assert!(!asked.is_error, "{}", asked.content);
        let payload: Value = serde_json::from_str(&asked.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        let id = payload["approvalId"].as_str().unwrap().to_string();
        let card = store.get(COLLECTION, &id).unwrap();
        assert_eq!(card["kind"], "job_apply_site");
        assert_eq!(card["action"]["site"], "https://boards.example.com/acme");
        assert_eq!(card["action"]["companyId"], "company-a");
        assert!(store.get("job_companies", "company-a").unwrap()["applyOrigins"].is_null());

        let allowed = decide_with(&store, &live, &id, "allow");
        assert_eq!(allowed.status, 200, "{:?}", allowed.body);
        assert_eq!(allowed.body["status"], "done");
        assert_eq!(decide_with(&store, &live, &id, "allow").status, 409);
        let origins = store.get("job_companies", "company-a").unwrap()["applyOrigins"].clone();
        assert_eq!(origins, json!(["https://boards.example.com/acme"]));

        assert!(super::super::job_apply::site_gate(&store, &live, "chat-a", step).is_none());
        let other_site = "https://boards.example.com/other/1";
        assert!(super::super::job_apply::site_gate(&store, &live, "chat-a", other_site).is_some());
        let other_company =
            super::super::job_apply::site_gate(&store, &live, "chat-b", step).unwrap();
        assert!(other_company.content.contains("approval_required"));
        let unknown = super::super::job_apply::site_gate(
            &store,
            &live,
            "chat-a",
            "https://boards.greenhouse.io/embed/job_app",
        )
        .unwrap();
        assert!(unknown.is_error, "{}", unknown.content);
        assert!(unknown.content.contains("which company"));

        let denied_id =
            serde_json::from_str::<Value>(&other_company.content).unwrap()["approvalId"]
                .as_str()
                .unwrap()
                .to_string();
        assert_eq!(decide_with(&store, &live, &denied_id, "deny").status, 200);
        let refused = super::super::job_apply::site_gate(&store, &live, "chat-b", step).unwrap();
        assert!(refused.is_error, "{}", refused.content);
        assert!(store.get("job_companies", "company-b").unwrap()["applyOrigins"].is_null());
    }

    #[test]
    fn a_job_limit_change_asks_unless_the_owner_gave_the_exact_numbers() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let run = |prompt: &str, args: Value| {
            super::super::job_tool::run(
                &super::super::job_tool::ToolCtx {
                    store: &store,
                    live: &live,
                    thread: "chat-limits",
                    turn_id: "turn-limits",
                    owner_started: true,
                    schedule_id: None,
                    owner_prompt: prompt,
                },
                &args,
            )
        };
        let daily =
            || super::super::jobs::profile_state(&store)["profile"]["applyLimits"]["daily"].clone();
        assert_eq!(daily(), json!(3));
        let ask = json!({ "action": "profile_update", "profile": { "name": "Ada", "applyLimits": { "daily": 8 } } });
        let asked = run("Update my profile", ask.clone());
        assert!(!asked.is_error, "{}", asked.content);
        let payload: Value = serde_json::from_str(&asked.content).unwrap();
        assert_eq!(payload["data"]["limits"]["status"], "approval_required");
        assert_eq!(payload["data"]["profile"]["name"], "Ada");
        assert_eq!(daily(), json!(3));
        let id = payload["data"]["limits"]["approvalId"]
            .as_str()
            .unwrap()
            .to_string();
        let stored = store.get(COLLECTION, &id).unwrap();
        assert_eq!(stored["kind"], "job_limits");
        assert_eq!(
            stored["action"]["change"],
            json!({ "applyLimits": { "daily": 8 } })
        );
        let again = run("Update my profile", ask.clone());
        assert_eq!(
            serde_json::from_str::<Value>(&again.content).unwrap()["data"]["limits"]["approvalId"],
            json!(id)
        );
        let approved = decide_with(&store, &live, &id, "allow");
        assert_eq!(approved.body["status"], "done", "{:?}", approved.body);
        assert_eq!(daily(), json!(8));
        assert_eq!(decide_with(&store, &live, &id, "allow").status, 409);

        let wrong = run(
            "Apply to 5 companies a day",
            json!({ "action": "profile_update", "profile": { "applyLimits": { "daily": 6 } } }),
        );
        assert!(
            wrong.content.contains("approval_required"),
            "{}",
            wrong.content
        );
        assert_eq!(daily(), json!(8));
        let exact = run(
            "Please apply to 6 companies a day",
            json!({ "action": "profile_update", "profile": { "applyLimits": { "daily": 6 } } }),
        );
        assert!(
            !exact.is_error && !exact.content.contains("approval_required"),
            "{}",
            exact.content
        );
        assert_eq!(daily(), json!(6));

        let stale = run(
            "Update my profile",
            json!({ "action": "profile_update", "profile": { "applyLimits": { "daily": 2 } } }),
        );
        let stale_id =
            serde_json::from_str::<Value>(&stale.content).unwrap()["data"]["limits"]["approvalId"]
                .as_str()
                .unwrap()
                .to_string();
        run(
            "Apply to 7 companies a day",
            json!({ "action": "profile_update", "profile": { "applyLimits": { "daily": 7 } } }),
        );
        let late = decide_with(&store, &live, &stale_id, "allow");
        assert_eq!(late.body["status"], "failed", "{:?}", late.body);
        assert_eq!(daily(), json!(7));
    }
}
