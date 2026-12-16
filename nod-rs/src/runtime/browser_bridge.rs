use super::health::DockerTransport;
use super::storage;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const BRIDGE_SCRIPT: &str = "/app/bridge.mjs";
const RESPONSE_LIMIT: usize = 20 * 1024 * 1024;
const CANCEL_GRACE: Duration = Duration::from_secs(5);
const METHODS: &[&str] = &[
    "act",
    "clear",
    "control",
    "currentPage",
    "retire",
    "screenshot",
    "typedLogin",
];

static ERROR_MESSAGES: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/shared/browser-errors.json"))
        .expect("browser-errors.json maps error codes to messages")
});

pub fn error_message(code: &str) -> Option<&'static str> {
    match code {
        "locked" => Some("The private browser is locked."),
        "cancelled" => Some("The browser action was cancelled."),
        _ => ERROR_MESSAGES.get(code).map(String::as_str),
    }
}

#[derive(Debug, Clone)]
pub struct BridgeError {
    pub message: String,
    pub code: Option<String>,
    pub detail: Option<String>,
    pub uncertain: bool,
}

impl BridgeError {
    pub fn known_message(&self) -> Option<&'static str> {
        if self.uncertain {
            return None;
        }
        error_message(self.code.as_deref()?)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            detail: None,
            uncertain: false,
        }
    }

    fn response(code: String, detail: Option<String>) -> Self {
        Self {
            message: error_message(&code)
                .unwrap_or("The private browser could not complete this action.")
                .to_string(),
            code: Some(code),
            detail,
            uncertain: false,
        }
    }

    fn uncertain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some("browser_target_changed".to_string()),
            detail: None,
            uncertain: true,
        }
    }
}

pub fn namespace(data_dir: &Path) -> String {
    let digest = storage::sha256_bytes(data_dir.to_string_lossy().as_bytes());
    format!("sk-{}", &digest[..24])
}

fn request_id() -> Result<String, BridgeError> {
    let mut bytes = crate::util::secure_random_bytes::<16>().map_err(|error| {
        BridgeError::unavailable(format!("Could not generate browser request ID: {error}"))
    })?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = storage::hex(&bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn request_frame(
    data_dir: &Path,
    bot: &str,
    thread: &str,
    method: &str,
    input: Option<&Value>,
) -> Result<(String, Value), BridgeError> {
    if !METHODS.contains(&method) {
        return Err(BridgeError::unavailable(
            "That private browser method is not supported.",
        ));
    }
    if !valid_identifier(bot) {
        return Err(BridgeError::unavailable("The browser bot ID is invalid."));
    }
    let retiring = method == "retire";
    if !retiring && !valid_identifier(thread) {
        return Err(BridgeError::unavailable(
            "The browser thread ID is invalid.",
        ));
    }
    if matches!(method, "act" | "control") && !input.is_some_and(Value::is_object) {
        return Err(BridgeError::unavailable("The browser action is missing."));
    }
    let since = if method == "typedLogin" {
        Some(
            input
                .and_then(|value| value.get("since"))
                .and_then(Value::as_u64)
                .ok_or_else(|| BridgeError::unavailable("The sign-in check needs a start time."))?,
        )
    } else {
        None
    };
    let id = request_id()?;
    let mut request = serde_json::Map::new();
    request.insert("id".to_string(), json!(id.clone()));
    request.insert("namespace".to_string(), json!(namespace(data_dir)));
    request.insert("method".to_string(), json!(method));
    request.insert("botId".to_string(), json!(bot));
    if !retiring {
        request.insert("threadId".to_string(), json!(thread));
    }
    if let Some(since) = since {
        request.insert("since".to_string(), json!(since));
    } else if let Some(input) = input {
        request.insert("input".to_string(), input.clone());
    }
    let frame = json!({ "type": "request", "request": Value::Object(request) });
    Ok((id, frame))
}

fn command(docker: &DockerTransport, container: &str) -> Command {
    let mut command = if docker.is_server() {
        let mut command = Command::new("docker");
        command.args(["exec", "-i", "-u", "node", container, "node", BRIDGE_SCRIPT]);
        command
    } else {
        let mut command = Command::new(super::windows::wsl_exe());
        command.args([
            "--distribution",
            &docker.distribution,
            "--user",
            "root",
            "--exec",
            "/usr/local/bin/nod-docker",
            "exec",
            "-i",
            container,
            "node",
            BRIDGE_SCRIPT,
        ]);
        super::windows::hide_console(&mut command);
        command
    };
    command.env_clear();
    for (key, value) in docker.environment(false) {
        command.env(key, value);
    }
    command
}

fn read_line(reader: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) => return Ok(line),
            Ok(_) => {
                line.push(byte[0]);
                if byte[0] == b'\n' {
                    return Ok(line);
                }
                if line.len() > RESPONSE_LIMIT {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "The private browser answer is too large.",
                    ));
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

fn wait_response(
    rx: &Receiver<Result<Vec<u8>, String>>,
    id: &str,
    deadline: Instant,
) -> Result<Option<Value>, BridgeError> {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        match rx.recv_timeout(remaining) {
            Ok(Ok(line)) => {
                let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                    return Err(BridgeError::uncertain(
                        "The private browser returned an unreadable answer.",
                    ));
                };
                if value.get("chunk").and_then(Value::as_str).is_some()
                    || value.get("frame").and_then(Value::as_str).is_some()
                {
                    continue;
                }
                if value.get("id").and_then(Value::as_str) != Some(id) {
                    return Err(BridgeError::uncertain(
                        "The private browser answered a different request.",
                    ));
                }
                if value.get("ok").and_then(Value::as_bool) == Some(true) {
                    return Ok(Some(value.get("result").cloned().unwrap_or(Value::Null)));
                }
                if let Some(error) = value.get("error").and_then(Value::as_str) {
                    let detail = value
                        .get("detail")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    return Err(BridgeError::response(error.to_string(), detail));
                }
                return Err(BridgeError::uncertain(
                    "The private browser sent an answer without a result.",
                ));
            }
            Ok(Err(error)) => return Err(BridgeError::uncertain(error)),
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(BridgeError::uncertain(
                    "The private browser stopped before it answered.",
                ));
            }
        }
    }
}

fn unfinished_message(method: &str, timeout: Duration) -> String {
    format!(
        "The private browser did not finish {method} within {} seconds, so Nod stopped it. The page may have changed, so reopen it before continuing. Nod does not run the action again by itself.",
        timeout.as_secs()
    )
}

pub struct Session<'a> {
    pub bot: &'a str,
    pub thread: &'a str,
}

pub fn call(
    docker: &DockerTransport,
    container: &str,
    data_dir: &Path,
    session: Session<'_>,
    method: &str,
    input: Option<&Value>,
    timeout: Duration,
) -> Result<Value, BridgeError> {
    let (id, frame) = request_frame(data_dir, session.bot, session.thread, method, input)?;
    let mut child: Child = command(docker, container)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            BridgeError::unavailable(format!("The private browser could not start: {error}"))
        })?;
    let mut stdin = child.stdin.take().ok_or_else(|| {
        BridgeError::unavailable("The private browser did not accept its request.")
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        BridgeError::unavailable("The private browser did not open its response.")
    })?;
    if let Some(mut stderr) = child.stderr.take() {
        thread::spawn(move || {
            let _ = io::copy(&mut stderr, &mut io::sink());
        });
    }
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            match read_line(&mut reader) {
                Ok(line) if line.is_empty() => break,
                Ok(line) => {
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = tx.send(Err(error.to_string()));
                    break;
                }
            }
        }
    });

    let frame_line = format!("{frame}\n");
    if stdin.write_all(frame_line.as_bytes()).is_err() || stdin.flush().is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(BridgeError::uncertain(
            "The private browser stopped before Nod could send the action.",
        ));
    }

    let mut outcome = wait_response(&rx, &id, Instant::now() + timeout);
    if matches!(outcome, Ok(None)) {
        let _ = writeln!(stdin, "{}", json!({ "type": "cancel", "id": id }));
        let _ = stdin.flush();
        outcome = wait_response(&rx, &id, Instant::now() + CANCEL_GRACE);
    }
    let _ = child.kill();
    let _ = child.wait();

    match outcome {
        Ok(Some(result)) => Ok(result),
        Ok(None) => Err(BridgeError::uncertain(unfinished_message(method, timeout))),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn namespace_is_stable_and_digest_shaped() {
        let first = namespace(Path::new("/var/lib/nod"));
        let second = namespace(PathBuf::from("/var/lib/nod").as_path());
        assert_eq!(first, second);
        assert!(first.starts_with("sk-"));
        assert_eq!(first.len(), 27);
        assert!(first[3..].bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(first, namespace(Path::new("/var/lib/another")));
    }

    #[test]
    fn an_error_code_carries_its_specific_message() {
        let covered = BridgeError::response("browser_click_intercepted".to_string(), None);
        assert!(
            covered
                .message
                .contains("another element covers the target")
        );
        assert_eq!(covered.known_message(), Some(covered.message.as_str()));

        let uncertain = BridgeError::uncertain("The private browser stopped before it answered.");
        assert_eq!(uncertain.known_message(), None);
        assert_eq!(
            uncertain.message,
            "The private browser stopped before it answered."
        );
    }

    #[test]
    fn request_ids_are_unique_uuids() {
        let first = request_id().unwrap();
        let second = request_id().unwrap();
        assert_ne!(first, second);
        assert_eq!(first.len(), 36);
        assert_eq!(first.as_bytes()[8], b'-');
        assert_eq!(first.as_bytes()[13], b'-');
        assert_eq!(first.as_bytes()[14], b'4');
        assert_eq!(first.as_bytes()[18], b'-');
        assert!(matches!(first.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }

    #[test]
    fn frames_carry_the_namespace_thread_and_input_when_bridged() {
        let (id, frame) = request_frame(
            Path::new("/var/lib/nod"),
            "bot-1",
            "thread-1",
            "act",
            Some(&json!({ "action": "open", "url": "https://example.com" })),
        )
        .unwrap();
        assert_eq!(frame["type"], json!("request"));
        assert_eq!(frame["request"]["id"], json!(id));
        assert_eq!(frame["request"]["method"], json!("act"));
        assert_eq!(frame["request"]["threadId"], json!("thread-1"));
        assert_eq!(frame["request"]["botId"], json!("bot-1"));
        assert_eq!(frame["request"]["input"]["action"], json!("open"));
        assert_eq!(
            frame["request"]["namespace"],
            json!(namespace(Path::new("/var/lib/nod")))
        );
        let (_, reading) = request_frame(
            Path::new("/var/lib/nod"),
            "main",
            "thread-1",
            "currentPage",
            None,
        )
        .expect("reading");
        assert!(reading["request"].get("input").is_none());
    }

    #[test]
    fn screenshot_frames_carry_the_requested_format() {
        let (_, frame) = request_frame(
            Path::new("/var/lib/nod"),
            "main",
            "thread-1",
            "screenshot",
            Some(&json!({ "format": "jpeg" })),
        )
        .unwrap();
        assert_eq!(frame["request"]["method"], json!("screenshot"));
        assert_eq!(frame["request"]["input"]["format"], json!("jpeg"));
    }

    #[test]
    fn frames_refuse_foreign_methods_and_threads() {
        assert!(
            request_frame(Path::new("/data"), "main", "thread", "deleteProfile", None).is_err()
        );
        assert!(
            request_frame(Path::new("/data"), "main", "../thread", "currentPage", None).is_err()
        );
        assert!(request_frame(Path::new("/data"), "main", "", "currentPage", None).is_err());
        assert!(request_frame(Path::new("/data"), "main", "thread", "act", None).is_err());
        let long = "a".repeat(101);
        assert!(request_frame(Path::new("/data"), "main", &long, "currentPage", None).is_err());
        assert!(
            request_frame(Path::new("/data"), "../bot", "thread", "currentPage", None).is_err()
        );
        assert!(request_frame(Path::new("/data"), "", "thread", "currentPage", None).is_err());
        assert!(request_frame(Path::new("/data"), &long, "thread", "currentPage", None).is_err());
    }

    #[test]
    fn handoff_control_and_typed_login_reach_the_worker_in_its_shape() {
        let input = json!({ "type": "click", "x": 10, "y": 20 });
        let (_, frame) = request_frame(
            Path::new("/data"),
            "main",
            "thread",
            "control",
            Some(&input),
        )
        .expect("control");
        assert_eq!(frame["request"]["method"], json!("control"));
        assert_eq!(frame["request"]["input"], input);
        assert!(request_frame(Path::new("/data"), "main", "thread", "control", None).is_err());
        let (_, frame) = request_frame(
            Path::new("/data"),
            "main",
            "thread",
            "typedLogin",
            Some(&json!({ "since": 1700000000000u64 })),
        )
        .expect("typedLogin");
        assert_eq!(frame["request"]["since"], json!(1700000000000u64));
        assert!(frame["request"].get("input").is_none());
        assert!(request_frame(Path::new("/data"), "main", "thread", "typedLogin", None).is_err());
    }

    #[test]
    fn retiring_a_bot_sends_its_id_without_a_thread() {
        let (_, frame) =
            request_frame(Path::new("/data"), "bot-1", "", "retire", None).expect("retire");
        assert_eq!(frame["request"]["method"], json!("retire"));
        assert_eq!(frame["request"]["botId"], json!("bot-1"));
        assert!(frame["request"].get("threadId").is_none());
        assert!(request_frame(Path::new("/data"), "", "", "retire", None).is_err());
    }

    #[test]
    fn responses_are_matched_by_id_and_skip_stream_chunks() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(br#"{"id":"req-1","chunk":"c3ludGhldGlj"}"#.to_vec()))
            .unwrap();
        tx.send(Ok(
            br#"{"id":"req-1","ok":true,"result":{"text":"hello"}}"#.to_vec()
        ))
        .unwrap();
        let result = wait_response(&rx, "req-1", Instant::now() + Duration::from_secs(1))
            .unwrap()
            .expect("result");
        assert_eq!(result["text"], json!("hello"));
    }

    #[test]
    fn browser_errors_keep_the_code_and_detail() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(br#"{"id":"req-2","ok":false,"error":"browser_not_open","detail":"Open a page first."}"#.to_vec()))
            .unwrap();
        let error =
            wait_response(&rx, "req-2", Instant::now() + Duration::from_secs(1)).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("browser_not_open"));
        assert_eq!(error.detail.as_deref(), Some("Open a page first."));
        assert!(!error.uncertain);
    }

    #[test]
    fn a_silent_browser_times_out_with_the_method_and_seconds() {
        let (_tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
        let started = Instant::now();
        let outcome = wait_response(&rx, "req-9", Instant::now() + Duration::from_millis(50));
        assert!(matches!(outcome, Ok(None)));
        assert!(started.elapsed() < Duration::from_secs(5));
        let message = unfinished_message("currentPage", Duration::from_secs(60));
        assert!(message.contains("currentPage within 60 seconds"));
        assert!(message.contains("does not run the action again"));
    }

    #[test]
    fn foreign_answers_are_treated_as_uncertain() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(br#"{"id":"req-3","ok":true,"result":null}"#.to_vec()))
            .unwrap();
        let error =
            wait_response(&rx, "req-4", Instant::now() + Duration::from_secs(1)).unwrap_err();
        assert!(error.uncertain);
    }
}
