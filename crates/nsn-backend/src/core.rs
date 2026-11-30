//! The application core: the backends and the runtime that serves them.

use std::sync::Arc;

use nsn_core::BackendIdentity;
use tokio::runtime::Handle;

use crate::{Backend, WakeHub};

/// What the UI is handed at start-up: every backend, the runtime handle used to
/// run their futures, and the hub through which sessions wake the UI.
///
/// The UI never blocks on a backend call. It spawns the call on [`AppCore::runtime`]
/// and receives the result through a channel, so no I/O, crypto or SQLite
/// work happens on the toolkit's main thread.
#[derive(Clone)]
pub struct AppCore {
    backends: Vec<Arc<dyn Backend>>,
    runtime: Handle,
    wake: Arc<WakeHub>,
}

impl AppCore {
    /// A core over `backends`, whose sessions wake the UI through `wake`.
    #[must_use]
    pub fn new(backends: Vec<Arc<dyn Backend>>, runtime: Handle, wake: Arc<WakeHub>) -> Self {
        Self {
            backends,
            runtime,
            wake,
        }
    }

    /// Every backend, the local one first.
    #[must_use]
    pub fn backends(&self) -> &[Arc<dyn Backend>] {
        &self.backends
    }

    /// The backend that owns `identity`.
    #[must_use]
    pub fn backend(&self, identity: &BackendIdentity) -> Option<Arc<dyn Backend>> {
        self.backends
            .iter()
            .find(|backend| &backend.identity() == identity)
            .cloned()
    }

    /// Handle to the multi-thread runtime that runs backend work.
    #[must_use]
    pub fn runtime(&self) -> &Handle {
        &self.runtime
    }

    /// The hub that session tasks use to wake the UI.
    #[must_use]
    pub fn wake(&self) -> &Arc<WakeHub> {
        &self.wake
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::FakeBackend;

    #[tokio::test]
    async fn backends_are_found_by_identity() {
        let backend: Arc<dyn Backend> = Arc::new(FakeBackend::new());
        let core = AppCore::new(vec![backend], Handle::current(), Arc::new(WakeHub::new()));
        assert!(core.backend(&BackendIdentity::Local).is_some());
        assert!(
            core.backend(&BackendIdentity::Controller {
                profile_id: "p".into(),
                org: "o".into(),
                url: "https://c".into(),
            })
            .is_none()
        );
        assert_eq!(core.backends().len(), 1);
    }
}
