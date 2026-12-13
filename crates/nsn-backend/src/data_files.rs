//! Session files, backups and the shareable seed (`docs/11` M2-T15).

use std::path::PathBuf;

use async_trait::async_trait;
use nsn_core::BackendError;
pub use nsn_import::{ImportRow, KnownHostKey};

/// The text format of a sessions file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionFileFormat {
    /// JSON, `{version: "2.0", format: "netstacks-sessions", ...}`.
    Json,
    /// CSV with a header row.
    Csv,
}

impl SessionFileFormat {
    /// The file extension, without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }
}

/// What a sessions export covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportScope {
    /// Every saved session and folder.
    All,
    /// One saved session, by identifier.
    Session(String),
    /// A folder and everything inside it, by identifier.
    Folder(String),
}

/// What an import did: the counts and what it changed or left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Sessions created.
    pub sessions_created: usize,
    /// Folders created; folders that already existed are reused.
    pub folders_created: usize,
    /// Rows skipped and values changed, one line each.
    pub warnings: Vec<String>,
}

/// Session files, and the database's backup, seed, import and reset.
///
/// Nothing a file or a seed holds is secret: a credential profile is a name, and
/// the vault's records stay in the database. Staged work (an imported database or
/// a factory reset) takes effect when the application next starts
/// (`docs/03` §2.5). Every call runs on the runtime.
#[async_trait]
pub trait DataFiles: Send + Sync {
    /// The sessions of `scope` as the text of a file in `format`.
    async fn export_sessions(
        &self,
        scope: ExportScope,
        format: SessionFileFormat,
    ) -> Result<String, BackendError>;

    /// The example CSV a person can fill in.
    fn csv_template(&self) -> String;

    /// Create the folders and sessions in `text`, a CSV or a JSON sessions
    /// file, inside `into_folder` or at the root. A row that cannot be created
    /// is skipped and reported; a file that cannot be read is `InvalidInput`.
    async fn import_sessions(
        &self,
        text: String,
        into_folder: Option<String>,
    ) -> Result<ImportReport, BackendError>;

    /// Create the sessions of `rows` (`docs/11` M2-T16), each after the jump
    /// session it names, inside `into_folder` or at the root, with the
    /// credential profile `profile` (an identifier) as their login. A row that
    /// cannot be created is skipped and reported. Rows are applied by one call
    /// each so a caller can stop between them; a jump session named by a row is
    /// found among the sessions that exist.
    async fn import_rows(
        &self,
        rows: Vec<ImportRow>,
        into_folder: Option<String>,
        profile: Option<String>,
    ) -> Result<ImportReport, BackendError>;

    /// The database file, or `None` when it is not a file.
    fn database_location(&self) -> Option<PathBuf>;

    /// Write a full backup to `dest`, replacing a file there. Envelopes stay
    /// encrypted and the keychain key is not included, so restoring it needs
    /// the master password.
    async fn export_backup(&self, dest: PathBuf) -> Result<(), BackendError>;

    /// Write a shareable seed to `dest`: a backup without the vault, the
    /// clipboard history, the recents or the recordings' rows.
    async fn export_seed(&self, dest: PathBuf) -> Result<(), BackendError>;

    /// Check the database file `source` (read-only) and stage it to replace the
    /// database at the next start. A file from a newer version, or one that is
    /// not a database or lacks tables, is `InvalidInput`.
    async fn stage_database(&self, source: PathBuf) -> Result<(), BackendError>;

    /// Stage an empty database to replace the current one at the next start.
    /// The swap backs the current database up first.
    async fn stage_factory_reset(&self) -> Result<(), BackendError>;
}
