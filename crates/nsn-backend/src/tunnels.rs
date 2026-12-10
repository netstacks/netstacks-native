//! Local-only SSH port forwarding and standalone tunnel service (`docs/11` M2-T9).

use async_trait::async_trait;
use nsn_core::{BackendError, Tunnel};
use tokio::sync::broadcast;

use crate::terminal::SessionPrompt;

/// Live runtime state of one tunnel or active per-session forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelStatus {
    /// Not running.
    Disconnected,
    /// Opening its SSH connection or forward listener.
    Connecting,
    /// Active and forwarding traffic.
    Connected,
    /// Waiting to reconnect after transport loss.
    Reconnecting,
    /// Stopped after exhausting retries or hitting a fatal error.
    Failed,
}

impl TunnelStatus {
    /// Short user-facing status word.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Disconnected => "Disconnected",
            Self::Connecting => "Connecting",
            Self::Connected => "Connected",
            Self::Reconnecting => "Reconnecting",
            Self::Failed => "Failed",
        }
    }

    /// Whether the tunnel is running or attempting to run.
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Connected | Self::Reconnecting
        )
    }
}

/// One tunnel definition combined with its live runtime state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelSnapshot {
    /// Stored or ephemeral forward definition.
    pub tunnel: Tunnel,
    /// Current runtime status.
    pub status: TunnelStatus,
    /// Seconds the tunnel has been connected, when connected.
    pub uptime_secs: Option<u64>,
    /// Bytes sent through this forward.
    pub bytes_tx: u64,
    /// Bytes received through this forward.
    pub bytes_rx: u64,
    /// Last non-secret error message, when failed or reconnecting.
    pub last_error: Option<String>,
    /// Number of reconnect attempts made so far.
    pub retry_count: u32,
    /// Display host of the owning session (for per-session forwards) or tunnel.
    pub via_host: String,
}

/// Events published by a [`TunnelService`].
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum TunnelEvent {
    /// Tunnel list or live status changed; reload snapshots.
    Updated,
    /// A standalone tunnel needs a host-key decision or interactive secret.
    Prompt(SessionPrompt),
}

/// Standalone tunnel lifecycle and per-session port-forward definitions.
///
/// Served by the Local backend (`docs/11` M2-T9); controller backends return
/// `None` until the relay contract exists.
#[async_trait]
pub trait TunnelService: Send + Sync {
    /// List all standalone tunnels plus currently active per-session forwards.
    async fn list(&self) -> Result<Vec<TunnelSnapshot>, BackendError>;

    /// List per-session port forwards saved for `session_id`.
    async fn list_for_session(&self, session_id: &str) -> Result<Vec<Tunnel>, BackendError>;

    /// Create or update one standalone tunnel or per-session forward.
    async fn save(&self, tunnel: Tunnel) -> Result<Tunnel, BackendError>;

    /// Replace all per-session port forwards belonging to `session_id`.
    async fn replace_session_forwards(
        &self,
        session_id: &str,
        forwards: Vec<Tunnel>,
    ) -> Result<Vec<Tunnel>, BackendError>;

    /// Stop (if active) and delete a tunnel definition, returning whether it existed.
    async fn delete(&self, id: &str) -> Result<bool, BackendError>;

    /// Start a standalone tunnel.
    async fn start(&self, id: &str) -> Result<(), BackendError>;

    /// Stop a standalone tunnel.
    async fn stop(&self, id: &str) -> Result<(), BackendError>;

    /// Force an immediate reconnect of a standalone tunnel.
    async fn reconnect(&self, id: &str) -> Result<(), BackendError>;

    /// Start all standalone tunnels marked `auto_start`; any waiting on a locked
    /// vault automatically retry when the vault unlocks.
    fn start_auto_tunnels(&self);

    /// Subscribe to status updates and interactive prompts from standalone tunnels.
    fn events(&self) -> broadcast::Receiver<TunnelEvent>;
}
