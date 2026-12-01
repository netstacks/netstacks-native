//! Where the highlight rules live, as the UI sees it.
//!
//! The UI never waits on SQLite. Each call starts the work and returns a
//! [`SourceReply`] that the caller awaits on the GPUI foreground. Production
//! uses [`BackendHighlightsSource`]; tests use a fake that answers at once.

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, HighlightRule, HighlightRuleDraft};
use nsn_core::{BackendError, BackendIdentity, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The highlight-rule operations the settings page and its dialogs use.
pub trait HighlightsSource {
    /// Every rule, in the order they were made.
    fn list(&self) -> SourceReply<Vec<HighlightRule>>;

    /// Create a rule (`id` is none) or replace the fields of one.
    fn save(&self, id: Option<&str>, draft: HighlightRuleDraft) -> SourceReply<()>;

    /// Create several rules, all or none, and report how many.
    fn import(&self, drafts: Vec<HighlightRuleDraft>) -> SourceReply<usize>;

    /// Delete a rule.
    fn delete(&self, id: &str) -> SourceReply<()>;
}

/// The highlight rules of one backend, run on the application runtime.
pub struct BackendHighlightsSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendHighlightsSource {
    /// The local backend's rules, or `None` when `core` has no local backend or
    /// it keeps none. Highlighting is hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.highlights()?;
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
            // The page or dialog may have closed; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }
}

fn failure(error: &impl UserFacing) -> SourceFailure {
    SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
}

impl HighlightsSource for BackendHighlightsSource {
    fn list(&self) -> SourceReply<Vec<HighlightRule>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            match backend.highlights() {
                Some(rules) => rules.list().await,
                None => Ok(Vec::new()),
            }
        })
    }

    fn save(&self, id: Option<&str>, draft: HighlightRuleDraft) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.map(str::to_owned));
        self.reply(async move {
            let Some(rules) = backend.highlights() else {
                return Ok(());
            };
            match id {
                None => rules.create(draft).await.map(|_| ()),
                Some(id) => {
                    if rules.update(&id, draft).await? {
                        Ok(())
                    } else {
                        Err(BackendError::NotFound {
                            resource: "the highlight rule".to_owned(),
                        })
                    }
                }
            }
        })
    }

    fn import(&self, drafts: Vec<HighlightRuleDraft>) -> SourceReply<usize> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            match backend.highlights() {
                Some(rules) => rules.create_many(drafts).await,
                None => Ok(0),
            }
        })
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            match backend.highlights() {
                Some(rules) => rules.delete(&id).await.map(|_| ()),
                None => Ok(()),
            }
        })
    }
}
