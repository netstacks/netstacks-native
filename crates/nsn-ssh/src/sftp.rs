//! SFTP over an SSH session channel (`docs/11` M2-T10).
//!
//! An [`SftpOpener`] is taken from a connection before its shell consumes it, so
//! a file browser can ride on a terminal tab's login. [`SshConnection::open_sftp`]
//! instead hands the whole connection to the client, for a browser that logged
//! in on its own. Transfers stream in bounded chunks with a progress callback
//! and a cancellation signal, and remove what they wrote when they do not finish.
//!
//! [`SshConnection::open_sftp`]: crate::SshConnection::open_sftp

use std::path::Path;
use std::sync::Arc;

use nsn_core::{FileEntry, FileKind, join_remote, remote_name};
use nsn_log::debug;
use russh::client::Handle;
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as ClientError;
use russh_sftp::protocol::{FileAttributes, StatusCode};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

use crate::client::{await_reply, disconnect_all};
use crate::error::SshError;
use crate::handler::Handler;

/// Bytes read or written per step of a transfer.
const CHUNK: usize = 64 * 1024;
/// The SFTP subsystem's name.
const SUBSYSTEM: &str = "sftp";
/// Seconds an SFTP request may wait for its reply.
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// Why an SFTP operation failed, without anything the server said.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum SftpFailure {
    /// The path does not exist.
    #[error("no such file or folder")]
    NotFound,
    /// The login may not do this.
    #[error("permission denied")]
    PermissionDenied,
    /// The destination name is taken.
    #[error("that name already exists")]
    Exists,
    /// The server does not implement the operation.
    #[error("the server does not support this operation")]
    Unsupported,
    /// The SFTP channel or its connection is gone.
    #[error("the connection was lost")]
    ConnectionLost,
    /// The caller cancelled the transfer.
    #[error("it was cancelled")]
    Cancelled,
    /// The local file could not be read or written.
    #[error("the local file could not be read or written")]
    Local,
    /// The server reported a failure it did not explain.
    #[error("the server reported a failure")]
    Failed,
}

impl From<ClientError> for SftpFailure {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::Status(status) => match status.status_code {
                StatusCode::NoSuchFile => Self::NotFound,
                StatusCode::PermissionDenied => Self::PermissionDenied,
                StatusCode::OpUnsupported => Self::Unsupported,
                StatusCode::NoConnection | StatusCode::ConnectionLost => Self::ConnectionLost,
                StatusCode::Ok | StatusCode::Eof | StatusCode::Failure | StatusCode::BadMessage => {
                    Self::Failed
                }
            },
            ClientError::IO(_) | ClientError::Timeout => Self::ConnectionLost,
            ClientError::Limited(_)
            | ClientError::UnexpectedPacket
            | ClientError::UnexpectedBehavior(_) => Self::Failed,
        }
    }
}

/// Opens SFTP channels on a connection that something else owns (a terminal tab).
#[derive(Clone)]
pub struct SftpOpener {
    handle: Arc<Handle<Handler>>,
    target: String,
}

impl SftpOpener {
    pub(crate) const fn new(handle: Arc<Handle<Handler>>, target: String) -> Self {
        Self { handle, target }
    }

    /// Whether the connection has closed, so no channel can be opened on it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Open a new session channel and start the `sftp` subsystem on it. The
    /// connection stays owned by whoever owned it; closing the client closes
    /// only its channel.
    ///
    /// # Errors
    ///
    /// Returns [`SshError::SftpUnavailable`] when the channel or the subsystem
    /// is refused or the connection is gone.
    pub async fn open(&self) -> Result<SftpClient, SshError> {
        start(Arc::clone(&self.handle), None, self.target.clone()).await
    }
}

/// Start SFTP on `handle`. `owned` holds the jump connections when the client
/// owns the connection, so closing it disconnects them too.
pub(crate) async fn start(
    handle: Arc<Handle<Handler>>,
    owned: Option<Vec<Arc<Handle<Handler>>>>,
    target: String,
) -> Result<SftpClient, SshError> {
    let unavailable = || SshError::SftpUnavailable {
        target: target.clone(),
    };
    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|_| unavailable())?;
    channel
        .request_subsystem(true, SUBSYSTEM)
        .await
        .map_err(|_| unavailable())?;
    await_reply(&mut channel).await.ok_or_else(unavailable)?;
    let session = SftpSession::new(channel.into_stream())
        .await
        .map_err(|_| unavailable())?;
    session.set_timeout(REQUEST_TIMEOUT_SECS);
    debug!(endpoint = %target, "SFTP channel open");
    Ok(SftpClient {
        session,
        handle,
        owned,
        target,
    })
}

/// One SFTP channel.
pub struct SftpClient {
    session: SftpSession,
    handle: Arc<Handle<Handler>>,
    owned: Option<Vec<Arc<Handle<Handler>>>>,
    target: String,
}

/// Something a transfer reports and checks as it goes.
pub struct TransferControl<'progress> {
    /// Called with the cumulative byte count after every chunk.
    pub progress: &'progress mut (dyn FnMut(u64) + Send),
    /// Becomes `true` when the transfer must stop.
    pub cancel: watch::Receiver<bool>,
}

impl TransferControl<'_> {
    fn cancelled(&self) -> bool {
        *self.cancel.borrow()
    }
}

impl SftpClient {
    /// The endpoint the channel belongs to, for logs and messages.
    #[must_use]
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Whether the connection carrying the channel has closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Close the channel, and the connection when this client owns it.
    pub async fn close(&self) {
        // A channel that is already gone has nothing left to close.
        let _ = self.session.close().await;
        if let Some(jumps) = &self.owned {
            disconnect_all(Arc::clone(&self.handle), jumps.clone()).await;
        }
    }

    /// The absolute form of `path`, as the server resolves it.
    ///
    /// # Errors
    ///
    /// Returns why the server could not resolve it.
    pub async fn realpath(&self, path: &str) -> Result<String, SftpFailure> {
        Ok(self.session.canonicalize(path).await?)
    }

    /// The entries of the folder `path`, without `.` and `..`. A symbolic link
    /// reports what it points at, or [`FileKind::Symlink`] when that cannot be read.
    ///
    /// # Errors
    ///
    /// Returns why the folder could not be read.
    pub async fn list(&self, path: &str) -> Result<Vec<FileEntry>, SftpFailure> {
        let mut entries = Vec::new();
        for entry in self.session.read_dir(path).await? {
            let name = entry.file_name();
            let full = join_remote(path, &name);
            let attributes = entry.metadata();
            let entry = if attributes.is_symlink() {
                match self.session.metadata(full.as_str()).await {
                    Ok(target) => file_entry(name, full, &target, true),
                    Err(_) => FileEntry {
                        kind: FileKind::Symlink,
                        ..file_entry(name, full, &attributes, true)
                    },
                }
            } else {
                file_entry(name, full, &attributes, false)
            };
            entries.push(entry);
        }
        Ok(entries)
    }

    /// Metadata for `path`, following a final symbolic link.
    ///
    /// # Errors
    ///
    /// Returns why the path could not be read.
    pub async fn stat(&self, path: &str) -> Result<FileEntry, SftpFailure> {
        let own = self.session.symlink_metadata(path).await?;
        let name = remote_name(path).to_owned();
        if own.is_symlink() {
            Ok(match self.session.metadata(path).await {
                Ok(target) => file_entry(name, path.to_owned(), &target, true),
                Err(_) => FileEntry {
                    kind: FileKind::Symlink,
                    ..file_entry(name, path.to_owned(), &own, true)
                },
            })
        } else {
            Ok(file_entry(name, path.to_owned(), &own, false))
        }
    }

    /// Whether `path` exists (a dangling link counts).
    ///
    /// # Errors
    ///
    /// Returns why the server could not answer.
    pub async fn exists(&self, path: &str) -> Result<bool, SftpFailure> {
        match self.session.symlink_metadata(path).await {
            Ok(_) => Ok(true),
            Err(error) => match SftpFailure::from(error) {
                SftpFailure::NotFound => Ok(false),
                other => Err(other),
            },
        }
    }

    /// Create the folder `path`.
    ///
    /// # Errors
    ///
    /// Returns why the server refused.
    pub async fn mkdir(&self, path: &str) -> Result<(), SftpFailure> {
        Ok(self.session.create_dir(path).await?)
    }

    /// Rename or move `from` to `to`, refusing to replace an existing `to`.
    /// Uses `posix-rename@openssh.com` when the server offers it.
    ///
    /// # Errors
    ///
    /// Returns [`SftpFailure::Exists`] when `to` exists, or why the server refused.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SftpFailure> {
        if self.exists(to).await? {
            return Err(SftpFailure::Exists);
        }
        if self.session.posix_rename(from, to).await? {
            return Ok(());
        }
        Ok(self.session.rename(from, to).await?)
    }

    /// Count the files and folders under each of `paths`, never through links.
    ///
    /// # Errors
    ///
    /// Returns why a folder could not be read.
    pub async fn measure(&self, paths: &[String]) -> Result<nsn_core::TreeCount, SftpFailure> {
        let mut count = nsn_core::TreeCount::default();
        let mut pending: Vec<String> = paths.to_vec();
        while let Some(path) = pending.pop() {
            let attributes = self.session.symlink_metadata(path.as_str()).await?;
            if attributes.is_dir() {
                count.folders += 1;
                for entry in self.session.read_dir(path.as_str()).await? {
                    pending.push(join_remote(&path, &entry.file_name()));
                }
            } else {
                count.files += 1;
            }
        }
        Ok(count)
    }

    /// Remove `path`: a file or link, or a folder with everything inside it.
    /// Links are removed, never followed.
    ///
    /// # Errors
    ///
    /// Returns why something could not be removed; what was removed before stays removed.
    pub async fn remove_recursive(&self, path: &str) -> Result<(), SftpFailure> {
        let attributes = self.session.symlink_metadata(path).await?;
        if !attributes.is_dir() {
            return Ok(self.session.remove_file(path).await?);
        }
        // Depth first without recursion: folders are removed after their contents.
        let mut folders = vec![path.to_owned()];
        let mut pending = vec![path.to_owned()];
        while let Some(folder) = pending.pop() {
            for entry in self.session.read_dir(folder.as_str()).await? {
                let child = join_remote(&folder, &entry.file_name());
                if entry.metadata().is_dir() {
                    folders.push(child.clone());
                    pending.push(child);
                } else {
                    self.session.remove_file(child.as_str()).await?;
                }
            }
        }
        for folder in folders.iter().rev() {
            self.session.remove_dir(folder.as_str()).await?;
        }
        Ok(())
    }

    /// Stream the remote file `remote` into the local file `local`, creating or
    /// truncating it. Returns the bytes moved. On failure or cancellation the
    /// local file is removed.
    ///
    /// # Errors
    ///
    /// Returns [`SftpFailure::Cancelled`] when cancelled, or why it failed.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        control: TransferControl<'_>,
    ) -> Result<u64, SftpFailure> {
        let source = self.session.open(remote).await?;
        let destination = tokio::fs::File::create(local)
            .await
            .map_err(|_| SftpFailure::Local)?;
        let outcome = pump(source, destination, control, Side::Local).await;
        if outcome.is_err() {
            // The partial copy is worthless; a missing one is already gone.
            let _ = tokio::fs::remove_file(local).await;
        }
        outcome
    }

    /// Stream the local file `local` into the remote file `remote`, creating or
    /// truncating it. Returns the bytes moved. On failure or cancellation the
    /// remote file is removed.
    ///
    /// # Errors
    ///
    /// Returns [`SftpFailure::Cancelled`] when cancelled, or why it failed.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        control: TransferControl<'_>,
    ) -> Result<u64, SftpFailure> {
        let source = tokio::fs::File::open(local)
            .await
            .map_err(|_| SftpFailure::Local)?;
        let destination = self.session.create(remote).await?;
        let outcome = pump(source, destination, control, Side::Remote).await;
        if outcome.is_err() {
            // The partial copy is worthless; the connection may already be gone.
            let _ = self.session.remove_file(remote).await;
        }
        outcome
    }
}

/// Which end of a transfer is the local file, for naming the failure.
#[derive(Clone, Copy)]
enum Side {
    Local,
    Remote,
}

/// Copy `source` into `destination` in [`CHUNK`]-sized steps.
async fn pump<R, W>(
    mut source: R,
    mut destination: W,
    mut control: TransferControl<'_>,
    writes: Side,
) -> Result<u64, SftpFailure>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let (read_failure, write_failure) = match writes {
        Side::Local => (SftpFailure::ConnectionLost, SftpFailure::Local),
        Side::Remote => (SftpFailure::Local, SftpFailure::ConnectionLost),
    };
    let mut buffer = vec![0_u8; CHUNK];
    let mut moved = 0_u64;
    loop {
        if control.cancelled() {
            return Err(SftpFailure::Cancelled);
        }
        let read = tokio::select! {
            read = source.read(&mut buffer) => read.map_err(|_| read_failure)?,
            _ = control.cancel.wait_for(|cancelled| *cancelled) => {
                return Err(SftpFailure::Cancelled);
            }
        };
        if read == 0 {
            break;
        }
        destination
            .write_all(&buffer[..read])
            .await
            .map_err(|_| write_failure)?;
        moved += u64::try_from(read).unwrap_or(u64::MAX);
        (control.progress)(moved);
    }
    destination.shutdown().await.map_err(|_| write_failure)?;
    Ok(moved)
}

fn file_entry(name: String, path: String, attributes: &FileAttributes, symlink: bool) -> FileEntry {
    let kind = if attributes.is_dir() {
        FileKind::Directory
    } else if attributes.is_regular() {
        FileKind::File
    } else if attributes.is_symlink() {
        FileKind::Symlink
    } else {
        FileKind::Other
    };
    FileEntry {
        name,
        path,
        kind,
        symlink,
        size_bytes: attributes.size,
        modified_at: attributes.mtime.map(i64::from),
        permissions: attributes.permissions.map(|mode| mode & 0o7777),
    }
}
