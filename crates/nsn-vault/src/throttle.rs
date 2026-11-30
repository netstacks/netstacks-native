//! The unlock cooldown: five failures, then 60 s, doubling to 15 minutes.

use std::time::Duration;

use tokio::time::Instant;

/// Consecutive wrong passwords allowed before the first cooldown.
const FREE_FAILURES: u32 = 5;
const FIRST_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_COOLDOWN: Duration = Duration::from_mins(15);

#[derive(Debug, Default)]
pub(crate) struct Throttle {
    failures: u32,
    until: Option<Instant>,
}

impl Throttle {
    /// Whole seconds (rounded up) left in a cooldown, if one is running.
    pub(crate) fn remaining_secs(&self) -> Option<u64> {
        let left = self.until?.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        Some(left.as_secs() + u64::from(left.subsec_nanos() > 0))
    }

    pub(crate) fn failure(&mut self) {
        self.failures = self.failures.saturating_add(1);
        if self.failures >= FREE_FAILURES {
            let doublings = (self.failures - FREE_FAILURES).min(16);
            let cooldown = FIRST_COOLDOWN
                .saturating_mul(1 << doublings)
                .min(MAX_COOLDOWN);
            self.until = Some(Instant::now() + cooldown);
        }
    }

    pub(crate) fn success(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn schedule_is_five_free_then_60_doubling_to_900_seconds() {
        let mut throttle = Throttle::default();
        for _ in 0..4 {
            throttle.failure();
            assert_eq!(throttle.remaining_secs(), None);
        }
        let mut observed = Vec::new();
        for _ in 0..7 {
            throttle.failure();
            observed.push(throttle.remaining_secs().unwrap());
            tokio::time::advance(Duration::from_secs(observed[observed.len() - 1])).await;
            assert_eq!(throttle.remaining_secs(), None);
        }
        assert_eq!(observed, [60, 120, 240, 480, 900, 900, 900]);
    }

    #[tokio::test(start_paused = true)]
    async fn remaining_counts_down_and_success_resets() {
        let mut throttle = Throttle::default();
        for _ in 0..5 {
            throttle.failure();
        }
        tokio::time::advance(Duration::from_millis(30_500)).await;
        assert_eq!(throttle.remaining_secs(), Some(30));
        throttle.success();
        assert_eq!(throttle.remaining_secs(), None);
        for _ in 0..5 {
            throttle.failure();
        }
        assert_eq!(throttle.remaining_secs(), Some(60));
    }
}
