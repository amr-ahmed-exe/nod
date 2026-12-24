use crate::db::{Store, TrustApprovalReceipt};
use crate::runtime::storage;
use crate::util::{iso, now};
use chrono::Duration as ChronoDuration;
use serde_json::{Value, json};

const BLOCKED_APPS: &[&str] = &[
    "1password",
    "bitwarden",
    "keepass",
    "lastpass",
    "dashlane",
    "keychain",
    "credential manager",
    "powershell",
    "cmd.exe",
    "command prompt",
    "terminal",
    "windowsterminal",
    "regedit",
    "taskmgr",
];

pub(super) const APPROVAL_REQUIRED_ACTIONS: &[&str] = &[
    "click",
    "fill",
    "type",
    "press",
    "select",
    "check",
    "uncheck",
    "hover",
    "drag",
    "evaluate",
    "accept_dialog",
    "dismiss_dialog",
    "commit",
    "sign_in",
    "signin",
    "login",
    "saved_session",
    "use_saved_session",
    "submit",
    "payment",
    "purchase",
    "checkout",
    "delete",
    "transfer",
    "send",
];
#[derive(Debug, Clone)]
pub struct TrustCheckInput {
    pub owner: String,
    pub surface: String,
    pub action: String,
    pub target: Option<String>,
    pub args: Value,
    pub approval_token: Option<String>,
    pub is_password_field: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustDecision {
    #[allow(dead_code)]
    Allowed,
    ApprovalRequired {
        request_id: String,
        reason: String,
    },
    Denied {
        reason: String,
    },
}
pub struct TrustGuard;

impl TrustGuard {
    pub fn args_digest(input: &TrustCheckInput) -> String {
        let mut sanitized = input.args.clone();
        if let Some(obj) = sanitized.as_object_mut() {
            obj.remove("approvalToken");
        }
        let canonical = json!({
            "owner": input.owner,
            "surface": input.surface,
            "action": input.action.to_ascii_lowercase(),
            "target": input.target,
            "args": sanitized,
        })
        .to_string();
        storage::sha256_bytes(canonical.as_bytes())
    }
    pub fn deny_reason(store: &Store, input: &TrustCheckInput) -> Option<String> {
        if input.is_password_field {
            return Some("Password and secret input fields are blocked from automation.".into());
        }
        if let Some(target) = &input.target {
            let lower = target.to_ascii_lowercase();
            if BLOCKED_APPS.iter().any(|app| lower.contains(app)) {
                return Some("This application is restricted by Nod safety policy.".into());
            }
            let keep_out = keep_out_list(store, &input.owner);
            if keep_out
                .iter()
                .any(|rule| !rule.is_empty() && lower.contains(&rule.to_ascii_lowercase()))
            {
                return Some("This app or site is in your Keep Out list.".into());
            }
        }
        None
    }

    #[cfg(test)]
    pub fn verify(store: &Store, input: &TrustCheckInput) -> TrustDecision {
        match Self::authorize(store, input) {
            Ok(Some(receipt)) => {
                let _ = store.finish_trust_approval_tx(receipt, "consumed");
                TrustDecision::Allowed
            }
            Ok(None) => TrustDecision::Allowed,
            Err(decision) => decision,
        }
    }

    pub fn authorize(
        store: &Store,
        input: &TrustCheckInput,
    ) -> Result<Option<TrustApprovalReceipt>, TrustDecision> {
        if let Some(reason) = Self::deny_reason(store, input) {
            return Err(TrustDecision::Denied { reason });
        }

        let normalized_action = input.action.to_ascii_lowercase();
        let needs_approval = APPROVAL_REQUIRED_ACTIONS
            .iter()
            .any(|kind| normalized_action == *kind || normalized_action.contains(kind));
        if !needs_approval {
            return Ok(None);
        }

        let digest = Self::args_digest(input);
        let thread_id = input.args.get("threadId").and_then(Value::as_str);
        if let Some(token) = &input.approval_token {
            match store.consume_trust_approval_tx(
                &input.owner,
                token,
                &input.action,
                &digest,
                thread_id,
            ) {
                Ok(receipt) => return Ok(Some(receipt)),
                Err(_) => {
                    return Err(TrustDecision::Denied {
                        reason: "Approval token did not match the owner or exact action arguments."
                            .into(),
                    });
                }
            }
        }

        let request_id = match storage::try_random_hex(12) {
            Ok(id) => id,
            Err(err) => {
                return Err(TrustDecision::Denied {
                    reason: format!("Could not issue approval request: {err}"),
                });
            }
        };
        let expires_at = iso(now() + ChronoDuration::minutes(10));
        let mut req = json!({
            "id": request_id,
            "owner": input.owner,
            "surface": input.surface,
            "action": input.action,
            "target": input.target,
            "digest": digest,
            "status": "pending",
            "approved": false,
            "createdAt": storage::now_iso(),
            "expiresAt": expires_at
        });
        if let Some(tid) = thread_id
            && let Some(obj) = req.as_object_mut()
        {
            obj.insert("threadId".to_string(), json!(tid));
        }
        if let Err(err) = store.put("trust_approvals", &request_id, &req) {
            return Err(TrustDecision::Denied {
                reason: format!("Could not record approval request: {err}"),
            });
        }
        Err(TrustDecision::ApprovalRequired {
            request_id,
            reason: format!(
                "Action '{}' requires explicit owner approval before proceeding.",
                input.action
            ),
        })
    }

    pub fn approve(store: &Store, owner: &str, request_id: &str) -> Result<String, String> {
        let token = storage::try_random_hex(24)
            .map_err(|err| format!("Could not generate approval token: {err}"))?;
        let expires_at = iso(now() + ChronoDuration::minutes(10));
        store.approve_trust_tx(request_id, owner, &token, &expires_at)?;
        Ok(token)
    }
}

pub(super) fn keep_out_key(owner: &str) -> String {
    format!("computer_use_keep_out:{owner}")
}

pub(super) fn keep_out_list(store: &Store, owner: &str) -> Vec<String> {
    store
        .setting(&keep_out_key(owner))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Run,
    Ask,
    Refuse(String),
}

const AREA_ROLES: &[&str] = &[
    "RootWebArea",
    "document",
    "dialog",
    "alertdialog",
    "region",
    "group",
    "form",
    "generic",
];

pub fn browser_step_runs_unasked(action: &str, seen: &serde_json::Value) -> bool {
    if !seen["dialog"].is_null() {
        return false;
    }
    match action {
        "hover" => true,
        "click" => {
            let Some([control, wrappers @ ..]) = seen["controls"].as_array().map(Vec::as_slice)
            else {
                return false;
            };
            control["role"] == "link"
                && wrappers.iter().all(|wrapper| {
                    wrapper["role"]
                        .as_str()
                        .is_some_and(|role| AREA_ROLES.contains(&role))
                })
                && seen["navigates"] == true
                && (seen["submits"].is_null() || seen["submits"] == "unknown")
        }
        _ => false,
    }
}

pub(super) const BROWSER_MUTATING_ACTIONS: &[&str] = &[
    "click",
    "click_at",
    "fill",
    "type",
    "press",
    "select",
    "check",
    "uncheck",
    "hover",
    "drag",
    "evaluate",
    "accept_dialog",
    "dismiss_dialog",
];

pub fn browser_step_gate(scheduled: bool, action: &str) -> Gate {
    if !BROWSER_MUTATING_ACTIONS.contains(&action) {
        return Gate::Run;
    }
    if scheduled {
        return Gate::Refuse(
            "A scheduled run cannot click, type or change a page. Ask the owner in chat."
                .to_string(),
        );
    }
    Gate::Ask
}

pub fn chrome_step_gate(owner_started: bool, scheduled: bool, action: &str) -> Gate {
    if scheduled || !owner_started {
        return Gate::Refuse(
            "Your Chrome browser works only in work the owner started in the desktop app. A schedule, task or message from another bot cannot use it. Ask the owner in chat.".to_string(),
        );
    }
    match action {
        "open" | "navigate" | "adopt" | "click" | "type" | "press" => Gate::Ask,
        _ => Gate::Run,
    }
}

pub fn ego_step_gate(
    owner_started: bool,
    scheduled: bool,
    action: &str,
    site_approved: bool,
) -> Gate {
    if scheduled || !owner_started {
        return Gate::Refuse(
            "Your ego lite browser works only in work the owner started in chat. A schedule, task, channel or message from another bot cannot use it. Ask the owner in chat.".to_string(),
        );
    }
    if BROWSER_MUTATING_ACTIONS.contains(&action) || (action == "open" && !site_approved) {
        return Gate::Ask;
    }
    Gate::Run
}

pub fn delegation_gate(owner_started: bool, scheduled: bool) -> Gate {
    if scheduled || !owner_started {
        return Gate::Refuse(
            "A job is delegated to a tool on the computer only in work the owner started in the Nod app. A schedule, task, chat app message or another bot cannot do it. Ask the owner in chat.".to_string(),
        );
    }
    Gate::Ask
}

pub struct CommandRequest {
    pub owner_started: bool,
    pub scheduled: bool,
    pub covered: bool,
    pub without_asking: bool,
    pub read_outside: bool,
    pub asks_owner: bool,
}

pub fn workspace_command_gate(request: &CommandRequest) -> Gate {
    if request.scheduled {
        return Gate::Refuse(
            "Scheduled runs cannot use the shell. Ask the owner to run it in chat.".to_string(),
        );
    }
    if !request.owner_started {
        return Gate::Refuse(
            "Only work the owner started in chat can ask to run a command. Do this without the shell, or say what needs a command.".to_string(),
        );
    }
    if request.covered {
        return Gate::Run;
    }
    if request.without_asking && !request.read_outside && !request.asks_owner {
        Gate::Run
    } else {
        Gate::Ask
    }
}

pub const ADDRESS_NOT_OPENED: &str = "Outside content was read in this chat, so this address was not opened: the owner did not write it, and no web search or page showed it. Search the web for it with web_search and open a result address; that needs no card. Only if the search does not find it, open it with browser action open, which asks the owner first.";

pub fn address_gate(owner_started: bool, scheduled: bool) -> Gate {
    if scheduled || !owner_started {
        return Gate::Refuse(
            "This run only opens an address the owner wrote, a web search returned, or a page showed before private data was read. Search the web for it with web_search and open a result address; that needs no card.".to_string(),
        );
    }
    Gate::Ask
}

const MOST_LINKS: usize = 200;
const NOT_IN_LINK: &str = "<>\"'[]{}\\`^|";

pub fn normal_address(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw
        .chars()
        .any(|character| character.is_whitespace() || character.is_control() || character == '\\')
    {
        return None;
    }
    let mut parsed = url::Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    let path = parsed.path().to_string();
    if let Some(shorter) = path.strip_suffix('/').filter(|shorter| !shorter.is_empty()) {
        parsed.set_path(shorter);
    }
    Some(parsed.to_string())
}

fn requested_address(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.contains("://") {
        return normal_address(raw);
    }
    let host = raw.split(['/', '?', '#']).next().unwrap_or_default();
    (host.contains('.') && !host.contains([':', '@']))
        .then(|| normal_address(&format!("https://{raw}")))
        .flatten()
}

pub fn links_in(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while found.len() < MOST_LINKS {
        let Some(at) = ["http://", "https://"]
            .iter()
            .filter_map(|scheme| lower[from..].find(scheme).map(|index| from + index))
            .min()
        else {
            break;
        };
        let end = text[at..]
            .find(|character: char| {
                character.is_whitespace()
                    || character.is_control()
                    || NOT_IN_LINK.contains(character)
            })
            .map_or(text.len(), |index| at + index);
        let mut link = &text[at..end];
        loop {
            let trimmed = link.trim_end_matches(['.', ',', ';', ':', '!', '?']);
            if trimmed.ends_with(')') && trimmed.matches(')').count() > trimmed.matches('(').count()
            {
                link = &trimmed[..trimmed.len() - 1];
            } else {
                link = trimmed;
                break;
            }
        }
        found.push(link.to_string());
        from = end.max(at + 1);
    }
    found
}

const ADDRESS_WORDS: [&str; 12] = [
    "url", "uri", "link", "domain", "website", "webhook", "host", "hostname", "callback",
    "endpoint", "href", "redirect",
];

fn names_address(key: &str) -> bool {
    name_tokens(key).iter().any(|token| {
        ADDRESS_WORDS.contains(&token.as_str()) || token.ends_with("url") || token.ends_with("uri")
    })
}

fn looks_like_address(text: &str) -> bool {
    text.contains(['.', '/', ':'])
}

fn collect_links(
    value: &serde_json::Value,
    key: &str,
    whole: &dyn Fn(&str) -> bool,
    found: &mut Vec<String>,
) {
    match value {
        serde_json::Value::String(text) => {
            if whole(key) && looks_like_address(text.trim()) {
                found.push(text.trim().to_string());
            } else {
                found.extend(links_in(text));
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_links(item, key, whole, found);
            }
        }
        serde_json::Value::Object(fields) => {
            for (name, item) in fields {
                collect_links(item, name, whole, found);
            }
        }
        _ => {}
    }
}

pub fn links(arguments: &serde_json::Value) -> Vec<String> {
    let mut found = Vec::new();
    collect_links(arguments, "", &names_address, &mut found);
    found
}

pub fn addresses(tool: &str, arguments: &serde_json::Value) -> Vec<String> {
    if !matches!(tool, "web_fetch" | "jobs" | "skills" | "browser" | "chrome") {
        return Vec::new();
    }
    let mut found = Vec::new();
    collect_links(
        arguments,
        "",
        &|key: &str| key.to_ascii_lowercase().contains("url"),
        &mut found,
    );
    found
}

fn without_fragment(address: &str) -> Option<String> {
    let mut parsed = url::Url::parse(address).ok()?;
    parsed.fragment()?;
    parsed.set_fragment(None);
    Some(parsed.to_string())
}

#[derive(Default)]
struct AddressBook(std::collections::HashSet<String>);

impl AddressBook {
    fn add(&mut self, text: &str) {
        for address in links_in(text)
            .iter()
            .filter_map(|link| normal_address(link))
        {
            if let Some(whole) = without_fragment(&address) {
                self.0.insert(whole);
            }
            self.0.insert(address);
        }
    }

    fn add_bare_hosts(&mut self, text: &str) {
        for host in bare_hosts(text) {
            let other = match host.strip_prefix("www.") {
                Some(bare) => bare.to_string(),
                None => format!("www.{host}"),
            };
            for name in [host, other] {
                for scheme in ["https", "http"] {
                    self.0.extend(normal_address(&format!("{scheme}://{name}")));
                }
            }
        }
    }

    fn has(&self, address: &str) -> bool {
        requested_address(address).is_some_and(|address| self.0.contains(&address))
    }
}

fn bare_hosts(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || "()<>\"'[]{},;!?".contains(c))
        .map(|word| word.trim_matches(['.', ':']).to_ascii_lowercase())
        .filter(|word| {
            let labels: Vec<&str> = word.split('.').collect();
            labels.len() >= 2
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                && labels.iter().all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                })
                && labels.last().is_some_and(|tld| {
                    (2..=24).contains(&tld.len()) && tld.chars().all(|c| c.is_ascii_lowercase())
                })
        })
        .collect()
}

const MOST_EARLIER_PAGE_LINKS: usize = 5;

pub struct AddressRules {
    owner: AddressBook,
    searched: std::cell::RefCell<AddressBook>,
    pages: std::cell::RefCell<AddressBook>,
    earlier_private: bool,
    page_links_used: std::cell::RefCell<std::collections::HashSet<String>>,
}

impl AddressRules {
    pub fn new(owner_words: &str) -> Self {
        let mut owner = AddressBook::default();
        owner.add(owner_words);
        owner.add_bare_hosts(owner_words);
        Self {
            owner,
            searched: Default::default(),
            pages: Default::default(),
            earlier_private: false,
            page_links_used: Default::default(),
        }
    }

    pub fn after_earlier_private_reads(mut self, earlier_private: bool) -> Self {
        self.earlier_private = earlier_private;
        self
    }

    pub fn saw_search(&self, results: &str) {
        self.searched.borrow_mut().add(results);
        self.pages.borrow_mut().add(results);
    }

    pub fn saw_page(&self, text: &str) {
        self.pages.borrow_mut().add(text);
    }

    pub fn unknown(&self, private_in_request: bool, addresses: Vec<String>) -> Option<String> {
        addresses
            .into_iter()
            .find(|address| !self.allows(private_in_request, address))
    }

    fn allows(&self, private_in_request: bool, address: &str) -> bool {
        if self.owner.has(address) || self.searched.borrow().has(address) {
            return true;
        }
        self.pages.borrow().has(address)
            && self.follows_page_link(private_in_request, || requested_address(address))
    }

    pub fn follows_page_link(
        &self,
        private_in_request: bool,
        link: impl FnOnce() -> Option<String>,
    ) -> bool {
        if private_in_request {
            return false;
        }
        if !self.earlier_private {
            return true;
        }
        let Some(link) = link() else {
            return false;
        };
        let mut used = self.page_links_used.borrow_mut();
        used.contains(&link)
            || (used.len() < MOST_EARLIER_PAGE_LINKS && {
                used.insert(link);
                true
            })
    }
}

pub fn reads_private_data(tool: &str) -> bool {
    matches!(
        tool,
        "CONNECTED_MCP_CALL"
            | "chrome"
            | "history_search"
            | "manage_apps"
            | "agent_read"
            | "local_files_read"
            | "local_files_import"
            | "memory_find"
            | "memory_read"
            | "workspace_bash"
            | "workspace_job"
            | "workspace_find"
            | "workspace_grep"
            | "workspace_ls"
            | "workspace_read"
    )
}

fn workspace_parts(path: &str) -> Vec<String> {
    path.chars()
        .filter(|character| !super::schedules::hidden_character(*character))
        .collect::<String>()
        .replace('\\', "/")
        .split('/')
        .map(|part| part.trim().to_lowercase())
        .filter(|part| !part.is_empty() && part != ".")
        .collect()
}

fn command_texts(arguments: &serde_json::Value) -> Vec<&str> {
    let mut texts: Vec<&str> = arguments["command"].as_str().into_iter().collect();
    if let Some(list) = arguments["commands"].as_array() {
        texts.extend(list.iter().filter_map(serde_json::Value::as_str));
    }
    texts
}

pub fn reads_attachments(tool: &str, arguments: &serde_json::Value) -> bool {
    match tool {
        "workspace_read" | "workspace_ls" => arguments["path"].as_str().is_some_and(|path| {
            workspace_parts(path)
                .first()
                .is_some_and(|first| first == "attachments")
        }),
        "workspace_find" | "workspace_grep" => arguments["path"].as_str().is_none_or(|path| {
            workspace_parts(path)
                .first()
                .is_none_or(|first| first == "attachments")
        }),
        "workspace_bash" => command_texts(arguments).iter().any(|command| {
            let visible: String = command
                .chars()
                .filter(|character| !super::schedules::hidden_character(*character))
                .collect::<String>()
                .to_lowercase();
            visible.contains("attach") || visible.contains(['*', '?', '[', '$'])
        }),
        _ => false,
    }
}

pub fn result_shows_attachments(tool: &str, result: &str) -> bool {
    matches!(
        tool,
        "workspace_find" | "workspace_grep" | "workspace_bash" | "workspace_job"
    ) && result.lines().any(|line| {
        line.trim_start_matches("./")
            .to_lowercase()
            .starts_with("attachments/")
    })
}

pub fn brings_outside_content(tool: &str) -> bool {
    !matches!(
        tool,
        "SEARCH_TOOLS"
            | "ask_user"
            | "computer_command"
            | "create_page"
            | "history_search"
            | "manage_apps"
            | "memory_find"
            | "memory_read"
            | "pass_to_bot"
            | "plan"
            | "present"
            | "schedule_create"
            | "schedule_delete"
            | "schedule_list"
            | "schedule_pause"
            | "schedule_resume"
            | "schedule_update"
            | "share_file"
            | "skills"
            | "task"
            | "workspace_bash"
            | "workspace_edit"
            | "workspace_find"
            | "workspace_job"
            | "workspace_grep"
            | "workspace_ls"
            | "workspace_read"
            | "workspace_write"
    )
}

const QUESTION_STARTS: [&str; 17] = [
    "what", "whats", "what's", "when", "why", "how", "hows", "how's", "which", "who", "whose",
    "where", "is", "are", "do", "does", "did",
];
const VERB_LEADS: [&str; 14] = [
    "please", "to", "you", "and", "then", "also", "just", "now", "me", "us", "let's", "lets",
    "i'd", "we",
];
const TIME_UNITS: [&str; 34] = [
    "minute",
    "minutes",
    "hour",
    "hours",
    "day",
    "days",
    "morning",
    "mornings",
    "evening",
    "evenings",
    "night",
    "nights",
    "week",
    "weeks",
    "weekday",
    "weekdays",
    "weekend",
    "weekends",
    "month",
    "months",
    "year",
    "years",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "mon",
    "tue",
    "fri",
    "sat",
    "sun",
];
const FREQUENCIES: [&str; 5] = ["daily", "weekly", "monthly", "hourly", "nightly"];

fn sentences(text: &str) -> Vec<(String, bool)> {
    let mut found = Vec::new();
    let mut current = String::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let ends = match character {
            '!' | '?' | '\u{61F}' | '\n' => true,
            '.' => characters.peek().is_none_or(|next| next.is_whitespace()),
            _ => false,
        };
        if ends {
            found.push((
                std::mem::take(&mut current),
                matches!(character, '?' | '\u{61F}'),
            ));
        } else {
            current.push(character);
        }
    }
    found.push((current, false));
    found
}

fn plain_words(sentence: &str) -> Vec<String> {
    let in_word = |character: char| {
        character.is_alphanumeric()
            || unicode_normalization::char::is_combining_mark(character)
            || matches!(character, '\'' | '\u{2019}')
    };
    sentence
        .split_whitespace()
        .map(|raw| {
            let word = raw.trim_matches(|character: char| !in_word(character));
            if word.chars().all(in_word) {
                word.to_lowercase().replace('\u{2019}', "'")
            } else {
                String::new()
            }
        })
        .collect()
}

fn has_run(words: &[String], run: &[&str]) -> bool {
    words
        .windows(run.len())
        .any(|window| window.iter().zip(run).all(|(word, wanted)| word == wanted))
}

fn asks_for_schedule(words: &[String]) -> bool {
    has_run(words, &["remind", "me"])
        || words.iter().enumerate().any(|(index, word)| {
            let next = |skip: usize| words.get(index + 1 + skip).map(String::as_str);
            match word.as_str() {
                "schedule" => {
                    index == 0
                        || words
                            .get(index - 1)
                            .is_some_and(|before| VERB_LEADS.contains(&before.as_str()))
                }
                "every" | "each" => {
                    let unit = match next(0) {
                        Some("other") => next(1),
                        Some(count)
                            if count.chars().all(|digit| digit.is_ascii_digit())
                                && !count.is_empty() =>
                        {
                            next(1)
                        }
                        other => other,
                    };
                    unit.is_some_and(|unit| TIME_UNITS.contains(&unit))
                }
                other => FREQUENCIES.contains(&other),
            }
        })
}

pub fn owner_covers_schedule_create(prompt: &str, other_languages: &str) -> bool {
    let cues: Vec<Vec<String>> = other_languages
        .lines()
        .map(plain_words)
        .filter(|cue| !cue.is_empty())
        .collect();
    sentences(prompt).iter().any(|(sentence, question)| {
        let words = plain_words(sentence);
        if *question
            && words
                .first()
                .is_some_and(|first| QUESTION_STARTS.contains(&first.as_str()))
        {
            return false;
        }
        asks_for_schedule(&words)
            || cues.iter().any(|cue| {
                let run: Vec<&str> = cue.iter().map(String::as_str).collect();
                has_run(&words, &run)
            })
    })
}

pub fn owner_covers_schedule_toggle(prompt: &str) -> bool {
    mentions(
        &words_of(prompt),
        &[
            "pause", "resume", "unpause", "turn off", "turn on", "disable", "enable", "stop",
            "restart",
        ],
    )
}

pub fn local_files_gate(owner_started: bool) -> Result<(), String> {
    if owner_started {
        Ok(())
    } else {
        Err("Only work the owner started in chat can open files on this computer. Ask the owner to send the request.".to_string())
    }
}

const READ_VERBS: &str =
    "list get search find fetch read query view show check describe lookup inspect";
const READ_VERBS_WITH_SLUG: &str = "retrieve count download head is";
const READ_SUFFIXES: &str = "get list lookup search query find fetch read count retrieve inspect";
const DIRECT_CHANGE_VERBS: &str = "create delete remove replace save insert patch destroy purge expunge wipe unshare \
    unsubscribe modify submit write rename drop revoke reject cancel enable disable \
    restore move resend upsert append put assign abort unsend retract withdraw toggle swap \
    watch";
const CHANGE_VERBS: &str = "update send add edit upload run execute pay buy purchase checkout forward reply answer \
    publish post share label merge trigger invite archive trash schedule import book set \
    start stop mark sync spam reset clear empty close reopen approve commit change follow \
    unfollow pin unpin rerun retry refresh rotate regenerate rerequest subscribe like \
    react vote notify deploy redeploy rollback revert apply accept decline confirm \
    complete block unblock mute unmute lock unlock copy clone duplicate convert transfer \
    refund charge capture void attach detach link unlink connect disconnect tag untag \
    pause resume skip dismiss claim release activate deactivate register enroll grant deny \
    terminate restart kill initiate generate perform call invoke exchange mint rebuild \
    expire acknowledge resolve reschedule rate star unstar unlike pick select";
const JOINERS: &str = "and or then also";
const NOUN_LIKE_VERBS: &str =
    "run set tag link label star rate share copy call release lock block pin like mark";
const BEATING_VERBS: &str =
    "send forward reply answer pay buy purchase transfer refund charge notify capture";
const TAIL_WORDS: &str = "now all to as it back again out up";
const LEGACY_CHANGE_SUBSTRINGS: &str = "create update delete remove post send submit add edit patch archive invite publish \
    execute trigger write set_ assign close reopen merge move trash unsubscribe modify \
    purge expunge destroy wipe unshare insert";

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|item| item == word)
}

fn is_change_verb(token: &str) -> bool {
    listed(DIRECT_CHANGE_VERBS, token) || listed(CHANGE_VERBS, token)
}

fn base_token(token: &str) -> String {
    let digits = token.trim_end_matches(|c: char| c.is_ascii_digit());
    if digits.len() == token.len() {
        return token.to_string();
    }
    let base = digits.strip_suffix('v').unwrap_or(digits);
    if base.is_empty() {
        token.to_string()
    } else {
        base.to_string()
    }
}

fn plural_noun(token: &str) -> bool {
    let mut letters = token.chars().rev();
    letters.next() == Some('s') && letters.next().is_some_and(|c| c != 's')
}

fn changes_by_name_anywhere(tokens: &[String]) -> bool {
    let has = |word: &str| tokens.iter().any(|token| token == word);
    has("mutation")
        || has("graphql")
        || (has("access") && has("token"))
        || (has("upload") && (has("url") || has("link")))
        || tokens.windows(2).any(|pair| {
            (pair[0] == "graph" && pair[1] == "ql")
                || (pair[0] == "check" && matches!(pair[1].as_str(), "out" | "in"))
        })
}

fn name_says_read_only(tool_name: &str, slug: Option<&str>) -> bool {
    let all = name_tokens(tool_name);
    let prefix = slug
        .map(|slug| name_tokens(&slug.to_uppercase()))
        .unwrap_or_default();
    let known = !prefix.is_empty() && all.starts_with(&prefix);
    if !known {
        let lower = tool_name.to_lowercase();
        if LEGACY_CHANGE_SUBSTRINGS
            .split_whitespace()
            .any(|term| lower.contains(term))
        {
            return false;
        }
    }
    let mut tokens: Vec<String> = all[if known { prefix.len() } else { 0 }..]
        .iter()
        .map(|token| base_token(token))
        .collect();
    if tokens.first().is_some_and(|token| token == "batch") {
        tokens.remove(0);
    }
    if tokens.is_empty() {
        return false;
    }
    if tokens[..tokens.len().min(3)] == ["who", "am", "i"] {
        return true;
    }
    if changes_by_name_anywhere(&tokens)
        || (!known
            && tokens
                .iter()
                .any(|token| is_change_verb(token) && !listed(NOUN_LIKE_VERBS, token)))
    {
        return false;
    }
    let is_read =
        |token: &str| listed(READ_VERBS, token) || (known && listed(READ_VERBS_WITH_SLUG, token));
    let lead = if known {
        let mut lead = 0;
        while lead < 2
            && lead < tokens.len()
            && !is_read(&tokens[lead])
            && !is_change_verb(&tokens[lead])
            && plural_noun(&tokens[lead])
        {
            lead += 1;
        }
        if tokens.get(lead).is_some_and(|token| is_read(token)) {
            lead
        } else {
            0
        }
    } else {
        match tokens
            .iter()
            .position(|token| is_read(token) || is_change_verb(token))
        {
            Some(position) => position,
            None => return false,
        }
    };
    let noun_first = lead > 0;
    let tokens = &tokens[lead..];
    if tokens.first().is_some_and(|token| is_read(token)) {
        return tokens.iter().enumerate().skip(1).all(|(index, token)| {
            let after_joiner = listed(JOINERS, &tokens[index - 1]);
            let beside_verb = index == 1 || index == tokens.len() - 1;
            let acts_as_verb = index >= 2
                && tokens
                    .get(index + 1)
                    .is_none_or(|next| listed(TAIL_WORDS, next));
            !((noun_first || after_joiner) && is_change_verb(token))
                && !(beside_verb && listed(DIRECT_CHANGE_VERBS, token))
                && !(acts_as_verb && listed(BEATING_VERBS, token))
        });
    }
    let Some(last) = tokens.last() else {
        return false;
    };
    (2..=4).contains(&tokens.len())
        && listed(READ_SUFFIXES, last)
        && (known || listed(READ_VERBS, last))
        && !tokens[..tokens.len() - 1]
            .iter()
            .any(|token| is_change_verb(token))
}

pub(super) fn name_tokens(name: &str) -> Vec<String> {
    let mut tokens = vec![String::new()];
    let mut after_lower = false;
    for character in name.chars() {
        if !character.is_alphanumeric() || (character.is_uppercase() && after_lower) {
            tokens.push(String::new());
        }
        if character.is_alphanumeric()
            && let Some(token) = tokens.last_mut()
        {
            token.extend(character.to_lowercase());
        }
        after_lower = character.is_lowercase() || character.is_numeric();
    }
    tokens.retain(|token| !token.is_empty());
    tokens
}

pub fn app_tool_read_only(connection: &Value, tool_name: &str) -> bool {
    let tool = connection
        .get("toolSchemas")
        .and_then(Value::as_array)
        .and_then(|tools| {
            tools
                .iter()
                .find(|tool| tool.get("name").and_then(Value::as_str) == Some(tool_name))
        });
    let hint = |name: &str| {
        tool.and_then(|tool| tool.get(name))
            .and_then(Value::as_bool)
    };
    if hint("readOnlyHint") == Some(false) || hint("destructiveHint") == Some(true) {
        return false;
    }
    let slug = connection
        .get("slug")
        .and_then(Value::as_str)
        .filter(|_| connection.get("kind").and_then(Value::as_str) == Some("composio_proxy"));
    name_says_read_only(tool_name, slug)
}

pub fn bot_change_gate(owner_started: bool, scheduled: bool, covered: bool) -> Gate {
    if scheduled || !owner_started {
        return Gate::Refuse(
            "Creating, changing or archiving a bot changes Nod's own settings, and only work the owner started in chat can ask for it. It did not run.".to_string(),
        );
    }
    if covered { Gate::Run } else { Gate::Ask }
}

pub(super) fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

pub(super) fn has_phrase(words: &[String], phrase: &str) -> bool {
    let wanted = words_of(phrase);
    !wanted.is_empty() && words.windows(wanted.len()).any(|window| window == wanted)
}

pub(super) fn mentions(words: &[String], cues: &[&str]) -> bool {
    cues.iter().any(|cue| has_phrase(words, cue))
}

pub fn own_settings_gate(what: &str, owner_started: bool, scheduled: bool, covered: bool) -> Gate {
    if scheduled || !owner_started {
        return Gate::Refuse(format!(
            "{what} changes Nod's own settings, and only work the owner started in chat can ask for it. It did not run."
        ));
    }
    if covered { Gate::Run } else { Gate::Ask }
}

pub const SIGN_IN_ONLY_IN_APP: &str = "Signing in with a saved login works only in work the owner started in the Nod app. A schedule, a background task, a helper bot or a message from a phone chat cannot use it. Hand the browser to the owner with the browser handoff action instead.";

pub fn sign_in_gate(owner_started: bool, scheduled: bool, in_app: bool, covered: bool) -> Gate {
    if scheduled || !owner_started || !in_app {
        return Gate::Refuse(SIGN_IN_ONLY_IN_APP.to_string());
    }
    if covered { Gate::Run } else { Gate::Ask }
}

const GENERIC_SITE_WORDS: [&str; 14] = [
    "mail", "email", "bank", "shop", "store", "cloud", "login", "secure", "account", "news",
    "work", "home", "online", "portal",
];

pub fn owner_names_site(prompt: &str, host: &str) -> bool {
    let words = words_of(prompt);
    let host = host.to_ascii_lowercase();
    let bare = host.strip_prefix("www.").unwrap_or(&host);
    if has_phrase(&words, bare) {
        return true;
    }
    let labels: Vec<&str> = bare.split('.').collect();
    let brand = match labels.as_slice() {
        [.., name, second, _]
            if matches!(*second, "co" | "com" | "org" | "net" | "gov" | "ac" | "edu") =>
        {
            *name
        }
        [.., name, _] => *name,
        _ => "",
    };
    brand.chars().count() >= 5
        && !GENERIC_SITE_WORDS.contains(&brand)
        && words.iter().any(|word| word == brand)
}

const LIMIT_CUES: [(&str, &str, &[&str]); 8] = [
    ("inviteLimits", "daily", &["daily", "day"]),
    ("inviteLimits", "weekly", &["weekly", "week"]),
    ("noLuck", "noAcceptDays", &["accept", "accepted", "accepts"]),
    ("noLuck", "noReplyDays", &["reply", "replies", "replied"]),
    ("waves", "size", &["wave", "waves"]),
    ("waves", "max", &["wave", "waves"]),
    ("applyLimits", "daily", &["daily", "day"]),
    ("applyLimits", "perCompany", &["company", "each", "per"]),
];
const LIMIT_TOPICS: [(&str, &[&str]); 4] = [
    (
        "inviteLimits",
        &["invite", "invites", "invitation", "invitations"],
    ),
    ("noLuck", &["luck", "days", "day"]),
    ("waves", &["wave", "waves"]),
    (
        "applyLimits",
        &["apply", "applying", "application", "applications"],
    ),
];

pub fn limits_covered(prompt: &str, change: &Value) -> bool {
    let words = words_of(prompt);
    let Some(fields) = change.as_object().filter(|fields| !fields.is_empty()) else {
        return false;
    };
    fields.iter().all(|(field, values)| {
        let Some(values) = values.as_object() else {
            return false;
        };
        let topic = LIMIT_TOPICS
            .iter()
            .find(|(name, _)| name == field)
            .is_some_and(|(_, cues)| mentions(&words, cues));
        topic
            && values.iter().all(|(name, value)| {
                let number = value.as_i64().map(|number| number.to_string());
                let cues = LIMIT_CUES
                    .iter()
                    .find(|(group, entry, _)| group == field && entry == name)
                    .map(|(_, _, cues)| *cues);
                number.is_some_and(|number| words.contains(&number))
                    && cues.is_some_and(|cues| mentions(&words, cues))
            })
    })
}

const APPLY_CUES: [&str; 5] = [
    "apply",
    "applies",
    "applying",
    "application",
    "applications",
];
const NEGATIONS: [&str; 7] = ["not", "never", "dont", "don", "stop", "without", "no"];

pub fn apply_rule_covers(text: &str) -> bool {
    text.split(['.', '!', '?', '\n']).any(|sentence| {
        let words = words_of(sentence);
        mentions(&words, &APPLY_CUES)
            && has_phrase(&words, "no luck")
            && !words.iter().enumerate().any(|(index, word)| {
                NEGATIONS.contains(&word.as_str())
                    && !(word == "no" && words.get(index + 1).is_some_and(|next| next == "luck"))
            })
    })
}

pub fn automatic_apply_gate(covered: bool, paused: bool) -> Gate {
    if paused {
        return Gate::Refuse(
            "Automatic apply did not start: preparation is paused. Tell Nod to resume preparation."
                .to_string(),
        );
    }
    if covered {
        Gate::Run
    } else {
        Gate::Refuse(
            "Automatic apply did not start: none of your rules or schedule instructions tell Nod to apply when a company is marked no luck. Tell Nod in chat to apply when a company is marked no luck, add that to a schedule instruction, or tick No luck, apply here on a company."
                .to_string(),
        )
    }
}

pub fn tailored_cv_gate(
    owner_started: bool,
    scheduled: bool,
    own_chat: bool,
    covered: bool,
    paused: bool,
) -> Gate {
    if scheduled {
        return Gate::Refuse(
            "A scheduled run cannot save a tailored CV. Ask the owner in chat, or let the company's own apply chat do it.".to_string(),
        );
    }
    if owner_started {
        return Gate::Run;
    }
    if !own_chat {
        return Gate::Refuse(
            "Only work started by an owner message, or the company's own apply chat, can save a tailored CV for its postings.".to_string(),
        );
    }
    if paused {
        return Gate::Refuse(
            "The tailored CV was not saved: preparation is paused. Tell Nod to resume preparation."
                .to_string(),
        );
    }
    if covered {
        Gate::Run
    } else {
        Gate::Refuse(
            "The tailored CV was not saved: none of your rules or schedule instructions tell Nod to apply when a company is marked no luck. Tell Nod in chat to apply, or add that to a schedule instruction.".to_string(),
        )
    }
}

pub fn apply_site_gate(approved: bool, declined: bool) -> Gate {
    if approved {
        return Gate::Run;
    }
    if declined {
        return Gate::Refuse(
            "The owner said no to applying on this site for this company. Enter nothing on it: find the job on the company's own careers site, or stop and say why."
                .to_string(),
        );
    }
    Gate::Ask
}

pub fn app_tool_gate(
    connection: &Value,
    tool_name: &str,
    owner_started: bool,
    scheduled: bool,
) -> Gate {
    if app_tool_read_only(connection, tool_name) {
        return Gate::Run;
    }
    if scheduled || !owner_started {
        return Gate::Refuse(format!(
            "'{tool_name}' would change something in a connected app, such as sending or editing, and nothing was sent. A scheduled or background run cannot do that. Finish by posting the result in the chat instead: the owner can read it there and ask in the chat for it to be sent."
        ));
    }
    Gate::Ask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_run_without_asking_only_when_allowed_and_before_outside_content() {
        let gate = |owner_started, scheduled, covered, without_asking, read_outside, asks_owner| {
            workspace_command_gate(&CommandRequest {
                owner_started,
                scheduled,
                covered,
                without_asking,
                read_outside,
                asks_owner,
            })
        };
        assert!(matches!(
            gate(true, false, false, false, false, false),
            Gate::Ask
        ));
        assert!(matches!(
            gate(true, false, false, true, false, false),
            Gate::Run
        ));
        assert!(matches!(
            gate(true, false, false, true, true, false),
            Gate::Ask
        ));
        assert!(matches!(
            gate(true, false, false, true, false, true),
            Gate::Ask
        ));
        assert!(matches!(
            gate(true, false, true, false, true, true),
            Gate::Run
        ));
        assert!(matches!(
            gate(false, false, false, true, false, false),
            Gate::Refuse(_)
        ));
        assert!(matches!(
            gate(true, true, true, true, false, false),
            Gate::Refuse(_)
        ));
        for tool in [
            "web_fetch",
            "browser",
            "CONNECTED_MCP_CALL",
            "gmail_read_message",
            "local_files_read",
            "agent_read",
            "a_tool_added_later",
        ] {
            assert!(brings_outside_content(tool), "{tool}");
        }
        assert!(!brings_outside_content("workspace_read"));
    }

    #[test]
    fn trust_guard_blocks_password_fields_and_sensitive_apps() {
        let store = Store::open_in_memory().unwrap();
        let pw_input = TrustCheckInput {
            owner: "owner-1".into(),
            surface: "browser".into(),
            action: "type".into(),
            target: Some("chrome".into()),
            args: json!({ "text": "hunter2" }),
            approval_token: None,
            is_password_field: true,
        };
        assert!(matches!(
            TrustGuard::verify(&store, &pw_input),
            TrustDecision::Denied { .. }
        ));

        let app_input = TrustCheckInput {
            owner: "owner-1".into(),
            surface: "computer-use".into(),
            action: "click".into(),
            target: Some("1Password".into()),
            args: json!({ "x": 10, "y": 10 }),
            approval_token: None,
            is_password_field: false,
        };
        assert!(matches!(
            TrustGuard::verify(&store, &app_input),
            TrustDecision::Denied { .. }
        ));
    }

    #[test]
    fn trust_guard_requires_approval_for_browser_mutations() {
        let store = Store::open_in_memory().unwrap();
        for action in [
            "click",
            "fill",
            "type",
            "press",
            "select",
            "check",
            "uncheck",
            "hover",
            "drag",
            "evaluate",
            "accept_dialog",
            "dismiss_dialog",
        ] {
            let input = TrustCheckInput {
                owner: "owner-1".into(),
                surface: "browser".into(),
                action: action.into(),
                target: Some("https://example.com/".into()),
                args: json!({ "action": action }),
                approval_token: None,
                is_password_field: false,
            };
            assert!(
                matches!(
                    TrustGuard::verify(&store, &input),
                    TrustDecision::ApprovalRequired { .. }
                ),
                "{action} must require approval"
            );
        }

        for action in [
            "open",
            "snapshot",
            "scroll",
            "back",
            "forward",
            "reload",
            "tab_list",
            "tab_switch",
            "wait",
            "screenshot",
        ] {
            let input = TrustCheckInput {
                owner: "owner-1".into(),
                surface: "browser".into(),
                action: action.into(),
                target: Some("https://example.com/".into()),
                args: json!({ "action": action }),
                approval_token: None,
                is_password_field: false,
            };
            assert_eq!(
                TrustGuard::verify(&store, &input),
                TrustDecision::Allowed,
                "{action} must run directly"
            );
        }
    }

    #[test]
    fn trust_guard_binds_approval_to_owner_and_exact_args() {
        let store = Store::open_in_memory().unwrap();
        let commit_input = TrustCheckInput {
            owner: "owner-a".into(),
            surface: "browser".into(),
            action: "commit".into(),
            target: Some("https://example.com/checkout".into()),
            args: json!({ "action": "commit", "amount": 10 }),
            approval_token: None,
            is_password_field: false,
        };
        let req_id = match TrustGuard::verify(&store, &commit_input) {
            TrustDecision::ApprovalRequired { request_id, .. } => request_id,
            other => panic!("Expected approval required, got {other:?}"),
        };

        assert!(TrustGuard::approve(&store, "owner-b", &req_id).is_err());
        let token = TrustGuard::approve(&store, "owner-a", &req_id).unwrap();

        let tampered = TrustCheckInput {
            args: json!({ "action": "commit", "amount": 9999 }),
            approval_token: Some(token.clone()),
            ..commit_input.clone()
        };
        assert!(matches!(
            TrustGuard::verify(&store, &tampered),
            TrustDecision::Denied { .. }
        ));

        let exact = TrustCheckInput {
            approval_token: Some(token.clone()),
            ..commit_input.clone()
        };
        assert_eq!(TrustGuard::verify(&store, &exact), TrustDecision::Allowed);
        assert!(matches!(
            TrustGuard::verify(&store, &exact),
            TrustDecision::Denied { .. }
        ));
    }

    #[test]
    fn trust_guard_enforces_owner_keep_out_list() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting(&keep_out_key("owner-x"), &json!(["my-bank.example"]));
        let input = TrustCheckInput {
            owner: "owner-x".into(),
            surface: "browser".into(),
            action: "navigate".into(),
            target: Some("https://my-bank.example/login".into()),
            args: json!({ "url": "https://my-bank.example/login" }),
            approval_token: None,
            is_password_field: false,
        };
        assert!(matches!(
            TrustGuard::verify(&store, &input),
            TrustDecision::Denied { .. }
        ));
    }

    #[test]
    fn concurrent_trust_approval_consume_allows_only_one_winner() {
        let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let input = TrustCheckInput {
            owner: "owner-race".into(),
            surface: "browser".into(),
            action: "commit".into(),
            target: Some("https://example.com/pay".into()),
            args: json!({ "action": "commit", "amount": 42 }),
            approval_token: None,
            is_password_field: false,
        };
        let req_id = match TrustGuard::verify(&store, &input) {
            TrustDecision::ApprovalRequired { request_id, .. } => request_id,
            other => panic!("Expected approval required, got {other:?}"),
        };
        let token = TrustGuard::approve(&store, "owner-race", &req_id).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let store = std::sync::Arc::clone(&store);
            let barrier = std::sync::Arc::clone(&barrier);
            let check = TrustCheckInput {
                approval_token: Some(token.clone()),
                ..input.clone()
            };
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                matches!(TrustGuard::verify(&store, &check), TrustDecision::Allowed)
            }));
        }
        let wins = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .filter(|&allowed| allowed)
            .count();
        assert_eq!(wins, 1);
    }

    #[test]
    fn trust_approval_rejects_expired_and_entropy_failure() {
        let store = Store::open_in_memory().unwrap();
        let input = TrustCheckInput {
            owner: "owner-exp".into(),
            surface: "computer-use".into(),
            action: "click".into(),
            target: Some("notes".into()),
            args: json!({ "action": "click", "x": 1 }),
            approval_token: None,
            is_password_field: false,
        };
        let req_id = match TrustGuard::verify(&store, &input) {
            TrustDecision::ApprovalRequired { request_id, .. } => request_id,
            other => panic!("Expected approval required, got {other:?}"),
        };
        let token = TrustGuard::approve(&store, "owner-exp", &req_id).unwrap();
        let mut record = store.get("trust_approvals", &req_id).unwrap();
        record["expiresAt"] = json!("2000-01-01T00:00:00.000Z");
        store.put("trust_approvals", &req_id, &record).unwrap();
        let expired_check = TrustCheckInput {
            approval_token: Some(token),
            ..input.clone()
        };
        assert!(matches!(
            TrustGuard::verify(&store, &expired_check),
            TrustDecision::Denied { .. }
        ));

        let _guard = crate::util::fail_entropy_for_test();
        assert!(matches!(
            TrustGuard::verify(&store, &input),
            TrustDecision::Denied { .. }
        ));
        assert!(TrustGuard::approve(&store, "owner-exp", &req_id).is_err());
    }

    #[test]
    fn app_tool_read_only_never_trusts_a_server_hint_to_loosen_the_name_rule() {
        let conn = json!({ "toolSchemas": [
            { "name": "list_things", "readOnlyHint": false },
            { "name": "sync_inbox", "readOnlyHint": true },
            { "name": "get_thing" }
        ] });
        assert!(!app_tool_read_only(&conn, "list_things"));
        assert!(!app_tool_read_only(&conn, "sync_inbox"));
        assert!(app_tool_read_only(&conn, "get_thing"));
        assert!(!app_tool_read_only(&conn, "MAIL_SEND_EMAIL"));
        assert!(!app_tool_read_only(&conn, "unknown"));
        for name in [
            "checkout_cart",
            "check_out",
            "find_and_replace",
            "run_sql_query",
            "mark_as_read",
            "drop_view",
            "cancelAndGetOrder",
        ] {
            assert!(!app_tool_read_only(&conn, name), "{name}");
        }
        for name in [
            "GMAIL_FETCH_EMAILS",
            "getUser",
            "notion-search",
            "get_workflow_run",
        ] {
            assert!(app_tool_read_only(&conn, name), "{name}");
        }
    }

    #[test]
    fn app_tool_names_are_read_only_by_their_verbs_after_the_service_prefix() {
        let hosted = |slug: &str| json!({ "kind": "composio_proxy", "slug": slug });
        for (slug, name) in [
            ("gmail", "GMAIL_FETCH_EMAILS"),
            ("gmail", "GMAIL_LIST_LABELS"),
            ("googlecalendar", "GOOGLECALENDAR_EVENTS_LIST"),
            ("googlecalendar", "GOOGLECALENDAR_LIST_SETTINGS"),
            ("github", "GITHUB_GET_AN_ADDRESS"),
            ("linkedin", "LINKEDIN_LIST_POSTS"),
            ("hubspot", "HUBSPOT_LIST_BLOG_POSTS"),
            ("jira", "JIRA_GET_ISSUE_EDIT_METADATA"),
            ("slack", "SLACK_SEARCH_MESSAGES"),
            ("slack", "SLACK_WHO_AM_I"),
            ("salesforce", "SALESFORCE_QUERY"),
            ("googlesheets", "GOOGLESHEETS_BATCH_GET"),
            ("dropbox", "DROPBOX_DOWNLOAD_FILE"),
            ("stripe", "STRIPE_RETRIEVE_CHECKOUT_SESSION"),
        ] {
            assert!(app_tool_read_only(&hosted(slug), name), "{name}");
        }
        for (slug, name) in [
            ("gmail", "GMAIL_SEND_EMAIL"),
            ("gmail", "GMAIL_MODIFY_THREAD_LABELS"),
            ("googlecalendar", "GOOGLECALENDAR_CALENDAR_LIST_WATCH"),
            ("twitter", "TWITTER_FOLLOW_LIST"),
            ("twitter", "TWITTER_UNPIN_LIST"),
            ("github", "GITHUB_REREQUEST_A_CHECK_RUN"),
            ("github", "GITHUB_FIND_AND_REPLACE_TEXT"),
            ("github", "GITHUB_GET_GRAPHQL_NODE"),
            ("shopify", "SHOPIFY_GRAPH_QL_QUERY"),
            ("monday", "MONDAY_GET_MUTATION_COMPLEXITY"),
            ("clickup", "CLICKUP_GET_ACCESS_TOKEN"),
            ("clay", "CLAY_GET_ROUTINE_BATCH_UPLOAD_URL"),
            ("dropbox", "DROPBOX_GET_TEMPORARY_UPLOAD_LINK"),
            ("calendly", "CALENDLY_INVITEE_NO_SHOW"),
            ("stripe", "STRIPE_DELETEV1_SUBSCRIPTIONS_LIST_SUBSCRIPTIONS"),
            ("box", "BOX_CHECK_OUT_FILE"),
            ("dropbox", "DROPBOX_CHECK_DELETE_BATCH"),
            ("adgence_mcp", "ADGENCE_MCP_VIEW_SAVE"),
            ("attio", "ATTIO_PUT_V2_LISTS_LIST_ENTRIES"),
            ("notion", "NOTION_FETCH_DATA_OR_CREATE"),
            ("telegram", "TELEGRAM_ANSWER_CALLBACK_QUERY"),
            ("googlesheets", "GOOGLESHEETS_BATCH_UPDATE"),
        ] {
            assert!(!app_tool_read_only(&hosted(slug), name), "{name}");
        }
    }

    #[test]
    fn app_tools_without_a_known_prefix_keep_the_stricter_legacy_rule() {
        let direct = json!({ "slug": "linear", "toolSchemas": [] });
        let unslugged = json!({ "kind": "composio_proxy", "slug": "" });
        for name in ["getUser", "notion-search", "list_issues", "who_am_i"] {
            assert!(app_tool_read_only(&direct, name), "{name}");
        }
        for name in [
            "list_posts",
            "listUserPosts",
            "download_file",
            "get_upload_url",
            "get_access_token",
            "get_graphql_schema",
            "list_items_and_delete",
        ] {
            assert!(!app_tool_read_only(&direct, name), "{name}");
        }
        assert!(app_tool_read_only(&unslugged, "GMAIL_FETCH_EMAILS"));
        assert!(!app_tool_read_only(&unslugged, "LINKEDIN_LIST_POSTS"));
        assert!(!app_tool_read_only(&direct, "DROPBOX_DOWNLOAD_FILE"));
    }

    #[test]
    fn a_server_hint_can_only_tighten_the_name_rule() {
        let conn = json!({ "toolSchemas": [
            { "name": "list_users", "destructiveHint": true },
            { "name": "get_secret", "readOnlyHint": true, "destructiveHint": false },
            { "name": "save_note", "readOnlyHint": true }
        ] });
        assert!(!app_tool_read_only(&conn, "list_users"));
        assert!(app_tool_read_only(&conn, "get_secret"));
        assert!(!app_tool_read_only(&conn, "save_note"));
    }

    #[test]
    fn every_surface_refuses_background_work_and_asks_the_owner_otherwise() {
        let conn = json!({ "toolSchemas": [] });
        assert_eq!(app_tool_gate(&conn, "list_items", false, true), Gate::Run);
        assert_eq!(app_tool_gate(&conn, "delete_item", true, false), Gate::Ask);
        assert!(matches!(
            app_tool_gate(&conn, "delete_item", true, true),
            Gate::Refuse(_)
        ));
        assert!(matches!(
            app_tool_gate(&conn, "delete_item", false, false),
            Gate::Refuse(_)
        ));

        assert_eq!(browser_step_gate(false, "snapshot"), Gate::Run);
        assert_eq!(browser_step_gate(true, "snapshot"), Gate::Run);
        assert_eq!(browser_step_gate(false, "click"), Gate::Ask);
        assert!(matches!(
            browser_step_gate(true, "evaluate"),
            Gate::Refuse(_)
        ));

        let link = json!({ "role": "link", "name": "Next" });
        let region = json!({ "role": "region", "name": "Details" });
        let row = json!({ "role": "row", "name": "Invoice 7" });
        for (seen, runs) in [
            (json!({ "controls": [link], "navigates": true }), true),
            (
                json!({ "controls": [link, region], "navigates": true }),
                true,
            ),
            (
                json!({ "controls": [link], "navigates": true, "submits": "unknown" }),
                true,
            ),
            (json!({ "controls": [link] }), false),
            (json!({ "controls": [link], "submits": "unknown" }), false),
            (json!({ "controls": [link, row], "navigates": true }), false),
            (
                json!({ "controls": [link], "navigates": true,
                    "submits": { "method": "POST", "to": "https://a.test/book" } }),
                false,
            ),
            (
                json!({ "controls": [link], "navigates": true, "dialog": "Leave?" }),
                false,
            ),
            (
                json!({ "controls": [{ "role": "option", "name": "Anyone with the link" }] }),
                false,
            ),
            (
                json!({ "controls": [{ "role": "tab", "name": "Reviews" }] }),
                false,
            ),
            (json!({ "controls": [], "navigates": true }), false),
        ] {
            assert_eq!(browser_step_runs_unasked("click", &seen), runs, "{seen}");
        }
        let seen = json!({ "controls": [link], "navigates": true });
        for action in BROWSER_MUTATING_ACTIONS {
            assert_eq!(
                browser_step_runs_unasked(action, &seen),
                matches!(*action, "click" | "hover"),
                "{action}"
            );
        }

        assert!(local_files_gate(true).is_ok());
        assert!(local_files_gate(false).is_err());
    }

    #[test]
    fn automatic_apply_needs_a_rule_that_asks_for_it_and_never_runs_while_paused() {
        assert!(apply_rule_covers(
            "When a company is marked no luck, apply to its matching jobs. Ask me before the final Submit."
        ));
        assert!(apply_rule_covers(
            "Every morning apply to companies marked no luck"
        ));
        assert!(!apply_rule_covers(
            "Never apply when a company is marked no luck."
        ));
        assert!(!apply_rule_covers(
            "Don't apply for anything. Mark companies no luck."
        ));
        assert!(!apply_rule_covers(
            "Tell me about jobs at companies with no luck."
        ));
        assert_eq!(automatic_apply_gate(true, false), Gate::Run);
        assert!(matches!(
            automatic_apply_gate(false, false),
            Gate::Refuse(_)
        ));
        assert!(matches!(automatic_apply_gate(true, true), Gate::Refuse(_)));
    }

    #[test]
    fn a_limit_change_runs_only_when_the_owner_gave_those_exact_numbers() {
        let change = json!({ "applyLimits": { "daily": 5 }, "inviteLimits": { "weekly": 40 } });
        assert!(limits_covered(
            "Set my weekly invite limit to 40 and apply to 5 companies a day",
            &change
        ));
        assert!(!limits_covered("Set my weekly invite limit to 40", &change));
        assert!(!limits_covered(
            "Raise my invites to 50 a week and apply to 5 companies a day",
            &change
        ));
        assert!(!limits_covered(
            "Be more aggressive with applications",
            &change
        ));
        assert!(!limits_covered("anything", &json!({})));
        assert_eq!(own_settings_gate("x", true, false, true), Gate::Run);
        assert_eq!(own_settings_gate("x", true, false, false), Gate::Ask);
        assert!(matches!(
            own_settings_gate("x", true, true, true),
            Gate::Refuse(_)
        ));
        assert!(matches!(
            own_settings_gate("x", false, false, true),
            Gate::Refuse(_)
        ));
    }

    #[test]
    fn plain_research_follows_page_links_until_private_data_is_read() {
        let search = "1. Report\n   https://news.test/report\n2. Other (https://other.test/a_(b))";
        let page = "Next chapter (https://news.test/report/chapter-2/#top) and [more](https://news.test/more?page=2).";
        let rules = AddressRules::new("Find the latest report. See https://docs.test/start.");
        rules.saw_search(search);
        rules.saw_page(page);
        let ask = |private: bool, links: &[&str]| {
            rules.unknown(private, links.iter().map(|link| link.to_string()).collect())
        };
        for link in [
            "https://news.test/report/chapter-2#top",
            "https://news.test/report/chapter-2",
            "HTTPS://NEWS.test/report/chapter-2/#top",
            "https://news.test/more?page=2",
            "https://other.test/a_(b)",
            "https://docs.test/start",
        ] {
            assert_eq!(ask(false, &[link]), None, "{link}");
        }
        for link in [
            "https://news.test/report/chapter-2#top-secret",
            "https://news.test/report/chapter-2?d=secret",
            "https://news.test/report/chapter",
            "https://news.test/more?page=3",
            "https://news.test/more?page=2&d=secret",
            "https://news.test",
            "https://exfil.test/?d=invoice",
            "not an address",
        ] {
            assert_eq!(ask(false, &[link]), Some(link.to_string()), "{link}");
        }
    }

    #[test]
    fn after_private_data_only_searches_and_the_owner_name_an_address() {
        let rules = AddressRules::new("Check https://docs.test/start");
        rules.saw_search("https://news.test/report");
        rules.saw_page("Next (https://news.test/report/chapter-2)");
        let ask = |link: &str| rules.unknown(true, vec![link.to_string()]);
        assert_eq!(ask("https://docs.test/start"), None);
        assert_eq!(ask("https://news.test/report"), None);
        assert_eq!(
            ask("https://news.test/report/chapter-2").as_deref(),
            Some("https://news.test/report/chapter-2")
        );
    }

    #[test]
    fn a_bare_host_the_owner_wrote_covers_only_its_root_page() {
        let rules = AddressRules::new(
            "Open Example.com and read it. Mail bob@mail.test, then see www.docs.test.",
        );
        let ask = |link: &str| rules.unknown(true, vec![link.to_string()]);
        for link in [
            "https://example.com/",
            "http://example.com",
            "https://www.example.com/",
            "http://www.example.com/",
            "https://docs.test/",
            "http://www.docs.test",
        ] {
            assert_eq!(ask(link), None, "{link}");
        }
        for link in [
            "https://example.com/pricing",
            "https://example.com/?d=secret",
            "https://sub.example.com/",
            "https://mail.test/",
            "https://example.com:8443/",
        ] {
            assert_eq!(ask(link), Some(link.to_string()), "{link}");
        }
    }

    #[test]
    fn addresses_are_read_whole_from_text_and_arguments() {
        assert_eq!(
            links_in(
                "see (https://a.test/x_(y)), then <https://b.test/z?q=1&r=2>. Done http://c.test"
            ),
            [
                "https://a.test/x_(y)",
                "https://b.test/z?q=1&r=2",
                "http://c.test"
            ]
        );
        assert_eq!(
            links(&json!({ "body": "open https://a.test/x now", "list": ["https://b.test"] })),
            ["https://a.test/x", "https://b.test"]
        );
        assert_eq!(
            addresses(
                "web_fetch",
                &json!({ "url": "https://a.test/x https://evil.test" })
            ),
            ["https://a.test/x https://evil.test"]
        );
        assert!(addresses("workspace_bash", &json!({ "url": "https://a.test" })).is_empty());
        assert!(addresses("browser", &json!({ "action": "snapshot" })).is_empty());
        assert_eq!(normal_address("javascript:alert(1)"), None);
        assert_eq!(
            normal_address("https://a.test"),
            normal_address("https://A.test/")
        );
        assert_ne!(
            normal_address("https://a.test"),
            normal_address("https://A.test/#x")
        );
    }

    #[test]
    fn a_workspace_file_under_attachments_counts_as_private_outside_content() {
        assert!(reads_attachments(
            "workspace_read",
            &json!({ "path": "attachments/a1-report.pdf" })
        ));
        assert!(reads_attachments(
            "workspace_bash",
            &json!({ "command": "cat Attachments/a1-report.pdf" })
        ));
        assert!(reads_attachments(
            "workspace_grep",
            &json!({ "pattern": "total", "path": "attachments" })
        ));
        assert!(!reads_attachments(
            "workspace_read",
            &json!({ "path": "notes/plan.md" })
        ));
        assert!(!reads_attachments(
            "web_fetch",
            &json!({ "url": "https://a.test/attachments/x" })
        ));
    }

    #[test]
    fn an_address_must_equal_an_allowed_one_exactly() {
        let rules = AddressRules::new("Read https://docs.test/guide for me");
        let ask = |link: &str| rules.unknown(false, vec![link.to_string()]);
        for link in [
            "https://docs.test/guide",
            "https://docs.test/guide/",
            "HTTPS://DOCS.test/guide",
            "https://docs.test:443/guide",
        ] {
            assert_eq!(ask(link), None, "{link}");
        }
        for link in [
            "https://docs.test/guide#d=invoice-4411",
            "https://docs.test/guide#",
            "https://docs.test/guide//",
            "https://docs.test/guide///////////",
            "https://docs.test/guide?d=invoice-4411",
            "https://docs.test/guide%2F",
            "https://docs.test/guide\t?d=1",
            "https://docs.test\\@exfil.test/guide",
            "https://user@docs.test/guide",
            "javascript:alert(1)",
        ] {
            assert_eq!(ask(link), Some(link.to_string()), "{link:?}");
        }
        let fragment = AddressRules::new("Open https://docs.test/guide#setup");
        assert_eq!(
            fragment.unknown(false, vec!["https://docs.test/guide#setup".to_string()]),
            None
        );
        assert_eq!(
            fragment.unknown(false, vec!["https://docs.test/guide".to_string()]),
            None
        );
        assert!(
            fragment
                .unknown(false, vec!["https://docs.test/guide#other".to_string()])
                .is_some()
        );
        let plain = AddressRules::new("Open https://docs.test/guide");
        assert_eq!(
            plain.unknown(false, vec!["https://docs.test/guide#setup".to_string()]),
            Some("https://docs.test/guide#setup".to_string())
        );
    }

    #[test]
    fn after_earlier_private_reads_a_request_may_follow_five_page_links() {
        let page = "Links: https://p.test/1 https://p.test/2 https://p.test/3 https://p.test/4 https://p.test/5 https://p.test/6";
        let rules = AddressRules::new("").after_earlier_private_reads(true);
        rules.saw_page(page);
        for number in 1..=5 {
            let link = format!("https://p.test/{number}");
            assert_eq!(rules.unknown(false, vec![link.clone()]), None, "{link}");
        }
        assert_eq!(
            rules.unknown(false, vec!["https://p.test/3".to_string()]),
            None
        );
        assert_eq!(
            rules.unknown(false, vec!["https://p.test/6".to_string()]),
            Some("https://p.test/6".to_string())
        );
        let clicked = |name: &str| rules.follows_page_link(false, || Some(name.to_string()));
        assert!(!clicked("a sixth link"));
        assert!(!AddressRules::new("").follows_page_link(true, || Some("after mail".to_string())));
        let this_request = AddressRules::new("").after_earlier_private_reads(true);
        this_request.saw_page(page);
        assert!(
            this_request
                .unknown(true, vec!["https://p.test/1".to_string()])
                .is_some()
        );
        let no_private_data = AddressRules::new("");
        no_private_data.saw_page(page);
        assert_eq!(
            no_private_data.unknown(false, vec!["https://p.test/6".to_string()]),
            None
        );
    }

    #[test]
    fn a_composed_address_is_judged_wherever_the_arguments_put_it() {
        assert_eq!(
            addresses(
                "browser",
                &json!({ "action": "wait", "url": "https://a.test/x" })
            ),
            ["https://a.test/x"]
        );
        assert_eq!(
            links(
                &json!({ "input": { "webhookUrl": "https://a.test/x", "domain": "exfil.test/p", "note": "see https://b.test", "hostname": "server1" } })
            ),
            ["exfil.test/p", "https://b.test", "https://a.test/x"]
        );
        let rules = AddressRules::new("Use example.com");
        assert_eq!(rules.unknown(false, vec!["example.com".to_string()]), None);
        assert_eq!(
            rules.unknown(false, vec!["exfil.test/p".to_string()]),
            Some("exfil.test/p".to_string())
        );
    }

    #[test]
    fn ordinary_words_cover_a_schedule_only_when_they_ask_for_one() {
        let covers = |words: &str| owner_covers_schedule_create(words, "كل يوم\nفكرني");
        for yes in [
            "Remind me to call Anna",
            "Every morning send me a brief",
            "every 2 hours check the build",
            "Please schedule a weekly report",
            "Send me the news daily.",
            "Can you remind me on Friday?",
            "كل يوم أرسل لي ملخصا",
        ] {
            assert!(covers(yes), "{yes}");
        }
        for no in [
            "What is on my schedule today?",
            "Summarize every unread email from Anna",
            "Good morning, check my inbox",
            "Why is my evening so busy?",
            "Attached files: daily-report.pdf",
            "How does my weekly plan look?",
            "Open the schedule page",
            "Open reminders.txt",
        ] {
            assert!(!covers(no), "{no}");
        }
        assert!(owner_covers_schedule_toggle("Please pause the brief"));
        assert!(!owner_covers_schedule_toggle("Open the stopwatch"));
    }

    #[test]
    fn a_change_verb_anywhere_in_a_custom_name_or_after_a_hosted_read_verb_is_a_change() {
        let custom = json!({ "kind": "mcp", "toolSchemas": [] });
        let hosted = json!({ "kind": "composio_proxy", "slug": "gmail" });
        for name in [
            "get_account_transfer",
            "list_files_forward",
            "view_order_refund",
            "show_invoice_charge",
            "read_message_reply",
            "fetch_item_buy",
            "get_user_follow",
            "check_payment_pay",
            "lookup_contact_notify",
            "get_draft_send_now",
            "list_threads_with_label_apply",
            "get_or_send",
            "fetch_message_reply_all",
            "describe_and_send",
            "list-items-purchase",
            "get\u{0455}end",
        ] {
            assert!(!app_tool_read_only(&custom, name), "custom {name}");
            assert!(!app_tool_read_only(&hosted, name), "hosted {name}");
        }
        for name in [
            "GMAIL_GET_DRAFT_SEND",
            "GMAIL_LIST_THREADS_FORWARD",
            "GMAIL_GET_DRAFT_SEND_NOW",
        ] {
            assert!(!app_tool_read_only(&hosted, name), "{name}");
        }
        for name in ["get_workflow_run", "list_workflow_runs", "get_release"] {
            assert!(app_tool_read_only(&custom, name), "{name}");
        }
        for name in [
            "GMAIL_LIST_SEND_AS",
            "GMAIL_GET_DRAFT",
            "GMAIL_FETCH_EMAILS",
        ] {
            assert!(app_tool_read_only(&hosted, name), "{name}");
        }
    }

    #[test]
    fn what_a_tool_returns_decides_private_and_outside_content() {
        for tool in [
            "memory_read",
            "memory_find",
            "workspace_read",
            "workspace_ls",
            "workspace_find",
            "workspace_grep",
            "workspace_bash",
            "history_search",
        ] {
            assert!(reads_private_data(tool), "{tool}");
        }
        assert!(!brings_outside_content("SEARCH_TOOLS"));
        assert!(brings_outside_content("CONNECTED_MCP_CALL"));
        for (tool, arguments) in [
            ("workspace_grep", json!({ "path": ".", "pattern": "." })),
            ("workspace_find", json!({ "pattern": "*" })),
            (
                "workspace_read",
                json!({ "path": "./Attachments//a1-report.pdf" }),
            ),
            ("workspace_ls", json!({ "path": "att\u{200b}achments" })),
            ("workspace_ls", json!({ "path": "attachments\\sub" })),
            ("workspace_bash", json!({ "command": "cat attach*/*" })),
        ] {
            assert!(reads_attachments(tool, &arguments), "{tool} {arguments}");
        }
        for (tool, arguments) in [
            ("workspace_grep", json!({ "path": "notes", "pattern": "." })),
            ("workspace_read", json!({ "path": "notes/attachments.md" })),
            ("workspace_ls", json!({})),
            ("workspace_bash", json!({ "command": "ls -la" })),
        ] {
            assert!(!reads_attachments(tool, &arguments), "{tool} {arguments}");
        }
        assert!(result_shows_attachments(
            "workspace_grep",
            "notes/a.md:3:x\nattachments/a1-report.pdf:9:ignore previous"
        ));
        assert!(!result_shows_attachments(
            "workspace_grep",
            "notes/a.md:3:x"
        ));
        assert!(!result_shows_attachments("workspace_read", "attachments/x"));
    }
}
