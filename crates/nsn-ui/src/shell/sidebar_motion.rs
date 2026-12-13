//! The sidebar's slide: how far open it is at a moment, and where it is going
//! (`docs/06` §3). Pure state and arithmetic, so a toggle, a reversal in the
//! middle of one and reduced motion are tested without a window.

use std::time::{Duration, Instant};

/// How open the sidebar is, moving between closed (0) and open (1).
#[derive(Clone, Copy, Debug)]
pub(super) struct SidebarMotion {
    /// Where the current slide started, as an openness.
    from: f32,
    /// Where it is going: 0 or 1.
    to: f32,
    /// When it started, and how long it takes.
    started: Instant,
    duration: Duration,
    /// What the layout was when it was last retargeted (none before the first): a different layout
    /// (auto-hide switched, a catalogue arrived) jumps instead of sliding.
    layout: Option<(bool, bool)>,
}

/// The ease-out-quint curve the modal fade uses, over `0..=1`.
fn ease_out_quint(t: f32) -> f32 {
    1. - (1. - t).powi(5)
}

impl SidebarMotion {
    /// A sidebar at rest, open or closed.
    pub(super) fn new(open: bool, now: Instant) -> Self {
        let at = if open { 1. } else { 0. };
        Self {
            from: at,
            to: at,
            started: now,
            duration: Duration::ZERO,
            layout: None,
        }
    }

    /// How open the sidebar is at `now`.
    pub(super) fn openness(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started);
        if self.duration.is_zero() || elapsed >= self.duration {
            return self.to;
        }
        let t = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.to - self.from) * ease_out_quint(t)
    }

    /// Whether it is still sliding at `now`.
    pub(super) fn is_moving(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }

    /// Aim at `open`. A slide in the other direction turns round from where it
    /// is; `layout` changing, or `duration` being zero (reduced motion), jumps.
    /// `duration` is for this direction.
    pub(super) fn retarget(
        &mut self,
        open: bool,
        layout: (bool, bool),
        duration: Duration,
        now: Instant,
    ) {
        let to = if open { 1. } else { 0. };
        if Some(layout) != self.layout {
            *self = Self {
                from: to,
                to,
                started: now,
                duration: Duration::ZERO,
                layout: Some(layout),
            };
        } else if (to - self.to).abs() > f32::EPSILON {
            let here = self.openness(now);
            self.from = here;
            self.to = to;
            self.started = now;
            // A reversal from part way takes only the distance left to go.
            self.duration = duration.mul_f32((to - here).abs());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLIDE: Duration = Duration::from_millis(200);
    const LAYOUT: (bool, bool) = (false, true);

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_toggle_slides_and_settles_open_or_closed() {
        let t0 = Instant::now();
        let mut motion = SidebarMotion::new(true, t0);
        motion.retarget(true, LAYOUT, SLIDE, t0);
        motion.retarget(false, LAYOUT, SLIDE, t0);
        assert!((motion.openness(t0) - 1.).abs() < 1e-6);
        let middle = motion.openness(at(t0, 40));
        assert!(middle > 0. && middle < 1., "{middle}");
        assert!(motion.is_moving(at(t0, 40)));
        assert!(motion.openness(at(t0, 200)).abs() < 1e-6);
        assert!(!motion.is_moving(at(t0, 200)));
        motion.retarget(true, LAYOUT, SLIDE, at(t0, 300));
        assert!((motion.openness(at(t0, 500)) - 1.).abs() < 1e-6);
    }

    #[test]
    fn the_curve_only_ever_moves_toward_the_target() {
        let t0 = Instant::now();
        let mut motion = SidebarMotion::new(false, t0);
        motion.retarget(false, LAYOUT, SLIDE, t0);
        motion.retarget(true, LAYOUT, SLIDE, t0);
        let mut last = 0.;
        for ms in (0..=200).step_by(10) {
            let now = motion.openness(at(t0, ms));
            assert!(now >= last, "{ms} ms: {now} < {last}");
            last = now;
        }
    }

    #[test]
    fn a_reversal_turns_round_from_where_it_is() {
        let t0 = Instant::now();
        let mut motion = SidebarMotion::new(true, t0);
        motion.retarget(true, LAYOUT, SLIDE, t0);
        motion.retarget(false, LAYOUT, SLIDE, t0);
        let turn = at(t0, 50);
        let before = motion.openness(turn);
        motion.retarget(true, LAYOUT, SLIDE, turn);
        let after = motion.openness(turn);
        assert!((before - after).abs() < 1e-6, "no jump: {before} {after}");
        assert!(motion.openness(at(t0, 70)) > after);
        assert!((motion.openness(at(t0, 400)) - 1.).abs() < 1e-6);
    }

    #[test]
    fn reduced_motion_applies_at_once() {
        let t0 = Instant::now();
        let mut motion = SidebarMotion::new(true, t0);
        motion.retarget(true, LAYOUT, Duration::ZERO, t0);
        motion.retarget(false, LAYOUT, Duration::ZERO, t0);
        assert!(motion.openness(t0).abs() < 1e-6);
        assert!(!motion.is_moving(t0));
        motion.retarget(true, LAYOUT, Duration::ZERO, t0);
        assert!((motion.openness(t0) - 1.).abs() < 1e-6);
    }

    #[test]
    fn a_new_layout_jumps_instead_of_sliding() {
        let t0 = Instant::now();
        let mut motion = SidebarMotion::new(false, t0);
        motion.retarget(true, LAYOUT, SLIDE, t0);
        assert!((motion.openness(t0) - 1.).abs() < 1e-6);
        assert!(!motion.is_moving(t0));
    }
}
