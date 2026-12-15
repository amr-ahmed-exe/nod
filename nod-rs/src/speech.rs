use crate::api::models_internal;
use crate::db::Store;
use crate::util::sha256_hex;
use serde_json::{Value, json};
use std::io::Read;
use std::sync::Mutex;
use std::time::Duration;

const SYNTHESIS_CHARS: usize = 4096;
const AUDIO_BYTES: usize = 50 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(80);
const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
const ELEVENLABS_BASE_URL: &str = "https://api.elevenlabs.io";

const OPENAI_VOICES: &[(&str, &str, &str)] = &[
    ("coral", "Coral", "Warm and friendly"),
    ("marin", "Marin", "Clear and natural"),
    ("cedar", "Cedar", "Calm and grounded"),
    ("sage", "Sage", "Gentle and thoughtful"),
    ("alloy", "Alloy", "Multilingual"),
    ("ash", "Ash", "Multilingual"),
    ("ballad", "Ballad", "Multilingual"),
    ("echo", "Echo", "Multilingual"),
    ("fable", "Fable", "Multilingual"),
    ("nova", "Nova", "Multilingual"),
    ("onyx", "Onyx", "Multilingual"),
    ("shimmer", "Shimmer", "Multilingual"),
    ("verse", "Verse", "Multilingual"),
];

const OPENROUTER_ELEVENLABS_VOICES: &[(&str, &str, &str)] = &[
    ("sarah", "Sarah", "Warm and conversational"),
    ("brian", "Brian", "Deep and reassuring"),
    ("alice", "Alice", "Clear and engaging"),
    ("george", "George", "Warm and expressive"),
];

const KOKORO_VOICES: &[(&str, &str, &str, &str)] = &[
    ("af_heart", "Heart", "American English", "en-US"),
    ("af_bella", "Bella", "American English", "en-US"),
    ("bf_emma", "Emma", "British English", "en-GB"),
    ("bm_george", "George", "British English", "en-GB"),
    ("pf_dora", "Dora", "Brazilian Portuguese", "pt-BR"),
    ("pm_alex", "Alex", "Brazilian Portuguese", "pt-BR"),
    ("ef_dora", "Dora", "Spanish", "es"),
    ("em_alex", "Alex", "Spanish", "es"),
    ("ff_siwis", "Siwis", "French", "fr-FR"),
    ("hf_alpha", "Alpha", "Hindi", "hi-IN"),
    ("hm_omega", "Omega", "Hindi", "hi-IN"),
    ("if_sara", "Sara", "Italian", "it-IT"),
    ("im_nicola", "Nicola", "Italian", "it-IT"),
    ("jf_alpha", "Alpha", "Japanese", "ja-JP"),
    ("jm_kumo", "Kumo", "Japanese", "ja-JP"),
    ("zf_xiaobei", "Xiaobei", "Mandarin Chinese", "zh-CN"),
    ("zm_yunxi", "Yunxi", "Mandarin Chinese", "zh-CN"),
];

static ELEVENLABS_CATALOG: Mutex<Option<(String, Vec<Value>)>> = Mutex::new(None);

#[derive(Clone)]
struct Connection {
    base_url: String,
    key: String,
}

fn find_connection(store: &Store, provider_name: &str, default_base: &str) -> Option<Connection> {
    let state = models_internal(store);
    let connections = state.get("connections")?.as_array()?;
    for connection in connections {
        if connection.get("provider").and_then(Value::as_str) != Some(provider_name) {
            continue;
        }
        if connection.get("status").and_then(Value::as_str) != Some("connected") {
            continue;
        }
        if connection.get("method").and_then(Value::as_str) == Some("subscription") {
            continue;
        }
        let key = connection
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if key.is_empty() {
            continue;
        }
        let custom = connection
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let base_url = if let Some(url) = custom {
            url.trim_end_matches('/').to_string()
        } else if provider_name == "openai"
            && connection.get("region").and_then(Value::as_str) == Some("eu")
        {
            "https://eu.api.openai.com/v1".to_string()
        } else {
            default_base.trim_end_matches('/').to_string()
        };
        return Some(Connection {
            base_url,
            key: key.to_string(),
        });
    }
    None
}

fn openai_connection(store: &Store) -> Option<Connection> {
    find_connection(store, "openai", "https://api.openai.com/v1")
}

fn openrouter_connection(store: &Store) -> Option<Connection> {
    find_connection(store, "openrouter", OPENROUTER_BASE_URL)
}

fn elevenlabs_connection(store: &Store) -> Option<Connection> {
    find_connection(store, "elevenlabs", ELEVENLABS_BASE_URL)
}

pub fn cloud_transcription_configured(store: &Store) -> bool {
    openai_connection(store).is_some()
        || elevenlabs_connection(store).is_some()
        || openrouter_connection(store).is_some()
}

pub fn configured(store: &Store) -> bool {
    openai_connection(store).is_some()
        || openrouter_connection(store).is_some()
        || elevenlabs_connection(store).is_some()
}

pub fn transcription_configured(store: &Store) -> bool {
    cloud_transcription_configured(store) || crate::speech_local::is_ready()
}

pub fn prepare_input(store: &Store) -> Result<Value, String> {
    if cloud_transcription_configured(store) {
        return Ok(json!({ "transcription": true }));
    }
    crate::speech_local::prepare()?;
    Ok(json!({
        "transcription": true,
        "transcriptionFormat": "wav",
        "localInput": crate::speech_local::status()
    }))
}

pub fn prepare_all(_store: &Store) -> Result<Value, String> {
    crate::speech_local::prepare()?;
    Ok(json!({
        "transcription": true,
        "transcriptionFormat": "wav",
        "localInput": crate::speech_local::status()
    }))
}

fn clean_audio_mime(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase()
}

fn audio_extension_for(base_mime: &str, name: &str) -> &'static str {
    let lower_name = name.trim().to_ascii_lowercase();
    for (suffix, ext) in [
        (".wav", "wav"),
        (".webm", "webm"),
        (".ogg", "ogg"),
        (".oga", "ogg"),
        (".mp3", "mp3"),
        (".m4a", "m4a"),
        (".mp4", "mp4"),
        (".flac", "flac"),
    ] {
        if lower_name.ends_with(suffix) {
            return ext;
        }
    }
    match base_mime {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/ogg" => "ogg",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" | "audio/aac" => "m4a",
        "audio/flac" | "audio/x-flac" => "flac",
        _ => "webm",
    }
}

fn safe_upload_filename(base_mime: &str, name: &str) -> String {
    let ext = audio_extension_for(base_mime, name);
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name).trim();
    let sanitized: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    let stem = if sanitized.is_empty() {
        "recording"
    } else {
        sanitized.as_str()
    };
    format!("{stem}.{ext}")
}

fn post_multipart_transcription(
    url: &str,
    auth_header: (&str, String),
    extra_headers: &[(&str, &str)],
    fields: &[(&str, &str)],
    file_name: &str,
    base_mime: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let boundary = format!("nod{}", crate::runtime::storage::random_hex(16));
    let mut body = Vec::new();
    for (k, v) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: {base_mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let target = crate::runtime::outbound::resolve_and_validate(
        url,
        crate::runtime::outbound::RequestClass::ModelProvider,
        true,
        true,
    )
    .map_err(|error| format!("The recording could not be transcribed: {error}"))?;
    let agent = target.pinned_agent(Duration::from_secs(10), TIMEOUT);
    let mut req = agent
        .post(&target.normalized_url)
        .set(auth_header.0, &auth_header.1)
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        );
    for (name, value) in extra_headers {
        req = req.set(name, value);
    }
    let response = match req.send_bytes(&body) {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let detail = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                .unwrap_or_default();
            return Err(format!(
                "The recording could not be transcribed ({status}): {detail}"
            ));
        }
        Err(error) => return Err(format!("The recording could not be transcribed: {error}")),
    };
    let raw = crate::runtime::outbound::read_bounded_string(response, 4 * 1024 * 1024)
        .map_err(|error| format!("The recording could not be transcribed: {error}"))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|_| "The recording could not be transcribed.".to_string())?;
    let text = parsed
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if text.is_empty() {
        return Err("No speech was detected. Check your microphone and record again.".to_string());
    }
    if text.chars().count() > 100_000 {
        return Err("This voice message is too long. Record a shorter message.".to_string());
    }
    Ok(text.to_string())
}

pub fn transcribe(store: &Store, bytes: &[u8], mime: &str, name: &str) -> Result<String, String> {
    let base_mime = clean_audio_mime(mime);
    if bytes.is_empty() || bytes.len() > 25 * 1024 * 1024 || !base_mime.starts_with("audio/") {
        return Err("The voice message cannot be transcribed.".to_string());
    }
    let upload_name = safe_upload_filename(&base_mime, name);

    if let Some(conn) = openai_connection(store) {
        let url = format!("{}/audio/transcriptions", conn.base_url);
        return post_multipart_transcription(
            &url,
            ("Authorization", format!("Bearer {}", conn.key)),
            &[],
            &[("model", "whisper-1"), ("response_format", "json")],
            &upload_name,
            &base_mime,
            bytes,
        );
    }

    if let Some(conn) = elevenlabs_connection(store) {
        let url = format!("{}/v1/speech-to-text", conn.base_url);
        return post_multipart_transcription(
            &url,
            ("xi-api-key", conn.key),
            &[],
            &[
                ("model_id", "scribe_v2"),
                ("tag_audio_events", "false"),
                ("diarize", "false"),
                ("timestamps_granularity", "none"),
            ],
            &upload_name,
            &base_mime,
            bytes,
        );
    }

    if let Some(conn) = openrouter_connection(store) {
        let url = format!("{}/audio/transcriptions", conn.base_url);
        return post_multipart_transcription(
            &url,
            ("Authorization", format!("Bearer {}", conn.key)),
            &[
                ("HTTP-Referer", "https://github.com/amr-ahmed-exe/nod"),
                ("X-Title", "Nod"),
            ],
            &[
                ("model", "openai/gpt-transcribe"),
                ("response_format", "json"),
            ],
            &upload_name,
            &base_mime,
            bytes,
        );
    }

    let is_wav = matches!(
        base_mime.as_str(),
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave"
    ) || upload_name.ends_with(".wav");

    if !crate::speech_local::is_ready() {
        if cfg!(test) {
            return Err(
                "Set up audio in Settings. Choose free voices or connect a voice service."
                    .to_string(),
            );
        }
        crate::speech_local::prepare()?;
    }
    if !is_wav {
        return Err(
            "On-device transcription expects a WAV recording. Try recording again.".to_string(),
        );
    }
    crate::speech_local::transcribe_wav(bytes)
}

pub fn check_elevenlabs_key(key: &str) -> Result<(), String> {
    let connection = Connection {
        base_url: ELEVENLABS_BASE_URL.to_string(),
        key: key.to_string(),
    };
    fetch_elevenlabs_voices(&connection, true).map(|_| ())
}

fn fetch_elevenlabs_voices(conn: &Connection, force_refresh: bool) -> Result<Vec<Value>, String> {
    let key_digest = sha256_hex(format!("{}|{}", conn.base_url, conn.key).as_bytes());
    if !force_refresh
        && let Ok(guard) = ELEVENLABS_CATALOG.lock()
        && let Some((cached_hash, voices)) = guard.as_ref()
        && *cached_hash == key_digest
    {
        return Ok(voices.clone());
    }

    let url = format!("{}/v2/voices?page_size=100", conn.base_url);
    let target = crate::runtime::outbound::resolve_and_validate(
        &url,
        crate::runtime::outbound::RequestClass::ModelProvider,
        true,
        true,
    )
    .map_err(|err| format!("Could not load ElevenLabs voices: {err}"))?;
    let agent = target.pinned_agent(Duration::from_secs(10), TIMEOUT);
    let response = match agent
        .get(&target.normalized_url)
        .set("xi-api-key", &conn.key)
        .call()
    {
        Ok(res) => res,
        Err(ureq::Error::Status(status, res)) => {
            let detail =
                crate::runtime::outbound::read_bounded_string(res, 8 * 1024).unwrap_or_default();
            return Err(format!(
                "Could not load ElevenLabs voices ({status}): {detail}"
            ));
        }
        Err(err) => return Err(format!("Could not load ElevenLabs voices: {err}")),
    };
    let raw = crate::runtime::outbound::read_bounded_string(response, 4 * 1024 * 1024)
        .map_err(|err| format!("Could not read ElevenLabs voices: {err}"))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|_| "ElevenLabs returned an invalid voice catalog.".to_string())?;
    let entries = parsed
        .get("voices")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(id) = entry.get("voice_id").and_then(Value::as_str) else {
            continue;
        };
        if !valid_elevenlabs_id(id) {
            continue;
        }
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .trim();
        let desc = entry
            .get("labels")
            .and_then(|l| l.get("accent").or_else(|| l.get("description")))
            .and_then(Value::as_str)
            .or_else(|| entry.get("description").and_then(Value::as_str))
            .unwrap_or("Natural voice")
            .trim();
        let short_desc: String = desc.chars().take(80).collect();
        out.push(json!({
            "id": format!("elevenlabs-direct:{id}"),
            "name": name,
            "description": short_desc,
            "engine": "ElevenLabs",
            "source": "elevenlabs"
        }));
    }
    if let Ok(mut guard) = ELEVENLABS_CATALOG.lock() {
        *guard = Some((key_digest, out.clone()));
    }
    Ok(out)
}

fn valid_elevenlabs_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn openai_voices() -> Vec<Value> {
    OPENAI_VOICES
        .iter()
        .map(|(id, name, description)| {
            json!({
                "id": format!("openai:{id}"),
                "name": name,
                "description": description,
                "engine": "OpenAI",
                "source": "openai"
            })
        })
        .collect()
}

pub fn openrouter_voices() -> Vec<Value> {
    let mut out = Vec::with_capacity(OPENROUTER_ELEVENLABS_VOICES.len() + KOKORO_VOICES.len());
    for (id, name, description) in OPENROUTER_ELEVENLABS_VOICES {
        out.push(json!({
            "id": format!("elevenlabs:{id}"),
            "name": name,
            "description": description,
            "engine": "ElevenLabs",
            "source": "openrouter"
        }));
    }
    for (id, name, description, language) in KOKORO_VOICES {
        out.push(json!({
            "id": format!("kokoro:{id}"),
            "name": name,
            "description": description,
            "engine": "Kokoro",
            "language": language,
            "source": "openrouter"
        }));
    }
    out
}

pub fn voices_for(store: &Store, force_refresh: bool) -> (Vec<Value>, Option<String>) {
    let mut out = Vec::new();
    let mut err_msg: Option<String> = None;

    if let Some(conn) = elevenlabs_connection(store) {
        match fetch_elevenlabs_voices(&conn, force_refresh) {
            Ok(items) => out.extend(items),
            Err(err) => err_msg = Some(err),
        }
    }
    if openrouter_connection(store).is_some() {
        out.extend(openrouter_voices());
    }
    if openai_connection(store).is_some() {
        out.extend(openai_voices());
    }
    (out, err_msg)
}

pub fn default_voice_for(store: &Store, voices: &[Value]) -> Option<String> {
    if voices.is_empty() {
        return None;
    }
    if elevenlabs_connection(store).is_some()
        && let Some(first) = voices.iter().find(|v| {
            v.get("id")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("elevenlabs-direct:"))
        })
    {
        return first.get("id").and_then(Value::as_str).map(str::to_string);
    }
    if openrouter_connection(store).is_some()
        && voices
            .iter()
            .any(|v| v.get("id").and_then(Value::as_str) == Some("elevenlabs:sarah"))
    {
        return Some("elevenlabs:sarah".to_string());
    }
    if openai_connection(store).is_some()
        && voices
            .iter()
            .any(|v| v.get("id").and_then(Value::as_str) == Some("openai:coral"))
    {
        return Some("openai:coral".to_string());
    }
    voices
        .first()
        .and_then(|v| v.get("id").and_then(Value::as_str))
        .map(str::to_string)
}

fn read_audio_response(response: ureq::Response) -> Result<Vec<u8>, String> {
    let mut reader = response.into_reader();
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut chunk)
            .map_err(|error| format!("Voice preview failed: {error}"))?;
        if read == 0 {
            break;
        }
        if bytes.len() + read > AUDIO_BYTES {
            return Err(
                "Voice preview failed: the voice service returned invalid audio.".to_string(),
            );
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    if bytes.is_empty() {
        return Err("Voice preview failed: the voice service returned invalid audio.".to_string());
    }
    Ok(bytes)
}

pub fn synthesize(
    store: &Store,
    text: &str,
    voice: &str,
) -> Result<(Vec<u8>, &'static str), String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > SYNTHESIS_CHARS {
        return Err("Audio could not be generated. Try again or choose another voice.".to_string());
    }

    if let Some(el_id) = voice.strip_prefix("elevenlabs-direct:") {
        if !valid_elevenlabs_id(el_id) {
            return Err("Choose an available voice.".to_string());
        }
        let Some(conn) = elevenlabs_connection(store) else {
            return Err(
                "Set up audio in Settings. Choose free voices or connect a voice service."
                    .to_string(),
            );
        };
        let url = format!(
            "{}/v1/text-to-speech/{el_id}?output_format=mp3_44100_128",
            conn.base_url
        );
        let target = crate::runtime::outbound::resolve_and_validate(
            &url,
            crate::runtime::outbound::RequestClass::ModelProvider,
            true,
            true,
        )
        .map_err(|error| format!("Voice preview failed: {error}"))?;
        let agent = target.pinned_agent(Duration::from_secs(10), TIMEOUT);
        let response = match agent
            .post(&target.normalized_url)
            .set("xi-api-key", &conn.key)
            .set("Content-Type", "application/json")
            .send_string(
                &json!({
                    "text": text,
                    "model_id": "eleven_v4"
                })
                .to_string(),
            ) {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                let body = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                    .unwrap_or_default();
                return Err(format!("Voice preview failed ({status}): {body}"));
            }
            Err(error) => return Err(format!("Voice preview failed: {error}")),
        };
        return Ok((read_audio_response(response)?, "audio/mpeg"));
    }

    if voice.starts_with("elevenlabs:") || voice.starts_with("kokoro:") {
        let Some(conn) = openrouter_connection(store) else {
            return Err(
                "Set up audio in Settings. Choose free voices or connect a voice service."
                    .to_string(),
            );
        };
        let (model_id, raw_voice) = if let Some(id) = voice.strip_prefix("kokoro:") {
            if !KOKORO_VOICES.iter().any(|(name, _, _, _)| *name == id) {
                return Err("Choose an available voice.".to_string());
            }
            ("hexgrad/kokoro-82m", id)
        } else if let Some(id) = voice.strip_prefix("elevenlabs:") {
            if !OPENROUTER_ELEVENLABS_VOICES
                .iter()
                .any(|(name, _, _)| *name == id)
            {
                return Err("Choose an available voice.".to_string());
            }
            ("elevenlabs/eleven-v4-turbo", id)
        } else {
            return Err("Choose an available voice.".to_string());
        };
        let url = format!("{}/audio/speech", conn.base_url);
        let target = crate::runtime::outbound::resolve_and_validate(
            &url,
            crate::runtime::outbound::RequestClass::ModelProvider,
            true,
            true,
        )
        .map_err(|error| format!("Voice preview failed: {error}"))?;
        let agent = target.pinned_agent(Duration::from_secs(10), TIMEOUT);
        let response = match agent
            .post(&target.normalized_url)
            .set("Authorization", &format!("Bearer {}", conn.key))
            .set("HTTP-Referer", "https://github.com/amr-ahmed-exe/nod")
            .set("X-Title", "Nod")
            .set("Content-Type", "application/json")
            .send_string(
                &json!({
                    "model": model_id,
                    "voice": raw_voice,
                    "input": text,
                    "response_format": "mp3"
                })
                .to_string(),
            ) {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                let body = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                    .unwrap_or_default();
                return Err(format!("Voice preview failed ({status}): {body}"));
            }
            Err(error) => return Err(format!("Voice preview failed: {error}")),
        };
        return Ok((read_audio_response(response)?, "audio/mpeg"));
    }

    let Some(conn) = openai_connection(store) else {
        return Err(
            "Set up audio in Settings. Choose free voices or connect a voice service.".to_string(),
        );
    };
    let id = voice.strip_prefix("openai:").unwrap_or(voice);
    if !OPENAI_VOICES.iter().any(|(name, _, _)| *name == id) {
        return Err("Choose an available voice.".to_string());
    }
    let url = format!("{}/audio/speech", conn.base_url);
    let target = crate::runtime::outbound::resolve_and_validate(
        &url,
        crate::runtime::outbound::RequestClass::ModelProvider,
        true,
        true,
    )
    .map_err(|error| format!("Voice preview failed: {error}"))?;
    let agent = target.pinned_agent(Duration::from_secs(10), TIMEOUT);
    let response = match agent
        .post(&target.normalized_url)
        .set("Authorization", &format!("Bearer {}", conn.key))
        .set("Content-Type", "application/json")
        .send_string(
            &json!({
                "model": "gpt-4o-mini-tts",
                "voice": id,
                "input": text,
                "response_format": "mp3"
            })
            .to_string(),
        ) {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                .unwrap_or_default();
            return Err(format!("Voice preview failed ({status}): {body}"));
        }
        Err(error) => return Err(format!("Voice preview failed: {error}")),
    };
    Ok((read_audio_response(response)?, "audio/mpeg"))
}

pub const NO_VOICE_FOR_LANGUAGE: &str = "The available voices don't speak this reply's language. OpenAI and ElevenLabs voices speak it; connect one in Settings → Voice.";

pub fn reply_language(text: &str) -> Option<&'static str> {
    let (mut arabic, mut cyrillic, mut han, mut kana, mut hangul) = (0usize, 0, 0, 0, 0);
    let (mut hebrew, mut devanagari, mut thai, mut greek, mut latin) = (0usize, 0, 0, 0, 0);
    for ch in text.chars().filter(|ch| ch.is_alphabetic()).take(2000) {
        match ch as u32 {
            0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => arabic += 1,
            0x0400..=0x04FF => cyrillic += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => han += 1,
            0x3040..=0x30FF => kana += 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => hangul += 1,
            0x0590..=0x05FF => hebrew += 1,
            0x0900..=0x097F => devanagari += 1,
            0x0E00..=0x0E7F => thai += 1,
            0x0370..=0x03FF => greek += 1,
            _ if ch.is_ascii_alphabetic() || (0xC0..=0x24F).contains(&(ch as u32)) => latin += 1,
            _ => {}
        }
    }
    let cjk = han + kana + hangul;
    let scripts = [
        (arabic, "ar"),
        (cyrillic, "ru"),
        (
            cjk,
            if kana > 0 {
                "ja"
            } else if hangul > 0 {
                "ko"
            } else {
                "zh"
            },
        ),
        (hebrew, "he"),
        (devanagari, "hi"),
        (thai, "th"),
        (greek, "el"),
    ];
    let total = latin + scripts.iter().map(|(count, _)| count).sum::<usize>();
    if total == 0 {
        return None;
    }
    if let Some((count, code)) = scripts.iter().max_by_key(|(count, _)| *count)
        && *count * 2 >= total
        && *count > 0
    {
        return Some(code);
    }
    let english = [
        "the", "and", "is", "to", "of", "in", "that", "it", "you", "for",
    ];
    let hits = text
        .split(|ch: char| !ch.is_alphabetic())
        .take(400)
        .filter(|word| english.iter().any(|known| word.eq_ignore_ascii_case(known)))
        .count();
    (hits >= 2).then_some("en")
}

fn voice_speaks(voice: &Value, language: &str) -> bool {
    match voice.get("language").and_then(Value::as_str) {
        None => true,
        Some(tag) => tag
            .split(['-', '_'])
            .next()
            .is_some_and(|primary| primary.eq_ignore_ascii_case(language)),
    }
}

pub fn choose_auto_voice(
    voices: &[Value],
    default: Option<String>,
    reply_text: &str,
) -> Result<String, String> {
    let default = default.ok_or_else(|| "No voice is available.".to_string())?;
    let Some(language) = reply_language(reply_text) else {
        return Ok(default);
    };
    let id_of = |voice: &Value| voice.get("id").and_then(Value::as_str).map(str::to_string);
    if voices.iter().any(|voice| {
        id_of(voice).as_deref() == Some(default.as_str()) && voice_speaks(voice, language)
    }) {
        return Ok(default);
    }
    voices
        .iter()
        .find(|voice| voice_speaks(voice, language))
        .and_then(id_of)
        .ok_or_else(|| NO_VOICE_FOR_LANGUAGE.to_string())
}

pub fn synthesize_reply(
    store: &Store,
    reply_text: &str,
    from_audio: bool,
) -> Option<(Vec<u8>, &'static str)> {
    let prefs = crate::api::preferences_state(store);
    let mode = prefs
        .get("speechReply")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    let wants = match mode {
        "always" => true,
        "auto" | "voice" => from_audio,
        _ => false,
    };
    if !wants || !configured(store) {
        return None;
    }
    let (voices, _) = voices_for(store, false);
    let explicit = prefs
        .get("speechVoice")
        .and_then(Value::as_str)
        .filter(|v| {
            !v.is_empty()
                && voices
                    .iter()
                    .any(|item| item.get("id").and_then(Value::as_str) == Some(*v))
        })
        .map(str::to_string);
    let chosen = match explicit {
        Some(voice) => voice,
        None => choose_auto_voice(&voices, default_voice_for(store, &voices), reply_text).ok()?,
    };

    let mut plain = String::new();
    for line in reply_text.lines() {
        let cleaned = line.trim().trim_start_matches(['#', '*', '-', '>', '`']);
        if !cleaned.is_empty() {
            if !plain.is_empty() {
                plain.push(' ');
            }
            plain.push_str(cleaned);
        }
        if plain.chars().count() >= SYNTHESIS_CHARS {
            break;
        }
    }
    let clipped: String = plain.chars().take(SYNTHESIS_CHARS).collect();
    if clipped.trim().is_empty() {
        return None;
    }
    synthesize(store, &clipped, &chosen).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_voice_must_speak_the_reply_language() {
        let kokoro = openrouter_voices()
            .into_iter()
            .filter(|voice| voice["engine"] == "Kokoro")
            .map(|mut voice| {
                voice["language"] = json!("en-US");
                voice
            })
            .collect::<Vec<_>>();
        let first = kokoro[0]["id"].as_str().unwrap().to_string();
        let arabic = "\u{645}\u{631}\u{62d}\u{628}\u{627}\u{60c} \u{643}\u{64a}\u{641} \u{64a}\u{645}\u{643}\u{646}\u{646}\u{64a} \u{645}\u{633}\u{627}\u{639}\u{62f}\u{62a}\u{643} \u{627}\u{644}\u{64a}\u{648}\u{645}\u{61f}";
        assert_eq!(reply_language(arabic), Some("ar"));
        assert_eq!(
            choose_auto_voice(&kokoro, Some(first.clone()), arabic),
            Err(NO_VOICE_FOR_LANGUAGE.to_string())
        );
        let english = "Here is the summary of the meeting, and it is ready.";
        assert_eq!(reply_language(english), Some("en"));
        assert_eq!(
            choose_auto_voice(&kokoro, Some(first.clone()), english),
            Ok(first.clone())
        );
        let mut mixed = kokoro.clone();
        mixed.extend(openai_voices());
        let openai = mixed
            .iter()
            .find(|voice| voice["source"] == "openai")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(choose_auto_voice(&mixed, Some(first), arabic), Ok(openai));
        assert_eq!(
            reply_language(
                "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{30c6}\u{30ad}\u{30b9}\u{30c8}\u{3067}\u{3059}"
            ),
            Some("ja")
        );
        assert_eq!(reply_language("12345 ???"), None);
    }
}
