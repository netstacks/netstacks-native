//! Where the application settings are read from, as the UI sees it.
//!
//! The UI never waits on SQLite. The call starts the work on the runtime and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground.
//! Production uses [`BackendSettingsSource`]; tests use a fake.

use std::sync::Arc;

use nsn_backend::{AppCore, Backend};
use nsn_core::{BackendIdentity, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The settings operations the shell uses.
pub trait SettingsSource {
    /// Every setting whose key starts with `prefix`, as `(key, value)`.
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>>;
}

/// The settings of one backend, run on the application runtime.
pub struct BackendSettingsSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendSettingsSource {
    /// The local backend's settings, or `None` when `core` has no local backend
    /// or it keeps none. Every setting has its default then.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.settings()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }
}

fn failure(error: &impl UserFacing) -> SourceFailure {
    SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
}

impl SettingsSource for BackendSettingsSource {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        let backend = Arc::clone(&self.backend);
        let prefix = prefix.to_owned();
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = match backend.settings() {
                Some(settings) => settings
                    .with_prefix(&prefix)
                    .await
                    .map_err(|error| failure(&error)),
                None => Ok(Vec::new()),
            };
            let _ = reply.send(outcome);
        });
        receiver
    }
}
