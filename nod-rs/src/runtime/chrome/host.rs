use super::frame::{FrameError, encode_frame, frame_to_line, read_frame, read_line_capped};
use super::{EXTENSION_ORIGIN, MAX_MESSAGE_BYTES, bridge_dir, endpoint_path};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const ENDPOINT_LIMIT: u64 = 4096;

pub fn origin_argument() -> Option<String> {
    std::env::args()
        .nth(1)
        .filter(|argument| argument.starts_with("chrome-extension://"))
}

pub fn run(origin: &str) -> i32 {
    let endpoint = endpoint_path(&bridge_dir(&crate::db::data_directory()));
    let stdout = Arc::new(Mutex::new(std::io::stdout()));
    match run_with(origin, &endpoint, std::io::stdin(), Arc::clone(&stdout)) {
        Ok(()) => 0,
        Err(message) => {
            report_failure(&stdout, &message);
            1
        }
    }
}

pub fn run_with<R, W>(
    origin: &str,
    endpoint: &Path,
    stdin: R,
    stdout: Arc<Mutex<W>>,
) -> Result<(), String>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    if origin != EXTENSION_ORIGIN {
        return Err("This browser extension is not allowed to use Nod.".to_string());
    }
    let (port, token) = read_endpoint(endpoint)?;
    let socket = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        CONNECT_TIMEOUT,
    )
    .map_err(|error| format!("Nod is not running or has Chrome turned off: {error}"))?;
    let _ = socket.set_nodelay(true);
    let mut upstream = socket
        .try_clone()
        .map_err(|error| format!("Could not share the Nod connection: {error}"))?;
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let auth = json!({"type": "auth", "token": token, "origin": origin}).to_string();
    upstream
        .write_all(format!("{auth}\n").as_bytes())
        .map_err(|error| format!("Could not reach Nod: {error}"))?;
    let pump_failure = Arc::clone(&failure);
    std::thread::spawn(move || {
        if let Err(message) = pump_browser_to_bridge(stdin, &mut upstream) {
            *pump_failure.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
        }
        let _ = upstream.shutdown(std::net::Shutdown::Both);
    });
    let outcome = pump_bridge_to_browser(socket, &stdout);
    let recorded = failure.lock().unwrap_or_else(|e| e.into_inner()).take();
    match (recorded, outcome) {
        (Some(message), _) | (None, Err(message)) => Err(message),
        (None, Ok(())) => Ok(()),
    }
}

fn read_endpoint(path: &Path) -> Result<(u16, String), String> {
    let file = File::open(path)
        .map_err(|error| format!("Nod is not running or has Chrome turned off: {error}"))?;
    let mut text = String::new();
    file.take(ENDPOINT_LIMIT)
        .read_to_string(&mut text)
        .map_err(|error| format!("Could not read the Nod connection file: {error}"))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("The Nod connection file is not valid: {error}"))?;
    let port = value
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
        .ok_or("The Nod connection file has no valid port.")?;
    let token = value
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .ok_or("The Nod connection file has no token.")?;
    Ok((port, token.to_string()))
}

fn pump_browser_to_bridge<R: Read, W: Write>(mut stdin: R, bridge: &mut W) -> Result<(), String> {
    loop {
        match read_frame(&mut stdin) {
            Ok(None) => return Ok(()),
            Ok(Some(payload)) => {
                let line = frame_to_line(&payload).map_err(|error| error.to_string())?;
                bridge
                    .write_all(format!("{line}\n").as_bytes())
                    .map_err(|error| format!("Could not reach Nod: {error}"))?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn pump_bridge_to_browser<W: Write>(
    socket: TcpStream,
    stdout: &Arc<Mutex<W>>,
) -> Result<(), String> {
    let mut reader = BufReader::new(socket);
    loop {
        let line = match read_line_capped(&mut reader, MAX_MESSAGE_BYTES) {
            Ok(Some(line)) => line,
            Ok(None) => return Ok(()),
            Err(error) => return Err(format!("The Nod connection failed: {error}")),
        };
        if line.is_empty() {
            continue;
        }
        let frame = encode_frame(&line).map_err(|error: FrameError| error.to_string())?;
        let mut writer = stdout.lock().unwrap_or_else(|e| e.into_inner());
        writer
            .write_all(&frame)
            .and_then(|()| writer.flush())
            .map_err(|error| format!("Could not write to the browser: {error}"))?;
    }
}

pub fn report_failure<W: Write>(stdout: &Arc<Mutex<W>>, message: &str) {
    let payload = json!({"type": "host_error", "message": message}).to_string();
    if let Ok(frame) = encode_frame(payload.as_bytes()) {
        let mut writer = stdout.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writer.write_all(&frame).and_then(|()| writer.flush());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::chrome::bridge::{Call, ChromeBridge};
    use std::time::Instant;

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn frames(bytes: &[u8]) -> Vec<Value> {
        let mut cursor = std::io::Cursor::new(bytes.to_vec());
        let mut output = Vec::new();
        while let Some(payload) = read_frame(&mut cursor).unwrap() {
            output.push(serde_json::from_slice(&payload).unwrap());
        }
        output
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("nod-chrome-host-{name}-{}", crate::util::uuid()))
    }

    #[test]
    fn a_different_origin_is_refused_before_the_connection_file_is_read() {
        let capture = Capture::default();
        let error = run_with(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
            Path::new("missing.json"),
            std::io::empty(),
            Arc::new(Mutex::new(capture)),
        )
        .unwrap_err();
        assert!(error.contains("not allowed"), "{error}");
    }

    #[test]
    fn a_missing_or_broken_connection_file_says_what_is_wrong() {
        let dir = temp_dir("endpoint");
        std::fs::create_dir_all(&dir).unwrap();
        let missing = run_with(
            EXTENSION_ORIGIN,
            &dir.join("endpoint.json"),
            std::io::empty(),
            Arc::new(Mutex::new(Capture::default())),
        )
        .unwrap_err();
        assert!(missing.contains("not running"), "{missing}");
        for body in [
            r#"{"port":0,"token":"x"}"#,
            r#"{"port":99999,"token":"x"}"#,
            r#"{"port":3000}"#,
            "nope",
        ] {
            std::fs::write(dir.join("endpoint.json"), body).unwrap();
            assert!(read_endpoint(&dir.join("endpoint.json")).is_err(), "{body}");
        }
        std::fs::write(dir.join("endpoint.json"), r#"{"port":4000,"token":"abc"}"#).unwrap();
        assert_eq!(
            read_endpoint(&dir.join("endpoint.json")).unwrap(),
            (4000, "abc".to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failure_reaches_the_extension_as_one_error_frame() {
        let capture = Capture::default();
        let stdout = Arc::new(Mutex::new(capture.clone()));
        report_failure(&stdout, "Nod is not running.");
        let sent = frames(&capture.0.lock().unwrap());
        assert_eq!(
            sent,
            vec![json!({"type": "host_error", "message": "Nod is not running."})]
        );
    }

    #[test]
    fn the_host_relays_both_ways_between_chrome_pipes_and_the_bridge() {
        let dir = temp_dir("relay");
        let bridge = ChromeBridge::start(&dir, |_| {}).unwrap();
        let (chrome_reads, mut chrome_writes) = std::io::pipe().unwrap();
        let capture = Capture::default();
        let stdout = Arc::new(Mutex::new(capture.clone()));
        let endpoint = endpoint_path(&dir);
        let host =
            std::thread::spawn(move || run_with(EXTENSION_ORIGIN, &endpoint, chrome_reads, stdout));
        let hello = json!({
            "type": "hello",
            "extensionId": crate::runtime::chrome::EXTENSION_ID,
            "version": "0.1.0",
            "profileName": "Chrome",
        })
        .to_string();
        chrome_writes
            .write_all(&encode_frame(hello.as_bytes()).unwrap())
            .unwrap();
        let started = Instant::now();
        while !bridge.status().connected {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "never connected"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(bridge.status().extension_version.as_deref(), Some("0.1.0"));
        let responder = {
            let bridge = bridge.clone();
            std::thread::spawn(move || {
                bridge.request(Call::new("status", json!({})).timeout(Duration::from_secs(5)))
            })
        };
        let started = Instant::now();
        let request = loop {
            let seen = frames(&capture.0.lock().unwrap());
            if let Some(found) = seen.iter().find(|frame| frame.get("request").is_some()) {
                break found.clone();
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "no request frame"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(request["request"]["op"], "status");
        let reply = json!({"type": "response", "id": request["id"], "result": {"connected": true}})
            .to_string();
        chrome_writes
            .write_all(&encode_frame(reply.as_bytes()).unwrap())
            .unwrap();
        assert_eq!(
            responder.join().unwrap().unwrap(),
            json!({"connected": true})
        );
        drop(chrome_writes);
        assert!(host.join().unwrap().is_ok());
        bridge.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
