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

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nsn_backend::{
    AppCore, Backend, ExportScope, ImportReport, ImportRow, NetStacksPreview, NetStacksReport,
    OLD_PASSWORD_FIELD, SessionFileFormat,
};
use nsn_core::{BackendError, BackendIdentity, Secret};
use nsn_import::{Preview, Source};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{FailureKind, SourceFailure, SourceReply};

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

    /// Read what another tool keeps at `path` (a file, or a folder) for the
    /// Import dialog to preview (`docs/11` M2-T16).
    fn load_import(&self, source: Source, path: &Path) -> SourceReply<Preview>;

    /// Create `rows`, in `into_folder` or at the root, with the credential
    /// profile `profile` (an identifier). The Import dialog sends one row per
    /// call so that Cancel can stop between rows.
    fn import_rows(
        &self,
        rows: Vec<ImportRow>,
        into_folder: Option<String>,
        profile: Option<String>,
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

    /// Whether the backend can import from `NetStacks` Terminal, the old
    /// application (`docs/11` M2-T17). When it cannot, nothing of it is shown.
    fn can_import_netstacks(&self) -> bool;

    /// Where the old application keeps its database, when it is there.
    fn find_netstacks_database(&self) -> SourceReply<Option<PathBuf>>;

    /// Whether to offer the import on a first start: the old database is found,
    /// the new catalogue is empty and the offer was not declined.
    fn netstacks_offer(&self) -> SourceReply<Option<PathBuf>>;

    /// Remember that the offer was declined.
    fn decline_netstacks_offer(&self) -> SourceReply<()>;

    /// Check the old master password against the database at `path` and count
    /// what an import would create. Nothing is written.
    fn preview_netstacks(
        &self,
        path: &Path,
        password: Secret<String>,
    ) -> SourceReply<NetStacksPreview>;

    /// Import from the database at `path`, decrypting with `password`.
    fn import_netstacks(
        &self,
        path: &Path,
        password: Secret<String>,
    ) -> SourceReply<NetStacksReport>;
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

fn unavailable_import() -> SourceFailure {
    SourceFailure::other("Importing from NetStacks Terminal is unavailable")
}

/// The text of a failed import from the old application. A wrong old master
/// password is its own kind, so the password field can say so.
fn old_failure(error: &BackendError) -> SourceFailure {
    match error {
        BackendError::InvalidInput { field } if field == OLD_PASSWORD_FIELD => SourceFailure {
            kind: FailureKind::OldPasswordWrong,
            text: "That is not the master password of NetStacks Terminal.".to_owned(),
        },
        BackendError::InvalidInput { field } => {
            SourceFailure::other(format!("The {field} was not used. Nothing was changed."))
        }
        other => SourceFailure::from_backend(other),
    }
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

    fn load_import(&self, source: Source, path: &Path) -> SourceReply<Preview> {
        let path = path.to_owned();
        let (reply, receiver) = oneshot::channel();
        let work = self
            .runtime
            .spawn_blocking(move || nsn_import::load(source, &path));
        self.runtime.spawn(async move {
            let outcome = match work.await {
                Ok(Ok(preview)) => Ok(preview),
                Ok(Err(error)) => Err(SourceFailure::other(error.to_string())),
                Err(_) => Err(SourceFailure::other("The file could not be read")),
            };
            let _ = reply.send(outcome);
        });
        receiver
    }

    fn import_rows(
        &self,
        rows: Vec<ImportRow>,
        into_folder: Option<String>,
        profile: Option<String>,
    ) -> SourceReply<ImportReport> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let files = backend.data_files().ok_or_else(unavailable)?;
            files
                .import_rows(rows, into_folder, profile)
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

    fn can_import_netstacks(&self) -> bool {
        self.backend.netstacks_import().is_some()
    }

    fn find_netstacks_database(&self) -> SourceReply<Option<PathBuf>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let import = backend.netstacks_import().ok_or_else(unavailable_import)?;
            Ok(import.find_database().await)
        })
    }

    fn netstacks_offer(&self) -> SourceReply<Option<PathBuf>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let import = backend.netstacks_import().ok_or_else(unavailable_import)?;
            import
                .first_run_offer()
                .await
                .map_err(|error| failure(&error))
        })
    }

    fn decline_netstacks_offer(&self) -> SourceReply<()> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let import = backend.netstacks_import().ok_or_else(unavailable_import)?;
            import
                .decline_offer()
                .await
                .map_err(|error| failure(&error))
        })
    }

    fn preview_netstacks(
        &self,
        path: &Path,
        password: Secret<String>,
    ) -> SourceReply<NetStacksPreview> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.reply(async move {
            let import = backend.netstacks_import().ok_or_else(unavailable_import)?;
            import
                .preview(path, password)
                .await
                .map_err(|error| old_failure(&error))
        })
    }

    fn import_netstacks(
        &self,
        path: &Path,
        password: Secret<String>,
    ) -> SourceReply<NetStacksReport> {
        let (backend, path) = (Arc::clone(&self.backend), path.to_owned());
        self.reply(async move {
            let import = backend.netstacks_import().ok_or_else(unavailable_import)?;
            import
                .import(path, password)
                .await
                .map_err(|error| old_failure(&error))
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
    /// `load_import`, with the tool and the path.
    LoadImport(Source, PathBuf),
    /// `import_rows`, with the names of the rows, the folder and the profile.
    ImportRows(Vec<String>, Option<String>, Option<String>),
    /// `export_backup`, with the path.
    ExportBackup(PathBuf),
    /// `export_seed`, with the path.
    ExportSeed(PathBuf),
    /// `stage_database`, with the path.
    StageDatabase(PathBuf),
    /// `stage_factory_reset`.
    StageFactoryReset,
    /// `find_netstacks_database`.
    FindNetStacksDatabase,
    /// `netstacks_offer`.
    NetStacksOffer,
    /// `decline_netstacks_offer`.
    DeclineNetStacksOffer,
    /// `preview_netstacks`, with the path. The password is never recorded.
    PreviewNetStacks(PathBuf),
    /// `import_netstacks`, with the path. The password is never recorded.
    ImportNetStacks(PathBuf),
}

/// A row whose answer a [`FakeDataSource`] is holding.
struct HeldRow {
    reply: oneshot::Sender<Result<ImportReport, SourceFailure>>,
    report: ImportReport,
}

/// Session files and transfers kept in memory, for tests and the gallery. It
/// records its calls and answers with what it was given.
pub struct FakeDataSource {
    location: Option<PathBuf>,
    report: RefCell<ImportReport>,
    preview: RefCell<Preview>,
    hold_after: Cell<Option<usize>>,
    held: RefCell<VecDeque<HeldRow>>,
    refusal: RefCell<Option<String>>,
    calls: RefCell<Vec<DataCall>>,
    old: RefCell<FakeOldApp>,
}

/// What a [`FakeDataSource`] knows of the old application.
struct FakeOldApp {
    available: bool,
    database: Option<PathBuf>,
    offer: Option<PathBuf>,
    password: String,
    preview: NetStacksPreview,
    report: NetStacksReport,
    next_import_kind: Option<FailureKind>,
}

impl FakeDataSource {
    /// A source whose database is at `location`.
    #[must_use]
    pub fn new(location: impl Into<PathBuf>) -> Self {
        Self {
            location: Some(location.into()),
            report: RefCell::new(ImportReport::default()),
            preview: RefCell::new(Preview::default()),
            hold_after: Cell::new(None),
            held: RefCell::new(VecDeque::new()),
            refusal: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
            old: RefCell::new(FakeOldApp {
                available: true,
                database: None,
                offer: None,
                password: String::new(),
                preview: NetStacksPreview::default(),
                report: NetStacksReport::default(),
                next_import_kind: None,
            }),
        }
    }

    /// Answer every import with `report`.
    pub fn report_for_imports(&self, report: ImportReport) {
        *self.report.borrow_mut() = report;
    }

    /// Answer every `load_import` with `preview`.
    pub fn preview_for_loads(&self, preview: Preview) {
        *self.preview.borrow_mut() = preview;
    }

    /// Answer `answered` calls of `import_rows` at once, then hold the answer
    /// to every later one until [`Self::release_row`]: the dialog is then
    /// mid-import, as a slow disk would leave it.
    pub fn hold_rows_after(&self, answered: usize) {
        self.hold_after.set(Some(answered));
    }

    /// Answer the oldest held `import_rows`, with a report of one session
    /// created. It does nothing when none is held.
    pub fn release_row(&self) {
        let held = self.held.borrow_mut().pop_front();
        if let Some(held) = held {
            let _ = held.reply.send(Ok(held.report));
        }
    }

    /// Whether the backend offers the import from `NetStacks` Terminal at all.
    pub fn netstacks_available(&self, available: bool) {
        self.old.borrow_mut().available = available;
    }

    /// The old application's database is at `path`; `None` when it is not found.
    pub fn netstacks_database(&self, path: Option<PathBuf>) {
        self.old.borrow_mut().database = path;
    }

    /// The first-run offer is for the database at `path`; `None` for no offer.
    pub fn netstacks_first_run(&self, path: Option<PathBuf>) {
        self.old.borrow_mut().offer = path;
    }

    /// The old master password that opens the old database; any other is wrong.
    pub fn netstacks_password(&self, password: &str) {
        password.clone_into(&mut self.old.borrow_mut().password);
    }

    /// What a preview and an import of the old database answer.
    pub fn netstacks_answers(&self, preview: NetStacksPreview, report: NetStacksReport) {
        let mut old = self.old.borrow_mut();
        old.preview = preview;
        old.report = report;
    }

    /// The next import fails as a locked or a missing vault, once.
    pub fn netstacks_vault_needed(&self, kind: FailureKind) {
        self.old.borrow_mut().next_import_kind = Some(kind);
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

    fn wrong_old_password<T>(&self, call: DataCall) -> SourceReply<T> {
        self.calls.borrow_mut().push(call);
        let (reply, receiver) = oneshot::channel();
        let _ = reply.send(Err(old_failure(&BackendError::InvalidInput {
            field: OLD_PASSWORD_FIELD.to_owned(),
        })));
        receiver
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

    fn load_import(&self, source: Source, path: &Path) -> SourceReply<Preview> {
        let preview = self.preview.borrow().clone();
        self.answer(DataCall::LoadImport(source, path.to_owned()), preview)
    }

    fn import_rows(
        &self,
        rows: Vec<ImportRow>,
        into_folder: Option<String>,
        profile: Option<String>,
    ) -> SourceReply<ImportReport> {
        let names = rows.iter().map(|row| row.name.clone()).collect();
        let report = ImportReport {
            sessions_created: rows.len(),
            warnings: rows
                .iter()
                .flat_map(|row| {
                    row.warnings
                        .iter()
                        .map(|warning| format!("Session '{}': {warning}", row.name))
                })
                .collect(),
            folders_created: rows.iter().filter(|row| !row.folder.is_empty()).count(),
        };
        let held = match self.hold_after.get() {
            Some(0) => true,
            Some(left) => {
                self.hold_after.set(Some(left - 1));
                false
            }
            None => false,
        };
        if held {
            self.calls
                .borrow_mut()
                .push(DataCall::ImportRows(names, into_folder, profile));
            let (reply, receiver) = oneshot::channel();
            self.held.borrow_mut().push_back(HeldRow { reply, report });
            return receiver;
        }
        self.answer(DataCall::ImportRows(names, into_folder, profile), report)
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

    fn can_import_netstacks(&self) -> bool {
        self.old.borrow().available
    }

    fn find_netstacks_database(&self) -> SourceReply<Option<PathBuf>> {
        let database = self.old.borrow().database.clone();
        self.answer(DataCall::FindNetStacksDatabase, database)
    }

    fn netstacks_offer(&self) -> SourceReply<Option<PathBuf>> {
        let offer = self.old.borrow().offer.clone();
        self.answer(DataCall::NetStacksOffer, offer)
    }

    fn decline_netstacks_offer(&self) -> SourceReply<()> {
        self.old.borrow_mut().offer = None;
        self.answer(DataCall::DeclineNetStacksOffer, ())
    }

    fn preview_netstacks(
        &self,
        path: &Path,
        password: Secret<String>,
    ) -> SourceReply<NetStacksPreview> {
        let old = self.old.borrow();
        let call = DataCall::PreviewNetStacks(path.to_owned());
        if password.expose_secret() == &old.password {
            let preview = old.preview.clone();
            drop(old);
            self.answer(call, preview)
        } else {
            drop(old);
            self.wrong_old_password(call)
        }
    }

    fn import_netstacks(
        &self,
        path: &Path,
        password: Secret<String>,
    ) -> SourceReply<NetStacksReport> {
        let call = DataCall::ImportNetStacks(path.to_owned());
        let mut old = self.old.borrow_mut();
        if password.expose_secret() != &old.password {
            drop(old);
            return self.wrong_old_password(call);
        }
        if let Some(kind) = old.next_import_kind.take() {
            drop(old);
            self.calls.borrow_mut().push(call);
            let (reply, receiver) = oneshot::channel();
            let _ = reply.send(Err(SourceFailure {
                kind,
                text: "The vault is needed to keep the old secrets.".to_owned(),
            }));
            return receiver;
        }
        let report = old.report.clone();
        drop(old);
        self.answer(call, report)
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
