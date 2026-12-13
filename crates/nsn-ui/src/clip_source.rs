//! Where the clipboard history lives, as the UI sees it.
//!
//! The UI never waits on the history. Each call starts the work and returns a
//! [`ClipReply`] that the caller awaits on the GPUI foreground, so SQLite and the
//! scrubber run on the runtime's pool (`docs/01` §5). Production uses
//! [`BackendClipSource`]; tests use a fake that answers at once.

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, ClipCopy, ClipEntry};
use nsn_core::{BackendError, BackendIdentity, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

/// A pending answer. The error is text the popover can show.
pub type ClipReply<T> = oneshot::Receiver<Result<T, String>>;

/// The history operations the shell and the popover use.
pub trait ClipSource {
    /// Store a copy. Nobody waits for it: a history that cannot save a clip
    /// must not get in the way of copying.
    fn record(&self, copy: ClipCopy);

    /// Every entry, pinned first, then newest first.
    fn list(&self) -> ClipReply<Vec<ClipEntry>>;

    /// Pin or unpin an entry.
    fn set_pinned(&self, id: &str, pinned: bool) -> ClipReply<()>;

    /// Delete an entry.
    fn delete(&self, id: &str) -> ClipReply<()>;

    /// Delete every unpinned entry; the reply carries how many went.
    fn clear_unpinned(&self) -> ClipReply<usize>;
}

/// The history of one backend, run on the application runtime.
pub struct BackendClipSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendClipSource {
    /// The local backend's history, or `None` when `core` has no local backend
    /// or it keeps no history. The history's feature is hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.clips()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    /// Run `work` on the runtime and send its outcome to the returned reply.
    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> ClipReply<T> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work.await.map_err(|error| describe(&error));
            // The popover may have closed; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }

    fn backend(&self) -> Arc<dyn Backend> {
        Arc::clone(&self.backend)
    }
}

fn describe(error: &impl UserFacing) -> String {
    format!("{}: {}", error.title(), error.detail())
}

impl ClipSource for BackendClipSource {
    fn record(&self, copy: ClipCopy) {
        let backend = self.backend();
        drop(self.reply(async move {
            match backend.clips() {
                Some(clips) => clips.record(copy).await.map(|_| ()),
                None => Ok(()),
            }
        }));
    }

    fn list(&self) -> ClipReply<Vec<ClipEntry>> {
        let backend = self.backend();
        self.reply(async move {
            match backend.clips() {
                Some(clips) => clips.list().await,
                None => Ok(Vec::new()),
            }
        })
    }

    fn set_pinned(&self, id: &str, pinned: bool) -> ClipReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move {
            match backend.clips() {
                Some(clips) => clips.set_pinned(&id, pinned).await.map(|_| ()),
                None => Ok(()),
            }
        })
    }

    fn delete(&self, id: &str) -> ClipReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move {
            match backend.clips() {
                Some(clips) => clips.delete(&id).await.map(|_| ()),
                None => Ok(()),
            }
        })
    }

    fn clear_unpinned(&self) -> ClipReply<usize> {
        let backend = self.backend();
        self.reply(async move {
            match backend.clips() {
                Some(clips) => clips.clear_unpinned().await,
                None => Ok(0),
            }
        })
    }
}
