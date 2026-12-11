//! SFTP browser and streaming file-transfer service (`docs/11` M2-T10).
//!
//! A handle is opened per Files tab. Operations name it by its
//! [`SessionId`]; transfers are queued (one runs at a time per handle) and
//! report through the handle's own event channel, so the browser shows the
//! backend's progress rather than guessing it.

use std::fmt;
use std::path::PathBuf;

use async_trait::async_trait;
use nsn_core::{BackendError, ConnectError, ConnectTarget, FileEntry, SessionId, TreeCount};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::{SessionCloseReason, SessionEvent};

/// Direction of a file transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    /// Remote to local.
    Download,
    /// Local to remote.
    Upload,
}

/// Identifies one queued transfer within its SFTP handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TransferId(pub u64);

/// What a transfer does when its destination already exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    /// Ask through a [`FileEvent::Conflict`] and wait for the answer.
    Ask,
    /// Overwrite the existing file (a folder upload merges into the folder).
    Replace,
    /// Leave the existing destination alone and finish as skipped.
    Skip,
}

/// The user's answer to a [`ConflictPrompt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictAnswer {
    /// Overwrite (merge, for a folder).
    Replace,
    /// Leave the destination alone.
    Skip,
}

/// One transfer to queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferRequest {
    /// Download or upload.
    pub direction: TransferDirection,
    /// The local file: where a download is written, or what an upload reads.
    /// An upload may name a folder, which is copied with its contents.
    pub local: PathBuf,
    /// The remote path: what a download reads, or the full destination path
    /// (folder plus name) of an upload.
    pub remote: String,
    /// What to do when the destination exists.
    pub conflict: ConflictPolicy,
}

/// A transfer whose destination exists, waiting for Replace or Skip.
#[derive(Clone)]
pub struct ConflictPrompt {
    /// The waiting transfer.
    pub transfer: TransferId,
    /// Its direction.
    pub direction: TransferDirection,
    /// The existing destination as a person reads it: a remote path for an
    /// upload, a local path for a download.
    pub destination: String,
    /// Where the one answer goes. Dropping it unanswered skips the transfer.
    pub answer: mpsc::Sender<ConflictAnswer>,
}

impl fmt::Debug for ConflictPrompt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConflictPrompt")
            .field("transfer", &self.transfer)
            .field("direction", &self.direction)
            .field("destination", &self.destination)
            .finish_non_exhaustive()
    }
}

/// How a transfer ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferOutcome {
    /// Every byte arrived.
    Completed,
    /// The destination existed and the answer was Skip.
    Skipped,
    /// Cancelled; the partial destination file was removed.
    Cancelled,
    /// It failed; the partial destination file was removed.
    Failed {
        /// Short heading.
        title: String,
        /// What happened, without secrets or file contents.
        detail: String,
    },
}

/// Transfer progress and closure notifications for one SFTP handle.
#[derive(Clone, Debug)]
pub enum FileEvent {
    /// A transfer joined the queue. Always the first event of a transfer.
    Queued {
        /// The transfer.
        transfer: TransferId,
        /// Its direction.
        direction: TransferDirection,
        /// The file or folder name shown in the transfers list.
        name: String,
        /// The local side of the transfer.
        local: PathBuf,
        /// The remote side of the transfer.
        remote: String,
    },
    /// The transfer left the queue and started; `total_bytes` is known now
    /// when the source has a size (a folder's is the sum of its files).
    Started {
        /// The transfer.
        transfer: TransferId,
        /// Bytes to move, when known.
        total_bytes: Option<u64>,
    },
    /// Bytes moved so far. Sent at most every 64 KiB or 100 ms, and once at the end.
    Progress {
        /// The transfer.
        transfer: TransferId,
        /// Cumulative bytes moved.
        bytes_transferred: u64,
    },
    /// The destination exists and the request said [`ConflictPolicy::Ask`].
    Conflict(ConflictPrompt),
    /// The transfer ended. Always the last event of a transfer.
    Finished {
        /// The transfer.
        transfer: TransferId,
        /// How it ended.
        outcome: TransferOutcome,
    },
    /// The connection carrying SFTP closed; queued transfers finish as failed first.
    Closed(SessionCloseReason),
}

/// The live end of one SFTP browser, owned by its tab.
pub struct SftpHandle {
    /// Names this handle in every [`FileService`] call.
    pub id: SessionId,
    /// Transfer progress and connection closure, in order, for the one owner.
    pub events: mpsc::UnboundedReceiver<FileEvent>,
    /// Host-key and authentication prompts while the backend opens a
    /// connection of its own (none when SFTP rides on a connected tab's).
    pub session_events: broadcast::Receiver<SessionEvent>,
    /// Resolves when the SFTP channel is ready, or with why it is not.
    pub completion: oneshot::Receiver<Result<(), ConnectError>>,
}

/// Remote filesystem operations required by the SFTP browser.
///
/// Served by the Local backend for SSH targets (`docs/01` §3, M2-T10
/// decisions); controller SFTP is M6.
#[async_trait]
pub trait FileService: Send + Sync {
    /// Start opening SFTP for `target` and return the prompt-capable handle
    /// immediately. A saved session with a connected terminal tab shares that
    /// tab's SSH connection; otherwise the backend logs in through the same
    /// jump chain and prompts as a terminal would.
    async fn open(&self, target: ConnectTarget) -> Result<SftpHandle, ConnectError>;

    /// The folder the browser opens in: the session's SFTP Starting Directory,
    /// else its CLI flavour's default, else the login's home (`realpath .`),
    /// else `/`.
    async fn start_directory(&self, session: &SessionId) -> Result<String, BackendError>;

    /// List one remote directory (without `.` and `..`).
    async fn list(&self, session: &SessionId, path: &str) -> Result<Vec<FileEntry>, BackendError>;

    /// Metadata for one remote path, following a final symbolic link.
    async fn stat(&self, session: &SessionId, path: &str) -> Result<FileEntry, BackendError>;

    /// Create one remote directory.
    async fn create_dir(&self, session: &SessionId, path: &str) -> Result<(), BackendError>;

    /// Count what removing `paths` would remove, descending into folders
    /// (never through symbolic links).
    async fn measure(
        &self,
        session: &SessionId,
        paths: Vec<String>,
    ) -> Result<TreeCount, BackendError>;

    /// Remove one remote file, or a folder with everything inside it. A
    /// symbolic link is removed, not followed.
    async fn remove(&self, session: &SessionId, path: &str) -> Result<(), BackendError>;

    /// Rename or move one remote path, with `posix-rename@openssh.com` when the
    /// server offers it.
    async fn rename(&self, session: &SessionId, from: &str, to: &str) -> Result<(), BackendError>;

    /// Queue a streamed transfer. Its events follow on the handle's channel.
    async fn transfer(
        &self,
        session: &SessionId,
        request: TransferRequest,
    ) -> Result<TransferId, BackendError>;

    /// Cancel a queued or running transfer. It finishes as
    /// [`TransferOutcome::Cancelled`] once its partial destination is removed;
    /// cancelling a finished transfer does nothing.
    async fn cancel(&self, session: &SessionId, transfer: TransferId) -> Result<(), BackendError>;

    /// Where the local copy of `remote` is kept while it is edited with the
    /// system's app: `<data dir>/sftp-edit/<session>/<remote path>`. The
    /// folders are created; the file is fetched with an ordinary download.
    async fn edit_path(&self, session: &SessionId, remote: &str) -> Result<PathBuf, BackendError>;

    /// Close the SFTP channel, cancel its transfers and remove its edit copies.
    /// A connection shared with a terminal tab stays open.
    async fn close(&self, session: &SessionId) -> Result<(), BackendError>;
}
