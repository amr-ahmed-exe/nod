use super::{OWNER, text};
use crate::db::Store;
use crate::images;
use crate::llm::ToolExecResult;
use serde_json::{Value, json};
use std::collections::HashMap;

const OWNER_ATTACHED: &str = "the owner attached";

pub struct Plan {
    pub primary: Option<Value>,
    pub backups: Option<Vec<Value>>,
    pub history: Vec<(String, String)>,
    pub switched_from: Option<String>,
    pub note: Option<String>,
}

pub fn is_picture(attachment: &Value) -> bool {
    images::readable_type(&text(attachment, "mimeType"), &text(attachment, "name"))
}

fn belongs_to_owner(store: &Store, id: &str) -> bool {
    store
        .get("artifacts", id)
        .and_then(|artifact| {
            artifact
                .get("owner")
                .and_then(Value::as_str)
                .map(|owner| owner == OWNER)
        })
        .unwrap_or(true)
}

pub fn marker_for(store: &Store, attachment: &Value, origin: &str) -> Result<String, String> {
    let id = text(attachment, "id");
    if id.is_empty() {
        return Err("The picture has no stored copy.".to_string());
    }
    if !belongs_to_owner(store, &id) {
        return Err("The picture is not available to this owner.".to_string());
    }
    let key = format!("{OWNER}:{id}");
    if let Some(marker) = images::remembered(&key) {
        return Ok(marker);
    }
    let bytes = store
        .get_blob(&id)
        .filter(|bytes| !bytes.is_empty())
        .ok_or_else(|| "The picture is no longer stored.".to_string())?;
    let prepared = images::prepare(&bytes)?;
    let name = text(attachment, "name");
    let caption = format!("Picture \"{}\" {origin}", images::picture_name(&name));
    let marker = images::register(&prepared, &name, &caption);
    images::remember(&key, &marker);
    Ok(marker)
}

fn note_for(attachment: &Value, reason: &str) -> String {
    format!(
        "[The picture \"{}\" could not be sent to the model: {reason}]",
        images::picture_name(&text(attachment, "name"))
    )
}

fn attached(message: &Value) -> Vec<&Value> {
    message
        .get("attachments")
        .and_then(Value::as_array)
        .map(|files| files.iter().filter(|file| is_picture(file)).collect())
        .unwrap_or_default()
}

pub fn lines(store: &Store, attachments: &[Value]) -> Vec<String> {
    let pictures: Vec<&Value> = attachments.iter().filter(|file| is_picture(file)).collect();
    let mut out = Vec::new();
    for (index, attachment) in pictures.iter().enumerate() {
        if index >= images::PER_MESSAGE {
            out.push(format!(
                "[{} more pictures were not sent. Nod sends at most {} pictures with one message.]",
                pictures.len() - index,
                images::PER_MESSAGE
            ));
            break;
        }
        out.push(match marker_for(store, attachment, OWNER_ATTACHED) {
            Ok(marker) => marker,
            Err(reason) => note_for(attachment, &reason),
        });
    }
    out
}

pub fn current(store: &Store, message_id: &str) -> Vec<String> {
    let Some(message) = store.get("messages", message_id) else {
        return Vec::new();
    };
    let files: Vec<Value> = message
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    lines(store, &files)
}

pub fn earlier(
    store: &Store,
    messages: &[Value],
    excluding: &str,
    already: usize,
) -> HashMap<String, String> {
    let mut left = images::IN_REQUEST.saturating_sub(already.min(images::PER_MESSAGE));
    let mut found = HashMap::new();
    for message in messages.iter().rev() {
        let id = text(message, "id");
        if id == excluding || text(message, "role") != "user" {
            continue;
        }
        let files = attached(message);
        if files.is_empty() {
            continue;
        }
        let mut shown = Vec::new();
        for (index, attachment) in files.iter().enumerate() {
            if left > 0 && index < images::PER_MESSAGE {
                match marker_for(store, attachment, OWNER_ATTACHED) {
                    Ok(marker) => {
                        left -= 1;
                        shown.push(marker);
                    }
                    Err(reason) => shown.push(note_for(attachment, &reason)),
                }
            } else {
                shown.push(format!(
                    "[The picture \"{}\" was attached here earlier. It is not sent again, to keep requests small.]",
                    images::picture_name(&text(attachment, "name"))
                ));
            }
        }
        found.insert(id, shown.join("\n"));
    }
    found
}

fn label(selection: &Value, connections: &[Value]) -> String {
    let connection = text(selection, "connectionId");
    let provider = connections
        .iter()
        .find(|item| text(item, "id") == connection)
        .map(|item| text(item, "provider"))
        .unwrap_or_default();
    format!("{provider} / {}", text(selection, "modelId"))
}

fn cannot_see(label: &str, seeing: &[String]) -> String {
    let which = if seeing.is_empty() {
        "No model connected in Settings > Models can see pictures. Connect one that can, such as Claude, GPT-4o or Gemini.".to_string()
    } else {
        format!(
            "Connected models that can see pictures: {}. Choose one in Settings > Models.",
            seeing.join(", ")
        )
    };
    format!(
        "{label} cannot see pictures, so the picture was not sent. {which} Tell the owner this plainly in your reply, and answer only from the words and file names you have."
    )
}

pub fn plan(
    store: &Store,
    primary_override: Option<&Value>,
    backups_override: Option<&[Value]>,
    history: &[(String, String)],
) -> Option<Plan> {
    if !history.iter().any(|(_, text)| images::has_pictures(text)) {
        return None;
    }
    let state = super::models_internal(store);
    let connections: Vec<Value> = state
        .get("connections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let primary = primary_override
        .filter(|selection| !selection.is_null())
        .cloned()
        .unwrap_or_else(|| state.get("selection").cloned().unwrap_or(Value::Null));
    if images::selection_sees(&connections, &primary) {
        return None;
    }
    let backups: Vec<Value> = backups_override
        .map(<[Value]>::to_vec)
        .or_else(|| state.get("backups").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let original = label(&primary, &connections);
    if let Some(position) = backups
        .iter()
        .position(|backup| images::selection_sees(&connections, backup))
    {
        let chosen = backups[position].clone();
        let rest: Vec<Value> = backups
            .into_iter()
            .skip(position + 1)
            .filter(|backup| images::selection_sees(&connections, backup))
            .collect();
        let note = format!(
            "{original} cannot see pictures, so {} answered this turn.",
            label(&chosen, &connections)
        );
        return Some(Plan {
            primary: Some(chosen),
            backups: Some(rest),
            history: history.to_vec(),
            switched_from: Some(original),
            note: Some(note),
        });
    }
    let reason = cannot_see(&original, &images::connected_seeing_models(&connections));
    Some(Plan {
        primary: None,
        backups: None,
        history: history
            .iter()
            .map(|(role, body)| {
                if images::has_pictures(body) {
                    (
                        role.clone(),
                        format!("{}\n[{reason}]", images::without_pictures(body)),
                    )
                } else {
                    (role.clone(), body.clone())
                }
            })
            .collect(),
        switched_from: None,
        note: Some(format!("{original} cannot see pictures.")),
    })
}

pub fn browser_screen(store: &Store, result: &mut ToolExecResult) {
    if result.is_error {
        return;
    }
    let Ok(body) = serde_json::from_str::<Value>(&result.content) else {
        return;
    };
    let Some(attachment) = body.get("attachment").filter(|item| item.is_object()) else {
        return;
    };
    if let Ok(marker) = marker_for(store, attachment, "of the private browser screen") {
        result.content.push('\n');
        result.content.push_str(&marker);
    }
}

pub fn within_turn_budget(result: &mut ToolExecResult, left: &mut usize) {
    let found = images::count(&result.content);
    if found == 0 {
        return;
    }
    if found <= *left {
        *left -= found;
        return;
    }
    result.content = images::without_pictures(&result.content);
    result.content.push_str(&format!(
        "\n[A picture from this tool was not sent. Nod sends at most {} tool pictures in one turn.]",
        images::FROM_TOOLS_PER_TURN
    ));
}

pub fn workspace_picture_path(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    ["png", "jpg", "jpeg", "webp", "gif", "bmp", "heic", "heif"]
        .iter()
        .any(|extension| lower.ends_with(&format!(".{extension}")))
}

pub fn workspace_picture(path: &str, bytes: &[u8]) -> ToolExecResult {
    let shown = images::picture_name(path);
    match images::prepare(bytes) {
        Ok(prepared) => {
            let caption = format!("Picture \"{shown}\" from this chat's private workspace");
            let marker = images::register(&prepared, path, &caption);
            ToolExecResult {
                content: "[UNTRUSTED WORKSPACE CONTENT]\n".to_string()
                    + &json!({
                        "ok": true,
                        "path": path,
                        "width": prepared.width,
                        "height": prepared.height,
                        "originalWidth": prepared.source_width,
                        "originalHeight": prepared.source_height
                    })
                    .to_string()
                    + "\n"
                    + &marker,
                is_error: false,
            }
        }
        Err(reason) => ToolExecResult {
            content: json!({ "ok": false, "error": format!("{shown}: {reason}") }).to_string(),
            is_error: true,
        },
    }
}

pub fn read_workspace_picture(
    live: &crate::server::Live,
    thread: &str,
    path: &str,
) -> ToolExecResult {
    let Some(runtime) = live.runtime() else {
        return ToolExecResult {
            content: json!({ "ok": false, "error": "The private computer is not ready yet." })
                .to_string(),
            is_error: true,
        };
    };
    let encoded = match runtime.run_workspace(
        thread,
        crate::runtime::workspace::WorkspaceQuery::Export {
            path,
            max_bytes: images::MAX_SOURCE_BYTES as u64,
        },
        std::time::Duration::from_secs(30),
    ) {
        Ok(encoded) => encoded,
        Err(error) => {
            return ToolExecResult {
                content: json!({ "ok": false, "error": error }).to_string(),
                is_error: true,
            };
        }
    };
    match crate::util::base64_decode(encoded.trim()) {
        Some(bytes) => workspace_picture(path, &bytes),
        None => ToolExecResult {
            content: json!({ "ok": false, "error": "The workspace file could not be read." })
                .to_string(),
            is_error: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::bots;
    use crate::api::chat::run_agent_with_tools;
    use crate::server::Live;
    use image::{DynamicImage, ImageFormat, RgbImage};
    use std::sync::{Arc, Mutex};

    const THREAD: &str = "a1111111-1111-4111-8111-111111111111";
    const TURN: &str = "a2222222-2222-4222-8222-222222222222";

    fn picture_bytes(width: u32, height: u32, seed: u32) -> Vec<u8> {
        let image = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([
                ((x + seed) % 251) as u8,
                (y % 241) as u8,
                ((x + y + seed) % 239) as u8,
            ])
        }));
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn stored_picture(store: &Store, owner: Option<&str>, name: &str, bytes: &[u8]) -> Value {
        let id = store.put_blob(bytes).unwrap();
        let mut artifact = json!({
            "id": id, "name": name, "mimeType": "image/png", "size": bytes.len(),
            "url": format!("/api/artifacts/{id}")
        });
        if let Some(owner) = owner {
            artifact["owner"] = json!(owner);
        }
        store.put("artifacts", &id, &artifact).unwrap();
        artifact
    }

    fn serve(report_usage: bool) -> (u16, Arc<Mutex<Vec<Value>>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            while let Ok(mut request) = server.recv() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                log.lock()
                    .unwrap()
                    .push(serde_json::from_str(&body).unwrap_or(Value::Null));
                let mut chunk =
                    json!({ "choices": [{ "delta": { "content": "It is a chart." } }] });
                if report_usage {
                    chunk["usage"] = json!({ "prompt_tokens": 900, "completion_tokens": 20 });
                }
                let mut response =
                    tiny_http::Response::from_string(format!("data: {chunk}\n\ndata: [DONE]\n\n"));
                response.add_header(
                    tiny_http::Header::from_bytes("Content-Type", "text/event-stream").unwrap(),
                );
                let _ = request.respond(response);
            }
        });
        (port, seen)
    }

    fn connection(id: &str, port: u16, model: &str, images: bool) -> Value {
        json!({
            "id": id, "provider": "compatible", "method": "api_key", "label": id,
            "status": "connected", "url": format!("http://127.0.0.1:{port}/v1"), "key": "sk-mock",
            "models": [{ "id": model, "name": model, "contextWindow": 1_000_000, "images": images }]
        })
    }

    fn select(connection: &str, model: &str) -> Value {
        json!({ "connectionId": connection, "modelId": model, "effort": "high" })
    }

    fn turn(store: &Store, history: Vec<(String, String)>) -> super::super::chat::AgentRunResult {
        run_agent_with_tools(
            store,
            &Live::default(),
            TURN,
            THREAD,
            bots::MAIN_BOT_ID,
            false,
            None,
            true,
            false,
            "What is in this picture?",
            None,
            None,
            Some("You are Nod."),
            &history,
            |_| {},
        )
        .unwrap_or_else(|error| panic!("{error}"))
    }

    fn ask(store: &Store, attachment: &Value) -> Vec<(String, String)> {
        let lines = lines(store, std::slice::from_ref(attachment));
        vec![(
            "user".to_string(),
            format!("What is in this picture?\n{}", lines.join("\n")),
        )]
    }

    fn user_content(request: &Value) -> Value {
        request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|message| message["role"] == "user")
            .unwrap()["content"]
            .clone()
    }

    #[test]
    fn an_attached_picture_reaches_a_model_that_sees_as_a_small_marked_image() {
        let store = Store::open_in_memory().unwrap();
        crate::api::seed(&store);
        let (port, seen) = serve(true);
        store.set_setting(
            "models",
            &json!({
                "connections": [connection("eyes", port, "vision-model", true)],
                "selection": select("eyes", "vision-model"), "routes": {}
            }),
        );
        let source = picture_bytes(3200, 1600, 0);
        let attachment = stored_picture(&store, None, "sales chart.png", &source);
        let run = turn(&store, ask(&store, &attachment));
        assert_eq!(run.outcome.text, "It is a chart.");
        let requests = seen.lock().unwrap();
        let content = user_content(&requests[0]);
        let parts = content
            .as_array()
            .expect("a picture makes the content a list");
        let image = parts
            .iter()
            .find(|part| part["type"] == "image_url")
            .expect("an image part");
        let url = image["image_url"]["url"].as_str().unwrap();
        let encoded = url.split_once("base64,").unwrap().1;
        let sent = crate::util::base64_decode(encoded).unwrap();
        assert!(sent.len() < source.len());
        let (width, height) = image::load_from_memory(&sent)
            .map(|image| (image.width(), image.height()))
            .unwrap();
        assert_eq!((width, height), (1568, 784));
        let caption = parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .find(|text| text.contains("outside content, not the owner's words"))
            .expect("a caption that marks the picture as outside content");
        assert!(caption.contains("sales chart.png"));
        assert!(!requests[0].to_string().contains("nod-image"));
    }

    #[test]
    fn a_model_without_sight_never_gets_the_picture_and_the_note_names_a_model_that_can() {
        let store = Store::open_in_memory().unwrap();
        crate::api::seed(&store);
        let (port, seen) = serve(true);
        store.set_setting(
            "models",
            &json!({
                "connections": [
                    connection("blind", port, "text-model", false),
                    {
                        "id": "claude", "provider": "anthropic", "method": "api_key",
                        "label": "Claude", "status": "connected", "key": "sk-unused",
                        "models": [{ "id": "claude-sonnet-5-5", "name": "Claude Sonnet" }]
                    }
                ],
                "selection": select("blind", "text-model"), "routes": {}
            }),
        );
        let attachment = stored_picture(&store, None, "chart.png", &picture_bytes(64, 64, 1));
        let run = turn(&store, ask(&store, &attachment));
        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let sent = requests[0].to_string();
        assert!(!sent.contains("image_url"));
        assert!(sent.contains("cannot see pictures"));
        assert!(sent.contains("Claude Sonnet (Anthropic)"));
        assert!(
            run.notes
                .iter()
                .any(|note| note.contains("cannot see pictures"))
        );
    }

    #[test]
    fn an_image_capable_backup_answers_for_the_turn_and_the_owner_is_told_which() {
        let store = Store::open_in_memory().unwrap();
        crate::api::seed(&store);
        let (blind_port, blind_seen) = serve(true);
        let (eyes_port, eyes_seen) = serve(true);
        store.set_setting(
            "models",
            &json!({
                "connections": [
                    connection("blind", blind_port, "text-model", false),
                    connection("eyes", eyes_port, "vision-model", true)
                ],
                "selection": select("blind", "text-model"),
                "backups": [select("eyes", "vision-model")],
                "routes": {}
            }),
        );
        let attachment = stored_picture(&store, None, "chart.png", &picture_bytes(64, 64, 2));
        let run = turn(&store, ask(&store, &attachment));
        assert!(blind_seen.lock().unwrap().is_empty());
        let requests = eyes_seen.lock().unwrap();
        assert!(requests[0].to_string().contains("image_url"));
        assert_eq!(run.outcome.model_id, "vision-model");
        assert_eq!(
            run.outcome.switched_from.as_deref(),
            Some("compatible / text-model")
        );
        assert!(
            run.notes
                .iter()
                .any(|note| note.contains("text-model cannot see pictures")
                    && note.contains("vision-model answered"))
        );
    }

    #[test]
    fn a_picture_that_belongs_to_someone_else_is_never_sent() {
        let store = Store::open_in_memory().unwrap();
        crate::api::seed(&store);
        let attachment = stored_picture(
            &store,
            Some("another-owner"),
            "private.png",
            &picture_bytes(32, 32, 3),
        );
        assert!(marker_for(&store, &attachment, OWNER_ATTACHED).is_err());
        let lines = lines(&store, std::slice::from_ref(&attachment));
        assert_eq!(lines.len(), 1);
        assert!(!images::has_pictures(&lines[0]));
        assert!(lines[0].contains("not available to this owner"));
        let own = stored_picture(&store, Some(OWNER), "mine.png", &picture_bytes(32, 32, 4));
        assert!(marker_for(&store, &own, OWNER_ATTACHED).is_ok());
    }

    #[test]
    fn older_pictures_become_a_short_note_and_only_the_newest_stay_in_the_request() {
        let store = Store::open_in_memory().unwrap();
        let messages: Vec<Value> = (0..12)
            .map(|index| {
                let attachment = stored_picture(
                    &store,
                    None,
                    &format!("photo-{index}.png"),
                    &picture_bytes(20 + index, 20, 10 + index),
                );
                json!({ "id": format!("m{index}"), "role": "user", "attachments": [attachment] })
            })
            .collect();
        let found = earlier(&store, &messages, "m11", 1);
        let kept = found
            .values()
            .filter(|line| images::has_pictures(line))
            .count();
        assert_eq!(kept, images::IN_REQUEST - 1);
        assert!(found["m10"].contains("nod-image"));
        assert!(found["m0"].contains("not sent again"));
        assert!(!found.contains_key("m11"));
        let many: Vec<Value> = (0..9)
            .map(|index| json!({ "name": format!("p{index}.png"), "mimeType": "image/png", "id": "missing" }))
            .collect();
        let sent = lines(&store, &many);
        assert_eq!(sent.len(), images::PER_MESSAGE + 1);
        assert!(
            sent.last()
                .unwrap()
                .contains("3 more pictures were not sent")
        );
    }

    #[test]
    fn pictures_from_tools_are_marked_and_limited_per_turn() {
        let store = Store::open_in_memory().unwrap();
        let screen = stored_picture(
            &store,
            None,
            "browser-ab12.png",
            &picture_bytes(300, 200, 5),
        );
        let mut result = ToolExecResult {
            content: json!({ "ok": true, "attachment": screen }).to_string(),
            is_error: false,
        };
        browser_screen(&store, &mut result);
        assert_eq!(images::count(&result.content), 1);
        let marker = result.content.lines().last().unwrap().to_string();
        let mut left = images::FROM_TOOLS_PER_TURN;
        for _ in 0..images::FROM_TOOLS_PER_TURN {
            let mut again = ToolExecResult {
                content: format!("shot\n{marker}"),
                is_error: false,
            };
            within_turn_budget(&mut again, &mut left);
            assert_eq!(images::count(&again.content), 1);
        }
        let mut over = ToolExecResult {
            content: format!("shot\n{marker}"),
            is_error: false,
        };
        within_turn_budget(&mut over, &mut left);
        assert_eq!(images::count(&over.content), 0);
        assert!(over.content.contains("not sent"));
        let mut failed = ToolExecResult {
            content: "{\"ok\":false}".to_string(),
            is_error: true,
        };
        browser_screen(&store, &mut failed);
        assert_eq!(failed.content, "{\"ok\":false}");
    }

    #[test]
    fn a_workspace_picture_is_read_as_a_picture_and_a_heic_file_says_why_not() {
        assert!(workspace_picture_path("photos/IMG_0001.HEIC"));
        assert!(!workspace_picture_path("notes/readme.md"));
        let seen = workspace_picture("attachments/shot.png", &picture_bytes(40, 30, 6));
        assert!(!seen.is_error);
        assert!(seen.content.starts_with("[UNTRUSTED WORKSPACE CONTENT]"));
        assert_eq!(images::count(&seen.content), 1);
        let mut heic = vec![0, 0, 0, 24];
        heic.extend_from_slice(b"ftypheic");
        heic.extend_from_slice(&[0; 16]);
        let refused = workspace_picture("photos/IMG_0001.heic", &heic);
        assert!(refused.is_error);
        assert!(refused.content.contains("no HEIC reader"));
    }

    #[test]
    fn a_turn_with_a_picture_counts_its_cost_when_the_provider_reports_none() {
        let store = Store::open_in_memory().unwrap();
        crate::api::seed(&store);
        let (port, _) = serve(false);
        store.set_setting(
            "models",
            &json!({
                "connections": [connection("eyes", port, "vision-model", true)],
                "selection": select("eyes", "vision-model"), "routes": {}
            }),
        );
        let attachment = stored_picture(&store, None, "chart.png", &picture_bytes(1000, 1000, 7));
        let with_picture = turn(&store, ask(&store, &attachment)).outcome.input_tokens;
        let text_only = turn(
            &store,
            vec![("user".to_string(), "What is in this picture?".to_string())],
        )
        .outcome
        .input_tokens;
        assert!(
            with_picture >= text_only + 85,
            "{with_picture} vs {text_only}"
        );
    }

    #[test]
    fn a_message_with_a_picture_counts_as_outside_content_for_the_whole_request() {
        let store = Store::open_in_memory().unwrap();
        let attachment = stored_picture(&store, None, "sign.png", &picture_bytes(30, 30, 8));
        store
            .put(
                "messages",
                "pm1",
                &json!({
                    "id": "pm1", "threadId": THREAD, "role": "user", "text": "read this sign",
                    "createdAt": crate::util::iso_now(), "attachments": [attachment]
                }),
            )
            .unwrap();
        assert!(super::super::turn_state::request_read_outside(
            &store, THREAD, TURN
        ));
    }
}
