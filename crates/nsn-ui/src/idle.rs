//! The vault's idle lock (`docs/03` §2.4): the vault locks after the
//! Security setting's minutes with no typing or clicking in any window.
//!
//! Every window notes input in one GPUI [`Global`]; the workspace checks it
//! on a timer and locks the vault once per idle spell. In the last
//! [`WARN_BEFORE`] it counts down, once a second, in [`LockCountdown`], and
//! every window's status line says when the vault locks.

use std::time::{Duration, Instant};

use gpui::{App, Global};

/// How often the idle time is checked.
pub const CHECK_EVERY: Duration = Duration::from_secs(15);

/// How long before the idle lock the status line starts to count down.
pub const WARN_BEFORE: Duration = Duration::from_secs(30);

/// When the user last typed or clicked in any window of the application.
#[derive(Clone, Copy, Debug)]
pub struct LastInput {
    at: Instant,
    /// The vault was locked for this idle spell already.
    locked: bool,
}

impl Global for LastInput {}

/// The whole seconds left before the idle lock, while the warning shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LockCountdown(pub Option<u64>);

impl Global for LockCountdown {}

/// Note that the user typed or clicked now. Any countdown ends.
pub fn note_input(cx: &mut App) {
    let at = cx.background_executor().now();
    cx.set_global(LastInput { at, locked: false });
    if countdown(cx).is_some() {
        cx.set_global(LockCountdown(None));
    }
}

/// The seconds left before the idle lock while the warning shows.
#[must_use]
pub fn countdown(cx: &App) -> Option<u64> {
    cx.try_global::<LockCountdown>()
        .and_then(|countdown| countdown.0)
}

/// How long until the idle lock after `minutes` without input, unless it is
/// off or already took the vault this idle spell.
#[must_use]
pub fn lock_in(minutes: Option<u64>, cx: &App) -> Option<Duration> {
    let minutes = minutes?;
    let now = cx.background_executor().now();
    let last = cx.try_global::<LastInput>().copied().unwrap_or(LastInput {
        at: now,
        locked: false,
    });
    if last.locked {
        return None;
    }
    let idle = now.saturating_duration_since(last.at);
    Some(Duration::from_secs(minutes.saturating_mul(60)).saturating_sub(idle))
}

/// The whole minutes left before the idle lock, rounded up, as the status
/// line's vault button says it ("Locks in 14 min").
#[must_use]
pub fn minutes_left(minutes: Option<u64>, cx: &App) -> Option<u64> {
    lock_in(minutes, cx).map(|left| left.as_secs().div_ceil(60))
}

/// The minutes left that the windows last drew.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct DrawnMinutes(Option<u64>);

impl Global for DrawnMinutes {}

/// Count down in the last [`WARN_BEFORE`] before the idle lock, and say how
/// long to wait before the next check: a second while counting, else until
/// the countdown would start, at most [`CHECK_EVERY`]. Returns whether the
/// countdown or the minutes left changed, so the windows draw them.
pub fn update_countdown(minutes: Option<u64>, cx: &mut App) -> (bool, Duration) {
    let left = lock_in(minutes, cx);
    let drawn = DrawnMinutes(minutes_left(minutes, cx));
    let minutes_changed = cx.try_global::<DrawnMinutes>().copied().unwrap_or_default() != drawn;
    if minutes_changed {
        cx.set_global(drawn);
    }
    let (shown, wait) = match left {
        Some(left) if !left.is_zero() && left <= WARN_BEFORE => {
            let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
            (Some(seconds), Duration::from_secs(1).min(left))
        }
        Some(left) if !left.is_zero() => (None, left.saturating_sub(WARN_BEFORE).min(CHECK_EVERY)),
        Some(_) => (None, Duration::from_secs(1)),
        None => (None, CHECK_EVERY),
    };
    let changed = countdown(cx) != shown;
    if changed {
        cx.set_global(LockCountdown(shown));
    }
    (changed || minutes_changed, wait)
}

/// Whether the vault should lock now: nothing was typed or clicked for
/// `minutes`, and it was not locked for this idle spell yet. A `true` answer
/// marks the spell as locked.
pub fn take_idle_lock(minutes: Option<u64>, cx: &mut App) -> bool {
    let Some(minutes) = minutes else {
        return false;
    };
    let now = cx.background_executor().now();
    let last = *cx.try_global::<LastInput>().unwrap_or(&LastInput {
        at: now,
        locked: false,
    });
    if !cx.has_global::<LastInput>() {
        cx.set_global(last);
    }
    let idle = now.saturating_duration_since(last.at);
    if last.locked || idle < Duration::from_secs(minutes.saturating_mul(60)) {
        return false;
    }
    cx.set_global(LastInput {
        at: last.at,
        locked: true,
    });
    true
}
