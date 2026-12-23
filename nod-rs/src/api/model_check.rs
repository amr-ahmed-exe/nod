use super::{Store, text};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const PING: &str = "Reply with the single word ok.";
const REASON_LIMIT: usize = 300;

#[derive(Default)]
struct Check {
    key: String,
    generation: u64,
    checking: bool,
    issue: Option<String>,
    alternative: Option<Value>,
    running: bool,
    queued: Option<(u64, Value)>,
}

static CHECK: Mutex<Option<Check>> = Mutex::new(None);

fn selection_key(selection: &Value) -> String {
    format!(
        "{}:{}:{}",
        text(selection, "connectionId"),
        text(selection, "modelId"),
        text(selection, "effort")
    )
}

fn with_check<T>(apply: impl FnOnce(&mut Check) -> T) -> T {
    let mut guard = CHECK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    apply(guard.get_or_insert_with(Check::default))
}

fn reason_of(error: &str) -> String {
    crate::runtime::errors::Redactor::default().redact(error, REASON_LIMIT)
}

fn ping(store: &Store, selection: &Value) -> Result<(), String> {
    crate::llm::complete_with_selection(
        store,
        Some(selection),
        Some(&[]),
        None,
        &[("user".to_string(), PING.to_string())],
    )
    .map(|_| ())
}

fn price_sum(model: &Value) -> Option<f64> {
    let pricing = model.get("pricing")?;
    let input = pricing.get("input").and_then(Value::as_f64)?;
    let output = pricing.get("output").and_then(Value::as_f64)?;
    Some(input + output)
}

fn small_model_selection(models: &Value, selection: &Value) -> Option<Value> {
    let connection_id = text(selection, "connectionId");
    let connection = models
        .get("connections")
        .and_then(Value::as_array)?
        .iter()
        .find(|connection| text(connection, "id") == connection_id)
        .filter(|connection| text(connection, "provider") != crate::opencode::PROVIDER)?;
    let own = text(selection, "modelId");
    let pick = connection
        .get("models")
        .and_then(Value::as_array)?
        .iter()
        .filter(|model| {
            let id = text(model, "id").to_ascii_lowercase();
            id != own.to_ascii_lowercase()
                && ![
                    "audio",
                    "tts",
                    "whisper",
                    "embed",
                    "image",
                    "realtime",
                    "transcribe",
                ]
                .iter()
                .any(|word| id.contains(word))
        })
        .filter_map(|model| price_sum(model).map(|price| (price, model)))
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, model)| model)?;
    let efforts = pick
        .get("efforts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let effort = if efforts.iter().any(|item| item.as_str() == Some("off")) || efforts.is_empty() {
        "off".to_string()
    } else {
        efforts
            .first()
            .and_then(Value::as_str)
            .unwrap_or("off")
            .to_string()
    };
    Some(json!({
        "connectionId": connection_id,
        "modelId": text(pick, "id"),
        "effort": effort
    }))
}

fn run(store: &Store, selection: &Value) -> (Option<String>, Option<Value>) {
    let Err(error) = ping(store, selection) else {
        return (None, None);
    };
    if error.contains("HTTP 429") {
        return (None, None);
    }
    let models = super::models_internal(store);
    let alternative = small_model_selection(&models, selection)
        .filter(|candidate| ping(store, candidate).is_ok());
    (Some(reason_of(&error)), alternative)
}

pub fn start(store: &Arc<Store>, selection: &Value) {
    if text(selection, "connectionId") == super::DEMO_CONNECTION
        || text(selection, "connectionId").is_empty()
        || crate::opencode::chosen(&super::models_state(store), selection)
    {
        with_check(|check| {
            check.generation += 1;
            check.key = String::new();
            check.checking = false;
            check.issue = None;
            check.alternative = None;
            check.queued = None;
        });
        return;
    }
    let key = selection_key(selection);
    let spawn_worker = with_check(|check| {
        check.generation += 1;
        check.key = key;
        check.checking = true;
        check.issue = None;
        check.alternative = None;
        check.queued = Some((check.generation, selection.clone()));
        let spawn = !check.running;
        check.running = true;
        spawn
    });
    if !spawn_worker {
        return;
    }
    let store = Arc::clone(store);
    std::thread::spawn(move || {
        loop {
            let Some((generation, selection)) = with_check(|check| {
                let next = check.queued.take();
                if next.is_none() {
                    check.running = false;
                }
                next
            }) else {
                return;
            };
            let (issue, alternative) = run(&store, &selection);
            with_check(|check| {
                if check.generation == generation {
                    check.checking = false;
                    check.issue = issue;
                    check.alternative = alternative;
                }
            });
        }
    });
}

pub fn overlay(state: &mut Value) {
    let current = state
        .get("selection")
        .map(selection_key)
        .unwrap_or_default();
    with_check(|check| {
        if check.key != current || current.is_empty() {
            return;
        }
        if check.checking {
            state["selectionChecking"] = Value::Bool(true);
        }
        if let Some(reason) = &check.issue {
            state["selectionIssue"] = json!({ "reason": reason });
        }
        if let Some(alternative) = &check.alternative {
            state["selectionAlternative"] = alternative.clone();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_http::{Response, Server, StatusCode};

    fn store_for(port: u16) -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "conn-check",
                    "provider": "compatible",
                    "method": "api_key",
                    "label": "Mock Check",
                    "status": "connected",
                    "url": format!("http://127.0.0.1:{port}/v1"),
                    "models": [
                        { "id": "big", "name": "Big", "efforts": ["off"], "pricing": { "input": 5.0, "output": 15.0 } },
                        { "id": "small", "name": "Small", "efforts": ["off"], "pricing": { "input": 0.1, "output": 0.4 } }
                    ],
                    "key": "sk-mock"
                }],
                "selection": { "connectionId": "conn-check", "modelId": "big", "effort": "off" },
                "routes": {}
            }),
        );
        store
    }

    #[test]
    fn a_rejected_selection_is_reported_with_the_reason_and_a_working_small_model() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let mut request = server.recv().unwrap();
                let mut body = String::new();
                std::io::Read::read_to_string(request.as_reader(), &mut body).unwrap();
                if body.contains("\"model\":\"big\"") {
                    let _ = request.respond(
                        Response::from_string("{\"error\":{\"message\":\"Model big is disabled for sk-abcdefghijklmnopqrstuvwxyz123456\"}}")
                            .with_status_code(StatusCode(403)),
                    );
                } else {
                    let reply =
                        "{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"ok\"}}]}";
                    let header =
                        tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap();
                    let _ = request.respond(Response::from_string(reply).with_header(header));
                }
            }
        });
        let store = store_for(port);
        let selection = store.setting("models").unwrap()["selection"].clone();
        let (issue, alternative) = run(&store, &selection);
        handle.join().unwrap();
        let issue = issue.unwrap();
        assert!(issue.contains("HTTP 403"));
        assert!(!issue.contains("sk-abcdefghijklmnopqrstuvwxyz123456"));
        assert_eq!(alternative.unwrap()["modelId"], "small");
    }

    #[test]
    fn a_busy_provider_does_not_block_setup() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let request = server.recv().unwrap();
                let _ = request
                    .respond(Response::from_string("slow down").with_status_code(StatusCode(429)));
            }
        });
        let store = store_for(port);
        let selection = store.setting("models").unwrap()["selection"].clone();
        assert_eq!(run(&store, &selection), (None, None));
        handle.join().unwrap();
    }
}
