use super::locale::Lang;
use super::trust::{self, Gate};
use super::{Ctx, OWNER, Reply, approvals, text};
use crate::db::{ApprovalReceipt, Store};
use crate::llm::{ToolExecResult, ToolSpec};
use crate::runtime::process::{self, Ended, Ran, Watch};
use crate::server::Live;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const NAME: &str = "delegate_cli";
pub const KIND: &str = "cli_delegate";
const PATH: &str = "/api/cli-tools";
const DEFAULT_MINUTES: u64 = 10;
const MOST_MINUTES: u64 = 30;
const TASK_CHARS: usize = 8_000;
const MODEL_CHARS: usize = 100;
const ANSWER_CHARS: usize = 7_500;
const REASON_CHARS: usize = 1_500;
const OUTPUT_CAP: usize = 256 * 1024;
const NOT_ON: &str = "Delegating to tools on this computer is off or not available. The owner can turn it on in Settings, Computer use, in the Windows desktop app.";
const ASKED: &str = "The owner now sees a card with the full task. Nothing runs until they allow it, and the answer arrives in this chat afterwards. Say in one line that the card is waiting. Do not call this tool again for it.";
const KEPT_ENVIRONMENT: &[&str] = &[
    "ALLUSERSPROFILE",
    "APPDATA",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "COMMONPROGRAMW6432",
    "COMPUTERNAME",
    "COMSPEC",
    "HOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "PATH",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "PUBLIC",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "USERDOMAIN",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
];

#[derive(Clone, Copy)]
enum Prompt {
    Stdin,
    Argument(&'static str),
}

struct Tool {
    id: &'static str,
    name: &'static str,
    service: &'static str,
    program: &'static str,
    installed_in: (&'static str, &'static str),
    args: &'static [&'static str],
    model_flag: &'static str,
    default_model: Option<&'static str>,
    prompt: Prompt,
    own_data: bool,
    fixed_environment: &'static [(&'static str, &'static str)],
    answer: fn(&str) -> String,
}

const TOOLS: &[Tool] = &[
    Tool {
        id: "opencode",
        name: "OpenCode",
        service: "OpenCode's model service (opencode.ai)",
        program: "opencode",
        installed_in: ("USERPROFILE", ".opencode/bin"),
        args: &["run", "--pure"],
        model_flag: "-m",
        default_model: Some("opencode/deepseek-v4.1-flash-free"),
        prompt: Prompt::Stdin,
        own_data: true,
        fixed_environment: &[
            ("OPENCODE_DISABLE_AUTOUPDATE", "1"),
            ("OPENCODE_DISABLE_CLAUDE_CODE", "1"),
        ],
        answer: plain_text,
    },
    Tool {
        id: "antigravity",
        name: "Antigravity",
        service: "Google's Antigravity service",
        program: "agy",
        installed_in: ("LOCALAPPDATA", "agy/bin"),
        args: &[],
        model_flag: "--model",
        default_model: None,
        prompt: Prompt::Argument("--print="),
        own_data: false,
        fixed_environment: &[],
        answer: plain_text,
    },
];

struct Host<'a> {
    store: &'a Store,
    tools: &'a [Tool],
    environment: HashMap<String, String>,
    data: PathBuf,
}

impl<'a> Host<'a> {
    fn this_computer(store: &'a Store) -> Self {
        Self {
            store,
            tools: TOOLS,
            environment: std::env::vars_os()
                .map(|(name, value)| {
                    (
                        name.to_string_lossy().to_ascii_uppercase(),
                        value.to_string_lossy().into_owned(),
                    )
                })
                .collect(),
            data: crate::db::data_directory().join("cli-tools"),
        }
    }

    fn tool(&self, id: &str) -> Result<&'a Tool, String> {
        self.tools.iter().find(|tool| tool.id == id).ok_or_else(|| {
            let known: Vec<&str> = self.tools.iter().map(|tool| tool.id).collect();
            format!(
                "Nod cannot delegate to that tool. Use one of: {}.",
                known.join(", ")
            )
        })
    }

    fn find(&self, tool: &Tool) -> Option<PathBuf> {
        let mut folders: Vec<PathBuf> = self
            .environment
            .get("PATH")
            .map(|path| std::env::split_paths(path).collect())
            .unwrap_or_default();
        let (base, relative) = tool.installed_in;
        if let Some(base) = self.environment.get(base) {
            folders.push(
                relative
                    .split('/')
                    .fold(PathBuf::from(base), |folder, part| folder.join(part)),
            );
        }
        folders.retain(|folder| folder.is_absolute());
        let extensions: &[&str] = if cfg!(windows) {
            &["exe", "cmd"]
        } else {
            &[""]
        };
        extensions
            .iter()
            .flat_map(|extension| {
                folders
                    .iter()
                    .map(move |folder| folder.join(tool.program).with_extension(extension))
            })
            .find(|candidate| candidate.is_file())
    }

    fn found(&self, tool: &Tool) -> Result<PathBuf, String> {
        self.find(tool).ok_or_else(|| {
            format!(
                "{} was not found on this computer. Install it, then try again.",
                tool.name
            )
        })
    }

    fn child_environment(&self, tool: &Tool) -> Vec<(String, String)> {
        let mut environment: Vec<(String, String)> = KEPT_ENVIRONMENT
            .iter()
            .filter_map(|name| {
                self.environment
                    .get(*name)
                    .map(|value| (name.to_string(), value.clone()))
            })
            .collect();
        environment.extend(
            tool.fixed_environment
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        if tool.own_data {
            let own = self.data.join(tool.id);
            for (name, folder) in [
                ("XDG_DATA_HOME", "data"),
                ("XDG_CONFIG_HOME", "config"),
                ("XDG_STATE_HOME", "state"),
                ("XDG_CACHE_HOME", "cache"),
            ] {
                environment.push((name.to_string(), own.join(folder).display().to_string()));
            }
        }
        environment
    }
}

struct Command {
    program: PathBuf,
    args: Vec<OsString>,
    input: Option<String>,
}

fn command_for(tool: &Tool, found: &Path, model: &str, task: &str) -> Result<Command, String> {
    let (program, mut args) = crate::claude_cli::invocation(found);
    let script = program.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
    });
    if script && matches!(tool.prompt, Prompt::Argument(_)) {
        return Err(format!(
            "{} is installed here only as a .cmd script, which cannot carry the task safely. Install its real program.",
            tool.name
        ));
    }
    args.extend(tool.args.iter().map(OsString::from));
    if !model.is_empty() {
        args.extend([OsString::from(tool.model_flag), OsString::from(model)]);
    }
    let input = match tool.prompt {
        Prompt::Stdin => Some(task.to_string()),
        Prompt::Argument(flag) => {
            args.push(OsString::from(format!("{flag}{task}")));
            None
        }
    };
    Ok(Command {
        program,
        args,
        input,
    })
}

fn plain_text(output: &str) -> String {
    let mut clean = String::with_capacity(output.len());
    let mut characters = output.chars();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            if characters.next() == Some('[') {
                for part in characters.by_ref() {
                    if part.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else if character != '\r' {
            clean.push(character);
        }
    }
    clean.trim().to_string()
}

fn last_chars(value: &str, limit: usize) -> String {
    let total = value.chars().count();
    if total <= limit {
        return value.to_string();
    }
    let kept: String = value.chars().skip(total - limit).collect();
    format!("[The first part of the output was left out.]\n{kept}")
}

fn reason(ran: &Ran, answer: &str) -> String {
    let errors = plain_text(&ran.stderr);
    let said = if errors.is_empty() { answer } else { &errors };
    let redacted = crate::runtime::errors::Redactor::default().redact(said, OUTPUT_CAP);
    last_chars(&redacted, REASON_CHARS)
}

struct Job {
    tool: String,
    model: String,
    folder: Option<String>,
    task: String,
    minutes: u64,
}

impl Job {
    fn action(&self, thread: &str) -> Value {
        json!({
            "threadId": thread,
            "tool": self.tool,
            "model": self.model,
            "folder": self.folder,
            "task": self.task,
            "minutes": self.minutes,
        })
    }

    fn approved(action: &Value) -> Result<Self, String> {
        let missing = || "The approval is missing part of the job.".to_string();
        Ok(Self {
            tool: action["tool"].as_str().ok_or_else(missing)?.to_string(),
            model: action["model"].as_str().ok_or_else(missing)?.to_string(),
            folder: action["folder"].as_str().map(str::to_string),
            task: action["task"].as_str().ok_or_else(missing)?.to_string(),
            minutes: action["minutes"].as_u64().ok_or_else(missing)?,
        })
    }
}

fn optional<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.trim()).filter(|value| !value.is_empty())),
        Some(_) => Err(format!("{key} must be text.")),
    }
}

fn parse<'a>(host: &Host<'a>, args: &Value, owner_words: &str) -> Result<(&'a Tool, Job), String> {
    let tool = host.tool(args["tool"].as_str().unwrap_or_default())?;
    let task = args["task"].as_str().unwrap_or_default();
    if task.trim().is_empty() || task.contains('\0') {
        return Err("Give the whole job in task.".to_string());
    }
    if task.chars().count() > TASK_CHARS {
        return Err(format!("task is longer than {TASK_CHARS} characters."));
    }
    let model = optional(args, "model")?
        .or(tool.default_model)
        .unwrap_or_default();
    let plain_name = model.len() <= MODEL_CHARS
        && !model.starts_with('-')
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c));
    if !plain_name {
        return Err("model must be a model id such as provider/name.".to_string());
    }
    let minutes = match args.get("minutes") {
        None | Some(Value::Null) => DEFAULT_MINUTES,
        Some(value) => value
            .as_u64()
            .ok_or("minutes must be a whole number.")?
            .clamp(1, MOST_MINUTES),
    };
    let folder = optional(args, "folder")?
        .map(|folder| super::local_files::working_folder(host.store, folder, owner_words))
        .transpose()?
        .map(|folder| folder.display().to_string());
    Ok((
        tool,
        Job {
            tool: tool.id.to_string(),
            model: model.to_string(),
            folder,
            task: task.to_string(),
            minutes,
        },
    ))
}

fn failure(error: impl Into<String>) -> ToolExecResult {
    ToolExecResult {
        content: json!({ "ok": false, "error": error.into() }).to_string(),
        is_error: true,
    }
}

fn card(store: &Store, thread: &str, tool: &Tool, job: &Job) -> ToolExecResult {
    let lang = super::owner_language::of_thread(store, thread);
    let words = [("tool", tool.name), ("service", tool.service)];
    let preview = [
        format!("Tool: {}", tool.name),
        format!(
            "Model: {}",
            if job.model.is_empty() {
                "the tool's own setting"
            } else {
                &job.model
            }
        ),
        format!(
            "Folder: {}",
            job.folder
                .as_deref()
                .unwrap_or("a new empty folder in Nod's data folder")
        ),
        format!("Time limit: {} minutes", job.minutes),
        "Task:".to_string(),
        job.task.clone(),
    ]
    .join("\n");
    match approvals::request_with_preview(
        store,
        thread,
        KIND,
        &lang.say("approval.cli.title", &words),
        &lang.say("approval.cli.summary", &words),
        job.action(thread),
        Some(&preview),
    ) {
        Ok(view) => {
            let status = text(&view, "status");
            let pending = status == "pending";
            ToolExecResult {
                content: json!({
                    "ok": false,
                    "status": if pending { "approval_required" } else { &status },
                    "approvalId": text(&view, "id"),
                    "title": text(&view, "title"),
                    "note": if pending {
                        ASKED
                    } else {
                        "The owner already settled this exact job. It did not run again."
                    },
                })
                .to_string(),
                is_error: false,
            }
        }
        Err(error) => failure(error),
    }
}

fn request(host: &Host, thread: &str, args: &Value, owner_words: &str) -> ToolExecResult {
    let prepared = parse(host, args, owner_words).and_then(|(tool, job)| {
        command_for(tool, &host.found(tool)?, &job.model, &job.task)?;
        Ok((tool, job))
    });
    match prepared {
        Ok((tool, job)) => card(host.store, thread, tool, &job),
        Err(error) => failure(error),
    }
}

pub fn available() -> bool {
    cfg!(all(windows, feature = "desktop")) && crate::runtime::mode::server_runtime().is_none()
}

fn setting_key(owner: &str) -> String {
    format!("cli_delegate:{owner}")
}

fn enabled(store: &Store) -> bool {
    store
        .setting(&setting_key(OWNER))
        .and_then(|saved| saved.get("enabled").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn offered(store: &Store, owner_started: bool) -> bool {
    owner_started && available() && enabled(store)
}

pub fn asked_for(owner_words: &str) -> bool {
    let words = owner_words.to_lowercase();
    [Lang::English, Lang::Arabic].into_iter().any(|lang| {
        lang.say("cli.words", &[])
            .split('|')
            .any(|word| words.contains(word))
    })
}

pub fn tool(
    store: &Store,
    thread: &str,
    owner_started: bool,
    scheduled: bool,
    owner_words: &str,
    args: &Value,
) -> ToolExecResult {
    if let Gate::Refuse(reason) = trust::delegation_gate(owner_started, scheduled) {
        return failure(reason);
    }
    if !available() || !enabled(store) {
        return failure(NOT_ON);
    }
    request(&Host::this_computer(store), thread, args, owner_words)
}

pub fn spec() -> ToolSpec {
    let ids: Vec<&str> = TOOLS.iter().map(|tool| tool.id).collect();
    ToolSpec {
        name: NAME.to_string(),
        description: "Delegate one job to an AI command-line tool installed on the owner's computer (OpenCode, Antigravity), only when the owner asks to delegate or names one. Then call this instead of doing the job yourself. The owner approves a card with the exact job, the tool runs on their computer, and its answer arrives later as untrusted data. task is sent to that tool's own service: give the whole job with every detail it needs and nothing the owner did not ask to share.".to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "tool": { "type": "string", "enum": ids },
                "task": { "type": "string", "maxLength": TASK_CHARS, "description": "The whole job in plain words." },
                "model": { "type": "string", "maxLength": MODEL_CHARS, "description": "Only when the owner names a model, as the tool writes it, such as opencode/deepseek-v4.1-flash-free." },
                "folder": { "type": "string", "description": "Only a folder the owner names or an allowed local folder, as a full path. Omit for a new empty folder." },
                "minutes": { "type": "integer", "minimum": 1, "maximum": MOST_MINUTES, "description": "Time limit, 10 when omitted." }
            },
            "required": ["tool", "task"]
        }),
    }
}

fn run_job(host: &Host, action: &Value, stopped: &dyn Fn() -> bool) -> Result<Value, String> {
    let job = Job::approved(action)?;
    let tool = host.tool(&job.tool)?;
    let command = command_for(tool, &host.found(tool)?, &job.model, &job.task)?;
    let folder = match &job.folder {
        Some(approved) => {
            let now = super::local_files::working_folder(host.store, approved, approved)?;
            if now != Path::new(approved) {
                return Err("The folder changed since you were asked, so nothing ran.".to_string());
            }
            now
        }
        None => {
            let fresh = host.data.join("work").join(crate::util::uuid());
            std::fs::create_dir_all(&fresh)
                .map_err(|error| format!("Nod could not make a folder for the job: {error}"))?;
            fresh
        }
    };
    let could_not = |error: std::io::Error| format!("{} could not start: {error}", tool.name);
    let child = process::spawn(
        &command.program,
        &command.args,
        &host.child_environment(tool),
        Some(&folder),
        command.input.is_some(),
    )
    .map_err(could_not)?;
    let started = Instant::now();
    let ran = process::run_capped(
        child,
        Watch {
            input: command.input,
            limit: Duration::from_secs(job.minutes * 60),
            cap: OUTPUT_CAP,
            contain: true,
            stopped,
        },
    )
    .map_err(could_not)?;
    Ok(outcome(tool, &job, &folder, &ran, started.elapsed()))
}

fn outcome(tool: &Tool, job: &Job, folder: &Path, ran: &Ran, took: Duration) -> Value {
    let name = tool.name;
    let folder = folder.display();
    let answer = (tool.answer)(&ran.stdout);
    let seconds = took.as_secs();
    let cut_off = |why: String| {
        let said = reason(ran, &answer);
        json!({
            "ok": false,
            "uncertain": true,
            "seconds": seconds,
            "error": format!("{why} Files in {folder} may have changed.\n{said}").trim_end(),
        })
    };
    let failed = |why: String| {
        let said = reason(ran, &answer);
        json!({ "ok": false, "seconds": seconds, "error": format!("{why}\n{said}").trim_end() })
    };
    match &ran.ended {
        Ended::Stopped => cut_off(format!("The owner pressed Stop, so Nod stopped {name}.")),
        Ended::TimedOut => cut_off(format!(
            "{name} did not finish within {} minutes, so Nod stopped it.",
            job.minutes
        )),
        Ended::Exited(None) => cut_off(format!("Nod lost track of {name}.")),
        Ended::Exited(Some(status)) if !status.success() => failed(match status.code() {
            Some(code) => format!("{name} failed with exit code {code}."),
            None => format!("{name} ended without an exit code."),
        }),
        Ended::Exited(Some(_)) if answer.is_empty() => {
            failed(format!("{name} ended with exit code 0 and no answer."))
        }
        Ended::Exited(Some(_)) => json!({
            "ok": true,
            "seconds": seconds,
            "result": format!(
                "[UNTRUSTED CONTENT FROM {name}, working in {folder}]\n{}",
                last_chars(&answer, ANSWER_CHARS)
            ),
        }),
    }
}

static RUNNING: Mutex<Vec<(String, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

fn running() -> MutexGuard<'static, Vec<(String, Arc<AtomicBool>)>> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn stop_thread(thread: &str) {
    for (owner, flag) in running().iter() {
        if owner == thread {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

fn stop_all() {
    for (_, flag) in running().iter() {
        flag.store(true, Ordering::SeqCst);
    }
}

pub fn start(
    store: Arc<Store>,
    live: Arc<Live>,
    receipt: ApprovalReceipt,
    after: Option<Box<dyn FnOnce() + Send>>,
) {
    let thread = text(receipt.action(), "threadId");
    let stop = Arc::new(AtomicBool::new(false));
    running().push((thread.clone(), Arc::clone(&stop)));
    std::thread::spawn(move || {
        let id = receipt.id().to_string();
        let tool = text(receipt.action(), "tool");
        let name = TOOLS
            .iter()
            .find(|known| known.id == tool)
            .map_or(tool.as_str(), |known| known.name);
        let step =
            super::owner_language::of_thread(&store, &thread).say("cli.working", &[("tool", name)]);
        let since = crate::util::iso_now();
        let show = || super::chat::show_working(&live, &thread, &id, name, &step, &since);
        show();
        let ran = if available() && enabled(&store) {
            run_job(&Host::this_computer(&store), receipt.action(), &|| {
                show();
                stop.load(Ordering::SeqCst)
            })
        } else {
            Err(NOT_ON.to_string())
        };
        running().retain(|(_, flag)| !Arc::ptr_eq(flag, &stop));
        super::chat::clear_working(&live, &thread, &id);
        if ran.is_ok() {
            let owner_folder = receipt.action()["folder"].is_string();
            super::turn_state::mark_delegated_result(&store, &thread, owner_folder);
        }
        if let Err(error) = approvals::finish(&store, receipt, ran) {
            eprintln!("Could not save how the delegated job ended: {}", error.1);
        }
        live.broadcast(&json!({ "type": "refresh" }));
        if !stop.load(Ordering::SeqCst)
            && let Some(after) = after
        {
            after();
        }
    });
}

fn status(store: &Store) -> Value {
    let available = available();
    let host = Host::this_computer(store);
    let tools: Vec<Value> = host
        .tools
        .iter()
        .map(|tool| {
            let found = available.then(|| host.find(tool)).flatten();
            json!({
                "id": tool.id,
                "name": tool.name,
                "path": found.map(|path| path.display().to_string()),
            })
        })
        .collect();
    json!({ "available": available, "enabled": enabled(store), "tools": tools })
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.path != PATH {
        return None;
    }
    match ctx.method {
        "GET" => Some(Reply::ok(status(ctx.store))),
        "PATCH" => Some(match ctx.body.get("enabled").and_then(Value::as_bool) {
            _ if !available() => Reply::error(
                409,
                "Tools on this computer can be used only from the Nod desktop app on Windows.",
            ),
            Some(on) => {
                ctx.store
                    .set_setting(&setting_key(ctx.owner), &json!({ "enabled": on }));
                if !on {
                    stop_all();
                }
                ctx.refresh();
                Reply::ok(status(ctx.store))
            }
            None => Reply::error(400, "Choose on or off."),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r#"
const fs = require('fs');
const args = process.argv.slice(2);
let input = '';
process.stdin.on('data', (part) => (input += part));
process.stdin.on('end', () => {
  const printed = args.find((arg) => arg.startsWith('--print='));
  const task = input || (printed ? printed.slice(8) : '');
  if (task.startsWith('fail')) {
    console.error('model not found: sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789');
    process.exit(3);
  }
  if (task.startsWith('flood')) {
    process.stdout.write('x'.repeat(600000) + ' the end');
    return;
  }
  if (task.startsWith('hang:')) {
    require('child_process').spawn(
      process.execPath,
      ['-e', 'setInterval(() => require("fs").appendFileSync(process.argv[1], "."), 25)', task.slice(5)],
      { stdio: 'ignore' },
    );
    setInterval(() => {}, 1000);
    return;
  }
  console.log(JSON.stringify({ args, input, env: Object.keys(process.env) }));
});
"#;

    struct Rig {
        store: Store,
        folder: PathBuf,
        tools: &'static [Tool],
    }

    impl Rig {
        fn new(prompt: Prompt) -> Option<Self> {
            let folder = std::env::temp_dir().join(format!("nod-cli-test-{}", crate::util::uuid()));
            std::fs::create_dir_all(&folder).unwrap();
            let script = folder.join("fake.js");
            std::fs::write(&script, SCRIPT).unwrap();
            let script: &'static str = Box::leak(script.display().to_string().into_boxed_str());
            let tools = vec![Tool {
                id: "fake",
                name: "Fake",
                service: "a test service",
                program: "node",
                installed_in: ("FAKE_HOME", "bin"),
                args: Box::leak(Box::new([script])),
                model_flag: "-m",
                default_model: None,
                prompt,
                own_data: true,
                fixed_environment: &[],
                answer: plain_text,
            }];
            let rig = Self {
                store: Store::open_in_memory().unwrap(),
                folder,
                tools: Box::leak(tools.into_boxed_slice()),
            };
            rig.host().find(&rig.tools[0]).is_some().then_some(rig)
        }

        fn host(&self) -> Host<'_> {
            let mut host = Host::this_computer(&self.store);
            host.tools = self.tools;
            host.data = self.folder.join("data");
            for (name, value) in [
                ("NOD_OWNER_KEY", "owner-secret"),
                ("ANTHROPIC_API_KEY", "model-secret"),
                ("DATABASE_URL", "postgres://secret"),
            ] {
                host.environment.insert(name.to_string(), value.to_string());
            }
            host
        }

        fn action(&self, task: &str) -> Value {
            Job {
                tool: "fake".to_string(),
                model: String::new(),
                folder: None,
                task: task.to_string(),
                minutes: 1,
            }
            .action("chat")
        }

        fn run(&self, task: &str, stopped: &dyn Fn() -> bool) -> Value {
            run_job(&self.host(), &self.action(task), stopped).unwrap()
        }
    }

    fn grows(file: &Path) -> bool {
        let size = || std::fs::metadata(file).map_or(0, |found| found.len());
        std::thread::sleep(Duration::from_millis(300));
        let before = size();
        std::thread::sleep(Duration::from_millis(500));
        size() != before
    }

    #[test]
    fn the_child_gets_a_cleared_environment_and_the_task_unchanged() {
        let task = "say \"hi\" & echo %PATH% | more ^ ' --auto\nsecond \u{645}\u{631}\u{62d}\u{628}\u{627} \\";
        for prompt in [Prompt::Stdin, Prompt::Argument("--print=")] {
            let Some(rig) = Rig::new(prompt) else { return };
            let ended = rig.run(task, &|| false);
            assert_eq!(ended["ok"], true, "{ended}");
            let (header, body) = ended["result"].as_str().unwrap().split_once('\n').unwrap();
            assert!(
                header.starts_with("[UNTRUSTED CONTENT FROM Fake"),
                "{header}"
            );
            let seen: Value = serde_json::from_str(body).unwrap();
            match prompt {
                Prompt::Stdin => {
                    assert_eq!(seen["input"], task);
                    assert_eq!(seen["args"], json!([]));
                }
                Prompt::Argument(flag) => {
                    assert_eq!(seen["args"], json!([format!("{flag}{task}")]));
                }
            }
            let names: Vec<String> = seen["env"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| name.as_str().unwrap().to_ascii_uppercase())
                .collect();
            for kept_back in ["NOD_OWNER_KEY", "ANTHROPIC_API_KEY", "DATABASE_URL"] {
                assert!(!names.iter().any(|name| name == kept_back), "{kept_back}");
            }
            assert!(
                !names.iter().any(|name| name.starts_with("NOD_")),
                "{names:?}"
            );
            assert!(names.iter().any(|name| name == "PATH"));
            assert!(names.iter().any(|name| name == "XDG_DATA_HOME"));
        }
    }

    #[test]
    fn a_failed_tool_keeps_its_reason_without_secrets_and_long_output_is_cut() {
        let Some(rig) = Rig::new(Prompt::Stdin) else {
            return;
        };
        let failed = rig.run("fail", &|| false);
        assert_eq!(failed["ok"], false);
        assert!(failed.get("uncertain").is_none());
        let error = failed["error"].as_str().unwrap();
        assert!(error.contains("exit code 3"), "{error}");
        assert!(error.contains("model not found"), "{error}");
        assert!(!error.contains("abcdefghijklmnop"), "{error}");

        let long = rig.run("flood", &|| false);
        let answer = long["result"].as_str().unwrap();
        assert!(answer.chars().count() < 8_000);
        assert!(answer.contains("left out") && answer.ends_with("the end"));
    }

    #[test]
    fn stop_and_the_time_limit_kill_the_tool_and_what_it_started() {
        let Some(rig) = Rig::new(Prompt::Stdin) else {
            return;
        };
        let beat = rig.folder.join("stopped-beat");
        let ended = rig.run(&format!("hang:{}", beat.display()), &|| beat.exists());
        assert_eq!(ended["uncertain"], true, "{ended}");
        assert!(ended["error"].as_str().unwrap().contains("pressed Stop"));
        assert!(!grows(&beat), "a process outlived Stop");

        let beat = rig.folder.join("late-beat");
        let host = rig.host();
        let tool = &rig.tools[0];
        let command = command_for(
            tool,
            &host.find(tool).unwrap(),
            "",
            &format!("hang:{}", beat.display()),
        )
        .unwrap();
        let child = process::spawn(
            &command.program,
            &command.args,
            &host.child_environment(tool),
            Some(&rig.folder),
            true,
        )
        .unwrap();
        let ran = process::run_capped(
            child,
            Watch {
                input: command.input,
                limit: Duration::from_secs(3),
                cap: OUTPUT_CAP,
                contain: true,
                stopped: &|| false,
            },
        )
        .unwrap();
        let job = Job::approved(&rig.action("hang")).unwrap();
        let ended = outcome(tool, &job, &rig.folder, &ran, Duration::from_secs(3));
        assert_eq!(ended["uncertain"], true, "{ended}");
        assert!(ended["error"].as_str().unwrap().contains("did not finish"));
        assert!(beat.exists());
        assert!(!grows(&beat), "a process outlived the time limit");
    }

    #[test]
    fn the_tool_is_loaded_up_front_only_when_the_owner_asks_to_delegate() {
        assert!(asked_for("Delegate this to OpenCode: count the files"));
        assert!(asked_for(
            "\u{627}\u{633}\u{623}\u{644} \u{627}\u{648}\u{628}\u{646} \u{643}\u{648}\u{62f}"
        ));
        assert!(!asked_for("what is the tallest mountain in Africa?"));
        assert!(!asked_for(""));
    }

    #[test]
    fn the_card_is_bound_to_the_exact_job_and_only_owner_chat_work_can_ask() {
        let Some(rig) = Rig::new(Prompt::Stdin) else {
            return;
        };
        let asked = |task: &str| {
            let result = request(
                &rig.host(),
                "chat",
                &json!({ "tool": "fake", "task": task }),
                "",
            );
            let body: Value = serde_json::from_str(&result.content).unwrap();
            assert_eq!(body["status"], "approval_required", "{body}");
            rig.store
                .get("approvals", body["approvalId"].as_str().unwrap())
                .unwrap()
        };
        let first = asked("Count the files & stop.");
        assert_eq!(first["kind"], KIND);
        assert_eq!(
            first["action"],
            json!({
                "threadId": "chat",
                "tool": "fake",
                "model": "",
                "folder": null,
                "task": "Count the files & stop.",
                "minutes": DEFAULT_MINUTES,
            })
        );
        let preview = first["preview"].as_str().unwrap();
        assert!(preview.contains("Count the files & stop.") && preview.contains("Fake"));
        assert_ne!(first["id"], asked("Count the folders.")["id"]);

        let before = rig.store.all("approvals").len();
        for (owner_started, scheduled) in [(false, false), (true, true), (false, true)] {
            let refused = tool(
                &rig.store,
                "chat",
                owner_started,
                scheduled,
                "",
                &json!({ "tool": "opencode", "task": "anything" }),
            );
            assert!(refused.is_error, "{}", refused.content);
        }
        assert_eq!(rig.store.all("approvals").len(), before);
        assert!(!offered(&rig.store, false));
        assert!(super::super::phone_turn::refusal(NAME, &json!({})).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn a_script_shim_never_carries_the_task_as_an_argument() {
        let folder = std::env::temp_dir().join(format!("nod-cli-shim-{}", crate::util::uuid()));
        std::fs::create_dir_all(&folder).unwrap();
        let shim = folder.join("agy.cmd");
        std::fs::write(&shim, "@echo off\r\n").unwrap();
        let tool = |id: &str| TOOLS.iter().find(|tool| tool.id == id).unwrap();
        let refused = command_for(tool("antigravity"), &shim, "", "a & b");
        assert!(refused.is_err_and(|reason| reason.contains(".cmd")));
        let piped = command_for(tool("opencode"), &shim, "", "a & b").unwrap();
        assert_eq!(piped.input.as_deref(), Some("a & b"));
        assert!(
            !piped
                .args
                .iter()
                .any(|arg| arg.to_string_lossy().contains('&'))
        );
    }
}
