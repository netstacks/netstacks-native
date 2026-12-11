//! Where the session logs live, as the UI sees it (`docs/11` M2-T11).
//!
//! The UI never waits on the logs directory. Each call starts the work and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground, so
//! the file reads and writes stay on the runtime's pool (`docs/01` §5).
//! Production uses [`BackendSessionLogSource`]; tests use a fake that answers
//! at once.

use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend};
use nsn_core::{
    BackendError, BackendIdentity, LogFile, LogRequest, SessionId, SessionLog, UserFacing,
};
use tokio::runtime::Handle;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The session logs a backend keeps, as the shell and the settings page use
/// them.
pub trait SessionLogSource {
    /// Every log file in `directory` (the backend's default when `None`),
    /// newest first.
    fn files(&self, directory: Option<&str>) -> SourceReply<Vec<LogFile>>;

    /// Start logging the open session `session` to a new file under
    /// `request`.
    fn start(&self, session: &SessionId, request: LogRequest) -> SourceReply<SessionLog>;

    /// Stop logging the open session `session`, returning its finished file.
    fn stop(&self, session: &SessionId) -> SourceReply<Option<SessionLog>>;

    /// Delete a log file and refuse while a session is still writing it.
    fn delete(&self, directory: Option<&str>, name: &str) -> SourceReply<()>;

    /// Copy a log file to `destination`.
    fn export(&self, directory: Option<&str>, name: &str, destination: &Path) -> SourceReply<()>;
}

/// The session logs of one backend, run on the application runtime.
pub struct BackendSessionLogSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendSessionLogSource {
    /// The local backend's session logs, or `None` when `core` has no local
    /// backend or it keeps none. The logging features are hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.session_logs()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    /// Run `work` on the runtime and send its outcome to the returned reply.
    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> SourceReply<T> {
        let (reply, receiver) = oneshot();
        self.runtime.spawn(async move {
            let outcome = work.await.map_err(|error| {
                SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
            });
            // The caller may have gone; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }

    fn backend(&self) -> Arc<dyn Backend> {
        Arc::clone(&self.backend)
    }
}

fn oneshot<T>() -> (
    tokio::sync::oneshot::Sender<Result<T, SourceFailure>>,
    SourceReply<T>,
) {
    tokio::sync::oneshot::channel()
}

impl SessionLogSource for BackendSessionLogSource {
    fn files(&self, directory: Option<&str>) -> SourceReply<Vec<LogFile>> {
        let (backend, directory) = (self.backend(), directory.map(str::to_owned));
        self.reply(async move {
            match backend.session_logs() {
                Some(logs) => logs.files(directory.as_deref()).await,
                None => Ok(Vec::new()),
            }
        })
    }

    fn start(&self, session: &SessionId, request: LogRequest) -> SourceReply<SessionLog> {
        let (backend, session) = (self.backend(), session.clone());
        self.reply(async move {
            match backend.session_logs() {
                Some(logs) => logs.start(&session, request).await,
                None => Err(BackendError::Unavailable {
                    service: "session logs".to_owned(),
                }),
            }
        })
    }

    fn stop(&self, session: &SessionId) -> SourceReply<Option<SessionLog>> {
        let (backend, session) = (self.backend(), session.clone());
        self.reply(async move {
            match backend.session_logs() {
                Some(logs) => logs.stop(&session).await,
                None => Ok(None),
            }
        })
    }

    fn delete(&self, directory: Option<&str>, name: &str) -> SourceReply<()> {
        let (backend, directory, name) = (
            self.backend(),
            directory.map(str::to_owned),
            name.to_owned(),
        );
        self.reply(async move {
            match backend.session_logs() {
                Some(logs) => logs.delete(directory.as_deref(), &name).await,
                None => Ok(()),
            }
        })
    }

    fn export(&self, directory: Option<&str>, name: &str, destination: &Path) -> SourceReply<()> {
        let (backend, directory, name) = (
            self.backend(),
            directory.map(str::to_owned),
            name.to_owned(),
        );
        let destination = destination.to_path_buf();
        self.reply(async move {
            match backend.session_logs() {
                Some(logs) => logs.export(directory.as_deref(), &name, &destination).await,
                None => Ok(()),
            }
        })
    }
}
