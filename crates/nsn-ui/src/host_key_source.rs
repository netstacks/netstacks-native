//! Where the trusted host keys live, as the popover sees them.
//!
//! The UI never waits on SQLite. Each call starts the work on the runtime and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground.
//! Production uses [`BackendHostKeySource`]; tests use a fake that answers at
//! once.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nsn_backend::{AppCore, Backend};
use nsn_core::{BackendError, BackendIdentity, Capabilities, HostKeyEndpoint, HostKeyRecord};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// What importing a `known_hosts` file did (`docs/11` M2-T16).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownHostsOutcome {
    /// Keys newly trusted, with source `imported`.
    pub added: usize,
    /// Keys that were already trusted.
    pub already_trusted: usize,
    /// Lines with a hashed host, which cannot be used.
    pub hashed: usize,
    /// Everything else that was left out, one line each.
    pub warnings: Vec<String>,
}

/// The trusted-key operations the Host key popover and Settings use.
pub trait HostKeySource {
    /// The keys trusted for `endpoint`, in the order the store lists them.
    fn trusted(&self, endpoint: &HostKeyEndpoint) -> SourceReply<Vec<HostKeyRecord>>;

    /// Stop trusting `key`. A later connection asks about its key again.
    fn unpin(&self, key: &HostKeyRecord) -> SourceReply<()>;

    /// Every trusted key, in the order the store lists them.
    fn all(&self) -> SourceReply<Vec<HostKeyRecord>>;

    /// Stop trusting every key. Every later connection asks again.
    fn clear(&self) -> SourceReply<()>;

    /// Trust the keys of the OpenSSH `known_hosts` file at `path`, one way:
    /// the file is only read.
    fn import_known_hosts(&self, _path: &Path) -> SourceReply<KnownHostsOutcome> {
        let (reply, receiver) = oneshot::channel();
        let _ = reply.send(Err(SourceFailure::other(
            "Importing a known_hosts file is not available on this backend.",
        )));
        receiver
    }
}

/// The trust store of one backend, run on the application runtime.
pub struct BackendHostKeySource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendHostKeySource {
    /// The local backend's trust store, or `None` when `core` has no local
    /// backend or it does not serve pinning. The popover is hidden then.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend
            .capabilities()
            .contains(Capabilities::HOST_KEY_PIN)
            .then(|| Self {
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
            // The popover may have closed; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }
}

fn failure(error: &BackendError) -> SourceFailure {
    use nsn_core::UserFacing;

    SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
}

impl HostKeySource for BackendHostKeySource {
    fn trusted(&self, endpoint: &HostKeyEndpoint) -> SourceReply<Vec<HostKeyRecord>> {
        let (backend, endpoint) = (Arc::clone(&self.backend), endpoint.clone());
        self.reply(async move {
            let mut keys = backend.host_keys().list().await?;
            keys.retain(|key| {
                key.endpoint_host == endpoint.host()
                    && key.endpoint_port == i64::from(endpoint.port())
            });
            Ok(keys)
        })
    }

    fn unpin(&self, key: &HostKeyRecord) -> SourceReply<()> {
        let (backend, key) = (Arc::clone(&self.backend), key.clone());
        self.reply(async move { backend.host_keys().unpin(&key).await.map(|_| ()) })
    }

    fn all(&self) -> SourceReply<Vec<HostKeyRecord>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move { backend.host_keys().list().await })
    }

    fn clear(&self) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move { backend.host_keys().clear().await })
    }

    fn import_known_hosts(&self, path: &Path) -> SourceReply<KnownHostsOutcome> {
        let (backend, path): (_, PathBuf) = (Arc::clone(&self.backend), path.to_owned());
        let runtime = self.runtime.clone();
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let read = runtime
                .spawn_blocking(move || nsn_import::read_known_hosts(&path))
                .await;
            let outcome = match read {
                Ok(Ok(parsed)) => backend
                    .host_keys()
                    .import_known_hosts(parsed.keys)
                    .await
                    .map(|done| {
                        let mut warnings = parsed.warnings;
                        warnings.extend(done.conflicts);
                        KnownHostsOutcome {
                            added: done.added,
                            already_trusted: done.already_trusted,
                            hashed: parsed.hashed,
                            warnings,
                        }
                    })
                    .map_err(|error| failure(&error)),
                Ok(Err(error)) => Err(SourceFailure::other(error.to_string())),
                Err(_) => Err(SourceFailure::other("The file could not be read")),
            };
            let _ = reply.send(outcome);
        });
        receiver
    }
}
