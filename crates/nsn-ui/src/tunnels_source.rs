//! The UI-side face of [`TunnelService`](nsn_backend::TunnelService) (`docs/11` M2-T9).

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, TunnelEvent, TunnelSnapshot};
use nsn_core::{BackendError, BackendIdentity, Tunnel, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::inbox::EventSender;
use crate::sessions_source::{SourceFailure, SourceReply};

/// Standalone tunnels and per-session port forwards, as the UI sees them.
pub trait TunnelsSource {
    /// Load all standalone tunnels and active per-session forwards with live status.
    fn list(&self) -> SourceReply<Vec<TunnelSnapshot>>;

    /// Load per-session port forwards saved for `session_id`.
    fn list_for_session(&self, session_id: &str) -> SourceReply<Vec<Tunnel>>;

    /// Create or update one standalone tunnel or per-session forward.
    fn save(&self, tunnel: Tunnel) -> SourceReply<Tunnel>;

    /// Replace all per-session port forwards belonging to `session_id`.
    fn replace_session_forwards(
        &self,
        session_id: &str,
        forwards: Vec<Tunnel>,
    ) -> SourceReply<Vec<Tunnel>>;

    /// Stop and delete a tunnel by id.
    fn delete(&self, id: &str) -> SourceReply<()>;

    /// Start a standalone tunnel.
    fn start(&self, id: &str) -> SourceReply<()>;

    /// Stop a standalone tunnel.
    fn stop(&self, id: &str) -> SourceReply<()>;

    /// Reconnect a standalone tunnel.
    fn reconnect(&self, id: &str) -> SourceReply<()>;

    /// Start all standalone tunnels marked `auto_start`.
    fn start_auto_tunnels(&self);

    /// Subscribe to status updates and host-key/secret prompts from standalone tunnels.
    fn watch(&self, events: EventSender<TunnelEvent>);
}

/// [`TunnelsSource`] backed by a [`Backend`] that serves [`TunnelService`].
pub struct BackendTunnelsSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendTunnelsSource {
    /// The local backend's tunnel service, or `None` when absent.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.tunnels()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> SourceReply<T> {
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work.await.map_err(|error| {
                SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
            });
            let _ = tx.send(outcome);
        });
        rx
    }
}

fn unavailable() -> BackendError {
    BackendError::Unavailable {
        service: "tunnels".to_owned(),
    }
}

impl TunnelsSource for BackendTunnelsSource {
    fn list(&self) -> SourceReply<Vec<TunnelSnapshot>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move { backend.tunnels().ok_or_else(unavailable)?.list().await })
    }

    fn list_for_session(&self, session_id: &str) -> SourceReply<Vec<Tunnel>> {
        let backend = Arc::clone(&self.backend);
        let session_id = session_id.to_owned();
        self.reply(async move {
            backend
                .tunnels()
                .ok_or_else(unavailable)?
                .list_for_session(&session_id)
                .await
        })
    }

    fn save(&self, tunnel: Tunnel) -> SourceReply<Tunnel> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            backend
                .tunnels()
                .ok_or_else(unavailable)?
                .save(tunnel)
                .await
        })
    }

    fn replace_session_forwards(
        &self,
        session_id: &str,
        forwards: Vec<Tunnel>,
    ) -> SourceReply<Vec<Tunnel>> {
        let backend = Arc::clone(&self.backend);
        let session_id = session_id.to_owned();
        self.reply(async move {
            backend
                .tunnels()
                .ok_or_else(unavailable)?
                .replace_session_forwards(&session_id, forwards)
                .await
        })
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        let id = id.to_owned();
        self.reply(async move {
            backend
                .tunnels()
                .ok_or_else(unavailable)?
                .delete(&id)
                .await
                .map(|_| ())
        })
    }

    fn start(&self, id: &str) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        let id = id.to_owned();
        self.reply(async move { backend.tunnels().ok_or_else(unavailable)?.start(&id).await })
    }

    fn stop(&self, id: &str) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        let id = id.to_owned();
        self.reply(async move { backend.tunnels().ok_or_else(unavailable)?.stop(&id).await })
    }

    fn reconnect(&self, id: &str) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        let id = id.to_owned();
        self.reply(async move {
            backend
                .tunnels()
                .ok_or_else(unavailable)?
                .reconnect(&id)
                .await
        })
    }

    fn start_auto_tunnels(&self) {
        if let Some(tunnels) = self.backend.tunnels() {
            tunnels.start_auto_tunnels();
        }
    }

    fn watch(&self, events: EventSender<TunnelEvent>) {
        let Some(tunnels) = self.backend.tunnels() else {
            return;
        };
        let mut receiver = tunnels.events();
        self.runtime.spawn(async move {
            loop {
                match receiver.recv().await {
                    Ok(event) => {
                        if !events.send(event) {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if !events.send(TunnelEvent::Updated) {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }
}
