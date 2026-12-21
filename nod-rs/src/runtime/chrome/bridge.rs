use super::frame::read_line_capped;
use super::{
    EXTENSION_ID, EXTENSION_ORIGIN, MAX_MESSAGE_BYTES, disconnected_flag_path, endpoint_path,
};
use crate::runtime::storage::{atomic_write, try_random_hex};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufReader, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(40);
const AUTH_TIMEOUT: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(5)
};
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const AUTH_LINE_LIMIT: usize = 4096;
const MAX_PENDING: usize = 64;
const MAX_HANDSHAKES: usize = 8;

const NOT_RUN_CODES: &[&str] = &[
    "OWNER_ACTIVE",
    "STALE_REF",
    "POLICY_DENIED",
    "STOPPED",
    "CANCELLED",
    "EXTENSION_NOT_CONNECTED",
    "SITE_ACCESS_REQUIRED",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeError {
    pub code: String,
    pub message: String,
    pub uncertain: bool,
}

impl ChromeError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            uncertain: false,
        }
    }

    fn uncertain(code: &str, message: impl Into<String>) -> Self {
        Self {
            uncertain: true,
            ..Self::new(code, message)
        }
    }

    pub fn not_run(&self) -> bool {
        !self.uncertain && NOT_RUN_CODES.contains(&self.code.as_str())
    }

    fn from_extension(text: &str) -> Self {
        match text.split_once(": ") {
            Some((code, message))
                if !code.is_empty()
                    && code
                        .bytes()
                        .all(|byte| byte.is_ascii_uppercase() || byte == b'_') =>
            {
                Self::new(code, message)
            }
            _ => Self::new("EXTENSION_ERROR", text),
        }
    }
}

impl std::fmt::Display for ChromeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    Changed,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Call {
    op: String,
    args: Value,
    step: Option<String>,
    timeout: Duration,
}

impl Call {
    pub fn new(op: &str, args: Value) -> Self {
        Self {
            op: op.to_string(),
            args,
            step: None,
            timeout: REQUEST_TIMEOUT,
        }
    }

    pub fn step(mut self, step: &str) -> Self {
        self.step = Some(step.to_string());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    #[cfg(test)]
    pub fn parts(&self) -> (&str, &Value, Option<&str>) {
        (&self.op, &self.args, self.step.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTab {
    pub tab_id: i64,
    pub url: String,
    pub host: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub connected: bool,
    pub extension_seen: bool,
    pub disconnected_by_owner: bool,
    pub extension_version: Option<String>,
    pub profile_name: Option<String>,
    pub active_tab: Option<ActiveTab>,
}

struct ExtensionInfo {
    version: String,
    profile_name: String,
}

struct Connection {
    id: u64,
    writer: Arc<Mutex<TcpStream>>,
    control: TcpStream,
}

struct Pending {
    step: Option<String>,
    reply: mpsc::Sender<Result<Value, ChromeError>>,
}

#[derive(Default)]
struct State {
    connection: Option<Connection>,
    extension_seen: bool,
    info: Option<ExtensionInfo>,
    active_tab: Option<ActiveTab>,
    disconnected_by_owner: bool,
    pending: HashMap<String, Pending>,
}

type EventSink = Box<dyn Fn(BridgeEvent) + Send + Sync>;

struct Inner {
    dir: PathBuf,
    token: String,
    address: SocketAddr,
    closed: AtomicBool,
    next_connection: AtomicU64,
    handshakes: AtomicUsize,
    state: Mutex<State>,
    sink: EventSink,
}

#[derive(Clone)]
pub struct ChromeBridge {
    inner: Arc<Inner>,
}

impl ChromeBridge {
    pub fn start(
        dir: &Path,
        sink: impl Fn(BridgeEvent) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        protect_directory(dir)?;
        let token =
            try_random_hex(32).map_err(|error| format!("No secure random token: {error}"))?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| format!("Could not open the Chrome connection: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("Could not read the Chrome connection address: {error}"))?;
        let endpoint = json!({"port": address.port(), "token": token});
        let endpoint_file = endpoint_path(dir);
        atomic_write(&endpoint_file, endpoint.to_string().as_bytes())
            .map_err(|error| format!("Could not write the Chrome connection file: {error}"))?;
        restrict_file(&endpoint_file)?;
        let inner = Arc::new(Inner {
            dir: dir.to_path_buf(),
            token,
            address,
            closed: AtomicBool::new(false),
            next_connection: AtomicU64::new(1),
            handshakes: AtomicUsize::new(0),
            state: Mutex::new(State {
                disconnected_by_owner: disconnected_flag_path(dir).exists(),
                ..State::default()
            }),
            sink: Box::new(sink),
        });
        let accept = Arc::clone(&inner);
        thread::spawn(move || accept_loop(&accept, &listener));
        Ok(Self { inner })
    }

    pub fn status(&self) -> BridgeStatus {
        let state = self.inner.lock();
        BridgeStatus {
            connected: state.connection.is_some() && state.info.is_some(),
            extension_seen: state.extension_seen,
            disconnected_by_owner: state.disconnected_by_owner,
            extension_version: state.info.as_ref().map(|info| info.version.clone()),
            profile_name: state.info.as_ref().map(|info| info.profile_name.clone()),
            active_tab: state.active_tab.clone(),
        }
    }

    pub fn request(&self, call: Call) -> Result<Value, ChromeError> {
        let mut request = match call.args {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        request.insert("op".to_string(), json!(call.op));
        if let Some(step) = &call.step {
            request.insert("step".to_string(), json!(step));
        }
        let deadline = crate::util::now().timestamp_millis() + call.timeout.as_millis() as i64;
        request.insert("deadline".to_string(), json!(deadline));
        let id = crate::util::uuid();
        let line = json!({"id": id, "request": request}).to_string();
        if line.len() > MAX_MESSAGE_BYTES {
            return Err(ChromeError::new(
                "REQUEST_TOO_LARGE",
                "The step is larger than Chrome accepts.",
            ));
        }
        let (reply, answer) = mpsc::channel();
        let writer = {
            let mut state = self.inner.lock();
            if state.disconnected_by_owner {
                return Err(ChromeError::new(
                    "EXTENSION_NOT_CONNECTED",
                    "Chrome was disconnected from Nod. Connect it again in Settings.",
                ));
            }
            let Some(connection) = state.connection.as_ref().filter(|_| state.info.is_some())
            else {
                return Err(ChromeError::new(
                    "EXTENSION_NOT_CONNECTED",
                    "Chrome is not connected to Nod. Open Chrome with the Nod extension turned on.",
                ));
            };
            let writer = Arc::clone(&connection.writer);
            if state.pending.len() >= MAX_PENDING {
                return Err(ChromeError::new(
                    "BUSY",
                    "Chrome has too many steps waiting.",
                ));
            }
            state.pending.insert(
                id.clone(),
                Pending {
                    step: call.step.clone(),
                    reply,
                },
            );
            writer
        };
        if let Err(error) = write_line(&writer, &line) {
            self.inner.lock().pending.remove(&id);
            self.inner.close_connection_for_writer(&writer);
            return Err(ChromeError::new(
                "EXTENSION_NOT_CONNECTED",
                format!("Could not send the step to Chrome: {error}"),
            ));
        }
        match answer.recv_timeout(call.timeout) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Timeout) => {
                self.inner.lock().pending.remove(&id);
                Err(ChromeError::uncertain(
                    "TIMEOUT",
                    format!(
                        "Chrome did not answer within {} seconds. The step may or may not have run.",
                        call.timeout.as_secs()
                    ),
                ))
            }
            Err(RecvTimeoutError::Disconnected) => Err(ChromeError::uncertain(
                "IN_FLIGHT_DISCONNECTED",
                "Chrome disconnected while the step was running. It may or may not have run.",
            )),
        }
    }

    pub fn cancel(&self, step: &str) {
        self.inner.fail_pending(
            |pending| pending.step.as_deref() == Some(step),
            || {
                ChromeError::uncertain(
                    "IN_FLIGHT_CANCELLED",
                    "The step was cancelled while Chrome was running it. It may or may not have run.",
                )
            },
        );
        self.inner.notify(json!({"op": "cancel", "step": step}));
    }

    pub fn stop(&self) {
        self.inner.fail_pending(
            |_| true,
            || {
                ChromeError::uncertain(
                    "IN_FLIGHT_STOPPED",
                    "Chrome work was stopped while a step was running. It may or may not have run.",
                )
            },
        );
        self.inner.notify(json!({"op": "stop"}));
        self.inner.clear_active_tab();
    }

    pub fn connect(&self) {
        let _ = fs::remove_file(disconnected_flag_path(&self.inner.dir));
        self.inner.lock().disconnected_by_owner = false;
        self.inner.emit(BridgeEvent::Changed);
    }

    pub fn disconnect(&self) -> Result<(), String> {
        atomic_write(&disconnected_flag_path(&self.inner.dir), b"1")
            .map_err(|error| format!("Could not remember that Chrome is disconnected: {error}"))?;
        self.inner.lock().disconnected_by_owner = true;
        self.inner.say_goodbye();
        self.inner
            .drop_all("The Chrome connection was closed by the owner.");
        Ok(())
    }

    pub fn shutdown(&self) {
        if self.inner.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = fs::remove_file(endpoint_path(&self.inner.dir));
        self.inner.drop_all("Nod stopped its Chrome connection.");
        let _ = TcpStream::connect_timeout(&self.inner.address, Duration::from_secs(1));
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn emit(&self, event: BridgeEvent) {
        (self.sink)(event);
    }

    fn fail_pending(&self, matches: impl Fn(&Pending) -> bool, error: impl Fn() -> ChromeError) {
        let drained: Vec<Pending> = {
            let mut state = self.lock();
            let ids: Vec<String> = state
                .pending
                .iter()
                .filter(|(_, pending)| matches(pending))
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter()
                .filter_map(|id| state.pending.remove(&id))
                .collect()
        };
        for pending in drained {
            let _ = pending.reply.send(Err(error()));
        }
    }

    fn clear_active_tab(&self) {
        let changed = self.lock().active_tab.take().is_some();
        if changed {
            self.emit(BridgeEvent::Changed);
        }
    }

    fn notify(&self, request: Value) {
        let writer = self
            .lock()
            .connection
            .as_ref()
            .map(|connection| Arc::clone(&connection.writer));
        if let Some(writer) = writer {
            let line = json!({"id": crate::util::uuid(), "request": request}).to_string();
            let _ = write_line(&writer, &line);
        }
    }

    fn say_goodbye(&self) {
        let writer = self
            .lock()
            .connection
            .as_ref()
            .map(|connection| Arc::clone(&connection.writer));
        if let Some(writer) = writer {
            let _ = write_line(&writer, &json!({"type": "disconnected"}).to_string());
        }
    }

    fn drop_all(&self, reason: &str) {
        let connection = {
            let mut state = self.lock();
            state.info = None;
            state.active_tab = None;
            state.connection.take()
        };
        if let Some(connection) = connection {
            let _ = connection.control.shutdown(Shutdown::Both);
        }
        let message = format!("{reason} The step may or may not have run.");
        self.fail_pending(
            |_| true,
            || ChromeError::uncertain("IN_FLIGHT_DISCONNECTED", message.clone()),
        );
        self.emit(BridgeEvent::Changed);
    }

    fn close_connection_for_writer(&self, writer: &Arc<Mutex<TcpStream>>) {
        let id = self
            .lock()
            .connection
            .as_ref()
            .filter(|connection| Arc::ptr_eq(&connection.writer, writer))
            .map(|connection| connection.id);
        if let Some(id) = id {
            self.connection_ended(id);
        }
    }

    fn connection_ended(&self, id: u64) {
        let connection = {
            let mut state = self.lock();
            if state
                .connection
                .as_ref()
                .is_none_or(|connection| connection.id != id)
            {
                return;
            }
            state.info = None;
            state.active_tab = None;
            state.connection.take()
        };
        if let Some(connection) = connection {
            let _ = connection.control.shutdown(Shutdown::Both);
        }
        self.fail_pending(
            |_| true,
            || {
                ChromeError::uncertain(
                    "IN_FLIGHT_DISCONNECTED",
                    "Chrome disconnected while the step was running. It may or may not have run.",
                )
            },
        );
        self.emit(BridgeEvent::Changed);
    }

    fn authentic(&self, line: &[u8]) -> bool {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return false;
        };
        value.get("type").and_then(Value::as_str) == Some("auth")
            && value.get("origin").and_then(Value::as_str) == Some(EXTENSION_ORIGIN)
            && value
                .get("token")
                .and_then(Value::as_str)
                .is_some_and(|token| same_secret(token, &self.token))
    }

    fn handle(&self, id: u64, message: &Value) -> Result<(), String> {
        match message.get("type").and_then(Value::as_str) {
            Some("hello") => {
                if message.get("extensionId").and_then(Value::as_str) != Some(EXTENSION_ID) {
                    return Err("The extension id does not match.".to_string());
                }
                let info = ExtensionInfo {
                    version: bounded_text(message.get("version"), 32, |c| {
                        c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')
                    }),
                    profile_name: bounded_text(message.get("profileName"), 64, |c| !c.is_control()),
                };
                {
                    let mut state = self.lock();
                    if state
                        .connection
                        .as_ref()
                        .is_none_or(|connection| connection.id != id)
                    {
                        return Err("This connection was replaced.".to_string());
                    }
                    state.info = Some(info);
                }
                self.emit(BridgeEvent::Changed);
            }
            Some("event") => {
                if message.get("event").and_then(Value::as_str) == Some("stopped") {
                    self.fail_pending(
                        |_| true,
                        || {
                            ChromeError::uncertain(
                                "IN_FLIGHT_STOPPED",
                                "The owner pressed Stop in Chrome while a step was running. It may or may not have run.",
                            )
                        },
                    );
                    self.clear_active_tab();
                    self.emit(BridgeEvent::Stopped);
                }
            }
            Some("response") => self.answer(message),
            _ => {}
        }
        Ok(())
    }

    fn answer(&self, message: &Value) {
        let Some(request_id) = message.get("id").and_then(Value::as_str) else {
            return;
        };
        let pending = self.lock().pending.remove(request_id);
        let Some(pending) = pending else {
            return;
        };
        let outcome = match message.get("error") {
            Some(Value::String(text)) => Err(ChromeError::from_extension(text)),
            Some(_) => Err(ChromeError::new(
                "EXTENSION_ERROR",
                "Chrome reported an error.",
            )),
            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
        };
        if let Ok(result) = &outcome {
            self.remember_active_tab(result);
        }
        let _ = pending.reply.send(outcome);
    }

    fn remember_active_tab(&self, result: &Value) {
        let tab_id = result.get("tabId").and_then(Value::as_i64);
        let changed = {
            let mut state = self.lock();
            if result.get("closed").and_then(Value::as_bool) == Some(true) {
                let matches = state
                    .active_tab
                    .as_ref()
                    .is_some_and(|tab| Some(tab.tab_id) == tab_id);
                if matches {
                    state.active_tab = None;
                }
                matches
            } else if let (Some(tab_id), Some(url)) =
                (tab_id, result.get("url").and_then(Value::as_str))
            {
                let host = url::Url::parse(url)
                    .ok()
                    .and_then(|parsed| parsed.host_str().map(str::to_string))
                    .unwrap_or_default();
                let next = ActiveTab {
                    tab_id,
                    url: url.chars().take(2048).collect(),
                    host,
                    title: bounded_text(result.get("title"), 200, |c| !c.is_control()),
                };
                let changed = state.active_tab.as_ref() != Some(&next);
                state.active_tab = Some(next);
                changed
            } else {
                false
            }
        };
        if changed {
            self.emit(BridgeEvent::Changed);
        }
    }
}

fn accept_loop(inner: &Arc<Inner>, listener: &TcpListener) {
    for stream in listener.incoming() {
        if inner.closed.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            continue;
        };
        if !stream.peer_addr().is_ok_and(|peer| peer.ip().is_loopback()) {
            continue;
        }
        if inner.handshakes.fetch_add(1, Ordering::SeqCst) >= MAX_HANDSHAKES {
            inner.handshakes.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let inner = Arc::clone(inner);
        thread::spawn(move || {
            serve(&inner, stream);
        });
    }
}

fn serve(inner: &Arc<Inner>, stream: TcpStream) {
    let admitted = admit(inner, &stream);
    inner.handshakes.fetch_sub(1, Ordering::SeqCst);
    let Some((id, mut reader)) = admitted else {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    while let Ok(Some(line)) = read_line_capped(&mut reader, MAX_MESSAGE_BYTES) {
        if line.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if inner.handle(id, &message).is_err() {
            break;
        }
    }
    inner.connection_ended(id);
}

fn admit(inner: &Arc<Inner>, stream: &TcpStream) -> Option<(u64, BufReader<TcpStream>)> {
    let _ = stream.set_nodelay(true);
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    reader.get_ref().set_read_timeout(Some(AUTH_TIMEOUT)).ok()?;
    let first = read_line_capped(&mut reader, AUTH_LINE_LIMIT).ok()??;
    if !inner.authentic(&first) || inner.closed.load(Ordering::SeqCst) {
        return None;
    }
    inner.lock().extension_seen = true;
    reader.get_ref().set_read_timeout(None).ok()?;
    let id = inner.next_connection.fetch_add(1, Ordering::SeqCst);
    let writer = Arc::new(Mutex::new(stream.try_clone().ok()?));
    let announce = Arc::clone(&writer);
    {
        let mut state = inner.lock();
        if state.disconnected_by_owner {
            drop(state);
            let _ = write_line(&writer, &json!({"type": "disconnected"}).to_string());
            return None;
        }
        if state.connection.is_some() {
            return None;
        }
        state.connection = Some(Connection {
            id,
            writer,
            control: stream.try_clone().ok()?,
        });
    }
    write_line(&announce, &json!({"type": "ready"}).to_string()).ok()?;
    Some((id, reader))
}

fn write_line(writer: &Arc<Mutex<TcpStream>>, line: &str) -> io::Result<()> {
    let mut stream = writer.lock().unwrap_or_else(|error| error.into_inner());
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

fn same_secret(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    let mut difference = (left.len() ^ right.len()) as u8;
    for (index, byte) in right.iter().enumerate() {
        difference |= left.get(index).copied().unwrap_or(0) ^ byte;
    }
    difference == 0
}

fn bounded_text(value: Option<&Value>, limit: usize, allowed: impl Fn(char) -> bool) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .filter(|character| allowed(*character))
        .take(limit)
        .collect()
}

fn protect_directory(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("Could not restrict {}: {error}", dir.display()))?;
    }
    crate::runtime::windows::protect_profile_directory(&[dir])
}

fn restrict_file(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("Could not restrict {}: {error}", path.display()))?;
    }
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Read};
    use std::time::Instant;

    struct Harness {
        dir: PathBuf,
        bridge: ChromeBridge,
        events: Arc<Mutex<Vec<BridgeEvent>>>,
    }

    impl Harness {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("nod-chrome-bridge-{}", crate::util::uuid()));
            let events: Arc<Mutex<Vec<BridgeEvent>>> = Arc::default();
            let sink = Arc::clone(&events);
            let bridge =
                ChromeBridge::start(&dir, move |event| sink.lock().unwrap().push(event)).unwrap();
            Self {
                dir,
                bridge,
                events,
            }
        }

        fn endpoint(&self) -> (u16, String) {
            let value: Value =
                serde_json::from_slice(&fs::read(endpoint_path(&self.dir)).unwrap()).unwrap();
            (
                value["port"].as_u64().unwrap() as u16,
                value["token"].as_str().unwrap().to_string(),
            )
        }

        fn fake(&self) -> Fake {
            let (port, _) = self.endpoint();
            Fake::open(port)
        }

        fn signed_in(&self) -> Fake {
            let (_, token) = self.endpoint();
            let mut fake = self.fake();
            fake.send(json!({"type": "auth", "token": token, "origin": EXTENSION_ORIGIN}));
            fake.send(json!({
                "type": "hello",
                "extensionId": EXTENSION_ID,
                "version": "0.1.0",
                "profileName": "Chrome",
            }));
            wait_until("hello", || self.bridge.status().connected);
            assert_eq!(fake.next().unwrap(), json!({"type": "ready"}));
            fake
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            self.bridge.shutdown();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    struct Fake {
        stream: TcpStream,
        reader: BufReader<TcpStream>,
    }

    impl Fake {
        fn open(port: u16) -> Self {
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let reader = BufReader::new(stream.try_clone().unwrap());
            Self { stream, reader }
        }

        fn send(&mut self, value: Value) {
            self.send_raw(&format!("{value}\n"));
        }

        fn send_raw(&mut self, text: &str) {
            let _ = self.stream.write_all(text.as_bytes());
        }

        fn next(&mut self) -> Option<Value> {
            let mut line = String::new();
            match self.reader.read_line(&mut line) {
                Ok(0) | Err(_) => None,
                Ok(_) => serde_json::from_str(&line).ok(),
            }
        }

        fn closed(&mut self) -> bool {
            let mut byte = [0u8; 1];
            loop {
                match self.stream.read(&mut byte) {
                    Ok(0) => return true,
                    Ok(_) => {}
                    Err(error) => {
                        return !matches!(
                            error.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        );
                    }
                }
            }
        }
    }

    fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let started = Instant::now();
        while !condition() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "timed out: {what}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn ask(bridge: &ChromeBridge, call: Call) -> thread::JoinHandle<Result<Value, ChromeError>> {
        let bridge = bridge.clone();
        thread::spawn(move || bridge.request(call))
    }

    #[test]
    fn the_connection_file_holds_a_random_token_and_a_loopback_port() {
        let first = Harness::new();
        let second = Harness::new();
        let (port, token) = first.endpoint();
        assert_eq!(token.len(), 64);
        assert_ne!(token, second.endpoint().1);
        assert_eq!(first.bridge.inner.address.ip(), Ipv4Addr::LOCALHOST);
        assert_eq!(first.bridge.inner.address.port(), port);
    }

    #[test]
    fn a_wrong_token_a_wrong_origin_and_a_stray_request_are_all_closed() {
        let harness = Harness::new();
        let (_, token) = harness.endpoint();
        let mut wrong_token = harness.fake();
        wrong_token
            .send(json!({"type": "auth", "token": "0".repeat(64), "origin": EXTENSION_ORIGIN}));
        assert!(wrong_token.closed());
        let mut wrong_origin = harness.fake();
        wrong_origin.send(json!({
            "type": "auth",
            "token": token,
            "origin": "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
        }));
        assert!(wrong_origin.closed());
        let mut web_page = harness.fake();
        web_page.send_raw("POST / HTTP/1.1\r\nOrigin: https://example.com\r\n\r\n");
        assert!(web_page.closed());
        let mut oversize = harness.fake();
        oversize.send_raw(&format!("{}\n", "a".repeat(AUTH_LINE_LIMIT + 10)));
        assert!(oversize.closed());
        assert!(!harness.bridge.status().connected);
    }

    #[test]
    fn a_good_token_connects_and_hello_fills_in_the_extension_details() {
        let harness = Harness::new();
        let _extension = harness.signed_in();
        let status = harness.bridge.status();
        assert!(status.connected);
        assert_eq!(status.extension_version.as_deref(), Some("0.1.0"));
        assert_eq!(status.profile_name.as_deref(), Some("Chrome"));
        assert!(
            harness
                .events
                .lock()
                .unwrap()
                .contains(&BridgeEvent::Changed)
        );
    }

    #[test]
    fn a_connection_that_sits_idle_longer_than_the_sign_in_wait_stays_connected() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        thread::sleep(AUTH_TIMEOUT + Duration::from_millis(600));
        assert!(harness.bridge.status().connected);
        let waiting = ask(&harness.bridge, Call::new("tabs", json!({})).step("late"));
        let envelope = extension.next().unwrap();
        extension.send(json!({"type": "response", "id": envelope["id"], "result": {"tabs": []}}));
        assert_eq!(waiting.join().unwrap().unwrap(), json!({"tabs": []}));
    }

    #[test]
    fn a_hello_from_another_extension_id_is_not_accepted() {
        let harness = Harness::new();
        let (_, token) = harness.endpoint();
        let mut fake = harness.fake();
        fake.send(json!({"type": "auth", "token": token, "origin": EXTENSION_ORIGIN}));
        fake.send(json!({"type": "hello", "extensionId": "abcdefghijklmnopabcdefghijklmnop", "version": "9"}));
        assert!(fake.closed());
        assert!(!harness.bridge.status().connected);
    }

    #[test]
    fn a_second_connection_is_refused_while_one_is_active() {
        let harness = Harness::new();
        let (_, token) = harness.endpoint();
        let _first = harness.signed_in();
        let mut second = harness.fake();
        second.send(json!({"type": "auth", "token": token, "origin": EXTENSION_ORIGIN}));
        assert!(second.closed());
        assert!(harness.bridge.status().connected);
    }

    #[test]
    fn a_request_reaches_the_extension_and_its_answer_comes_back() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        let waiting = ask(
            &harness.bridge,
            Call::new("snapshot", json!({"tabId": 7})).step("step-1"),
        );
        let envelope = extension.next().unwrap();
        assert_eq!(envelope["request"]["op"], "snapshot");
        assert_eq!(envelope["request"]["tabId"], 7);
        assert_eq!(envelope["request"]["step"], "step-1");
        assert!(envelope["request"]["deadline"].as_i64().unwrap() > 0);
        extension.send(json!({
            "type": "response",
            "id": envelope["id"],
            "result": {"tabId": 7, "url": "https://example.com/page", "title": "Example"},
        }));
        let result = waiting.join().unwrap().unwrap();
        assert_eq!(result["title"], "Example");
        let tab = harness.bridge.status().active_tab.unwrap();
        assert_eq!((tab.tab_id, tab.host.as_str()), (7, "example.com"));
        harness.bridge.stop();
        assert!(harness.bridge.status().active_tab.is_none());
    }

    #[test]
    fn an_arguments_object_cannot_overwrite_the_operation_or_deadline() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        let waiting = ask(
            &harness.bridge,
            Call::new(
                "open",
                json!({"op": "evaluate", "deadline": 1, "url": "https://example.com/"}),
            )
            .timeout(Duration::from_millis(300)),
        );
        let envelope = extension.next().unwrap();
        assert_eq!(envelope["request"]["op"], "open");
        assert_ne!(envelope["request"]["deadline"], 1);
        let _ = waiting.join().unwrap();
    }

    #[test]
    fn an_extension_error_keeps_its_code_and_reason_and_says_whether_it_ran() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        for (text, code, not_run) in [
            (
                "STALE_REF: The control label changed since approval.",
                "STALE_REF",
                true,
            ),
            (
                "POLICY_DENIED: Private IPv4 addresses are not allowed.",
                "POLICY_DENIED",
                true,
            ),
            ("Tab is no longer open.", "EXTENSION_ERROR", false),
        ] {
            let waiting = ask(&harness.bridge, Call::new("click", json!({"tabId": 1})));
            let envelope = extension.next().unwrap();
            extension.send(json!({"type": "response", "id": envelope["id"], "error": text}));
            let error = waiting.join().unwrap().unwrap_err();
            assert_eq!(error.code, code);
            assert_eq!(error.not_run(), not_run);
            assert!(text.ends_with(&error.message));
        }
    }

    #[test]
    fn a_request_with_no_answer_times_out_as_uncertain_and_a_late_answer_is_ignored() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        let started = Instant::now();
        let error = harness
            .bridge
            .request(Call::new("click", json!({})).timeout(Duration::from_millis(200)))
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(error.code, "TIMEOUT");
        assert!(error.uncertain && !error.not_run());
        let envelope = extension.next().unwrap();
        extension.send(json!({"type": "response", "id": envelope["id"], "result": {}}));
        assert!(harness.bridge.inner.lock().pending.is_empty());
    }

    #[test]
    fn cancelling_a_step_ends_only_that_step_and_tells_the_extension() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        let first = ask(&harness.bridge, Call::new("snapshot", json!({})).step("a"));
        let second = ask(&harness.bridge, Call::new("snapshot", json!({})).step("b"));
        extension.next().unwrap();
        extension.next().unwrap();
        harness.bridge.cancel("a");
        assert_eq!(
            first.join().unwrap().unwrap_err().code,
            "IN_FLIGHT_CANCELLED"
        );
        let notice = extension.next().unwrap();
        assert_eq!(notice["request"], json!({"op": "cancel", "step": "a"}));
        assert_eq!(harness.bridge.inner.lock().pending.len(), 1);
        harness.bridge.stop();
        assert_eq!(
            second.join().unwrap().unwrap_err().code,
            "IN_FLIGHT_STOPPED"
        );
    }

    #[test]
    fn stop_in_chrome_ends_every_waiting_step_and_raises_the_stopped_event() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        let waiting = ask(&harness.bridge, Call::new("press", json!({})));
        extension.next().unwrap();
        extension.send(json!({"type": "event", "event": "stopped"}));
        let error = waiting.join().unwrap().unwrap_err();
        assert_eq!(error.code, "IN_FLIGHT_STOPPED");
        assert!(error.uncertain);
        wait_until("stopped event", || {
            harness
                .events
                .lock()
                .unwrap()
                .contains(&BridgeEvent::Stopped)
        });
    }

    #[test]
    fn a_dropped_connection_ends_waiting_steps_as_uncertain_and_clears_the_status() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        let waiting = ask(&harness.bridge, Call::new("type", json!({})));
        extension.next().unwrap();
        drop(extension);
        let error = waiting.join().unwrap().unwrap_err();
        assert_eq!(error.code, "IN_FLIGHT_DISCONNECTED");
        assert!(error.uncertain);
        wait_until("status cleared", || !harness.bridge.status().connected);
        let refused = harness
            .bridge
            .request(Call::new("status", json!({})))
            .unwrap_err();
        assert_eq!(refused.code, "EXTENSION_NOT_CONNECTED");
        assert!(refused.not_run());
    }

    #[test]
    fn a_request_before_any_connection_is_refused_without_waiting() {
        let harness = Harness::new();
        let started = Instant::now();
        let error = harness
            .bridge
            .request(Call::new("tabs", json!({})))
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(error.code, "EXTENSION_NOT_CONNECTED");
    }

    #[test]
    fn disconnect_is_remembered_across_restarts_and_connect_clears_it() {
        let harness = Harness::new();
        let (_, token) = harness.endpoint();
        let mut extension = harness.signed_in();
        harness.bridge.disconnect().unwrap();
        assert_eq!(extension.next().unwrap(), json!({"type": "disconnected"}));
        assert!(extension.closed());
        let status = harness.bridge.status();
        assert!(status.disconnected_by_owner && !status.connected);
        assert!(disconnected_flag_path(&harness.dir).exists());
        let mut again = harness.fake();
        again.send(json!({"type": "auth", "token": token, "origin": EXTENSION_ORIGIN}));
        assert_eq!(again.next().unwrap(), json!({"type": "disconnected"}));
        let refused = harness
            .bridge
            .request(Call::new("status", json!({})))
            .unwrap_err();
        assert_eq!(refused.code, "EXTENSION_NOT_CONNECTED");
        let restart_dir = harness.dir.join("restart");
        fs::create_dir_all(&restart_dir).unwrap();
        fs::copy(
            disconnected_flag_path(&harness.dir),
            disconnected_flag_path(&restart_dir),
        )
        .unwrap();
        let restarted = ChromeBridge::start(&restart_dir, |_| {}).unwrap();
        assert!(restarted.status().disconnected_by_owner);
        restarted.shutdown();
        harness.bridge.connect();
        assert!(!harness.bridge.status().disconnected_by_owner);
        assert!(!disconnected_flag_path(&harness.dir).exists());
        let _extension = harness.signed_in();
    }

    #[test]
    fn shutdown_removes_the_connection_file_and_closes_the_extension() {
        let harness = Harness::new();
        let mut extension = harness.signed_in();
        harness.bridge.shutdown();
        assert!(!endpoint_path(&harness.dir).exists());
        assert!(extension.closed());
        assert!(!harness.bridge.status().connected);
    }

    #[test]
    fn text_from_the_extension_is_bounded_before_it_is_shown() {
        let harness = Harness::new();
        let (_, token) = harness.endpoint();
        let mut fake = harness.fake();
        fake.send(json!({"type": "auth", "token": token, "origin": EXTENSION_ORIGIN}));
        fake.send(json!({
            "type": "hello",
            "extensionId": EXTENSION_ID,
            "version": format!("1.0\n{}", "9".repeat(100)),
            "profileName": format!("A\u{7}B{}", "c".repeat(200)),
        }));
        wait_until("hello", || harness.bridge.status().connected);
        let status = harness.bridge.status();
        assert_eq!(status.extension_version.unwrap().len(), 32);
        let profile = status.profile_name.unwrap();
        assert_eq!(profile.chars().count(), 64);
        assert!(profile.starts_with("AB"));
    }

    #[test]
    fn secrets_compare_equal_only_when_every_byte_matches() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abc", "abd"));
        assert!(!same_secret("abc", "abcd"));
        assert!(!same_secret("", "abc"));
        assert!(same_secret("", ""));
    }
}
