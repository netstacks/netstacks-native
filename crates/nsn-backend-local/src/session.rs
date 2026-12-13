//! What every session task shares: the model feed, device-initiated events and the handle.

use std::sync::Arc;

use nsn_backend::{SessionEvent, SessionStats, TermInput, TerminalHandle, WakeHub};
use nsn_core::{ConnectError, SessionId, TermSize};
use nsn_term::{ClipboardType, FairMutex, Osc52Policy, TerminalEvent, TerminalModel, WindowSize};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::mapped_keys::LocalMappedKeys;
use crate::recordings::SessionRecording;
use crate::session_log::SessionLogLink;

/// Queued input commands per session.
const INPUT_BUFFER: usize = 256;
/// Queued session events per subscriber.
const EVENT_BUFFER: usize = 256;
/// Scrollback lines when a session does not choose its own.
pub(crate) const DEFAULT_SCROLLBACK: usize = 10_000;
/// Cell size assumed when only a grid size is known.
const CELL_WIDTH: u16 = 8;
/// Cell size assumed when only a grid size is known.
const CELL_HEIGHT: u16 = 16;

/// The runtime side of one session: everything the task needs, none of what the UI owns.
pub(crate) struct SessionTask {
    pub(crate) id: SessionId,
    pub(crate) model: Arc<FairMutex<TerminalModel>>,
    pub(crate) input: mpsc::Receiver<TermInput>,
    pub(crate) events: broadcast::Sender<SessionEvent>,
    pub(crate) stats: Arc<SessionStats>,
    completion: Option<oneshot::Sender<Result<(), ConnectError>>>,
    pub(crate) wake: Arc<WakeHub>,
    /// The link to this session's recording slot (`docs/11` M2-T8).
    recording: Option<SessionRecording>,
    /// The link to this session's log slot (`docs/11` M2-T11).
    session_log: Option<SessionLogLink>,
}

impl SessionTask {
    /// A task and the handle that belongs to it.
    ///
    /// The handle's event receiver exists before the task starts, so no event is missed.
    /// Input passes through `mapped`, which types the secret mapped keys the
    /// UI names by id; it spawns, so this runs inside the runtime.
    pub(crate) fn new(
        id: SessionId,
        size: TermSize,
        scrollback: usize,
        wake: Arc<WakeHub>,
        mapped: LocalMappedKeys,
    ) -> (Self, TerminalHandle) {
        let model = Arc::new(FairMutex::new(TerminalModel::new(
            usize::from(size.columns.max(2)),
            usize::from(size.rows.max(1)),
            scrollback,
        )));
        let (input_tx, ui_rx) = mpsc::channel(INPUT_BUFFER);
        let (task_tx, input_rx) = mpsc::channel(INPUT_BUFFER);
        tokio::spawn(mapped.forward(ui_rx, task_tx));
        let (events, event_rx) = broadcast::channel(EVENT_BUFFER);
        let (completion_tx, completion_rx) = oneshot::channel();
        let stats = Arc::new(SessionStats::default());
        let handle = TerminalHandle {
            id: id.clone(),
            input: input_tx,
            model: Arc::clone(&model),
            events: event_rx,
            completion: completion_rx,
            stats: Arc::clone(&stats),
        };
        let task = Self {
            id,
            model,
            input: input_rx,
            events,
            stats,
            completion: Some(completion_tx),
            wake,
            recording: None,
            session_log: None,
        };
        (task, handle)
    }

    /// Feed device bytes to the model and ask the UI to repaint.
    ///
    /// Returns what the model wants written back to the device (answers to
    /// terminal queries) and whether the terminal asked for the session to end.
    pub(crate) fn feed(&self, bytes: &[u8], size: WindowSize) -> Feed {
        self.stats.record_received(bytes.len());
        self.record_output(bytes);
        let (drained, directory) = {
            let mut model = self.model.lock();
            model.feed(bytes);
            (model.drain_events(), model.take_working_directory())
        };
        let feed = self.handle_terminal_events(drained, size);
        if let Some(directory) = directory {
            self.publish(SessionEvent::WorkingDirectory(directory));
        }
        self.wake.wake(&self.id);
        feed
    }

    fn handle_terminal_events(&self, events: Vec<TerminalEvent>, size: WindowSize) -> Feed {
        let mut feed = Feed::default();
        for event in events {
            match event {
                TerminalEvent::PtyWrite(text) => feed.replies.push(text.into_bytes()),
                TerminalEvent::TextAreaSizeRequest(format) => {
                    feed.replies.push(format(size).into_bytes());
                }
                TerminalEvent::ColorRequest(index, format) => {
                    let color = self.model.lock().query_color(index);
                    if let Some(color) = color {
                        feed.replies.push(format(color).into_bytes());
                    }
                }
                TerminalEvent::Title(title) => {
                    self.publish(SessionEvent::Title(Some(title)));
                }
                TerminalEvent::ResetTitle => self.publish(SessionEvent::Title(None)),
                TerminalEvent::ClipboardStore(ClipboardType::Clipboard, text) => {
                    if self.model.lock().osc52_policy() == Osc52Policy::OnlyCopy {
                        self.publish(SessionEvent::Clipboard(text));
                    }
                }
                TerminalEvent::Bell => self.publish(SessionEvent::Bell),
                TerminalEvent::ChildExit(_) | TerminalEvent::Exit => feed.exit = true,
                TerminalEvent::ClipboardStore(_, _)
                | TerminalEvent::MouseCursorDirty
                | TerminalEvent::CursorBlinkingChange
                | TerminalEvent::Wakeup
                | TerminalEvent::ClipboardLoad(_, _) => {}
            }
        }
        feed
    }

    /// Apply the session's OSC 52 clipboard policy.
    pub(crate) fn set_osc52(&self, policy: Osc52Policy) {
        self.model.lock().set_osc52_policy(policy);
    }

    /// Report the connection outcome. Only the first call has an effect.
    pub(crate) fn complete(&mut self, outcome: Result<(), ConnectError>) {
        if let Some(completion) = self.completion.take() {
            // The tab may already be gone.
            let _ = completion.send(outcome);
        }
    }

    /// Resize the model; the caller resizes the device side.
    pub(crate) fn resize_model(&self, size: TermSize) {
        self.model
            .lock()
            .resize(usize::from(size.columns), usize::from(size.rows));
        self.record_resize(size);
        self.wake.wake(&self.id);
    }

    /// Link the session to its recording slot; the link ends a running
    /// recording when the task ends.
    pub(crate) fn set_recording(&mut self, link: SessionRecording) {
        self.recording = Some(link);
    }

    /// Link the session to its log slot; the link ends a running log when the
    /// task ends (`docs/11` M2-T11).
    pub(crate) fn set_session_log(&mut self, link: SessionLogLink) {
        self.session_log = Some(link);
    }

    fn record_output(&self, bytes: &[u8]) {
        if let Some(link) = &self.recording {
            link.output(bytes);
        }
        if let Some(link) = &self.session_log {
            link.output(bytes);
        }
    }

    fn record_resize(&self, size: TermSize) {
        if let Some(link) = &self.recording {
            link.resize(size.columns, size.rows);
        }
    }

    /// Publish an event. Nobody listening is not an error: the tab may be gone.
    pub(crate) fn publish(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }
}

/// What feeding one chunk produced for the device side.
#[derive(Default)]
pub(crate) struct Feed {
    /// Bytes to write back to the device.
    pub(crate) replies: Vec<Vec<u8>>,
    /// The terminal asked for the session to end.
    pub(crate) exit: bool,
}

/// The window size a PTY needs for a grid size.
pub(crate) const fn window_size(size: TermSize) -> WindowSize {
    WindowSize {
        num_lines: size.rows,
        num_cols: size.columns,
        cell_width: CELL_WIDTH,
        cell_height: CELL_HEIGHT,
    }
}
