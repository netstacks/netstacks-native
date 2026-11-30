//! Where the snippets live, as the UI sees it.
//!
//! The UI never waits on SQLite. Each call starts the work and returns a
//! [`SourceReply`] that the caller awaits on the GPUI foreground. Production
//! uses [`BackendSnippetsSource`]; tests use a fake that answers at once.

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, Snippet, SnippetDraft};
use nsn_core::{BackendError, BackendIdentity, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The snippet operations the popover and its dialogs use.
pub trait SnippetsSource {
    /// Every snippet, by name.
    fn list(&self) -> SourceReply<Vec<Snippet>>;

    /// Create a snippet (`id` is none) or replace the fields of one.
    fn save(&self, id: Option<&str>, draft: SnippetDraft) -> SourceReply<()>;

    /// Delete a snippet.
    fn delete(&self, id: &str) -> SourceReply<()>;
}

/// The snippets of one backend, run on the application runtime.
pub struct BackendSnippetsSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendSnippetsSource {
    /// The local backend's snippets, or `None` when `core` has no local backend
    /// or it keeps none. The snippets feature is hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.snippets()?;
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
            let outcome = work.await.map_err(|error| failure(&error));
            // The popover or dialog may have closed; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }
}

fn failure(error: &impl UserFacing) -> SourceFailure {
    SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
}

impl SnippetsSource for BackendSnippetsSource {
    fn list(&self) -> SourceReply<Vec<Snippet>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            match backend.snippets() {
                Some(snippets) => snippets.list().await,
                None => Ok(Vec::new()),
            }
        })
    }

    fn save(&self, id: Option<&str>, draft: SnippetDraft) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.map(str::to_owned));
        self.reply(async move {
            let Some(snippets) = backend.snippets() else {
                return Ok(());
            };
            match id {
                None => snippets.create(draft).await.map(|_| ()),
                Some(id) => {
                    if snippets.update(&id, draft).await? {
                        Ok(())
                    } else {
                        Err(BackendError::NotFound {
                            resource: "the snippet".to_owned(),
                        })
                    }
                }
            }
        })
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            match backend.snippets() {
                Some(snippets) => snippets.delete(&id).await.map(|_| ()),
                None => Ok(()),
            }
        })
    }
}
