//! The model list: one call per wire format and a ten-minute cache.

use std::time::{Duration, Instant};

use serde_json::Value;

use super::error::ProviderError;
use super::wire::Wire;

/// How long a fetched list is reused (`models.rs:24-45` in the old app).
pub(crate) const CACHE_TTL: Duration = Duration::from_secs(600);

/// One model a provider offers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelInfo {
    /// The id to send in a request.
    pub id: String,
    /// A friendlier name, when the provider gives one.
    pub display_name: Option<String>,
}

/// Reads a model-list reply.
pub(crate) fn parse_models(wire: Wire, body: &[u8]) -> Result<Vec<ModelInfo>, ProviderError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ProviderError::malformed("the model list was not JSON"))?;
    let (list, id_key) = match wire {
        Wire::Anthropic | Wire::OpenAi => (value.get("data"), "id"),
        Wire::Ollama => (value.get("models"), "name"),
    };
    let items = list
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed("the model list had no models"))?;
    let mut models: Vec<ModelInfo> = items
        .iter()
        .filter_map(|item| {
            let id = item.get(id_key).and_then(Value::as_str)?;
            Some(ModelInfo {
                id: id.to_owned(),
                display_name: item
                    .get("display_name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

/// The last list fetched and when.
#[derive(Default)]
pub(crate) struct ModelCache {
    entry: Option<(Instant, Vec<ModelInfo>)>,
}

impl ModelCache {
    pub(crate) fn get(&self, now: Instant) -> Option<Vec<ModelInfo>> {
        self.entry
            .as_ref()
            .filter(|(at, _)| now.saturating_duration_since(*at) < CACHE_TTL)
            .map(|(_, models)| models.clone())
    }

    pub(crate) fn put(&mut self, now: Instant, models: Vec<ModelInfo>) {
        self.entry = Some((now, models));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_wire_format_lists_its_models() {
        let anthropic = br#"{"data":[{"id":"claude-b","display_name":"B"},{"id":"claude-a"}]}"#;
        let models = parse_models(Wire::Anthropic, anthropic).unwrap();
        assert_eq!(models[0].id, "claude-a");
        assert_eq!(models[1].display_name.as_deref(), Some("B"));
        let ollama = br#"{"models":[{"name":"llama3:8b"}]}"#;
        assert_eq!(
            parse_models(Wire::Ollama, ollama).unwrap()[0].id,
            "llama3:8b"
        );
        assert!(parse_models(Wire::OpenAi, b"{}").is_err());
        assert!(parse_models(Wire::OpenAi, b"nope").is_err());
    }

    #[test]
    fn the_cache_holds_for_ten_minutes() {
        let mut cache = ModelCache::default();
        let start = Instant::now();
        assert!(cache.get(start).is_none());
        cache.put(start, vec![]);
        assert!(cache.get(start + Duration::from_secs(599)).is_some());
        assert!(cache.get(start + Duration::from_secs(600)).is_none());
    }
}
