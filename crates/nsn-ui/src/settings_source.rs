//! Where the application settings are read and written, as the UI sees it.
//!
//! The UI never waits on SQLite. Each call starts the work on the runtime and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground.
//! Production uses [`BackendSettingsSource`]; tests use a fake.

use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend};
use nsn_core::{BackendError, BackendIdentity, UserFacing};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, oneshot};

use crate::inbox::EventSender;
use crate::sessions_source::{SourceFailure, SourceReply};

/// The settings operations the application uses.
pub trait SettingsSource {
    /// Every setting whose key starts with `prefix`, as `(key, value)`.
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>>;

    /// Store `value` under `key`.
    fn set(&self, key: &str, value: &str) -> SourceReply<()>;

    /// Forget the stored values of `keys`, so each reads as its default.
    fn reset(&self, keys: Vec<String>) -> SourceReply<()>;

    /// Send the changed keys to `changes` after every write, by this
    /// application or by anything else that writes through the backend.
    fn watch(&self, changes: EventSender<Vec<String>>);
}

/// The settings of one backend, run on the application runtime.
pub struct BackendSettingsSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendSettingsSource {
    /// The local backend's settings, or `None` when `core` has no local backend
    /// or it keeps none. Every setting has its default then.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.settings()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static, F>(
        &self,
        work: impl FnOnce(Arc<dyn Backend>) -> F + Send + 'static,
    ) -> SourceReply<T>
    where
        F: Future<Output = Result<T, BackendError>> + Send,
    {
        let backend = Arc::clone(&self.backend);
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work(backend).await.map_err(|error| failure(&error));
            let _ = reply.send(outcome);
        });
        receiver
    }
}

fn failure(error: &impl UserFacing) -> SourceFailure {
    SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
}

fn unsupported() -> BackendError {
    BackendError::Unavailable {
        service: "Settings".to_owned(),
    }
}

impl SettingsSource for BackendSettingsSource {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        let prefix = prefix.to_owned();
        self.reply(move |backend| async move {
            match backend.settings() {
                Some(settings) => settings.with_prefix(&prefix).await,
                None => Ok(Vec::new()),
            }
        })
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        let (key, value) = (key.to_owned(), value.to_owned());
        self.reply(move |backend| async move {
            match backend.settings() {
                Some(settings) => settings.set(&key, &value).await,
                None => Err(unsupported()),
            }
        })
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.reply(move |backend| async move {
            match backend.settings() {
                Some(settings) => settings.reset(&keys).await,
                None => Err(unsupported()),
            }
        })
    }

    fn watch(&self, changes: EventSender<Vec<String>>) {
        let Some(settings) = self.backend.settings() else {
            return;
        };
        let mut events = settings.changes();
        self.runtime.spawn(async move {
            loop {
                let keys = match events.recv().await {
                    Ok(event) => event.keys,
                    // Some changes were missed: everything may have changed.
                    Err(broadcast::error::RecvError::Lagged(_)) => Vec::new(),
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                if !changes.send(keys) {
                    return;
                }
            }
        });
    }
}
