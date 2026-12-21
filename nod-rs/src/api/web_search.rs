use super::apps::{mcp_post, pinned_app_agent};
use crate::runtime::outbound::RequestClass;
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "https://mcp.exa.ai/mcp";
const QUERY_CHARS: usize = 500;
const MOST_RESULTS: u64 = 10;
const RESULT_CHARS: usize = 16_000;

#[cfg(test)]
pub static LOCAL_SERVICE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn search(query: &str, count: u64) -> Result<String, String> {
    #[cfg(test)]
    if let Some(local) = LOCAL_SERVICE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
    {
        return search_at(&local, true, query, count);
    }
    search_at(ENDPOINT, false, query, count)
}

fn search_at(endpoint: &str, local: bool, query: &str, count: u64) -> Result<String, String> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > QUERY_CHARS {
        return Err(format!(
            "Give a search query of 1 to {QUERY_CHARS} characters."
        ));
    }
    let agent = pinned_app_agent(
        endpoint,
        RequestClass::AppCatalog,
        local,
        false,
        Duration::from_secs(6),
        Duration::from_secs(14),
    )
    .map_err(|error| format!("The search service could not be reached: {error}"))?;
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "web_search_exa",
            "arguments": {
                "query": query,
                "objective": query,
                "numResults": count.clamp(1, MOST_RESULTS)
            }
        }
    });
    let (_, answer) = mcp_post(&agent, endpoint, "", "", None, &request)
        .map_err(|error| format!("The web search failed: {error}"))?;
    let result = &answer["result"];
    let found: Vec<&str> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect();
    let text = found.join("\n").trim().to_string();
    if result["isError"] == Value::Bool(true) {
        let reason: String = text.chars().take(400).collect();
        return Err(format!("The web search failed: {reason}"));
    }
    if text.is_empty() {
        return Ok("[No results. Try other words.]".to_string());
    }
    if text.chars().count() <= RESULT_CHARS {
        return Ok(text);
    }
    let kept: String = text.chars().take(RESULT_CHARS).collect();
    Ok(format!(
        "{kept}\n[Cut here. Ask for fewer results or read a page with web_fetch.]"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer_with(status: u16, body: String) -> (String, std::thread::JoinHandle<Value>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let mut sent = String::new();
            let _ = request.as_reader().read_to_string(&mut sent);
            let _ =
                request.respond(tiny_http::Response::from_string(body).with_status_code(status));
            serde_json::from_str(&sent).unwrap()
        });
        (format!("http://127.0.0.1:{port}/mcp"), handle)
    }

    #[test]
    fn a_search_returns_the_extracts_and_keeps_the_services_own_reason() {
        let reply = |error: bool, text: &str| {
            format!(
                "event: message\ndata: {}\n\n",
                json!({ "jsonrpc": "2.0", "id": 1, "result": { "isError": error, "content": [{ "type": "text", "text": text }] } })
            )
        };
        let (endpoint, sent) = answer_with(200, reply(false, "Title: Giza"));
        assert_eq!(
            search_at(&endpoint, true, " giza ", 99).unwrap(),
            "Title: Giza"
        );
        let sent = sent.join().unwrap();
        assert_eq!(sent["params"]["arguments"]["query"], json!("giza"));
        assert_eq!(sent["params"]["arguments"]["numResults"], json!(10));

        let (endpoint, _) = answer_with(200, reply(true, "Daily limit reached"));
        let refused = search_at(&endpoint, true, "giza", 3).unwrap_err();
        assert!(refused.contains("Daily limit reached"), "{refused}");
        let (endpoint, _) = answer_with(429, "slow down".to_string());
        let limited = search_at(&endpoint, true, "giza", 3).unwrap_err();
        assert!(
            limited.contains("429") && limited.contains("slow down"),
            "{limited}"
        );
        assert!(search_at("http://127.0.0.1:9/mcp", true, "  ", 3).is_err());
    }
}
