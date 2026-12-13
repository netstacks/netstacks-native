//! Trusted host keys and the handshake decision channel.

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use nsn_core::{BackendError, HostKeyEndpoint, HostKeyRecord, PresentedHostKey};
use tokio::sync::{broadcast, mpsc};

use crate::data_files::KnownHostKey;
use crate::terminal::SessionEvent;

/// Maximum time an SSH handshake waits for a host-key answer.
pub const HOST_KEY_PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// Position of a host-key prompt inside a multi-hop jump chain (`docs/11` M2-T5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HopLabel {
    /// Display name or endpoint of the hop being verified.
    pub name: String,
    /// 1-based position in the chain.
    pub index: usize,
    /// Total number of hops in the chain, including the final target.
    pub total: usize,
}

impl fmt::Display for HopLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} (hop {} of {})",
            self.name, self.index, self.total
        )
    }
}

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
    /// Which hop in a multi-hop jump chain this prompt belongs to, or `None` for direct connects.
    pub hop: Option<Box<HopLabel>>,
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

/// What importing host keys from another trust store did (`docs/11` M2-T16).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownHostsImport {
    /// Keys newly trusted, with source `imported`.
    pub added: usize,
    /// Keys that were already trusted, left as they were.
    pub already_trusted: usize,
    /// Keys left out because the host already trusts a different key of the
    /// same type: a changed key is never replaced by an import. One line each.
    pub conflicts: Vec<String>,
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

    /// Trust the keys of another store one way, with source `imported`. A key
    /// that conflicts with a trusted one of the same host and type is left out
    /// and reported; nothing is replaced.
    async fn import_known_hosts(
        &self,
        keys: Vec<KnownHostKey>,
    ) -> Result<KnownHostsImport, BackendError>;

    /// Clear every trusted key for this backend.
    async fn clear(&self) -> Result<(), BackendError>;

    /// Classify a key and, when needed, publish a prompt on this session's event channel.
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>,
    ) -> Result<HostKeyDecision, BackendError>;

    /// Like [`HostKeyStore::decide`], tagging any published prompt with its jump-chain hop.
    async fn decide_for_hop(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>,
        _hop: Option<HopLabel>,
    ) -> Result<HostKeyDecision, BackendError> {
        self.decide(endpoint, presented, events).await
    }
}
