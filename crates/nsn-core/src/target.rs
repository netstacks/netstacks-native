//! Backend identities and connection targets.

use std::fmt;

use crate::{SerialFlowControl, SerialParity};

/// Stable identifier for a live terminal or file-transfer session.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(String);

impl SessionId {
    /// Construct an identifier supplied by a backend.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Borrow the identifier for logging and persistence keys.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for SessionId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for SessionId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

/// Non-secret reference to a credential profile.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CredentialRef(String);

impl CredentialRef {
    /// Construct a reference to a profile known by its backend.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Borrow the backend-local profile identifier.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for CredentialRef {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for CredentialRef {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

/// Stable SHA-256 fingerprint text shown to users and held by the UI.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HostKeyFingerprint(String);

impl HostKeyFingerprint {
    /// Construct a fingerprint in `SHA256:...` display form.
    #[must_use]
    pub fn new(fingerprint: impl Into<String>) -> Self {
        Self(fingerprint.into())
    }

    /// Borrow the display and persistence representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HostKeyFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for HostKeyFingerprint {
    fn from(fingerprint: String) -> Self {
        Self(fingerprint)
    }
}

impl From<&str> for HostKeyFingerprint {
    fn from(fingerprint: &str) -> Self {
        Self(fingerprint.to_owned())
    }
}

/// Identity shown on tabs and used to select a backend for a target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BackendIdentity {
    /// The always-available standalone backend.
    Local,
    /// One signed-in Enterprise controller profile.
    Controller {
        /// Stable controller-profile identifier.
        profile_id: String,
        /// Active organization slug.
        org: String,
        /// HTTPS controller base URL; never a credential-bearing URL.
        url: String,
    },
}

/// Logical terminal dimensions requested for a PTY.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSize {
    /// Number of terminal columns.
    pub columns: u16,
    /// Number of terminal rows.
    pub rows: u16,
}

/// Network endpoint whose host is normalized for host-key lookup.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HostKeyEndpoint {
    host: String,
    port: u16,
}

impl HostKeyEndpoint {
    /// Construct an endpoint, lower-casing the host as required by the trust store.
    #[must_use]
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into().to_lowercase(),
            port,
        }
    }

    /// Lower-cased host name or IP literal exactly as keyed by the trust store.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// SSH TCP port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }
}

impl fmt::Display for HostKeyEndpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.host, self.port)
    }
}

/// Public SSH key material presented during a handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedHostKey {
    /// SSH public-key algorithm name.
    pub key_type: String,
    /// Encoded SSH public-key bytes.
    pub public_key: Vec<u8>,
    /// SHA-256 fingerprint displayed in the trust modal.
    pub fingerprint: HostKeyFingerprint,
}

/// Transport used to reach an out-of-band console terminal server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleTransport {
    /// SSH to the terminal server.
    Ssh,
    /// Telnet to the terminal server.
    Telnet,
}

/// A saved or ad-hoc target for an interactive terminal or SFTP connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectTarget {
    /// Open a saved definition by its backend-local identifier.
    Saved {
        /// Backend that owns the definition.
        backend: BackendIdentity,
        /// Saved-session identifier.
        id: String,
    },
    /// Direct SSH target.
    Ssh {
        /// Backend that should open the session.
        backend: BackendIdentity,
        /// Host name or IP literal as typed by the user.
        host: String,
        /// SSH TCP port.
        port: u16,
        /// User name typed by the user. A credential profile's user name wins over it.
        user: Option<String>,
        /// Optional credential profile selected by the user.
        credential: Option<CredentialRef>,
    },
    /// Direct Telnet target.
    Telnet {
        /// Backend that should open the session.
        backend: BackendIdentity,
        /// Host name or IP literal as typed by the user.
        host: String,
        /// Telnet TCP port.
        port: u16,
        /// Optional credential profile for opt-in prompt injection.
        credential: Option<CredentialRef>,
        /// Whether to log in at the device's prompts with the profile's user
        /// name and password. Defaults to off.
        auto_login: bool,
    },
    /// Physical serial-port target.
    Serial {
        /// Backend that should open the session.
        backend: BackendIdentity,
        /// Platform serial device name or path.
        device: String,
        /// Serial baud rate.
        baud_rate: u32,
        /// Serial data bits (5 to 8).
        data_bits: u8,
        /// Serial parity mode.
        parity: SerialParity,
        /// Serial stop bits (1 or 2).
        stop_bits: u8,
        /// Serial flow-control mode.
        flow_control: SerialFlowControl,
    },
    /// Out-of-band console through a terminal server.
    Console {
        /// Backend that should open the session.
        backend: BackendIdentity,
        /// Terminal-server host name or IP literal.
        host: String,
        /// Terminal-server TCP port.
        port: u16,
        /// Protocol used to reach the terminal server.
        transport: ConsoleTransport,
        /// Optional terminal-server credential profile.
        credential: Option<CredentialRef>,
        /// Whether legacy SSH algorithms are enabled for an SSH console.
        legacy_algorithms: bool,
        /// Delay before the wake carriage return, in milliseconds.
        wake_delay_ms: u64,
    },
    /// A local shell with a cleared environment.
    LocalShell {
        /// Backend that should open the session.
        backend: BackendIdentity,
    },
}

impl ConnectTarget {
    /// Identity of the backend that owns this target.
    #[must_use]
    pub const fn backend(&self) -> &BackendIdentity {
        match self {
            Self::Saved { backend, .. }
            | Self::Ssh { backend, .. }
            | Self::Telnet { backend, .. }
            | Self::Serial { backend, .. }
            | Self::Console { backend, .. }
            | Self::LocalShell { backend } => backend,
        }
    }
}
