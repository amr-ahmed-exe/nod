use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::time::Duration;

pub const BIFROST_DATASHEET: &str = "https://getbifrost.ai/datasheet";
const DATASHEET_BYTES: u64 = 20_000_000;
const DATASHEET_TIMEOUT: Duration = Duration::from_secs(30);
const TIER_TOKENS: [u64; 4] = [100_000, 128_000, 200_000, 272_000];
const RATE_FIELDS: [(&str, &str); 4] = [
    ("input", "input_cost_per_token"),
    ("output", "output_cost_per_token"),
    ("cacheRead", "cache_read_input_token_cost"),
    ("cacheWrite", "cache_creation_input_token_cost"),
];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RoundUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub billed: Option<f64>,
    pub bytes: u64,
    pub headers_ms: u64,
    pub first_ms: u64,
    pub model_ms: u64,
    pub tool_ms: u64,
    pub calls: u64,
}

fn count(value: Option<&Value>) -> u64 {
    value.and_then(Value::as_u64).unwrap_or(0)
}

fn billed(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|cost| cost.is_finite() && *cost >= 0.0)
}

impl RoundUsage {
    pub fn total_input(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }

    pub fn is_empty(&self) -> bool {
        self.total_input() == 0 && self.output == 0
    }

    pub fn from_openai(usage: &Value) -> RoundUsage {
        let prompt = count(usage.get("prompt_tokens"));
        let details = usage.get("prompt_tokens_details");
        let cache_read = count(details.and_then(|d| d.get("cached_tokens")));
        let cache_write = count(details.and_then(|d| d.get("cache_write_tokens")));
        RoundUsage {
            input: prompt.saturating_sub(cache_read + cache_write),
            output: count(usage.get("completion_tokens")),
            cache_read,
            cache_write,
            billed: billed(usage.get("cost")),
            ..RoundUsage::default()
        }
    }

    pub fn from_anthropic(usage: &Value) -> RoundUsage {
        RoundUsage {
            input: count(usage.get("input_tokens")),
            output: count(usage.get("output_tokens")),
            cache_read: count(usage.get("cache_read_input_tokens")),
            cache_write: count(usage.get("cache_creation_input_tokens")),
            billed: None,
            ..RoundUsage::default()
        }
    }

    pub fn from_gemini(usage: &Value) -> RoundUsage {
        let prompt = count(usage.get("promptTokenCount"));
        let cache_read = count(usage.get("cachedContentTokenCount"));
        RoundUsage {
            input: prompt.saturating_sub(cache_read),
            output: count(usage.get("candidatesTokenCount"))
                + count(usage.get("thoughtsTokenCount")),
            cache_read,
            cache_write: 0,
            billed: None,
            ..RoundUsage::default()
        }
    }

    pub fn keep_larger(&mut self, other: RoundUsage) {
        if other.total_input() + other.output >= self.total_input() + self.output {
            let kept = other.billed.or(self.billed);
            *self = other;
            self.billed = kept;
        } else if self.billed.is_none() {
            self.billed = other.billed;
        }
    }
}

fn rate(map: &Value, name: &str) -> Option<f64> {
    map.get(name)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
}

fn round_catalog_cost(pricing: &Value, usage: &RoundUsage) -> Option<f64> {
    let total_input = usage.total_input();
    let tier = pricing
        .get("tiers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|tier| {
            tier.get("inputTokensAbove")
                .and_then(Value::as_u64)
                .is_some_and(|above| total_input > above)
        })
        .max_by_key(|tier| tier.get("inputTokensAbove").and_then(Value::as_u64));
    let pick = |name: &str| {
        tier.and_then(|tier| rate(tier, name))
            .or_else(|| rate(pricing, name))
    };
    let input = pick("input")?;
    let output = pick("output")?;
    let cache_read = pick("cacheRead").unwrap_or(input);
    let cache_write = pick("cacheWrite").unwrap_or(input);
    Some(
        (usage.input as f64 * input
            + usage.output as f64 * output
            + usage.cache_read as f64 * cache_read
            + usage.cache_write as f64 * cache_write)
            / 1_000_000.0,
    )
}

pub struct Costed {
    pub usd: f64,
    pub reported: bool,
}

pub fn price_rounds(pricing: Option<&Value>, rounds: &[RoundUsage]) -> Option<Costed> {
    let mut usd = 0.0;
    let mut reported = !rounds.is_empty();
    for round in rounds {
        if let Some(cost) = round.billed {
            usd += cost;
            continue;
        }
        reported = false;
        if round.is_empty() {
            continue;
        }
        usd += round_catalog_cost(pricing?, round)?;
    }
    Some(Costed { usd, reported })
}

fn is_rate_key(key: &str) -> bool {
    RATE_FIELDS.iter().any(|(_, field)| {
        key.strip_prefix(field).is_some_and(|suffix| {
            suffix.is_empty()
                || TIER_TOKENS
                    .iter()
                    .any(|tokens| suffix == format!("_above_{}k_tokens", tokens / 1000))
        })
    })
}

struct Entry {
    provider: Option<String>,
    mode: Option<String>,
    rates: HashMap<String, f64>,
}

struct Lenient(Option<Entry>);

struct EntryVisitor;

impl<'de> Visitor<'de> for EntryVisitor {
    type Value = Lenient;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a price entry")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Lenient, A::Error> {
        let mut entry = Entry {
            provider: None,
            mode: None,
            rates: HashMap::new(),
        };
        while let Some(key) = map.next_key::<String>()? {
            if key == "provider" || key == "mode" || is_rate_key(&key) {
                let value: Value = map.next_value()?;
                match (key.as_str(), &value) {
                    ("provider", Value::String(text)) => entry.provider = Some(text.to_lowercase()),
                    ("mode", Value::String(text)) => entry.mode = Some(text.to_lowercase()),
                    (_, Value::Number(number)) => {
                        if let Some(parsed) = number.as_f64().filter(|n| *n >= 0.0) {
                            entry.rates.insert(key, parsed);
                        }
                    }
                    _ => {}
                }
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        let priced = entry.rates.contains_key("input_cost_per_token")
            && entry.rates.contains_key("output_cost_per_token");
        Ok(Lenient(priced.then_some(entry)))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Lenient, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Lenient(None))
    }

    fn visit_bool<E>(self, _: bool) -> Result<Lenient, E> {
        Ok(Lenient(None))
    }

    fn visit_i64<E>(self, _: i64) -> Result<Lenient, E> {
        Ok(Lenient(None))
    }

    fn visit_u64<E>(self, _: u64) -> Result<Lenient, E> {
        Ok(Lenient(None))
    }

    fn visit_f64<E>(self, _: f64) -> Result<Lenient, E> {
        Ok(Lenient(None))
    }

    fn visit_str<E>(self, _: &str) -> Result<Lenient, E> {
        Ok(Lenient(None))
    }

    fn visit_unit<E>(self) -> Result<Lenient, E> {
        Ok(Lenient(None))
    }
}

impl<'de> Deserialize<'de> for Lenient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Lenient, D::Error> {
        deserializer.deserialize_any(EntryVisitor)
    }
}

#[derive(Default)]
pub struct PriceIndex {
    entries: HashMap<String, (u32, Entry)>,
}

struct IndexVisitor;

impl<'de> Visitor<'de> for IndexVisitor {
    type Value = PriceIndex;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a price sheet")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PriceIndex, A::Error> {
        let mut index = PriceIndex::default();
        while let Some(raw_key) = map.next_key::<String>()? {
            let Lenient(entry) = map.next_value()?;
            if let Some(entry) = entry {
                index.add(&raw_key.to_lowercase(), entry);
            }
        }
        Ok(index)
    }
}

impl<'de> Deserialize<'de> for PriceIndex {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<PriceIndex, D::Error> {
        deserializer.deserialize_map(IndexVisitor)
    }
}

fn normalized_provider(name: &str) -> String {
    if name.contains("together") {
        return "together_ai".to_string();
    }
    if name.contains("vertex_ai") || name == "google-vertex" {
        return "vertex".to_string();
    }
    [
        ("bedrock", "bedrock"),
        ("cohere", "cohere"),
        ("runwayml", "runway"),
        ("fireworks_ai", "fireworks"),
        ("github_copilot", "github-copilot"),
    ]
    .iter()
    .find(|(part, _)| name.contains(part))
    .map_or_else(|| name.to_string(), |(_, mapped)| (*mapped).to_string())
}

fn rank(entry: &Entry, source: u32) -> u32 {
    let mode = entry.mode.as_deref();
    let chat = u32::from(!matches!(mode, None | Some("chat") | Some("responses")));
    let kind = match mode {
        Some("chat") => 0,
        Some("responses") => 1,
        None => 2,
        Some(_) => 3,
    };
    chat * 16 + source * 4 + kind
}

impl PriceIndex {
    fn set(&mut self, key: String, entry: &Entry, source: u32) {
        let new_rank = rank(entry, source);
        if self
            .entries
            .get(&key)
            .is_some_and(|(existing, _)| new_rank >= *existing)
        {
            return;
        }
        self.entries.insert(
            key,
            (
                new_rank,
                Entry {
                    provider: entry.provider.clone(),
                    mode: entry.mode.clone(),
                    rates: entry.rates.clone(),
                },
            ),
        );
    }

    fn add(&mut self, key: &str, entry: Entry) {
        self.set(key.to_string(), &entry, 0);
        let Some(provider) = entry.provider.clone() else {
            return;
        };
        let normalized = normalized_provider(&provider);
        let name = key
            .strip_prefix(&format!("{provider}/"))
            .unwrap_or(key)
            .to_string();
        self.set(
            format!("{normalized}/{name}"),
            &entry,
            if normalized == provider { 1 } else { 2 },
        );
    }

    pub fn pricing(&self, model: &str) -> Option<Value> {
        let id = model.to_lowercase();
        let found = self.entries.get(&id).or_else(|| {
            let (provider, name) = id
                .split_once('/')
                .filter(|(provider, _)| !provider.is_empty())?;
            self.entries
                .get(&format!("{}/{}", normalized_provider(provider), name))
        });
        let (_, entry) = found?;
        Some(entry_pricing(entry))
    }
}

fn entry_pricing(entry: &Entry) -> Value {
    let per_million = |suffix: &str, field: &str| {
        entry
            .rates
            .get(&format!("{field}{suffix}"))
            .map(|value| value * 1_000_000.0)
    };
    let mut base = serde_json::Map::new();
    for (name, field) in RATE_FIELDS {
        if let Some(value) = per_million("", field) {
            base.insert(name.to_string(), json!(value));
        }
    }
    let tiers: Vec<Value> = TIER_TOKENS
        .iter()
        .filter_map(|tokens| {
            let suffix = format!("_above_{}k_tokens", tokens / 1000);
            per_million(&suffix, "input_cost_per_token")?;
            let mut tier = serde_json::Map::new();
            tier.insert("inputTokensAbove".to_string(), json!(tokens));
            for (name, field) in RATE_FIELDS {
                if let Some(value) = per_million(&suffix, field) {
                    tier.insert(name.to_string(), json!(value));
                }
            }
            Some(Value::Object(tier))
        })
        .collect();
    if !tiers.is_empty() {
        base.insert("tiers".to_string(), Value::Array(tiers));
    }
    Value::Object(base)
}

struct Capped<R> {
    inner: R,
    read: u64,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buf)?;
        self.read += count as u64;
        if self.read > DATASHEET_BYTES {
            return Err(std::io::Error::other(format!(
                "the price sheet is larger than {DATASHEET_BYTES} bytes"
            )));
        }
        Ok(count)
    }
}

pub fn fetch_index(url: &str) -> Result<PriceIndex, String> {
    let target = crate::runtime::outbound::resolve_and_validate(
        url,
        crate::runtime::outbound::RequestClass::ModelProvider,
        true,
        true,
    )
    .map_err(|error| error.to_string())?;
    let agent = target.pinned_agent(Duration::from_secs(10), DATASHEET_TIMEOUT);
    let response = agent.get(url).call().map_err(|error| {
        crate::runtime::errors::redact_url_queries(&format!(
            "Could not load the price sheet from {url}: {error}"
        ))
    })?;
    if response.status() != 200 {
        return Err(format!(
            "The price sheet at {url} answered with status {}.",
            response.status()
        ));
    }
    let reader = Capped {
        inner: response.into_reader(),
        read: 0,
    };
    serde_json::from_reader(std::io::BufReader::new(reader))
        .map_err(|error| format!("The price sheet at {url} could not be read: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet() -> PriceIndex {
        serde_json::from_value(json!({
            "sample_spec": "ignored",
            "gpt-5": {
                "provider": "openai",
                "mode": "chat",
                "input_cost_per_token": 0.000001,
                "output_cost_per_token": 0.000004,
                "cache_read_input_token_cost": 0.0000001,
                "input_cost_per_token_above_200k_tokens": 0.000002,
                "output_cost_per_token_above_200k_tokens": 0.000006,
                "supports_vision": true
            },
            "together_ai/meta/llama": {
                "provider": "together_ai",
                "mode": "chat",
                "input_cost_per_token": 0.0000002,
                "output_cost_per_token": 0.0000003
            },
            "vertex_ai/gemini": {
                "provider": "vertex_ai-language-models",
                "mode": "embedding",
                "input_cost_per_token": 0.5,
                "output_cost_per_token": 0.5
            },
            "gemini": {
                "provider": "vertex_ai-language-models",
                "mode": "chat",
                "input_cost_per_token": 0.000001,
                "output_cost_per_token": 0.000002
            },
            "broken": { "input_cost_per_token": "free" }
        }))
        .unwrap()
    }

    #[test]
    fn a_tiered_price_picks_the_band_for_the_request_size() {
        let pricing = sheet().pricing("GPT-5").unwrap();
        let small = RoundUsage {
            input: 1000,
            output: 1000,
            ..RoundUsage::default()
        };
        let large = RoundUsage {
            input: 150_000,
            cache_read: 100_000,
            output: 1000,
            ..RoundUsage::default()
        };
        let small_cost = price_rounds(Some(&pricing), &[small]).unwrap().usd;
        let large_cost = price_rounds(Some(&pricing), &[large]).unwrap().usd;
        assert!((small_cost - 0.005).abs() < 1e-9, "{small_cost}");
        let expected = (150_000.0 * 2.0 + 1000.0 * 6.0 + 100_000.0 * 0.1) / 1_000_000.0;
        assert!((large_cost - expected).abs() < 1e-9, "{large_cost}");
    }

    #[test]
    fn a_provider_billed_cost_wins_over_the_catalog_price() {
        let pricing = json!({ "input": 1.0, "output": 1.0 });
        let round = RoundUsage {
            input: 1_000_000,
            billed: Some(0.25),
            ..RoundUsage::default()
        };
        let costed = price_rounds(Some(&pricing), &[round]).unwrap();
        assert_eq!(costed.usd, 0.25);
        assert!(costed.reported);
    }

    #[test]
    fn a_model_without_a_price_is_unpriced_not_zero() {
        let round = RoundUsage {
            input: 10,
            output: 10,
            ..RoundUsage::default()
        };
        assert!(price_rounds(None, &[round]).is_none());
        assert!(price_rounds(Some(&json!({ "input": 1.0 })), &[round]).is_none());
    }

    #[test]
    fn cache_tokens_use_their_own_rates_and_default_to_the_input_rate() {
        let pricing = json!({ "input": 10.0, "output": 20.0, "cacheRead": 1.0 });
        let round = RoundUsage {
            input: 1_000_000,
            output: 0,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
            billed: None,
            ..Default::default()
        };
        assert_eq!(price_rounds(Some(&pricing), &[round]).unwrap().usd, 21.0);
    }

    #[test]
    fn the_index_ranks_chat_over_other_modes_and_skips_unpriced_entries() {
        let index = sheet();
        assert!(index.pricing("broken").is_none());
        assert!(index.pricing("sample_spec").is_none());
        let gemini = index.pricing("vertex/gemini").unwrap();
        assert_eq!(gemini["input"], json!(1.0));
        let together = index.pricing("together/meta/llama").unwrap();
        assert!((together["input"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    }

    #[test]
    fn openai_usage_splits_cached_tokens_and_keeps_the_billed_cost() {
        let round = RoundUsage::from_openai(&json!({
            "prompt_tokens": 100,
            "completion_tokens": 7,
            "prompt_tokens_details": { "cached_tokens": 60, "cache_write_tokens": 10 },
            "cost": 0.0042
        }));
        assert_eq!(
            (
                round.input,
                round.cache_read,
                round.cache_write,
                round.output
            ),
            (30, 60, 10, 7)
        );
        assert_eq!(round.billed, Some(0.0042));
    }
}
