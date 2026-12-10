//! A running PTY shell as a byte stream.

use std::sync::Arc;
use std::time::Duration;

use nsn_backend::SessionCloseReason;
use nsn_core::TermSize;
use nsn_log::{debug, warn};
use russh::client::{Handle, Msg};
use russh::{Channel, ChannelMsg, ChannelWriteHalf, Disconnect};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::error::SshError;
use crate::forward::ForwardHandle;
use crate::handler::Handler;

/// Buffered output chunks before the channel window applies back-pressure.
const OUTPUT_BUFFER: usize = 64;
/// Queued input commands.
const COMMAND_BUFFER: usize = 64;
/// How long to wait for the transport's final status after the channel ends.
const TRANSPORT_STATUS_WAIT: Duration = Duration::from_secs(2);

/// Something that happened on the shell.
#[derive(Debug, PartialEq, Eq)]
pub enum ShellEvent {
    /// Bytes from the remote terminal.
    Output(Vec<u8>),
    /// The session ended. This is always the last event.
    Closed(SessionCloseReason),
}

enum Command {
    Write(Vec<u8>),
    Resize(TermSize),
    Close,
}

/// A live PTY shell. Dropping it closes the session.
pub struct ShellSession {
    commands: mpsc::Sender<Command>,
    events: mpsc::Receiver<ShellEvent>,
    target: String,
}

impl ShellSession {
    pub(crate) fn start(
        handle: Arc<Handle<Handler>>,
        jump_handles: Vec<Arc<Handle<Handler>>>,
        forwards: Vec<ForwardHandle>,
        channel: Channel<Msg>,
        target: String,
    ) -> Self {
        let (read_half, write_half) = channel.split();
        let (command_tx, command_rx) = mpsc::channel(COMMAND_BUFFER);
        let (event_tx, event_rx) = mpsc::channel(OUTPUT_BUFFER);
        let (reader_done_tx, reader_done_rx) = oneshot::channel();
        let user_closed = Arc::new(Notify::new());

        tokio::spawn(write_loop(
            write_half,
            command_rx,
            reader_done_rx,
            Arc::clone(&user_closed),
        ));
        tokio::spawn(async move {
            read_loop(
                handle,
                jump_handles,
                forwards,
                read_half,
                event_tx,
                user_closed,
            )
            .await;
            // The writer stops once the reader is gone.
            drop(reader_done_tx);
        });
        Self {
            commands: command_tx,
            events: event_rx,
            target,
        }
    }

    fn closed(&self) -> SshError {
        SshError::SessionClosed {
            target: self.target.clone(),
        }
    }

    /// Send input bytes to the remote terminal.
    ///
    /// # Errors
    ///
    /// Returns [`SshError::SessionClosed`] once the session has ended.
    pub async fn write(&self, bytes: Vec<u8>) -> Result<(), SshError> {
        self.commands
            .send(Command::Write(bytes))
            .await
            .map_err(|_| self.closed())
    }

    /// Tell the server the terminal was resized (`window-change`).
    ///
    /// # Errors
    ///
    /// Returns [`SshError::SessionClosed`] once the session has ended.
    pub async fn resize(&self, size: TermSize) -> Result<(), SshError> {
        self.commands
            .send(Command::Resize(size))
            .await
            .map_err(|_| self.closed())
    }

    /// Wait for the next event. Returns `None` after [`ShellEvent::Closed`].
    pub async fn recv(&mut self) -> Option<ShellEvent> {
        self.events.recv().await
    }

    /// Close the session. The final event is `Closed(UserClosed)`.
    pub async fn close(&self) {
        // A closed session has nothing left to close.
        let _ = self.commands.send(Command::Close).await;
    }
}

async fn write_loop(
    write: ChannelWriteHalf<Msg>,
    mut commands: mpsc::Receiver<Command>,
    mut reader_done: oneshot::Receiver<()>,
    user_closed: Arc<Notify>,
) {
    loop {
        let command = tokio::select! {
            command = commands.recv() => command,
            _ = &mut reader_done => return,
        };
        let sent = match command {
            Some(Command::Write(bytes)) => write.data_bytes(bytes).await,
            Some(Command::Resize(size)) => {
                write
                    .window_change(u32::from(size.columns), u32::from(size.rows), 0, 0)
                    .await
            }
            Some(Command::Close) | None => {
                // Tell the reader first: it must not wait for the peer to confirm.
                user_closed.notify_one();
                let _ = write.close().await;
                return;
            }
        };
        if sent.is_err() {
            debug!("input could not be sent; the session has ended");
            return;
        }
    }
}

async fn read_loop(
    handle: Arc<Handle<Handler>>,
    jump_handles: Vec<Arc<Handle<Handler>>>,
    forwards: Vec<ForwardHandle>,
    mut read: russh::ChannelReadHalf,
    events: mpsc::Sender<ShellEvent>,
    user_closed: Arc<Notify>,
) {
    let mut reason = loop {
        let message = tokio::select! {
            message = read.wait() => message,
            () = user_closed.notified() => break Some(SessionCloseReason::UserClosed),
        };
        match message {
            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                if events
                    .send(ShellEvent::Output(data.to_vec()))
                    .await
                    .is_err()
                {
                    break Some(SessionCloseReason::UserClosed);
                }
            }
            Some(ChannelMsg::Close) => break Some(SessionCloseReason::RemoteClosed),
            Some(_) => {}
            None => break None,
        }
    };
    // Stop every per-session forward before tearing down the SSH handle so its
    // Arc clones are released and remote forwards cancel cleanly.
    for forward in forwards {
        forward.stop().await;
    }
    let final_reason = match reason.take() {
        Some(reason) => {
            let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
            reason
        }
        None => match Arc::try_unwrap(handle) {
            Ok(mut owned) => {
                let reason = transport_reason(&mut owned).await;
                let _ = owned.disconnect(Disconnect::ByApplication, "", "en").await;
                reason
            }
            Err(shared) => {
                let _ = shared.disconnect(Disconnect::ByApplication, "", "en").await;
                SessionCloseReason::ConnectionLost
            }
        },
    };
    let _ = events.send(ShellEvent::Closed(final_reason)).await;
    for jump in jump_handles.into_iter().rev() {
        let _ = jump.disconnect(Disconnect::ByApplication, "", "en").await;
    }
}

/// Classify the end of the transport once the channel stream has stopped.
async fn transport_reason(handle: &mut Handle<Handler>) -> SessionCloseReason {
    match tokio::time::timeout(TRANSPORT_STATUS_WAIT, handle).await {
        Ok(Ok(())) => SessionCloseReason::RemoteClosed,
        Ok(Err(error)) => {
            warn!(error = ?error, "SSH transport ended with an error");
            SessionCloseReason::ConnectionLost
        }
        Err(_) => SessionCloseReason::ConnectionLost,
    }
}
