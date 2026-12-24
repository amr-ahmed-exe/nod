use super::locale::Lang;
use crate::db::Store;
use crate::util::{iso, now, parse_iso};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SETTING: &str = "model_health";
const SAMPLES: usize = 20;
const MODELS: usize = 60;
const REASON_CHARS: usize = 240;
const NOTES_KEPT: usize = 64;
const FLOOR: Duration = Duration::from_secs(12);
const ENOUGH_SAMPLES: usize = 5;
const CEILING: Duration = Duration::from_secs(120);
const UNKNOWN: Duration = Duration::from_secs(30);
const CHECK_LIMIT: Duration = Duration::from_secs(45);
const LONGEST_WAIT: Duration = Duration::from_secs(6 * 3600);
pub const FAST_MS: u64 = 5_000;
pub const SLOW_MS: u64 = 15_000;
pub const RECENT_MINUTES: i64 = 30;
pub const RECENT_REPLIES: usize = 10;
const RECENT_MS: i64 = RECENT_MINUTES * 60_000;
const BODY_SCAN: usize = 4_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    AtCapacity,
    RateLimited,
    QuotaUsed,
    KeyRefused,
    ModelGone,
    ContextTooLong,
    Network,
    ServerError,
    TooSlow,
    Other,
    NoPictures,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::AtCapacity => "at_capacity",
            Kind::RateLimited => "rate_limited",
            Kind::QuotaUsed => "quota_used",
            Kind::KeyRefused => "key_refused",
            Kind::ModelGone => "model_gone",
            Kind::ContextTooLong => "context_too_long",
            Kind::Network => "network",
            Kind::ServerError => "server_error",
            Kind::TooSlow => "too_slow",
            Kind::Other => "other",
            Kind::NoPictures => "no_pictures",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [
            Kind::AtCapacity,
            Kind::RateLimited,
            Kind::QuotaUsed,
            Kind::KeyRefused,
            Kind::ModelGone,
            Kind::ContextTooLong,
            Kind::Network,
            Kind::ServerError,
            Kind::TooSlow,
            Kind::Other,
        ]
        .into_iter()
        .find(|kind| kind.id() == id)
    }

    pub fn moves_on(self) -> bool {
        !matches!(self, Kind::ContextTooLong | Kind::Other)
    }

    pub fn permanent(self) -> bool {
        matches!(
            self,
            Kind::QuotaUsed | Kind::KeyRefused | Kind::ModelGone | Kind::ContextTooLong
        )
    }

    fn cooling(self) -> Option<Duration> {
        let seconds = match self {
            Kind::AtCapacity | Kind::TooSlow => 60,
            Kind::RateLimited | Kind::ServerError => 30,
            Kind::Network => 20,
            Kind::QuotaUsed | Kind::KeyRefused | Kind::ModelGone => 600,
            Kind::ContextTooLong | Kind::Other | Kind::NoPictures => return None,
        };
        Some(Duration::from_secs(seconds))
    }

    pub fn phrase(self) -> &'static str {
        match self {
            Kind::AtCapacity => "is at capacity",
            Kind::RateLimited => "is rate limited",
            Kind::QuotaUsed => "has used up its quota or balance",
            Kind::KeyRefused => "refused the key",
            Kind::ModelGone => "is no longer available",
            Kind::ContextTooLong => "cannot take this much text",
            Kind::Network => "could not be reached",
            Kind::ServerError => "had a server error",
            Kind::TooSlow => "was too slow to start",
            Kind::Other => "failed",
            Kind::NoPictures => "cannot see pictures",
        }
    }

    fn sentence_key(self) -> &'static str {
        match self {
            Kind::AtCapacity => "health.kind.at_capacity",
            Kind::RateLimited => "health.kind.rate_limited",
            Kind::QuotaUsed => "health.kind.quota_used",
            Kind::KeyRefused => "health.kind.key_refused",
            Kind::ModelGone => "health.kind.model_gone",
            Kind::ContextTooLong => "health.kind.context_too_long",
            Kind::Network => "health.kind.network",
            Kind::ServerError => "health.kind.server_error",
            Kind::TooSlow => "health.kind.too_slow",
            Kind::Other => "health.kind.other",
            Kind::NoPictures => "health.kind.no_pictures",
        }
    }
}

const CAPACITY: &[&str] = &[
    "overloaded",
    "at capacity",
    "no capacity",
    "over capacity",
    "out of capacity",
    "capacity exceeded",
    "capacity limit",
    "model is busy",
    "server is busy",
    "too busy",
    "currently busy",
    "high demand",
    "high traffic",
    "high load",
    "experiencing high",
    "queue_exceeded",
    "service_unavailable",
    "temporarily unavailable",
    "temporarily over",
    "no available",
    "engine is currently",
];

const CONTEXT: &[&str] = &[
    "context_length_exceeded",
    "context length",
    "context window",
    "maximum context",
    "too many tokens",
    "token limit",
    "prompt is too long",
    "input is too long",
    "input token count",
    "reduce the length",
    "exceeds the maximum number of tokens",
    "request too large",
];

const QUOTA: &[&str] = &[
    "insufficient_quota",
    "insufficient quota",
    "insufficient credit",
    "insufficient balance",
    "insufficient funds",
    "credit balance",
    "out of credits",
    "out of quota",
    "no credits",
    "add credits",
    "payment required",
    "billing_not_active",
    "billing hard limit",
    "spending limit",
    "usage limit",
    "usage_limit_exceeded",
    "usage_limit_reached",
    "perday",
    "per day",
    "daily limit",
];

const QUOTA_OR_RATE: &[&str] = &[
    "exceeded your current quota",
    "quota exceeded",
    "quota has been exceeded",
    "resource has been exhausted",
    "resource_exhausted",
];

const SHORT_WINDOW: &[&str] = &[
    "per minute",
    "perminute",
    "per second",
    "persecond",
    "retry in",
    "retry after",
    "try again in",
    "retrydelay",
    "rate limit",
    "rate_limit",
];

const KEY: &[&str] = &[
    "invalid api key",
    "invalid_api_key",
    "incorrect api key",
    "api key not valid",
    "api_key_invalid",
    "invalid x-api-key",
    "invalid_authentication",
    "authentication_error",
    "authentication",
    "unauthorized",
    "permission_error",
    "permission denied",
    "forbidden",
    "access denied",
    "not authorized",
    "api key expired",
];

const GONE: &[&str] = &[
    "model_not_found",
    "model not found",
    "no such model",
    "unknown model",
    "invalid model",
    "not a valid model",
    "decommissioned",
    "no longer available",
    "no longer supported",
    "no endpoints found",
];

const GONE_WITH_MODEL: &[&str] = &["does not exist", "is not found", "not_found", "not found"];

const RATE: &[&str] = &[
    "rate limit",
    "rate_limit",
    "ratelimit",
    "too many requests",
    "requests per",
    "tokens per min",
    "slow down",
    "throttl",
];

const PICTURES: &[&str] = &[
    "does not support image",
    "doesn't support image",
    "do not support image",
    "not support images",
    "not support image input",
    "image input is not supported",
    "image inputs are not supported",
    "images are not supported",
    "image is not supported",
    "image_url is only supported",
    "does not support vision",
    "doesn't support vision",
    "vision is not supported",
    "does not accept image",
    "cannot process images",
    "not a multimodal",
    "not multimodal",
    "does not support multimodal",
    "multimodal input is not",
    "only supports text",
    "unknown part type",
    "unsupported content type",
    "unsupported content part",
    "invalid content part type",
];

const PICTURE_WORDS: &[&str] = &[
    "unsupported",
    "not supported",
    "only supported",
    "not allowed",
];
const STRING_ONLY: &[&str] = &["must be a string", "expected string", "valid string"];

fn rejects_pictures(lower: &str) -> bool {
    PICTURES.iter().any(|phrase| lower.contains(phrase))
        || lower.contains("image_url") && PICTURE_WORDS.iter().any(|word| lower.contains(word))
        || lower.contains("content") && STRING_ONLY.iter().any(|word| lower.contains(word))
}

pub fn classify(status: Option<u16>, body: &str) -> Kind {
    let scanned: String = body.chars().take(BODY_SCAN).collect();
    let lower = scanned.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if matches!(status, None | Some(400 | 415 | 422 | 500)) && rejects_pictures(&lower) {
        return Kind::NoPictures;
    }
    match status {
        Some(401) => return Kind::KeyRefused,
        Some(402) => return Kind::QuotaUsed,
        Some(413) => return Kind::ContextTooLong,
        Some(503 | 529) => return Kind::AtCapacity,
        Some(404) if !has(CAPACITY) => return Kind::ModelGone,
        _ => {}
    }
    if has(CONTEXT) && !has(&["per minute", "tokens per min"]) {
        return Kind::ContextTooLong;
    }
    if has(CAPACITY) {
        return Kind::AtCapacity;
    }
    if has(QUOTA) {
        return Kind::QuotaUsed;
    }
    if has(QUOTA_OR_RATE) {
        return if has(SHORT_WINDOW) {
            Kind::RateLimited
        } else {
            Kind::QuotaUsed
        };
    }
    if status == Some(403) || has(KEY) {
        return Kind::KeyRefused;
    }
    if has(GONE) || (lower.contains("model") && has(GONE_WITH_MODEL)) {
        return Kind::ModelGone;
    }
    if status == Some(429) || has(RATE) {
        return Kind::RateLimited;
    }
    if status.is_some_and(|code| code >= 500) || has(&["api_error", "internal server error"]) {
        return Kind::ServerError;
    }
    Kind::Other
}

const RESET_HEADERS: [&str; 8] = [
    "x-ratelimit-reset-requests",
    "x-ratelimit-reset-tokens",
    "x-ratelimit-reset",
    "ratelimit-reset",
    "anthropic-ratelimit-requests-reset",
    "anthropic-ratelimit-tokens-reset",
    "anthropic-ratelimit-input-tokens-reset",
    "anthropic-ratelimit-output-tokens-reset",
];

const BODY_HINTS: [&str; 5] = [
    "try again in ",
    "retry in ",
    "retry after ",
    "retrydelay\":\"",
    "retry-after: ",
];

pub fn wait_from(header: &dyn Fn(&str) -> Option<String>, body: &str) -> Option<Duration> {
    if let Some(milliseconds) =
        header("retry-after-ms").and_then(|value| value.trim().parse::<f64>().ok())
        && milliseconds >= 0.0
    {
        return Some(bounded(Duration::from_secs_f64(milliseconds / 1000.0)));
    }
    if let Some(value) = header("retry-after") {
        if let Some(wait) = span(&value) {
            return Some(bounded(wait));
        }
        if let Ok(date) = chrono::DateTime::parse_from_rfc2822(value.trim())
            && let Ok(wait) = (date.with_timezone(&chrono::Utc) - now()).to_std()
        {
            return Some(bounded(wait));
        }
    }
    let reset = RESET_HEADERS
        .iter()
        .filter_map(|name| header(name))
        .filter_map(|value| span(&value))
        .min();
    reset.or_else(|| hinted(body)).map(bounded)
}

fn bounded(wait: Duration) -> Duration {
    wait.min(LONGEST_WAIT)
}

fn hinted(body: &str) -> Option<Duration> {
    let scanned: String = body.chars().take(BODY_SCAN).collect();
    let lower = scanned.to_ascii_lowercase();
    BODY_HINTS.iter().find_map(|hint| {
        let start = lower.find(hint)? + hint.len();
        let rest: String = lower[start..]
            .chars()
            .take_while(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | ' ')
            })
            .collect();
        let rest = rest
            .split(". ")
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches('.');
        let compact: String = rest.chars().filter(|character| *character != ' ').collect();
        span(&compact)
    })
}

fn span(value: &str) -> Option<Duration> {
    let value = value.trim();
    if let Ok(number) = value.parse::<f64>() {
        return from_number(number);
    }
    if let Some(at) = parse_iso(value) {
        return (at - now()).to_std().ok();
    }
    compound(value)
}

fn from_number(number: f64) -> Option<Duration> {
    if !number.is_finite() || number < 0.0 {
        return None;
    }
    let current = now().timestamp_millis() as f64;
    let seconds = if number > 1e12 {
        (number - current) / 1000.0
    } else if number > 1e9 {
        number - current / 1000.0
    } else {
        number
    };
    (seconds >= 0.0).then(|| Duration::from_secs_f64(seconds))
}

fn compound(value: &str) -> Option<Duration> {
    let mut total = 0.0;
    let mut rest = value;
    let mut seen = false;
    while !rest.is_empty() {
        let digits = rest
            .find(|character: char| !(character.is_ascii_digit() || character == '.'))
            .unwrap_or(rest.len());
        if digits == 0 {
            return None;
        }
        let number: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let unit_end = rest
            .find(|character: char| character.is_ascii_digit() || character == '.')
            .unwrap_or(rest.len());
        let scale = match &rest[..unit_end] {
            "ms" => 0.001,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            "d" | "day" | "days" => 86_400.0,
            _ => return None,
        };
        rest = &rest[unit_end..];
        total += number * scale;
        seen = true;
    }
    seen.then(|| Duration::from_secs_f64(total))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Cause {
    pub kind: Option<Kind>,
    pub wait: Option<Duration>,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub first_word_ms: Option<u64>,
    pub total_ms: u64,
    pub tokens_per_second: Option<f64>,
}

#[derive(Clone)]
struct Taken {
    at: i64,
    sample: Sample,
}

#[derive(Clone)]
struct Trouble {
    kind: Kind,
    reason: Option<String>,
    at: i64,
    until: Option<i64>,
}

#[derive(Default)]
struct Model {
    samples: VecDeque<Taken>,
    trouble: Option<Trouble>,
    since: Option<i64>,
}

#[derive(Default)]
struct Inner {
    loaded: bool,
    models: HashMap<String, Model>,
}

#[derive(Default)]
pub struct Book {
    inner: Mutex<Inner>,
}

pub struct Rest {
    pub kind: Kind,
    pub reason: Option<String>,
}

pub fn key(connection_id: &str, model_id: &str) -> String {
    format!("{connection_id}:{model_id}")
}

fn clock() -> i64 {
    now().timestamp_millis()
}

fn median<T: Copy + PartialOrd>(values: &[T]) -> Option<T> {
    let mut sorted = values.to_vec();
    sorted.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    sorted.get(sorted.len().saturating_sub(1) / 2).copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Fast,
    Normal,
    Slow,
}

impl Pace {
    pub fn of(first_word_ms: u64) -> Self {
        if first_word_ms >= SLOW_MS {
            Pace::Slow
        } else if first_word_ms >= FAST_MS {
            Pace::Normal
        } else {
            Pace::Fast
        }
    }

    fn id(self) -> &'static str {
        match self {
            Pace::Fast => "fast",
            Pace::Normal => "normal",
            Pace::Slow => "slow",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Provider {
    state: &'static str,
    percent: Option<f64>,
    age: Duration,
}

impl Provider {
    pub fn new(state: &'static str, percent: Option<f64>, age: Duration) -> Self {
        Self {
            state,
            percent,
            age,
        }
    }

    pub fn is_full(&self) -> bool {
        self.state == "full"
            || self
                .percent
                .is_some_and(|percent| percent >= super::model_load::AT_CAPACITY)
    }

    fn known(&self) -> bool {
        self.state != "unknown"
    }

    fn view(&self) -> Value {
        json!({
            "state": self.state,
            "percent": self.percent,
            "ageSeconds": self.age.as_secs()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Judgement {
    pub status: &'static str,
    pub cause: Option<&'static str>,
}

pub fn judge(recent: &[u64], provider: Option<&Provider>) -> Judgement {
    let Some(typical) = median(recent) else {
        return Judgement {
            status: "stale",
            cause: None,
        };
    };
    let provider = provider.filter(|provider| provider.known());
    if Pace::of(typical) == Pace::Slow {
        let cause = provider.map(|provider| {
            if provider.is_full() {
                "full"
            } else if provider.state == "busy" {
                "busy"
            } else {
                "calm"
            }
        });
        return Judgement {
            status: "slow",
            cause,
        };
    }
    if provider.is_some_and(Provider::is_full) {
        return Judgement {
            status: "full",
            cause: None,
        };
    }
    Judgement {
        status: Pace::of(typical).id(),
        cause: None,
    }
}

impl Model {
    fn first_words(&self) -> Vec<u64> {
        self.samples
            .iter()
            .filter_map(|taken| taken.sample.first_word_ms)
            .collect()
    }

    fn limit(&self) -> Duration {
        let mut recent = self.first_words();
        if recent.len() < ENOUGH_SAMPLES {
            return UNKNOWN;
        }
        recent.sort_unstable();
        let at = (recent.len() * 9).div_ceil(10).saturating_sub(1);
        Duration::from_millis(recent[at].saturating_mul(3)).clamp(FLOOR, CEILING)
    }

    fn recent(&self, at: i64) -> Vec<(i64, u64)> {
        let from = self.since.unwrap_or(i64::MIN).max(at - RECENT_MS);
        let mut recent: Vec<(i64, u64)> = self
            .samples
            .iter()
            .filter(|taken| taken.at >= from && taken.at <= at)
            .filter_map(|taken| Some((taken.at, taken.sample.first_word_ms?)))
            .collect();
        let extra = recent.len().saturating_sub(RECENT_REPLIES);
        recent.drain(..extra);
        recent
    }

    fn cooling(&self, at: i64) -> Option<Duration> {
        let until = self.trouble.as_ref()?.until?;
        (until > at).then(|| Duration::from_millis((until - at) as u64))
    }

    fn view(&self, at: i64, provider: Option<&Provider>) -> Value {
        let recent = self.recent(at);
        let words: Vec<u64> = recent.iter().map(|(_, ms)| *ms).collect();
        let judged = judge(&words, provider);
        let speeds: Vec<f64> = self
            .samples
            .iter()
            .filter_map(|taken| taken.sample.tokens_per_second)
            .collect();
        let cooling = self.cooling(at);
        let active = self.trouble.as_ref().filter(|trouble| {
            cooling.is_some() || !matches!(trouble.kind, Kind::AtCapacity | Kind::RateLimited)
        });
        let status = match active {
            Some(trouble) if matches!(trouble.kind, Kind::AtCapacity | Kind::RateLimited) => {
                "capacity"
            }
            Some(_) => "failing",
            None if self.samples.is_empty() => "unknown",
            None => judged.status,
        };
        let earlier = median(&self.first_words());
        let mut view = json!({
            "status": status,
            "samples": self.samples.len(),
            "recentReplies": words.len(),
            "firstWordMs": median(&words),
            "lastFirstWordMs": recent.last().map(|(_, ms)| *ms),
            "earlierFirstWordMs": earlier,
            "tokensPerSecond": median(&speeds).map(|speed| (speed * 10.0).round() / 10.0),
            "limitMs": self.limit().as_millis() as u64,
        });
        if let Some(last) = self.samples.back() {
            view["checkedAt"] = json!(stamp(last.at));
        }
        if let Some(cause) = judged.cause.filter(|_| status == "slow") {
            view["cause"] = json!(cause);
        }
        if let Some(provider) = provider {
            view["provider"] = provider.view();
        }
        if let Some(trouble) = active {
            view["kind"] = json!(trouble.kind.id());
            view["failedAt"] = json!(stamp(trouble.at));
            if let Some(reason) = &trouble.reason {
                view["reason"] = json!(reason);
            }
            if let Some(until) = trouble.until {
                view["until"] = json!(stamp(until));
            }
        }
        view
    }

    fn to_json(&self) -> Value {
        let samples: Vec<Value> = self
            .samples
            .iter()
            .map(|taken| {
                json!([
                    taken.at,
                    taken.sample.first_word_ms,
                    taken.sample.total_ms,
                    taken.sample.tokens_per_second
                ])
            })
            .collect();
        let mut stored = json!({ "samples": samples });
        if let Some(since) = self.since {
            stored["since"] = json!(since);
        }
        if let Some(trouble) = &self.trouble {
            stored["trouble"] = json!({
                "kind": trouble.kind.id(),
                "at": trouble.at,
                "until": trouble.until
            });
        }
        stored
    }

    fn from_json(stored: &Value) -> Self {
        let samples = stored
            .get("samples")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| {
                        let row = row.as_array()?;
                        Some(Taken {
                            at: row.first()?.as_i64()?,
                            sample: Sample {
                                first_word_ms: row.get(1).and_then(Value::as_u64),
                                total_ms: row.get(2).and_then(Value::as_u64).unwrap_or(0),
                                tokens_per_second: row.get(3).and_then(Value::as_f64),
                            },
                        })
                    })
                    .take(SAMPLES)
                    .collect()
            })
            .unwrap_or_default();
        let trouble = stored.get("trouble").and_then(|trouble| {
            Some(Trouble {
                kind: Kind::from_id(trouble.get("kind")?.as_str()?)?,
                reason: None,
                at: trouble.get("at")?.as_i64()?,
                until: trouble.get("until").and_then(Value::as_i64),
            })
        });
        Self {
            samples,
            trouble,
            since: stored.get("since").and_then(Value::as_i64),
        }
    }
}

fn stamp(milliseconds: i64) -> String {
    iso(chrono::DateTime::from_timestamp_millis(milliseconds).unwrap_or_else(now))
}

impl Book {
    fn with<T>(&self, store: &Store, change: bool, apply: impl FnOnce(&mut Inner) -> T) -> T {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !inner.loaded {
            inner.loaded = true;
            if let Some(Value::Object(stored)) = store.setting(SETTING) {
                inner.models = stored
                    .iter()
                    .map(|(key, model)| (key.clone(), Model::from_json(model)))
                    .collect();
            }
        }
        let result = apply(&mut inner);
        if change {
            if inner.models.len() > MODELS {
                let mut oldest: Vec<(i64, String)> = inner
                    .models
                    .iter()
                    .map(|(key, model)| {
                        (
                            model.samples.back().map_or(0, |taken| taken.at),
                            key.clone(),
                        )
                    })
                    .collect();
                oldest.sort();
                for (_, key) in oldest.into_iter().take(inner.models.len() - MODELS) {
                    inner.models.remove(&key);
                }
            }
            let stored: Map<String, Value> = inner
                .models
                .iter()
                .map(|(key, model)| (key.clone(), model.to_json()))
                .collect();
            store.set_setting(SETTING, &Value::Object(stored));
        }
        result
    }

    pub fn resting(&self, store: &Store, model: &str) -> Option<Rest> {
        self.with(store, false, |inner| {
            let known = inner.models.get(model)?;
            known.cooling(clock())?;
            let trouble = known.trouble.as_ref()?;
            Some(Rest {
                kind: trouble.kind,
                reason: trouble.reason.clone(),
            })
        })
    }

    pub fn limit(&self, store: &Store, model: &str) -> Duration {
        self.with(store, false, |inner| {
            inner.models.get(model).map_or(UNKNOWN, Model::limit)
        })
    }

    pub fn succeeded(&self, store: &Store, model: &str, sample: Sample) {
        self.with(store, true, |inner| {
            let entry = inner.models.entry(model.to_string()).or_default();
            entry.trouble = None;
            entry.samples.push_back(Taken {
                at: clock(),
                sample,
            });
            while entry.samples.len() > SAMPLES {
                entry.samples.pop_front();
            }
        });
    }

    pub fn failed(
        &self,
        store: &Store,
        model: &str,
        kind: Kind,
        wait: Option<Duration>,
        reason: &str,
    ) {
        let Some(default) = kind.cooling() else {
            return;
        };
        let wait = wait.map_or(default, |wait| wait.max(Duration::from_secs(1)));
        let reason: String = crate::runtime::errors::Redactor::default()
            .redact(reason, REASON_CHARS)
            .trim()
            .to_string();
        self.with(store, true, |inner| {
            let at = clock();
            inner.models.entry(model.to_string()).or_default().trouble = Some(Trouble {
                kind,
                reason: Some(reason).filter(|reason| !reason.is_empty()),
                at,
                until: Some(at + wait.as_millis() as i64),
            });
        });
    }

    pub fn view(&self, store: &Store, provider: impl Fn(&str) -> Option<Provider>) -> Value {
        self.with(store, false, |inner| {
            let at = clock();
            Value::Object(
                inner
                    .models
                    .iter()
                    .map(|(key, model)| (key.clone(), model.view(at, provider(key).as_ref())))
                    .collect(),
            )
        })
    }

    pub fn fresh_start(&self, store: &Store, model: &str) {
        self.with(store, true, |inner| {
            if let Some(entry) = inner.models.get_mut(model) {
                entry.since = entry.samples.back().map(|taken| taken.at);
            }
        });
    }

    #[cfg(test)]
    pub fn view_of(&self, store: &Store, model: &str) -> Value {
        self.view_with(store, model, None)
    }

    #[cfg(test)]
    pub fn view_with(&self, store: &Store, model: &str, provider: Option<Provider>) -> Value {
        self.with(store, false, |inner| match inner.models.get(model) {
            Some(known) => known.view(clock(), provider.as_ref()),
            None => Model::default().view(clock(), provider.as_ref()),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Skip {
    pub name: String,
    pub kind: Kind,
    pub limit: Option<Duration>,
}

#[derive(Clone, Debug, Default)]
pub struct Route {
    pub answered_by: String,
    pub skipped: Vec<Skip>,
    pub sent_at: Option<Instant>,
    pub first_word: Option<Duration>,
    pub tokens_per_second: Option<f64>,
    pub pictures_unseen: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub line: String,
    pub kind: &'static str,
}

impl Note {
    pub fn view(&self) -> Value {
        json!({ "line": self.line, "kind": self.kind })
    }
}

fn seconds(duration: Duration) -> u64 {
    duration.as_secs_f64().round() as u64
}

impl Skip {
    fn said(&self, lang: Lang) -> String {
        match (self.kind, self.limit) {
            (Kind::TooSlow, Some(limit)) => lang.say(
                "health.too_slow_limit",
                &[
                    ("name", self.name.as_str()),
                    ("seconds", &seconds(limit).to_string()),
                ],
            ),
            _ => lang.say(self.kind.sentence_key(), &[("name", self.name.as_str())]),
        }
    }

    fn sentence(&self) -> String {
        self.said(Lang::English)
    }
}

pub fn note(route: &Route, own: Option<Duration>, lang: Lang) -> Option<Note> {
    let answered_by = route.answered_by.as_str();
    let unseen = |line: String| {
        if route.pictures_unseen {
            format!(
                "{line} {}",
                lang.say("health.unseen", &[("model", answered_by)])
            )
        } else {
            line
        }
    };
    if !route.skipped.is_empty() {
        let skipped: Vec<String> = route.skipped.iter().map(|skip| skip.said(lang)).collect();
        return Some(Note {
            line: unseen(lang.say(
                "health.switched",
                &[
                    ("skipped", &skipped.join(&lang.say("health.join", &[]))),
                    ("model", answered_by),
                ],
            )),
            kind: "switched",
        });
    }
    let waited = route
        .first_word
        .filter(|waited| Pace::of(waited.as_millis() as u64) == Pace::Slow);
    if waited.is_none() && !route.pictures_unseen {
        return None;
    }
    let Some(waited) = waited else {
        return Some(Note {
            line: lang.say("health.unseen", &[("model", answered_by)]),
            kind: "switched",
        });
    };
    let own = own.map_or(String::new(), |own| {
        lang.say(
            "health.own",
            &[("seconds", &format!("{:.1}", own.as_secs_f64()))],
        )
    });
    Some(Note {
        line: unseen(lang.say(
            "health.slow",
            &[
                ("model", answered_by),
                ("seconds", &seconds(waited).to_string()),
                ("own", &own),
            ],
        )),
        kind: "slow",
    })
}

pub fn status_line(skip: &Skip, next: &str) -> String {
    format!("{}. Trying {next}.", skip.sentence())
}

pub const LIMIT_ADVICE: &str =
    "To avoid this limit, choose a backup model on another provider in Settings > Models.";
const NO_BACKUP_ADVICE: &str = "No backup model is chosen, so Nod could not move to another one. Choose a backup in Settings > Models.";
const SKIPPED_RECENTLY: &str = "It failed a moment ago, so Nod skipped it for now.";

pub fn no_backup_advice(kind: Kind) -> Option<&'static str> {
    matches!(
        kind,
        Kind::AtCapacity | Kind::RateLimited | Kind::ServerError
    )
    .then_some(NO_BACKUP_ADVICE)
}

pub fn skipped_recently() -> &'static str {
    SKIPPED_RECENTLY
}

pub fn localize_error(error: &str, lang: Lang) -> String {
    if lang == Lang::English {
        return error.to_string();
    }
    error
        .replace(LIMIT_ADVICE, &lang.say("health.limit_advice", &[]))
        .replace(NO_BACKUP_ADVICE, &lang.say("health.no_backup", &[]))
        .replace(SKIPPED_RECENTLY, &lang.say("health.skipped_recently", &[]))
}

type Notes = Mutex<HashMap<String, Note>>;

fn notes() -> &'static Notes {
    static NOTES: std::sync::OnceLock<Notes> = std::sync::OnceLock::new();
    NOTES.get_or_init(Notes::default)
}

pub fn keep_note(turn_id: &str, note: Note) {
    if let Ok(mut held) = notes().lock() {
        if held.len() >= NOTES_KEPT {
            held.clear();
        }
        held.insert(turn_id.to_string(), note);
    }
}

pub fn take_note(turn_id: &str) -> Option<Note> {
    notes().lock().ok()?.remove(turn_id)
}

pub fn overlay(store: &Store, state: &mut Value) {
    state["health"] = store.health.view(store, |model| {
        let (connection, model) = model.split_once(':')?;
        super::model_load::published(connection, model)
    });
    state["healthRule"] = json!({
        "fastMs": FAST_MS,
        "slowMs": SLOW_MS,
        "recentMinutes": RECENT_MINUTES,
        "recentReplies": RECENT_REPLIES
    });
    super::model_sight::overlay(store, state);
    super::model_load::overlay(store, state);
}

pub fn check(
    store: &Store,
    live: &crate::server::Live,
    connection_id: &str,
    model_id: &str,
) -> Result<(), String> {
    let selection = json!({
        "connectionId": connection_id,
        "modelId": model_id,
        "effort": "off"
    });
    let model = key(connection_id, model_id);
    let started = Instant::now();
    let deadline = CHECK_LIMIT;
    let outcome = crate::llm::complete_with_tools_stream(
        store,
        Some(&selection),
        Some(&[]),
        None,
        &[(
            "user".to_string(),
            "Reply with the single word ok.".to_string(),
        )],
        &[],
        1,
        |event| {
            if let crate::llm::StreamEvent::Unfinished { outcome, error } = event {
                super::usage::record_check(store, live, outcome, Some(error));
            }
        },
        |_| Vec::new(),
        || started.elapsed() > deadline,
        |_| None,
    );
    match outcome {
        Ok(outcome) => {
            super::usage::record_check(store, live, &outcome, None);
            store.health.fresh_start(store, &model);
            let _ = crate::llm::check_sight(store, &selection);
            live.notify("usage");
        }
        Err(error) if error == crate::llm::TURN_STOPPED => {
            store.health.failed(
                store,
                &model,
                Kind::TooSlow,
                None,
                &format!(
                    "The check got no answer within {} seconds.",
                    deadline.as_secs()
                ),
            );
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let held: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        move |name| {
            held.iter()
                .find(|(held, _)| held == name)
                .map(|(_, value)| value.clone())
        }
    }

    #[test]
    fn provider_error_shapes_are_told_apart() {
        let cases: [(Option<u16>, &str, Kind); 22] = [
            (
                Some(529),
                r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
                Kind::AtCapacity,
            ),
            (
                Some(503),
                r#"{"error":{"message":"The server is overloaded or not ready yet.","type":"server_error"}}"#,
                Kind::AtCapacity,
            ),
            (
                Some(429),
                r#"{"error":{"message":"The engine is currently overloaded, please try again later","type":"engine_overloaded_error"}}"#,
                Kind::AtCapacity,
            ),
            (
                Some(503),
                r#"{"error":{"code":503,"message":"The model is overloaded. Please try again later.","status":"UNAVAILABLE"}}"#,
                Kind::AtCapacity,
            ),
            (
                Some(429),
                r#"{"error":{"message":"Service tier capacity exceeded for this model.","type":"service_tier_capacity_exceeded"}}"#,
                Kind::AtCapacity,
            ),
            (
                Some(502),
                r#"{"error":{"message":"Provider returned error: no capacity right now","code":502}}"#,
                Kind::AtCapacity,
            ),
            (
                Some(500),
                "Server is busy, please try again later",
                Kind::AtCapacity,
            ),
            (
                Some(429),
                r#"{"error":{"message":"Rate limit reached for gpt-5 in organization org-x on tokens per min (TPM): Limit 30000. Please try again in 1.2s.","type":"tokens","code":"rate_limit_exceeded"}}"#,
                Kind::RateLimited,
            ),
            (
                Some(429),
                r#"{"type":"error","error":{"type":"rate_limit_error","message":"Number of request tokens has exceeded your per-minute rate limit"}}"#,
                Kind::RateLimited,
            ),
            (
                Some(429),
                r#"{"error":{"code":429,"message":"You exceeded your current quota, please check your plan and billing details. Quota exceeded for metric: generate_content_free_tier_requests, limit: 15. Please retry in 12s.","status":"RESOURCE_EXHAUSTED"}}"#,
                Kind::RateLimited,
            ),
            (
                Some(429),
                r#"{"error":{"message":"You exceeded your current quota, please check your plan and billing details.","type":"insufficient_quota","code":"insufficient_quota"}}"#,
                Kind::QuotaUsed,
            ),
            (
                Some(429),
                r#"{"error":{"code":429,"message":"You exceeded your current quota. Quota exceeded for metric: generate_requests_per_model_per_day","status":"RESOURCE_EXHAUSTED"}}"#,
                Kind::QuotaUsed,
            ),
            (
                Some(402),
                r#"{"error":{"message":"Insufficient credits. Add more using https://openrouter.ai/credits","code":402}}"#,
                Kind::QuotaUsed,
            ),
            (
                Some(400),
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API."}}"#,
                Kind::QuotaUsed,
            ),
            (Some(402), "Insufficient Balance", Kind::QuotaUsed),
            (
                Some(401),
                r#"{"error":{"message":"Incorrect API key provided: sk-abc.","type":"invalid_request_error","code":"invalid_api_key"}}"#,
                Kind::KeyRefused,
            ),
            (
                Some(400),
                r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#,
                Kind::KeyRefused,
            ),
            (
                Some(404),
                r#"{"error":{"message":"The model `gpt-9` does not exist or you do not have access to it.","code":"model_not_found"}}"#,
                Kind::ModelGone,
            ),
            (
                Some(404),
                r#"{"error":{"code":404,"message":"models/gemini-9 is not found for API version v1beta","status":"NOT_FOUND"}}"#,
                Kind::ModelGone,
            ),
            (
                Some(400),
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 250000 tokens > 200000 maximum"}}"#,
                Kind::ContextTooLong,
            ),
            (
                Some(400),
                r#"{"error":{"message":"This model's maximum context length is 128000 tokens.","code":"context_length_exceeded"}}"#,
                Kind::ContextTooLong,
            ),
            (
                Some(400),
                r#"{"error":{"message":"Unsupported parameter: temperature"}}"#,
                Kind::Other,
            ),
        ];
        for (status, body, expected) in cases {
            assert_eq!(classify(status, body), expected, "{body}");
        }
        assert_eq!(classify(Some(500), "internal error"), Kind::ServerError);
    }

    #[test]
    fn only_a_provider_that_says_images_are_not_supported_marks_a_model_blind() {
        let refused = [
            (
                400,
                r#"{"error":{"message":"Invalid content type. image_url is only supported by certain models.","type":"invalid_request_error"}}"#,
            ),
            (
                400,
                r#"{"error":{"message":"This model does not support image input"}}"#,
            ),
            (
                422,
                r#"{"detail":[{"loc":["body","messages",0,"content"],"msg":"Input should be a valid string"}]}"#,
            ),
            (
                400,
                r#"{"error":{"message":"messages[0].content must be a string"}}"#,
            ),
            (400, "Model is not multimodal"),
        ];
        for (status, body) in refused {
            assert_eq!(classify(Some(status), body), Kind::NoPictures, "{body}");
        }
        let other = [
            (
                Some(400),
                r#"{"error":{"message":"Unsupported parameter: temperature"}}"#,
                Kind::Other,
            ),
            (
                Some(429),
                "image_url rate limit reached, slow down",
                Kind::RateLimited,
            ),
            (Some(503), "image service overloaded", Kind::AtCapacity),
            (Some(401), "Incorrect API key", Kind::KeyRefused),
            (None, "connection reset by peer", Kind::Other),
        ];
        for (status, body, kind) in other {
            assert_eq!(classify(status, body), kind, "{body}");
        }
        assert!(Kind::NoPictures.moves_on());
        assert!(!Kind::NoPictures.permanent());
    }

    #[test]
    fn a_rate_limit_is_never_a_quota_problem_and_waits_come_from_headers_or_words() {
        assert_eq!(classify(Some(429), "slow down"), Kind::RateLimited);
        let wait = |pairs: &[(&str, &str)], body: &str| wait_from(&headers(pairs), body);
        assert_eq!(
            wait(&[("retry-after", "7")], ""),
            Some(Duration::from_secs(7))
        );
        assert_eq!(
            wait(&[("retry-after-ms", "1500")], ""),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            wait(
                &[
                    ("x-ratelimit-reset-requests", "1m30s"),
                    ("x-ratelimit-reset-tokens", "6s")
                ],
                ""
            ),
            Some(Duration::from_secs(6))
        );
        assert_eq!(
            wait(&[("x-ratelimit-reset-requests", "20ms")], ""),
            Some(Duration::from_millis(20))
        );
        assert_eq!(
            wait(
                &[],
                r#"{"error":{"message":"Please try again in 1.2s. Visit"}}"#
            ),
            Some(Duration::from_millis(1200))
        );
        assert_eq!(
            wait(&[], r#"{"details":[{"retryDelay":"34s"}]}"#),
            Some(Duration::from_secs(34))
        );
        let later = (now() + chrono::Duration::seconds(40)).to_rfc3339();
        let reset = wait(&[("anthropic-ratelimit-requests-reset", &later)], "").unwrap();
        assert!(reset > Duration::from_secs(30) && reset <= Duration::from_secs(40));
        assert_eq!(
            wait(&[("retry-after", "999999999")], "").map(|found| found <= LONGEST_WAIT),
            Some(true)
        );
        assert_eq!(wait(&[], "nothing here"), None);
    }

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    #[test]
    fn the_first_word_limit_follows_the_model_and_stays_between_the_bounds() {
        let store = store();
        let model = key("conn", "m");
        assert_eq!(store.health.limit(&store, &model), UNKNOWN);
        for (count, ms) in [2_000, 3_000, 2_500, 3_500, 3_000].into_iter().enumerate() {
            store.health.succeeded(
                &store,
                &model,
                Sample {
                    first_word_ms: Some(ms),
                    total_ms: ms + 500,
                    tokens_per_second: Some(40.0),
                },
            );
            if count == 3 {
                assert_eq!(store.health.limit(&store, &model), Duration::from_secs(30));
            }
        }
        assert_eq!(store.health.limit(&store, &model), Duration::from_secs(12));
        for ms in [60_000, 70_000, 65_000, 62_000, 66_000] {
            store.health.succeeded(
                &store,
                &model,
                Sample {
                    first_word_ms: Some(ms),
                    total_ms: ms,
                    tokens_per_second: None,
                },
            );
        }
        assert_eq!(store.health.limit(&store, &model), CEILING);
    }

    #[test]
    fn a_model_that_failed_cools_then_is_tried_again_and_a_success_clears_it() {
        let store = store();
        let model = key("conn", "m");
        store.health.failed(
            &store,
            &model,
            Kind::AtCapacity,
            Some(Duration::from_millis(1200)),
            "The model is overloaded.",
        );
        assert!(store.health.resting(&store, &model).is_some());
        let view = store.health.view_of(&store, &model);
        assert_eq!(view["status"], "capacity");
        assert_eq!(view["reason"], "The model is overloaded.");
        std::thread::sleep(Duration::from_millis(1300));
        assert!(store.health.resting(&store, &model).is_none());
        assert_eq!(store.health.view_of(&store, &model)["status"], "unknown");
        store
            .health
            .failed(&store, &model, Kind::KeyRefused, None, "Incorrect API key");
        assert_eq!(store.health.view_of(&store, &model)["status"], "failing");
        store.health.succeeded(
            &store,
            &model,
            Sample {
                first_word_ms: Some(900),
                total_ms: 1200,
                tokens_per_second: None,
            },
        );
        assert_eq!(store.health.view_of(&store, &model)["status"], "fast");
        store
            .health
            .failed(&store, &model, Kind::Other, None, "bad request");
        assert_eq!(store.health.view_of(&store, &model)["status"], "fast");
    }

    fn replies(at: i64, ago_minutes: &[i64], first_words: &[u64]) -> Model {
        Model {
            samples: ago_minutes
                .iter()
                .zip(first_words)
                .map(|(minutes, ms)| Taken {
                    at: at - minutes * 60_000,
                    sample: Sample {
                        first_word_ms: Some(*ms),
                        total_ms: ms + 500,
                        tokens_per_second: None,
                    },
                })
                .collect(),
            ..Model::default()
        }
    }

    fn load(state: &'static str, percent: Option<f64>) -> Provider {
        Provider::new(state, percent, Duration::from_secs(12))
    }

    #[test]
    fn the_start_time_decides_fast_normal_or_slow_at_the_documented_edges() {
        for (ms, status) in [
            (0, "fast"),
            (4_999, "fast"),
            (5_000, "normal"),
            (14_999, "normal"),
            (15_000, "slow"),
            (90_000, "slow"),
        ] {
            assert_eq!(judge(&[ms], None).status, status, "{ms}");
        }
        assert_eq!(judge(&[], None).status, "stale");
    }

    #[test]
    fn only_recent_replies_decide_and_older_ones_become_history() {
        let at = 10_000_000_000;
        let model = replies(at, &[200, 190, 185], &[16_000, 18_000, 20_000]);
        let view = model.view(at, None);
        assert_eq!(view["status"], "stale");
        assert_eq!(view["recentReplies"], 0);
        assert_eq!(view["firstWordMs"], Value::Null);
        assert_eq!(view["earlierFirstWordMs"], 18_000);
        assert!(view["checkedAt"].is_string());
        let model = replies(at, &[200, 31, 29, 3], &[16_000, 18_000, 1_200, 1_600]);
        let view = model.view(at, None);
        assert_eq!(view["status"], "fast");
        assert_eq!(view["recentReplies"], 2);
        assert_eq!(view["lastFirstWordMs"], 1_600);
        let many: Vec<u64> = (0..14).map(|index| 20_000 - index * 1_000).collect();
        let minutes: Vec<i64> = (0..14).map(|index| 14 - index).collect();
        let view = replies(at, &minutes, &many).view(at, None);
        assert_eq!(view["recentReplies"], RECENT_REPLIES);
        assert_eq!(Model::default().view(at, None)["status"], "unknown");
    }

    #[test]
    fn one_slow_reply_does_not_flip_the_status_but_a_fresh_check_shows_at_once() {
        let at = 10_000_000_000;
        let mut model = replies(
            at,
            &[20, 15, 10, 5, 1],
            &[2_000, 2_500, 3_000, 2_200, 41_000],
        );
        assert_eq!(model.view(at, None)["status"], "fast");
        assert_eq!(model.view(at, None)["lastFirstWordMs"], 41_000);
        let slow = replies(at, &[20, 15, 10, 5], &[30_000, 28_000, 33_000, 31_000]);
        model.samples = slow.samples;
        assert_eq!(model.view(at, None)["status"], "slow");
        model.samples.push_back(Taken {
            at: at - 1_000,
            sample: Sample {
                first_word_ms: Some(900),
                total_ms: 1_400,
                tokens_per_second: None,
            },
        });
        assert_eq!(model.view(at, None)["status"], "slow");
        model.since = model.samples.back().map(|taken| taken.at);
        let view = model.view(at, None);
        assert_eq!(view["status"], "fast");
        assert_eq!(view["recentReplies"], 1);
        assert_eq!(view["samples"], 5);
    }

    #[test]
    fn a_full_provider_is_amber_even_when_the_last_reply_was_quick() {
        let quick = [1_500];
        assert_eq!(
            judge(&quick, Some(&load("full", Some(100.0)))).status,
            "full"
        );
        assert_eq!(
            judge(&quick, Some(&load("busy", Some(90.0)))).status,
            "full"
        );
        assert_eq!(
            judge(&quick, Some(&load("busy", Some(84.0)))).status,
            "fast"
        );
        assert_eq!(
            judge(&[8_000], Some(&load("busy", Some(89.0)))).status,
            "normal"
        );
        assert_eq!(judge(&[8_000], Some(&load("full", None))).status, "full");
        assert_eq!(judge(&quick, Some(&load("unknown", None))).status, "fast");
        let at = 10_000_000_000;
        let view = replies(at, &[2], &[1_500]).view(at, Some(&load("full", Some(97.0))));
        assert_eq!(view["status"], "full");
        assert_eq!(view["provider"]["percent"], 97.0);
        assert_eq!(view["provider"]["ageSeconds"], 12);
    }

    #[test]
    fn a_slow_reply_names_the_likely_cause_only_as_far_as_it_is_known() {
        let slow = [24_000];
        assert_eq!(
            judge(&slow, Some(&load("busy", Some(84.0)))),
            Judgement {
                status: "slow",
                cause: Some("busy")
            }
        );
        assert_eq!(
            judge(&slow, Some(&load("full", Some(95.0)))).cause,
            Some("full")
        );
        assert_eq!(
            judge(&slow, Some(&load("idle", Some(12.0)))).cause,
            Some("calm")
        );
        assert_eq!(
            judge(&slow, Some(&load("unknown", None))),
            Judgement {
                status: "slow",
                cause: None
            }
        );
        assert_eq!(
            judge(&slow, None),
            Judgement {
                status: "slow",
                cause: None
            }
        );
        let at = 10_000_000_000;
        let view = replies(at, &[2], &[24_000]).view(at, None);
        assert_eq!(view["status"], "slow");
        assert!(view.get("cause").is_none());
        assert!(view.get("provider").is_none());
    }

    #[test]
    fn the_line_under_a_reply_uses_the_same_slow_edge_as_the_row() {
        for (ms, noted) in [(14_900, false), (15_000, true)] {
            let route = Route {
                answered_by: "Kimi".to_string(),
                first_word: Some(Duration::from_millis(ms)),
                ..Route::default()
            };
            assert_eq!(note(&route, None, Lang::English).is_some(), noted, "{ms}");
        }
    }

    #[test]
    fn health_is_saved_without_message_content_and_survives_a_restart() {
        let store = store();
        let model = key("conn", "m");
        store.health.succeeded(
            &store,
            &model,
            Sample {
                first_word_ms: Some(700),
                total_ms: 1500,
                tokens_per_second: Some(55.0),
            },
        );
        store.health.failed(
            &store,
            &model,
            Kind::AtCapacity,
            Some(Duration::from_secs(90)),
            "overloaded: sk-abcdefghijklmnopqrstuvwxyz123456",
        );
        store.health.fresh_start(&store, &model);
        let saved = store.setting(SETTING).unwrap().to_string();
        assert!(!saved.contains("overloaded"));
        assert!(!saved.contains("sk-abc"));
        let fresh = Book::default();
        let view = fresh.view_of(&store, &model);
        assert_eq!(view["status"], "capacity");
        assert_eq!(view["samples"], 1);
        assert_eq!(view["recentReplies"], 1);
        assert!(view.get("reason").is_none());
    }

    #[test]
    fn the_line_under_a_reply_says_who_answered_and_why() {
        let route = Route {
            answered_by: "MiMo".to_string(),
            skipped: vec![Skip {
                name: "DeepSeek".to_string(),
                kind: Kind::AtCapacity,
                limit: None,
            }],
            ..Route::default()
        };
        assert_eq!(
            note(&route, None, Lang::English).unwrap().line,
            "DeepSeek is at capacity. Answered by MiMo."
        );
        let late = Route {
            answered_by: "B".to_string(),
            skipped: vec![Skip {
                name: "A".to_string(),
                kind: Kind::TooSlow,
                limit: Some(Duration::from_secs(40)),
            }],
            ..Route::default()
        };
        assert_eq!(
            note(&late, None, Lang::English).unwrap().line,
            "A took more than 40 s to start. Answered by B."
        );
        let slow = Route {
            answered_by: "Kimi".to_string(),
            first_word: Some(Duration::from_millis(24_200)),
            ..Route::default()
        };
        assert_eq!(
            note(&slow, Some(Duration::from_millis(400)), Lang::English)
                .unwrap()
                .line,
            "Kimi took 24 s to start; Nod’s own part took 0.4 s."
        );
        let quick = Route {
            answered_by: "Kimi".to_string(),
            first_word: Some(Duration::from_millis(900)),
            ..Route::default()
        };
        assert_eq!(note(&quick, None, Lang::English), None);
    }
    #[test]
    fn the_status_line_and_the_note_follow_the_chat_language() {
        let skip = Skip {
            name: "DeepSeek".to_string(),
            kind: Kind::AtCapacity,
            limit: None,
        };
        let line = status_line(&skip, "MiMo");
        assert_eq!(line, "DeepSeek is at capacity. Trying MiMo.");
        let arabic = Lang::Arabic.localize(&line);
        assert_ne!(arabic, line);
        assert!(
            arabic.contains("DeepSeek") && arabic.contains("MiMo"),
            "{arabic}"
        );
        let route = Route {
            answered_by: "Claude".to_string(),
            skipped: vec![
                Skip {
                    name: "A".to_string(),
                    kind: Kind::NoPictures,
                    limit: None,
                },
                Skip {
                    name: "B".to_string(),
                    kind: Kind::TooSlow,
                    limit: Some(Duration::from_secs(40)),
                },
            ],
            ..Route::default()
        };
        let english = note(&route, None, Lang::English).unwrap().line;
        assert_eq!(
            english,
            "A cannot see pictures, B took more than 40 s to start. Answered by Claude."
        );
        let arabic = note(&route, None, Lang::Arabic).unwrap().line;
        assert!(
            arabic.contains("Claude") && arabic.contains("40"),
            "{arabic}"
        );
        assert!(
            !arabic.contains("Answered by") && !arabic.contains("cannot see"),
            "{arabic}"
        );
        let advice = localize_error(&format!("DeepSeek: busy. {NO_BACKUP_ADVICE}"), Lang::Arabic);
        assert!(!advice.contains("Choose a backup"), "{advice}");
        assert!(advice.contains("DeepSeek: busy."), "{advice}");
    }
}
