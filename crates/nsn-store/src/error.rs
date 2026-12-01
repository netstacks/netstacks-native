//! Error types for persistent storage.

use std::fmt;
use std::path::PathBuf;

/// The result type used by this crate.
pub type Result<T> = std::result::Result<T, StoreError>;

/// An error opening, migrating, or accessing the store.
#[derive(Debug)]
pub enum StoreError {
    /// SQLite rejected an operation.
    Sqlite(rusqlite::Error),
    /// A filesystem operation failed.
    Io {
        /// The path involved in the operation.
        path: PathBuf,
        /// The operating-system error.
        source: std::io::Error,
    },
    /// An operating-system data-directory variable was not set.
    MissingEnvironment {
        /// The variable needed for the selected platform.
        variable: &'static str,
    },
    /// The database was created by a newer version of the application.
    FutureSchema {
        /// The version stored in the database.
        found: u32,
        /// The newest version this binary understands.
        supported: u32,
    },
    /// A change was refused because the result would not hold together.
    Invalid {
        /// What was wrong, as a fixed phrase.
        what: &'static str,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(formatter, "SQLite operation failed: {error}"),
            Self::Io { path, source } => {
                write!(
                    formatter,
                    "filesystem operation on {} failed: {source}",
                    path.display()
                )
            }
            Self::MissingEnvironment { variable } => {
                write!(
                    formatter,
                    "required environment variable {variable} is not set"
                )
            }
            Self::FutureSchema { found, supported } => write!(
                formatter,
                "database schema version {found} is newer than supported version {supported}"
            ),
            Self::Invalid { what } => write!(formatter, "change refused: {what}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(error) => Some(error),
            Self::Io { source, .. } => Some(source),
            Self::MissingEnvironment { .. } | Self::FutureSchema { .. } | Self::Invalid { .. } => {
                None
            }
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> StoreError {
    StoreError::Io {
        path: path.into(),
        source,
    }
}
