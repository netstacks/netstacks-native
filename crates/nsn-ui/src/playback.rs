//! The player behind a playback tab's read-only terminal (`docs/11` M2-T8).
//!
//! The player is pure: a position on the recording's own timeline, a speed,
//! and the recording's timed events. Playing advances the position by the
//! clock's time scaled by the speed and applies the events that became due.
//! Seeking starts again from the first event and applies every event up to the
//! target at once, so the frames in between are never drawn; the owner resets
//! the terminal first. The clock is injected: the shell passes the GPUI
//! executor's, which tests pause.

use std::fmt;
use std::rc::Rc;
use std::time::Instant;

/// One timed event of a recording, in file order.
#[derive(Clone, PartialEq, Eq)]
pub struct PlaybackEvent {
    /// Milliseconds from the start of the recording.
    pub elapsed_ms: u64,
    /// What happened.
    pub kind: PlaybackEventKind,
}

/// What a timed event does.
#[derive(Clone, PartialEq, Eq)]
pub enum PlaybackEventKind {
    /// Output bytes for the terminal.
    Output(Vec<u8>),
    /// The terminal grid changed size.
    Resize {
        /// New width in columns.
        columns: u16,
        /// New height in rows.
        rows: u16,
    },
}

// Device output stays out of `Debug` (`docs/01` §3): only its length shows.
impl fmt::Debug for PlaybackEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut event = formatter.debug_struct("PlaybackEvent");
        event.field("elapsed_ms", &self.elapsed_ms);
        match &self.kind {
            PlaybackEventKind::Output(bytes) => event.field("output_bytes", &bytes.len()),
            PlaybackEventKind::Resize { columns, rows } => {
                event.field("columns", columns).field("rows", rows)
            }
        };
        event.finish()
    }
}

/// A playback speed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Speed {
    /// 0.5×.
    Half,
    /// 1×.
    Normal,
    /// 1.5×.
    OneAndAHalf,
    /// 2×.
    Double,
    /// 4×.
    Quadruple,
}

impl Speed {
    /// The speeds the transport offers, slowest first.
    pub const ALL: [Self; 5] = [
        Self::Half,
        Self::Normal,
        Self::OneAndAHalf,
        Self::Double,
        Self::Quadruple,
    ];

    /// The label, such as "1.5×".
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5×",
            Self::Normal => "1×",
            Self::OneAndAHalf => "1.5×",
            Self::Double => "2×",
            Self::Quadruple => "4×",
        }
    }

    /// The speed as a percentage of real time.
    #[must_use]
    pub const fn percent(self) -> u32 {
        match self {
            Self::Half => 50,
            Self::Normal => 100,
            Self::OneAndAHalf => 150,
            Self::Double => 200,
            Self::Quadruple => 400,
        }
    }

    /// The next speed up, after 4× back to 0.5×.
    #[must_use]
    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|speed| *speed == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
}

/// A source of time: the GPUI executor's clock in the app, a fixed one in tests.
pub type Clock = Rc<dyn Fn() -> Instant>;

/// Advances one recording: its position, the next event due, and whether it plays.
pub struct Player {
    events: Vec<PlaybackEvent>,
    duration_ms: u64,
    speed: Speed,
    position_ms: u64,
    next: usize,
    playing: bool,
    last: Instant,
    clock: Clock,
}

impl Player {
    /// A paused player at the start of `events`, which last `duration_ms`
    /// (at least until the last event), reading `clock`.
    #[must_use]
    pub fn new(events: Vec<PlaybackEvent>, duration_ms: u64, clock: Clock) -> Self {
        let duration_ms = events
            .last()
            .map_or(duration_ms, |event| event.elapsed_ms.max(duration_ms));
        let last = clock();
        Self {
            events,
            duration_ms,
            speed: Speed::Normal,
            position_ms: 0,
            next: 0,
            playing: false,
            last,
            clock,
        }
    }

    /// The position on the recording's timeline, in milliseconds.
    #[must_use]
    pub const fn position(&self) -> u64 {
        self.position_ms
    }

    /// The length of the recording, in milliseconds.
    #[must_use]
    pub const fn duration(&self) -> u64 {
        self.duration_ms
    }

    /// The speed.
    #[must_use]
    pub const fn speed(&self) -> Speed {
        self.speed
    }

    /// Whether the recording is playing.
    #[must_use]
    pub const fn playing(&self) -> bool {
        self.playing
    }

    /// Whether the position is at the end.
    #[must_use]
    pub const fn at_end(&self) -> bool {
        self.position_ms >= self.duration_ms
    }

    /// Change the speed from now on, keeping the position.
    pub fn set_speed(&mut self, speed: Speed) {
        self.catch_up_clock();
        self.speed = speed;
    }

    /// Play from the position.
    pub fn play(&mut self) {
        self.playing = true;
        self.last = (self.clock)();
    }

    /// Pause at the position.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Move with the clock: advance by the time since the last move, scaled by
    /// the speed, and apply the events that became due. Reaching the end
    /// pauses.
    pub fn advance(&mut self, apply: &mut dyn FnMut(&PlaybackEvent)) {
        if !self.playing {
            return;
        }
        let now = (self.clock)();
        let elapsed = now.saturating_duration_since(self.last).as_millis();
        self.last = now;
        let step = elapsed.saturating_mul(u128::from(self.speed.percent())) / 100;
        let target = u128::from(self.position_ms)
            .saturating_add(step)
            .min(u128::from(self.duration_ms));
        self.position_ms = u64::try_from(target).unwrap_or(self.duration_ms);
        self.apply_until(apply);
        if self.at_end() {
            self.playing = false;
        }
    }

    /// Seek to `target_ms`: apply every event up to it from the first, with
    /// nothing drawn in between. The owner resets the terminal before.
    pub fn seek(&mut self, target_ms: u64, apply: &mut dyn FnMut(&PlaybackEvent)) {
        self.position_ms = target_ms.min(self.duration_ms);
        self.next = 0;
        self.apply_until(apply);
        self.last = (self.clock)();
    }

    /// Note the clock without moving, so a speed change applies from now.
    fn catch_up_clock(&mut self) {
        if self.playing {
            let mut ignore = |_: &PlaybackEvent| {};
            // Events due by now belong to the old speed.
            self.advance(&mut ignore);
        }
    }

    fn apply_until(&mut self, apply: &mut dyn FnMut(&PlaybackEvent)) {
        while let Some(event) = self.events.get(self.next) {
            if event.elapsed_ms > self.position_ms {
                break;
            }
            apply(event);
            self.next += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Duration;

    use nsn_term::TerminalModel;

    use super::*;

    /// A clock that moves only when the test moves it.
    fn paused_clock() -> (Clock, Rc<Cell<Duration>>) {
        let start = Instant::now();
        let offset = Rc::new(Cell::new(Duration::ZERO));
        let read = Rc::clone(&offset);
        (Rc::new(move || start + read.get()), offset)
    }

    fn output(elapsed_ms: u64, text: &str) -> PlaybackEvent {
        PlaybackEvent {
            elapsed_ms,
            kind: PlaybackEventKind::Output(text.as_bytes().to_vec()),
        }
    }

    fn events() -> Vec<PlaybackEvent> {
        vec![
            output(100, "core-rtr-01#"),
            output(900, "show version\r\n"),
            output(1_200, "Cisco IOS XE Software, Version 17.9.4a\r\n"),
            PlaybackEvent {
                elapsed_ms: 1_500,
                kind: PlaybackEventKind::Resize {
                    columns: 60,
                    rows: 10,
                },
            },
            output(2_000, "\x1b[2J\x1b[Hcleared screen\r\ncore-rtr-01#"),
            output(3_000, "exit\r\n"),
        ]
    }

    fn feed(model: &mut TerminalModel, event: &PlaybackEvent) {
        match &event.kind {
            PlaybackEventKind::Output(bytes) => model.feed(bytes),
            PlaybackEventKind::Resize { columns, rows } => {
                model.resize(usize::from(*columns), usize::from(*rows));
            }
        }
    }

    fn screen(model: &mut TerminalModel) -> String {
        model.snapshot().plain_text()
    }

    /// A model played to time t under a paused clock equals one seeked to t,
    /// even after the played one was seeked elsewhere first.
    #[test]
    fn playing_to_t_equals_seeking_to_t() {
        for target in [0, 98, 100, 1_000, 1_498, 1_500, 2_500, 3_000, 9_000] {
            let (clock, offset) = paused_clock();
            let mut played_model = TerminalModel::new(80, 24, 100);
            let mut played = Player::new(events(), 3_000, clock);
            played.set_speed(Speed::Double);
            played.play();
            // Several ticks of the paused clock, as the timer would give.
            for step in 1..=4 {
                offset.set(Duration::from_millis(target / 2 * step / 4));
                played.advance(&mut |event| feed(&mut played_model, event));
            }

            let (clock, _) = paused_clock();
            let mut seeked_model = TerminalModel::new(80, 24, 100);
            let mut seeked = Player::new(events(), 3_000, clock);
            seeked.seek(2_900, &mut |event| feed(&mut seeked_model, event));
            seeked_model.reset();
            seeked_model.resize(80, 24);
            seeked.seek(target, &mut |event| feed(&mut seeked_model, event));

            assert_eq!(played.position(), seeked.position(), "at {target} ms");
            assert_eq!(
                screen(&mut played_model),
                screen(&mut seeked_model),
                "the screens at {target} ms"
            );
        }
    }

    #[test]
    fn speed_scales_time_pause_holds_and_the_end_pauses() {
        let (clock, offset) = paused_clock();
        let mut player = Player::new(events(), 0, clock);
        assert_eq!(player.duration(), 3_000, "at least the last event");
        player.set_speed(Speed::Half);
        player.play();
        offset.set(Duration::from_millis(400));
        player.advance(&mut |_| {});
        assert_eq!(player.position(), 200, "0.5× for 400 ms");
        player.set_speed(Speed::Quadruple);
        offset.set(Duration::from_millis(500));
        player.advance(&mut |_| {});
        assert_eq!(player.position(), 600, "then 4× for 100 ms");

        player.pause();
        offset.set(Duration::from_millis(5_000));
        player.advance(&mut |_| {});
        assert_eq!(player.position(), 600, "paused time does not move");

        player.play();
        offset.set(Duration::from_millis(6_000));
        let mut applied = 0;
        player.advance(&mut |_| applied += 1);
        assert_eq!(player.position(), 3_000, "clamped to the end");
        assert!(player.at_end() && !player.playing(), "the end pauses");
        assert_eq!(applied, 5, "the events after 600 ms");
    }

    #[test]
    fn speeds_label_and_step_up_in_order() {
        let labels = Speed::ALL.map(Speed::label);
        assert_eq!(labels, ["0.5×", "1×", "1.5×", "2×", "4×"]);
        assert_eq!(Speed::Normal.next(), Speed::OneAndAHalf);
        assert_eq!(Speed::Quadruple.next(), Speed::Half, "wraps");
    }

    #[test]
    fn debug_shows_no_output() {
        let shown = format!("{:?}", output(5, "secret-ish device text"));
        assert!(!shown.contains("device text"), "{shown}");
        assert!(shown.contains("output_bytes"));
    }
}
