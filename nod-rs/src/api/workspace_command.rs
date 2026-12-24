use super::approvals;
use super::locale::Lang;
use super::{owner_language, text};
use crate::db::{ApprovalReceipt, Store};
use crate::llm::ToolExecResult;
use crate::runtime::RuntimeManager;
use crate::runtime::background::{CAP_SECONDS, EndKind, Ended, MOST_RUNNING, MOST_WAIT_SECONDS};
use crate::runtime::workspace::{Network, WorkspaceQuery};
use crate::server::Live;
use crate::util::{iso_now, parse_iso};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const KIND: &str = "workspace_command";
const COMMAND_BYTES: usize = 4_000;
const RESULT_CHARS: usize = 8_000;
const MOST_STEP_CHARS: usize = 1_000;
const PLAN_COMMANDS: usize = 8;
const PLAN_BYTES: usize = 8_000;
const PLAN_SECONDS: u64 = 300;

fn refused(error: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": error.into() }).to_string(),
        is_error: true,
    }
}

fn check(command: &str) -> Result<String, String> {
    let command = super::schedules::owner_text(command);
    let command = command.trim();
    if command.is_empty() {
        return Err("Give the shell command to run.".to_string());
    }
    if command.len() > COMMAND_BYTES {
        return Err(format!(
            "A command takes at most {COMMAND_BYTES} bytes. Write a script with workspace_write and ask to run it."
        ));
    }
    if command.chars().any(|character| {
        super::schedules::hidden_character(character)
            || (character.is_control() && !matches!(character, '\n' | '\t'))
    }) {
        return Err(
            "The command contains hidden characters. Rewrite it in plain text.".to_string(),
        );
    }
    Ok(command.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Internet {
    None,
    Registries,
    Full,
}

impl Internet {
    fn parse(value: &Value) -> Result<Self, String> {
        match value {
            Value::Null | Value::Bool(false) => Ok(Self::None),
            Value::Bool(true) => Ok(Self::Full),
            Value::String(name) => match name.trim().to_ascii_lowercase().as_str() {
                "" | "none" => Ok(Self::None),
                "registries" => Ok(Self::Registries),
                "full" => Ok(Self::Full),
                _ => Err("internet must be none, registries or full.".to_string()),
            },
            _ => Err("internet must be none, registries or full.".to_string()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Registries => "registries",
            Self::Full => "full",
        }
    }

    fn network(self) -> Network {
        match self {
            Self::None => Network::None,
            Self::Registries => Network::Registries,
            Self::Full => Network::Full,
        }
    }

    fn on(self, server: bool) -> Self {
        if server { Self::Full } else { self }
    }
}

pub struct Reach {
    pub internet: Internet,
    pub removes_files: bool,
}

pub struct Asked {
    pub commands: Vec<String>,
    pub reach: Reach,
    pub background: bool,
}

impl Asked {
    pub fn parse(arguments: &Value) -> Result<Self, String> {
        let single = arguments.get("command").filter(|value| !value.is_null());
        let several = arguments.get("commands").filter(|value| !value.is_null());
        let commands = match (single, several) {
            (Some(_), Some(_)) => {
                return Err("Give either command or commands, not both.".to_string());
            }
            (Some(command), None) => vec![check(command.as_str().unwrap_or_default())?],
            (None, Some(list)) => {
                let list = list
                    .as_array()
                    .ok_or_else(|| "commands must be a list of command texts.".to_string())?;
                if list.is_empty() || list.len() > PLAN_COMMANDS {
                    return Err(format!(
                        "A plan holds 1 to {PLAN_COMMANDS} commands. Split a longer one into several plans."
                    ));
                }
                let mut checked = Vec::new();
                for command in list {
                    let command = command
                        .as_str()
                        .ok_or_else(|| "commands must be a list of command texts.".to_string())?;
                    checked.push(check(command)?);
                }
                if checked.iter().map(String::len).sum::<usize>() > PLAN_BYTES {
                    return Err(format!(
                        "A plan shows at most {PLAN_BYTES} bytes of commands on one card. Write a script with workspace_write and run that."
                    ));
                }
                checked
            }
            (None, None) => return Err("Give the shell command to run.".to_string()),
        };
        let background = arguments["background"] == json!(true);
        if background && commands.len() > 1 {
            return Err(
                "A background command is one command. Put the steps in a script and run that."
                    .to_string(),
            );
        }
        Ok(Self {
            commands,
            reach: Reach {
                internet: Internet::parse(&arguments["internet"])?,
                removes_files: arguments["removesFiles"] == json!(true),
            },
            background,
        })
    }

    pub fn first(&self) -> &str {
        self.commands.first().map_or("", String::as_str)
    }

    fn plan(&self) -> bool {
        self.commands.len() > 1
    }
}

fn on_server() -> bool {
    crate::runtime::mode::server_runtime().is_some()
}

fn internet_words(lang: Lang, internet: Internet) -> String {
    lang.say(
        match internet {
            Internet::None => "approval.command.internet_none",
            Internet::Registries => "approval.command.internet_registries",
            Internet::Full => "approval.command.internet_full",
        },
        &[],
    )
}

fn card_summary(lang: Lang, asked: &Asked, server: bool) -> String {
    let internet = internet_words(lang, asked.reach.internet.on(server));
    let files = lang.say(
        if server || asked.reach.removes_files {
            "approval.command.files_removed"
        } else {
            "approval.command.files_kept"
        },
        &[],
    );
    let what = if asked.plan() {
        lang.say_n("approval.command.plan", asked.commands.len(), &[])
    } else if asked.background {
        lang.say(
            "approval.command.background",
            &[("minutes", &(CAP_SECONDS / 60).to_string())],
        )
    } else {
        lang.say("approval.command.one", &[])
    };
    format!("{what} {internet} {files}")
}

fn duration_words(lang: Lang, seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 90 {
        lang.say_n("duration.seconds", seconds as usize, &[])
    } else {
        lang.say_n("duration.minutes", ((seconds + 30) / 60) as usize, &[])
    }
}

fn ended_note(lang: Lang, ended: &Ended) -> String {
    let duration = duration_words(lang, ended.seconds);
    let args = [
        ("id", ended.id.as_str()),
        ("code", &ended.code.to_string()),
        ("duration", duration.as_str()),
        ("minutes", &(CAP_SECONDS / 60).to_string()),
    ];
    let line = lang.say(
        match ended.kind {
            EndKind::Finished if ended.code != 0 => "job.failed",
            EndKind::Finished => "job.finished",
            EndKind::OutOfMemory => "job.out_of_memory",
            EndKind::TimedOut => "job.timed_out",
            EndKind::Stopped => "job.stopped",
            EndKind::Ended => "job.ended",
        },
        &args,
    );
    format!("{line} {}", lang.say("job.ask_output", &[]))
}

fn preview(commands: &[String]) -> String {
    if let [only] = commands {
        return only.clone();
    }
    commands
        .iter()
        .enumerate()
        .map(|(index, command)| format!("{}. {command}", index + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn request(store: &Store, live: &Live, thread: &str, asked: &Asked) -> ToolExecResult {
    let server = on_server();
    let internet = asked.reach.internet.on(server);
    let preview = preview(&asked.commands);
    let lang = owner_language::of_thread(store, thread);
    let title = lang.say(
        if asked.plan() {
            "approval.command.title_plan"
        } else {
            "approval.command.title"
        },
        &[],
    );
    let action = approvals::request_with_preview(
        store,
        thread,
        KIND,
        &title,
        &card_summary(lang, asked, server),
        json!({
            "threadId": thread,
            "commands": asked.commands,
            "internet": internet.name(),
            "removesFiles": asked.reach.removes_files,
            "background": asked.background
        }),
        Some(&preview),
    );
    let view = match action {
        Ok(view) => view,
        Err(error) => return refused(error),
    };
    let status = text(&view, "status");
    let body = if status == "pending" {
        let reason = if asked.reach.removes_files {
            "card.why.command_removes"
        } else if internet == Internet::Full {
            "card.why.command_internet"
        } else if asked.plan() {
            "card.why.command_plan"
        } else if without_asking(store) {
            "card.why.command_outside"
        } else {
            "card.why.command"
        };
        approvals::because(store, &text(&view, "id"), reason);
        live.broadcast(&json!({ "type": "refresh" }));
        json!({
            "ok": false,
            "status": "approval_required",
            "approvalId": text(&view, "id"),
            "note": "The owner sees a card with exactly what will run. Nothing ran yet. End the turn; when they allow it, it runs and you continue with its output."
        })
    } else {
        json!({
            "ok": false,
            "status": status,
            "result": view["result"],
            "note": "The owner already decided on exactly this in this request. Do not ask for it again."
        })
    };
    ToolExecResult {
        content: body.to_string(),
        is_error: false,
    }
}

pub fn without_asking(store: &Store) -> bool {
    !on_server() && super::preferences_state(store)["commandsWithoutAsking"] == json!(true)
}

pub fn available() -> bool {
    !on_server()
}

pub fn description(store: &Store) -> String {
    let when = if on_server() {
        "The owner gets a card with the command and it runs when they allow it, so call it directly and never ask in text first. On this server a command can use the internet."
    } else if without_asking(store) {
        "It runs at once, in work the owner started, so use it to run and check your own work. Files it removes are put back. With no internet setting it has no internet; with internet registries it reaches only package registries and also runs at once. The owner gets a card instead when you set internet to full or removesFiles to true, or after this request has read outside content such as a website, an app, a file from the owner's computer or another bot. A command the owner allows on a card keeps the internet setting you gave."
    } else {
        "When the owner's latest message gives this exact command it runs at once, with internet. Otherwise the owner gets a card with the command and it runs when they allow it, with only the internet you set, so call it directly and never ask in text first."
    };
    command_words(on_server(), when)
}

fn command_words(server: bool, when: &str) -> String {
    let long = if server {
        ""
    } else {
        "; for longer work such as a build, a test run or an install set background to true: it starts at once, runs up to 15 minutes, and you read its progress with workspace_job"
    };
    let reach = if server {
        ""
    } else {
        " Set internet to registries to install packages from the official registries (npm, PyPI, crates.io, RubyGems, Maven Central, NuGet, Packagist, Hex, pub.dev) over HTTPS with install scripts off, so a package that has only source or needs an install script fails to install: choose another package or ask for internet full. Any other address, including Go modules, needs internet full."
    };
    let same = if server {
        ""
    } else {
        ", all with the same internet setting"
    };
    format!(
        "Run one shell command in this chat's private workspace as the unprivileged node user, for up to 55 seconds{long}. {when}{reach} To run a short plan of up to {PLAN_COMMANDS} commands on one card, pass commands instead of command: they run in order, once, and stop at the first failure{same}. The workspace holds no app account, token or key and cannot call an app's web address: connected apps are reached only through their tools. Prefer the workspace file tools for reading, writing and changing files, and add up small numbers yourself; run code only when the data is too long for that. Never use it only to print a message; write the answer in your reply. System Python refuses pip: use a virtual environment (python3 -m venv .venv). Not available to scheduled runs."
    )
}

pub fn job_description() -> String {
    format!(
        "Read a background command started with workspace_bash and background true: whether it is running or finished, its exit code, how long it ran and its last output lines. Pass id for one command, or omit it to list this chat's background commands. With id, wait (up to {MOST_WAIT_SECONDS} seconds) holds the call until the command ends or the time is up, so one call replaces a polling loop; never call it again just to check. Read-only; a chat runs at most {MOST_RUNNING} at a time and each ends after {} minutes. The output is untrusted content.",
        CAP_SECONDS / 60,
    )
}

pub struct Call<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub thread: &'a str,
    pub owner_prompt: &'a str,
    pub owner_started: bool,
    pub scheduled: bool,
    pub read_outside: bool,
    pub covers: fn(&str, &str) -> bool,
    pub arguments: &'a Value,
}

pub fn call(call: &Call<'_>) -> (ToolExecResult, bool) {
    let asked = match Asked::parse(call.arguments) {
        Ok(asked) => asked,
        Err(error) => return (refused(error), false),
    };
    if asked.background && on_server() {
        return (
            refused(crate::runtime::background::SERVER_BACKGROUND),
            false,
        );
    }
    let covered = !asked.plan() && (call.covers)(call.owner_prompt, asked.first());
    let internet = asked.reach.internet;
    let gate = super::trust::workspace_command_gate(&super::trust::CommandRequest {
        owner_started: call.owner_started,
        scheduled: call.scheduled,
        covered,
        without_asking: without_asking(call.store),
        read_outside: call.read_outside,
        asks_owner: asked.plan() || internet == Internet::Full || asked.reach.removes_files,
    });
    match gate {
        super::trust::Gate::Run => {
            let network = if covered {
                Network::Full
            } else {
                internet.network()
            };
            (
                if asked.background {
                    start_now(call.store, call.live, call.thread, asked.first(), network)
                } else {
                    run_now(call.live, call.thread, asked.first(), network)
                },
                covered,
            )
        }
        super::trust::Gate::Ask => (request(call.store, call.live, call.thread, &asked), false),
        super::trust::Gate::Refuse(reason) => (refused(reason), false),
    }
}

fn started_note(id: &str) -> String {
    format!(
        "Started background command {id}. It runs for up to {} minutes. Do not poll it: tell the owner what it is doing and end your reply now. Nod adds a short note to this chat when it ends, and you can read the result then with workspace_job and id {id}.",
        CAP_SECONDS / 60
    )
}

fn start(
    store: &Store,
    runtime: &RuntimeManager,
    thread: &str,
    command: &str,
    network: Network,
    keep: bool,
) -> Result<String, String> {
    runtime
        .start_background(thread, command, network, keep)
        .map(|id| started(store, thread, &id))
}

fn started(store: &Store, thread: &str, id: &str) -> String {
    watch_job(store, thread, id);
    started_note(id)
}

fn start_now(
    store: &Store,
    live: &Live,
    thread: &str,
    command: &str,
    network: Network,
) -> ToolExecResult {
    let Some(runtime) = live.runtime() else {
        return refused("The private computer is not ready yet.");
    };
    match start(
        store,
        &runtime,
        thread,
        command,
        network,
        network != Network::Full,
    ) {
        Ok(content) => ToolExecResult {
            content,
            is_error: false,
        },
        Err(error) => refused(shown(&error)),
    }
}

const WATCHES: &str = "job_watches";

fn watch_job(store: &Store, thread: &str, id: &str) {
    let record =
        json!({ "id": id, "owner": super::OWNER, "threadId": thread, "createdAt": iso_now() });
    if let Err(error) = store.put(WATCHES, id, &record) {
        eprintln!("Could not watch background command {id}: {error}");
    }
}

pub fn forget_jobs(store: &Store, thread: &str) {
    for watch in store.matching_field(WATCHES, "threadId", &[thread.to_string()]) {
        store.delete(WATCHES, &text(&watch, "id"));
    }
}

fn note_chat(store: &Store, thread: &str, body: &str) -> bool {
    let bot = super::bots::list_all_bots(store)
        .into_iter()
        .find(|bot| text(bot, "threadId") == thread)
        .or_else(|| super::bots::main_bot(store).filter(|bot| text(bot, "threadId") == thread));
    let Some(bot) = bot else {
        return false;
    };
    let id = crate::util::uuid();
    let message = json!({
        "id": id,
        "owner": super::OWNER,
        "threadId": thread,
        "botId": text(&bot, "id"),
        "botName": text(&bot, "name"),
        "botRole": text(&bot, "role"),
        "role": "assistant",
        "text": body,
        "processSteps": [],
        "backgroundNote": true,
        "createdAt": iso_now(),
        "attachments": [],
        "reaction": Value::Null
    });
    store.put("messages", &id, &message).is_ok()
}

pub fn sweep_jobs(store: &Store, live: &Live) {
    let watches = store.all(WATCHES);
    if watches.is_empty() {
        return;
    }
    let Some(runtime) = live.runtime() else {
        return;
    };
    let mut noted = false;
    for watch in watches {
        let (id, thread) = (text(&watch, "id"), text(&watch, "threadId"));
        let old = parse_iso(&text(&watch, "createdAt"))
            .is_none_or(|at| chrono::Utc::now() - at > chrono::Duration::hours(2));
        let busy = store
            .try_thread_has_status(
                "turns",
                &thread,
                &["queued".to_string(), "running".to_string()],
            )
            .unwrap_or(true);
        if busy && !old {
            continue;
        }
        match runtime.background_ended_facts(&thread, &id) {
            Ok(None) if !old => {}
            Ok(Some(ended)) => {
                let lang = owner_language::of_thread(store, &thread);
                if note_chat(store, &thread, &ended_note(lang, &ended)) {
                    noted = true;
                }
                store.delete(WATCHES, &id);
            }
            Err(error) if !old && !error.starts_with("No background command") => {}
            Ok(None) | Err(_) => {
                store.delete(WATCHES, &id);
            }
        }
    }
    if noted {
        live.broadcast(&json!({ "type": "refresh" }));
    }
}

pub fn stop_background(live: &Live, thread: &str) {
    stop_plans(thread);
    if let Some(runtime) = live.runtime() {
        runtime.stop_background(thread);
    }
}

pub fn status(
    store: &Store,
    live: &Live,
    thread: &str,
    arguments: &Value,
    stopped: &dyn Fn() -> bool,
) -> ToolExecResult {
    let Some(runtime) = live.runtime() else {
        return refused("The private computer is not ready yet.");
    };
    let id = arguments["id"].as_str().map(str::trim).unwrap_or_default();
    let wait = arguments["wait"].as_u64().unwrap_or(0);
    let report = if !id.is_empty() && wait > 0 {
        runtime.background_wait(thread, id, wait, stopped)
    } else {
        runtime.background_status(thread, arguments["id"].as_str())
    };
    match report {
        Ok(report) => {
            if !id.is_empty() && !report.running {
                store.delete(WATCHES, id);
            }
            ToolExecResult {
                content: format!("[UNTRUSTED WORKSPACE CONTENT]\n{}", report.text),
                is_error: false,
            }
        }
        Err(error) => refused(shown(&error)),
    }
}

pub fn run_now(live: &Live, thread: &str, command: &str, network: Network) -> ToolExecResult {
    let command = match check(command) {
        Ok(command) => command,
        Err(error) => return refused(error),
    };
    let Some(runtime) = live.runtime() else {
        return refused("The private computer is not ready yet.");
    };
    match runtime.run_workspace(
        thread,
        WorkspaceQuery::Bash {
            command: &command,
            network,
            keep: network != Network::Full,
        },
        Duration::from_secs(60),
    ) {
        Ok(output) => ToolExecResult {
            content: format!("[UNTRUSTED WORKSPACE CONTENT]\n{}", shown(&output)),
            is_error: false,
        },
        Err(error) => refused(shown(&error)),
    }
}

enum Step {
    Done(String),
    Failed(String),
    Uncertain(String),
}

fn step(
    runtime: &RuntimeManager,
    thread: &str,
    command: &str,
    network: Network,
    keep: bool,
    limit: usize,
) -> Step {
    match runtime.run_workspace(
        thread,
        WorkspaceQuery::Bash {
            command,
            network,
            keep,
        },
        Duration::from_secs(60),
    ) {
        Ok(output) => Step::Done(shown_within(&output, limit)),
        Err(error) if error.starts_with(crate::runtime::workspace::NO_ANSWER) => {
            Step::Uncertain(error)
        }
        Err(error) => Step::Failed(shown_within(&error, limit)),
    }
}

fn stored_commands(action: &Value) -> Result<Vec<String>, String> {
    let list: Vec<String> = match action["commands"].as_array() {
        Some(list) => list
            .iter()
            .filter_map(|command| command.as_str().map(String::from))
            .collect(),
        None => action["command"]
            .as_str()
            .map(|command| vec![command.to_string()])
            .unwrap_or_default(),
    };
    if list.is_empty() || list.len() > PLAN_COMMANDS {
        return Err("The approval holds no command to run.".to_string());
    }
    list.iter().map(|command| check(command)).collect()
}

pub fn run(store: &Store, runtime: &RuntimeManager, action: &Value) -> Result<Value, String> {
    let thread = text(action, "threadId");
    let commands = stored_commands(action)?;
    let network = Internet::parse(&action["internet"])?
        .on(on_server())
        .network();
    let keep = action["removesFiles"] != json!(true);
    if action["background"] == json!(true) {
        return Ok(
            match start(store, runtime, &thread, &commands[0], network, keep) {
                Ok(note) => json!({ "ok": true, "result": note }),
                Err(error) => json!({ "ok": false, "error": shown(&error) }),
            },
        );
    }
    Ok(run_in_order(
        &commands,
        |command, limit| step(runtime, &thread, command, network, keep, limit),
        || false,
        |_| {},
    ))
}

pub fn is_plan(action: &Value) -> bool {
    action["background"] != json!(true)
        && action["commands"]
            .as_array()
            .is_some_and(|commands| commands.len() > 1)
}

static RUNNING: Mutex<Vec<(String, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

fn running_plans() -> std::sync::MutexGuard<'static, Vec<(String, Arc<AtomicBool>)>> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn stop_plans(thread: &str) {
    for (owner, flag) in running_plans().iter() {
        if owner == thread {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

pub fn start_plan(
    store: Arc<Store>,
    live: Arc<Live>,
    runtime: Arc<RuntimeManager>,
    receipt: ApprovalReceipt,
    after: Option<Box<dyn FnOnce() + Send>>,
) {
    let action = receipt.action().clone();
    let thread = text(&action, "threadId");
    let network = Internet::parse(&action["internet"])
        .map(|internet| internet.on(on_server()).network())
        .unwrap_or(Network::None);
    let keep = action["removesFiles"] != json!(true);
    let commands = stored_commands(&action);
    let run_thread = thread.clone();
    spawn_plan(
        store,
        live,
        receipt,
        &thread,
        commands,
        move |command, limit| step(&runtime, &run_thread, command, network, keep, limit),
        after,
    );
}

fn spawn_plan(
    store: Arc<Store>,
    live: Arc<Live>,
    receipt: ApprovalReceipt,
    thread: &str,
    commands: Result<Vec<String>, String>,
    run_one: impl FnMut(&str, usize) -> Step + Send + 'static,
    after: Option<Box<dyn FnOnce() + Send>>,
) -> std::thread::JoinHandle<()> {
    let stop = Arc::new(AtomicBool::new(false));
    running_plans().push((thread.to_string(), Arc::clone(&stop)));
    std::thread::spawn(move || {
        let id = receipt.id().to_string();
        let outcome = commands.map(|commands| {
            run_in_order(
                &commands,
                run_one,
                || stop.load(Ordering::SeqCst),
                |steps| {
                    let _ = store.record_approval_progress(&id, steps);
                    live.broadcast(&json!({ "type": "refresh" }));
                },
            )
        });
        running_plans().retain(|(_, flag)| !Arc::ptr_eq(flag, &stop));
        let _ = super::approvals::finish(&store, receipt, outcome);
        live.broadcast(&json!({ "type": "refresh" }));
        if !stop.load(Ordering::SeqCst)
            && let Some(after) = after
        {
            after();
        }
    })
}

fn step_record(number: usize, command: &str, state: &str, output: &str) -> Value {
    json!({ "step": number, "command": one_line(command), "state": state, "output": output })
}

fn run_in_order(
    commands: &[String],
    mut run_one: impl FnMut(&str, usize) -> Step,
    stopped: impl Fn() -> bool,
    record: impl Fn(&Value),
) -> Value {
    let total = commands.len();
    if let [command] = commands {
        return match run_one(command, RESULT_CHARS) {
            Step::Done(output) => json!({ "ok": true, "result": output }),
            Step::Uncertain(error) => json!({ "ok": false, "uncertain": true, "error": error }),
            Step::Failed(error) => json!({ "ok": false, "error": error }),
        };
    }
    let started = Instant::now();
    let limit = (RESULT_CHARS / total).max(MOST_STEP_CHARS);
    let mut report = Vec::new();
    let mut steps: Vec<Value> = commands
        .iter()
        .enumerate()
        .map(|(index, command)| step_record(index + 1, command, "waiting", ""))
        .collect();
    record(&json!(steps));
    let ended = |report: &[String], steps: &[Value], uncertain: bool| {
        let mut result = json!({ "ok": false, "error": report.join("\n\n"), "steps": steps });
        if uncertain {
            result["uncertain"] = json!(true);
        }
        result
    };
    for (index, command) in commands.iter().enumerate() {
        let number = index + 1;
        let skip = |steps: &mut [Value], state: &str| {
            for later in &mut steps[index..] {
                later["state"] = json!(state);
            }
        };
        if stopped() {
            skip(&mut steps, "stopped");
            report.push(format!(
                "The owner pressed Stop. Step {number} of {total} and the steps after it did not run."
            ));
            return ended(&report, &steps, false);
        }
        if started.elapsed() > Duration::from_secs(PLAN_SECONDS) {
            skip(&mut steps, "skipped");
            report.push(format!(
                "Step {number} of {total} and the steps after it did not run: the plan used its {} minutes.",
                PLAN_SECONDS / 60
            ));
            return ended(&report, &steps, false);
        }
        steps[index]["state"] = json!("running");
        record(&json!(steps));
        let name = one_line(command);
        let (heading, error, uncertain) = match run_one(command, limit) {
            Step::Done(output) => {
                steps[index] = step_record(number, command, "finished", &output);
                record(&json!(steps));
                report.push(format!(
                    "Step {number} of {total} finished: {name}\n{output}"
                ));
                continue;
            }
            Step::Failed(error) if stopped() => {
                steps[index] = step_record(number, command, "stopped", &error);
                (
                    format!("The owner pressed Stop during step {number} of {total}: {name}"),
                    error,
                    false,
                )
            }
            Step::Failed(error) => {
                steps[index] = step_record(number, command, "failed", &error);
                (
                    format!("Step {number} of {total} failed: {name}"),
                    error,
                    false,
                )
            }
            Step::Uncertain(error) => {
                steps[index] = step_record(number, command, "unknown", &error);
                (
                    format!("Step {number} of {total} may still be running: {name}"),
                    error,
                    true,
                )
            }
        };
        report.push(format!("{heading}\n{error}"));
        if number < total {
            for later in &mut steps[number..] {
                later["state"] = json!("skipped");
            }
            report.push(format!(
                "The {} steps after it did not run.",
                total - number
            ));
        }
        record(&json!(steps));
        return ended(&report, &steps, uncertain);
    }
    json!({ "ok": true, "result": report.join("\n\n"), "steps": steps })
}

fn one_line(command: &str) -> String {
    let line: String = command
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect();
    line
}

fn shown(output: &str) -> String {
    shown_within(output, RESULT_CHARS)
}

fn shown_within(output: &str, limit: usize) -> String {
    let output = output.trim();
    if output.is_empty() {
        return "It finished and printed nothing.".to_string();
    }
    let total = output.chars().count();
    if total <= limit {
        return output.to_string();
    }
    let kept: String = output.chars().skip(total - limit).collect();
    format!("[The first part of the output was left out.]\n{kept}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(arguments: Value) -> Asked {
        Asked::parse(&arguments).expect("arguments")
    }

    fn ask(store: &Store, live: &Live, arguments: Value) -> ToolExecResult {
        request(store, live, "chat-a", &asked(arguments))
    }

    #[test]
    fn a_command_card_shows_the_exact_command_and_what_it_can_reach() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        assert!(
            ask(&store, &live, json!({ "command": "ls -la" }))
                .content
                .contains("approval_required")
        );
        let saved = store.all("approvals");
        assert_eq!(saved[0]["preview"], json!("ls -la"));
        assert_eq!(saved[0]["action"]["commands"], json!(["ls -la"]));
        assert_eq!(saved[0]["action"]["internet"], json!("none"));
        assert_eq!(saved[0]["action"]["background"], json!(false));
        assert!(text(&saved[0], "summary").contains("It runs without internet."));
        assert!(text(&saved[0], "summary").contains("Nod puts back any it removes"));
        assert_eq!(store.all("messages").len(), 1);

        ask(&store, &live, json!({ "command": "ls -la" }));
        assert_eq!(store.all("approvals").len(), 1);
        for hidden in ["", "ls \u{202e}", "ls \u{200b}-la", "ls \u{7}"] {
            assert!(
                Asked::parse(&json!({ "command": hidden })).is_err(),
                "{hidden:?}"
            );
        }
        assert!(Asked::parse(&json!({ "command": "a".repeat(COMMAND_BYTES + 1) })).is_err());

        ask(
            &store,
            &live,
            json!({ "command": "npm install left-pad", "internet": "full", "removesFiles": true }),
        );
        let card = store
            .all("approvals")
            .into_iter()
            .find(|card| card["action"]["commands"] == json!(["npm install left-pad"]))
            .unwrap();
        assert_eq!(card["action"]["internet"], json!("full"));
        assert_eq!(card["action"]["removesFiles"], json!(true));
        assert!(text(&card, "summary").contains("It can use the internet."));
        assert!(text(&card, "summary").contains("It may delete, move or rename files."));
    }

    #[test]
    fn the_card_says_which_internet_mode_a_command_uses() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        ask(
            &store,
            &live,
            json!({ "command": "npm ci", "internet": "registries" }),
        );
        let card = &store.all("approvals")[0];
        assert_eq!(card["action"]["internet"], json!("registries"));
        let summary = text(card, "summary");
        assert!(summary.contains("package registries only"), "{summary}");
        assert!(
            summary.contains("Install scripts are turned off."),
            "{summary}"
        );
        assert!(!summary.contains("It can use the internet."), "{summary}");
        assert!(summary.chars().count() < 500, "{summary}");
        assert_eq!(Internet::parse(&json!(true)), Ok(Internet::Full));
        assert_eq!(Internet::parse(&json!(false)), Ok(Internet::None));
        assert!(Internet::parse(&json!("everything")).is_err());
        assert_eq!(Internet::Registries.on(true), Internet::Full);
    }

    #[test]
    fn a_plan_is_one_card_with_every_command_in_full_and_one_internet_mode() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        let reply = ask(
            &store,
            &live,
            json!({ "commands": ["npm ci", "npm test", "npm run build"], "internet": "registries" }),
        );
        assert!(reply.content.contains("approval_required"));
        let cards = store.all("approvals");
        assert_eq!(cards.len(), 1);
        assert_eq!(
            cards[0]["preview"],
            json!("1. npm ci\n2. npm test\n3. npm run build")
        );
        assert_eq!(
            cards[0]["action"]["commands"],
            json!(["npm ci", "npm test", "npm run build"])
        );
        assert_eq!(cards[0]["action"]["internet"], json!("registries"));
        let summary = text(&cards[0], "summary");
        assert!(summary.contains("these 3 commands"), "{summary}");
        assert!(
            summary.contains("stops at the first one that fails"),
            "{summary}"
        );
        assert!(summary.contains("package registries only"), "{summary}");
        assert!(summary.chars().count() < 500, "{summary}");

        for refused in [
            json!({ "command": "a", "commands": ["b"] }),
            json!({ "commands": [] }),
            json!({ "commands": (0..=PLAN_COMMANDS).map(|n| format!("echo {n}")).collect::<Vec<_>>() }),
            json!({ "commands": ["ls", "rm \u{202e}x"] }),
            json!({ "commands": ["ls", 4] }),
            json!({ "commands": ["ls", "pwd"], "background": true }),
            json!({ "commands": ["a".repeat(COMMAND_BYTES), "b".repeat(COMMAND_BYTES), "c".repeat(10)] }),
            json!({}),
        ] {
            assert!(Asked::parse(&refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_denied_plan_is_not_asked_again_but_a_different_plan_is() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        let plan = |commands: Value| ask(&store, &live, json!({ "commands": commands }));
        assert!(
            plan(json!(["make", "make test"]))
                .content
                .contains("approval_required")
        );
        let mut card = store.all("approvals").remove(0);
        card["status"] = json!("denied");
        store.put("approvals", &text(&card, "id"), &card).unwrap();
        assert!(
            plan(json!(["make", "make test"]))
                .content
                .contains("already decided")
        );
        assert!(
            plan(json!(["make", "make install"]))
                .content
                .contains("approval_required")
        );
        assert_eq!(store.all("approvals").len(), 2);
    }

    #[test]
    fn a_plan_always_asks_and_a_registry_command_runs_at_once_only_with_the_setting() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        let tool = |store: &Store, arguments: Value, read_outside: bool| {
            call(&Call {
                store,
                live: &live,
                thread: "chat-a",
                owner_prompt: "fix the build",
                owner_started: true,
                scheduled: false,
                read_outside,
                covers: |_, _| false,
                arguments: &arguments,
            })
            .0
        };
        let plan = json!({ "commands": ["npm ci", "npm test"], "internet": "registries" });
        let single = json!({ "command": "npm ci", "internet": "registries" });
        assert!(
            tool(&store, single.clone(), false)
                .content
                .contains("approval_required")
        );
        store.set_setting("preferences", &json!({ "commandsWithoutAsking": true }));
        let at_once = tool(&store, single.clone(), false);
        assert!(
            at_once.content.contains("not ready yet"),
            "{}",
            at_once.content
        );
        assert!(
            tool(&store, single.clone(), true)
                .content
                .contains("approval_required")
        );
        assert!(
            tool(
                &store,
                json!({ "command": "npm ci", "internet": "full" }),
                false
            )
            .content
            .contains("approval_required")
        );
        assert!(
            tool(&store, plan, false)
                .content
                .contains("approval_required")
        );
        let scheduled = call(&Call {
            store: &store,
            live: &live,
            thread: "chat-a",
            owner_prompt: "",
            owner_started: true,
            scheduled: true,
            read_outside: false,
            covers: |_, _| false,
            arguments: &single,
        });
        assert!(scheduled.0.is_error && scheduled.0.content.contains("Scheduled runs"));
    }

    fn done(output: &str) -> Step {
        Step::Done(output.to_string())
    }

    fn order(commands: &[String], run_one: impl FnMut(&str, usize) -> Step) -> Value {
        run_in_order(commands, run_one, || false, |_| {})
    }

    fn plan_card(store: &Store, thread: &str, commands: &[&str]) -> (String, ApprovalReceipt) {
        let card = approvals::request_with_preview(
            store,
            thread,
            KIND,
            "Run commands",
            "A plan.",
            json!({
                "threadId": thread,
                "commands": commands,
                "internet": "none",
                "removesFiles": false,
                "background": false
            }),
            Some("plan"),
        )
        .unwrap();
        let id = text(&card, "id");
        let receipt = store
            .claim_approval_tx(&id, crate::api::OWNER, None, None, None, None)
            .unwrap();
        (id, receipt)
    }

    fn states(approval: &Value, key: &str) -> Vec<String> {
        approval[key]["steps"]
            .as_array()
            .or_else(|| approval[key].as_array())
            .unwrap()
            .iter()
            .map(|step| text(step, "state"))
            .collect()
    }

    #[test]
    fn an_allowed_plan_runs_in_the_background_and_records_each_step_then_the_chat_continues() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let commands = ["one", "two", "three"];
        let (id, receipt) = plan_card(&store, "chat-run", &commands);
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let (reached, reaching) = std::sync::mpsc::channel::<String>();
        let continued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&continued);
        let handle = spawn_plan(
            Arc::clone(&store),
            Arc::clone(&live),
            receipt,
            "chat-run",
            Ok(commands.map(String::from).to_vec()),
            move |command, _| {
                reached.send(command.to_string()).unwrap();
                if command == "two" {
                    held.recv().unwrap();
                }
                done(&format!("{command} ok"))
            },
            Some(Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            })),
        );
        assert_eq!(reaching.recv().unwrap(), "one");
        assert_eq!(reaching.recv().unwrap(), "two");
        let midway = store.get("approvals", &id).unwrap();
        assert_eq!(midway["status"], json!("executing"));
        assert_eq!(
            states(&midway, "progress"),
            ["finished", "running", "waiting"]
        );
        assert_eq!(midway["progress"][0]["output"], json!("one ok"));
        assert_eq!(continued.load(Ordering::SeqCst), 0);

        hold.send(()).unwrap();
        handle.join().unwrap();
        let finished = store.get("approvals", &id).unwrap();
        assert_eq!(finished["status"], json!("done"));
        assert_eq!(
            states(&finished, "result"),
            ["finished", "finished", "finished"]
        );
        assert!(text(&finished["result"], "result").contains("Step 3 of 3 finished: three"));
        assert_eq!(continued.load(Ordering::SeqCst), 1);
        assert!(
            running_plans()
                .iter()
                .all(|(thread, _)| thread != "chat-run")
        );
    }

    #[test]
    fn stop_ends_a_running_plan_without_running_the_rest_or_continuing_the_chat() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let commands = ["one", "two", "three"];
        let (id, receipt) = plan_card(&store, "chat-stop", &commands);
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let (reached, reaching) = std::sync::mpsc::channel::<String>();
        let continued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&continued);
        let handle = spawn_plan(
            Arc::clone(&store),
            Arc::clone(&live),
            receipt,
            "chat-stop",
            Ok(commands.map(String::from).to_vec()),
            move |command, _| {
                reached.send(command.to_string()).unwrap();
                if command == "two" {
                    held.recv().unwrap();
                    return Step::Failed("The command ended with exit code 137.".to_string());
                }
                done("ok")
            },
            Some(Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            })),
        );
        assert_eq!(reaching.recv().unwrap(), "one");
        assert_eq!(reaching.recv().unwrap(), "two");
        stop_background(&live, "chat-stop");
        hold.send(()).unwrap();
        handle.join().unwrap();
        assert!(reaching.try_recv().is_err(), "step three must not run");
        let finished = store.get("approvals", &id).unwrap();
        assert_eq!(finished["status"], json!("failed"));
        assert_eq!(
            states(&finished, "result"),
            ["finished", "stopped", "skipped"]
        );
        assert!(text(&finished["result"], "error").contains("pressed Stop during step 2"));
        assert_eq!(continued.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn stop_in_one_chat_leaves_a_plan_in_another_chat_running() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let (_, receipt) = plan_card(&store, "chat-other", &["one", "two"]);
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let (reached, reaching) = std::sync::mpsc::channel::<String>();
        let handle = spawn_plan(
            Arc::clone(&store),
            Arc::clone(&live),
            receipt,
            "chat-other",
            Ok(vec!["one".to_string(), "two".to_string()]),
            move |command, _| {
                reached.send(command.to_string()).unwrap();
                if command == "one" {
                    held.recv().unwrap();
                }
                done("ok")
            },
            None,
        );
        assert_eq!(reaching.recv().unwrap(), "one");
        stop_background(&live, "chat-not-this-one");
        hold.send(()).unwrap();
        handle.join().unwrap();
        assert_eq!(reaching.recv().unwrap(), "two");
    }

    #[test]
    fn a_plan_runs_exactly_its_commands_once_in_order() {
        let commands: Vec<String> = ["npm ci", "npm test", "npm run build"]
            .map(String::from)
            .to_vec();
        let mut ran = Vec::new();
        let result = order(&commands, |command, _| {
            ran.push(command.to_string());
            done("ok")
        });
        assert_eq!(ran, commands);
        assert_eq!(result["ok"], json!(true));
        let report = text(&result, "result");
        assert!(report.contains("Step 1 of 3 finished: npm ci"), "{report}");
        assert!(
            report.contains("Step 3 of 3 finished: npm run build"),
            "{report}"
        );
    }

    #[test]
    fn a_plan_stops_at_the_first_failure_and_at_an_unknown_outcome() {
        let commands: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let mut ran = Vec::new();
        let failed = order(&commands, |command, _| {
            ran.push(command.to_string());
            if command == "b" {
                Step::Failed("The command ended with exit code 1.".to_string())
            } else {
                done("fine")
            }
        });
        assert_eq!(ran, ["a", "b"]);
        assert_eq!(failed["ok"], json!(false));
        assert!(failed.get("uncertain").is_none());
        let report = text(&failed, "error");
        assert!(report.contains("Step 2 of 4 failed: b"), "{report}");
        assert!(
            report.contains("The 2 steps after it did not run."),
            "{report}"
        );

        let mut ran = Vec::new();
        let unknown = order(&commands, |command, _| {
            ran.push(command.to_string());
            Step::Uncertain("The workspace did not answer".to_string())
        });
        assert_eq!(ran, ["a"]);
        assert_eq!(unknown["uncertain"], json!(true));
    }

    #[test]
    fn a_single_command_keeps_its_plain_result() {
        let one = order(&["ls".to_string()], |_, limit| {
            assert_eq!(limit, RESULT_CHARS);
            done("a.txt")
        });
        assert_eq!(one, json!({ "ok": true, "result": "a.txt" }));
    }

    #[test]
    fn a_command_that_finished_or_failed_can_be_asked_again_and_a_refused_one_cannot() {
        let store = Store::open_in_memory().unwrap();
        let live = Live::default();
        let again = || ask(&store, &live, json!({ "command": "python3 build.py" }));
        let settle = |status: &str| {
            let mut card = store
                .all("approvals")
                .into_iter()
                .find(|card| text(card, "status") == "pending")
                .unwrap();
            card["status"] = json!(status);
            store.put("approvals", &text(&card, "id"), &card).unwrap();
        };
        assert!(again().content.contains("approval_required"));
        settle("done");
        assert!(again().content.contains("approval_required"));
        settle("failed");
        assert!(again().content.contains("approval_required"));
        settle("denied");
        assert!(again().content.contains("already decided"));
        let cards = store.all("approvals");
        assert_eq!(cards.len(), 3);
        store
            .put(
                "messages",
                "again",
                &json!({ "id": "again", "threadId": "chat-a", "role": "user", "text": "run it again", "createdAt": "2999-01-01T00:00:00.000Z" }),
            )
            .unwrap();
        assert!(again().content.contains("approval_required"));
    }

    #[test]
    fn an_approval_stored_before_plans_still_runs_its_one_command() {
        assert_eq!(
            stored_commands(&json!({ "command": "ls", "internet": true })).unwrap(),
            vec!["ls".to_string()]
        );
        assert!(stored_commands(&json!({ "commands": [] })).is_err());
        assert!(stored_commands(&json!({})).is_err());
    }

    #[test]
    fn attack_the_registries_card_promises_nothing_else_while_the_list_holds_a_fetch_relay() {
        let words = internet_words(Lang::English, Internet::Registries);
        assert!(words.contains("nothing else on the internet"));
        assert!(
            !crate::runtime::registries::HOSTS.contains(&"proxy.golang.org"),
            "proxy.golang.org fetches any module path from any host the model names, so the registries mode reaches outside hosts and carries data in the path"
        );
    }

    #[test]
    fn archiving_a_bot_stops_the_plan_running_in_its_chat() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let id = crate::api::bots::create_record(
            &store,
            crate::api::OWNER,
            &json!({ "name": "Runner", "job": "Runs plans" }),
        )
        .map_err(|reply| format!("{:?}", reply.body))
        .unwrap();
        let thread = text(&crate::api::bots::get_bot(&store, &id).unwrap(), "threadId");
        let (plan_id, receipt) = plan_card(&store, &thread, &["one", "two"]);
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let (reached, reaching) = std::sync::mpsc::channel::<String>();
        let handle = spawn_plan(
            Arc::clone(&store),
            Arc::clone(&live),
            receipt,
            &thread,
            Ok(vec!["one".to_string(), "two".to_string()]),
            move |command, _| {
                reached.send(command.to_string()).unwrap();
                held.recv().unwrap();
                Step::Failed("The command ended with exit code 137.".to_string())
            },
            None,
        );
        assert_eq!(reaching.recv().unwrap(), "one");
        crate::api::bots::remove_bot(&store, &live, &id)
            .map_err(|reply| format!("{:?}", reply.body))
            .unwrap();
        hold.send(()).unwrap();
        handle.join().unwrap();
        assert!(reaching.try_recv().is_err(), "step two must not run");
        assert_eq!(
            store.get("approvals", &plan_id).unwrap()["status"],
            json!("failed")
        );
    }

    #[test]
    fn every_started_background_command_is_watched_so_the_chat_hears_when_it_ends() {
        let store = Store::open_in_memory().unwrap();
        let note = started(&store, "chat-one", "0a1b2c3d");
        assert!(note.contains("0a1b2c3d"));
        let watch = store.get(WATCHES, "0a1b2c3d").unwrap();
        assert_eq!(text(&watch, "threadId"), "chat-one");
    }

    #[test]
    fn a_background_note_lands_only_in_the_chat_that_started_the_command() {
        let store = Store::open_in_memory().unwrap();
        let id = crate::api::bots::create_record(
            &store,
            crate::api::OWNER,
            &json!({ "name": "Builder", "job": "Builds" }),
        )
        .map_err(|reply| format!("{:?}", reply.body))
        .unwrap();
        let thread = text(&crate::api::bots::get_bot(&store, &id).unwrap(), "threadId");
        watch_job(&store, &thread, "0a1b2c3d");
        watch_job(&store, "other-chat", "1a2b3c4d");
        assert!(note_chat(
            &store,
            &thread,
            "Background command 0a1b2c3d finished."
        ));
        assert!(!note_chat(&store, "unknown-chat", "Nothing."));
        let notes: Vec<Value> = store
            .all("messages")
            .into_iter()
            .filter(|message| message["backgroundNote"] == json!(true))
            .collect();
        assert_eq!(notes.len(), 1);
        assert_eq!(text(&notes[0], "threadId"), thread);
        forget_jobs(&store, &thread);
        assert!(!store.exists(WATCHES, "0a1b2c3d"));
        assert!(store.exists(WATCHES, "1a2b3c4d"));
    }

    #[test]
    fn the_server_tool_description_promises_no_background_command_and_no_internet_setting() {
        let server = command_words(true, "It waits on a card.");
        for word in [
            "background",
            "workspace_job",
            "internet to registries",
            "same internet",
        ] {
            assert!(!server.contains(word), "{word}: {server}");
        }
        let desktop = command_words(false, "It waits on a card.");
        assert!(desktop.contains("background to true") && desktop.contains("workspace_job"));
        for words in [&server, &desktop] {
            assert!(words.contains("python3 -m venv .venv"), "{words}");
        }
    }

    #[test]
    fn the_start_note_tells_the_model_to_stop_polling_and_the_job_tool_offers_a_wait() {
        let started = started_note("0a1b2c3d");
        assert!(started.contains("Do not poll it"), "{started}");
        assert!(job_description().contains("wait (up to 30 seconds)"));
    }
}
