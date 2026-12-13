//! Where the mapped keys live, as the UI sees it (`docs/11` M2-T13).
//!
//! The UI never waits on SQLite or the vault. Each call starts the work and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground.
//! Production uses [`BackendMappedKeysSource`]; tests use a fake that answers
//! at once. A secret command goes out as a [`Secret`] and comes back only
//! through [`MappedKeysSource::reveal`].

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, MappedKeyDraft};
use nsn_core::{BackendError, BackendIdentity, Capabilities, MappedKey, Secret};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The mapped-key operations the settings page, its dialog and the terminal
/// use.
pub trait MappedKeysSource {
    /// Every mapped key, in list order. Secret commands are not in them.
    fn list(&self) -> SourceReply<Vec<MappedKey>>;

    /// Create a mapped key (`id` is none) or replace the fields of one.
    fn save(&self, id: Option<&str>, draft: MappedKeyDraft) -> SourceReply<()>;

    /// Delete a mapped key.
    fn delete(&self, id: &str) -> SourceReply<()>;

    /// Whether Reveal… is offered: the backend's `CREDENTIAL_REVEAL`.
    fn can_reveal(&self) -> bool;

    /// A secret command in the clear, for the Reveal… dialog to show.
    fn reveal(&self, id: &str) -> SourceReply<Secret<String>>;
}

/// The mapped keys of one backend, run on the application runtime.
pub struct BackendMappedKeysSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendMappedKeysSource {
    /// The local backend's mapped keys, or `None` when `core` has no local
    /// backend or it keeps none. Mapped keys are hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.mapped_keys()?;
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
        service: "mapped keys".to_owned(),
    }
}

impl MappedKeysSource for BackendMappedKeysSource {
    fn list(&self) -> SourceReply<Vec<MappedKey>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            match backend.mapped_keys() {
                Some(keys) => keys.list().await,
                None => Ok(Vec::new()),
            }
        })
    }

    fn save(&self, id: Option<&str>, draft: MappedKeyDraft) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.map(str::to_owned));
        self.reply(async move {
            let keys = backend.mapped_keys().ok_or_else(unavailable)?;
            match id {
                None => keys.create(draft).await.map(|_| ()),
                Some(id) => {
                    if keys.update(&id, draft).await? {
                        Ok(())
                    } else {
                        Err(BackendError::NotFound {
                            resource: "the mapped key".to_owned(),
                        })
                    }
                }
            }
        })
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            let keys = backend.mapped_keys().ok_or_else(unavailable)?;
            keys.delete(&id).await.map(|_| ())
        })
    }

    fn can_reveal(&self) -> bool {
        self.backend
            .capabilities()
            .contains(Capabilities::CREDENTIAL_REVEAL)
    }

    fn reveal(&self, id: &str) -> SourceReply<Secret<String>> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            let keys = backend.mapped_keys().ok_or_else(unavailable)?;
            keys.reveal(&id).await
        })
    }
}
