//! A tab source that opens its session through the `Backend` traits.
//!
//! The source runs on the GPUI foreground only to hand the work over: every
//! backend call runs on the runtime, and the session's events come back through
//! the tab's [`TabEventSender`], which wakes the shell.

use std::io;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

use nsn_backend::{
    AppCore, Backend, GuardEvent, SessionCloseReason, SessionEvent, TermInput, TerminalHandle,
    WakeHub,
};
use nsn_core::{BackendIdentity, Capabilities, ConnectTarget, TermSize};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc as tokio_mpsc};

use crate::shell::{
    AttachedModel, TabCommand, TabEvent, TabEventSender, TabFailure, TabGuardHold, TabPrompt,
    TabRequest, TabSource,
};

/// Opens every tab as a local-shell session of the local backend.
pub struct BackendTabSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
    wake: Arc<WakeHub>,
}

impl BackendTabSource {
    /// A source over the local backend of `core`.
    ///
    /// Returns `None` when `core` has no local backend.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        Some(Self {
            backend: core.backend(&BackendIdentity::Local)?,
            runtime: core.runtime().clone(),
            wake: Arc::clone(core.wake()),
        })
    }

    /// Whether the backend serves multi-send: input to many tabs at once.
    #[must_use]
    pub fn serves_bulk(&self) -> bool {
        self.backend.capabilities().contains(Capabilities::BULK)
    }
}

impl TabSource for BackendTabSource {
    fn open(
        &self,
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        if request.program.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the backend opens the user's shell; a program override is not supported",
            ));
        }
        let size = TermSize {
            columns: request.size.num_cols,
            rows: request.size.num_lines,
        };
        // The shell's commands arrive on a std channel it can send to without
        // blocking. A small thread moves them to the runtime; it ends when the
        // shell drops the tab's sender.
        let (commands, shell_commands) = mpsc::channel::<TabCommand>();
        let (to_runtime, from_shell) = tokio_mpsc::unbounded_channel();
        thread::Builder::new()
            .name(format!("nsn-tab-input-{}", request.id))
            .spawn(move || {
                while let Ok(command) = shell_commands.recv() {
                    if to_runtime.send(command).is_err() {
                        break;
                    }
                }
            })?;
        self.runtime.spawn(drive(
            Arc::clone(&self.backend),
            Arc::clone(&self.wake),
            request.target,
            size,
            Arc::new(events),
            from_shell,
        ));
        Ok(commands)
    }
}

/// Open the session and relay between it and the tab until either side ends.
async fn drive(
    backend: Arc<dyn Backend>,
    wake: Arc<WakeHub>,
    target: ConnectTarget,
    size: TermSize,
    tab: Arc<TabEventSender>,
    mut commands: tokio_mpsc::UnboundedReceiver<TabCommand>,
) {
    let handle = match backend.terminals().open(target, size).await {
        Ok(handle) => handle,
        Err(error) => {
            tab.send(TabEvent::Failed(TabFailure::from_error(&error)));
            return;
        }
    };
    let TerminalHandle {
        id,
        input,
        model,
        mut events,
        completion,
        stats,
    } = handle;
    if !tab.send(TabEvent::SessionId(id.clone()))
        || !tab.send(TabEvent::Attached(AttachedModel(model)))
        || !tab.send(TabEvent::Stats(stats))
    {
        return;
    }
    // Registering wakes the tab once, then on every batch of output.
    let _wake = wake.register(id, {
        let tab = Arc::clone(&tab);
        move || {
            tab.send(TabEvent::Output);
        }
    });

    let mut completion = Some(completion);
    loop {
        tokio::select! {
            outcome = async { completion.as_mut()?.await.ok() }, if completion.is_some() => {
                completion = None;
                let delivered = match outcome {
                    Some(Ok(())) => tab.send(TabEvent::Running),
                    Some(Err(error)) => {
                        tab.send(TabEvent::Failed(TabFailure::from_error(&error)));
                        return;
                    }
                    None => {
                        tab.send(TabEvent::Failed(TabFailure::message(
                            "Session stopped",
                            "The session task stopped unexpectedly",
                        )));
                        return;
                    }
                };
                if !delivered {
                    return;
                }
            }
            event = events.recv() => match event {
                Ok(event) => {
                    if !relay(event, &tab) {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
            command = commands.recv() => match command {
                Some(command) => {
                    // A closed session has nothing to receive input.
                    let _ = input.send(term_input(command)).await;
                }
                // The shell closed the tab; dropping the handle ends the session.
                None => return,
            },
        }
    }
}

/// Forward one session event to the tab. Returns false once the tab is gone.
fn relay(event: SessionEvent, tab: &TabEventSender) -> bool {
    match event {
        // The completion is the single source of the Running state, and a
        // denied line needs no answer.
        SessionEvent::Connected | SessionEvent::Guarded(GuardEvent::Denied { .. }) => true,
        SessionEvent::Title(Some(title)) => tab.send(TabEvent::Title(title)),
        SessionEvent::Title(None) => tab.send(TabEvent::ResetTitle),
        SessionEvent::WorkingDirectory(url) => tab.send(TabEvent::WorkingDirectory(url)),
        SessionEvent::Bell => tab.send(TabEvent::Bell),
        SessionEvent::Clipboard(text) => tab.send(TabEvent::Clipboard(text)),
        SessionEvent::Closed(reason) => tab.send(closed_event(&reason)),
        // The shell shows the modal and answers on the prompt's own channel.
        SessionEvent::Prompt(prompt) => tab.send(TabEvent::Prompt(TabPrompt(prompt))),
        // The shell shows the hold and answers on the prompt's own channel.
        SessionEvent::Guarded(GuardEvent::Held(prompt)) => {
            tab.send(TabEvent::GuardHold(TabGuardHold(prompt)))
        }
    }
}

fn term_input(command: TabCommand) -> TermInput {
    match command {
        TabCommand::Write(bytes) => TermInput::Bytes(bytes),
        TabCommand::Resize(size) => TermInput::Resize(TermSize {
            columns: size.num_cols,
            rows: size.num_lines,
        }),
        TabCommand::Signal(signal) => TermInput::Signal(signal),
        TabCommand::Break => TermInput::Break,
        TabCommand::MappedKey(id) => TermInput::MappedKey(id),
    }
}

/// The tab event that tells the shell a session ended for `reason`: only a lost
/// transport is told apart, because only it reconnects.
fn closed_event(reason: &SessionCloseReason) -> TabEvent {
    let text = close_text(reason);
    match reason {
        SessionCloseReason::ConnectionLost => TabEvent::ConnectionLost(text),
        _ => TabEvent::Closed(text),
    }
}

pub(crate) fn close_text(reason: &SessionCloseReason) -> String {
    match reason {
        SessionCloseReason::UserClosed => "Closed".to_owned(),
        SessionCloseReason::RemoteClosed => "The session ended".to_owned(),
        SessionCloseReason::ConnectionLost => "The connection was lost".to_owned(),
        SessionCloseReason::SessionExpired => "The controller session expired".to_owned(),
        SessionCloseReason::OrganizationChanged => "The controller organization changed".to_owned(),
        SessionCloseReason::Internal { correlation_id } => {
            format!("An internal error ended the session (correlation id {correlation_id})")
        }
    }
}

#[cfg(test)]
mod tests {
    use nsn_term::WindowSize;

    use super::*;

    #[test]
    fn commands_become_terminal_input() {
        assert!(matches!(
            term_input(TabCommand::Write(vec![1, 2])),
            TermInput::Bytes(bytes) if bytes == [1, 2]
        ));
        let resize = TabCommand::Resize(WindowSize {
            num_lines: 30,
            num_cols: 100,
            cell_width: 8,
            cell_height: 16,
        });
        assert!(matches!(
            term_input(resize),
            TermInput::Resize(TermSize {
                columns: 100,
                rows: 30
            })
        ));
        assert!(matches!(term_input(TabCommand::Break), TermInput::Break));
    }

    #[test]
    fn only_a_lost_connection_is_told_apart_from_a_clean_end() {
        assert!(matches!(
            closed_event(&SessionCloseReason::ConnectionLost),
            TabEvent::ConnectionLost(_)
        ));
        for reason in [
            SessionCloseReason::UserClosed,
            SessionCloseReason::RemoteClosed,
            SessionCloseReason::SessionExpired,
            SessionCloseReason::OrganizationChanged,
        ] {
            assert!(matches!(closed_event(&reason), TabEvent::Closed(_)));
        }
    }

    #[test]
    fn every_close_reason_has_text_and_an_internal_one_names_its_correlation_id() {
        for reason in [
            SessionCloseReason::UserClosed,
            SessionCloseReason::RemoteClosed,
            SessionCloseReason::ConnectionLost,
            SessionCloseReason::SessionExpired,
            SessionCloseReason::OrganizationChanged,
        ] {
            assert_ne!(close_text(&reason), "");
        }
        let internal = SessionCloseReason::Internal {
            correlation_id: "c-17".into(),
        };
        assert!(close_text(&internal).contains("c-17"));
    }
}
