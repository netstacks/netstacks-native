//! The session log store a backend may serve (`docs/11` M2-T11).

use std::path::Path;

use async_trait::async_trait;

use nsn_core::{BackendError, LogFile, LogRequest, SessionId, SessionLog};

/// Session logs: text files a session writes as it runs, in the logs
/// directory. There is no catalogue; the folder is the list, so every method
/// works on file names.
#[async_trait]
pub trait SessionLogStore: Send + Sync {
    /// Every log file in `directory`, newest first; `None` lists the
    /// backend's default directory.
    async fn files(&self, directory: Option<&str>) -> Result<Vec<LogFile>, BackendError>;

    /// Start logging the open session `session` to a new file under
    /// `request`.
    async fn start(
        &self,
        session: &SessionId,
        request: LogRequest,
    ) -> Result<SessionLog, BackendError>;

    /// Stop logging the open session `session` and return its finished file.
    async fn stop(&self, session: &SessionId) -> Result<Option<SessionLog>, BackendError>;

    /// Delete a log file from `directory` (the default when `None`) and
    /// refuse while a session is still writing it.
    async fn delete(&self, directory: Option<&str>, name: &str) -> Result<(), BackendError>;

    /// Copy a log file from `directory` (the default when `None`) to
    /// `destination`.
    async fn export(
        &self,
        directory: Option<&str>,
        name: &str,
        destination: &Path,
    ) -> Result<(), BackendError>;
}
