use crate::runtime::outbound::{RequestClass, SystemDnsResolver, open_get_with_redirects};
use crate::runtime::storage::RuntimePaths;
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::whisper::{self as m, audio};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const HF_BASE_URL: &str =
    "https://huggingface.co/openai/whisper-base/resolve/e37978b90ca9030d5170a5c07aadb050351a65bb";
const EXPECTED_MODEL_BYTES: u64 = 290_403_936;
const MAX_JSON_BYTES: u64 = 32 * 1024 * 1024;
const MAX_MODEL_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PCM_SECONDS: usize = 600;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const SOT_TOKEN_ID: u32 = 50258;
const LANG_START_ID: usize = 50259;
const LANG_END_ID: usize = 50358;
const TRANSCRIBE_TOKEN_ID: u32 = 50359;
const NOSPEECH_TOKEN_ID: usize = 50362;
const NOTIMESTAMPS_TOKEN_ID: u32 = 50363;
const EOT_TOKEN_ID: u32 = 50257;

#[derive(Clone, Debug, PartialEq)]
enum DownloadPhase {
    NotDownloaded,
    Downloading(f64),
    Ready,
    Failed(String),
}

struct SharedPrepare {
    phase: DownloadPhase,
    in_flight: bool,
    dir: Option<PathBuf>,
}

struct LoadedWhisper {
    dir: PathBuf,
    model: m::model::Whisper,
    config: m::Config,
    mel_filters: Vec<f32>,
    vocab: Vec<Option<Vec<u8>>>,
    suppress_tokens: Vec<u32>,
}

static PREPARE_STATE: std::sync::LazyLock<(Arc<Mutex<SharedPrepare>>, Arc<Condvar>)> =
    std::sync::LazyLock::new(|| {
        (
            Arc::new(Mutex::new(SharedPrepare {
                phase: DownloadPhase::NotDownloaded,
                in_flight: false,
                dir: None,
            })),
            Arc::new(Condvar::new()),
        )
    });

static MODEL_CACHE: Mutex<Option<LoadedWhisper>> = Mutex::new(None);

pub fn model_dir() -> PathBuf {
    if let Some(custom) = std::env::var_os("NOD_SPEECH_DIR") {
        let path = PathBuf::from(custom);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }
    RuntimePaths::discover()
        .data_dir
        .join("speech")
        .join("whisper-base")
}

pub fn files_ready(dir: &Path) -> bool {
    let config_ok = dir
        .join("config.json")
        .metadata()
        .is_ok_and(|m| m.len() > 10);
    let preproc_ok = dir
        .join("preprocessor_config.json")
        .metadata()
        .is_ok_and(|m| m.len() > 100);
    let tokenizer_ok = dir
        .join("tokenizer.json")
        .metadata()
        .is_ok_and(|m| m.len() > 1000);
    let weights_ok = dir
        .join("model.safetensors")
        .metadata()
        .is_ok_and(|m| m.len() > 128);
    config_ok && preproc_ok && tokenizer_ok && weights_ok
}

pub fn is_ready() -> bool {
    let dir = model_dir();
    files_ready(&dir)
}

pub fn status() -> Value {
    let dir = model_dir();
    if files_ready(&dir) {
        return json!({ "state": "ready" });
    }
    let guard = PREPARE_STATE
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.dir.as_deref() != Some(dir.as_path()) {
        return json!({ "state": "not_downloaded" });
    }
    match &guard.phase {
        DownloadPhase::NotDownloaded => json!({ "state": "not_downloaded" }),
        DownloadPhase::Downloading(progress) => json!({
            "state": "downloading",
            "progress": progress.round().clamp(0.0, 100.0)
        }),
        DownloadPhase::Ready => json!({ "state": "ready" }),
        DownloadPhase::Failed(_) => json!({ "state": "failed" }),
    }
}

pub fn prepare() -> Result<(), String> {
    prepare_from(HF_BASE_URL, &model_dir(), true)
}

pub fn prepare_from(base_url: &str, dir: &Path, enforce_model_size: bool) -> Result<(), String> {
    if files_ready(dir) {
        return Ok(());
    }
    let (lock, cvar) = &*PREPARE_STATE;
    {
        let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while guard.in_flight && guard.dir.as_deref() == Some(dir) {
            guard = cvar
                .wait(guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        if files_ready(dir) {
            guard.phase = DownloadPhase::Ready;
            guard.dir = Some(dir.to_path_buf());
            return Ok(());
        }
        guard.in_flight = true;
        guard.dir = Some(dir.to_path_buf());
        guard.phase = DownloadPhase::Downloading(0.0);
    }

    let result = download_all_files(base_url, dir, enforce_model_size);

    {
        let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.in_flight = false;
        guard.phase = match &result {
            Ok(()) => DownloadPhase::Ready,
            Err(err) => DownloadPhase::Failed(err.clone()),
        };
        cvar.notify_all();
    }
    result
}

fn update_progress(dir: &Path, pct: f64) {
    let mut guard = PREPARE_STATE
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.in_flight && guard.dir.as_deref() == Some(dir) {
        guard.phase = DownloadPhase::Downloading(pct.clamp(0.0, 99.0));
    }
}

fn download_all_files(base_url: &str, dir: &Path, enforce_model_size: bool) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|err| format!("Could not create speech model folder: {err}"))?;
    let base = base_url.trim_end_matches('/');
    let allow_loopback = cfg!(test);

    for (index, file_name) in [
        "config.json",
        "preprocessor_config.json",
        "tokenizer.json",
        "model.safetensors",
    ]
    .into_iter()
    .enumerate()
    {
        let dest = dir.join(file_name);
        if dest.is_file() && fs::metadata(&dest).is_ok_and(|m| m.len() > 0) {
            continue;
        }
        let url = format!("{base}/{file_name}");
        let is_weights = file_name == "model.safetensors";
        let max_bytes = if is_weights {
            MAX_MODEL_BYTES
        } else {
            MAX_JSON_BYTES
        };
        let expected_exact = if is_weights && enforce_model_size {
            Some(EXPECTED_MODEL_BYTES)
        } else {
            None
        };
        download_single_file(
            &url,
            &dest,
            dir,
            allow_loopback,
            max_bytes,
            expected_exact,
            index,
        )?;
    }

    if !files_ready(dir) {
        return Err("Downloaded voice model files are incomplete.".to_string());
    }
    Ok(())
}

fn download_single_file(
    url: &str,
    dest: &Path,
    dir: &Path,
    allow_loopback: bool,
    max_bytes: u64,
    expected_exact: Option<u64>,
    step_index: usize,
) -> Result<(), String> {
    let (_, response) = open_get_with_redirects(
        url,
        RequestClass::UpdateDownload,
        5,
        (Duration::from_secs(15), DOWNLOAD_TIMEOUT),
        &[("User-Agent", "nod-desktop")],
        allow_loopback,
        &SystemDnsResolver,
    )
    .map_err(|err| format!("Could not download offline speech model: {err}"))?;

    let header_len = response
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0);
    if let Some(len) = header_len
        && len > max_bytes
    {
        return Err("The downloaded speech model exceeded the size limit.".to_string());
    }

    let part_path = dest.with_extension("part");
    let _ = fs::remove_file(&part_path);
    let write_res: Result<u64, String> = (|| {
        let mut out = File::create(&part_path)
            .map_err(|err| format!("Could not write speech model file: {err}"))?;
        let mut reader = response.into_reader();
        let mut buf = [0u8; 64 * 1024];
        let mut written: u64 = 0;
        let denom = header_len.or(expected_exact).unwrap_or(1);
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|err| format!("Speech model download interrupted: {err}"))?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > max_bytes {
                return Err("The downloaded speech model exceeded the size limit.".to_string());
            }
            out.write_all(&buf[..n])
                .map_err(|err| format!("Could not write speech model file: {err}"))?;
            if step_index == 3 {
                let pct = 5.0 + 94.0 * ((written as f64) / (denom as f64)).min(1.0);
                update_progress(dir, pct);
            } else {
                update_progress(dir, ((step_index + 1) as f64) * 1.5);
            }
        }
        out.flush()
            .map_err(|err| format!("Could not flush speech model file: {err}"))?;
        Ok(written)
    })();

    let written = match write_res {
        Ok(n) => n,
        Err(err) => {
            let _ = fs::remove_file(&part_path);
            return Err(err);
        }
    };
    if written == 0 {
        let _ = fs::remove_file(&part_path);
        return Err("The downloaded speech model file was empty.".to_string());
    }
    if let Some(expected) = expected_exact
        && written != expected
    {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "Downloaded speech model weights had unexpected size ({written} bytes)."
        ));
    }
    fs::rename(&part_path, dest).map_err(|err| {
        let _ = fs::remove_file(&part_path);
        format!("Could not finalize speech model file: {err}")
    })?;
    Ok(())
}

fn gpt2_unicode_to_byte() -> HashMap<char, u8> {
    let mut table = HashMap::with_capacity(256);
    let mut direct = [false; 256];
    for slot in &mut direct[33..=126] {
        *slot = true;
    }
    for slot in &mut direct[161..=172] {
        *slot = true;
    }
    for slot in &mut direct[174..=255] {
        *slot = true;
    }
    let mut extra = 0u32;
    for (b, &is_direct) in direct.iter().enumerate() {
        let ch = if is_direct {
            char::from(b as u8)
        } else {
            let c = char::from_u32(256 + extra).unwrap_or('\u{FFFD}');
            extra += 1;
            c
        };
        table.insert(ch, b as u8);
    }
    table
}

fn load_vocab_decoder(tokenizer_path: &Path) -> Result<Vec<Option<Vec<u8>>>, String> {
    let raw = fs::read_to_string(tokenizer_path)
        .map_err(|err| format!("Could not read speech tokenizer: {err}"))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|err| format!("Speech tokenizer JSON was invalid: {err}"))?;
    let vocab_obj = parsed
        .get("model")
        .and_then(|m| m.get("vocab"))
        .and_then(Value::as_object)
        .ok_or_else(|| "Speech tokenizer vocabulary is missing.".to_string())?;
    let byte_map = gpt2_unicode_to_byte();
    let max_id = vocab_obj
        .values()
        .filter_map(Value::as_u64)
        .max()
        .unwrap_or(0) as usize;
    let mut vocab = vec![None; max_id + 1];
    for (token, id_val) in vocab_obj {
        let Some(id) = id_val.as_u64().map(|v| v as usize) else {
            continue;
        };
        if id >= vocab.len() {
            continue;
        }
        let mut bytes = Vec::with_capacity(token.len());
        let mut ok = true;
        for ch in token.chars() {
            if let Some(&b) = byte_map.get(&ch) {
                bytes.push(b);
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            vocab[id] = Some(bytes);
        }
    }
    Ok(vocab)
}

fn decode_tokens(vocab: &[Option<Vec<u8>>], tokens: &[u32]) -> String {
    let mut raw = Vec::new();
    for &id in tokens {
        let idx = id as usize;
        if idx >= EOT_TOKEN_ID as usize {
            continue;
        }
        if let Some(Some(bytes)) = vocab.get(idx) {
            raw.extend_from_slice(bytes);
        }
    }
    String::from_utf8_lossy(&raw).trim().to_string()
}

fn parse_mel_filters(path: &Path) -> Result<Vec<f32>, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Could not read audio preprocessor config: {err}"))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|err| format!("Audio preprocessor config was invalid: {err}"))?;
    let rows = parsed
        .get("mel_filters")
        .and_then(Value::as_array)
        .ok_or_else(|| "Audio mel filters are missing.".to_string())?;
    let mut flat = Vec::with_capacity(rows.len() * 201);
    for row in rows {
        let cols = row
            .as_array()
            .ok_or_else(|| "Audio mel filters row was invalid.".to_string())?;
        for col in cols {
            let val = col
                .as_f64()
                .ok_or_else(|| "Audio mel filter weight was invalid.".to_string())?;
            flat.push(val as f32);
        }
    }
    if flat.is_empty() {
        return Err("Audio mel filters are empty.".to_string());
    }
    Ok(flat)
}

fn load_model(dir: &Path) -> Result<LoadedWhisper, String> {
    let config_raw = fs::read_to_string(dir.join("config.json"))
        .map_err(|err| format!("Could not read speech model config: {err}"))?;
    let config: m::Config = serde_json::from_str(&config_raw)
        .map_err(|err| format!("Speech model config was invalid: {err}"))?;
    let mel_filters = parse_mel_filters(&dir.join("preprocessor_config.json"))?;
    let vocab = load_vocab_decoder(&dir.join("tokenizer.json"))?;
    let weights_bytes = fs::read(dir.join("model.safetensors"))
        .map_err(|err| format!("Could not read speech model weights: {err}"))?;
    let vb = VarBuilder::from_buffered_safetensors(weights_bytes, DType::F32, &Device::Cpu)
        .map_err(|err| format!("Could not load speech model weights: {err}"))?;
    let suppress_tokens = config.suppress_tokens.clone();
    let model = m::model::Whisper::load(&vb, config.clone())
        .map_err(|err| format!("Could not initialize speech model: {err}"))?;
    Ok(LoadedWhisper {
        dir: dir.to_path_buf(),
        model,
        config,
        mel_filters,
        vocab,
        suppress_tokens,
    })
}

pub fn decode_wav_to_16k_mono(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("The audio recording is not a valid WAV file.".to_string());
    }
    let mut audio_format: u16 = 0;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_slice: Option<&[u8]> = None;

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;
        let end = pos
            .checked_add(chunk_size)
            .filter(|&e| e <= bytes.len())
            .ok_or_else(|| "The WAV audio recording is truncated.".to_string())?;
        let chunk = &bytes[pos..end];
        if chunk_id == b"fmt " {
            if chunk.len() < 16 {
                return Err("The WAV format header is incomplete.".to_string());
            }
            audio_format = u16::from_le_bytes([chunk[0], chunk[1]]);
            channels = u16::from_le_bytes([chunk[2], chunk[3]]);
            sample_rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            bits_per_sample = u16::from_le_bytes([chunk[14], chunk[15]]);
            if audio_format == 0xFFFE && chunk.len() >= 26 {
                audio_format = u16::from_le_bytes([chunk[24], chunk[25]]);
            }
        } else if chunk_id == b"data" {
            data_slice = Some(chunk);
        }
        let step = chunk_size + (chunk_size & 1);
        pos = pos.saturating_add(step);
    }

    let data = data_slice.ok_or_else(|| "The WAV file contains no audio data.".to_string())?;
    if channels == 0 || channels > 8 || !(8000..=192_000).contains(&sample_rate) {
        return Err("Unsupported WAV channel or sample rate format.".to_string());
    }
    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let frame_bytes = bytes_per_sample.saturating_mul(channels as usize);
    if frame_bytes == 0 || data.is_empty() {
        return Err("No speech was detected. Check your microphone and record again.".to_string());
    }
    let frame_count = data.len() / frame_bytes;
    if frame_count == 0 {
        return Err("No speech was detected. Check your microphone and record again.".to_string());
    }
    if frame_count > (sample_rate as usize) * MAX_PCM_SECONDS {
        return Err("This voice message is too long. Record a shorter message.".to_string());
    }

    let mut mono = Vec::with_capacity(frame_count);
    for frame in 0..frame_count {
        let base = frame * frame_bytes;
        let mut sum = 0.0f32;
        for ch in 0..channels as usize {
            let offset = base + ch * bytes_per_sample;
            let sample = match (audio_format, bits_per_sample) {
                (1, 8) => ((data[offset] as f32) - 128.0) / 128.0,
                (1, 16) => {
                    let v = i16::from_le_bytes([data[offset], data[offset + 1]]);
                    (v as f32) / 32768.0
                }
                (1, 24) => {
                    let sign = if data[offset + 2] & 0x80 != 0 {
                        0xffu8
                    } else {
                        0u8
                    };
                    let v = i32::from_le_bytes([
                        data[offset],
                        data[offset + 1],
                        data[offset + 2],
                        sign,
                    ]);
                    (v as f32) / 8_388_608.0
                }
                (1, 32) => {
                    let v = i32::from_le_bytes([
                        data[offset],
                        data[offset + 1],
                        data[offset + 2],
                        data[offset + 3],
                    ]);
                    (v as f32) / 2_147_483_648.0
                }
                (3, 32) => f32::from_le_bytes([
                    data[offset],
                    data[offset + 1],
                    data[offset + 2],
                    data[offset + 3],
                ]),
                _ => {
                    return Err("Unsupported WAV sample encoding.".to_string());
                }
            };
            sum += sample.clamp(-1.0, 1.0);
        }
        mono.push(sum / (channels as f32));
    }

    if sample_rate == m::SAMPLE_RATE as u32 {
        return Ok(mono);
    }
    let ratio = (sample_rate as f64) / (m::SAMPLE_RATE as f64);
    let out_len = ((mono.len() as f64) / ratio).round().max(1.0) as usize;
    let mut resampled = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) * ratio;
        let lo = (src_pos.floor() as usize).min(mono.len() - 1);
        let hi = (lo + 1).min(mono.len() - 1);
        let frac = (src_pos - (lo as f64)) as f32;
        resampled.push(mono[lo] * (1.0 - frac) + mono[hi] * frac);
    }
    Ok(resampled)
}

fn has_repetition_loop(tokens: &[u32]) -> bool {
    let generated = tokens.len();
    for gram in 1usize..=6usize {
        let need = gram * 4;
        if generated < need {
            continue;
        }
        let tail = &tokens[generated - need..];
        let pat = &tail[..gram];
        if (1..4).all(|rep| &tail[rep * gram..(rep + 1) * gram] == pat) {
            return true;
        }
    }
    false
}

fn transcribe_chunk(
    state: &mut LoadedWhisper,
    mel_segment: &Tensor,
    chunk_rms: f32,
) -> Result<String, String> {
    state.model.reset_kv_cache();
    let audio_features = state
        .model
        .encoder
        .forward(mel_segment, true)
        .map_err(|err| format!("Local transcription encoder failed: {err}"))?;

    let sot_tensor = Tensor::new(&[SOT_TOKEN_ID], &Device::Cpu)
        .and_then(|t| t.unsqueeze(0))
        .map_err(|err| format!("Local transcription init failed: {err}"))?;
    let sot_ys = state
        .model
        .decoder
        .forward(&sot_tensor, &audio_features, true)
        .map_err(|err| format!("Local transcription decoder failed: {err}"))?;
    let sot_logits = state
        .model
        .decoder
        .final_linear(&sot_ys)
        .and_then(|l| l.i((0, 0, ..)))
        .map_err(|err| format!("Local transcription logits failed: {err}"))?;
    let sot_probs = candle_nn::ops::softmax_last_dim(&sot_logits)
        .and_then(|p| p.to_vec1::<f32>())
        .map_err(|err| format!("Local transcription softmax failed: {err}"))?;

    let no_speech_prob = sot_probs.get(NOSPEECH_TOKEN_ID).copied().unwrap_or(0.0);
    if no_speech_prob > m::NO_SPEECH_THRESHOLD as f32 && chunk_rms < 0.008 {
        return Ok(String::new());
    }

    let mut lang_token = LANG_START_ID as u32;
    let mut best_lang_prob = f32::NEG_INFINITY;
    for (id, &prob) in sot_probs
        .iter()
        .enumerate()
        .take(LANG_END_ID.min(sot_probs.len()))
        .skip(LANG_START_ID)
    {
        if prob > best_lang_prob {
            best_lang_prob = prob;
            lang_token = id as u32;
        }
    }

    let mut tokens = vec![
        SOT_TOKEN_ID,
        lang_token,
        TRANSCRIBE_TOKEN_ID,
        NOTIMESTAMPS_TOKEN_ID,
    ];
    let max_decode = state
        .config
        .max_target_positions
        .saturating_sub(tokens.len())
        .min(224);

    for step in 0..max_decode {
        let token_tensor = Tensor::new(tokens.as_slice(), &Device::Cpu)
            .and_then(|t| t.unsqueeze(0))
            .map_err(|err| format!("Local transcription step failed: {err}"))?;
        let ys = state
            .model
            .decoder
            .forward(&token_tensor, &audio_features, step == 0)
            .map_err(|err| format!("Local transcription step failed: {err}"))?;
        let logits = state
            .model
            .decoder
            .final_linear(&ys)
            .and_then(|l| l.i((0, tokens.len() - 1, ..)))
            .map_err(|err| format!("Local transcription logits failed: {err}"))?;
        let mut scores = logits
            .to_vec1::<f32>()
            .map_err(|err| format!("Local transcription read failed: {err}"))?;

        for &id in &state.suppress_tokens {
            if let Some(slot) = scores.get_mut(id as usize) {
                *slot = f32::NEG_INFINITY;
            }
        }
        for slot in scores.iter_mut().skip(SOT_TOKEN_ID as usize) {
            *slot = f32::NEG_INFINITY;
        }
        if step == 0
            && let Some(slot) = scores.get_mut(220)
        {
            *slot = f32::NEG_INFINITY;
        }

        let mut best_id = EOT_TOKEN_ID as usize;
        let mut best_score = f32::NEG_INFINITY;
        for (idx, &score) in scores.iter().enumerate() {
            if score.is_finite() && score > best_score {
                best_score = score;
                best_id = idx;
            }
        }
        if best_id as u32 == EOT_TOKEN_ID || !best_score.is_finite() {
            break;
        }
        tokens.push(best_id as u32);
        if has_repetition_loop(&tokens[4..]) {
            break;
        }
    }

    Ok(decode_tokens(&state.vocab, &tokens[4..]))
}

pub fn transcribe_wav(bytes: &[u8]) -> Result<String, String> {
    let dir = model_dir();
    if !files_ready(&dir) {
        return Err(
            "On-device voice model is not ready yet. Send again after preparation completes."
                .to_string(),
        );
    }
    let pcm = decode_wav_to_16k_mono(bytes)?;
    if pcm.is_empty() {
        return Err("No speech was detected. Check your microphone and record again.".to_string());
    }

    let mut cache_guard = MODEL_CACHE
        .lock()
        .map_err(|_| "Local transcription service is unavailable.".to_string())?;
    let need_load = cache_guard.as_ref().is_none_or(|loaded| loaded.dir != dir);
    if need_load {
        *cache_guard = Some(load_model(&dir)?);
    }
    let loaded = cache_guard
        .as_mut()
        .ok_or_else(|| "Local transcription model failed to load.".to_string())?;

    let mel_vec = audio::pcm_to_mel(&loaded.config, &pcm, &loaded.mel_filters);
    let n_mel = loaded.config.num_mel_bins;
    if n_mel == 0 || mel_vec.is_empty() {
        return Err("The audio recording could not be processed.".to_string());
    }
    let total_frames = mel_vec.len() / n_mel;
    let real_frames = (pcm.len() / m::HOP_LENGTH).max(1).min(total_frames);
    let mel = Tensor::from_vec(mel_vec, (1, n_mel, total_frames), &Device::Cpu)
        .map_err(|err| format!("Could not build audio spectrogram: {err}"))?;

    let mut segments = Vec::new();
    let mut seek = 0usize;
    while seek < real_frames {
        let avail = total_frames.saturating_sub(seek);
        if avail == 0 {
            break;
        }
        let seg_len = m::N_FRAMES.min(avail);
        let chunk_mel = mel
            .narrow(2, seek, seg_len)
            .map_err(|err| format!("Could not slice audio segment: {err}"))?;
        let chunk_mel = if seg_len < m::N_FRAMES {
            let pad = Tensor::zeros((1, n_mel, m::N_FRAMES - seg_len), DType::F32, &Device::Cpu)
                .map_err(|err| format!("Could not pad audio segment: {err}"))?;
            Tensor::cat(&[&chunk_mel, &pad], 2)
                .map_err(|err| format!("Could not assemble audio segment: {err}"))?
        } else {
            chunk_mel
        };

        let pcm_start = (seek * m::HOP_LENGTH).min(pcm.len());
        let pcm_end = ((seek + m::N_FRAMES) * m::HOP_LENGTH).min(pcm.len());
        let slice = &pcm[pcm_start..pcm_end];
        let chunk_rms = if slice.is_empty() {
            0.0
        } else {
            let sq: f32 = slice.iter().map(|s| s * s).sum();
            (sq / (slice.len() as f32)).sqrt()
        };
        if chunk_rms >= 0.0005 {
            let text = transcribe_chunk(loaded, &chunk_mel, chunk_rms)?;
            if !text.is_empty() {
                segments.push(text);
            }
        }
        seek += m::N_FRAMES;
    }

    let joined = segments.join(" ").trim().to_string();
    if joined.is_empty() {
        return Err("No speech was detected. Check your microphone and record again.".to_string());
    }
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_http::{Header, Response, Server};

    #[test]
    fn decodes_16bit_mono_and_stereo_wav_to_16khz() {
        let mut wav = Vec::new();
        let sample_rate = 32_000u32;
        let channels = 2u16;
        let frames = 160u32;
        let data_bytes = frames * (channels as u32) * 2;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * (channels as u32) * 2).to_le_bytes());
        wav.extend_from_slice(&(channels * 2).to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&16384i16.to_le_bytes());
            wav.extend_from_slice(&(-16384i16).to_le_bytes());
        }
        let pcm = decode_wav_to_16k_mono(&wav).expect("wav");
        assert_eq!(pcm.len(), 80);
        assert!(pcm.iter().all(|v| v.abs() < 0.001));
    }

    #[test]
    fn decodes_gpt2_byte_bpe_utf8_tokens_including_arabic() {
        let byte_map = gpt2_unicode_to_byte();
        let mut reverse = [char::REPLACEMENT_CHARACTER; 256];
        for (&ch, &b) in &byte_map {
            reverse[b as usize] = ch;
        }
        let encoded: String = b"\xd9\x85\xd8\xb1\xd8\xad\xd8\xa8\xd8\xa7 hello"
            .iter()
            .map(|&b| reverse[b as usize])
            .collect();
        let tmp = std::env::temp_dir().join(format!("nod-tok-{}", crate::util::uuid()));
        fs::create_dir_all(&tmp).unwrap();
        let tok_path = tmp.join("tokenizer.json");
        fs::write(
            &tok_path,
            json!({
                "model": {
                    "vocab": {
                        encoded: 10
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        let vocab = load_vocab_decoder(&tok_path).unwrap();
        let decoded = decode_tokens(&vocab, &[50258, 10, 50257]);
        let _ = fs::remove_dir_all(&tmp);
        assert_eq!(
            decoded.as_bytes(),
            b"\xd9\x85\xd8\xb1\xd8\xad\xd8\xa8\xd8\xa7 hello"
        );
    }

    #[test]
    fn downloads_local_speech_bundle_atomically() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            for _ in 0..4 {
                let req = server.recv().unwrap();
                let body = match req.url() {
                    "/config.json" => vec![b'{'; 32],
                    "/preprocessor_config.json" => vec![b'{'; 128],
                    "/tokenizer.json" => vec![b'{'; 1200],
                    "/model.safetensors" => vec![7u8; 512],
                    other => panic!("unexpected path: {other}"),
                };
                let mut res = Response::from_data(body);
                res.add_header(
                    Header::from_bytes("Content-Type", "application/octet-stream").unwrap(),
                );
                let _ = req.respond(res);
            }
        });
        let tmp = std::env::temp_dir().join(format!("nod-dl-{}", crate::util::uuid()));
        fs::create_dir_all(&tmp).unwrap();
        let url = format!("http://127.0.0.1:{port}");
        prepare_from(&url, &tmp, false).expect("prepare");
        handle.join().unwrap();
        let ready = files_ready(&tmp);
        let _ = fs::remove_dir_all(&tmp);
        assert!(ready);
    }

    #[test]
    fn a_wav_shorter_than_one_frame_is_refused() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&38u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&88_200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&1u32.to_le_bytes());
        wav.extend_from_slice(&[0, 0]);
        assert!(decode_wav_to_16k_mono(&wav).is_err());
    }
}
