//! Telnet sessions: a codec-fed pump over a raw TCP stream.
//!
//! The transport is a `tokio` TCP stream, negotiated and decoded by the
//! `nsn-telnet` codec (`docs/01` §6.3). One task feeds the terminal model and
//! writes back the codec's replies and the user's input. Optionally the task
//! logs in at the device's prompts by watching the last 256 characters, and a
//! console variant sends a wake carriage return after a short delay.

use std::time::Duration;

use nsn_backend::{SessionCloseReason, SessionEvent, TermInput, TermSignal};
use nsn_core::{ConnectError, Secret, TermSize};
use nsn_log::{info, warn};
use nsn_telnet::TelnetCodec;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

use crate::session::{SessionTask, window_size};

/// What a Telnet session connects with; secrets are resolved before the task runs.
pub(crate) struct TelnetPlan {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) connect_timeout: Duration,
    /// Opt-in login at the device's prompts.
    pub(crate) auto_login: bool,
    /// User name for prompt login, when auto-login is on.
    pub(crate) username: Option<String>,
    /// Password for prompt login, when auto-login is on.
    pub(crate) password: Option<Secret<String>>,
    /// Send a wake carriage return this many milliseconds after connect.
    pub(crate) wake_cr_ms: Option<u64>,
    /// The terminal-server label, when this is a console; none for a device.
    pub(crate) console_label: Option<String>,
}

/// The login that auto-injection may send, exactly once each.
struct AutoLogin {
    enabled: bool,
    username: Option<String>,
    password: Option<Secret<String>>,
    /// The last 256 characters of device output, for prompt detection.
    recent: Vec<u8>,
    sent_username: bool,
    sent_password: bool,
}

impl AutoLogin {
    fn new(enabled: bool, username: Option<String>, password: Option<Secret<String>>) -> Self {
        Self {
            enabled,
            username,
            password,
            recent: Vec::new(),
            sent_username: false,
            sent_password: false,
        }
    }

    /// Watch a clean chunk of device output and return bytes to send, if any.
    fn watch(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if !self.enabled {
            return None;
        }
        self.recent.extend_from_slice(data);
        if self.recent.len() > 256 {
            let drop = self.recent.len() - 256;
            self.recent.drain(..drop);
        }
        // A device usually ends the prompt with a space ("login: "); match the
        // prompt without the trailing whitespace.
        let tail = String::from_utf8_lossy(&self.recent).to_lowercase();
        let tail = tail.trim_end();
        let ends_with = |candidates: &[&str]| candidates.iter().any(|c| tail.ends_with(c));
        if !self.sent_username
            && let Some(username) = self.username.as_deref()
            && ends_with(&["username:", "login:", "user:", "user name:"])
        {
            self.sent_username = true;
            self.recent.clear();
            return Some(format!("{username}\r\n").into_bytes());
        }
        if self.sent_username
            && !self.sent_password
            && let Some(password) = self.password.as_ref()
            && ends_with(&["password:", "secret:"])
        {
            self.sent_password = true;
            self.recent.clear();
            let mut out = password.expose_secret().clone().into_bytes();
            out.extend_from_slice(b"\r\n");
            return Some(out);
        }
        None
    }
}

/// Write `bytes` to the peer and count them. Returns false when the write failed.
async fn send(task: &SessionTask, writer: &OwnedWriteHalf, bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    task.stats.record_sent(bytes.len());
    match write_stream(writer, bytes).await {
        Ok(()) => true,
        Err(error) => {
            warn!(session = %task.id, error = %error, "Telnet output could not be sent");
            false
        }
    }
}

async fn write_stream(writer: &OwnedWriteHalf, bytes: &[u8]) -> std::io::Result<()> {
    writer.writable().await?;
    let mut written = 0;
    while written < bytes.len() {
        match writer.try_write(&bytes[written..]) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(n) => written += n,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                writer.writable().await?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Connect and run a Telnet session until it closes or the tab goes away.
pub(crate) async fn run(mut task: SessionTask, plan: TelnetPlan, size: TermSize) {
    let label = format!("{}:{}", plan.host, plan.port);
    let target = plan.console_label.clone().unwrap_or_else(|| label.clone());
    let stream = match tokio::time::timeout(
        plan.connect_timeout,
        TcpStream::connect((plan.host.as_str(), plan.port)),
    )
    .await
    {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => {
            let error = match error.kind() {
                std::io::ErrorKind::ConnectionRefused => ConnectError::TelnetRefused {
                    target: target.clone(),
                },
                std::io::ErrorKind::TimedOut => ConnectError::TelnetTimeout {
                    target: target.clone(),
                },
                _ => ConnectError::TelnetUnreachable {
                    target: target.clone(),
                },
            };
            warn!(session = %task.id, endpoint = %label, code = error_code(&error), "Telnet connection failed");
            task.complete(Err(error));
            return;
        }
        Err(_) => {
            warn!(session = %task.id, endpoint = %label, code = "telnet.timeout", "Telnet connect timed out");
            task.complete(Err(ConnectError::TelnetTimeout {
                target: target.clone(),
            }));
            return;
        }
    };
    stream.set_nodelay(true).ok();
    let (reader, writer) = stream.into_split();
    let mut codec = TelnetCodec::new(size);
    let mut auto = AutoLogin::new(plan.auto_login, plan.username.clone(), plan.password);
    let mut grid = window_size(size);
    task.resize_model(size);
    let _ = send(&task, &writer, &codec.start()).await;
    task.complete(Ok(()));
    task.publish(SessionEvent::Connected);
    info!(session = %task.id, endpoint = %label, "Telnet session open");
    if let Some(delay_ms) = plan.wake_cr_ms {
        // A serial line shows nothing until it sees input; nudge it once.
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        let _ = send(&task, &writer, &codec.encode(b"\r")).await;
    }
    let reason = pump(&mut task, reader, &writer, &mut codec, &mut auto, &mut grid).await;
    task.publish(SessionEvent::Closed(reason));
}

fn error_code(error: &ConnectError) -> &'static str {
    nsn_core::UserFacing::code(error)
}

/// Move bytes between the peer and the model until the session ends.
async fn pump(
    task: &mut SessionTask,
    mut reader: OwnedReadHalf,
    writer: &OwnedWriteHalf,
    codec: &mut TelnetCodec,
    auto: &mut AutoLogin,
    grid: &mut nsn_term::WindowSize,
) -> SessionCloseReason {
    let mut buf = [0_u8; 4096];
    loop {
        tokio::select! {
            read = reader.read(&mut buf) => {
                let bytes = match read {
                    Ok(0) => break SessionCloseReason::RemoteClosed,
                    Ok(n) => &buf[..n],
                    Err(error) => {
                        warn!(session = %task.id, error = %error, "Telnet connection lost");
                        break SessionCloseReason::ConnectionLost;
                    }
                };
                let decoded = codec.receive(bytes);
                let mut lost = false;
                if !decoded.replies.is_empty() {
                    lost = lost || !send(task, writer, &decoded.replies).await;
                }
                let feed = task.feed(&decoded.data, *grid);
                for reply in feed.replies {
                    lost = lost || !send(task, writer, &reply).await;
                }
                if let Some(response) = auto.watch(&decoded.data) {
                    lost = lost || !send(task, writer, &response).await;
                }
                if lost {
                    break SessionCloseReason::ConnectionLost;
                }
                if feed.exit {
                    break SessionCloseReason::RemoteClosed;
                }
            }
            input = task.input.recv() => match input {
                Some(TermInput::Bytes(bytes)) => {
                    let encoded = codec.encode(&bytes);
                    if !send(task, writer, &encoded).await {
                        break SessionCloseReason::ConnectionLost;
                    }
                }
                Some(TermInput::Resize(size)) => {
                    *grid = window_size(size);
                    task.resize_model(size);
                    if let Some(naws) = codec.resize(size)
                        && !send(task, writer, &naws).await
                    {
                        break SessionCloseReason::ConnectionLost;
                    }
                }
                Some(TermInput::Signal(TermSignal::Break) | TermInput::Break) => {
                    if !send(task, writer, &TelnetCodec::break_signal()).await {
                        break SessionCloseReason::ConnectionLost;
                    }
                }
                // A mapped key is resolved to bytes before the task sees it.
                Some(TermInput::Signal(_) | TermInput::MappedKey(_)) => {}
                None => break SessionCloseReason::UserClosed,
            },
        }
    }
}
