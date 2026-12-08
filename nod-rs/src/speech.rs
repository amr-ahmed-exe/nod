use crate::api::models_internal;
use crate::db::Store;
use serde_json::{Value, json};
use std::time::Duration;

const SYNTHESIS_CHARS: usize = 4096;
const AUDIO_BYTES: usize = 50 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(80);

const VOICES: &[(&str, &str, &str)] = &[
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

struct Provider {
    base_url: String,
    key: String,
}

fn provider(store: &Store) -> Option<Provider> {
    let state = models_internal(store);
    let connections = state.get("connections")?.as_array()?;
    for connection in connections {
        if connection.get("provider").and_then(Value::as_str) != Some("openai") {
            continue;
        }
        if connection.get("status").and_then(Value::as_str) != Some("connected") {
            continue;
        }
        let key = connection.get("key").and_then(Value::as_str).unwrap_or("");
        if key.is_empty() {
            continue;
        }
        let base_url = connection
            .get("url")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("https://api.openai.com/v1")
            .trim_end_matches('/')
            .to_string();
        return Some(Provider {
            base_url,
            key: key.to_string(),
        });
    }
    None
}

pub fn configured(store: &Store) -> bool {
    provider(store).is_some()
}

pub fn transcription_configured(store: &Store) -> bool {
    provider(store).is_some()
}

#[allow(dead_code)]
pub fn transcribe(store: &Store, bytes: &[u8], mime: &str, _name: &str) -> Result<String, String> {
    if bytes.is_empty() || bytes.len() > 25 * 1024 * 1024 || !mime.starts_with("audio/") {
        return Err("The voice message cannot be transcribed.".to_string());
    }
    let Some(provider) = provider(store) else {
        return Err(
            "Set up audio in Settings. Choose free voices or connect a voice service.".to_string(),
        );
    };
    let boundary = format!("nod{}", crate::runtime::storage::random_hex(16));
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let url = format!("{}/audio/transcriptions", provider.base_url);
    let target = crate::runtime::outbound::resolve_and_validate(
        &url,
        crate::runtime::outbound::RequestClass::ModelProvider,
        true,
        true,
    )
    .map_err(|error| format!("The recording could not be transcribed: {error}"))?;
    let agent = target.pinned_agent(Duration::from_secs(10), TIMEOUT);
    let response = agent
        .post(&target.normalized_url)
        .set("Authorization", &format!("Bearer {}", provider.key))
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .send_bytes(&body);
    let response = match response {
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

pub fn voices() -> Vec<Value> {
    VOICES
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

pub fn default_voice() -> &'static str {
    "openai:coral"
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
    let Some(provider) = provider(store) else {
        return Err(
            "Set up audio in Settings. Choose free voices or connect a voice service.".to_string(),
        );
    };
    let id = voice.strip_prefix("openai:").unwrap_or(voice);
    if !VOICES.iter().any(|(name, _, _)| *name == id) {
        return Err("Choose an available voice.".to_string());
    }
    let url = format!("{}/audio/speech", provider.base_url);
    let target = crate::runtime::outbound::resolve_and_validate(
        &url,
        crate::runtime::outbound::RequestClass::ModelProvider,
        true,
        true,
    )
    .map_err(|error| format!("Voice preview failed: {error}"))?;
    let agent = target.pinned_agent(Duration::from_secs(10), TIMEOUT);
    let response = agent
        .post(&target.normalized_url)
        .set("Authorization", &format!("Bearer {}", provider.key))
        .set("Content-Type", "application/json")
        .send_string(
            &json!({
                "model": "gpt-4o-mini-tts",
                "voice": id,
                "input": text,
                "response_format": "mp3"
            })
            .to_string(),
        );
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = crate::runtime::outbound::read_bounded_string(response, 16 * 1024)
                .unwrap_or_default();
            return Err(format!("Voice preview failed ({status}): {body}"));
        }
        Err(error) => return Err(format!("Voice preview failed: {error}")),
    };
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
    Ok((bytes, "audio/mpeg"))
}
