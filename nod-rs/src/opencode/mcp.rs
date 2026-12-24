use super::acp::Event;
use crate::llm::{ToolExecResult, ToolSpec};
use crate::util::{base64_encode, sha256_hex, try_random_base64url};
use serde_json::{Value, json};
use std::io::Read;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

pub const SERVER: &str = "nod";
const BODY_CAP: u64 = 1024 * 1024;
pub const CALL_WAIT: Duration = Duration::from_secs(21 * 60);

struct Turn {
    secret: String,
    tools: Vec<ToolSpec>,
    events: Sender<Event>,
}

static TURNS: Mutex<Vec<Turn>> = Mutex::new(Vec::new());
static PORT: OnceLock<Result<u16, String>> = OnceLock::new();

fn turns() -> MutexGuard<'static, Vec<Turn>> {
    TURNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct Offer {
    pub url: String,
    pub secret: String,
}

impl Drop for Offer {
    fn drop(&mut self) {
        turns().retain(|turn| turn.secret != self.secret);
    }
}

fn listen() -> Result<u16, String> {
    PORT.get_or_init(|| {
        let server = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|error| format!("Nod could not open its tool door for OpenCode: {error}"))?;
        let port = server
            .server_addr()
            .to_ip()
            .map(|address| address.port())
            .ok_or("Nod could not open its tool door for OpenCode.")?;
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                std::thread::spawn(move || serve(request, port));
            }
        });
        Ok(port)
    })
    .clone()
}

pub fn open(tools: Vec<ToolSpec>, events: Sender<Event>) -> Result<Offer, String> {
    let port = listen()?;
    let secret = try_random_base64url(32)
        .map_err(|error| format!("Nod could not make a secret for OpenCode: {error}"))?;
    turns().push(Turn {
        secret: secret.clone(),
        tools,
        events,
    });
    Ok(Offer {
        url: format!("http://127.0.0.1:{port}/mcp"),
        secret,
    })
}

fn header<'a>(request: &'a tiny_http::Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv(name))
        .map(|header| header.value.as_str())
}

fn empty(request: tiny_http::Request, status: u16) {
    let _ = request.respond(tiny_http::Response::empty(status));
}

fn reply(request: tiny_http::Request, body: &Value) {
    let mut response = tiny_http::Response::from_string(body.to_string());
    if let Ok(header) =
        tiny_http::Header::from_bytes(&b"content-type"[..], &b"application/json"[..])
    {
        response = response.with_header(header);
    }
    let _ = request.respond(response);
}

fn admitted(request: &tiny_http::Request, port: u16) -> Result<String, u16> {
    let host = format!("127.0.0.1:{port}");
    if header(request, "Origin").is_some() || header(request, "Host") != Some(host.as_str()) {
        return Err(403);
    }
    if *request.method() != tiny_http::Method::Post || request.url() != "/mcp" {
        return Err(405);
    }
    let held = turns();
    if held.is_empty() {
        return Err(403);
    }
    let sent = header(request, "Authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    let sent = sha256_hex(sent.as_bytes());
    held.iter()
        .find(|turn| sha256_hex(turn.secret.as_bytes()) == sent)
        .map(|turn| turn.secret.clone())
        .ok_or(401)
}

fn serve(mut request: tiny_http::Request, port: u16) {
    let secret = match admitted(&request, port) {
        Ok(secret) => secret,
        Err(status) => return empty(request, status),
    };
    let mut body = Vec::new();
    if request
        .as_reader()
        .take(BODY_CAP + 1)
        .read_to_end(&mut body)
        .is_err()
    {
        return empty(request, 400);
    }
    if body.len() as u64 > BODY_CAP {
        return empty(request, 413);
    }
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return empty(request, 400);
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return empty(request, 202);
    };
    let Some(id) = message.get("id").filter(|id| !id.is_null()) else {
        return empty(request, 202);
    };
    let params = &message["params"];
    let answer = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": SERVER, "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": turns().iter().filter(|turn| turn.secret == secret).flat_map(|turn| turn.tools.iter().map(listed)).collect::<Vec<_>>()
        })),
        "tools/call" => call(params, &secret),
        _ => Err((-32601, "Method not found.".to_string())),
    };
    let body = match answer {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    };
    reply(request, &body);
}

fn listed(tool: &ToolSpec) -> Value {
    json!({
        "name": tool.name,
        "description": tool.description,
        "inputSchema": tool.parameters,
    })
}

fn call(params: &Value, secret: &str) -> Result<Value, (i64, String)> {
    let name = params["name"].as_str().unwrap_or_default().to_string();
    let arguments = match &params["arguments"] {
        Value::Null => json!({}),
        arguments => arguments.clone(),
    };
    if !arguments.is_object() {
        return Err((-32602, "The tool input must be a JSON object.".to_string()));
    }
    let events = {
        let held = turns();
        let current = held
            .iter()
            .find(|turn| turn.secret == secret && turn.tools.iter().any(|tool| tool.name == name))
            .ok_or_else(|| (-32602, format!("Nod does not offer a tool named {name}.")))?;
        current.events.clone()
    };
    let ended = || (-32603, "The turn ended before Nod ran this.".to_string());
    let (sender, receiver) = mpsc::channel();
    events
        .send(Event::Tool {
            name,
            arguments,
            reply: sender,
        })
        .map_err(|_| ended())?;
    let result = receiver.recv_timeout(CALL_WAIT).map_err(|_| ended())?;
    Ok(content(&result))
}

fn content(result: &ToolExecResult) -> Value {
    let (text, pictures) = crate::images::tool_result_text(&result.content);
    let mut content = vec![json!({ "type": "text", "text": text })];
    content.extend(pictures.iter().map(|picture| {
        json!({ "type": "image", "data": base64_encode(&picture.data), "mimeType": picture.mime })
    }));
    json!({ "content": content, "isError": result.is_error })
}
