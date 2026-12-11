//! Recording a session and playing a recording back (`docs/11` M2-T8).
//!
//! Start and Stop Recording act on the active pane's session; a saved session
//! with "Record automatically" starts when it connects. A recording shows as
//! the REC badge, in the status capsule and in the session details.
//!
//! A playback tab is a read-only terminal fed by a [`Player`] over the
//! recording's events, with a transport bar over it: Play and Pause (`Space`,
//! as media players do), Stop, the shared [`Slider`] for the position, the
//! elapsed and total time, and the speed. Seeking resets the terminal and
//! replays to the target without drawing the frames in between.

use std::rc::Rc;
use std::time::Duration;

use gpui::{AnyElement, Context, Entity, KeyDownEvent, SharedString, Subscription, Task, Window};
use gpui::{div, prelude::*, px};
use nsn_core::{BackendIdentity, ConnectTarget, Recording};

use crate::panes::PaneLayout;
use crate::playback::{Clock, PlaybackEvent, PlaybackEventKind, Player};
use crate::recordings_source::{PlaybackData, RecordingSource};
use crate::sessions_source::SourceFailure;
use crate::shell::{LocalTab, ShellEvent, ShellView};
use crate::skin::TabConnectionState;
use crate::views::TerminalView;
use crate::widgets::{
    Button, ButtonVariant, IconName, Slider, SliderEvent, Surface, TextRole, surface, text,
};

/// How often a playing recording moves.
const TICK: Duration = Duration::from_millis(50);
/// What the arrow keys move the position by.
pub(crate) const STEP_MS: u64 = 5_000;
/// What `PageUp` and `PageDown` move the position by.
pub(crate) const PAGE_MS: u64 = 30_000;

/// A playback tab: the recording once loaded, or why it could not be.
pub(crate) enum PlaybackState {
    /// The recording is being read.
    Loading,
    /// The recording could not be read; the text says why.
    Failed(SharedString),
    /// The recording is loaded.
    Ready(Box<Loaded>),
}

/// A loaded recording, its player and its transport.
pub(crate) struct Loaded {
    /// The recording's first terminal size, which a seek starts from.
    columns: u16,
    rows: u16,
    player: Player,
    slider: Entity<Slider>,
    _seek: Subscription,
    /// Moves the player while it plays.
    timer: Option<Task<()>>,
}

impl ShellView {
    /// Give the window the recordings a backend keeps. Call it once, right
    /// after [`ShellView::new`], only when recordings work: a window without
    /// them shows no recording control (`docs/06` §10).
    pub fn set_recordings_source(
        &mut self,
        source: Rc<dyn RecordingSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recordings = Some(source);
        self.refresh_actions(window, cx);
    }

    /// Whether `target`'s saved session records itself when it connects.
    pub(super) fn auto_record_for(&self, target: &ConnectTarget) -> bool {
        let ConnectTarget::Saved { id, .. } = target else {
            return false;
        };
        self.session(id).is_some_and(|session| session.record)
    }

    /// The name of the recording running in `pane`, if one is.
    #[must_use]
    pub fn recording_in(&self, pane: u64) -> Option<SharedString> {
        self.tabs
            .iter()
            .find(|tab| tab.id == pane)
            .and_then(|tab| tab.recording.clone())
    }

    /// Whether `pane` plays a recording back.
    #[must_use]
    pub fn is_playback(&self, pane: u64) -> bool {
        self.tabs
            .iter()
            .any(|tab| tab.id == pane && tab.playback.is_some())
    }

    /// Whether Start Recording applies to the active pane: a live session that
    /// is not recording yet.
    pub(super) fn can_start_recording(&self, cx: &gpui::App) -> bool {
        self.recordings.is_some()
            && self.active_pane_id(cx).is_some_and(|pane| {
                self.tabs.iter().any(|tab| {
                    tab.id == pane
                        && tab.playback.is_none()
                        && tab.recording.is_none()
                        && tab.session.is_some()
                        && tab.state == TabConnectionState::Connected
                })
            })
    }

    /// Whether Stop Recording applies to the active pane.
    pub(super) fn can_stop_recording(&self, cx: &gpui::App) -> bool {
        self.active_pane_id(cx)
            .is_some_and(|pane| self.recording_in(pane).is_some())
    }

    /// Start recording the active pane's session.
    pub(super) fn start_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active_pane_id(cx) {
            self.start_recording_pane(pane, window, cx);
        }
    }

    /// Stop recording the active pane's session.
    pub(super) fn stop_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.active_pane_id(cx) {
            self.stop_recording_pane(pane, window, cx);
        }
    }

    /// Start recording `pane`'s session under its tab's title, at its grid size.
    pub(super) fn start_recording_pane(
        &mut self,
        pane: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.recordings.clone() else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == pane) else {
            return;
        };
        let Some(session) = tab.session.clone() else {
            return;
        };
        let grid = tab.terminal.read(cx).grid_size();
        let columns = u16::try_from(grid.columns).unwrap_or(u16::MAX);
        let rows = u16::try_from(grid.lines).unwrap_or(u16::MAX);
        let reply = source.start(&session, tab.title.to_string(), columns, rows);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let note = match outcome {
                    Ok(Ok(recording)) => {
                        // The tab may have moved on to another session meanwhile.
                        if let Some(tab) = this
                            .tabs
                            .iter_mut()
                            .find(|tab| tab.id == pane && tab.session.as_ref() == Some(&session))
                        {
                            tab.recording = Some(SharedString::from(recording.name.clone()));
                        }
                        format!("Recording {}", recording.name)
                    }
                    Ok(Err(failure)) => format!("Recording did not start: {}", failure.text),
                    Err(_) => "Recording did not start: the recordings did not answer.".to_owned(),
                };
                this.note = Some(SharedString::from(note));
                this.refresh_actions(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Stop recording `pane`'s session.
    fn stop_recording_pane(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.recordings.clone() else {
            return;
        };
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == pane) else {
            return;
        };
        let Some(session) = tab.session.clone() else {
            return;
        };
        let Some(name) = tab.recording.take() else {
            return;
        };
        let reply = source.stop(&session);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(_)) => format!("Saved the recording {name}"),
                    Ok(Err(failure)) => format!("Recording {name} did not stop: {}", failure.text),
                    Err(_) => {
                        format!("Recording {name} did not stop: the recordings did not answer.")
                    }
                }));
                this.refresh_actions(window, cx);
                cx.notify();
            });
        })
        .detach();
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// A session came up in `pane`: start its automatic recording.
    pub(super) fn on_session_running(
        &mut self,
        pane: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wants = self
            .tabs
            .iter()
            .any(|tab| tab.id == pane && tab.auto_record && tab.recording.is_none());
        if wants && self.recordings.is_some() {
            self.start_recording_pane(pane, window, cx);
        }
    }

    /// `pane`'s session ended, and the backend ended its recording with it.
    pub(super) fn session_ended(&mut self, pane: u64) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == pane) {
            tab.recording = None;
        }
    }

    /// Open `recording` in a new playback tab, select it, and give it the
    /// keyboard. Returns the pane's id.
    pub fn open_playback(
        &mut self,
        recording: &Recording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let source = self.recordings.clone()?;
        // A playback tab has no session and connects nowhere: the target only
        // names the backend its recording came from.
        let (id, _model) = self.create_pane(
            ConnectTarget::LocalShell {
                backend: BackendIdentity::Local,
            },
            recording.name.clone(),
            None,
            window,
            cx,
        );
        let tab = self.tabs.iter_mut().find(|tab| tab.id == id)?;
        tab.playback = Some(PlaybackState::Loading);
        tab.state = TabConnectionState::Connected;
        tab.detail = Some(SharedString::new_static("Playback"));
        tab.terminal
            .update(cx, |terminal, cx| terminal.set_read_only(true, cx));
        self.add_group(id, PaneLayout::Single, vec![id], 0, cx);
        self.sync_strip_for_pane(id, cx);
        cx.emit(ShellEvent::LayoutChanged);
        self.focus_pane(id, window, cx);

        let reply = source.playback(&recording.id);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let loaded = match outcome {
                    Ok(Ok(data)) => Ok(data),
                    Ok(Err(failure)) => Err(failure),
                    Err(_) => Err(SourceFailure::other("the recordings did not answer")),
                };
                this.load_playback(id, loaded, window, cx);
            });
        })
        .detach();
        self.refresh_actions(window, cx);
        cx.notify();
        Some(id)
    }

    /// The recording arrived (or did not): build the player and its transport.
    fn load_playback(
        &mut self,
        id: u64,
        loaded: Result<PlaybackData, SourceFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let data = match loaded {
            Ok(data) => data,
            Err(failure) => {
                tab.playback = Some(PlaybackState::Failed(SharedString::from(failure.text)));
                cx.notify();
                return;
            }
        };
        let executor = cx.background_executor().clone();
        let clock: Clock = Rc::new(move || executor.now());
        let duration = u64::try_from(data.recording.duration_ms).unwrap_or(0);
        let player = Player::new(data.events, duration, clock);
        let slider = cx.new(|slider_cx| {
            Slider::new(
                format!("playback-position-{id}"),
                "Playback position",
                player.duration(),
                STEP_MS,
                PAGE_MS,
                theme,
                slider_cx,
            )
        });
        let seek = cx.subscribe_in(&slider, window, move |this, _slider, event, window, cx| {
            let SliderEvent::Changed(position) = *event;
            this.seek_playback(id, position, window, cx);
        });
        let terminal = tab.terminal.clone();
        let (columns, rows) = (data.columns, data.rows);
        terminal.update(cx, |terminal, cx| {
            terminal.reset_terminal(cx);
            terminal.resize(usize::from(columns), usize::from(rows), cx);
        });
        tab.playback = Some(PlaybackState::Ready(Box::new(Loaded {
            columns,
            rows,
            player,
            slider,
            _seek: seek,
            timer: None,
        })));
        // A recording starts playing as soon as it is open, as the old player did.
        self.play_playback(id, window, cx);
    }

    fn loaded_mut(&mut self, id: u64) -> Option<(&mut Loaded, Entity<TerminalView>)> {
        let tab = self.tabs.iter_mut().find(|tab| tab.id == id)?;
        let terminal = tab.terminal.clone();
        match tab.playback.as_mut()? {
            PlaybackState::Ready(loaded) => Some((loaded, terminal)),
            PlaybackState::Loading | PlaybackState::Failed(_) => None,
        }
    }

    /// Play `id` from its position; at the end, play from the start again.
    pub fn play_playback(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .loaded_mut(id)
            .is_some_and(|(loaded, _)| loaded.player.at_end())
        {
            self.seek_playback(id, 0, window, cx);
        }
        let timer = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let playing = this
                    .update(cx, |this, cx| this.tick_playback(id, cx))
                    .unwrap_or(false);
                if !playing {
                    break;
                }
            }
        });
        if let Some((loaded, _)) = self.loaded_mut(id) {
            loaded.player.play();
            loaded.timer = Some(timer);
        }
        cx.notify();
    }

    /// Pause `id` at its position.
    pub fn pause_playback(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some((loaded, _)) = self.loaded_mut(id) {
            loaded.player.pause();
            loaded.timer = None;
        }
        cx.notify();
    }

    /// Play `id` when paused, pause it when playing.
    pub fn toggle_playback(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .loaded_mut(id)
            .map(|(loaded, _)| loaded.player.playing())
        {
            Some(true) => self.pause_playback(id, cx),
            Some(false) => self.play_playback(id, window, cx),
            None => {}
        }
    }

    /// Stop `id`: pause and go back to the start.
    pub fn stop_playback(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.pause_playback(id, cx);
        self.seek_playback(id, 0, window, cx);
    }

    /// Move `id`'s player with the clock and feed its terminal. Returns
    /// whether it is still playing.
    fn tick_playback(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some((loaded, terminal)) = self.loaded_mut(id) else {
            return false;
        };
        loaded
            .player
            .advance(&mut |event| feed_event(&terminal, event, cx));
        let (position, playing) = (loaded.player.position(), loaded.player.playing());
        loaded
            .slider
            .update(cx, |slider, cx| slider.show_position(position, cx));
        if !playing {
            loaded.timer = None;
        }
        cx.notify();
        playing
    }

    /// Seek `id` to `target_ms`: reset the terminal to the recording's first
    /// size and replay every event up to the target at once.
    pub fn seek_playback(
        &mut self,
        id: u64,
        target_ms: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((loaded, terminal)) = self.loaded_mut(id) else {
            return;
        };
        let (columns, rows) = (usize::from(loaded.columns), usize::from(loaded.rows));
        terminal.update(cx, |terminal, cx| {
            terminal.reset_terminal(cx);
            terminal.resize(columns, rows, cx);
        });
        loaded
            .player
            .seek(target_ms, &mut |event| feed_event(&terminal, event, cx));
        let position = loaded.player.position();
        loaded
            .slider
            .update(cx, |slider, cx| slider.show_position(position, cx));
        cx.notify();
    }

    /// The next speed for `id`.
    fn cycle_speed(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some((loaded, _)) = self.loaded_mut(id) {
            let next = loaded.player.speed().next();
            loaded.player.set_speed(next);
        }
        cx.notify();
    }

    /// Space plays and pauses a playback pane, as in media players.
    pub(super) fn playback_key(
        &mut self,
        id: u64,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "space" && !event.keystroke.modifiers.modified() {
            cx.stop_propagation();
            self.toggle_playback(id, window, cx);
        }
    }

    /// The position and length of `id`, as "m:ss / m:ss".
    #[must_use]
    pub fn playback_time(&self, id: u64) -> Option<String> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        match tab.playback.as_ref()? {
            PlaybackState::Ready(loaded) => Some(format!(
                "{} / {}",
                clock_time(loaded.player.position()),
                clock_time(loaded.player.duration())
            )),
            PlaybackState::Loading | PlaybackState::Failed(_) => None,
        }
    }

    /// The transport over a playback pane's terminal, or the loading or
    /// failure line in its place.
    pub(super) fn playback_bar(&self, tab: &LocalTab, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let id = tab.id;
        let banner = |key: &'static str, role: TextRole, message: SharedString| {
            surface(Surface::Bar { top: false }, theme)
                .id((key, id))
                .debug_selector(move || key.to_owned())
                .px(px(f32::from(theme.spacing.space_3)))
                .py(px(f32::from(theme.spacing.space_1)))
                .child(text(role, theme, message))
                .into_any_element()
        };
        let loaded = match tab.playback.as_ref() {
            Some(PlaybackState::Ready(loaded)) => loaded,
            Some(PlaybackState::Failed(reason)) => {
                return banner(
                    "playback-error",
                    TextRole::Danger,
                    SharedString::from(format!("This recording cannot be played. {reason}")),
                );
            }
            Some(PlaybackState::Loading) | None => {
                return banner(
                    "playback-loading",
                    TextRole::Caption,
                    SharedString::new_static("Loading the recording…"),
                );
            }
        };
        let player = &loaded.player;
        let play = if player.playing() {
            Button::icon(("playback-pause", id), IconName::Pause, "Pause", theme)
        } else {
            Button::icon(("playback-play", id), IconName::Play, "Play", theme)
        };
        surface(Surface::Bar { top: false }, theme)
            .id(("playback-bar", id))
            .debug_selector(|| "playback-bar".to_owned())
            .role(gpui::Role::Toolbar)
            .aria_label("Playback")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_2)))
            .px(px(f32::from(theme.spacing.space_3)))
            .py(px(f32::from(theme.spacing.space_1)))
            .child(play.variant(ButtonVariant::Quiet).on_click(cx.listener(
                move |this, _event, window, cx| {
                    this.toggle_playback(id, window, cx);
                },
            )))
            .child(
                Button::icon(("playback-stop", id), IconName::Stop, "Stop", theme)
                    .variant(ButtonVariant::Quiet)
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.stop_playback(id, window, cx);
                    })),
            )
            .child(div().flex_1().min_w_0().child(loaded.slider.clone()))
            .child(text(
                TextRole::Caption,
                theme,
                format!(
                    "{} / {}",
                    clock_time(player.position()),
                    clock_time(player.duration())
                ),
            ))
            .child(
                Button::labelled(
                    ("playback-speed", id),
                    player.speed().label(),
                    format!("Speed {}", player.speed().label()),
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.cycle_speed(id, cx);
                })),
            )
            .into_any_element()
    }
}

/// Milliseconds as "m:ss".
pub(crate) fn clock_time(ms: u64) -> String {
    let seconds = ms / 1_000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Apply one event to a playback terminal.
fn feed_event(terminal: &Entity<TerminalView>, event: &PlaybackEvent, cx: &mut Context<ShellView>) {
    match &event.kind {
        PlaybackEventKind::Output(bytes) => {
            terminal.update(cx, |terminal, cx| terminal.feed(bytes, cx));
        }
        PlaybackEventKind::Resize { columns, rows } => {
            let (columns, rows) = (usize::from(*columns), usize::from(*rows));
            terminal.update(cx, |terminal, cx| terminal.resize(columns, rows, cx));
        }
    }
}
