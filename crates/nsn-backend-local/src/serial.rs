//! The serial session: one device on one dedicated blocking thread.
//!
//! Reading and writing `serialport` is blocking, so each open session owns a
//! dedicated thread (`docs/01-architecture.md` §5, §6.4). The thread opens the
//! device, applies the settings, then alternates draining queued input and
//! reading bytes into the terminal model. It exits when the tab closes (the
//! input channel disconnects) or the device goes away.

use std::collections::VecDeque;
use std::thread;
use std::time::Duration;

use nsn_backend::{SessionCloseReason, SessionEvent, TermInput};
use nsn_core::TermSize;
use nsn_log::{info, warn};
use nsn_serial::{SerialPort, SerialSettings};
use tokio::sync::mpsc::error::TryRecvError;

use crate::session::{SessionTask, window_size};

/// How long an idle worker sleeps between polls.
const IDLE_POLL: Duration = Duration::from_millis(2);
/// Bytes read from the device per call.
const READ_BUFFER: usize = 16 * 1024;

/// Whether the platform reports any serial port right now.
///
/// Called at backend construction to seed the Serial capability.
#[must_use]
pub(crate) fn has_ports() -> bool {
    nsn_serial::available_ports().is_ok_and(|ports| !ports.is_empty())
}

/// Start a session against `settings`.
///
/// # Errors
/// The operating system could not start the thread; the open itself completes
/// through the session's completion channel.
pub(crate) fn start(
    task: SessionTask,
    settings: SerialSettings,
    size: TermSize,
) -> std::io::Result<()> {
    let name = format!("nsn-serial-{}", task.id);
    thread::Builder::new()
        .name(name)
        .spawn(move || run(task, &settings, size))
        .map(drop)
}

fn run(mut task: SessionTask, settings: &SerialSettings, size: TermSize) {
    let _span =
        nsn_log::span!(session = %task.id, port = %settings.device, "serial_session").entered();
    let device = settings.device.clone();
    let mut port = match nsn_serial::open(settings) {
        Ok(port) => port,
        Err(error) => {
            warn!(
                session = %task.id,
                code = nsn_core::UserFacing::code(&error),
                "the serial port could not be opened"
            );
            task.complete(Err(error.into()));
            return;
        }
    };
    info!(session = %task.id, port = %device, "serial session open");
    task.complete(Ok(()));
    task.publish(SessionEvent::Connected);

    let mut grid = window_size(size);
    let mut pending = VecDeque::<Vec<u8>>::new();
    let mut buffer = vec![0_u8; READ_BUFFER];
    let reason = loop {
        let mut worked = false;
        loop {
            match task.input.try_recv() {
                Ok(input) => {
                    worked = true;
                    if !apply(input, &task, &mut port, &mut grid, &mut pending) {
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                // The tab closed: drop the device and exit.
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if let Some(bytes) = pending.front_mut() {
            match port.write(bytes) {
                Ok(()) => {
                    worked = true;
                    pending.pop_front();
                }
                Err(_) => break SessionCloseReason::ConnectionLost,
            }
        }
        match port.read(&mut buffer) {
            Ok(0) => {}
            Ok(count) => {
                worked = true;
                if !deliver(&task, &buffer[..count], grid, &mut pending) {
                    break SessionCloseReason::RemoteClosed;
                }
            }
            Err(error) if is_disconnect(&error) => break SessionCloseReason::ConnectionLost,
            // A timeout (no data this poll) is not an error.
            Err(_) => {}
        }
        if !worked {
            thread::sleep(IDLE_POLL);
        }
    };
    task.publish(SessionEvent::Closed(reason));
}

fn is_disconnect(error: &nsn_serial::SerialError) -> bool {
    nsn_core::UserFacing::code(error) == "serial.disconnected"
}

fn apply(
    input: TermInput,
    task: &SessionTask,
    port: &mut SerialPort,
    grid: &mut nsn_term::WindowSize,
    pending: &mut VecDeque<Vec<u8>>,
) -> bool {
    match input {
        TermInput::Bytes(bytes) => {
            task.stats.record_sent(bytes.len());
            pending.push_back(bytes);
        }
        TermInput::Resize(size) => {
            *grid = window_size(size);
            task.resize_model(size);
        }
        // A mapped key is resolved to bytes before the task sees it.
        TermInput::Signal(_) | TermInput::MappedKey(_) => {}
        // Hold the break line for its duration, then continue reading.
        TermInput::Break => {
            if port.send_break().is_err() {
                return false;
            }
        }
    }
    true
}

/// Feed one chunk into the model and queue its replies. False on exit.
fn deliver(
    task: &SessionTask,
    bytes: &[u8],
    grid: nsn_term::WindowSize,
    pending: &mut VecDeque<Vec<u8>>,
) -> bool {
    let feed = task.feed(bytes, grid);
    pending.extend(feed.replies);
    !feed.exit
}
