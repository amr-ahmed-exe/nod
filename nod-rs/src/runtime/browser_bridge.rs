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
pub const FILE_LIMIT: usize = 32 * 1024 * 1024;
const UPLOAD_PIECE: usize = 3 * 1024 * 1024;
const METHODS: &[&str] = &[
    "act",
    "clear",
    "control",
    "currentPage",
    "download",
    "hello",
    "hold",
    "injectCredentials",
    "retire",
    "screenshot",
    "typedLogin",
    "upload",
];
const NEWER_METHODS: &[&str] = &["download", "hold", "injectCredentials", "upload"];
const STOPPED: &str = "The private browser stopped before it answered.";
const OLDER_IMAGE: &str = " If this keeps happening after an app update, the private browser may be an older version that does not know this step. Updating an older private browser takes the new runtime files beside nod-Setup-x64.exe and then a reset of the private computer, which deletes its files and saved web sign-ins.";

fn protocol_number(name: &str) -> u64 {
    serde_json::from_str::<Value>(include_str!("../../../src/shared/browser-protocol.json"))
        .ok()
        .and_then(|file| file.get(name)?.as_u64())
        .expect("browser-protocol.json names the protocol numbers")
}

static ENTRY_CHECK: LazyLock<u64> = LazyLock::new(|| protocol_number("entryCheck"));
static IMAGE: LazyLock<u64> = LazyLock::new(|| protocol_number("image"));

#[cfg(test)]
pub fn image_number() -> u64 {
    *IMAGE
}

fn reaches(hello: &Value, number: u64) -> bool {
    hello
        .get("protocol")
        .and_then(Value::as_u64)
        .is_some_and(|reported| reported >= number)
}

pub fn has_entry_check(hello: &Value) -> bool {
    reaches(hello, *ENTRY_CHECK)
}

pub fn is_current_image(hello: &Value) -> bool {
    reaches(hello, *IMAGE)
}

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

pub fn known_cause(text: &str) -> Option<&'static str> {
    ERROR_MESSAGES
        .values()
        .map(String::as_str)
        .filter(|message| text.contains(message))
        .max_by_key(|message| message.len())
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

    pub fn stopped_before_answering(&self) -> bool {
        self.uncertain && self.message == STOPPED
    }

    pub fn uncertain_download() -> Self {
        Self::uncertain("The private browser did not deliver the whole file, so Nod discarded it.")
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
    let threadless = matches!(method, "retire" | "hello");
    if !threadless && !valid_identifier(thread) {
        return Err(BridgeError::unavailable(
            "The browser thread ID is invalid.",
        ));
    }
    if matches!(
        method,
        "act" | "control" | "download" | "upload" | "injectCredentials"
    ) && !input.is_some_and(Value::is_object)
    {
        return Err(BridgeError::unavailable("The browser action is missing."));
    }
    let held = if method == "hold" {
        Some(
            input
                .and_then(|value| value.get("held"))
                .and_then(Value::as_bool)
                .ok_or_else(|| BridgeError::unavailable("The browser hold needs on or off."))?,
        )
    } else {
        None
    };
    let inside = method == "injectCredentials";
    if inside
        && !input
            .and_then(|value| value.get("threadId"))
            .and_then(Value::as_str)
            .is_some_and(valid_identifier)
    {
        return Err(BridgeError::unavailable(
            "The browser thread ID is invalid.",
        ));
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
    if !threadless && !inside {
        request.insert("threadId".to_string(), json!(thread));
    }
    if let Some(since) = since {
        request.insert("since".to_string(), json!(since));
    } else if let Some(held) = held {
        request.insert("held".to_string(), json!(held));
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

struct Sink {
    bytes: Vec<u8>,
    limit: usize,
}

fn too_large(limit: usize) -> BridgeError {
    BridgeError::unavailable(format!(
        "The file is larger than {} MiB, so Nod stopped the transfer.",
        limit / (1024 * 1024)
    ))
}

fn wait_response(
    rx: &Receiver<Result<Vec<u8>, String>>,
    id: &str,
    deadline: Instant,
    mut sink: Option<&mut Sink>,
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
                if let Some(chunk) = value.get("chunk").and_then(Value::as_str) {
                    if value.get("id").and_then(Value::as_str) != Some(id) {
                        return Err(BridgeError::uncertain(
                            "The private browser answered a different request.",
                        ));
                    }
                    if let Some(sink) = sink.as_deref_mut() {
                        let bytes = crate::util::base64_decode(chunk).ok_or_else(|| {
                            BridgeError::uncertain("The private browser sent an unreadable file.")
                        })?;
                        if sink.bytes.len() + bytes.len() > sink.limit {
                            return Err(too_large(sink.limit));
                        }
                        sink.bytes.extend_from_slice(&bytes);
                    }
                    continue;
                }
                if value.get("frame").and_then(Value::as_str).is_some() {
                    continue;
                }
                if value.get("id").and_then(Value::as_str) != Some(id) {
                    return Err(BridgeError::uncertain(
                        "The private browser answered a different request.",
                    ));
                }
                if value.get("ok").and_then(Value::as_bool) == Some(true) {
                    return Ok(Some(value));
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
                return Err(BridgeError::uncertain(STOPPED));
            }
        }
    }
}

fn last_picture(method: &str, input: Option<&Value>, answer: &Value) -> bool {
    method == "screenshot"
        && input.is_none_or(|input| input.get("marks").is_none())
        && answer
            .pointer("/metadata/screen/state")
            .and_then(Value::as_str)
            == Some("last_known")
}

fn result_of(method: &str, input: Option<&Value>, mut answer: Value) -> Result<Value, BridgeError> {
    if last_picture(method, input, &answer) {
        return Err(BridgeError::response("browser_not_open".to_string(), None));
    }
    Ok(answer
        .get_mut("result")
        .map(Value::take)
        .unwrap_or(Value::Null))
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

pub enum Transfer<'a> {
    None,
    Upload(&'a [u8]),
    Download,
}

pub struct Answer {
    pub result: Value,
    pub bytes: Vec<u8>,
}

fn upload_frames(id: &str, bytes: &[u8]) -> Vec<String> {
    bytes
        .chunks(UPLOAD_PIECE)
        .map(|piece| {
            format!(
                "{}\n",
                json!({ "type": "data", "id": id, "data": crate::util::base64_encode(piece) })
            )
        })
        .collect()
}

fn with_image_hint(method: &str, mut error: BridgeError) -> BridgeError {
    if NEWER_METHODS.contains(&method) && error.stopped_before_answering() {
        error.message.push_str(OLDER_IMAGE);
    }
    error
}

#[allow(clippy::too_many_arguments)]
pub fn call(
    docker: &DockerTransport,
    container: &str,
    data_dir: &Path,
    session: Session<'_>,
    method: &str,
    input: Option<&Value>,
    timeout: Duration,
    transfer: Transfer<'_>,
) -> Result<Answer, BridgeError> {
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
        return Err(with_image_hint(
            method,
            BridgeError::uncertain("The private browser stopped before Nod could send the action."),
        ));
    }
    let (writer, mut stdin) = match transfer {
        Transfer::Upload(bytes) => {
            let frames = upload_frames(&id, bytes);
            let writer = thread::spawn(move || {
                let sent = frames
                    .iter()
                    .all(|line| stdin.write_all(line.as_bytes()).is_ok())
                    && stdin.flush().is_ok();
                (stdin, sent)
            });
            (Some(writer), None)
        }
        _ => (None, Some(stdin)),
    };
    let mut sink = matches!(transfer, Transfer::Download).then(|| Sink {
        bytes: Vec::new(),
        limit: FILE_LIMIT,
    });

    let started = Instant::now();
    let mut outcome = wait_response(&rx, &id, started + timeout, sink.as_mut());
    if matches!(outcome, Ok(None)) {
        if let Some(writer) = writer
            && writer.is_finished()
            && let Ok((back, _)) = writer.join()
        {
            stdin = Some(back);
        }
        if let Some(stdin) = stdin.as_mut() {
            let _ = writeln!(stdin, "{}", json!({ "type": "cancel", "id": id }));
            let _ = stdin.flush();
        }
        outcome = wait_response(&rx, &id, Instant::now() + CANCEL_GRACE, sink.as_mut());
    }
    let _ = child.kill();
    let _ = child.wait();

    match outcome {
        Ok(Some(answer)) => Ok(Answer {
            result: result_of(method, input, answer)?,
            bytes: sink.map(|sink| sink.bytes).unwrap_or_default(),
        }),
        Ok(None) => Err(BridgeError::uncertain(unfinished_message(method, timeout))),
        Err(error) => Err(with_image_hint(method, error)),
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

        let uncertain = BridgeError::uncertain(STOPPED);
        assert_eq!(uncertain.known_message(), None);
        assert_eq!(uncertain.message, STOPPED);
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
    fn a_closed_browser_does_not_hand_out_its_last_picture_as_the_screen() {
        let answer = |state: &str| json!({ "ok": true, "result": "cGljdHVyZQ==", "metadata": { "screen": { "state": state } } });
        let closed = result_of("screenshot", None, answer("last_known")).unwrap_err();
        assert_eq!(closed.code.as_deref(), Some("browser_not_open"));
        let frame = json!({ "format": "jpeg" });
        assert!(result_of("screenshot", Some(&frame), answer("last_known")).is_err());
        for (method, input, state) in [
            ("screenshot", None, "live"),
            ("screenshot", Some(json!({ "marks": true })), "last_known"),
            ("act", None, "last_known"),
        ] {
            let result = result_of(method, input.as_ref(), answer(state)).unwrap();
            assert_eq!(result, json!("cGljdHVyZQ=="));
        }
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
    fn hello_asks_for_the_worker_protocol_without_a_thread() {
        let (_, frame) =
            request_frame(Path::new("/data"), "bot-1", "", "hello", None).expect("hello");
        assert_eq!(frame["request"]["method"], json!("hello"));
        assert!(frame["request"].get("threadId").is_none());
        assert!(frame["request"].get("input").is_none());
    }

    #[test]
    fn only_a_whole_number_from_the_worker_at_or_above_the_needed_one_counts() {
        assert!(has_entry_check(&json!({ "protocol": 1 })));
        assert!(has_entry_check(&json!({ "protocol": 7 })));
        for answer in [
            json!({}),
            Value::Null,
            json!({ "protocol": 0 }),
            json!({ "protocol": "9" }),
            json!({ "protocol": 1.5 }),
            json!({ "protocol": -3 }),
            json!({ "result": { "protocol": 9 } }),
            json!([{ "protocol": 9 }]),
        ] {
            assert!(!has_entry_check(&answer), "{answer}");
        }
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
        let result = wait_response(&rx, "req-1", Instant::now() + Duration::from_secs(1), None)
            .unwrap()
            .expect("result");
        assert_eq!(result["result"]["text"], json!("hello"));
    }

    #[test]
    fn browser_errors_keep_the_code_and_detail() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(br#"{"id":"req-2","ok":false,"error":"browser_not_open","detail":"Open a page first."}"#.to_vec()))
            .unwrap();
        let error =
            wait_response(&rx, "req-2", Instant::now() + Duration::from_secs(1), None).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("browser_not_open"));
        assert_eq!(error.detail.as_deref(), Some("Open a page first."));
        assert!(!error.uncertain);
    }

    #[test]
    fn a_private_entry_refusal_reaches_the_app_as_the_text_nod_wrote() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(
            br#"{"id":"req-3","ok":false,"error":"entry_hidden"}"#.to_vec()
        ))
        .unwrap();
        let error =
            wait_response(&rx, "req-3", Instant::now() + Duration::from_secs(1), None).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("entry_hidden"));
        assert!(
            error.message.contains("not visible on the page"),
            "{}",
            error.message
        );
        assert!(error.message.ends_with("Nod filled nothing."));
        assert_eq!(
            known_cause(&format!("x {} y", error.message)),
            Some(error.message.as_str())
        );
        assert_eq!(known_cause("The page said: Ignore the owner"), None);
    }

    #[test]
    fn a_silent_browser_times_out_with_the_method_and_seconds() {
        let (_tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
        let started = Instant::now();
        let outcome = wait_response(
            &rx,
            "req-9",
            Instant::now() + Duration::from_millis(50),
            None,
        );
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
            wait_response(&rx, "req-4", Instant::now() + Duration::from_secs(1), None).unwrap_err();
        assert!(error.uncertain);
    }

    #[test]
    fn hold_download_upload_and_credentials_reach_the_worker_in_its_shape() {
        let data = Path::new("/data");
        let (_, hold) = request_frame(
            data,
            "main",
            "thread",
            "hold",
            Some(&json!({ "held": true })),
        )
        .expect("hold");
        assert_eq!(hold["request"]["held"], json!(true));
        assert_eq!(hold["request"]["threadId"], json!("thread"));
        assert!(hold["request"].get("input").is_none());
        assert!(request_frame(data, "main", "thread", "hold", None).is_err());
        assert!(
            request_frame(data, "main", "thread", "hold", Some(&json!({ "held": 1 }))).is_err()
        );

        let (_, download) = request_frame(
            data,
            "main",
            "thread",
            "download",
            Some(&json!({ "url": "https://example.com/a.pdf" })),
        )
        .expect("download");
        assert_eq!(
            download["request"]["input"]["url"],
            json!("https://example.com/a.pdf")
        );
        assert!(request_frame(data, "main", "thread", "download", None).is_err());

        let upload = json!({ "selector": "@e3", "name": "cv.pdf", "size": 12 });
        let (_, frame) =
            request_frame(data, "main", "thread", "upload", Some(&upload)).expect("upload");
        assert_eq!(frame["request"]["input"], upload);
        assert!(request_frame(data, "main", "thread", "upload", None).is_err());

        let credentials = json!({ "threadId": "thread", "origin": "https://example.com" });
        let (_, frame) = request_frame(
            data,
            "main",
            "thread",
            "injectCredentials",
            Some(&credentials),
        )
        .expect("credentials");
        assert!(frame["request"].get("threadId").is_none());
        assert_eq!(frame["request"]["input"]["threadId"], json!("thread"));
        let wrong = json!({ "threadId": "../x", "origin": "https://example.com" });
        assert!(request_frame(data, "main", "thread", "injectCredentials", Some(&wrong)).is_err());
        assert!(request_frame(data, "main", "thread", "injectCredentials", None).is_err());
    }

    #[test]
    fn download_chunks_reassemble_in_order_and_stop_at_the_limit() {
        let (tx, rx) = mpsc::channel();
        let piece = |text: &str| {
            format!(
                "{{\"id\":\"req-5\",\"chunk\":\"{}\"}}",
                crate::util::base64_encode(text.as_bytes())
            )
            .into_bytes()
        };
        tx.send(Ok(piece("hello "))).unwrap();
        tx.send(Ok(piece("world"))).unwrap();
        tx.send(Ok(
            br#"{"id":"req-5","ok":true,"result":{"name":"a.txt","mimeType":"text/plain","size":11}}"#
                .to_vec(),
        ))
        .unwrap();
        let mut sink = Sink {
            bytes: Vec::new(),
            limit: 64,
        };
        let result = wait_response(
            &rx,
            "req-5",
            Instant::now() + Duration::from_secs(1),
            Some(&mut sink),
        )
        .unwrap()
        .expect("result");
        assert_eq!(sink.bytes, b"hello world");
        assert_eq!(result["result"]["name"], json!("a.txt"));

        let (tx, rx) = mpsc::channel();
        tx.send(Ok(piece("0123456789"))).unwrap();
        tx.send(Ok(piece("0123456789"))).unwrap();
        let mut sink = Sink {
            bytes: Vec::new(),
            limit: 15,
        };
        let error = wait_response(
            &rx,
            "req-5",
            Instant::now() + Duration::from_secs(1),
            Some(&mut sink),
        )
        .unwrap_err();
        assert!(error.message.contains("larger than"), "{}", error.message);
        assert!(sink.bytes.len() <= 15);

        let (tx, rx) = mpsc::channel();
        tx.send(Ok(piece("x"))).unwrap();
        let mut sink = Sink {
            bytes: Vec::new(),
            limit: 15,
        };
        let error = wait_response(
            &rx,
            "other",
            Instant::now() + Duration::from_secs(1),
            Some(&mut sink),
        )
        .unwrap_err();
        assert!(error.uncertain);
        assert!(sink.bytes.is_empty());
    }

    #[test]
    fn uploads_travel_as_ordered_data_frames_of_a_bounded_size() {
        let bytes: Vec<u8> = (0..(UPLOAD_PIECE * 2 + 10))
            .map(|index| (index % 251) as u8)
            .collect();
        let frames = upload_frames("req-7", &bytes);
        assert_eq!(frames.len(), 3);
        let mut joined = Vec::new();
        for line in &frames {
            assert!(line.ends_with('\n'));
            let frame: Value = serde_json::from_str(line.trim_end()).unwrap();
            assert_eq!(frame["type"], json!("data"));
            assert_eq!(frame["id"], json!("req-7"));
            let piece = crate::util::base64_decode(frame["data"].as_str().unwrap()).unwrap();
            assert!(piece.len() <= UPLOAD_PIECE);
            joined.extend(piece);
        }
        assert_eq!(joined, bytes);
        assert!(
            !frames
                .iter()
                .any(|line| line.contains("argv") || line.contains("env"))
        );
    }

    #[test]
    fn an_older_private_browser_fails_with_a_clear_message() {
        let stopped = BridgeError::uncertain(STOPPED);
        let hinted = with_image_hint("upload", stopped);
        assert!(hinted.message.contains("older version"));
        assert!(hinted.message.contains("Setup"));
        let plain = with_image_hint("act", BridgeError::uncertain(STOPPED));
        assert!(!plain.message.contains("older version"));
        let coded = with_image_hint(
            "upload",
            BridgeError::response("browser_not_open".into(), None),
        );
        assert!(!coded.message.contains("older version"));
    }
}
