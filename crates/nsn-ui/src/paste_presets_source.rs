//! Where the paste presets live, as the UI sees it (`docs/11` M2-T13).
//!
//! The UI never waits on SQLite. Each call starts the work and returns a
//! [`SourceReply`] that the caller awaits on the GPUI foreground. Production
//! uses [`BackendPastePresetsSource`]; tests use a fake that answers at once.

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, PastePresetDraft};
use nsn_core::{BackendError, BackendIdentity, PastePreset};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The preset operations the paste review and Settings > Clipboard use.
pub trait PastePresetsSource {
    /// Every preset, in list order.
    fn list(&self) -> SourceReply<Vec<PastePreset>>;

    /// Create a preset (`id` is none) or replace the fields of one.
    fn save(&self, id: Option<&str>, draft: PastePresetDraft) -> SourceReply<()>;

    /// Delete a preset that is not built in.
    fn delete(&self, id: &str) -> SourceReply<()>;

    /// Put the built-in presets back as shipped.
    fn restore_built_ins(&self) -> SourceReply<()>;
}

/// The presets of one backend, run on the application runtime.
pub struct BackendPastePresetsSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendPastePresetsSource {
    /// The local backend's presets, or `None` when `core` has no local backend
    /// or it keeps none. The picker and the settings list are hidden then.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.paste_presets()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> SourceReply<T> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work
                .await
                .map_err(|error| SourceFailure::from_backend(&error));
            // The page or dialog may have closed; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }
}

fn unavailable() -> BackendError {
    BackendError::Unavailable {
        service: "paste presets".to_owned(),
    }
}

impl PastePresetsSource for BackendPastePresetsSource {
    fn list(&self) -> SourceReply<Vec<PastePreset>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let presets = backend.paste_presets().ok_or_else(unavailable)?;
            presets.list().await
        })
    }

    fn save(&self, id: Option<&str>, draft: PastePresetDraft) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.map(str::to_owned));
        self.reply(async move {
            let presets = backend.paste_presets().ok_or_else(unavailable)?;
            presets.save(id.as_deref(), draft).await.map(|_| ())
        })
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            let presets = backend.paste_presets().ok_or_else(unavailable)?;
            presets.delete(&id).await.map(|_| ())
        })
    }

    fn restore_built_ins(&self) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let presets = backend.paste_presets().ok_or_else(unavailable)?;
            presets.restore_built_ins().await
        })
    }
}
