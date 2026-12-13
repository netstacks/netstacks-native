//! The local-shell session: one PTY on one dedicated worker thread.
//!
//! The PTY is polled, so the worker never blocks a runtime thread. It reads
//! output into the terminal model, writes queued input, and reports the end of
//! the shell as a [`SessionCloseReason`].

use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;
use std::time::{Duration, Instant};

use nsn_backend::{SessionCloseReason, SessionEvent, TermInput, TermSignal};
use nsn_core::{ConnectError, TermSize};
use nsn_log::{info, warn};
use nsn_term::local_shell::LocalShell;
use nsn_term::{LocalShellOptions, WindowSize};
use tokio::sync::mpsc::error::TryRecvError;

use crate::db::correlation_id;
use crate::session::{SessionTask, window_size};

/// How long the worker keeps reading an exited child's PTY after the last data.
const EXIT_DRAIN_GRACE: Duration = Duration::from_millis(100);
/// How long an idle worker sleeps between polls of the PTY and the input queue.
const IDLE_POLL: Duration = Duration::from_millis(2);
/// Bytes read from the PTY per call.
const READ_BUFFER: usize = 16 * 1024;

/// Start the worker thread for a local shell.
///
/// # Errors
/// The operating system could not start the thread.
pub(crate) fn start(
    task: SessionTask,
    options: LocalShellOptions,
    size: TermSize,
) -> io::Result<()> {
    let name = format!("nsn-local-shell-{}", task.id);
    thread::Builder::new()
        .name(name)
        .spawn(move || run_guarded(task, &options, size))
        .map(drop)
}

/// A panic ends only this session, with a correlation id in the log.
fn run_guarded(mut task: SessionTask, options: &LocalShellOptions, size: TermSize) {
    let _span = nsn_log::span!(session = %task.id, "local_shell").entered();
    let outcome = catch_unwind(AssertUnwindSafe(|| run(&mut task, options, size)));
    if outcome.is_err() {
        let correlation_id = correlation_id();
        warn!(session = %task.id, correlation_id = %correlation_id, "the local-shell worker panicked");
        task.publish(SessionEvent::Closed(SessionCloseReason::Internal {
            correlation_id,
        }));
    }
}

fn run(task: &mut SessionTask, options: &LocalShellOptions, size: TermSize) {
    let mut grid = window_size(size);
    let mut shell = match LocalShell::spawn(options, grid, 0) {
        Ok(shell) => shell,
        Err(error) => {
            let correlation_id = correlation_id();
            warn!(session = %task.id, correlation_id = %correlation_id, error = %error, "the local shell could not start");
            task.complete(Err(ConnectError::Internal {
                target: "local shell".to_owned(),
                correlation_id,
            }));
            return;
        }
    };
    info!(session = %task.id, "local shell started");
    task.complete(Ok(()));
    task.publish(SessionEvent::Connected);

    let mut pending = VecDeque::<Vec<u8>>::new();
    let mut buffer = vec![0_u8; READ_BUFFER];
    let reason = loop {
        let mut worked = false;
        loop {
            match task.input.try_recv() {
                Ok(input) => {
                    worked = true;
                    apply(input, task, &mut shell, &mut grid, &mut pending);
                }
                Err(TryRecvError::Empty) => break,
                // The tab dropped its handle: close the shell by dropping it.
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if let Some(bytes) = pending.front_mut() {
            match shell.write(bytes) {
                Ok(0) => {}
                Ok(written) => {
                    worked = true;
                    bytes.drain(..written);
                    if bytes.is_empty() {
                        pending.pop_front();
                    }
                }
                Err(error) if retryable(&error) => {}
                Err(_) => break SessionCloseReason::ConnectionLost,
            }
        }
        match shell.read(&mut buffer) {
            Ok(0) => {}
            Ok(count) => {
                worked = true;
                if !deliver(task, &buffer[..count], grid, &mut pending) {
                    break SessionCloseReason::RemoteClosed;
                }
            }
            Err(error) if retryable(&error) => {}
            Err(_) => {
                // A PTY read fails once the child is gone; that is an exit, not a loss.
                break if shell.next_child_event().is_some() {
                    SessionCloseReason::RemoteClosed
                } else {
                    SessionCloseReason::ConnectionLost
                };
            }
        }
        if shell.next_child_event().is_some() {
            drain_after_exit(task, &mut shell, &mut buffer, grid, &mut pending);
            break SessionCloseReason::RemoteClosed;
        }
        if !worked {
            thread::sleep(IDLE_POLL);
        }
    };
    task.publish(SessionEvent::Closed(reason));
}

fn retryable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

fn apply(
    input: TermInput,
    task: &SessionTask,
    shell: &mut LocalShell,
    grid: &mut WindowSize,
    pending: &mut VecDeque<Vec<u8>>,
) {
    match input {
        TermInput::Bytes(bytes) => {
            task.stats.record_sent(bytes.len());
            pending.push_back(bytes);
        }
        TermInput::Resize(size) => {
            *grid = window_size(size);
            task.resize_model(size);
            shell.resize(*grid);
        }
        TermInput::Signal(signal) => {
            if let Some(byte) = signal_byte(signal) {
                pending.push_back(vec![byte]);
            }
        }
        // The local shell's PTY has no break line; a requested break does nothing.
        // A mapped key is resolved to bytes before the task sees it.
        TermInput::Break | TermInput::MappedKey(_) => {}
    }
}

/// The control character a terminal line discipline turns into the signal.
///
/// `None` means the transport has no single-byte spelling: the local shell and
/// the SSH byte stream cannot assert RFC 4335 break, so Break is refused here.
pub(crate) const fn signal_byte(signal: TermSignal) -> Option<u8> {
    match signal {
        TermSignal::Interrupt => Some(0x03),
        TermSignal::Suspend => Some(0x1a),
        TermSignal::Quit => Some(0x1c),
        TermSignal::Break => None,
    }
}

/// Feed one chunk and queue the terminal's replies. False when the terminal asked to end.
fn deliver(
    task: &SessionTask,
    bytes: &[u8],
    grid: WindowSize,
    pending: &mut VecDeque<Vec<u8>>,
) -> bool {
    let feed = task.feed(bytes, grid);
    pending.extend(feed.replies);
    !feed.exit
}

/// After the child exits, read what is still buffered in the PTY so a
/// short-lived program's last output is not lost. Stops at end of file, at a
/// read error, or once reads have returned no data for [`EXIT_DRAIN_GRACE`].
fn drain_after_exit(
    task: &SessionTask,
    shell: &mut LocalShell,
    buffer: &mut [u8],
    grid: WindowSize,
    pending: &mut VecDeque<Vec<u8>>,
) {
    let mut deadline = Instant::now() + EXIT_DRAIN_GRACE;
    while Instant::now() < deadline {
        match shell.read(buffer) {
            Ok(0) => thread::sleep(IDLE_POLL),
            Ok(count) => {
                if !deliver(task, &buffer[..count], grid, pending) {
                    return;
                }
                deadline = Instant::now() + EXIT_DRAIN_GRACE;
            }
            Err(error) if retryable(&error) => thread::sleep(IDLE_POLL),
            Err(_) => return,
        }
    }
}
