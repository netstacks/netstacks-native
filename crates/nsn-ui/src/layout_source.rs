//! Where the window layout of the last run is kept, as the UI sees it.
//!
//! The UI never waits on SQLite. Each call starts the work on the runtime and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground.
//! Production uses [`BackendLayoutSource`]; tests use a fake that keeps the
//! text in memory.

use std::sync::Arc;

use nsn_backend::{AppCore, Backend};
use nsn_core::{BackendIdentity, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The layout operations the application uses.
pub trait LayoutSource {
    /// The stored definition, or `None` when none was saved.
    fn load(&self) -> SourceReply<Option<String>>;

    /// Replace the stored definition.
    fn save(&self, definition: String) -> SourceReply<()>;
}

/// The layout store of one backend, run on the application runtime.
pub struct BackendLayoutSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendLayoutSource {
    /// The local backend's layout store, or `None` when `core` has no local
    /// backend or it keeps none. Nothing is saved or restored then.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.layouts()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }
}

fn failure(error: &impl UserFacing) -> SourceFailure {
    SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
}

impl LayoutSource for BackendLayoutSource {
    fn load(&self) -> SourceReply<Option<String>> {
        let backend = Arc::clone(&self.backend);
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = match backend.layouts() {
                Some(layouts) => layouts.load().await.map_err(|error| failure(&error)),
                None => Ok(None),
            };
            let _ = reply.send(outcome);
        });
        receiver
    }

    fn save(&self, definition: String) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = match backend.layouts() {
                Some(layouts) => layouts
                    .save(definition)
                    .await
                    .map_err(|error| failure(&error)),
                None => Ok(()),
            };
            // Quitting may not wait for the answer.
            let _ = reply.send(outcome);
        });
        receiver
    }
}
