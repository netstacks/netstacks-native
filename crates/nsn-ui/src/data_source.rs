//! Session files, backups and the database's transfers, as the UI sees them
//! (`docs/11` M2-T15).
//!
//! The UI never waits on SQLite or on the disk. Each call starts the work and
//! returns a [`SourceReply`] that the caller awaits on the GPUI foreground.
//! Production uses [`BackendDataSource`]; tests and the gallery use
//! [`FakeDataSource`], which answers at once from memory.
//!
//! Choosing a file is the caller's business (GPUI's own choosers); this layer
//! reads and writes the chosen file's text and hands the backend what it needs.

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, ExportScope, ImportReport, SessionFileFormat};
use nsn_core::{BackendError, BackendIdentity};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The largest sessions file the UI reads, in bytes.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// The session files and database transfers the shell and the settings use.
pub trait DataSource {
    /// Write the sessions of `scope` to `path`, as CSV when it ends in `.csv`
    /// (any case) and as JSON otherwise.
    fn export_sessions(&self, scope: ExportScope, path: &Path) -> SourceReply<()>;

    /// Write the example CSV to `path`.
    fn write_template(&self, path: &Path) -> SourceReply<()>;

    /// Create what the sessions file at `path` holds, in `into_folder` or at
    /// the root.
    fn import_sessions(
        &self,
        path: &Path,
        into_folder: Option<String>,
    ) -> SourceReply<ImportReport>;

    /// The database file, when there is one.
    fn database_location(&self) -> Option<PathBuf>;

    /// Write a full backup to `path`.
    fn export_backup(&self, path: &Path) -> SourceReply<()>;

    /// Write a shareable seed to `path`.
    fn export_seed(&self, path: &Path) -> SourceReply<()>;

    /// Check the database at `path` and stage it for the next start.
    fn stage_database(&self, path: &Path) -> SourceReply<()>;

    /// Stage an empty database for the next start.
    fn stage_factory_reset(&self) -> SourceReply<()>;
}

/// The format a file name asks for: CSV for `.csv`, JSON otherwise.
#[must_use]
pub fn format_for(path: &Path) -> SessionFileFormat {
    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
    {
        SessionFileFormat::Csv
    } else {
        SessionFileFormat::Json
    }
}

/// The session files and database transfers of one backend, run on the
/// application runtime.
pub struct BackendDataSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendDataSource {
    /// The local backend's files, or `None` when `core` has no local backend
    /// or it serves none. The features that use them are hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.data_files()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, SourceFailure>> + Send + 'static,
    ) -> SourceReply<T> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            // Quitting or closing the page may not wait for the answer.
            let _ = reply.send(work.await);
        });
        receiver
    }

    fn backend_reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> SourceReply<T> {
        self.reply(async move { work.await.map_err(|error| failure(&error)) })
    }
}

/// The text of a failed call. A file the backend refused is said as such, in
/// the backend's words, without the generic "check the values".
fn failure(error: &BackendError) -> SourceFailure {
    match error {
        BackendError::InvalidInput { field } => {
            SourceFailure::other(format!("The {field} was not used. Nothing was changed."))
        }
        other => SourceFailure::from_backend(other),
    }
}

fn unavailable() -> SourceFailure {
    SourceFailure::other("Session files are unavailable")
}

fn io_failure(what: &str, path: &Path, error: &std::io::Error) -> SourceFailure {
    SourceFailure::other(format!(
        "Could not {what} {}: {}",
        path.display(),
        error.kind()
    ))
}

impl DataSource for BackendDataSource {
    fn export_sessions(&self, scope: ExportScope, path: &Path) -> SourceReply<()> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.reply(async move {
            let files = backend.data_files().ok_or_else(unavailable)?;
            let text = files
                .export_sessions(scope, format_for(&path))
                .await
                .map_err(|error| failure(&error))?;
            tokio::fs::write(&path, text)
                .await
                .map_err(|error| io_failure("write", &path, &error))
        })
    }

    fn write_template(&self, path: &Path) -> SourceReply<()> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.reply(async move {
            let files = backend.data_files().ok_or_else(unavailable)?;
            tokio::fs::write(&path, files.csv_template())
                .await
                .map_err(|error| io_failure("write", &path, &error))
        })
    }

    fn import_sessions(
        &self,
        path: &Path,
        into_folder: Option<String>,
    ) -> SourceReply<ImportReport> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.reply(async move {
            let files = backend.data_files().ok_or_else(unavailable)?;
            let size = tokio::fs::metadata(&path)
                .await
                .map_err(|error| io_failure("read", &path, &error))?
                .len();
            if size > MAX_FILE_BYTES {
                return Err(SourceFailure::other(
                    "The sessions file was not used: it is over 16 MB. Nothing was changed.",
                ));
            }
            let bytes = tokio::fs::read(&path)
                .await
                .map_err(|error| io_failure("read", &path, &error))?;
            let text = String::from_utf8(bytes).map_err(|_| {
                SourceFailure::other(
                    "The sessions file was not used: it is not text. Nothing was changed.",
                )
            })?;
            files
                .import_sessions(text, into_folder)
                .await
                .map_err(|error| failure(&error))
        })
    }

    fn database_location(&self) -> Option<PathBuf> {
        self.backend.data_files()?.database_location()
    }

    fn export_backup(&self, path: &Path) -> SourceReply<()> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.backend_reply(async move {
            let files = backend
                .data_files()
                .ok_or_else(|| BackendError::Unavailable {
                    service: "session files".to_owned(),
                })?;
            files.export_backup(path).await
        })
    }

    fn export_seed(&self, path: &Path) -> SourceReply<()> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.backend_reply(async move {
            let files = backend
                .data_files()
                .ok_or_else(|| BackendError::Unavailable {
                    service: "session files".to_owned(),
                })?;
            files.export_seed(path).await
        })
    }

    fn stage_database(&self, path: &Path) -> SourceReply<()> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.backend_reply(async move {
            let files = backend
                .data_files()
                .ok_or_else(|| BackendError::Unavailable {
                    service: "session files".to_owned(),
                })?;
            files.stage_database(path).await
        })
    }

    fn stage_factory_reset(&self) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        self.backend_reply(async move {
            let files = backend
                .data_files()
                .ok_or_else(|| BackendError::Unavailable {
                    service: "session files".to_owned(),
                })?;
            files.stage_factory_reset().await
        })
    }
}

/// What a [`FakeDataSource`] was asked, in order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataCall {
    /// `export_sessions`, with the scope and the path.
    ExportSessions(ExportScope, PathBuf),
    /// `write_template`, with the path.
    WriteTemplate(PathBuf),
    /// `import_sessions`, with the path and the folder.
    ImportSessions(PathBuf, Option<String>),
    /// `export_backup`, with the path.
    ExportBackup(PathBuf),
    /// `export_seed`, with the path.
    ExportSeed(PathBuf),
    /// `stage_database`, with the path.
    StageDatabase(PathBuf),
    /// `stage_factory_reset`.
    StageFactoryReset,
}

/// Session files and transfers kept in memory, for tests and the gallery. It
/// records its calls and answers with what it was given.
pub struct FakeDataSource {
    location: Option<PathBuf>,
    report: RefCell<ImportReport>,
    refusal: RefCell<Option<String>>,
    calls: RefCell<Vec<DataCall>>,
}

impl FakeDataSource {
    /// A source whose database is at `location`.
    #[must_use]
    pub fn new(location: impl Into<PathBuf>) -> Self {
        Self {
            location: Some(location.into()),
            report: RefCell::new(ImportReport::default()),
            refusal: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
        }
    }

    /// Answer every import with `report`.
    pub fn report_for_imports(&self, report: ImportReport) {
        *self.report.borrow_mut() = report;
    }

    /// Refuse every call with `text`.
    pub fn refuse_with(&self, text: &str) {
        *self.refusal.borrow_mut() = Some(text.to_owned());
    }

    /// What it was asked so far.
    #[must_use]
    pub fn calls(&self) -> Vec<DataCall> {
        self.calls.borrow().clone()
    }

    fn answer<T>(&self, call: DataCall, value: T) -> SourceReply<T> {
        self.calls.borrow_mut().push(call);
        let (reply, receiver) = oneshot::channel();
        let outcome = match self.refusal.borrow().clone() {
            Some(text) => Err(SourceFailure::other(text)),
            None => Ok(value),
        };
        let _ = reply.send(outcome);
        receiver
    }
}

impl DataSource for FakeDataSource {
    fn export_sessions(&self, scope: ExportScope, path: &Path) -> SourceReply<()> {
        self.answer(DataCall::ExportSessions(scope, path.to_owned()), ())
    }

    fn write_template(&self, path: &Path) -> SourceReply<()> {
        self.answer(DataCall::WriteTemplate(path.to_owned()), ())
    }

    fn import_sessions(
        &self,
        path: &Path,
        into_folder: Option<String>,
    ) -> SourceReply<ImportReport> {
        let report = self.report.borrow().clone();
        self.answer(
            DataCall::ImportSessions(path.to_owned(), into_folder),
            report,
        )
    }

    fn database_location(&self) -> Option<PathBuf> {
        self.location.clone()
    }

    fn export_backup(&self, path: &Path) -> SourceReply<()> {
        self.answer(DataCall::ExportBackup(path.to_owned()), ())
    }

    fn export_seed(&self, path: &Path) -> SourceReply<()> {
        self.answer(DataCall::ExportSeed(path.to_owned()), ())
    }

    fn stage_database(&self, path: &Path) -> SourceReply<()> {
        self.answer(DataCall::StageDatabase(path.to_owned()), ())
    }

    fn stage_factory_reset(&self) -> SourceReply<()> {
        self.answer(DataCall::StageFactoryReset, ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extension_picks_the_format() {
        assert_eq!(format_for(Path::new("a.csv")), SessionFileFormat::Csv);
        assert_eq!(format_for(Path::new("A.CSV")), SessionFileFormat::Csv);
        assert_eq!(format_for(Path::new("a.json")), SessionFileFormat::Json);
        assert_eq!(format_for(Path::new("sessions")), SessionFileFormat::Json);
    }
}
