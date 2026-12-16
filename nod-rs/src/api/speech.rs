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
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::time::Duration;
    use tiny_http::{Header, Response, Server};
    use tungstenite::handshake::server::{Request as UpgradeRequest, Response as UpgradeReply};
    use tungstenite::protocol::CloseFrame;
    use tungstenite::{Message, WebSocket};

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

    const OPENAI_KEY: &str = "sk-synthetic-speech-key";

    fn openai_store(port: u16) -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        crate::api::seed(&store);
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "c",
                    "provider": "openai",
                    "url": format!("http://127.0.0.1:{port}/v1"),
                    "key": OPENAI_KEY,
                    "status": "connected",
                    "models": []
                }],
                "selection": null,
                "routes": {},
                "backups": [],
                "light": null
            }),
        );
        store
    }

    fn listen() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    #[allow(clippy::result_large_err)]
    fn accept_realtime(listener: &TcpListener) -> (WebSocket<TcpStream>, Value) {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept_hdr(
            stream,
            |request: &UpgradeRequest, response: UpgradeReply| {
                assert_eq!(
                    request.uri().to_string(),
                    "/v1/realtime?model=gpt-realtime-2.1-mini"
                );
                assert_eq!(
                    request.headers()["Authorization"],
                    format!("Bearer {OPENAI_KEY}")
                );
                Ok(response)
            },
        )
        .unwrap();
        let sent = serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
        (socket, sent)
    }

    fn send(socket: &mut WebSocket<TcpStream>, event: Value) {
        let _ = socket.send(Message::text(event.to_string()));
    }

    fn delta(samples: &[u8]) -> Value {
        json!({
            "type": "response.output_audio.delta",
            "delta": crate::util::base64_encode(samples)
        })
    }

    fn speak_to(port: u16, timeout: Duration, max_bytes: usize) -> Result<Vec<u8>, String> {
        crate::realtime_speech::speak(&crate::realtime_speech::Request {
            base_url: &format!("http://127.0.0.1:{port}/v1"),
            key: OPENAI_KEY,
            voice: "sage",
            text: "Synthetic text.",
            connect_timeout: timeout,
            timeout,
            max_bytes,
        })
    }

    #[test]
    fn speech_preview_calls_the_configured_openai_connection() {
        let (listener, port) = listen();
        let handle = std::thread::spawn(move || {
            let (mut socket, sent) = accept_realtime(&listener);
            assert_eq!(sent["type"], json!("response.create"));
            let response = &sent["response"];
            assert_eq!(response["output_modalities"], json!(["audio"]));
            assert_eq!(
                response["audio"]["output"],
                json!({ "format": { "type": "audio/pcm", "rate": 24000 }, "voice": "sage" })
            );
            assert!(
                response["instructions"]
                    .as_str()
                    .unwrap()
                    .ends_with(PREVIEWS[0].1)
            );
            send(&mut socket, json!({ "type": "session.created" }));
            send(&mut socket, delta(&[1, 2, 3]));
            send(&mut socket, delta(&[4]));
            send(
                &mut socket,
                json!({ "type": "response.done", "response": { "status": "completed" } }),
            );
        });

        let store = openai_store(port);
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
            json!({ "voice": "openai:sage", "locale": "en-US" }),
        );
        assert_eq!(preview.status, 200, "{:?}", preview.body);
        let (bytes, mime) = preview.raw.expect("audio");
        assert_eq!(mime, "audio/wav");
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(bytes[4..8], 40u32.to_le_bytes());
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(bytes[22..24], 1u16.to_le_bytes());
        assert_eq!(bytes[24..28], 24_000u32.to_le_bytes());
        assert_eq!(bytes[34..36], 16u16.to_le_bytes());
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(bytes[40..44], 4u32.to_le_bytes());
        assert_eq!(bytes[44..], [1, 2, 3, 4]);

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
            assert!(body.contains("\r\n\r\ngpt-transcribe\r\n"), "{body}");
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
    fn openai_speech_keeps_the_reason_for_a_refused_request() {
        let (listener, port) = listen();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            while !received.ends_with(b"\r\n\r\n") {
                let mut byte = [0u8; 1];
                stream.read_exact(&mut byte).unwrap();
                received.push(byte[0]);
            }
            let body = json!({ "error": {
                "message": format!("Incorrect API key provided: {OPENAI_KEY}."),
                "type": "invalid_request_error",
                "code": "invalid_api_key"
            }})
            .to_string();
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            stream.flush().unwrap();
            std::thread::sleep(Duration::from_millis(100));
            stream.write_all(body.as_bytes()).unwrap();

            for event in [
                json!({ "type": "error", "error": {
                    "message": "The model is not available to this project.",
                    "type": "invalid_request_error",
                    "code": "model_not_found"
                }}),
                json!({ "type": "response.done", "response": {
                    "status": "failed",
                    "status_details": { "error": {
                        "message": "You exceeded your current quota.",
                        "type": "insufficient_quota",
                        "code": "insufficient_quota"
                    }}
                }}),
                json!({ "type": "response.done", "response": {
                    "status": "incomplete",
                    "status_details": { "reason": "content_filter" }
                }}),
            ] {
                let (mut socket, _) = accept_realtime(&listener);
                send(&mut socket, delta(&[1, 2]));
                send(&mut socket, event);
            }
            let (mut socket, _) = accept_realtime(&listener);
            let _ = socket.close(Some(CloseFrame {
                code: 3000.into(),
                reason: "session rejected".into(),
            }));
            while socket.read().is_ok() {}
        });
        let store = openai_store(port);
        let speak =
            || crate::speech::synthesize(&store, "Synthetic text.", "openai:sage").unwrap_err();

        let unauthorized = speak();
        assert!(
            unauthorized.contains("(401): Incorrect API key provided"),
            "{unauthorized}"
        );
        assert!(unauthorized.contains("invalid_api_key"), "{unauthorized}");
        assert!(!unauthorized.contains(OPENAI_KEY), "{unauthorized}");
        let missing = speak();
        assert!(
            missing.contains("The model is not available to this project."),
            "{missing}"
        );
        assert!(missing.contains("model_not_found"), "{missing}");
        let quota = speak();
        assert!(
            quota.contains("You exceeded your current quota."),
            "{quota}"
        );
        assert!(speak().contains("incomplete (content_filter)"));
        let closed = speak();
        assert!(closed.contains("(3000): session rejected"), "{closed}");
        handle.join().unwrap();
    }

    #[test]
    fn openai_speech_stops_at_its_size_and_time_limits() {
        let (listener, port) = listen();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            let (mut large, _) = accept_realtime(&listener);
            send(&mut large, delta(&[0; 64]));
            let (mut stalled, _) = accept_realtime(&listener);
            while held.recv_timeout(Duration::from_millis(50)).is_err() {
                send(&mut stalled, delta(&[0; 2]));
            }
        });

        let large = speak_to(port, Duration::from_secs(30), 100).unwrap_err();
        assert!(large.contains("OpenAI returned more than"), "{large}");
        let started = std::time::Instant::now();
        let stalled = speak_to(port, Duration::from_secs(1), 1024 * 1024).unwrap_err();
        assert!(stalled.contains("within 1 seconds"), "{stalled}");
        assert!(started.elapsed() < Duration::from_secs(10));
        release.send(()).unwrap();
        handle.join().unwrap();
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
