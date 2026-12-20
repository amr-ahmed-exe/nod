use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub vision: Option<bool>,
    pub purpose: Option<&'static str>,
    pub context: Option<u64>,
}

const CONTEXT_FIELDS: [&str; 8] = [
    "/context_length",
    "/context_window",
    "/max_context_length",
    "/max_model_len",
    "/max_input_tokens",
    "/inputTokenLimit",
    "/metadata/context_length",
    "/top_provider/context_length",
];

const PURPOSES: [(&str, &str); 14] = [
    ("embed", "embedding"),
    ("rerank", "reranking"),
    ("moderat", "moderation"),
    ("classif", "decision"),
    ("decision", "decision"),
    ("text-to-speech", "speech"),
    ("tts", "speech"),
    ("speech", "speech"),
    ("transcri", "speech"),
    ("stt", "speech"),
    ("text-to-image", "image"),
    ("image-generation", "image"),
    ("text-to-video", "image"),
    ("ocr", "document"),
];

const NAME_PURPOSES: [(&str, &str); 9] = [
    ("embed", "embedding"),
    ("rerank", "reranking"),
    ("decider", "decision"),
    ("decision", "decision"),
    ("classifier", "decision"),
    ("gliner", "decision"),
    ("-guard", "moderation"),
    ("moderation", "moderation"),
    ("whisper", "speech"),
];

pub fn purpose_label(purpose: &str) -> &'static str {
    match purpose {
        "embedding" => "an embedding model",
        "reranking" => "a reranking model",
        "decision" => "a decision or classifier model",
        "speech" => "a speech model",
        "moderation" => "a moderation model",
        "image" => "an image or video generation model",
        "document" => "a document reading model",
        _ => "a model that cannot chat",
    }
}

fn lower_strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_ascii_lowercase)
            .collect(),
        Some(Value::String(text)) => vec![text.to_ascii_lowercase()],
        _ => Vec::new(),
    }
}

fn flag(item: &Value, names: &[&str]) -> Option<bool> {
    names
        .iter()
        .find_map(|name| item.get(*name).and_then(Value::as_bool))
}

fn mentions_image(words: &[String]) -> bool {
    words.iter().any(|word| word.contains("image"))
}

fn modality_vision(item: &Value) -> Option<bool> {
    for pointer in [
        "/architecture/input_modalities",
        "/input_modalities",
        "/inputModalities",
        "/modalities/input",
        "/supported_input_modalities",
        "/input_types",
    ] {
        if let Some(found) = item.pointer(pointer).filter(|found| found.is_array()) {
            return Some(mentions_image(&lower_strings(Some(found))));
        }
    }
    let modality = item
        .pointer("/architecture/modality")
        .or_else(|| item.get("modality"))
        .and_then(Value::as_str)?
        .to_ascii_lowercase();
    let input = modality.split("->").next().unwrap_or_default();
    Some(input.contains("image"))
}

fn capability_vision(item: &Value) -> Option<bool> {
    match item.get("capabilities")? {
        Value::Object(map) => map
            .get("vision")
            .and_then(Value::as_bool)
            .or_else(|| map.get("image").and_then(Value::as_bool))
            .or_else(|| {
                map.get("image_input")
                    .and_then(|value| value.get("supported"))
                    .and_then(Value::as_bool)
            }),
        Value::Array(items) if !items.is_empty() => Some(
            items
                .iter()
                .filter_map(Value::as_str)
                .any(|word| word.eq_ignore_ascii_case("vision")),
        ),
        _ => None,
    }
}

fn provider_vision(item: &Value) -> Option<bool> {
    let flags: Vec<bool> = item
        .get("providers")?
        .as_array()?
        .iter()
        .filter_map(|provider| provider.get("vision").and_then(Value::as_bool))
        .collect();
    (!flags.is_empty()).then(|| flags.contains(&true))
}

fn tag_vision(item: &Value) -> bool {
    let kinds: Vec<String> = ["model_type", "type", "kind", "task", "pipeline_tag"]
        .iter()
        .flat_map(|name| lower_strings(item.get(*name)))
        .collect();
    let tags: Vec<String> = ["/metadata/tags", "/tags", "/features"]
        .iter()
        .flat_map(|pointer| lower_strings(item.pointer(pointer)))
        .collect();
    kinds.iter().any(|kind| {
        matches!(
            kind.as_str(),
            "vlm" | "vision" | "multimodal" | "image-text-to-text" | "vision-language"
        )
    }) || tags
        .iter()
        .any(|tag| matches!(tag.as_str(), "vision" | "image" | "multimodal" | "vlm"))
}

fn vision_of(item: &Value) -> Option<bool> {
    let flag = flag(
        item,
        &[
            "supports_image_input",
            "supportsImageInput",
            "supports_vision",
            "supportsVision",
            "supports_images",
            "vision",
            "is_vision",
        ],
    );
    let listed = [
        flag,
        modality_vision(item),
        capability_vision(item),
        provider_vision(item),
    ];
    if tag_vision(item) || listed.contains(&Some(true)) {
        return Some(true);
    }
    listed.contains(&Some(false)).then_some(false)
}

fn purpose_of_words(words: &[String]) -> Option<&'static str> {
    PURPOSES.iter().find_map(|(part, purpose)| {
        words
            .iter()
            .any(|word| word.contains(part))
            .then_some(*purpose)
    })
}

fn purpose_of(item: &Value) -> Option<&'static str> {
    let kinds: Vec<String> = ["model_type", "type", "kind", "task", "pipeline_tag"]
        .iter()
        .flat_map(|name| lower_strings(item.get(*name)))
        .collect();
    if let Some(purpose) = purpose_of_words(&kinds) {
        return Some(purpose);
    }
    if flag(item, &["supports_chat", "supportsChat"]) == Some(false) {
        return Some("other");
    }
    match item.get("capabilities") {
        Some(Value::Object(map)) => {
            if map.get("completion_chat").and_then(Value::as_bool) == Some(false) {
                let classifies = map.get("classification").and_then(Value::as_bool) == Some(true);
                return Some(if classifies { "decision" } else { "other" });
            }
            if map.get("embedding").and_then(Value::as_bool) == Some(true)
                && map.get("completion").and_then(Value::as_bool) != Some(true)
            {
                return Some("embedding");
            }
        }
        Some(Value::Array(items)) => {
            let words = lower_strings(item.get("capabilities"));
            let chats = words
                .iter()
                .any(|word| matches!(word.as_str(), "completion" | "chat"));
            if !items.is_empty() && !chats {
                return Some(purpose_of_words(&words).unwrap_or("other"));
            }
        }
        _ => {}
    }
    for name in [
        "supported_endpoints",
        "endpoints",
        "supported_endpoint_types",
    ] {
        let endpoints = lower_strings(item.get(name));
        let chats = endpoints.iter().any(|endpoint| {
            ["chat", "completion", "responses", "messages"]
                .iter()
                .any(|part| endpoint.contains(part))
        });
        if item.get(name).is_some_and(Value::is_array) && !endpoints.is_empty() && !chats {
            return Some("other");
        }
    }
    let outputs = lower_strings(
        item.pointer("/architecture/output_modalities")
            .or_else(|| item.get("output")),
    );
    if !outputs.is_empty() && !outputs.iter().any(|word| word == "text") {
        return Some(output_purpose(&outputs));
    }
    None
}

fn output_purpose(outputs: &[String]) -> &'static str {
    let says = |parts: &[&str]| {
        outputs
            .iter()
            .any(|word| parts.iter().any(|part| word.contains(part)))
    };
    if says(&["audio", "speech"]) {
        "speech"
    } else if says(&["decision", "label", "class"]) {
        "decision"
    } else if says(&["embedding", "vector"]) {
        "embedding"
    } else if says(&["image", "video"]) {
        "image"
    } else {
        "other"
    }
}

pub fn name_purpose(id: &str) -> Option<&'static str> {
    let id = id.to_ascii_lowercase();
    NAME_PURPOSES
        .iter()
        .find_map(|(part, purpose)| id.contains(part).then_some(*purpose))
}

fn context_of(item: &Value) -> Option<u64> {
    CONTEXT_FIELDS.iter().find_map(|pointer| {
        item.pointer(pointer)
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
    })
}

pub fn read(item: &Value) -> Facts {
    Facts {
        vision: vision_of(item),
        purpose: purpose_of(item).or_else(|| name_purpose(item.get("id")?.as_str()?)),
        context: context_of(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vision(item: Value) -> Option<bool> {
        read(&item).vision
    }

    #[test]
    fn every_common_picture_field_shape_is_read() {
        assert_eq!(
            vision(json!({ "architecture": { "input_modalities": ["text", "image"] } })),
            Some(true)
        );
        assert_eq!(
            vision(json!({ "architecture": { "input_modalities": ["text"] } })),
            Some(false)
        );
        assert_eq!(
            vision(json!({ "architecture": { "modality": "text+image->text" } })),
            Some(true)
        );
        assert_eq!(
            vision(json!({ "capabilities": { "vision": true, "completion_chat": true } })),
            Some(true)
        );
        assert_eq!(
            vision(json!({ "capabilities": { "image_input": { "supported": false } } })),
            Some(false)
        );
        assert_eq!(
            vision(json!({ "capabilities": ["completion", "vision", "tools"] })),
            Some(true)
        );
        assert_eq!(
            vision(json!({ "capabilities": ["completion", "tools"] })),
            Some(false)
        );
        assert_eq!(vision(json!({ "supportsImageInput": true })), Some(true));
        assert_eq!(
            vision(json!({ "supports_image_input": false })),
            Some(false)
        );
        assert_eq!(vision(json!({ "model_type": "vlm" })), Some(true));
        assert_eq!(
            vision(json!({ "metadata": { "tags": ["vision", "reasoning_effort"] } })),
            Some(true)
        );
        assert_eq!(
            vision(json!({ "providers": [{ "vision": false }, { "vision": true }] })),
            Some(true)
        );
        assert_eq!(
            vision(json!({ "providers": [{ "vision": false }] })),
            Some(false)
        );
        assert_eq!(
            vision(json!({ "type": "llm", "capabilities": { "vision": true } })),
            Some(true)
        );
    }

    #[test]
    fn a_model_that_says_nothing_about_pictures_stays_unknown() {
        assert_eq!(
            vision(json!({ "id": "DeepSeek-V4.1-Flash", "object": "model" })),
            None
        );
        assert_eq!(vision(json!({ "id": "x", "model_type": "llm" })), None);
        assert_eq!(vision(json!({ "id": "x", "owned_by": "google" })), None);
    }

    #[test]
    fn models_that_cannot_chat_are_found_from_fields_and_clear_name_parts() {
        let purpose = |item: Value| read(&item).purpose;
        assert_eq!(purpose(json!({ "type": "embedding" })), Some("embedding"));
        assert_eq!(
            purpose(json!({ "model_type": "rerank" })),
            Some("reranking")
        );
        assert_eq!(
            purpose(json!({ "kind": "EMBEDDING_MODEL" })),
            Some("embedding")
        );
        assert_eq!(purpose(json!({ "type": "audio" })), None);
        assert_eq!(purpose(json!({ "type": "text-to-speech" })), Some("speech"));
        assert_eq!(
            purpose(
                json!({ "capabilities": { "completion_chat": false, "classification": true } })
            ),
            Some("decision")
        );
        assert_eq!(
            purpose(json!({ "capabilities": ["embedding"] })),
            Some("embedding")
        );
        assert_eq!(purpose(json!({ "supports_chat": false })), Some("other"));
        assert_eq!(
            purpose(json!({ "supported_endpoints": ["/v1/embeddings"] })),
            Some("other")
        );
        assert_eq!(
            purpose(json!({ "supported_endpoints": ["/v1/chat/completions"] })),
            None
        );
        assert_eq!(
            purpose(json!({ "architecture": { "output_modalities": ["image"] } })),
            Some("image")
        );
        assert_eq!(
            purpose(
                json!({ "architecture": { "output_modalities": ["decision"] }, "output": ["decision"] })
            ),
            Some("decision")
        );
        assert_eq!(
            purpose(json!({ "architecture": { "output_modalities": ["audio"] } })),
            Some("speech")
        );
        assert_eq!(
            purpose(
                json!({ "architecture": { "input_modalities": ["text", "image"], "output_modalities": ["text"] } })
            ),
            None
        );
        assert_eq!(
            purpose(json!({ "id": "nvidia/nemotron-3.5-decision-8b" })),
            Some("decision")
        );
        assert_eq!(
            purpose(json!({ "id": "perplexity-ai/pplx-decider-v1.3" })),
            Some("decision")
        );
        assert_eq!(purpose(json!({ "id": "DeepSeek-V4.1-Flash" })), None);
        assert_eq!(
            purpose(json!({ "id": "Clef", "type": "llm", "capabilities": { "vision": true } })),
            None
        );
    }

    #[test]
    fn the_context_size_is_read_from_the_common_fields() {
        for item in [
            json!({ "context_length": 8192 }),
            json!({ "context_window": 8192 }),
            json!({ "max_context_length": 8192 }),
            json!({ "max_model_len": 8192 }),
            json!({ "metadata": { "context_length": 8192 } }),
        ] {
            assert_eq!(read(&item).context, Some(8192));
        }
        assert_eq!(read(&json!({ "context_length": 0 })).context, None);
    }
}
