//! Where hover enrichment comes from, as the UI sees it.
//!
//! A lookup starts on the application runtime and answers on a channel the
//! GPUI foreground reads, one answer per source as each finishes. Production
//! uses [`BackendEnrichmentSource`]; tests use a fake that answers at once or
//! when told to.

use std::sync::Arc;

use nsn_backend::{AppCore, Backend, EnrichRequest, SourceAnswer};
use nsn_core::BackendIdentity;
use tokio::runtime::Handle;
use tokio::sync::mpsc;

/// The enrichment operation the hover card uses.
pub trait EnrichmentSource {
    /// Ask every source of `request`. The answers arrive on the returned
    /// channel; it closes when every source has answered. Dropping the
    /// receiver abandons the lookup.
    fn lookup(&self, request: EnrichRequest) -> mpsc::UnboundedReceiver<SourceAnswer>;
}

/// The enrichment of one backend, run on the application runtime.
pub struct BackendEnrichmentSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendEnrichmentSource {
    /// The local backend's enrichment, or `None` when `core` has no local
    /// backend or it serves none. Hover enrichment is hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.enrichment()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }
}

impl EnrichmentSource for BackendEnrichmentSource {
    fn lookup(&self, request: EnrichRequest) -> mpsc::UnboundedReceiver<SourceAnswer> {
        let (answers, receiver) = mpsc::unbounded_channel();
        let backend = Arc::clone(&self.backend);
        self.runtime.spawn(async move {
            let Some(enrichment) = backend.enrichment() else {
                return;
            };
            let mut inner = enrichment.lookup(request).await;
            while let Some(answer) = inner.recv().await {
                // The card may have moved on; nobody is waiting then.
                if answers.send(answer).is_err() {
                    break;
                }
            }
        });
        receiver
    }
}
