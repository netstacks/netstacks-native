//! How long ago something happened, said the same way in every list: the
//! clipboard history, Quick connect's recent connections and the sidebar's
//! Recent rows ("just now", "5m ago", "2h ago", "3d ago").

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch, or 0 if the clock is before it.
pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// How long `seconds` is, as an age: under a minute (or in the future) is
/// "just now".
pub(crate) fn age(seconds: i64) -> String {
    match seconds {
        ..60 => "just now".to_owned(),
        60..3_600 => format!("{}m ago", seconds / 60),
        3_600..86_400 => format!("{}h ago", seconds / 3_600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

/// How long before `now` the time `at` was; nothing when `at` is unknown (0).
pub(crate) fn ago(now: i64, at: i64) -> Option<String> {
    (at > 0).then(|| age(now.saturating_sub(at)))
}

#[cfg(test)]
mod tests {
    use super::{age, ago};

    #[test]
    fn ages_read_naturally() {
        assert_eq!(age(-5), "just now");
        assert_eq!(age(59), "just now");
        assert_eq!(age(60), "1m ago");
        assert_eq!(age(3_599), "59m ago");
        assert_eq!(age(7_200), "2h ago");
        assert_eq!(age(172_800), "2d ago");
    }

    #[test]
    fn an_unknown_time_has_no_age() {
        assert_eq!(ago(1_000, 0), None);
        assert_eq!(ago(1_000, 990).as_deref(), Some("just now"));
        assert_eq!(ago(1_000, 1_000 - 120).as_deref(), Some("2m ago"));
        assert_eq!(ago(100_000, 100_000 - 7_300).as_deref(), Some("2h ago"));
    }
}
