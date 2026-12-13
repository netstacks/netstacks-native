//! Interactive terminal service, input, handles, and session events.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::sync::FairMutex;
use async_trait::async_trait;
use nsn_core::{ConnectError, ConnectTarget, Secret, SessionId, TermSize};
use nsn_term::TerminalModel;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::host_keys::HostKeyPrompt;

/// Out-of-band signal requested for a live session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermSignal {
    /// Interrupt the foreground process.
    Interrupt,
    /// Suspend the foreground process.
    Suspend,
    /// Quit the foreground process.
    Quit,
    /// Assert a break on the remote line: Telnet IAC BRK, or the SSH RFC 4335
    /// break request where the transport supports it.
    Break,
}

/// Input from a terminal view to its session task.
///
/// This intentionally has no `Debug` implementation: bytes may contain a password
/// typed at an echo-off prompt. Mouse reports and paste hygiene are encoded by
/// `nsn-term` before being sent as [`TermInput::Bytes`].
pub enum TermInput {
    /// Encoded terminal input bytes.
    Bytes(Vec<u8>),
    /// Resize both the remote PTY and the terminal model.
    Resize(TermSize),
    /// Send an out-of-band session signal.
    Signal(TermSignal),
    /// Hold the serial break line for its configured duration (`docs/11` M2-T7).
    ///
    /// A transport that has no break line (SSH, the local shell) ignores it.
    Break,
    /// Type the command of the secret mapped key with this id, then Enter
    /// (`docs/11` M2-T13). The runtime resolves the command from the vault and
    /// writes it the way typed input is written, so Guard checks it there; the
    /// command never reaches the UI.
    MappedKey(String),
}

/// Kind of a secret-bearing authentication prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretPromptKind {
    /// Login password.
    Password,
    /// Private-key passphrase.
    Passphrase,
    /// One keyboard-interactive response; repeated events carry multi-step exchanges.
    KeyboardInteractive,
}

/// Runtime-ward answer channel for a password, passphrase, or keyboard-interactive prompt.
#[derive(Clone)]
pub struct SecretPrompt {
    /// Authentication prompt kind.
    pub kind: SecretPromptKind,
    /// Device-supplied prompt text without any response value.
    pub message: String,
    /// Whether the response may be shown while typed (keyboard-interactive `echo`).
    ///
    /// Password and passphrase prompts are never echoed.
    pub echo: bool,
    /// Channel on which exactly one zeroizing response is sent.
    pub respond: mpsc::Sender<Secret<String>>,
}

/// Any prompt that temporarily holds the connection state machine.
#[allow(clippy::large_enum_variant)] // Prompts are rare interactive events; boxing adds noise at every match.
#[derive(Clone)]
pub enum SessionPrompt {
    /// Unknown or changed SSH host key.
    HostKey(HostKeyPrompt),
    /// Password, passphrase, or keyboard-interactive response.
    Secret(SecretPrompt),
}

/// User decision for a locally held Guard line or a controller policy hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardAnswer {
    /// Send the held line once.
    Proceed,
    /// Drop the held line.
    Cancel,
}

/// A line awaiting explicit Guard or controller-policy approval.
#[derive(Clone)]
pub struct GuardPrompt {
    /// Exact line under review; it is not recorded by the input recorder.
    pub line: String,
    /// Deterministic local Guard rule or controller policy rule that held it.
    pub rule: String,
    /// The objects the line acts on, as Guard names them. Empty when the rule names none.
    pub objects: Vec<String>,
    /// How many lines the hold covers: one for a typed line, more for a pasted block.
    pub block_lines: usize,
    /// Runtime-ward decision channel.
    pub respond: mpsc::Sender<GuardAnswer>,
}

/// Guard and controller-policy outcomes for a submitted line.
#[derive(Clone)]
pub enum GuardEvent {
    /// The line is held pending a user decision.
    Held(GuardPrompt),
    /// Policy denied the line; it was not sent and the session remains open.
    Denied {
        /// Line that was dropped.
        line: String,
        /// Policy rule that denied it.
        rule: String,
    },
}

/// Why a live session entered its read-only closed state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionCloseReason {
    /// The user closed the session.
    UserClosed,
    /// The remote peer closed normally.
    RemoteClosed,
    /// The transport was lost and no resumable stream is available.
    ConnectionLost,
    /// The controller session expired.
    SessionExpired,
    /// The controller profile changed active organization.
    OrganizationChanged,
    /// An internal task failed; details are available under this correlation id.
    Internal {
        /// Log correlation identifier.
        correlation_id: String,
    },
}

/// Events emitted by one interactive session.
///
/// No `Debug` implementation is provided because prompt and Guard fields can
/// contain user input that must stay out of logs.
#[derive(Clone)]
pub enum SessionEvent {
    /// The transport, authentication, and PTY are ready.
    Connected,
    /// Authentication or host-key verification needs user input.
    Prompt(SessionPrompt),
    /// Guard or controller policy held or denied a line.
    Guarded(GuardEvent),
    /// The device set its title (`Some`) or reset it (`None`).
    Title(Option<String>),
    /// The shell reported a new working directory (OSC 7), as the
    /// `file://host/path` URL it sent.
    WorkingDirectory(String),
    /// The device rang the bell (BEL).
    Bell,
    /// The device stored text on the clipboard and the session's OSC 52 policy permits it.
    Clipboard(String),
    /// The session closed; its terminal model remains available as scrollback.
    Closed(SessionCloseReason),
}

/// What the two ends of an SSH session agreed, for the session details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionConnection {
    /// The login name the session authenticated as.
    pub user: String,
    /// The negotiated cipher, as the protocol names it.
    pub cipher: String,
    /// The negotiated key-exchange algorithm, as the protocol names it.
    pub kex: String,
    /// Intermediate jump hops traversed to reach the target, in connection order.
    /// Empty for a direct connection.
    pub jump_chain: Vec<String>,
}

/// One active per-session port forward riding on a live SSH tab (`docs/11` M2-T9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveForward {
    /// Display name or specification.
    pub name: String,
    /// Short specification (e.g. `L 127.0.0.1:8080 -> localhost:80`).
    pub spec: String,
}

/// Facts about one live session that the UI reads when it shows its details.
///
/// The session task writes them and the UI reads them; none is secret. Byte
/// counts are of the terminal stream: output received from the device and
/// input sent to it.
#[derive(Debug, Default)]
pub struct SessionStats {
    received: AtomicU64,
    sent: AtomicU64,
    connection: Mutex<Option<SessionConnection>>,
    forwards: Mutex<Vec<ActiveForward>>,
}

impl SessionStats {
    /// Count `bytes` of output received from the device.
    pub fn record_received(&self, bytes: usize) {
        self.received
            .fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// Count `bytes` of input sent to the device.
    pub fn record_sent(&self, bytes: usize) {
        self.sent
            .fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// Bytes of output received so far.
    #[must_use]
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    /// Bytes of input sent so far.
    #[must_use]
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    /// Record what the connection negotiated, once it is established.
    pub fn set_connection(&self, connection: SessionConnection) {
        *self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(connection);
    }

    /// What the connection negotiated, once it is established.
    #[must_use]
    pub fn connection(&self) -> Option<SessionConnection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Record the active per-session port forwards riding on this session.
    pub fn set_forwards(&self, forwards: Vec<ActiveForward>) {
        *self.forwards.lock().unwrap_or_else(PoisonError::into_inner) = forwards;
    }

    /// Active per-session port forwards riding on this session.
    #[must_use]
    pub fn forwards(&self) -> Vec<ActiveForward> {
        self.forwards
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The live end of one interactive session, owned by its tab.
///
/// Dropping the handle drops its input sender and closes the session task.
pub struct TerminalHandle {
    /// Stable live-session identifier.
    pub id: SessionId,
    /// Byte, resize, and signal input for the session task.
    pub input: mpsc::Sender<TermInput>,
    /// Model fed by the session task and read briefly by the UI renderer.
    pub model: Arc<FairMutex<TerminalModel>>,
    /// Connection, prompt, Guard, and close events.
    pub events: broadcast::Receiver<SessionEvent>,
    /// Resolves when the connection succeeds or fails, including host-key timeout errors.
    ///
    /// The handle and its event receiver are returned before authentication so
    /// the UI can answer prompts while this outcome is pending.
    pub completion: oneshot::Receiver<Result<(), ConnectError>>,
    /// Byte counts and, for SSH, what was negotiated; read by the session details.
    pub stats: Arc<SessionStats>,
}

/// Opens interactive sessions for saved and ad-hoc targets.
#[async_trait]
pub trait TerminalService: Send + Sync {
    /// Start connecting and return the prompt-capable handle.
    ///
    /// Immediate target-validation failures are returned directly. Transport,
    /// authentication, and host-key outcomes resolve through `TerminalHandle::completion`.
    async fn open(
        &self,
        target: ConnectTarget,
        size: TermSize,
    ) -> Result<TerminalHandle, ConnectError>;
}
