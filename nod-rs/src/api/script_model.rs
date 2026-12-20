use crate::db::Store;
use crate::runtime::RuntimeManager;
use crate::server::Live;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub(super) struct Script {
    pub store: Arc<Store>,
    pub live: Arc<Live>,
    pub requests: Arc<Mutex<Vec<String>>>,
    _runtime: Arc<RuntimeManager>,
}

impl Script {
    pub fn seen(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn tool_names(&self, request: usize) -> Vec<String> {
        let body: Value = serde_json::from_str(&self.seen()[request]).unwrap();
        body["tools"]
            .as_array()
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|tool| tool.pointer("/function/name").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub(super) fn say(content: &str) -> String {
    let chunk = json!({ "choices": [{ "delta": { "content": content } }] });
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

pub(super) fn call(name: &str, arguments: Value) -> String {
    let chunk = json!({ "choices": [{ "delta": { "tool_calls": [{
        "index": 0,
        "id": "c_step",
        "type": "function",
        "function": { "name": name, "arguments": arguments.to_string() }
    }] } }] });
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

pub(super) enum Answer {
    Stream(String),
    Failure(u16, String),
}

impl From<String> for Answer {
    fn from(stream: String) -> Self {
        Answer::Stream(stream)
    }
}

pub(super) fn serve(answers: Vec<Answer>) -> Script {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    std::thread::spawn(move || {
        let mut answers = answers.into_iter();
        let mut refusal: Option<(u16, String)> = None;
        while let Ok(Some(mut request)) = server.recv_timeout(std::time::Duration::from_secs(30)) {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            seen.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(body);
            let next = answers.next().or_else(|| {
                refusal
                    .clone()
                    .map(|(status, body)| Answer::Failure(status, body))
            });
            if let Some(Answer::Failure(status, body)) = &next {
                refusal = Some((*status, body.clone()));
            }
            let response = match next.unwrap_or_else(|| say("Done.").into()) {
                Answer::Stream(stream) => tiny_http::Response::from_string(stream),
                Answer::Failure(status, body) => {
                    tiny_http::Response::from_string(body).with_status_code(status)
                }
            };
            let _ = request.respond(response);
        }
    });
    let store = Arc::new(Store::open_in_memory().unwrap());
    super::seed(&store);
    store.set_setting(
        "models",
        &json!({
            "connections": [{
                "id": "conn-script",
                "provider": "compatible",
                "method": "api_key",
                "label": "Script Model",
                "status": "connected",
                "url": format!("http://127.0.0.1:{port}/v1"),
                "models": [{ "id": "m", "name": "M" }],
                "key": "sk-script"
            }],
            "selection": { "connectionId": "conn-script", "modelId": "m", "effort": "high" },
            "routes": {}
        }),
    );
    let live = Arc::new(Live::new());
    let runtime = RuntimeManager::new(live.clone());
    live.set_runtime(Arc::downgrade(&runtime));
    Script {
        store,
        live,
        requests,
        _runtime: runtime,
    }
}

pub(super) fn replies(texts: &[&str]) -> Vec<Answer> {
    texts.iter().map(|text| say(text).into()).collect()
}
