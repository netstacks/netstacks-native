//! Where the recordings live, as the UI sees it (`docs/11` M2-T8).
//!
//! The UI never waits on the catalogue. Each call starts the work and returns a
//! [`SourceReply`] that the caller awaits on the GPUI foreground, so SQLite and
//! the recording files stay on the runtime's pool (`docs/01` §5). Production
//! uses [`BackendRecordingSource`]; tests use a fake that answers at once.

use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, RecordingEvent};
use nsn_core::{BackendError, BackendIdentity, Recording, SessionId, UserFacing};
use tokio::runtime::Handle;

use crate::playback::{PlaybackEvent, PlaybackEventKind};
use crate::sessions_source::{SourceFailure, SourceReply};

/// Everything the playback tab needs to draw one recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackData {
    /// The catalogue row.
    pub recording: Recording,
    /// The terminal width of the recording.
    pub columns: u16,
    /// The terminal height of the recording.
    pub rows: u16,
    /// The timed events, in file order.
    pub events: Vec<PlaybackEvent>,
}

/// The recordings a backend keeps, as the shell and the settings page use them.
pub trait RecordingSource {
    /// Every recording, newest first.
    fn list(&self) -> SourceReply<Vec<Recording>>;

    /// One recording's events for the player, or a failure the tab shows.
    fn playback(&self, id: &str) -> SourceReply<PlaybackData>;

    /// Start recording the open session `session` at `columns` by `rows`, under
    /// `name`.
    fn start(
        &self,
        session: &SessionId,
        name: String,
        columns: u16,
        rows: u16,
    ) -> SourceReply<Recording>;

    /// Stop recording `session`, returning its finished row.
    fn stop(&self, session: &SessionId) -> SourceReply<Option<Recording>>;

    /// Give a recording another display name.
    fn rename(&self, id: &str, name: &str) -> SourceReply<()>;

    /// Delete a recording and its file.
    fn delete(&self, id: &str) -> SourceReply<()>;

    /// Copy a recording's `.cast` file to `destination`.
    fn export(&self, id: &str, destination: &Path) -> SourceReply<()>;
}

/// The recordings of one backend, run on the application runtime.
pub struct BackendRecordingSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendRecordingSource {
    /// The local backend's recordings, or `None` when `core` has no local
    /// backend or it keeps no recordings. The recordings' features are hidden
    /// in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.recordings()?;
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

impl RecordingSource for BackendRecordingSource {
    fn list(&self) -> SourceReply<Vec<Recording>> {
        let backend = self.backend();
        self.reply(async move {
            match backend.recordings() {
                Some(recordings) => recordings.list().await,
                None => Ok(Vec::new()),
            }
        })
    }

    fn playback(&self, id: &str) -> SourceReply<PlaybackData> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move {
            let store = backend
                .recordings()
                .ok_or_else(|| BackendError::Unavailable {
                    service: "recordings".to_owned(),
                })?;
            let playback = store.playback(&id).await?;
            let columns = playback.recording.columns;
            let rows = playback.recording.rows;
            let mut events = Vec::new();
            let mut stream = playback.events;
            while let Some(event) = stream.recv().await {
                match event {
                    Ok(RecordingEvent::Output { elapsed_ms, bytes }) => {
                        events.push(PlaybackEvent {
                            elapsed_ms,
                            kind: PlaybackEventKind::Output(bytes),
                        });
                    }
                    Ok(RecordingEvent::Resize {
                        elapsed_ms,
                        columns,
                        rows,
                    }) => events.push(PlaybackEvent {
                        elapsed_ms,
                        kind: PlaybackEventKind::Resize { columns, rows },
                    }),
                    Ok(RecordingEvent::Finished) | Err(_) => break,
                }
            }
            Ok(PlaybackData {
                recording: playback.recording,
                columns,
                rows,
                events,
            })
        })
    }

    fn start(
        &self,
        session: &SessionId,
        name: String,
        columns: u16,
        rows: u16,
    ) -> SourceReply<Recording> {
        let (backend, session) = (self.backend(), session.clone());
        self.reply(async move {
            match backend.recordings() {
                Some(recordings) => recordings.start(&session, name, columns, rows).await,
                None => Err(BackendError::Unavailable {
                    service: "recordings".to_owned(),
                }),
            }
        })
    }

    fn stop(&self, session: &SessionId) -> SourceReply<Option<Recording>> {
        let (backend, session) = (self.backend(), session.clone());
        self.reply(async move {
            match backend.recordings() {
                Some(recordings) => recordings.stop(&session).await,
                None => Ok(None),
            }
        })
    }

    fn rename(&self, id: &str, name: &str) -> SourceReply<()> {
        let (backend, id, name) = (self.backend(), id.to_owned(), name.to_owned());
        self.reply(async move {
            match backend.recordings() {
                Some(recordings) => recordings.rename(&id, &name).await,
                None => Ok(()),
            }
        })
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        self.reply(async move {
            match backend.recordings() {
                Some(recordings) => recordings.delete(&id).await,
                None => Ok(()),
            }
        })
    }

    fn export(&self, id: &str, destination: &Path) -> SourceReply<()> {
        let (backend, id) = (self.backend(), id.to_owned());
        let destination = destination.to_path_buf();
        self.reply(async move {
            match backend.recordings() {
                Some(recordings) => recordings.export(&id, &destination).await,
                None => Ok(()),
            }
        })
    }
}
