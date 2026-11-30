//! Trusted host keys and the handshake decision channel.

use std::time::Duration;

use async_trait::async_trait;
use nsn_core::{BackendError, HostKeyEndpoint, HostKeyRecord, PresentedHostKey};
use tokio::sync::{broadcast, mpsc};

use crate::terminal::SessionEvent;

/// Maximum time an SSH handshake waits for a host-key answer.
pub const HOST_KEY_PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// User answer to an unknown or changed host key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKeyAnswer {
    /// Trust the presented key and continue this connection.
    Trust,
    /// Do not trust the key and stop this connection.
    Cancel,
}

/// The distinction required by the host-key modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostKeyPromptKind {
    /// No key of this type exists for the endpoint.
    Unknown,
    /// A different key of the same type is already trusted.
    Changed {
        /// Previously trusted record whose fingerprint must be shown beside the new one.
        previous: HostKeyRecord,
    },
}

/// A published host-key decision awaiting one UI answer.
#[derive(Clone)]
pub struct HostKeyPrompt {
    /// Endpoint being authenticated.
    pub endpoint: HostKeyEndpoint,
    /// Newly presented public key.
    pub presented: PresentedHostKey,
    /// Unknown or changed classification.
    pub kind: HostKeyPromptKind,
    /// Runtime-ward answer channel. Sending fails if the handshake timed out or closed.
    pub respond: mpsc::Sender<HostKeyAnswer>,
}

/// Result of checking presented key material against the trust store.
pub enum HostKeyDecision {
    /// Key type and bytes match a trusted record; continue without a modal.
    Known,
    /// A prompt was published through `SessionEvent::Prompt`; await its one answer.
    Prompt(mpsc::Receiver<HostKeyAnswer>),
}

/// Trusted-host management and SSH handshake decisions.
#[async_trait]
pub trait HostKeyStore: Send + Sync {
    /// List every trusted key for the Trusted Hosts settings page.
    async fn list(&self) -> Result<Vec<HostKeyRecord>, BackendError>;

    /// Pin a presented key after an explicit user trust decision.
    async fn pin(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyRecord, BackendError>;

    /// Unpin one exact trusted record, returning whether it existed.
    async fn unpin(&self, key: &HostKeyRecord) -> Result<bool, BackendError>;

    /// Clear every trusted key for this backend.
    async fn clear(&self) -> Result<(), BackendError>;

    /// Classify a key and, when needed, publish a prompt on this session's event channel.
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>,
    ) -> Result<HostKeyDecision, BackendError>;
}
