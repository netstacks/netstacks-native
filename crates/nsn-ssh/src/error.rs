//! Typed SSH errors with stable codes.
//!
//! Variants carry only the endpoint label. Credential values, key material and
//! server-supplied text never enter an error, so `Display` and `Debug` are safe
//! to log.

use nsn_core::{Acted, ConnectError, NextAction, Page, UserFacing};
use thiserror::Error;

/// Failures from connecting, authenticating and running an SSH shell.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SshError {
    /// The server actively refused the TCP connection.
    #[error("{target} refused the connection")]
    ConnectRefused {
        /// Endpoint label.
        target: String,
    },
    /// No TCP connection could be made (name resolution, routing or I/O failure).
    #[error("{target} could not be reached")]
    Unreachable {
        /// Endpoint label.
        target: String,
    },
    /// The TCP connection or the SSH handshake did not finish in time.
    #[error("the connection to {target} timed out")]
    Timeout {
        /// Endpoint label.
        target: String,
    },
    /// Client and server share no algorithm of some kind.
    #[error("no common SSH algorithms with {target}")]
    NoCommonAlgorithm {
        /// Endpoint label.
        target: String,
        /// Whether the legacy switch was already on for the session.
        legacy_enabled: bool,
    },
    /// The SSH handshake failed for another protocol reason.
    #[error("the SSH handshake with {target} failed")]
    Protocol {
        /// Endpoint label.
        target: String,
    },
    /// The user did not trust the presented host key.
    #[error("the host key for {target} was not trusted")]
    HostKeyRejected {
        /// Endpoint label.
        target: String,
    },
    /// The host-key prompt was not answered within the bound.
    #[error("the host key for {target} was not answered within 120 seconds")]
    HostKeyUnanswered {
        /// Endpoint label.
        target: String,
    },
    /// The host-key store could not classify the key.
    #[error("the host key for {target} could not be checked")]
    HostKeyUnavailable {
        /// Endpoint label.
        target: String,
    },
    /// Every authentication method was rejected or could not be attempted.
    #[error("authentication was rejected by {target}")]
    AuthRejected {
        /// Endpoint label.
        target: String,
    },
    /// The user cancelled a password, passphrase or keyboard-interactive prompt.
    #[error("authentication to {target} was cancelled")]
    AuthCancelled {
        /// Endpoint label.
        target: String,
    },
    /// The server refused the PTY or shell request, or the channel failed to open.
    #[error("{target} refused to start a terminal session")]
    ChannelRefused {
        /// Endpoint label.
        target: String,
    },
    /// The session is closed; input can no longer be sent.
    #[error("the session to {target} is closed")]
    SessionClosed {
        /// Endpoint label.
        target: String,
    },
}

impl UserFacing for SshError {
    fn title(&self) -> &'static str {
        match self {
            Self::AuthRejected { .. } => "Authentication failed",
            Self::HostKeyRejected { .. }
            | Self::HostKeyUnanswered { .. }
            | Self::HostKeyUnavailable { .. } => "Host key not trusted",
            _ => "Could not connect",
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::ConnectRefused { target } => format!(
                "{target} refused the connection. Check the port and that the SSH service is running."
            ),
            Self::Unreachable { target } => format!(
                "No connection to {target} could be established. Check the address and network."
            ),
            Self::Timeout { target } => format!(
                "The connection to {target} did not complete in time. Check the address and network."
            ),
            Self::NoCommonAlgorithm {
                target,
                legacy_enabled: false,
            } => format!(
                "{target} offers only algorithms that are disabled by default. If it is an older device, enable Legacy algorithms for this session."
            ),
            Self::NoCommonAlgorithm {
                target,
                legacy_enabled: true,
            } => format!(
                "{target} offers no algorithm this client supports, even with Legacy algorithms enabled."
            ),
            Self::Protocol { target } => {
                format!("The SSH handshake with {target} failed before authentication.")
            }
            Self::HostKeyRejected { target } => format!(
                "The host key for {target} was not trusted. No connection or trust-store change was made."
            ),
            Self::HostKeyUnanswered { target } => format!(
                "The host-key decision for {target} was not answered within 120 seconds, so the handshake stopped without trusting the key."
            ),
            Self::HostKeyUnavailable { target } => format!(
                "The trusted host keys could not be checked for {target}, so the handshake stopped without trusting the key."
            ),
            Self::AuthRejected { target } => format!(
                "{target} rejected every authentication method that was tried. Review the credential profile; credential values are not shown."
            ),
            Self::AuthCancelled { target } => {
                format!("Authentication to {target} was cancelled before it completed.")
            }
            Self::ChannelRefused { target } => {
                format!("{target} accepted authentication but refused to open a terminal.")
            }
            Self::SessionClosed { target } => {
                format!("The session to {target} is closed, so input was not sent.")
            }
        }
    }

    fn acted(&self) -> Acted {
        Acted::Nothing
    }

    fn next(&self) -> Option<NextAction> {
        match self {
            Self::HostKeyRejected { .. } | Self::HostKeyUnanswered { .. } => {
                Some(NextAction::TrustHostKey)
            }
            Self::AuthRejected { .. } => Some(NextAction::OpenSettings(Page::Profiles)),
            Self::SessionClosed { .. } => None,
            _ => Some(NextAction::Retry),
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::ConnectRefused { .. } => "ssh.connect.refused",
            Self::Unreachable { .. } => "ssh.connect.unreachable",
            Self::Timeout { .. } => "ssh.timeout",
            Self::NoCommonAlgorithm { .. } => "ssh.algorithms.mismatch",
            Self::Protocol { .. } => "ssh.protocol",
            Self::HostKeyRejected { .. } => "ssh.host_key.declined",
            Self::HostKeyUnanswered { .. } => "ssh.host_key.unanswered",
            Self::HostKeyUnavailable { .. } => "ssh.host_key.unavailable",
            Self::AuthRejected { .. } => "ssh.auth.rejected",
            Self::AuthCancelled { .. } => "ssh.auth.cancelled",
            Self::ChannelRefused { .. } => "ssh.channel.refused",
            Self::SessionClosed { .. } => "ssh.session.closed",
        }
    }
}

impl From<SshError> for ConnectError {
    fn from(error: SshError) -> Self {
        match error {
            SshError::HostKeyRejected { target } => Self::HostKeyDeclined { target },
            SshError::HostKeyUnanswered { target } => Self::HostKeyUnanswered { target },
            SshError::AuthRejected { target } => Self::AuthenticationRejected { target },
            SshError::AuthCancelled { target } => Self::Cancelled { target },
            SshError::ConnectRefused { target }
            | SshError::Unreachable { target }
            | SshError::Timeout { target }
            | SshError::NoCommonAlgorithm { target, .. }
            | SshError::Protocol { target }
            | SshError::HostKeyUnavailable { target }
            | SshError::ChannelRefused { target }
            | SshError::SessionClosed { target } => Self::Unreachable { target },
        }
    }
}
