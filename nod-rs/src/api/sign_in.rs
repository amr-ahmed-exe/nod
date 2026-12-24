use super::browser::{
    ACTION_TIMEOUT, READING_TIMEOUT, bridge_tool_failure, tool_failure, value_text,
};
use super::browser_texts as texts;
use super::owner_language;
use super::trust::{Gate, TrustCheckInput, TrustGuard, owner_names_site, sign_in_gate};
use super::vault::{self, SavedLogin, SecretLogin};
use super::{bots, text};
use crate::db::Store;
use crate::llm::{ToolExecResult, ToolSpec};
use crate::runtime::{BrowserEntryCheck, RuntimeManager};
use crate::server::Live;
use serde_json::{Value, json};

pub const KIND: &str = "vault_sign_in";
const SELECTOR_CHARS: usize = 500;
const MAX_CODE_FIELDS: usize = 100;
const HIDDEN: &str = "[hidden]";
const ASK_NOTE: &str = "The owner sees a card naming the site and the saved login. Nod types the saved details into the page only after they allow it, and neither you nor the chat ever sees them. End this turn now and wait for the result.";

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: "sign_in".to_string(),
        description: "Sign in to the site open in the private browser with a login the owner saved in the Vault. Nod types the saved details into the page itself; you never see the username, password or code, and must never ask for them in chat. Take a snapshot first and pass the page's field refs. kind password (the default) fills passwordSelector and, when usernameSelector is given, the username too. kind identifier fills only usernameSelector, for sign-in forms that ask for the account first. kind otp fills passwordSelector (one field, or a list with one field per code character) with the current one-time code from the login's saved authenticator key. submitSelector, if given, is pressed after the fields are filled. The owner is asked on a card every time unless their own words in this request name the site. It works only on a page whose exact address matches one saved login; if no saved login fits, or this does not work, use the browser handoff action. A passkey cannot be used. After it runs, take a snapshot to see what the page shows.".to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "kind": { "type": "string", "enum": ["password", "identifier", "otp"] },
                "savedLoginId": { "type": "string", "description": "The id of the saved login, needed only when the site has more than one." },
                "usernameSelector": { "type": "string", "description": "A current @eN ref for the username or email field." },
                "passwordSelector": {
                    "description": "A current @eN ref for the password field, or for the code field (a list of refs, one per code character, for split code boxes).",
                    "oneOf": [
                        { "type": "string" },
                        { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": MAX_CODE_FIELDS }
                    ]
                },
                "submitSelector": { "type": "string", "description": "A current @eN ref for the button that submits the form." }
            }
        }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Plan {
    thread: String,
    turn_id: String,
    origin: String,
    login_id: String,
    kind: String,
    username_selector: Option<String>,
    password_selector: Option<Value>,
    submit_selector: Option<String>,
}

enum Failure {
    NotSent(String),
    Failed(String),
    Uncertain(String),
}

fn selector(value: &Value, key: &str) -> Result<Option<String>, String> {
    let Some(raw) = value.get(key).filter(|raw| !raw.is_null()) else {
        return Ok(None);
    };
    let Some(raw) = raw.as_str() else {
        return Err(format!("{key} must be one field ref."));
    };
    clean_selector(raw, key).map(Some)
}

fn clean_selector(raw: &str, key: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.chars().count() > SELECTOR_CHARS
        || raw.chars().any(|c| c.is_control())
        || (raw.starts_with(['-', '@']) && !is_ref(raw))
    {
        return Err(format!(
            "{key} must be a current @eN ref or a CSS selector."
        ));
    }
    Ok(raw.to_string())
}

fn is_ref(raw: &str) -> bool {
    raw.strip_prefix("@e")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn password_selector(value: &Value) -> Result<Option<Value>, String> {
    match value.get("passwordSelector").filter(|raw| !raw.is_null()) {
        None => Ok(None),
        Some(Value::String(raw)) => Ok(Some(json!(clean_selector(raw, "passwordSelector")?))),
        Some(Value::Array(items)) if !items.is_empty() && items.len() <= MAX_CODE_FIELDS => {
            let mut cleaned = Vec::with_capacity(items.len());
            for item in items {
                let raw = item
                    .as_str()
                    .ok_or_else(|| "passwordSelector must be refs.".to_string())?;
                cleaned.push(clean_selector(raw, "passwordSelector")?);
            }
            Ok(Some(json!(cleaned)))
        }
        Some(_) => Err("passwordSelector must be one ref or a list of refs.".to_string()),
    }
}

fn host_of(origin: &str) -> String {
    origin
        .split("://")
        .nth(1)
        .unwrap_or(origin)
        .split('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

fn loopback(origin: &str) -> bool {
    let lower = origin.to_ascii_lowercase();
    ["http://localhost", "http://127.0.0.1", "http://[::1]"]
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(&format!("{prefix}:")))
}

fn signs_in_here(origin: &str) -> bool {
    let lower = origin.to_ascii_lowercase();
    (lower.starts_with("https://") && lower.len() > 8) || loopback(origin)
}

fn describe(login: &SavedLogin) -> Value {
    json!({ "id": login.id, "label": login.label, "hint": login.hint })
}

fn scrub(message: &str, secrets: &[&str]) -> String {
    let mut shown = message.to_string();
    for secret in secrets {
        if secret.chars().count() >= 3 {
            shown = shown.replace(secret, HIDDEN);
        }
    }
    crate::runtime::errors::Redactor::default().message(&shown)
}

fn plan_checks(plan: &Plan) -> Result<(), String> {
    match plan.kind.as_str() {
        "password" if plan.password_selector.is_none() => Err(
            "A password sign-in needs passwordSelector, the ref of the password field.".to_string(),
        ),
        "identifier" if plan.username_selector.is_none() => Err(
            "An account sign-in step needs usernameSelector, the ref of the username field."
                .to_string(),
        ),
        "otp" if plan.password_selector.is_none() => Err(
            "A one-time code step needs passwordSelector, the ref of the code field.".to_string(),
        ),
        "password" | "identifier" | "otp" => Ok(()),
        _ => Err("kind must be password, identifier or otp.".to_string()),
    }
}

fn bridge_input(plan: &Plan, secret: &SecretLogin, code: Option<&str>) -> Value {
    let mut input = json!({
        "threadId": plan.thread,
        "origin": plan.origin,
        "kind": plan.kind,
    });
    match plan.kind.as_str() {
        "identifier" => {
            input["username"] = json!(secret.username());
        }
        "otp" => {
            input["code"] = json!(code.unwrap_or_default());
        }
        _ => {
            input["password"] = json!(secret.password());
            if plan.username_selector.is_some() {
                input["username"] = json!(secret.username());
            }
        }
    }
    if let Some(selector) = &plan.username_selector {
        input["usernameSelector"] = json!(selector);
    }
    if let Some(selector) = &plan.password_selector {
        input["passwordSelector"] = selector.clone();
    }
    if let Some(selector) = &plan.submit_selector {
        input["submitSelector"] = json!(selector);
    }
    input
}

fn entry_check_refusal(
    store: &Store,
    runtime: &RuntimeManager,
    bot: &str,
    thread: &str,
) -> Option<String> {
    let lang = owner_language::of_thread(store, thread);
    match runtime.browser_entry_check(bot, READING_TIMEOUT) {
        BrowserEntryCheck::Present => None,
        BrowserEntryCheck::Older => {
            Some(texts::not_typed(lang, "browser.sign_in.old_browser", &[]))
        }
        BrowserEntryCheck::Unchecked(error) => Some(texts::not_typed(
            lang,
            "browser.sign_in.browser_unchecked",
            &[("reason", &error.message)],
        )),
    }
}

fn perform(
    store: &Store,
    runtime: &RuntimeManager,
    plan: &Plan,
) -> Result<(SavedLogin, bool), Failure> {
    let lang = owner_language::of_thread(store, &plan.thread);
    plan_checks(plan).map_err(Failure::NotSent)?;
    let bot = bots::browser_bot(store, &plan.thread);
    if let Some(refusal) = entry_check_refusal(store, runtime, &bot, &plan.thread) {
        return Err(Failure::NotSent(refusal));
    }
    let (saved, secret) =
        vault::login_for_use(store, super::OWNER, &plan.login_id, &plan.origin)
            .map_err(|error| Failure::NotSent(texts::nothing_typed_after(lang, &error)))?;
    let page = runtime
        .browser_request(&bot, &plan.thread, "currentPage", None, READING_TIMEOUT)
        .map_err(|error| {
            Failure::NotSent(texts::not_typed(
                lang,
                "browser.sign_in.page_unread",
                &[("reason", &error.message)],
            ))
        })?;
    if !value_text(&page, "origin").eq_ignore_ascii_case(&plan.origin) {
        return Err(Failure::NotSent(texts::not_typed(
            lang,
            "browser.sign_in.page_moved",
            &[("host", &host_of(&plan.origin))],
        )));
    }
    let code = if plan.kind == "otp" {
        let key = secret.authenticator().ok_or_else(|| {
            Failure::NotSent(texts::not_typed(lang, "browser.sign_in.no_key", &[]))
        })?;
        Some(
            super::totp::code(key, crate::util::now().timestamp().max(0) as u64)
                .map_err(|error| Failure::NotSent(texts::nothing_typed_after(lang, &error)))?,
        )
    } else {
        None
    };
    if plan.kind == "identifier" && secret.username().is_empty() {
        return Err(Failure::NotSent(texts::not_typed(
            lang,
            "browser.sign_in.no_username",
            &[],
        )));
    }
    if plan.kind == "password" && secret.password().is_empty() {
        return Err(Failure::NotSent(texts::not_typed(
            lang,
            "browser.sign_in.no_password",
            &[],
        )));
    }
    let fresh = vault::claim_sign_in(
        store,
        super::OWNER,
        &plan.turn_id,
        &plan.origin,
        &plan.kind,
        &saved.id,
    )
    .map_err(|error| Failure::NotSent(texts::nothing_typed_after(lang, &error)))?;
    if !fresh {
        return Err(Failure::NotSent(texts::not_typed(
            lang,
            "browser.sign_in.used_already",
            &[],
        )));
    }
    super::browser_handoff::mark_secret_screen(store, &plan.thread);
    let input = bridge_input(plan, &secret, code.as_deref());
    let secrets = [
        secret.username(),
        secret.password(),
        code.as_deref().unwrap_or_default(),
    ];
    let outcome = runtime.browser_request(
        &bot,
        &plan.thread,
        "injectCredentials",
        Some(input),
        ACTION_TIMEOUT,
    );
    match outcome {
        Ok(_) => {
            vault::note_sign_in(store, super::OWNER, &plan.origin, &saved.id);
            Ok((saved, true))
        }
        Err(error) => {
            vault::note_sign_in(store, super::OWNER, &plan.origin, &saved.id);
            let shown = scrub(
                &match error.detail.as_deref() {
                    Some(detail) if !detail.is_empty() => format!("{} {}", error.message, detail),
                    _ => error.message.clone(),
                },
                &secrets,
            );
            if error.uncertain {
                Err(Failure::Uncertain(shown))
            } else {
                Err(Failure::Failed(shown))
            }
        }
    }
}

fn success(saved: &SavedLogin, plan: &Plan) -> Value {
    json!({
        "ok": true,
        "signedIn": true,
        "site": host_of(&plan.origin),
        "account": saved.label,
        "kind": plan.kind,
        "note": "Nod typed the saved details into the page. Take a snapshot to see what the page shows next. Never repeat or quote the details."
    })
}

pub struct Call<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub turn_id: &'a str,
    pub thread: &'a str,
    pub owner_started: bool,
    pub scheduled: bool,
    pub owner_prompt: &'a str,
    pub args: &'a Value,
}

fn parse(call: &Call<'_>, origin: &str, login_id: String) -> Result<Plan, String> {
    let kind = match call.args.get("kind").and_then(Value::as_str) {
        None => "password".to_string(),
        Some(kind) if matches!(kind, "password" | "identifier" | "otp") => kind.to_string(),
        Some(_) => return Err("kind must be password, identifier or otp.".to_string()),
    };
    let plan = Plan {
        thread: call.thread.to_string(),
        turn_id: call.turn_id.to_string(),
        origin: origin.to_string(),
        login_id,
        kind,
        username_selector: selector(call.args, "usernameSelector")?,
        password_selector: password_selector(call.args)?,
        submit_selector: selector(call.args, "submitSelector")?,
    };
    plan_checks(&plan)?;
    Ok(plan)
}

pub fn tool(call: &Call<'_>) -> ToolExecResult {
    let in_app = super::browser_handoff::in_app_turn(call.store, call.turn_id);
    let covered_by = |host: &str| owner_names_site(call.owner_prompt, host);
    let early = sign_in_gate(call.owner_started, call.scheduled, in_app, false);
    if let Gate::Refuse(reason) = early {
        return tool_failure(reason);
    }
    let Some(runtime) = call.live.runtime() else {
        return tool_failure("The private computer is not ready yet.");
    };
    if !runtime.wait_until_started(crate::runtime::START_PATIENCE) || !runtime.browser_ready() {
        return tool_failure("The private browser is not ready yet.");
    }
    let bot = bots::browser_bot(call.store, call.thread);
    let page =
        match runtime.browser_request(&bot, call.thread, "currentPage", None, READING_TIMEOUT) {
            Ok(page) => page,
            Err(error) if error.code.as_deref() == Some("browser_not_open") => {
                return tool_failure(
                    "No page is open in the private browser. Open the sign-in page first.",
                );
            }
            Err(error) => return bridge_tool_failure(error),
        };
    let origin = value_text(&page, "origin");
    if origin.is_empty() || !signs_in_here(&origin) {
        return tool_failure(
            "Nod signs in only on a secure https page, and the open page is not one. Nothing was typed.",
        );
    }
    let host = host_of(&origin);
    if let Some(reason) = TrustGuard::deny_reason(
        call.store,
        &TrustCheckInput {
            owner: super::OWNER.to_string(),
            surface: "browser".to_string(),
            action: "sign_in".to_string(),
            target: Some(origin.clone()),
            args: json!({ "origin": origin }),
            approval_token: None,
            is_password_field: false,
        },
    ) {
        return tool_failure(reason);
    }
    let logins = vault::logins_for_origin(call.store, super::OWNER, &origin);
    let wanted = text(call.args, "savedLoginId");
    let chosen = if wanted.trim().is_empty() {
        match logins.as_slice() {
            [] => {
                return tool_failure(format!(
                    "No login saved in the Vault matches {host}. Nothing was typed. Hand the browser to the owner so they sign in themselves."
                ));
            }
            [only] => only.clone(),
            many => {
                return ToolExecResult {
                    content: json!({
                        "ok": false,
                        "error": format!("More than one saved login matches {host}. Pass savedLoginId with the id of the one to use."),
                        "logins": many.iter().map(describe).collect::<Vec<_>>()
                    })
                    .to_string(),
                    is_error: true,
                };
            }
        }
    } else {
        let wanted = wanted.trim();
        let same_label: Vec<&SavedLogin> = logins
            .iter()
            .filter(|login| login.label == wanted)
            .collect();
        match logins
            .iter()
            .find(|login| login.id == wanted)
            .or_else(|| (same_label.len() == 1).then(|| same_label[0]))
        {
            Some(login) => login.clone(),
            None => {
                return ToolExecResult {
                    content: json!({
                        "ok": false,
                        "error": format!("That saved login is not one of the logins saved for {host}. Nothing was typed. Pass the id of one of these."),
                        "logins": logins
                            .iter()
                            .map(|login| json!({ "id": login.id, "label": login.label }))
                            .collect::<Vec<_>>()
                    })
                    .to_string(),
                    is_error: true,
                };
            }
        }
    };
    let plan = match parse(call, &origin, chosen.id.clone()) {
        Ok(plan) => plan,
        Err(error) => return tool_failure(error),
    };
    match sign_in_gate(
        call.owner_started,
        call.scheduled,
        in_app,
        covered_by(&host),
    ) {
        Gate::Refuse(reason) => tool_failure(reason),
        Gate::Run => match perform(call.store, &runtime, &plan) {
            Ok((saved, _)) => ToolExecResult {
                content: success(&saved, &plan).to_string(),
                is_error: false,
            },
            Err(Failure::NotSent(error) | Failure::Failed(error)) => tool_failure(error),
            Err(Failure::Uncertain(error)) => ToolExecResult {
                content: json!({ "ok": false, "uncertain": true, "error": error }).to_string(),
                is_error: true,
            },
        },
        Gate::Ask => {
            if let Some(refusal) = entry_check_refusal(call.store, &runtime, &bot, call.thread) {
                return tool_failure(refusal);
            }
            ask(call, &plan, &chosen)
        }
    }
}

fn card_words(value: &str) -> String {
    super::browser::page_words(value)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn ask(call: &Call<'_>, plan: &Plan, login: &SavedLogin) -> ToolExecResult {
    let host = host_of(&plan.origin);
    let label = card_words(&login.label);
    let lang = owner_language::of_thread(call.store, &plan.thread);
    let (fields, preview) = texts::card(vec![
        (texts::sign_in_site(lang), host.clone()),
        (texts::sign_in_login(lang), label.clone()),
        (
            texts::sign_in_step_label(lang),
            texts::sign_in_step(lang, &plan.kind, plan.username_selector.is_some()),
        ),
        (
            texts::sign_in_submits(lang),
            texts::yes_no(lang, plan.submit_selector.is_some()),
        ),
        (
            texts::sign_in_checks_label(lang),
            texts::sign_in_checks(lang, &host),
        ),
    ]);
    let summary = texts::sign_in_summary(lang, &host, &label);
    let action = json!({
        "cardFields": fields,
        "threadId": plan.thread,
        "turnId": plan.turn_id,
        "origin": plan.origin,
        "loginId": plan.login_id,
        "kind": plan.kind,
        "usernameSelector": plan.username_selector,
        "passwordSelector": plan.password_selector,
        "submitSelector": plan.submit_selector,
    });
    match super::approvals::request_with_preview(
        call.store,
        &plan.thread,
        KIND,
        &texts::sign_in_title(lang),
        &summary,
        action,
        Some(&preview),
    ) {
        Ok(view) if value_text(&view, "status") == "pending" => ToolExecResult {
            content: json!({
                "ok": false,
                "status": "approval_required",
                "approvalId": value_text(&view, "id"),
                "title": value_text(&view, "title"),
                "note": ASK_NOTE,
            })
            .to_string(),
            is_error: false,
        },
        Ok(view) => ToolExecResult {
            content: json!({
                "ok": false,
                "status": value_text(&view, "status"),
                "title": value_text(&view, "title"),
                "note": "Look at the page again before asking for the sign-in again."
            })
            .to_string(),
            is_error: false,
        },
        Err(error) => tool_failure(error),
    }
}

fn plan_of(action: &Value) -> Result<Plan, String> {
    let field = |key: &str| text(action, key);
    let optional = |key: &str| {
        action
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|value| !value.is_empty())
    };
    let plan = Plan {
        thread: field("threadId"),
        turn_id: field("turnId"),
        origin: field("origin"),
        login_id: field("loginId"),
        kind: field("kind"),
        username_selector: optional("usernameSelector"),
        password_selector: action
            .get("passwordSelector")
            .filter(|value| !value.is_null())
            .cloned(),
        submit_selector: optional("submitSelector"),
    };
    if plan.thread.is_empty() || plan.turn_id.is_empty() || plan.login_id.is_empty() {
        return Err("The approval is missing the page or the saved login.".to_string());
    }
    if !signs_in_here(&plan.origin) {
        return Err("The approval is not for a secure https page.".to_string());
    }
    Ok(plan)
}

pub fn execute_approved(
    store: &Store,
    runtime: &RuntimeManager,
    live: &Live,
    action: &Value,
) -> Result<Value, String> {
    let plan = plan_of(action)?;
    live.set_browser_state(&plan.thread, None);
    match perform(store, runtime, &plan) {
        Ok((saved, _)) => Ok(success(&saved, &plan)),
        Err(Failure::NotSent(error) | Failure::Failed(error)) => Err(error),
        Err(Failure::Uncertain(error)) => Ok(json!({
            "ok": false,
            "uncertain": true,
            "error": error
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::super::browser_handoff::rig::Rig;
    use super::*;
    use crate::runtime::browser_bridge::BridgeError;

    const USERNAME: &str = "octo-user-synthetic";
    const PASSWORD: &str = "pw-synthetic-9137";
    const KEY: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    const THREAD: &str = "thread-sign-in";

    fn save(rig: &Rig, label: &str, origin: &str, username: &str, key: Option<&str>) -> String {
        let mut login = json!({
            "kind": "login",
            "label": label,
            "origin": origin,
            "username": username,
            "password": PASSWORD
        });
        if let Some(key) = key {
            login["authenticatorKey"] = json!(key);
        }
        vault::save_login_from_browser(&rig.store, crate::api::OWNER, &login).unwrap();
        vault::logins_for_origin(&rig.store, crate::api::OWNER, origin)
            .into_iter()
            .find(|saved| saved.label == label)
            .unwrap()
            .id
    }

    fn run(rig: &Rig, turn: &str, owner_prompt: &str, args: Value) -> ToolExecResult {
        run_as(rig, turn, true, false, owner_prompt, args)
    }

    fn run_as(
        rig: &Rig,
        turn: &str,
        owner_started: bool,
        scheduled: bool,
        owner_prompt: &str,
        args: Value,
    ) -> ToolExecResult {
        tool(&Call {
            store: &rig.store,
            live: &rig.live,
            turn_id: turn,
            thread: THREAD,
            owner_started,
            scheduled,
            owner_prompt,
            args: &args,
        })
    }

    fn form() -> Value {
        json!({ "passwordSelector": "@e2", "usernameSelector": "@e1", "submitSelector": "@e3" })
    }

    fn no_secret(text: &str) {
        for secret in [USERNAME, PASSWORD] {
            assert!(!text.contains(secret), "{secret} leaked into {text}");
        }
    }

    #[test]
    fn the_owner_naming_the_site_signs_in_without_a_card_and_the_secret_goes_to_the_bridge_only() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let result = run(
            &rig,
            &turn,
            "Please sign in to GitHub and open my notifications",
            form(),
        );
        assert!(!result.is_error, "{}", result.content);
        assert!(rig.store.all("approvals").is_empty());
        let sent = &rig.inputs("injectCredentials");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["origin"], json!("https://github.com"));
        assert_eq!(sent[0]["kind"], json!("password"));
        assert_eq!(sent[0]["username"], json!(USERNAME));
        assert_eq!(sent[0]["password"], json!(PASSWORD));
        assert_eq!(sent[0]["passwordSelector"], json!("@e2"));
        assert_eq!(sent[0]["threadId"], json!(THREAD));
        no_secret(&result.content);
        let body: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(body["site"], json!("github.com"));
        assert_eq!(body["account"], json!("Work GitHub"));
        assert!(rig.store.exists("browser_secret_screens", THREAD));
        let stored = rig.everything(&[
            "messages",
            "turns",
            "approvals",
            "vault_activity",
            "vault_uses",
            "browser_handoffs",
        ]);
        no_secret(&stored);
        assert!(stored.contains("Signed in with a saved login"));
    }

    #[test]
    fn without_the_sites_name_a_card_asks_each_time_and_runs_once_on_approval() {
        let rig = Rig::new("https://github.com");
        let id = save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let asked = run(&rig, &turn, "Check my notifications", form());
        let body: Value = serde_json::from_str(&asked.content).unwrap();
        assert_eq!(
            body["status"],
            json!("approval_required"),
            "{}",
            asked.content
        );
        assert_eq!(rig.count("injectCredentials"), 0);
        no_secret(&asked.content);
        let approval = rig
            .store
            .get("approvals", body["approvalId"].as_str().unwrap())
            .unwrap();
        assert_eq!(approval["kind"], json!(KIND));
        let card = format!(
            "{} {}",
            approval["summary"], approval["action"]["cardFields"]
        );
        assert!(
            card.contains("github.com") && card.contains("Work GitHub"),
            "{card}"
        );
        assert_eq!(approval["action"]["origin"], json!("https://github.com"));
        assert_eq!(approval["action"]["loginId"], json!(id));
        no_secret(&approval.to_string());
        assert!(super::super::approvals::card_only(KIND));
        let path = format!("/api/approvals/{}/decision", text(&approval, "id"));
        let first = rig.post(&path, json!({ "decision": "allow" }));
        assert_eq!(first.body["status"], json!("done"), "{:?}", first.body);
        assert_eq!(rig.post(&path, json!({ "decision": "allow" })).status, 409);
        assert_eq!(rig.count("injectCredentials"), 1);
        let seen = super::super::turn_state::with_state(
            &rig.store,
            THREAD,
            &turn,
            crate::llm::CURRENT_CONTEXT,
        );
        assert!(
            seen.contains("github.com") && seen.contains("Sign in with a saved login"),
            "{seen}"
        );
        no_secret(&seen);
        no_secret(&first.body.to_string());
        no_secret(&rig.everything(&[
            "messages",
            "turns",
            "approvals",
            "vault_activity",
            "vault_uses",
        ]));
    }

    #[test]
    fn the_card_is_written_in_the_language_the_owner_writes() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        rig.store
            .put(
                "messages",
                "arabic-1",
                &json!({
                    "id": "arabic-1", "threadId": THREAD, "role": "user",
                    "text": "افتح الإشعارات بتاعتي من فضلك دلوقتي",
                    "createdAt": crate::util::iso_now()
                }),
            )
            .unwrap();
        let turn = rig.turn(THREAD, json!({}));
        let asked = run(&rig, &turn, "افتح الإشعارات", form());
        let body: Value = serde_json::from_str(&asked.content).unwrap();
        let approval = rig
            .store
            .get("approvals", body["approvalId"].as_str().unwrap())
            .unwrap();
        let fields = approval["action"]["cardFields"].to_string();
        assert!(
            fields.contains("الموقع") && fields.contains("بيانات الدخول المحفوظة"),
            "{fields}"
        );
        assert!(
            approval["summary"]
                .as_str()
                .unwrap()
                .contains("يطلب Nod إذنك")
        );
        assert!(approval["summary"].as_str().unwrap().contains("github.com"));
        let card = super::super::approvals::card_view(&rig.store, &approval);
        let arabic = crate::api::locale::Lang::Arabic;
        assert_eq!(card["approve"], json!(arabic.say("phone.allow_once", &[])));
        assert_eq!(card["decline"], json!(arabic.say("card.deny", &[])));
        assert_ne!(card["approve"], json!("Allow once"));
    }

    #[test]
    fn a_card_for_one_site_cannot_type_into_another() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let asked = run(&rig, &turn, "Check notifications", form());
        let id = serde_json::from_str::<Value>(&asked.content).unwrap()["approvalId"]
            .as_str()
            .unwrap()
            .to_string();
        rig.answer("currentPage", |_, _| {
            Ok(super::super::browser_handoff::rig::page(
                "https://evil.example",
            ))
        });
        let reply = rig.post(
            &format!("/api/approvals/{id}/decision"),
            json!({ "decision": "allow" }),
        );
        assert_eq!(reply.body["status"], json!("failed"), "{:?}", reply.body);
        assert!(
            reply.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("no longer on github.com")
        );
        assert_eq!(rig.count("injectCredentials"), 0);
    }

    #[test]
    fn only_a_login_saved_for_the_exact_origin_is_used() {
        for page in [
            "https://github.com.evil.example",
            "https://githud.com",
            "https://sub.github.com",
            "http://github.com",
            "https://github.com:8443",
        ] {
            let rig = Rig::new(page);
            save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
            let turn = rig.turn(THREAD, json!({}));
            let result = run(&rig, &turn, "sign in to github.com", form());
            assert!(result.is_error, "{page}: {}", result.content);
            assert_eq!(rig.count("injectCredentials"), 0, "{page}");
            assert!(rig.store.all("approvals").is_empty(), "{page}");
        }
        let rig = Rig::new("https://github.com");
        let other = save(&rig, "Work GitHub", "https://example.org", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let forced = run(&rig, &turn, "sign in to github.com", {
            let mut args = form();
            args["savedLoginId"] = json!(other);
            args
        });
        assert!(forced.is_error);
        assert_eq!(rig.count("injectCredentials"), 0);
    }

    #[test]
    fn one_use_per_turn_origin_and_kind_and_two_logins_need_a_choice() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let first = run(&rig, &turn, "sign in to github", form());
        assert!(!first.is_error, "{}", first.content);
        let again = run(&rig, &turn, "sign in to github", form());
        assert!(
            again.is_error && again.content.contains("already used"),
            "{}",
            again.content
        );
        assert_eq!(rig.count("injectCredentials"), 1);
        let next_turn = rig.turn(THREAD, json!({}));
        assert!(!run(&rig, &next_turn, "sign in to github", form()).is_error);
        assert_eq!(rig.count("injectCredentials"), 2);

        let rig = Rig::new("https://github.com");
        let personal = save(
            &rig,
            "Personal",
            "https://github.com",
            "someone-else-synthetic",
            None,
        );
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let unclear = run(&rig, &turn, "sign in to github", form());
        assert!(
            unclear.is_error && unclear.content.contains("More than one"),
            "{}",
            unclear.content
        );
        assert!(unclear.content.contains(&personal));
        no_secret(&unclear.content);
        assert_eq!(rig.count("injectCredentials"), 0);
        let mut chosen = form();
        chosen["savedLoginId"] = json!(personal);
        assert!(!run(&rig, &turn, "sign in to github", chosen).is_error);
        assert_eq!(
            rig.inputs("injectCredentials")[0]["username"],
            json!("someone-else-synthetic")
        );
    }

    #[test]
    fn the_desktop_status_says_when_the_private_browser_is_older_than_this_release() {
        let rig = Rig::new("https://github.com");
        let notice = |rig: &Rig| rig.runtime.status_json()["runtime"]["olderBrowser"].clone();
        rig.runtime.refresh_browser_image();
        assert_eq!(notice(&rig), Value::Null);

        let older: [fn() -> Result<Value, BridgeError>; 2] =
            [|| Err(older_worker()), || Ok(json!({ "protocol": 1 }))];
        for answer in older {
            rig.answer("hello", move |_, _| answer());
            rig.runtime.refresh_browser_image();
            assert_eq!(notice(&rig), json!(true));
        }

        rig.runtime.dismiss_runtime_notice().unwrap();
        assert_eq!(notice(&rig), json!(true));
        assert_eq!(
            rig.runtime.status_json()["runtime"]["announceOlderBrowser"],
            json!(false)
        );

        rig.answer("hello", |_, _| {
            Err(BridgeError::unavailable("Docker is not answering."))
        });
        rig.runtime.refresh_browser_image();
        assert_eq!(notice(&rig), Value::Null);
    }

    #[test]
    fn a_label_picks_the_one_login_it_names_and_a_wrong_name_lists_the_valid_ids() {
        let rig = Rig::new("https://github.com");
        let personal = save(
            &rig,
            "Personal",
            "https://github.com",
            "someone-else-synthetic",
            None,
        );
        let work = save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let with = |wanted: &str| {
            let mut args = form();
            args["savedLoginId"] = json!(wanted);
            args
        };
        let wrong = run(&rig, &turn, "sign in to github", with("Work"));
        assert!(wrong.is_error);
        assert!(wrong.content.contains("not one of the logins saved"));
        assert!(wrong.content.contains(&personal) && wrong.content.contains(&work));
        assert!(wrong.content.contains("Work GitHub") && wrong.content.contains("Personal"));
        no_secret(&wrong.content);
        assert!(!wrong.content.contains("someone-else-synthetic"));
        assert_eq!(rig.count("injectCredentials"), 0);
        assert!(!run(&rig, &turn, "sign in to github", with("Work GitHub")).is_error);
        assert_eq!(
            rig.inputs("injectCredentials")[0]["username"],
            json!(USERNAME)
        );

        let twins = Rig::new("https://github.com");
        save(&twins, "Same", "https://github.com", USERNAME, None);
        save(
            &twins,
            "Same",
            "https://github.com",
            "someone-else-synthetic",
            None,
        );
        let turn = twins.turn(THREAD, json!({}));
        let unclear = run(&twins, &turn, "sign in to github", with("Same"));
        assert!(unclear.is_error && unclear.content.contains("not one of the logins saved"));
        assert_eq!(twins.count("injectCredentials"), 0);
    }

    #[test]
    fn schedules_tasks_helpers_and_phone_chats_cannot_sign_in() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = rig.turn(THREAD, json!({}));
        let phone = rig.turn(THREAD, json!({ "channel": "whatsapp" }));
        for (label, result) in [
            (
                "schedule",
                run_as(&rig, &turn, true, true, "sign in to github", form()),
            ),
            (
                "helper",
                run_as(&rig, &turn, false, false, "sign in to github", form()),
            ),
            (
                "phone",
                run_as(&rig, &phone, true, false, "sign in to github", form()),
            ),
        ] {
            assert!(
                result.is_error && result.content.contains("Nod app"),
                "{label}: {}",
                result.content
            );
        }
        assert_eq!(rig.count("injectCredentials"), 0);
        assert!(rig.store.all("approvals").is_empty());
        assert!(!super::super::trust::sign_in_gate(true, false, true, false).eq(&Gate::Run));
        assert!(matches!(
            super::super::trust::sign_in_gate(true, true, true, true),
            Gate::Refuse(_)
        ));
    }

    #[test]
    fn a_stale_or_unreadable_page_types_nothing() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        rig.answer("currentPage", |_, _| {
            Err(BridgeError::unavailable(
                "The private browser stopped before it answered.",
            ))
        });
        let turn = rig.turn(THREAD, json!({}));
        let result = run(&rig, &turn, "sign in to github", form());
        assert!(result.is_error);
        assert_eq!(rig.count("injectCredentials"), 0);
    }

    #[test]
    fn a_one_time_code_is_made_from_the_saved_key_and_never_shown() {
        let rig = Rig::new("https://github.com");
        save(
            &rig,
            "Work GitHub",
            "https://github.com",
            USERNAME,
            Some(KEY),
        );
        let turn = rig.turn(THREAD, json!({}));
        let result = run(
            &rig,
            &turn,
            "sign in to github",
            json!({ "kind": "otp", "passwordSelector": "@e9" }),
        );
        assert!(!result.is_error, "{}", result.content);
        let sent = &rig.inputs("injectCredentials")[0];
        let code = sent["code"].as_str().unwrap().to_string();
        assert_eq!(code.len(), 6);
        assert!(code.bytes().all(|byte| byte.is_ascii_digit()));
        assert!(sent.get("password").is_none() && sent.get("username").is_none());
        assert!(!result.content.contains(&code));
        let stored = rig.everything(&[
            "messages",
            "turns",
            "approvals",
            "vault_activity",
            "vault_uses",
        ]);
        assert!(!stored.contains(&format!("\"{code}\"")));

        let plain = Rig::new("https://github.com");
        save(&plain, "Work GitHub", "https://github.com", USERNAME, None);
        let turn = plain.turn(THREAD, json!({}));
        let missing = run(
            &plain,
            &turn,
            "sign in to github",
            json!({ "kind": "otp", "passwordSelector": "@e9" }),
        );
        assert!(missing.is_error && missing.content.contains("no authenticator key"));
        assert_eq!(plain.count("injectCredentials"), 0);
    }

    fn older_worker() -> BridgeError {
        BridgeError {
            message: "The private browser stopped before it answered.".to_string(),
            code: Some("browser_target_changed".to_string()),
            detail: None,
            uncertain: true,
        }
    }

    fn nothing_left_the_server(rig: &Rig) {
        assert_eq!(rig.count("injectCredentials"), 0);
        assert!(rig.store.all("vault_uses").is_empty());
        no_secret(&rig.everything(&[
            "messages",
            "turns",
            "approvals",
            "vault_activity",
            "vault_uses",
        ]));
    }

    #[test]
    fn an_older_private_browser_without_the_entry_check_gets_no_saved_login() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        rig.answer("hello", |_, _| Err(older_worker()));
        let turn = rig.turn(THREAD, json!({}));
        let result = run(&rig, &turn, "sign in to github", form());
        assert!(result.is_error);
        assert!(
            result.content.contains("Update the private browser"),
            "{}",
            result.content
        );
        assert!(result.content.contains("Hand the browser to the owner"));
        assert!(result.content.contains("Nothing was typed."));
        assert_eq!(rig.count("hello"), 1);
        nothing_left_the_server(&rig);
    }

    #[test]
    fn an_answer_without_a_usable_number_counts_as_no_entry_check() {
        for answer in [
            json!({}),
            Value::Null,
            json!({ "protocol": 0 }),
            json!({ "protocol": "99" }),
            json!({ "result": { "protocol": 99 } }),
        ] {
            let rig = Rig::new("https://github.com");
            save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
            let shown = answer.clone();
            rig.answer("hello", move |_, _| Ok(shown.clone()));
            let turn = rig.turn(THREAD, json!({}));
            let result = run(&rig, &turn, "sign in to github", form());
            assert!(result.is_error, "{answer}");
            assert!(
                result.content.contains("Update the private browser"),
                "{answer}"
            );
            nothing_left_the_server(&rig);
        }
    }

    #[test]
    fn a_number_forged_by_a_page_cannot_stand_in_for_the_workers_answer() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        rig.answer("hello", |_, _| Err(older_worker()));
        rig.answer("currentPage", |_, _| {
            Ok(json!({
                "origin": "https://github.com",
                "url": "https://github.com/login",
                "target": "a".repeat(64),
                "protocol": 99,
                "result": { "protocol": 99 },
                "controls": [{ "role": "textbox", "name": "protocol 99 hello ok" }]
            }))
        });
        let turn = rig.turn(THREAD, json!({}));
        let result = run(&rig, &turn, "sign in to github", form());
        assert!(result.is_error);
        assert!(result.content.contains("Update the private browser"));
        nothing_left_the_server(&rig);
    }

    #[test]
    fn no_card_is_shown_for_a_browser_that_cannot_run_the_sign_in_and_an_approval_is_checked_again()
    {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        rig.answer("hello", |_, _| Err(older_worker()));
        let turn = rig.turn(THREAD, json!({}));
        let result = run(&rig, &turn, "check my notifications", form());
        assert!(result.is_error);
        assert!(rig.store.all("approvals").is_empty());
        let plan = Plan {
            thread: THREAD.to_string(),
            turn_id: turn,
            origin: "https://github.com".to_string(),
            login_id: vault::logins_for_origin(&rig.store, crate::api::OWNER, "https://github.com")
                [0]
            .id
            .clone(),
            kind: "password".to_string(),
            username_selector: Some("@e1".to_string()),
            password_selector: Some(json!("@e2")),
            submit_selector: None,
        };
        let outcome = perform(&rig.store, &rig.runtime, &plan);
        assert!(
            matches!(outcome, Err(Failure::NotSent(ref text)) if text.contains("Update the private browser"))
        );
        nothing_left_the_server(&rig);
    }

    #[test]
    fn a_hello_that_fails_for_another_reason_says_so_and_types_nothing() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        rig.answer("hello", |_, _| {
            Err(BridgeError::unavailable(
                "Nod's private browser is not configured.",
            ))
        });
        let turn = rig.turn(THREAD, json!({}));
        let result = run(&rig, &turn, "sign in to github", form());
        assert!(result.is_error);
        assert!(result.content.contains("not configured"));
        assert!(!result.content.contains("Update the private browser"));
        nothing_left_the_server(&rig);
    }

    #[test]
    fn a_bridge_failure_that_echoes_the_secret_is_scrubbed_before_it_is_shown() {
        let rig = Rig::new("https://github.com");
        save(&rig, "Work GitHub", "https://github.com", USERNAME, None);
        rig.answer("injectCredentials", |input, _| {
            Err(BridgeError {
                message: "The login field failed.".to_string(),
                code: Some("browser_card_field".to_string()),
                detail: Some(format!(
                    "Typed {} then {}",
                    input["username"], input["password"]
                )),
                uncertain: false,
            })
        });
        let turn = rig.turn(THREAD, json!({}));
        let result = run(&rig, &turn, "sign in to github", form());
        assert!(result.is_error);
        no_secret(&result.content);
        assert!(result.content.contains(HIDDEN));
        no_secret(&rig.everything(&[
            "messages",
            "turns",
            "approvals",
            "vault_activity",
            "vault_uses",
        ]));
    }

    #[test]
    fn the_sign_in_choices_for_the_model_carry_no_secret() {
        let spec = spec();
        let shown = serde_json::to_string(&spec.parameters).unwrap();
        assert!(!shown.contains("password\":{\"type\":\"string\",\"description\":\"The password"));
        assert!(spec.description.contains("never see"));
        assert!(owner_names_site(
            "sign in to LinkedIn please",
            "www.linkedin.com"
        ));
        assert!(owner_names_site("open github.com", "github.com"));
        assert!(!owner_names_site("check my mail", "mail.com"));
        assert!(!owner_names_site("hello", "github.com"));
        assert!(!owner_names_site("sign in to gitlab", "github.com"));
    }
}
