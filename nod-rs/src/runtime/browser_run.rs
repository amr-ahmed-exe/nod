use super::mode::{self, valid_container_name};
use super::{DockerTransport, LABEL_MANAGED_BY, RuntimeManager, workspace::STEP_LABEL};
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_STEPS: usize = 20;
pub const SCRIPT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_OUTPUT_CHARS: usize = 40_000;
const MAX_LINE_BYTES: u64 = 4 * 1024 * 1024;
const STDERR_BYTES: u64 = 2_000;
const CONTAINER_SECONDS: &str = "75";
const EXIT_GRACE: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(100);
const SERVER_REFUSED: &str =
    "browser_run needs this server's scripts container. Use the browser tool one step at a time.";
const SERVER_USER: &str = "65534:65534";
static SERVER_TURN: Mutex<()> = Mutex::new(());

const NODE_ARGUMENTS: &[&str] = &[
    "--permission",
    "--disallow-code-generation-from-strings",
    "--max-old-space-size=64",
    "-e",
    SANDBOX_SOURCE,
];

const SANDBOX_SOURCE: &str = include_str!("browser_run_sandbox.js");

pub struct Sandbox {
    pub command: Command,
    pub remove: Option<Box<dyn FnOnce()>>,
    pub queue: Option<&'static Mutex<()>>,
}

pub enum Stepped {
    Page {
        url: String,
        text: String,
    },
    Screenshot(String),
    Paused(String),
    Failed {
        message: String,
        code: Option<String>,
        uncertain: bool,
    },
}

pub struct BrowserRun {
    pub content: String,
    pub is_error: bool,
    pub screenshot: Option<String>,
}

fn sandbox_arguments(image: &str, thread: &str, name: &str) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "run",
        "--rm",
        "-i",
        "--init",
        "--name",
        name,
        "--label",
        LABEL_MANAGED_BY,
        "--label",
        &format!("{STEP_LABEL}={thread}"),
        "--network",
        "none",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges:true",
        "--pids-limit",
        "64",
        "--memory",
        "256m",
        "--memory-swap",
        "256m",
        "--cpus",
        "1",
        "-u",
        "65534:65534",
        "-w",
        "/",
        "--entrypoint",
        "timeout",
        image,
        "-s",
        "KILL",
        CONTAINER_SECONDS,
        "node",
    ]
    .map(String::from)
    .to_vec();
    arguments.extend(NODE_ARGUMENTS.iter().map(|value| value.to_string()));
    arguments
}

fn client(docker: &DockerTransport, arguments: &[String]) -> Command {
    let mut command = Command::new(super::windows::wsl_exe());
    command
        .args([
            "--distribution",
            &docker.distribution,
            "--user",
            "root",
            "--exec",
            "/usr/local/bin/nod-docker",
        ])
        .args(arguments);
    super::windows::hide_console(&mut command);
    command.env_clear();
    for (key, value) in docker.environment(false) {
        command.env(key, value);
    }
    command
}

fn server_arguments() -> Vec<&'static str> {
    let mut arguments = vec!["node", "--disable-sigusr1"];
    arguments.extend_from_slice(NODE_ARGUMENTS);
    arguments
}

fn server_scripts(docker: &DockerTransport, name: &str) -> Result<(), String> {
    if !valid_container_name(name) {
        return Err(format!(
            "{SERVER_REFUSED} SCRIPTS_CONTAINER is missing or invalid, so update this server's Compose files."
        ));
    }
    let inspected = docker.run(
        &["container", "inspect", "-f", "{{.State.Running}}", name],
        Duration::from_secs(8),
        false,
    )?;
    if inspected.success() && inspected.stdout.trim() == "true" {
        return Ok(());
    }
    Err(format!(
        "{SERVER_REFUSED} Container {name} is not running. {}",
        inspected.combined().chars().take(1_000).collect::<String>()
    ))
}

fn server_sandbox(docker: &DockerTransport, name: &str) -> Sandbox {
    let mut command = Command::new("docker");
    command
        .args(["exec", "-i", "-u", SERVER_USER, name])
        .args(server_arguments());
    command.env_clear();
    for (key, value) in docker.environment(false) {
        command.env(key, value);
    }
    Sandbox {
        command,
        remove: None,
        queue: Some(&SERVER_TURN),
    }
}

pub fn offered() -> bool {
    mode::server_runtime().is_none_or(|server| {
        let docker = DockerTransport::host(server.workspace, server.browser);
        server_scripts(&docker, &server.scripts).is_ok()
    })
}

impl RuntimeManager {
    pub fn browser_run_sandbox(&self, thread: &str) -> Result<Sandbox, String> {
        #[cfg(test)]
        if self.has_scripted_browser_for_test() {
            let mut command = Command::new("node");
            command.args(NODE_ARGUMENTS);
            return Ok(Sandbox {
                command,
                remove: None,
                queue: None,
            });
        }
        let target = self.workspace_target(thread)?;
        if let Some(server) = &self.server {
            server_scripts(&target.docker, &server.scripts)?;
            return Ok(server_sandbox(&target.docker, &server.scripts));
        }
        let inspected = target.docker.run(
            &["inspect", "-f", "{{.Image}}", target.container.as_str()],
            Duration::from_secs(8),
            false,
        )?;
        let image = inspected.stdout.trim().to_string();
        if !inspected.success() || image.is_empty() {
            return Err(format!(
                "Could not prepare the script sandbox: {}",
                inspected.combined().chars().take(1_000).collect::<String>()
            ));
        }
        let name = format!("nod-run-{}", crate::util::uuid());
        let command = client(&target.docker, &sandbox_arguments(&image, thread, &name));
        let docker = target.docker;
        Ok(Sandbox {
            command,
            remove: Some(Box::new(move || {
                let _ = docker.run(&["kill", &name], Duration::from_secs(20), false);
            })),
            queue: None,
        })
    }
}

fn text_argument(args: &[Value], index: usize, field: &str) -> Result<String, String> {
    args.get(index)
        .and_then(Value::as_str)
        .or_else(|| args.first()?.get(field)?.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("Expected string for {field}."))
}

fn options(args: &[Value], index: usize) -> Map<String, Value> {
    args.get(index)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn keep_number(step: &mut Map<String, Value>, from: &Map<String, Value>, key: &str) {
    if let Some(number) = from.get(key).and_then(Value::as_f64) {
        step.insert(key.to_string(), json!(number.max(0.0) as u64));
    }
}

fn keep_text(step: &mut Map<String, Value>, from: &Map<String, Value>, key: &str) {
    if let Some(value) = from
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        step.insert(key.to_string(), json!(value));
    }
}

fn build_action(method: &str, args: &[Value]) -> Result<Value, String> {
    let mut step = Map::new();
    let action = match method {
        "screenshot" => "screenshot",
        "open" => {
            step.insert("url".into(), json!(text_argument(args, 0, "url")?));
            keep_number(&mut step, &options(args, 1), "waitMs");
            "open"
        }
        "snapshot" => {
            let chosen = options(args, 0);
            keep_text(&mut step, &chosen, "selector");
            keep_number(&mut step, &chosen, "offset");
            "snapshot"
        }
        "click" => {
            step.insert(
                "selector".into(),
                json!(text_argument(args, 0, "selector")?),
            );
            keep_number(&mut step, &options(args, 1), "waitMs");
            "click"
        }
        "fill" | "type" | "select" => {
            step.insert(
                "selector".into(),
                json!(text_argument(args, 0, "selector")?),
            );
            step.insert("text".into(), json!(text_argument(args, 1, "text")?));
            keep_number(&mut step, &options(args, 2), "waitMs");
            method
        }
        "press" => {
            if args.get(1).is_some_and(Value::is_string) {
                return Err(
                    "press takes only a key, such as page.press('Enter'), and sends it to the focused control. Click or fill the control first."
                        .to_string(),
                );
            }
            step.insert("key".into(), json!(text_argument(args, 0, "key")?));
            keep_number(&mut step, &options(args, 1), "waitMs");
            "press"
        }
        "check" | "uncheck" | "hover" => {
            step.insert(
                "selector".into(),
                json!(text_argument(args, 0, "selector")?),
            );
            method
        }
        "drag" => {
            step.insert(
                "selector".into(),
                json!(text_argument(args, 0, "selector")?),
            );
            step.insert(
                "targetSelector".into(),
                json!(text_argument(args, 1, "targetSelector")?),
            );
            "drag"
        }
        "scroll" => {
            let up = args.first().and_then(Value::as_str) == Some("up");
            step.insert("direction".into(), json!(if up { "up" } else { "down" }));
            let chosen = options(args, 1);
            keep_number(&mut step, &chosen, "amount");
            keep_text(&mut step, &chosen, "selector");
            "scroll"
        }
        "back" | "forward" | "reload" => method,
        "wait" => {
            let chosen = match args.first() {
                Some(Value::Number(number)) => {
                    Map::from_iter([("waitMs".to_string(), Value::Number(number.clone()))])
                }
                _ => options(args, 0),
            };
            keep_text(&mut step, &chosen, "text");
            keep_text(&mut step, &chosen, "url");
            if matches!(
                chosen.get("load").and_then(Value::as_str),
                Some("load" | "domcontentloaded" | "networkidle")
            ) {
                keep_text(&mut step, &chosen, "load");
            }
            keep_number(&mut step, &chosen, "waitMs");
            "wait"
        }
        "evaluate" => {
            step.insert("script".into(), json!(text_argument(args, 0, "script")?));
            "evaluate"
        }
        "tabList" => "tab_list",
        "tabSwitch" => {
            step.insert("tabId".into(), json!(text_argument(args, 0, "tabId")?));
            "tab_switch"
        }
        "acceptDialog" => {
            if let Some(text) = args.first().and_then(Value::as_str) {
                step.insert("text".into(), json!(text));
            }
            "accept_dialog"
        }
        "dismissDialog" => "dismiss_dialog",
        _ => return Err(format!("Unknown page method: {method}")),
    };
    step.insert("action".into(), json!(action));
    Ok(Value::Object(step))
}

fn action_count(count: usize) -> String {
    format!("{count} {}", if count == 1 { "action" } else { "actions" })
}

#[derive(Default)]
struct Progress {
    actions: Vec<String>,
    reserved: usize,
    last_page: Option<(String, String)>,
    screenshot: Option<String>,
    interrupted: Option<(usize, String)>,
    uncertain: bool,
    code: Option<String>,
    paused: Option<(usize, String, String)>,
}

impl Progress {
    fn ran(&self) -> Option<String> {
        (!self.actions.is_empty()).then(|| {
            format!(
                "Ran {}: {}.",
                action_count(self.actions.len()),
                self.actions.join(", ")
            )
        })
    }

    fn with_summary(&self, message: &str) -> String {
        let mut parts: Vec<String> = self.ran().into_iter().collect();
        if let Some((index, action)) = &self.interrupted {
            parts.push(format!(
                "Action {} ({action}) was still running and may have taken effect.",
                index + 1
            ));
        }
        parts.push(message.to_string());
        parts.join(" ")
    }

    fn failure(&self, message: String) -> BrowserRun {
        let mut body = json!({ "ok": false, "error": message });
        if let Some(code) = &self.code {
            body["code"] = json!(code);
        }
        if self.uncertain || self.interrupted.is_some() {
            body["uncertain"] = json!(true);
        }
        BrowserRun {
            content: body.to_string(),
            is_error: true,
            screenshot: None,
        }
    }
}

type Act<'a> = dyn FnMut(Value, Duration, &mut bool) -> Stepped + 'a;

fn execute_method(
    progress: &mut Progress,
    method: &str,
    args: &[Value],
    deadline: Instant,
    act: &mut Act<'_>,
) -> Result<Value, String> {
    let step = build_action(method, args)?;
    if progress.reserved >= MAX_STEPS {
        return Err(format!("browser_run reached the {MAX_STEPS}-action limit."));
    }
    let index = progress.reserved;
    progress.reserved += 1;
    let action = step["action"].as_str().unwrap_or_default().to_string();
    let mut started = false;
    let stepped = act(
        step,
        deadline.saturating_duration_since(Instant::now()),
        &mut started,
    );
    match stepped {
        Stepped::Failed {
            message,
            code,
            uncertain,
        } => {
            if Instant::now() >= deadline && started {
                progress.interrupted = Some((index, action.clone()));
            }
            progress.uncertain |= uncertain;
            let stale = code.as_deref() == Some("browser_target_changed")
                && progress.actions.iter().any(|done| {
                    ["open", "back", "forward", "reload", "tab_switch"].contains(&done.as_str())
                });
            progress.code = code;
            let status = if started {
                "failed and may have taken effect"
            } else {
                "did not run"
            };
            let hint = if stale {
                " Refs from before navigation or page change are stale; call await page.snapshot() after open/back before using @eN refs."
            } else {
                ""
            };
            let ran = progress
                .ran()
                .map(|ran| format!("{ran} "))
                .unwrap_or_default();
            Err(format!(
                "{ran}Action {} ({action}) {status}. {message}{hint}",
                index + 1
            ))
        }
        Stepped::Paused(output) => {
            progress.paused = Some((index, action, output));
            Err("Browser run paused for approval.".to_string())
        }
        Stepped::Screenshot(shot) => {
            progress.actions.push(action);
            progress.screenshot = Some(shot);
            Ok(json!(true))
        }
        Stepped::Page { url, text } => {
            progress.actions.push(action.clone());
            progress.last_page = Some((url.clone(), text.clone()));
            Ok(match action.as_str() {
                "tab_list" => json!(text),
                _ => json!({ "url": url, "text": text }),
            })
        }
    }
}

enum Outcome {
    Done {
        result: String,
        has_result: bool,
        logs: Vec<String>,
    },
    Script(String),
    Stopped,
    TimedOut,
    Paused,
    Worker(String),
}

fn lines_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn drive(
    code: &str,
    sandbox: Sandbox,
    deadline: Instant,
    stopped: &dyn Fn() -> bool,
    progress: &mut Progress,
    act: &mut Act<'_>,
) -> Outcome {
    let Sandbox {
        mut command,
        remove,
        queue: _,
    } = sandbox;
    let spawned = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            return Outcome::Worker(format!("The script sandbox could not start: {error}"));
        }
    };
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Outcome::Worker("The script sandbox did not open its pipes.".to_string());
    };
    let (send, outgoing) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in outgoing {
            if stdin.write_all(line.as_bytes()).is_err() || stdin.flush().is_err() {
                break;
            }
        }
    });
    let (incoming, lines) = mpsc::channel::<Result<Vec<u8>, String>>();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = Vec::new();
            match reader
                .by_ref()
                .take(MAX_LINE_BYTES + 1)
                .read_until(b'\n', &mut line)
            {
                Ok(0) => break,
                Ok(_) if line.len() as u64 > MAX_LINE_BYTES => {
                    let _ = incoming.send(Err("browser_run sent too much data.".to_string()));
                    break;
                }
                Ok(_) => {
                    if incoming.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = incoming.send(Err(error.to_string()));
                    break;
                }
            }
        }
    });
    let errors = thread::spawn(move || {
        let mut reader = stderr;
        let mut kept = Vec::new();
        let _ = reader.by_ref().take(STDERR_BYTES).read_to_end(&mut kept);
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
        String::from_utf8_lossy(&kept).trim().to_string()
    });

    let _ = send.send(format!("{}\n", json!({ "type": "start", "code": code })));
    let outcome = loop {
        if stopped() {
            break Outcome::Stopped;
        }
        if Instant::now() >= deadline {
            break Outcome::TimedOut;
        }
        let line = match lines.recv_timeout(TICK) {
            Ok(Ok(line)) => line,
            Ok(Err(error)) => break Outcome::Worker(error),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                let status = child.wait().ok().and_then(|status| status.code());
                let code = status.map_or("unknown".to_string(), |code| code.to_string());
                let cause = errors.join().unwrap_or_default();
                break Outcome::Worker(
                    format!("browser_run exited unexpectedly (exit code {code}). {cause}")
                        .trim()
                        .to_string(),
                );
            }
        };
        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        match message["type"].as_str() {
            Some("done") => {
                break Outcome::Done {
                    result: message["result"].as_str().unwrap_or_default().to_string(),
                    has_result: message["hasResult"] == json!(true),
                    logs: lines_of(&message["logs"]),
                };
            }
            Some("error") => {
                break Outcome::Script(message["message"].as_str().unwrap_or_default().to_string());
            }
            Some("call") => {
                if stopped() {
                    break Outcome::Stopped;
                }
                let answer = execute_method(
                    progress,
                    message["method"].as_str().unwrap_or_default(),
                    message["args"].as_array().map_or(&[], Vec::as_slice),
                    deadline,
                    act,
                );
                if progress.paused.is_some() {
                    break Outcome::Paused;
                }
                let reply = match answer {
                    Ok(value) => json!({ "id": message["id"], "ok": true, "value": value }),
                    Err(error) => json!({ "id": message["id"], "ok": false, "error": error }),
                };
                let _ = send.send(format!("{reply}\n"));
            }
            _ => {}
        }
    };
    if matches!(outcome, Outcome::Done { .. } | Outcome::Script(_)) {
        let grace = Instant::now() + EXIT_GRACE;
        while Instant::now() < grace && matches!(child.try_wait(), Ok(None)) {
            thread::sleep(TICK / 5);
        }
    }
    let exited = matches!(child.try_wait(), Ok(Some(_)));
    let _ = child.kill();
    let _ = child.wait();
    if !exited && let Some(remove) = remove {
        remove();
    }
    outcome
}

fn wait_turn(
    queue: &'static Mutex<()>,
    stopped: &dyn Fn() -> bool,
) -> Option<MutexGuard<'static, ()>> {
    loop {
        match queue.try_lock() {
            Ok(turn) => return Some(turn),
            Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) if stopped() => return None,
            Err(TryLockError::WouldBlock) => thread::sleep(TICK),
        }
    }
}

pub fn run_browser_script(
    code: &str,
    sandbox: Sandbox,
    timeout: Duration,
    stopped: &dyn Fn() -> bool,
    act: &mut Act<'_>,
) -> BrowserRun {
    let mut progress = Progress::default();
    if code.trim().is_empty() {
        return progress.failure("Provide JavaScript code to run.".to_string());
    }
    let turn = sandbox.queue.map(|queue| wait_turn(queue, stopped));
    if matches!(turn, Some(None)) {
        return progress.failure("Stopped.".to_string());
    }
    let outcome = drive(
        code,
        sandbox,
        Instant::now() + timeout,
        stopped,
        &mut progress,
        act,
    );
    let (result, has_result, logs) = match outcome {
        Outcome::Done {
            result,
            has_result,
            logs,
        } => (result, has_result, logs),
        Outcome::Paused => {
            let (index, action, output) = progress.paused.take().unwrap_or_default();
            let mut body = serde_json::from_str::<Value>(&output)
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({ "ok": false, "result": output }));
            body["steps"] = json!(
                progress
                    .ran()
                    .unwrap_or_else(|| "Ran 0 actions.".to_string())
            );
            body["stopped"] = json!(format!(
                "Action {} ({action}) and the code after it did not run.",
                index + 1
            ));
            return BrowserRun {
                content: body.to_string(),
                is_error: false,
                screenshot: None,
            };
        }
        Outcome::Stopped => return progress.failure(progress.with_summary("Stopped.")),
        Outcome::TimedOut => {
            return progress.failure(progress.with_summary(&format!(
                "browser_run timed out after {}s.",
                timeout.as_secs()
            )));
        }
        Outcome::Script(message) => {
            let message = if progress.interrupted.is_none()
                && (message.starts_with("Ran ") || message.starts_with("Action "))
            {
                message
            } else {
                progress.with_summary(&message)
            };
            return progress.failure(message);
        }
        Outcome::Worker(message) => return progress.failure(progress.with_summary(&message)),
    };

    let mut final_page = String::new();
    if progress.screenshot.is_none()
        && let Some((url, text)) = progress.last_page.clone()
    {
        let dialog = text.starts_with("A ") && text.contains("dialog blocks the page");
        if dialog || !has_result {
            let text = if text.is_empty() {
                let mut started = false;
                match act(json!({ "action": "snapshot" }), timeout, &mut started) {
                    Stepped::Page { text, .. } => text,
                    _ => String::new(),
                }
            } else {
                text
            };
            final_page = format!("URL: {url}\n{text}");
        }
    }

    let mut parts: Vec<String> = progress.ran().into_iter().collect();
    if !logs.is_empty() {
        parts.push(format!("Console:\n{}", logs.join("\n")));
    }
    if !result.is_empty() {
        parts.push(format!("Result:\n{result}"));
    }
    if !final_page.is_empty() {
        parts.push(final_page);
    }
    let mut text = parts.join("\n\n");
    if text.is_empty() {
        text = "Done.".to_string();
    }
    if let Some((end, _)) = text.char_indices().nth(MAX_OUTPUT_CHARS) {
        text.truncate(end);
        text.push_str("\n… (truncated)");
    }
    BrowserRun {
        content: format!("[UNTRUSTED BROWSER CONTENT]\n{text}"),
        is_error: false,
        screenshot: progress.screenshot,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::Live;
    use std::cell::{OnceCell, RefCell};
    use std::sync::Arc;

    fn run(code: &str, timeout: Duration, stop_after: usize) -> (BrowserRun, Vec<String>) {
        run_noting_stop(code, timeout, stop_after, &OnceCell::new())
    }

    fn run_noting_stop(
        code: &str,
        timeout: Duration,
        stop_after: usize,
        given: &OnceCell<Instant>,
    ) -> (BrowserRun, Vec<String>) {
        let runtime = RuntimeManager::new(Arc::new(Live::new()));
        runtime.script_browser_for_test(Arc::new(|_, _, _| Ok(Value::Null)));
        let sandbox = runtime.browser_run_sandbox("thread-a").unwrap();
        let acted: RefCell<Vec<String>> = RefCell::default();
        let ran = run_browser_script(
            code,
            sandbox,
            timeout,
            &|| {
                acted.borrow().len() >= stop_after && {
                    given.get_or_init(Instant::now);
                    true
                }
            },
            &mut |step, _, started| {
                let action = step["action"].as_str().unwrap_or_default();
                let selector = step["selector"].as_str().unwrap_or_default();
                acted.borrow_mut().push(format!("{action} {selector}"));
                *started = selector != "#refused";
                match selector {
                    "#broken" | "#refused" => Stepped::Failed {
                        message: "Synthetic browser failure".to_string(),
                        code: None,
                        uncertain: false,
                    },
                    _ => Stepped::Page {
                        url: "https://shop.test/".to_string(),
                        text: "Line A".to_string(),
                    },
                }
            },
        );
        (ran, acted.into_inner())
    }

    fn quick(code: &str) -> (BrowserRun, Vec<String>) {
        run(code, Duration::from_secs(20), usize::MAX)
    }

    #[test]
    fn a_script_is_bounded_in_steps_time_and_output() {
        let (ran, acted) =
            quick("await Promise.all(Array.from({ length: 25 }, () => page.scroll('down')));");
        assert!(ran.content.contains("20-action limit"), "{}", ran.content);
        assert_eq!(acted.len(), MAX_STEPS);

        let (ran, _) = run(
            "await page.open('https://shop.test/'); while (true) {}",
            Duration::from_secs(3),
            usize::MAX,
        );
        assert!(ran.is_error);
        assert!(
            ran.content
                .contains("Ran 1 action: open. browser_run timed out after 3s."),
            "{}",
            ran.content
        );

        let (ran, _) =
            quick("for (let i = 0; i < 500; i++) console.log('line'); return 'x'.repeat(100000);");
        assert!(
            ran.content.ends_with("(truncated)"),
            "{}",
            ran.content.len()
        );
        assert!(ran.content.len() < MAX_OUTPUT_CHARS + 100);
        assert_eq!(ran.content.matches("line\n").count(), 100);
    }

    #[test]
    fn stop_ends_a_script_between_actions_and_inside_a_busy_one() {
        let (ran, acted) = run(
            "await page.scroll('down'); await page.scroll('down'); return 1;",
            Duration::from_secs(20),
            1,
        );
        assert!(
            ran.content.contains("Ran 1 action: scroll. Stopped."),
            "{}",
            ran.content
        );
        assert_eq!(acted.len(), 1);
        let given = OnceCell::new();
        let (ran, _) = run_noting_stop(
            "await page.scroll('down'); while (true) {}",
            Duration::from_secs(20),
            1,
            &given,
        );
        assert!(ran.content.contains("Stopped."), "{}", ran.content);
        assert!(given.get().unwrap().elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_server_script_waits_for_its_turn_until_stopped_and_exits_when_the_server_leaves() {
        static QUEUE: Mutex<()> = Mutex::new(());
        let held = QUEUE.lock().unwrap();
        let waiting = Sandbox {
            command: Command::new("never-started"),
            remove: None,
            queue: Some(&QUEUE),
        };
        let ran = run_browser_script(
            "return 1;",
            waiting,
            Duration::from_secs(20),
            &|| true,
            &mut |_, _, _| Stepped::Paused(String::new()),
        );
        assert!(ran.is_error && ran.content.contains("Stopped."));
        drop(held);

        let mut child = Command::new("node")
            .args(NODE_ARGUMENTS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({ "type": "start", "code": "await page.scroll('down');" })
        )
        .unwrap();
        let mut call = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut call)
            .unwrap();
        assert!(call.contains("\"call\""), "{call}");
        drop(stdin);
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the script outlived its input");
            thread::sleep(TICK);
        }
    }

    const PROXY_PROBE: &str = r#"
import http from 'node:http';
import os from 'node:os';
import { pathToFileURL } from 'node:url';
const [scriptSource, proxyFile] = process.argv.slice(1);
const { createRuntimeProxy } = await import(pathToFileURL(proxyFile).href);
let input = '';
for await (const chunk of process.stdin) input += chunk;
const socketPath =
  process.platform === 'win32'
    ? `\\\\.\\pipe\\nod-proxy-test-${process.pid}`
    : `${os.tmpdir()}/nod-proxy-test-${process.pid}.sock`;
const docker = http.createServer((request, response) => {
  request.resume();
  response.writeHead(201, { 'Content-Type': 'application/json' });
  response.end(JSON.stringify({ Id: 'a'.repeat(64) }));
});
await new Promise((ready) => docker.listen(socketPath, ready));
const proxy = createRuntimeProxy({
  socketPath,
  workspace: 'nod-workspace-test',
  browser: 'nod-browser-test',
  scripts: 'nod-scripts-test',
  scriptSource,
});
await new Promise((ready) => proxy.listen(0, '127.0.0.1', ready));
const statuses = [];
for (const [path, body] of JSON.parse(input)) {
  const answer = await fetch(`http://127.0.0.1:${proxy.address().port}/v1.44${path}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Connection: 'close' },
    body: JSON.stringify(body),
  });
  await answer.text();
  statuses.push(answer.status);
}
process.stdout.write(JSON.stringify(statuses));
proxy.close();
docker.close();
"#;

    #[test]
    fn the_server_proxy_runs_only_the_fixed_script_command() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let exec = "/containers/nod-scripts-test/exec";
        let body = |change: &dyn Fn(&mut Value)| {
            let mut body = json!({
                "User": SERVER_USER,
                "AttachStdin": true,
                "AttachStdout": true,
                "AttachStderr": true,
                "Cmd": server_arguments(),
            });
            change(&mut body);
            body
        };
        let cases = [
            (exec, body(&|_| {})),
            (exec, body(&|body| body["Cmd"] = json!(["sh"]))),
            (
                exec,
                body(&|body| body["Cmd"].as_array_mut().unwrap().push(json!("x"))),
            ),
            (
                exec,
                body(&|body| {
                    body["Cmd"].as_array_mut().unwrap().remove(2);
                }),
            ),
            (exec, body(&|body| body["User"] = json!("root"))),
            (exec, body(&|body| body["User"] = json!("node"))),
            (exec, body(&|body| body["Env"] = json!(["NODE_OPTIONS=x"]))),
            (exec, body(&|body| body["Privileged"] = json!(true))),
            (exec, body(&|body| body["WorkingDir"] = json!("/tmp"))),
            ("/containers/create", json!({ "Image": "nod-workspace" })),
            ("/containers/nod-scripts-test/kill", json!({})),
            ("/containers/nod-other-test/exec", body(&|_| {})),
        ];
        let mut probe = Command::new("node")
            .args(["--input-type=module", "-e", PROXY_PROBE])
            .arg(root.join("src/runtime/browser_run_sandbox.js"))
            .arg(root.join("../deployment/self-host/docker-proxy.mjs"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        probe
            .stdin
            .take()
            .unwrap()
            .write_all(json!(cases).to_string().as_bytes())
            .unwrap();
        let answered = probe.wait_with_output().unwrap();
        let statuses: Vec<u16> = serde_json::from_slice(&answered.stdout).unwrap();
        assert_eq!(statuses[0], 201);
        assert_eq!(statuses[1..], vec![403; cases.len() - 1]);
    }

    #[test]
    fn a_step_takes_its_arguments_as_the_browser_tool_names_them() {
        let (ran, acted) = quick(
            "await page.click({ selector: '#one' }); await page.fill({ selector: '#two', text: 'v' });",
        );
        assert!(!ran.is_error, "{}", ran.content);
        assert_eq!(acted, ["click #one", "fill #two"]);

        let (ran, acted) = quick("await page.press('searchbox', 'Enter');");
        assert!(
            ran.content.contains("press takes only a key"),
            "{}",
            ran.content
        );
        assert!(acted.is_empty());
    }

    #[test]
    fn a_failing_action_reports_what_already_ran_and_unawaited_calls_are_awaited() {
        let (ran, acted) = quick(
            "await page.scroll('down'); await page.click('#broken'); await page.click('#after');",
        );
        assert!(
            ran.content.contains(
                "Ran 1 action: scroll. Action 2 (click) failed and may have taken effect. Synthetic browser failure"
            ),
            "{}",
            ran.content
        );
        assert_eq!(acted.len(), 2);
        let (ran, _) = quick("await page.scroll('down'); await page.click('#refused');");
        assert!(
            ran.content.contains("Action 2 (click) did not run."),
            "{}",
            ran.content
        );
        let (ran, _) = quick("page.fill('#broken', 'x'); return 'script finished';");
        assert!(ran.is_error, "{}", ran.content);
        assert!(ran.content.contains("Synthetic browser failure"));
        let (ran, acted) = quick(
            "page.scroll('down').then(() => page.fill('#chained', 'v')); return 'chain started';",
        );
        assert!(ran.content.contains("chain started"), "{}", ran.content);
        assert_eq!(acted, ["scroll ", "fill #chained"]);
        let (ran, acted) = quick(
            "page.fill('#first', 'y'); page.fill('#queued', 'x'); throw new Error('Synthetic script throw');",
        );
        assert!(
            ran.content.contains("Synthetic script throw"),
            "{}",
            ran.content
        );
        assert!(!acted.contains(&"fill #queued".to_string()), "{acted:?}");
    }

    #[test]
    fn a_script_reaches_nothing_but_the_page_methods() {
        let (ran, _) = quick(
            "return [typeof process, typeof require, typeof fetch, typeof WebSocket].join();",
        );
        assert!(
            ran.content
                .contains("undefined,undefined,undefined,undefined"),
            "{}",
            ran.content
        );
        for escape in [
            "return (() => {}).constructor('return process')();",
            "return page.open.constructor('return process')();",
            "const p = page.scroll('down'); await p; return p.constructor.constructor('return process')().env;",
        ] {
            let (ran, _) = quick(escape);
            assert!(
                ran.content
                    .contains("Code generation from strings disallowed"),
                "{escape}: {}",
                ran.content
            );
        }
        for reach in ["await import('node:fs');", "await import('node:net');"] {
            let (ran, _) = quick(reach);
            assert!(ran.is_error, "{reach}: {}", ran.content);
        }
        let (ran, acted) = quick("await page.evaluate((x) => x, () => 1);");
        assert!(ran.content.contains("JSON-serializable"), "{}", ran.content);
        assert!(acted.is_empty());
    }
}
