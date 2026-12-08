use super::{Ctx, Reply, preferences_state};
use serde_json::{Value, json};

const PREVIEWS: &[(&str, &str)] = &[
    (
        "en",
        "Hello, I'm nod. Here's how I sound. What would you like to work on?",
    ),
    (
        "pt",
        "Olá, sou o nod. Esta é a minha voz. Em que posso ajudar?",
    ),
    (
        "es",
        "Hola, soy nod. Así suena mi voz. ¿En qué puedo ayudarte?",
    ),
    (
        "fr",
        "Bonjour, je suis nod. Voici ma voix. Comment puis-je vous aider ?",
    ),
    (
        "de",
        "Hallo, ich bin nod. So klingt meine Stimme. Wobei kann ich helfen?",
    ),
    (
        "it",
        "Ciao, sono nod. Questa è la mia voce. Come posso aiutarti?",
    ),
    (
        "ja",
        "こんにちは、nodです。これが私の声です。何をお手伝いしましょうか。",
    ),
    ("zh", "你好，我是nod。这是我的声音。有什么我可以帮你的吗？"),
    (
        "hi",
        "नमस्ते, मैं nod हूँ। मेरी आवाज़ ऐसी है। मैं आपकी क्या मदद कर सकता हूँ?",
    ),
    ("ar", "مرحباً، أنا نود. هذا هو صوتي. كيف يمكنني مساعدتك؟"),
    (
        "ko",
        "안녕하세요, 저는 nod입니다. 제 목소리는 이렇습니다. 무엇을 도와드릴까요?",
    ),
    (
        "ru",
        "Здравствуйте, я nod. Так звучит мой голос. Чем я могу помочь?",
    ),
];

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    match (ctx.method, ctx.path) {
        ("GET", "/api/speech") => Some(view(ctx)),
        ("POST", "/api/speech/prepare") => Some(prepare(ctx)),
        ("POST", "/api/speech/voices/refresh") => Some(refresh(ctx)),
        ("POST", "/api/speech/preview") => Some(preview(ctx)),
        _ => None,
    }
}

fn build_view(ctx: &Ctx, force_refresh: bool) -> Reply {
    let prefs = preferences_state(ctx.store);
    let speech_voice = prefs.get("speechVoice").cloned().unwrap_or(Value::Null);
    let speech_reply = prefs
        .get("speechReply")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    let (voices, voices_error) = crate::speech::voices_for(ctx.store, force_refresh);
    let configured = !voices.is_empty();
    let cloud_stt = crate::speech::cloud_transcription_configured(ctx.store);
    let transcription = crate::speech::transcription_configured(ctx.store);
    let mut body = json!({
        "transcription": transcription,
        "synthesis": configured,
        "voices": voices,
        "speechVoice": speech_voice,
        "speechReply": speech_reply,
        "local": { "state": "not_downloaded" },
        "localInput": crate::speech_local::status()
    });
    if !cloud_stt {
        body["transcriptionFormat"] = json!("wav");
    }
    if let Some(default_voice) = crate::speech::default_voice_for(
        ctx.store,
        body["voices"].as_array().map(Vec::as_slice).unwrap_or(&[]),
    ) {
        body["defaultVoice"] = json!(default_voice);
    }
    if let Some(error) = voices_error {
        body["voicesError"] = json!(error);
    }
    Reply::ok(body)
}

fn view(ctx: &Ctx) -> Reply {
    build_view(ctx, false)
}

fn prepare(ctx: &Ctx) -> Reply {
    if !ctx.body.is_null() {
        let Some(body) = ctx.body.as_object() else {
            return Reply::error(400, "Check the supplied values.");
        };
        if body.keys().any(|key| key != "locale" && key != "inputOnly") {
            return Reply::error(400, "Check the supplied values.");
        }
        if let Some(locale) = body.get("locale")
            && locale
                .as_str()
                .is_none_or(|value| value.chars().count() > 35)
        {
            return Reply::error(400, "Check the supplied values.");
        }
        if let Some(input_only) = body.get("inputOnly")
            && !input_only.is_boolean()
        {
            return Reply::error(400, "Check the supplied values.");
        }
    }
    let input_only = ctx
        .body
        .get("inputOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let result = if input_only {
        crate::speech::prepare_input(ctx.store)
    } else {
        crate::speech::prepare_all(ctx.store)
    };
    match result {
        Ok(payload) => Reply::ok(payload),
        Err(error) => Reply::json(502, json!({ "error": error, "retryable": true })),
    }
}

fn refresh(ctx: &Ctx) -> Reply {
    if !ctx.body.is_null() && !ctx.body.as_object().is_some_and(|body| body.is_empty()) {
        return Reply::error(400, "Check the supplied values.");
    }
    build_view(ctx, true)
}

fn preview(ctx: &Ctx) -> Reply {
    let Some(body) = ctx.body.as_object() else {
        return Reply::error(400, "Check the supplied values.");
    };
    if body.keys().any(|key| key != "voice" && key != "locale") {
        return Reply::error(400, "Check the supplied values.");
    }
    let Some(voice) = body.get("voice") else {
        return Reply::error(400, "Check the supplied values.");
    };
    if !voice.is_null()
        && voice
            .as_str()
            .is_none_or(|value| value.chars().count() > 128)
    {
        return Reply::error(400, "Check the supplied values.");
    }
    let locale = body
        .get("locale")
        .and_then(Value::as_str)
        .filter(|value| value.chars().count() <= 35);
    if body.get("locale").is_some() && locale.is_none() {
        return Reply::error(400, "Check the supplied values.");
    }
    let (voices, _) = crate::speech::voices_for(ctx.store, false);
    if voices.is_empty() {
        return Reply::error(400, "Choose an available voice.");
    }
    let default_choice = crate::speech::default_voice_for(ctx.store, &voices)
        .unwrap_or_else(|| "openai:coral".to_string());
    let chosen = voice
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or(default_choice);
    let language = locale
        .unwrap_or("en")
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    let preview_text = PREVIEWS
        .iter()
        .find(|(code, _)| *code == language)
        .map(|(_, value)| *value)
        .unwrap_or(PREVIEWS[0].1);
    match crate::speech::synthesize(ctx.store, preview_text, &chosen) {
        Ok((bytes, mime)) => Reply::bytes(200, bytes, mime.to_string()),
        Err(error) => Reply::error(502, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tiny_http::{Header, Response, Server};

    fn call(
        store: &Arc<Store>,
        live: &Arc<Live>,
        runtime: &Arc<RuntimeManager>,
        method: &str,
        path: &str,
        body: Value,
    ) -> Reply {
        let query = HashMap::new();
        let ctx = Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live,
            runtime,
            owner: crate::api::OWNER,
        };
        handle(&ctx).expect("handled")
    }

    #[test]
    fn speech_preview_calls_the_configured_openai_connection() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            assert!(body.contains("\"voice\":\"nova\""), "{body}");
            assert!(body.contains("\"model\":\"gpt-4o-mini-tts\""), "{body}");
            let mut response =
                Response::from_data(vec![0xff, 0xfb, 0x90, 0x64]).with_status_code(200);
            response.add_header(Header::from_bytes("Content-Type", "audio/mpeg").unwrap());
            let _ = request.respond(response);
        });

        let store = Arc::new(Store::open_in_memory().unwrap());
        crate::api::seed(&store);
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "c",
                    "provider": "openai",
                    "url": format!("http://127.0.0.1:{port}/v1"),
                    "key": "sk-test",
                    "status": "connected",
                    "models": []
                }],
                "selection": null,
                "routes": {},
                "backups": [],
                "light": null
            }),
        );
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));

        let view = call(&store, &live, &runtime, "GET", "/api/speech", Value::Null);
        assert_eq!(view.status, 200, "{:?}", view.body);
        assert_eq!(view.body["synthesis"], json!(true));
        assert!(!view.body["voices"].as_array().unwrap().is_empty());
        assert_eq!(view.body["defaultVoice"], json!("openai:coral"));

        let preview = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/speech/preview",
            json!({ "voice": "openai:nova", "locale": "en-US" }),
        );
        assert_eq!(preview.status, 200, "{:?}", preview.body);
        let (bytes, mime) = preview.raw.expect("audio");
        assert_eq!(mime, "audio/mpeg");
        assert_eq!(bytes, vec![0xff, 0xfb, 0x90, 0x64]);

        let prepare = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/speech/prepare",
            json!({ "inputOnly": true }),
        );
        assert_eq!(prepare.status, 200, "{:?}", prepare.body);
        assert_eq!(prepare.body["transcription"], json!(true));

        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let audio_handle = std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            assert!(body.contains("whisper-1"), "{body}");
            let mut response = Response::from_string("{\"text\":\"hello from audio\"}");
            response.add_header(Header::from_bytes("Content-Type", "application/json").unwrap());
            let _ = request.respond(response);
        });
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "c",
                    "provider": "openai",
                    "url": format!("http://127.0.0.1:{port}/v1"),
                    "key": "sk-test",
                    "status": "connected",
                    "models": []
                }],
                "selection": null,
                "routes": {},
                "backups": [],
                "light": null
            }),
        );
        let audio = crate::speech::transcribe(&store, b"audio-bytes", "audio/wav", "a.wav");
        handle.join().unwrap();
        audio_handle.join().unwrap();
        assert_eq!(audio.unwrap(), "hello from audio");
    }

    #[test]
    fn openai_stt_skips_subscription_connections_and_sends_extension_filename() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            assert!(body.contains("filename=\"clip.webm\""), "{body}");
            assert!(!body.contains("Bearer oauth-sub"), "{body}");
            let mut response = Response::from_string("{\"text\":\"api key transcript\"}");
            response.add_header(Header::from_bytes("Content-Type", "application/json").unwrap());
            let _ = request.respond(response);
        });

        let store = Arc::new(Store::open_in_memory().unwrap());
        crate::api::seed(&store);
        store.set_setting(
            "models",
            &json!({
                "connections": [
                    {
                        "id": "sub",
                        "provider": "openai",
                        "method": "subscription",
                        "url": format!("http://127.0.0.1:{port}/v1"),
                        "key": "oauth-sub",
                        "status": "connected",
                        "models": []
                    },
                    {
                        "id": "key",
                        "provider": "openai",
                        "url": format!("http://127.0.0.1:{port}/v1"),
                        "key": "sk-api",
                        "status": "connected",
                        "models": []
                    }
                ],
                "selection": null,
                "routes": {},
                "backups": [],
                "light": null
            }),
        );
        let text =
            crate::speech::transcribe(&store, b"webm-bytes", "audio/webm;codecs=opus", "clip.webm")
                .unwrap();
        handle.join().unwrap();
        assert_eq!(text, "api key transcript");
    }

    #[test]
    fn openrouter_and_elevenlabs_speech_endpoints_work() {
        let or_server = Server::http("127.0.0.1:0").unwrap();
        let or_port = or_server.server_addr().to_ip().unwrap().port();
        let or_handle = std::thread::spawn(move || {
            let mut req1 = or_server.recv().unwrap();
            let mut b1 = String::new();
            let _ = req1.as_reader().read_to_string(&mut b1);
            assert!(req1.url().ends_with("/audio/transcriptions"));
            assert!(b1.contains("openai/gpt-transcribe"), "{b1}");
            let mut r1 = Response::from_string("{\"text\":\"openrouter words\"}");
            r1.add_header(Header::from_bytes("Content-Type", "application/json").unwrap());
            let _ = req1.respond(r1);

            let mut req2 = or_server.recv().unwrap();
            let mut b2 = String::new();
            let _ = req2.as_reader().read_to_string(&mut b2);
            assert!(b2.contains("hexgrad/kokoro-82m"), "{b2}");
            assert!(b2.contains("\"voice\":\"af_heart\""), "{b2}");
            let mut r2 = Response::from_data(vec![1, 2, 3, 4]).with_status_code(200);
            r2.add_header(Header::from_bytes("Content-Type", "audio/mpeg").unwrap());
            let _ = req2.respond(r2);
        });

        let store = Arc::new(Store::open_in_memory().unwrap());
        crate::api::seed(&store);
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "or1",
                    "provider": "openrouter",
                    "url": format!("http://127.0.0.1:{or_port}/api/v1"),
                    "key": "or-key",
                    "status": "connected",
                    "models": []
                }],
                "selection": null,
                "routes": {},
                "backups": [],
                "light": null
            }),
        );
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));
        let stt = crate::speech::transcribe(&store, b"abc", "audio/ogg", "note.ogg").unwrap();
        assert_eq!(stt, "openrouter words");
        let tts = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/speech/preview",
            json!({ "voice": "kokoro:af_heart" }),
        );
        assert_eq!(tts.status, 200);
        or_handle.join().unwrap();

        let el_server = Server::http("127.0.0.1:0").unwrap();
        let el_port = el_server.server_addr().to_ip().unwrap().port();
        let el_handle = std::thread::spawn(move || {
            let req1 = el_server.recv().unwrap();
            assert!(req1.url().contains("/v2/voices"));
            let mut r1 = Response::from_string(
                "{\"voices\":[{\"voice_id\":\"voice123\",\"name\":\"Rachel\",\"labels\":{\"accent\":\"American\"}}]}",
            );
            r1.add_header(Header::from_bytes("Content-Type", "application/json").unwrap());
            let _ = req1.respond(r1);

            let mut req2 = el_server.recv().unwrap();
            let mut b2 = String::new();
            let _ = req2.as_reader().read_to_string(&mut b2);
            assert!(req2.url().contains("/v1/speech-to-text"));
            assert!(b2.contains("scribe_v2"), "{b2}");
            let mut r2 = Response::from_string("{\"text\":\"eleven words\"}");
            r2.add_header(Header::from_bytes("Content-Type", "application/json").unwrap());
            let _ = req2.respond(r2);
        });

        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "el1",
                    "provider": "elevenlabs",
                    "url": format!("http://127.0.0.1:{el_port}"),
                    "key": "el-key",
                    "status": "connected",
                    "models": []
                }],
                "selection": null,
                "routes": {},
                "backups": [],
                "light": null
            }),
        );
        let refreshed = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/speech/voices/refresh",
            json!({}),
        );
        assert_eq!(refreshed.status, 200);
        assert_eq!(
            refreshed.body["voices"][0]["id"],
            json!("elevenlabs-direct:voice123")
        );
        let el_stt = crate::speech::transcribe(&store, b"wav", "audio/wav", "v.wav").unwrap();
        assert_eq!(el_stt, "eleven words");
        el_handle.join().unwrap();
    }

    #[test]
    fn speech_preview_rejects_an_unconfigured_or_invalid_body() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        crate::api::seed(&store);
        let live = Arc::new(Live::default());
        let runtime = Arc::new(RuntimeManager::new(Arc::clone(&live)));
        let unconfigured = call(&store, &live, &runtime, "GET", "/api/speech", Value::Null);
        assert_eq!(unconfigured.body["synthesis"], json!(false));
        assert_eq!(unconfigured.body["voices"], json!([]));
        let preview = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/speech/preview",
            json!({ "voice": null }),
        );
        assert_eq!(preview.status, 400);
        let extra = call(
            &store,
            &live,
            &runtime,
            "POST",
            "/api/speech/preview",
            json!({ "voice": null, "extra": true }),
        );
        assert_eq!(extra.status, 400);
    }
}
