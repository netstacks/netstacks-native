//! Answers kept for a while, so hovering the same token twice asks once.

use std::collections::HashMap;
use std::time::Duration;

use nsn_backend::{EnrichSource, Outcome};
use tokio::time::Instant;

/// How long an answer is kept (the old app's: `docs/11` M2-T4).
pub const TTL: Duration = Duration::from_secs(300);

/// The most answers kept; the oldest go first.
const CAPACITY: usize = 512;

/// What was asked: a source and a normalised token value.
type Key = (EnrichSource, String);

/// Answers by what was asked, each with when it was stored.
#[derive(Default)]
pub struct Cache {
    entries: HashMap<Key, (Instant, Outcome)>,
}

impl Cache {
    /// The answer to `source` about `value`, if one was stored less than
    /// [`TTL`] ago.
    pub fn get(&self, source: EnrichSource, value: &str) -> Option<Outcome> {
        let (stored, outcome) = self.entries.get(&(source, value.to_owned()))?;
        (stored.elapsed() < TTL).then(|| outcome.clone())
    }

    /// Keep an answer. A failure is not kept: the next hover tries again.
    pub fn put(&mut self, source: EnrichSource, value: &str, outcome: &Outcome) {
        if matches!(outcome, Outcome::Failed(_)) {
            return;
        }
        let now = Instant::now();
        if self.entries.len() >= CAPACITY {
            self.entries.retain(|_, (stored, _)| now - *stored < TTL);
        }
        if self.entries.len() >= CAPACITY
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (stored, _))| *stored)
                .map(|(key, _)| key.clone())
        {
            self.entries.remove(&oldest);
        }
        self.entries
            .insert((source, value.to_owned()), (now, outcome.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found() -> Outcome {
        Outcome::NotFound("none".to_owned())
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_lives_for_300_seconds() {
        let mut cache = Cache::default();
        cache.put(EnrichSource::Dns, "10.0.0.1", &found());
        tokio::time::advance(Duration::from_secs(299)).await;
        assert_eq!(cache.get(EnrichSource::Dns, "10.0.0.1"), Some(found()));
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(cache.get(EnrichSource::Dns, "10.0.0.1"), None);
    }

    #[tokio::test(start_paused = true)]
    async fn answers_are_per_source_and_per_value() {
        let mut cache = Cache::default();
        cache.put(EnrichSource::Dns, "10.0.0.1", &found());
        assert_eq!(cache.get(EnrichSource::Asn, "10.0.0.1"), None);
        assert_eq!(cache.get(EnrichSource::Dns, "10.0.0.2"), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_is_not_kept() {
        let mut cache = Cache::default();
        cache.put(EnrichSource::Dns, "x", &Outcome::Failed("down".to_owned()));
        assert_eq!(cache.get(EnrichSource::Dns, "x"), None);
    }

    #[tokio::test(start_paused = true)]
    async fn the_oldest_answer_goes_when_the_cache_is_full() {
        let mut cache = Cache::default();
        for number in 0..CAPACITY {
            cache.put(EnrichSource::Dns, &number.to_string(), &found());
            tokio::time::advance(Duration::from_millis(1)).await;
        }
        cache.put(EnrichSource::Dns, "new", &found());
        assert_eq!(cache.get(EnrichSource::Dns, "0"), None);
        assert!(cache.get(EnrichSource::Dns, "1").is_some());
        assert!(cache.get(EnrichSource::Dns, "new").is_some());
        assert_eq!(cache.entries.len(), CAPACITY);
    }
}
