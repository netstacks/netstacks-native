//! The vault's idle lock (`docs/03` §2.4): the vault locks after the
//! Security setting's minutes with no typing or clicking in any window.
//!
//! Every window notes input in one GPUI [`Global`]; the workspace checks it
//! on a timer and locks the vault once per idle spell.

use std::time::{Duration, Instant};

use gpui::{App, Global};

/// How often the idle time is checked.
pub const CHECK_EVERY: Duration = Duration::from_secs(15);

/// When the user last typed or clicked in any window of the application.
#[derive(Clone, Copy, Debug)]
pub struct LastInput {
    at: Instant,
    /// The vault was locked for this idle spell already.
    locked: bool,
}

impl Global for LastInput {}

/// Note that the user typed or clicked now.
pub fn note_input(cx: &mut App) {
    let at = cx.background_executor().now();
    cx.set_global(LastInput { at, locked: false });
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
