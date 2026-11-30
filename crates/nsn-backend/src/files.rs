//! SFTP browser and streaming file-transfer service.

use std::path::PathBuf;

use async_trait::async_trait;
use nsn_core::{BackendError, ConnectError, ConnectTarget, FileEntry, SessionId};
use tokio::sync::{broadcast, oneshot};

use crate::{SessionCloseReason, SessionEvent};

/// Direction of an active file transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    /// Remote to local.
    Download,
    /// Local to remote.
    Upload,
}

/// Progress and closure notifications for one SFTP session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileEvent {
    /// Bytes streamed so far for one transfer.
    Progress {
        /// Transfer direction.
        direction: TransferDirection,
        /// Cumulative bytes transferred.
        bytes_transferred: u64,
    },
    /// The underlying device session closed.
    Closed(SessionCloseReason),
}

/// The live end of one SFTP browser, owned by its tab.
pub struct SftpHandle {
    /// Identifier of the device session that carries SFTP.
    pub id: SessionId,
    /// Transfer progress and connection closure events.
    pub events: broadcast::Receiver<FileEvent>,
    /// Host-key and authentication events needed while opening the device session.
    pub session_events: broadcast::Receiver<SessionEvent>,
    /// Resolves when the underlying connection and SFTP channel are ready or fail.
    pub completion: oneshot::Receiver<Result<(), ConnectError>>,
}

/// Remote filesystem operations required by the SFTP browser.
#[async_trait]
pub trait FileService: Send + Sync {
    /// Start opening SFTP and return the prompt-capable handle immediately.
    async fn open(&self, target: ConnectTarget) -> Result<SftpHandle, ConnectError>;

    /// List one remote directory.
    async fn list(&self, session: &SftpHandle, path: &str) -> Result<Vec<FileEntry>, BackendError>;

    /// Retrieve metadata for one remote path without following it as a directory listing.
    async fn stat(&self, session: &SftpHandle, path: &str) -> Result<FileEntry, BackendError>;

    /// Stream a remote file to a local path without buffering the whole file in memory.
    async fn download(
        &self,
        session: &SftpHandle,
        remote: &str,
        local: PathBuf,
    ) -> Result<(), BackendError>;

    /// Stream a local file to a remote path without a body-size limit.
    async fn upload(
        &self,
        session: &SftpHandle,
        local: PathBuf,
        remote: &str,
    ) -> Result<(), BackendError>;

    /// Create one remote directory.
    async fn create_dir(&self, session: &SftpHandle, path: &str) -> Result<(), BackendError>;

    /// Remove one remote file or empty directory.
    async fn remove(&self, session: &SftpHandle, path: &str) -> Result<(), BackendError>;

    /// Rename or move one remote path, using the server's atomic extension when available.
    async fn rename(&self, session: &SftpHandle, from: &str, to: &str) -> Result<(), BackendError>;

    /// Close the SFTP channel and release its device-session reference.
    async fn close(&self, session: SftpHandle) -> Result<(), BackendError>;
}
