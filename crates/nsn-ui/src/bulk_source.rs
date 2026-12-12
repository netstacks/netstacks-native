//! Broadcast Command as the UI sees it (`docs/11` M2-T12).
//!
//! The UI never waits on a connection. [`BulkSource::run`] starts the targets
//! on the runtime and returns the stream of what happens to them, which the
//! caller reads on the GPUI foreground; the results file is written on the
//! runtime too. Production uses [`BackendBulkSource`]; tests use a fake that
//! answers at once.

use std::path::Path;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend};
use nsn_core::{BackendError, BackendIdentity, BulkEvent, BulkRequest, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

use crate::sessions_source::{SourceFailure, SourceReply};

/// Runs a command on many saved sessions and keeps its results file.
pub trait BulkSource {
    /// Start `request`. The events arrive as targets are left out, held or
    /// finish; the stream ends when every target has, and dropping it stops
    /// the targets still running.
    fn run(&self, request: BulkRequest) -> SourceReply<mpsc::Receiver<BulkEvent>>;

    /// Write `text` to `path`, replacing what is there.
    fn export(&self, path: &Path, text: String) -> SourceReply<()>;
}

/// The local backend's Broadcast Command, run on the application runtime.
pub struct BackendBulkSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendBulkSource {
    /// The local backend's Broadcast Command, or `None` when `core` has no
    /// local backend or it serves none. The action is hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.bulk_exec()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }
}

fn failure(error: &BackendError) -> SourceFailure {
    SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
}

impl BulkSource for BackendBulkSource {
    fn run(&self, request: BulkRequest) -> SourceReply<mpsc::Receiver<BulkEvent>> {
        let backend = Arc::clone(&self.backend);
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = match backend.bulk_exec() {
                Some(bulk) => bulk.run(request).await.map_err(|error| failure(&error)),
                None => Err(SourceFailure::other("Broadcast Command is not available.")),
            };
            // The caller may have gone; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }

    fn export(&self, path: &Path, text: String) -> SourceReply<()> {
        let path = path.to_path_buf();
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let writing = {
                let path = path.clone();
                tokio::task::spawn_blocking(move || std::fs::write(&path, text)).await
            };
            let written = match writing {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => Err(SourceFailure::other(format!(
                    "Could not write {}: {error}",
                    path.display()
                ))),
                Err(_) => Err(SourceFailure::other("The results file was not written.")),
            };
            let _ = reply.send(written);
        });
        receiver
    }
}
