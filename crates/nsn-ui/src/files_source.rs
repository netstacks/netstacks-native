//! The UI-side face of [`FileService`](nsn_backend::FileService) (`docs/11` M2-T10).
//!
//! A Files tab opens one browser through [`FilesSource::open`] and gets its
//! progress, prompts and closure as [`FilesEvent`]s on the GPUI foreground.
//! Every other call runs on the runtime and replies over a oneshot, as the
//! other sources do; nothing here blocks the UI thread, the local file-time
//! poll of "edit with the system app" included.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use nsn_backend::{
    AppCore, Backend, FileEvent, SessionPrompt, SftpHandle, TransferId, TransferRequest,
};
use nsn_core::{
    BackendError, BackendIdentity, ConnectTarget, FileEntry, SessionId, TreeCount, UserFacing,
};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, oneshot};

use crate::backend_source::close_text;
use crate::inbox::EventSender;
use crate::sessions_source::{SourceFailure, SourceReply};
use crate::shell::TabFailure;

/// What a browser hears from its backend, in order.
#[derive(Clone, Debug)]
pub enum FilesEvent {
    /// The connection asks the user: a host key, a password or an answer.
    Prompt(FilesPrompt),
    /// SFTP is ready; the browser opens in `start` (`docs/11` M2-T10 order).
    Ready {
        /// The folder to show first.
        start: String,
    },
    /// The browser could not open, or its connection broke.
    Failed(TabFailure),
    /// A transfer moved on, or the connection closed.
    File(FileEvent),
}

/// A connection prompt for a Files tab.
///
/// It has no useful `Debug`: a secret prompt's channel carries what the user types.
#[derive(Clone)]
pub struct FilesPrompt(pub SessionPrompt);

impl std::fmt::Debug for FilesPrompt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("FilesPrompt")
    }
}

/// The remote file browser of one tab, as the UI sees it.
pub trait FilesSource {
    /// Start opening SFTP for `target`; events follow on `events`. Replies
    /// with the browser's id, which names it in every other call.
    fn open(&self, target: ConnectTarget, events: EventSender<FilesEvent>) -> SourceReply<String>;

    /// List one folder.
    fn list(&self, session: &str, path: &str) -> SourceReply<Vec<FileEntry>>;

    /// Metadata of one path.
    fn stat(&self, session: &str, path: &str) -> SourceReply<FileEntry>;

    /// Create one folder.
    fn create_dir(&self, session: &str, path: &str) -> SourceReply<()>;

    /// Count what deleting `paths` removes.
    fn measure(&self, session: &str, paths: Vec<String>) -> SourceReply<TreeCount>;

    /// Delete `paths`, folders with their contents, one after another.
    fn remove(&self, session: &str, paths: Vec<String>) -> SourceReply<()>;

    /// Rename or move one path.
    fn rename(&self, session: &str, from: &str, to: &str) -> SourceReply<()>;

    /// Queue a transfer; its events follow on the browser's channel.
    fn transfer(&self, session: &str, request: TransferRequest) -> SourceReply<TransferId>;

    /// Cancel a transfer.
    fn cancel(&self, session: &str, transfer: TransferId) -> SourceReply<()>;

    /// Where the local copy of `remote` is kept while edited with the system's app.
    fn edit_path(&self, session: &str, remote: &str) -> SourceReply<PathBuf>;

    /// The modification times (Unix seconds) of local files; `None` for one
    /// that is gone. Read on the runtime, for the 2 s poll of edited copies.
    fn local_modified(&self, paths: Vec<PathBuf>) -> SourceReply<Vec<Option<i64>>>;

    /// Close the browser: its channel, its transfers and its edit copies.
    fn close(&self, session: &str);
}

/// [`FilesSource`] backed by a [`Backend`] that serves [`FileService`](nsn_backend::FileService).
pub struct BackendFilesSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendFilesSource {
    /// The local backend's file service, or `None` when it serves none.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.files()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> SourceReply<T> {
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work.await.map_err(|error| {
                SourceFailure::other(format!("{}: {}", error.title(), error.detail()))
            });
            let _ = tx.send(outcome);
        });
        rx
    }

    fn call<T: Send + 'static, F>(
        &self,
        session: &str,
        work: impl FnOnce(Arc<dyn Backend>, SessionId) -> F + Send + 'static,
    ) -> SourceReply<T>
    where
        F: Future<Output = Result<T, BackendError>> + Send + 'static,
    {
        let backend = Arc::clone(&self.backend);
        let session = SessionId::new(session);
        self.reply(async move {
            if backend.files().is_none() {
                return Err(unavailable());
            }
            work(backend, session).await
        })
    }
}

fn unavailable() -> BackendError {
    BackendError::Unavailable {
        service: "files".to_owned(),
    }
}

/// Relay one browser's prompts, readiness and file events until either side goes.
async fn pump(backend: Arc<dyn Backend>, handle: SftpHandle, events: EventSender<FilesEvent>) {
    let SftpHandle {
        id,
        events: mut file_events,
        mut session_events,
        completion,
    } = handle;
    let mut completion = Some(completion);
    // A browser on a shared connection has no prompts: its channel closes at once.
    let mut prompts_open = true;
    loop {
        tokio::select! {
            outcome = async { completion.as_mut()?.await.ok() }, if completion.is_some() => {
                completion = None;
                let event = match outcome {
                    Some(Ok(())) => {
                        let Some(files) = backend.files() else { return };
                        match files.start_directory(&id).await {
                            Ok(start) => FilesEvent::Ready { start },
                            Err(error) => FilesEvent::Failed(TabFailure::from_error(&error)),
                        }
                    }
                    Some(Err(error)) => FilesEvent::Failed(TabFailure::from_error(&error)),
                    None => FilesEvent::Failed(TabFailure::message(
                        "Files stopped",
                        "The file browser's connection stopped unexpectedly",
                    )),
                };
                let failed = matches!(event, FilesEvent::Failed(_));
                if !events.send(event) || failed {
                    return;
                }
            }
            event = session_events.recv(), if prompts_open => match event {
                Ok(nsn_backend::SessionEvent::Prompt(prompt)) => {
                    if !events.send(FilesEvent::Prompt(FilesPrompt(prompt))) {
                        return;
                    }
                }
                Ok(nsn_backend::SessionEvent::Closed(reason)) if completion.is_some() => {
                    events.send(FilesEvent::Failed(TabFailure::message(
                        "Files closed",
                        close_text(&reason),
                    )));
                    return;
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => prompts_open = false,
            },
            event = file_events.recv() => match event {
                Some(event) => {
                    let closed = matches!(event, FileEvent::Closed(_));
                    if !events.send(FilesEvent::File(event)) || closed {
                        return;
                    }
                }
                None => return,
            },
        }
    }
}

impl FilesSource for BackendFilesSource {
    fn open(&self, target: ConnectTarget, events: EventSender<FilesEvent>) -> SourceReply<String> {
        let backend = Arc::clone(&self.backend);
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let Some(files) = backend.files() else {
                let _ = tx.send(Err(SourceFailure::other("Files are not available")));
                return;
            };
            match files.open(target).await {
                Ok(handle) => {
                    let id = handle.id.as_str().to_owned();
                    if tx.send(Ok(id)).is_err() {
                        let _ = files.close(&handle.id).await;
                        return;
                    }
                    pump(Arc::clone(&backend), handle, events).await;
                }
                Err(error) => {
                    let failure = TabFailure::from_error(&error);
                    let _ = tx.send(Err(SourceFailure::other(failure.text())));
                }
            }
        });
        rx
    }

    fn list(&self, session: &str, path: &str) -> SourceReply<Vec<FileEntry>> {
        let path = path.to_owned();
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .list(&id, &path)
                .await
        })
    }

    fn stat(&self, session: &str, path: &str) -> SourceReply<FileEntry> {
        let path = path.to_owned();
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .stat(&id, &path)
                .await
        })
    }

    fn create_dir(&self, session: &str, path: &str) -> SourceReply<()> {
        let path = path.to_owned();
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .create_dir(&id, &path)
                .await
        })
    }

    fn measure(&self, session: &str, paths: Vec<String>) -> SourceReply<TreeCount> {
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .measure(&id, paths)
                .await
        })
    }

    fn remove(&self, session: &str, paths: Vec<String>) -> SourceReply<()> {
        self.call(session, move |backend, id| async move {
            let files = backend.files().ok_or_else(unavailable)?;
            for path in paths {
                files.remove(&id, &path).await?;
            }
            Ok(())
        })
    }

    fn rename(&self, session: &str, from: &str, to: &str) -> SourceReply<()> {
        let (from, to) = (from.to_owned(), to.to_owned());
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .rename(&id, &from, &to)
                .await
        })
    }

    fn transfer(&self, session: &str, request: TransferRequest) -> SourceReply<TransferId> {
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .transfer(&id, request)
                .await
        })
    }

    fn cancel(&self, session: &str, transfer: TransferId) -> SourceReply<()> {
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .cancel(&id, transfer)
                .await
        })
    }

    fn edit_path(&self, session: &str, remote: &str) -> SourceReply<PathBuf> {
        let remote = remote.to_owned();
        self.call(session, move |backend, id| async move {
            backend
                .files()
                .ok_or_else(unavailable)?
                .edit_path(&id, &remote)
                .await
        })
    }

    fn local_modified(&self, paths: Vec<PathBuf>) -> SourceReply<Vec<Option<i64>>> {
        self.reply(async move {
            tokio::task::spawn_blocking(move || {
                paths
                    .iter()
                    .map(|path| {
                        std::fs::metadata(path)
                            .ok()
                            .and_then(|metadata| metadata.modified().ok())
                            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                            .and_then(|since| i64::try_from(since.as_secs()).ok())
                    })
                    .collect()
            })
            .await
            .map_err(|_| BackendError::Unavailable {
                service: "local file times".to_owned(),
            })
        })
    }

    fn close(&self, session: &str) {
        let backend = Arc::clone(&self.backend);
        let session = SessionId::new(session);
        self.runtime.spawn(async move {
            if let Some(files) = backend.files() {
                // A browser that already closed has nothing left to release.
                let _ = files.close(&session).await;
            }
        });
    }
}
