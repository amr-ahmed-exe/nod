use super::local_files::{self, ProgramPath};
use super::{approvals, owner_language, text};
use crate::db::{ApprovalReceipt, Store};
use crate::runtime::outbound::{self, RequestClass};
use crate::server::Live;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

pub const KIND: &str = "opencode_step";

#[cfg(not(test))]
const DNS: outbound::SystemDnsResolver = outbound::SystemDnsResolver;
#[cfg(test)]
const DNS: OfflineDns = OfflineDns;

#[cfg(test)]
struct OfflineDns;

#[cfg(test)]
impl outbound::DnsResolver for OfflineDns {
    fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<std::net::IpAddr>, String> {
        Ok(vec![std::net::IpAddr::from([93, 184, 216, 34])])
    }
}

const CHECK_EVERY: Duration = Duration::from_millis(150);
const SHOWN_CHARS: usize = 11_000;
const NOBODY_WAITS: &str = "OpenCode was no longer waiting for this step, so nothing ran.";

static WAITING: Mutex<BTreeMap<String, Option<ApprovalReceipt>>> = Mutex::new(BTreeMap::new());

pub struct Step<'a> {
    pub tool: &'a str,
    pub input: &'a Value,
    pub folder: &'a Path,
}

pub enum Verdict {
    Refused,
    Allowed,
    Approved(Box<ApprovalReceipt>),
}

pub struct Decision {
    pub verdict: Verdict,
    pub read_private: bool,
    pub read_outside: bool,
}

pub struct Turn<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub thread: &'a str,
    pub stopped: &'a dyn Fn() -> bool,
}

enum Ruling {
    Refuse,
    Allow,
    Ask {
        title: &'static str,
        preview: String,
    },
}

pub fn folders_note(store: &Store) -> String {
    let folders = local_files::program_folders(store);
    if folders.is_empty() {
        return "[No folder of this computer is open to you: reading one shows the owner a card. Use full paths.]".to_string();
    }
    format!(
        "[Folders of this computer you may read and search without a card: {}. Use full paths.]",
        folders.join(", ")
    )
}

pub fn decide(turn: &Turn<'_>, step: &Step<'_>, known: &dyn Fn(&str) -> bool) -> Decision {
    let (ruling, read_private, read_outside) = judge(turn, step, known);
    let verdict = match ruling {
        Ruling::Refuse => Verdict::Refused,
        Ruling::Allow => Verdict::Allowed,
        Ruling::Ask { title, preview } => ask(turn, step, title, &preview),
    };
    let ran = !matches!(verdict, Verdict::Refused);
    Decision {
        verdict,
        read_private: ran && read_private,
        read_outside: ran && read_outside,
    }
}

fn judge(turn: &Turn<'_>, step: &Step<'_>, known: &dyn Fn(&str) -> bool) -> (Ruling, bool, bool) {
    let say = |key: &str, values: &[(&str, &str)]| {
        owner_language::of_thread(turn.store, turn.thread).say(key, values)
    };
    let given = |name: &str| step.input[name].as_str().unwrap_or_default();
    let place = |path: &str| local_files::program_path(turn.store, step.folder, path);
    let ask = |title: &'static str, preview: String| Ruling::Ask { title, preview };
    match step.tool {
        "read" => match place(given("filePath")) {
            ProgramPath::Own => (Ruling::Allow, false, false),
            ProgramPath::Allowed(_) => (Ruling::Allow, true, false),
            ProgramPath::Outside(path) => (
                ask(
                    "opencode.read.title",
                    say("opencode.path.preview", &[("path", &path)]),
                ),
                true,
                false,
            ),
            ProgramPath::Refused => (Ruling::Refuse, false, false),
        },
        "glob" | "grep" => {
            let folder = match given("path") {
                "" => step.folder.display().to_string(),
                path => path.to_string(),
            };
            let pattern = given("pattern");
            if [
                given("include"),
                if step.tool == "glob" { pattern } else { "" },
            ]
            .iter()
            .any(|filter| filter.contains("..") || Path::new(filter).has_root())
            {
                return (Ruling::Refuse, false, false);
            }
            let preview = |path: &str| {
                say(
                    "opencode.search.preview",
                    &[("path", path), ("pattern", pattern)],
                )
            };
            match place(&folder) {
                ProgramPath::Own => (Ruling::Allow, false, false),
                ProgramPath::Allowed(path) => {
                    match local_files::program_search(turn.store, &path) {
                        Some(false) => (Ruling::Allow, true, false),
                        Some(true) if step.tool == "glob" => (Ruling::Allow, true, false),
                        Some(true) => (ask("opencode.search.title", preview(&path)), true, false),
                        None => (Ruling::Refuse, false, false),
                    }
                }
                ProgramPath::Outside(path) => {
                    match local_files::program_search(turn.store, &path) {
                        Some(_) => (ask("opencode.read.title", preview(&path)), true, false),
                        None => (Ruling::Refuse, false, false),
                    }
                }
                ProgramPath::Refused => (Ruling::Refuse, false, false),
            }
        }
        "edit" | "write" => {
            let path = match place(given("filePath")) {
                ProgramPath::Refused => return (Ruling::Refuse, false, false),
                ProgramPath::Own => given("filePath").to_string(),
                ProgramPath::Allowed(path) | ProgramPath::Outside(path) => path,
            };
            let preview = if step.tool == "write" {
                say(
                    "opencode.write.preview",
                    &[("path", &path), ("text", given("content"))],
                )
            } else {
                let key = if step.input["replaceAll"] == json!(true) {
                    "opencode.edit.preview_all"
                } else {
                    "opencode.edit.preview"
                };
                say(
                    key,
                    &[
                        ("path", &path),
                        ("old", given("oldString")),
                        ("new", given("newString")),
                    ],
                )
            };
            let title = if step.tool == "write" {
                "opencode.write.title"
            } else {
                "opencode.edit.title"
            };
            (ask(title, preview), true, false)
        }
        "apply_patch" => {
            let patch = given("patchText");
            let mut files = patch.lines().filter_map(|line| {
                [
                    "*** Add File: ",
                    "*** Update File: ",
                    "*** Delete File: ",
                    "*** Move to: ",
                ]
                .iter()
                .find_map(|header| line.trim_end().strip_prefix(header))
            });
            if files.any(|file| matches!(place(file), ProgramPath::Refused)) {
                return (Ruling::Refuse, false, false);
            }
            (ask("opencode.patch.title", patch.to_string()), true, false)
        }
        "webfetch" => {
            let url = given("url");
            if outbound::resolve_and_validate_with(url, RequestClass::AppCatalog, false, true, &DNS)
                .is_err()
            {
                return (Ruling::Refuse, false, false);
            }
            if known(url) {
                return (Ruling::Allow, false, true);
            }
            (
                ask(
                    "opencode.fetch.title",
                    say("opencode.fetch.preview", &[("url", url)]),
                ),
                false,
                true,
            )
        }
        "websearch" => (
            ask(
                "opencode.websearch.title",
                say("opencode.websearch.preview", &[("query", given("query"))]),
            ),
            false,
            true,
        ),
        "todowrite" => (Ruling::Allow, false, false),
        _ => (Ruling::Refuse, false, false),
    }
}

fn waiting() -> MutexGuard<'static, BTreeMap<String, Option<ApprovalReceipt>>> {
    WAITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn ask(turn: &Turn<'_>, step: &Step<'_>, title: &str, preview: &str) -> Verdict {
    if preview.chars().count() > SHOWN_CHARS {
        return Verdict::Refused;
    }
    let lang = owner_language::of_thread(turn.store, turn.thread);
    let nonce = crate::util::uuid();
    let action = json!({
        "threadId": turn.thread,
        "nonce": nonce,
        "tool": step.tool,
        "input": step.input,
    });
    waiting().insert(nonce.clone(), None);
    let asked = approvals::request_with_preview(
        turn.store,
        turn.thread,
        KIND,
        &lang.say(title, &[]),
        &lang.say("opencode.summary", &[]),
        action,
        Some(preview),
    );
    let answered = match &asked {
        Ok(card) => {
            refresh(turn.live);
            let id = text(card, "id");
            super::chat::while_waiting(
                turn.live,
                turn.thread,
                &lang.say("step.approval", &[]),
                || wait(turn, &id, &nonce),
            )
        }
        Err(error) => {
            eprintln!("Nod could not show OpenCode's card: {error}");
            None
        }
    };
    let late = waiting().remove(&nonce).flatten();
    if let Some(receipt) = late {
        finish(
            turn.store,
            turn.live,
            receipt,
            Err(NOBODY_WAITS.to_string()),
        );
    }
    match answered {
        Some(receipt) if (turn.stopped)() => {
            finish(
                turn.store,
                turn.live,
                receipt,
                Err(NOBODY_WAITS.to_string()),
            );
            Verdict::Refused
        }
        Some(receipt) => Verdict::Approved(Box::new(receipt)),
        None => Verdict::Refused,
    }
}

fn wait(turn: &Turn<'_>, id: &str, nonce: &str) -> Option<ApprovalReceipt> {
    loop {
        if let Some(receipt) = waiting().get_mut(nonce).and_then(Option::take) {
            return Some(receipt);
        }
        let card = turn.store.get("approvals", id)?;
        match text(&card, "status").as_str() {
            "executing" => {
                if (turn.stopped)() {
                    return None;
                }
            }
            "pending" => {
                if (turn.stopped)() || text(&card, "expiresAt") <= crate::util::iso_now() {
                    match turn.store.expire_approval(id, super::OWNER) {
                        Ok(true) => {
                            refresh(turn.live);
                            return None;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            eprintln!("Nod could not close OpenCode's card: {error}");
                            return None;
                        }
                    }
                }
            }
            _ => return None,
        }
        std::thread::sleep(CHECK_EVERY);
    }
}

pub(super) fn deliver(store: &Store, live: &Live, receipt: ApprovalReceipt) {
    let nonce = text(receipt.action(), "nonce");
    let mut waiting = waiting();
    match waiting.get_mut(&nonce) {
        Some(slot) => *slot = Some(receipt),
        None => {
            drop(waiting);
            finish(store, live, receipt, Err(NOBODY_WAITS.to_string()));
        }
    }
}

pub fn finish(store: &Store, live: &Live, receipt: ApprovalReceipt, ran: Result<(), String>) {
    settle(
        store,
        live,
        receipt,
        ran.map_or_else(
            |error| json!({ "ok": false, "error": error }),
            |()| json!({ "ok": true }),
        ),
    );
}

pub fn unknown(store: &Store, live: &Live, receipt: ApprovalReceipt) {
    uncertain(
        store,
        live,
        receipt,
        "The reply ended before OpenCode said how this step went.",
    );
}

pub(super) fn uncertain(store: &Store, live: &Live, receipt: ApprovalReceipt, why: &str) {
    settle(
        store,
        live,
        receipt,
        json!({ "ok": false, "uncertain": true, "error": why }),
    );
}

fn settle(store: &Store, live: &Live, receipt: ApprovalReceipt, result: Value) {
    if let Err((_, error)) = approvals::finish(store, receipt, Ok(result)) {
        eprintln!("Nod could not record how OpenCode's step ended: {error}");
    }
    refresh(live);
}

fn refresh(live: &Live) {
    live.broadcast(&json!({ "type": "refresh" }));
}
