//! Local recordings (`docs/11` M2-T8): the writer each session feeds, the
//! catalogue, and playback.
//!
//! Every open session registers with the [`RecordingHub`] and holds a
//! [`SessionRecording`]. Starting a recording puts a writer in the session's
//! slot; the session task hands it every chunk of device output and every
//! resize, stamped as they happen. The writer runs on the blocking pool, writes
//! asciicast v2 to `<data dir>/recordings/<id>.cast` and syncs the file when it
//! ends. It ends when the recording is stopped or the session closes: either
//! way the row gets its end time, length, size and final terminal size.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nsn_backend::{RecordingEvent, RecordingPlayback, RecordingStore};
use nsn_core::{BackendError, Recording, SessionId};
use nsn_log::warn;
use nsn_store::{NewRecording, Patch, RecordingPatch, RequiredPatch};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

use crate::cast::{self, CastWriter, Env, Finished, Header};
use crate::db::{Db, now};

/// How often a quiet writer looks for a partial line that has waited long enough.
const TICK: Duration = Duration::from_millis(100);
/// The terminal type recorded in every header: the one the sessions announce.
const TERM: &str = "xterm-256color";
/// How many playback events wait in the stream before the reader takes them.
const PLAYBACK_BUFFER: usize = 64;

/// What a session hands its recording's writer.
enum Command {
    Output(Vec<u8>, Instant),
    Resize(u16, u16, Instant),
}

/// One running recording: the writer's queue and the row it finishes.
struct ActiveRecorder {
    id: String,
    commands: mpsc::Sender<Command>,
    /// The finished row, once the writer has ended and the row is updated.
    done: oneshot::Receiver<Option<Recording>>,
}

/// One open session's recording slot.
struct Slot {
    /// The saved session the live session was opened from, if any.
    saved_session: Option<String>,
    recorder: Mutex<Option<ActiveRecorder>>,
}

impl Slot {
    fn recorder(&self) -> std::sync::MutexGuard<'_, Option<ActiveRecorder>> {
        self.recorder.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The open sessions of one backend, by live-session id, for starting and
/// stopping their recordings.
#[derive(Default)]
pub(crate) struct RecordingHub {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
}

impl RecordingHub {
    /// Register an opening session. The returned link stops any recording of
    /// it when the session task drops it.
    pub(crate) fn register(
        self: &Arc<Self>,
        session: &SessionId,
        saved_session: Option<String>,
    ) -> SessionRecording {
        let slot = Arc::new(Slot {
            saved_session,
            recorder: Mutex::new(None),
        });
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session.as_str().to_owned(), Arc::clone(&slot));
        SessionRecording {
            hub: Arc::clone(self),
            session: session.as_str().to_owned(),
            slot,
        }
    }

    fn slot(&self, session: &str) -> Option<Arc<Slot>> {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(session)
            .cloned()
    }

    /// Whether the recording `id` is being written now.
    fn is_running(&self, id: &str) -> bool {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|slot| {
                slot.recorder()
                    .as_ref()
                    .is_some_and(|recorder| recorder.id == id)
            })
    }
}

/// A session's link to its recording. The session task feeds it; dropping it
/// with the task ends a running recording.
pub(crate) struct SessionRecording {
    hub: Arc<RecordingHub>,
    session: String,
    slot: Arc<Slot>,
}

impl SessionRecording {
    /// Device output that just arrived.
    pub(crate) fn output(&self, bytes: &[u8]) {
        if let Some(recorder) = self.slot.recorder().as_ref() {
            // A writer that failed has gone; its row is already finished.
            let _ = recorder
                .commands
                .send(Command::Output(bytes.to_vec(), Instant::now()));
        }
    }

    /// The terminal grid changed size.
    pub(crate) fn resize(&self, columns: u16, rows: u16) {
        if let Some(recorder) = self.slot.recorder().as_ref() {
            let _ = recorder
                .commands
                .send(Command::Resize(columns, rows, Instant::now()));
        }
    }
}

impl Drop for SessionRecording {
    fn drop(&mut self) {
        self.hub
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.session);
        // Dropping the queue ends the writer, which finishes the row.
        drop(self.slot.recorder().take());
    }
}

/// The writer: events in, then the final flush and sync once the queue closes.
fn write_recording(
    file: File,
    header: &Header,
    started: Instant,
    commands: &mpsc::Receiver<Command>,
) -> io::Result<Finished> {
    let mut writer = CastWriter::new(BufWriter::new(file), header, started)?;
    loop {
        match commands.recv_timeout(TICK) {
            Ok(Command::Output(bytes, at)) => writer.output(&bytes, at)?,
            Ok(Command::Resize(columns, rows, at)) => writer.resize(columns, rows, at)?,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        writer.tick(Instant::now())?;
    }
    let finished = writer.finish(Instant::now())?;
    writer
        .into_inner()
        .into_inner()
        .map_err(io::IntoInnerError::into_error)?
        .sync_all()?;
    Ok(finished)
}

/// The local recording catalogue and playback.
pub(crate) struct LocalRecordings {
    db: Db,
    hub: Arc<RecordingHub>,
    directory: PathBuf,
}

impl LocalRecordings {
    /// A catalogue over `db`, writing under `directory`, for the sessions in
    /// `hub`.
    pub(crate) fn new(db: Db, hub: Arc<RecordingHub>, directory: PathBuf) -> Self {
        Self { db, hub, directory }
    }

    async fn row(&self, id: &str) -> Result<Recording, BackendError> {
        let key = id.to_owned();
        self.db
            .run("reading the recording", move |store| {
                store.recordings().get(&key)
            })
            .await?
            .ok_or_else(|| not_found(id))
    }

    /// Create the folder, the file and the row of a new recording.
    async fn create(&self, row: NewRecording) -> Result<File, BackendError> {
        let path = PathBuf::from(&row.path);
        let directory = self.directory.clone();
        let file = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&directory)?;
            File::create(&path)
        })
        .await
        .map_err(|_| failed("starting the recording"))?
        .map_err(|error| {
            warn!(error = %error, "the recording file could not be created");
            failed("creating the recording file")
        })?;
        self.db
            .run("saving the recording", move |store| {
                store.recordings().create(&row)?;
                Ok(())
            })
            .await?;
        Ok(file)
    }
}

/// Write the recording on the blocking pool until its queue closes, then
/// finish its row and hand the row to whoever stopped it.
fn finish_in_background(
    db: Db,
    id: String,
    path: PathBuf,
    write: impl FnOnce() -> io::Result<Finished> + Send + 'static,
    done: oneshot::Sender<Option<Recording>>,
) {
    tokio::spawn(async move {
        let written = tokio::task::spawn_blocking(move || {
            let finished = write();
            let size = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
            (finished, size)
        })
        .await;
        let (finished, size) = match written {
            Ok((Ok(finished), size)) => (Some(finished), size),
            Ok((Err(error), size)) => {
                warn!(error = %error, "a recording stopped writing");
                (None, size)
            }
            Err(_) => (None, 0),
        };
        let row = db
            .run("finishing the recording", move |store| {
                let mut row_patch = RecordingPatch {
                    ended_at: Patch::Set(now()),
                    size_bytes: RequiredPatch::Set(i64::try_from(size).unwrap_or(i64::MAX)),
                    ..RecordingPatch::default()
                };
                if let Some(finished) = finished {
                    row_patch.duration_ms =
                        RequiredPatch::Set(i64::try_from(finished.duration_ms).unwrap_or(i64::MAX));
                    row_patch.columns = RequiredPatch::Set(finished.columns);
                    row_patch.rows = RequiredPatch::Set(finished.rows);
                }
                store.recordings().update(&id, row_patch)?;
                store.recordings().get(&id)
            })
            .await
            .ok()
            .flatten();
        // Nobody waits when the session closed rather than being stopped.
        let _ = done.send(row);
    });
}

fn not_found(id: &str) -> BackendError {
    BackendError::NotFound {
        resource: format!("Recording {id}"),
    }
}

fn failed(operation: &str) -> BackendError {
    BackendError::Unavailable {
        service: operation.to_owned(),
    }
}

/// A fresh recording identifier: 16 random bytes in hex.
fn new_id() -> Result<String, BackendError> {
    use std::fmt::Write as _;
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| failed("naming the recording"))?;
    let mut id = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing into a String cannot fail.
        let _ = write!(id, "{byte:02x}");
    }
    Ok(id)
}

#[async_trait]
impl RecordingStore for LocalRecordings {
    async fn list(&self) -> Result<Vec<Recording>, BackendError> {
        self.db
            .run("reading the recordings", |store| store.recordings().list())
            .await
    }

    async fn playback(&self, id: &str) -> Result<RecordingPlayback, BackendError> {
        let recording = self.row(id).await?;
        let path = PathBuf::from(&recording.path);
        let text = tokio::task::spawn_blocking(move || std::fs::read_to_string(path))
            .await
            .map_err(|_| failed("reading the recording"))?
            .map_err(|_| BackendError::NotFound {
                resource: "The recording's file".to_owned(),
            })?;
        let cast = cast::parse(&text).map_err(|reason| {
            warn!(reason = %reason, "a recording could not be read");
            BackendError::InvalidInput {
                field: "the recording file, which is not asciicast version 2,".to_owned(),
            }
        })?;
        let (events, receiver) = tokio_mpsc::channel(PLAYBACK_BUFFER);
        tokio::spawn(async move {
            for event in cast.events {
                let event = match event {
                    cast::Event::Output { elapsed_ms, text } => RecordingEvent::Output {
                        elapsed_ms,
                        bytes: text.into_bytes(),
                    },
                    cast::Event::Resize {
                        elapsed_ms,
                        columns,
                        rows,
                    } => RecordingEvent::Resize {
                        elapsed_ms,
                        columns,
                        rows,
                    },
                };
                if events.send(Ok(event)).await.is_err() {
                    return;
                }
            }
            let _ = events.send(Ok(RecordingEvent::Finished)).await;
        });
        Ok(RecordingPlayback {
            recording: Recording {
                columns: cast.header.width,
                rows: cast.header.height,
                ..recording
            },
            events: receiver,
        })
    }

    async fn start(
        &self,
        session: &SessionId,
        name: String,
        columns: u16,
        rows: u16,
    ) -> Result<Recording, BackendError> {
        let slot = self
            .hub
            .slot(session.as_str())
            .ok_or_else(|| BackendError::NotFound {
                resource: "The session".to_owned(),
            })?;
        let id = new_id()?;
        let (commands, queue) = mpsc::channel();
        let (finished, done) = oneshot::channel();
        // Claim the slot first, so two starts cannot both record the session.
        // Output arriving while the file is created waits in the queue.
        {
            let mut recorder = slot.recorder();
            if recorder.is_some() {
                return Err(BackendError::Unavailable {
                    service: "A second recording of this session".to_owned(),
                });
            }
            *recorder = Some(ActiveRecorder {
                id: id.clone(),
                commands,
                done,
            });
        }
        let started = Instant::now();
        let started_at = now();
        let path = self.directory.join(format!("{id}.cast"));
        let recording = Recording {
            id: id.clone(),
            name,
            session_id: slot.saved_session.clone(),
            path: path.to_string_lossy().into_owned(),
            started_at,
            ended_at: None,
            size_bytes: 0,
            duration_ms: 0,
            columns,
            rows,
        };
        let file = match self
            .create(NewRecording {
                id: recording.id.clone(),
                name: recording.name.clone(),
                session_id: recording.session_id.clone(),
                path: recording.path.clone(),
                started_at,
                ended_at: None,
                size_bytes: 0,
                duration_ms: 0,
                columns,
                rows,
            })
            .await
        {
            Ok(file) => file,
            Err(error) => {
                drop(slot.recorder().take());
                let _ = std::fs::remove_file(&path);
                return Err(error);
            }
        };
        let header = Header {
            version: 2,
            width: columns,
            height: rows,
            timestamp: started_at,
            title: recording.name.clone(),
            env: Env {
                term: TERM.to_owned(),
            },
        };
        finish_in_background(
            self.db.clone(),
            id,
            path,
            move || write_recording(file, &header, started, &queue),
            finished,
        );
        Ok(recording)
    }

    async fn stop(&self, session: &SessionId) -> Result<Option<Recording>, BackendError> {
        let Some(recorder) = self
            .hub
            .slot(session.as_str())
            .and_then(|slot| slot.recorder().take())
        else {
            return Ok(None);
        };
        let ActiveRecorder { id, commands, done } = recorder;
        drop(commands);
        match done.await {
            Ok(Some(row)) => Ok(Some(row)),
            _ => self.row(&id).await.map(Some),
        }
    }

    async fn rename(&self, id: &str, name: &str) -> Result<(), BackendError> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(BackendError::InvalidInput {
                field: "the name".to_owned(),
            });
        }
        let key = id.to_owned();
        let renamed = self
            .db
            .run("renaming the recording", move |store| {
                if store.recordings().get(&key)?.is_none() {
                    return Ok(false);
                }
                store.recordings().update(
                    &key,
                    RecordingPatch {
                        name: RequiredPatch::Set(name),
                        ..RecordingPatch::default()
                    },
                )?;
                Ok(true)
            })
            .await?;
        if renamed { Ok(()) } else { Err(not_found(id)) }
    }

    async fn delete(&self, id: &str) -> Result<(), BackendError> {
        let recording = self.row(id).await?;
        if self.hub.is_running(id) {
            return Err(BackendError::InUse {
                resource: format!("Recording {}", recording.name),
                users: vec!["a session that is still recording it".to_owned()],
            });
        }
        let key = id.to_owned();
        self.db
            .run("deleting the recording", move |store| {
                store.recordings().delete(&key)?;
                Ok(())
            })
            .await?;
        let path = PathBuf::from(recording.path);
        let removed = tokio::task::spawn_blocking(move || std::fs::remove_file(path)).await;
        if let Ok(Err(error)) = removed
            && error.kind() != io::ErrorKind::NotFound
        {
            warn!(error = %error, "a deleted recording's file could not be removed");
        }
        Ok(())
    }

    async fn export(&self, id: &str, destination: &Path) -> Result<(), BackendError> {
        let recording = self.row(id).await?;
        let from = PathBuf::from(recording.path);
        let to = destination.to_path_buf();
        tokio::task::spawn_blocking(move || std::fs::copy(from, to))
            .await
            .map_err(|_| failed("exporting the recording"))?
            .map_err(|error| {
                warn!(error = %error, "a recording could not be exported");
                failed("Writing the exported recording")
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use nsn_store::Store;

    use super::*;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    /// A recordings service over an in-memory store and a fresh folder that
    /// is removed when the rig goes.
    struct Rig {
        recordings: LocalRecordings,
        hub: Arc<RecordingHub>,
        directory: PathBuf,
    }

    impl Rig {
        fn new() -> Self {
            let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
            let hub = Arc::new(RecordingHub::default());
            let directory = std::env::temp_dir().join(format!(
                "nsn-recordings-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let recordings =
                LocalRecordings::new(Db::new(store), Arc::clone(&hub), directory.clone());
            Self {
                recordings,
                hub,
                directory,
            }
        }
    }

    /// A saved session a live session can be opened from.
    fn saved_session(id: &str) -> nsn_core::NewSavedSession {
        nsn_core::NewSavedSession {
            id: id.to_owned(),
            name: "core-rtr-01".to_owned(),
            folder_id: None,
            position: 0,
            protocol: nsn_core::SessionProtocol::Ssh,
            host: Some("192.0.2.1".to_owned()),
            port: Some(22),
            credential_profile_id: None,
            credential_override_id: None,
            jump_host_id: None,
            jump_session_id: None,
            jump_direct: false,
            cli_flavour: None,
            sftp_start_path: None,
            terminal_theme_id: None,
            font_family: None,
            font_size: None,
            scrollback_lines: None,
            local_echo: false,
            auto_reconnect: false,
            reconnect_delay: None,
            console_host: None,
            console_port: None,
            console_wake_delay_ms: None,
            console_protocol: None,
            console_profile_id: None,
            console_legacy_algorithms: false,
            telnet_auto_login: false,
            serial_device: None,
            serial_baud_rate: None,
            serial_data_bits: None,
            serial_parity: None,
            serial_stop_bits: None,
            serial_flow_control: None,
            legacy_algorithms: false,
            keepalive_seconds: None,
            auto_commands: None,
            osc52_policy: nsn_core::Osc52Policy::Disabled,
            log_to_file: false,
            record: true,
            agent_forwarding: false,
            created_at: 1,
            updated_at: 1,
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[tokio::test]
    async fn start_stop_rename_export_and_delete_round_trip() {
        let rig = Rig::new();
        let session = SessionId::from("s-1");
        let link = rig.hub.register(&session, None);
        let started = rig
            .recordings
            .start(&session, "core-rtr".to_owned(), 100, 30)
            .await
            .expect("start");
        assert_eq!((started.columns, started.rows), (100, 30));
        assert_eq!(started.ended_at, None);
        let cast_path = PathBuf::from(&started.path);
        assert!(cast_path.starts_with(&rig.directory));

        link.output(b"Router> show run\nusername admin password 0 hunter2\n");
        link.resize(120, 40);
        let stopped = rig
            .recordings
            .stop(&session)
            .await
            .expect("stop")
            .expect("the row");
        assert!(stopped.ended_at.is_some());
        assert_eq!((stopped.columns, stopped.rows), (120, 40));
        let written = std::fs::read_to_string(&cast_path).expect("the cast file");
        assert_eq!(
            stopped.size_bytes,
            i64::try_from(written.len()).unwrap(),
            "the size is the file's"
        );
        let cast = cast::parse(&written).expect("v2");
        assert_eq!(cast.header.title, "core-rtr");
        assert_eq!(cast.events.len(), 2, "one output, one resize: {written}");
        assert!(!written.contains("hunter2"), "scrubbed before the file");
        assert!(rig.recordings.stop(&session).await.expect("stop").is_none());

        rig.recordings
            .rename(&started.id, "  renamed ")
            .await
            .expect("rename");
        let listed = rig.recordings.list().await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "renamed");
        assert_eq!(listed[0].duration_ms, stopped.duration_ms);

        let export = rig.directory.join("exported.cast");
        rig.recordings
            .export(&started.id, &export)
            .await
            .expect("export");
        assert_eq!(std::fs::read_to_string(&export).expect("export"), written);

        rig.recordings.delete(&started.id).await.expect("delete");
        assert_eq!(rig.recordings.list().await.expect("list").len(), 0);
        assert!(!cast_path.exists(), "the cast file is removed");
    }

    #[tokio::test]
    async fn closing_the_session_finishes_its_recording() {
        let rig = Rig::new();
        let session = SessionId::from("s-2");
        let link = rig.hub.register(&session, None);
        let started = rig
            .recordings
            .start(&session, "closing".to_owned(), 80, 24)
            .await
            .expect("start");
        link.output(b"partial prompt#");
        drop(link);
        let deadline = Instant::now() + Duration::from_secs(10);
        let row = loop {
            let row = rig.recordings.row(&started.id).await.expect("row");
            if row.ended_at.is_some() || Instant::now() > deadline {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert!(row.ended_at.is_some(), "the row is finished");
        let written = std::fs::read_to_string(&row.path).expect("file");
        assert!(
            written.contains("partial prompt#"),
            "held output is written"
        );
        assert!(rig.hub.slot("s-2").is_none(), "the session left the hub");
    }

    #[tokio::test]
    async fn starts_are_refused_for_closed_or_already_recording_sessions() {
        let rig = Rig::new();
        let missing = rig
            .recordings
            .start(&SessionId::from("s-nowhere"), "x".to_owned(), 80, 24)
            .await
            .expect_err("no such session");
        assert!(matches!(missing, BackendError::NotFound { .. }));

        rig.recordings
            .db
            .run("seeding", |store| {
                store.saved_sessions().create(&saved_session("saved-1"))
            })
            .await
            .expect("a saved session");
        let session = SessionId::from("s-3");
        let _link = rig.hub.register(&session, Some("saved-1".to_owned()));
        let first = rig
            .recordings
            .start(&session, "once".to_owned(), 80, 24)
            .await
            .expect("first start");
        assert_eq!(first.session_id.as_deref(), Some("saved-1"));
        let second = rig
            .recordings
            .start(&session, "twice".to_owned(), 80, 24)
            .await
            .expect_err("already recording");
        assert!(matches!(second, BackendError::Unavailable { .. }));
        let busy = rig
            .recordings
            .delete(&first.id)
            .await
            .expect_err("still recording");
        assert!(matches!(busy, BackendError::InUse { .. }));
        rig.recordings.stop(&session).await.expect("stop");
    }

    #[tokio::test]
    async fn bad_names_unknown_ids_and_bad_files_are_refused() {
        let rig = Rig::new();
        let error = rig.recordings.rename("x", "  ").await.expect_err("empty");
        assert!(matches!(error, BackendError::InvalidInput { .. }));
        for error in [
            rig.recordings
                .rename("nope", "name")
                .await
                .expect_err("rename"),
            rig.recordings.delete("nope").await.expect_err("delete"),
            rig.recordings
                .export("nope", &rig.directory.join("x.cast"))
                .await
                .expect_err("export"),
            rig.recordings
                .playback("nope")
                .await
                .err()
                .expect("playback"),
        ] {
            assert!(matches!(error, BackendError::NotFound { .. }), "{error:?}");
        }

        // A row whose file holds asciicast v1 does not play.
        std::fs::create_dir_all(&rig.directory).expect("dir");
        let path = rig.directory.join("old.cast");
        std::fs::write(
            &path,
            "{\"version\":1,\"width\":80,\"height\":24,\"stdout\":[]}\n",
        )
        .expect("write");
        let row = NewRecording {
            id: "old".to_owned(),
            name: "old".to_owned(),
            session_id: None,
            path: path.to_string_lossy().into_owned(),
            started_at: 1,
            ended_at: Some(2),
            size_bytes: 10,
            duration_ms: 1_000,
            columns: 80,
            rows: 24,
        };
        rig.recordings
            .db
            .run("seeding", move |store| store.recordings().create(&row))
            .await
            .expect("seed");
        let error = rig.recordings.playback("old").await.err().expect("v1");
        assert!(matches!(error, BackendError::InvalidInput { .. }));

        // Its file gone, it reports the file missing.
        std::fs::remove_file(&path).expect("remove");
        let error = rig.recordings.playback("old").await.err().expect("missing");
        assert!(matches!(error, BackendError::NotFound { .. }));
    }

    #[tokio::test]
    async fn playback_streams_the_events_then_finishes() {
        let rig = Rig::new();
        let session = SessionId::from("s-4");
        let link = rig.hub.register(&session, None);
        let started = rig
            .recordings
            .start(&session, "play".to_owned(), 90, 20)
            .await
            .expect("start");
        link.output(b"line one\r\n");
        link.resize(100, 25);
        rig.recordings.stop(&session).await.expect("stop");
        let mut playback = rig.recordings.playback(&started.id).await.expect("open");
        assert_eq!(
            (playback.recording.columns, playback.recording.rows),
            (90, 20)
        );
        let mut kinds = Vec::new();
        while let Some(Ok(event)) = playback.events.recv().await {
            kinds.push(match event {
                RecordingEvent::Output { bytes, .. } => {
                    assert_eq!(bytes, b"line one\r\n");
                    "o"
                }
                RecordingEvent::Resize { columns, rows, .. } => {
                    assert_eq!((columns, rows), (100, 25));
                    "r"
                }
                RecordingEvent::Finished => "end",
            });
        }
        assert_eq!(kinds, ["o", "r", "end"]);
    }
}
