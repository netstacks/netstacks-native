//! A migrated SQLite connection and access to typed repositories.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::Connection;

use crate::error::{Result, StoreError, io};
use crate::repository::{
    AiRepository, AppStateRepository, ClipRepository, ControllerProfileRepository,
    CredentialProfileRepository, FolderRepository, HighlightRuleRepository, HostKeyRepository,
    JumpHostRepository, MappedKeyRepository, PastePresetRepository, RecordingRepository,
    SavedSessionRepository, SettingRepository, SnippetRepository, TerminalThemeRepository,
    TunnelRepository, VaultMetaRepository, VaultRecordRepository, WindowLayoutRepository,
};
use crate::schema;

macro_rules! private_file_permissions {
    ($path:expr) => {
        #[cfg(unix)]
        set_private_file_permissions($path)?;
    };
}

/// An open, migrated application database.
///
/// File-backed connections always enable WAL and foreign-key enforcement. The
/// connection is synchronous and should be used from the blocking pool described
/// in the architecture rather than from the UI thread.
pub struct Store {
    pub(crate) connection: Connection,
    path: Option<PathBuf>,
}

impl Store {
    /// Open and migrate a file-backed database, creating it when absent.
    ///
    /// Concurrent openers are safe: connection setup, WAL setup, and every migration
    /// statement share one bounded `SQLITE_BUSY` retry budget, and migrations use
    /// immediate transactions and re-read `user_version`. Non-busy errors are not
    /// retried.
    ///
    /// On Unix the database and SQLite WAL/shared-memory sidecars are restricted
    /// to mode `0600`. The parent directory must already exist; use
    /// [`crate::DataDir::open_store`] to create the standard directory layout.
    ///
    /// # Errors
    /// Returns a filesystem, SQLite, or migration error. Newer schemas are refused.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let retry = OpenBusyRetry::new();
        prepare_database_file(path)?;
        let mut connection = retry.run(|| Connection::open(path).map_err(StoreError::from))?;
        configure_file_connection(&connection, &retry)?;
        let result = schema::migrate(&mut connection, &retry);
        private_file_permissions!(path);
        private_file_permissions!(&sidecar(path, "-wal"));
        private_file_permissions!(&sidecar(path, "-shm"));
        result?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        Ok(Self {
            connection,
            path: Some(path.to_path_buf()),
        })
    }

    /// Open and migrate an isolated in-memory database.
    ///
    /// Foreign keys are enabled. WAL is not applicable to SQLite in-memory
    /// databases; production file connections always use [`Store::open`].
    ///
    /// # Errors
    /// Returns a SQLite or migration error.
    pub fn open_in_memory() -> Result<Self> {
        let mut connection = Connection::open_in_memory()?;
        connection.execute_batch("PRAGMA foreign_keys = ON")?;
        schema::migrate(&mut connection, &OpenBusyRetry::new())?;
        Ok(Self {
            connection,
            path: None,
        })
    }

    /// The file path, or `None` for an in-memory store.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The applied `PRAGMA user_version`.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot read the pragma.
    pub fn schema_version(&self) -> Result<u32> {
        schema::schema_version(&self.connection)
    }

    /// Place sessions and folders in the tree, all or none: each goes into its
    /// folder at its position, stamped `updated_at`. A folder cannot be placed
    /// inside itself or its own subfolders.
    ///
    /// # Errors
    /// Returns an error if SQLite rejects the operation or the result would
    /// put a folder inside itself.
    pub fn arrange(&self, placements: &[crate::Placement], updated_at: i64) -> Result<()> {
        crate::repository::arrange_placements(&self.connection, placements, updated_at)
    }

    /// Access application settings.
    #[must_use]
    pub fn settings(&self) -> SettingRepository<'_> {
        SettingRepository::new(&self.connection)
    }

    /// Access saved-session folders.
    #[must_use]
    pub fn folders(&self) -> FolderRepository<'_> {
        FolderRepository::new(&self.connection)
    }

    /// Access saved sessions.
    #[must_use]
    pub fn saved_sessions(&self) -> SavedSessionRepository<'_> {
        SavedSessionRepository::new(&self.connection)
    }

    /// Access non-secret credential-profile metadata.
    #[must_use]
    pub fn credential_profiles(&self) -> CredentialProfileRepository<'_> {
        CredentialProfileRepository::new(&self.connection)
    }

    /// Access SSH jump hosts.
    #[must_use]
    pub fn jump_hosts(&self) -> JumpHostRepository<'_> {
        JumpHostRepository::new(&self.connection)
    }

    /// Access port-forward definitions.
    #[must_use]
    pub fn tunnels(&self) -> TunnelRepository<'_> {
        TunnelRepository::new(&self.connection)
    }

    /// Access trusted SSH host keys.
    #[must_use]
    pub fn host_keys(&self) -> HostKeyRepository<'_> {
        HostKeyRepository::new(&self.connection)
    }

    /// Access the singleton encrypted vault metadata envelope.
    #[must_use]
    pub fn vault_meta(&self) -> VaultMetaRepository<'_> {
        VaultMetaRepository::new(&self.connection)
    }

    /// Access opaque encrypted vault records.
    #[must_use]
    pub fn vault_records(&self) -> VaultRecordRepository<'_> {
        VaultRecordRepository::new(&self.connection)
    }

    /// Run `operation` against the vault repositories inside one immediate
    /// transaction. It commits when the closure returns `Ok` and rolls back,
    /// leaving every row unchanged, when it returns `Err` or panics.
    ///
    /// # Errors
    /// Returns the closure's error, or a [`StoreError`] converted into `E` if the
    /// transaction cannot begin or commit.
    pub fn vault_transaction<T, E: From<StoreError>>(
        &mut self,
        operation: impl FnOnce(
            VaultMetaRepository<'_>,
            VaultRecordRepository<'_>,
        ) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let value = operation(
            VaultMetaRepository::new(&transaction),
            VaultRecordRepository::new(&transaction),
        )?;
        transaction.commit().map_err(StoreError::from)?;
        Ok(value)
    }

    /// Access sanitized clipboard-history entries.
    #[must_use]
    pub fn clips(&self) -> ClipRepository<'_> {
        ClipRepository::new(&self.connection)
    }

    /// Access recording metadata; recording bytes remain in files.
    #[must_use]
    pub fn recordings(&self) -> RecordingRepository<'_> {
        RecordingRepository::new(&self.connection)
    }

    /// Access terminal-output highlighting rules.
    #[must_use]
    pub fn highlight_rules(&self) -> HighlightRuleRepository<'_> {
        HighlightRuleRepository::new(&self.connection)
    }

    /// Access terminal colour themes.
    #[must_use]
    pub fn terminal_themes(&self) -> TerminalThemeRepository<'_> {
        TerminalThemeRepository::new(&self.connection)
    }

    /// Access non-secret controller sign-in profiles.
    #[must_use]
    pub fn controller_profiles(&self) -> ControllerProfileRepository<'_> {
        ControllerProfileRepository::new(&self.connection)
    }

    /// Access the application state kept between runs.
    #[must_use]
    pub fn app_state(&self) -> AppStateRepository<'_> {
        AppStateRepository::new(&self.connection)
    }

    /// Access global mapped keys.
    #[must_use]
    pub fn mapped_keys(&self) -> MappedKeyRepository<'_> {
        MappedKeyRepository::new(&self.connection)
    }

    /// Access paste presets.
    #[must_use]
    pub fn paste_presets(&self) -> PastePresetRepository<'_> {
        PastePresetRepository::new(&self.connection)
    }

    /// Access the assistant's providers, conversations, quick prompts, profile and prompt overrides.
    #[must_use]
    pub fn ai(&self) -> AiRepository<'_> {
        AiRepository::new(&self.connection)
    }

    /// Access saved text snippets.
    #[must_use]
    pub fn snippets(&self) -> SnippetRepository<'_> {
        SnippetRepository::new(&self.connection)
    }

    /// Access saved native-window layouts.
    #[must_use]
    pub fn window_layouts(&self) -> WindowLayoutRepository<'_> {
        WindowLayoutRepository::new(&self.connection)
    }
}

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const OPEN_BUSY_TIMEOUT: Duration = Duration::from_secs(30);
const OPEN_STATEMENT_BUSY_TIMEOUT: Duration = Duration::from_millis(1);
const BUSY_RETRY_DELAY: Duration = Duration::from_millis(10);

pub(crate) struct OpenBusyRetry {
    started: Instant,
}

impl OpenBusyRetry {
    pub(crate) fn new() -> Self {
        Self {
            started: Instant::now(),
        }
    }

    pub(crate) fn run<T>(&self, mut operation: impl FnMut() -> Result<T>) -> Result<T> {
        loop {
            match operation() {
                Err(error) if is_database_busy(&error) => {
                    // SQLite skips its busy handler when invoking it could deadlock
                    // (https://www.sqlite.org/c3ref/busy_handler.html). Retry those
                    // errors, and ordinary short handler timeouts, from one budget
                    // shared by every statement in the open sequence.
                    let remaining = OPEN_BUSY_TIMEOUT.saturating_sub(self.started.elapsed());
                    if remaining.is_zero() {
                        return Err(error);
                    }
                    std::thread::sleep(BUSY_RETRY_DELAY.min(remaining));
                }
                result => return result,
            }
        }
    }
}

fn configure_file_connection(connection: &Connection, retry: &OpenBusyRetry) -> Result<()> {
    // Keep each SQLite handler wait short so the shared retry budget bounds the
    // whole open. One final in-flight statement can add at most 1 ms to the 30 s
    // budget, excluding time spent descheduled. Successful opens restore the
    // ordinary 5 s handler for subsequent repository operations.
    connection.busy_timeout(OPEN_STATEMENT_BUSY_TIMEOUT)?;
    retry.run(|| {
        connection
            .execute_batch("PRAGMA foreign_keys = ON")
            .map_err(StoreError::from)
    })?;

    let mode = journal_mode(connection, retry, "PRAGMA journal_mode")?;
    if !mode.eq_ignore_ascii_case("wal") {
        let mode = journal_mode(connection, retry, "PRAGMA journal_mode = WAL")?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(rusqlite::Error::InvalidQuery.into());
        }
    }
    Ok(())
}

fn journal_mode(connection: &Connection, retry: &OpenBusyRetry, statement: &str) -> Result<String> {
    retry.run(|| {
        connection
            .query_row(statement, [], |row| row.get::<_, String>(0))
            .map_err(StoreError::from)
    })
}

fn is_database_busy(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(sqlite_error, _))
            if sqlite_error.code == rusqlite::ErrorCode::DatabaseBusy
    )
}

fn prepare_database_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path).map_err(|error| io(path, error))?;
    private_file_permissions!(path);
    Ok(())
}

#[cfg(unix)]
fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

#[cfg(unix)]
fn set_private_file_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io(path, error)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn vault_transaction_commits_on_ok_and_rolls_back_on_err() {
        let mut store = Store::open_in_memory().unwrap();
        let committed: std::result::Result<(), StoreError> = store
            .vault_transaction(|meta, _| meta.create(&crate::NewVaultMeta { envelope: vec![1] }));
        committed.unwrap();
        let rolled_back: std::result::Result<(), StoreError> =
            store.vault_transaction(|meta, _| {
                meta.update(crate::VaultMetaPatch {
                    envelope: crate::RequiredPatch::Set(vec![2]),
                })?;
                Err(StoreError::MissingEnvironment { variable: "x" })
            });
        assert!(rolled_back.is_err());
        assert_eq!(store.vault_meta().get().unwrap().unwrap().envelope, vec![1]);
    }

    #[test]
    fn every_file_connection_uses_wal_and_foreign_keys() {
        let temp = TempDir::new();
        let path = temp.path().join("store.db");
        for _ in 0..2 {
            let store = Store::open(&path).unwrap();
            let journal_mode: String = store
                .connection
                .query_row("PRAGMA journal_mode", [], |row| row.get(0))
                .unwrap();
            let foreign_keys: i64 = store
                .connection
                .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
                .unwrap();
            assert_eq!(journal_mode, "wal");
            assert_eq!(foreign_keys, 1);

            let error = store
                .connection
                .execute(
                    "INSERT INTO saved_sessions \
                     (id, name, folder_id, position, protocol, scrollback_lines, \
                      auto_reconnect, created_at, updated_at) \
                     VALUES ('s', 'Session', 'missing', 0, 'ssh', 1000, 0, 1, 1)",
                    [],
                )
                .unwrap_err();
            assert!(matches!(
                error,
                rusqlite::Error::SqliteFailure(_, Some(message))
                    if message.contains("FOREIGN KEY")
            ));
        }
    }

    #[test]
    fn a_second_open_of_the_same_new_file_succeeds() {
        let temp = TempDir::new();
        let path = temp.path().join("store.db");
        let first = Store::open(&path).unwrap();
        let second = Store::open(&path).unwrap();
        assert_eq!(first.schema_version().unwrap(), crate::SCHEMA_VERSION);
        assert_eq!(second.schema_version().unwrap(), crate::SCHEMA_VERSION);
    }

    #[test]
    fn concurrent_opens_of_one_new_file_both_succeed() {
        let temp = TempDir::new();
        let path = temp.path().join("store.db");
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                let path = &path;
                let barrier = &barrier;
                handles.push(scope.spawn(move || {
                    barrier.wait();
                    Store::open(path)
                }));
            }
            for handle in handles {
                let store = handle.join().unwrap().unwrap();
                assert_eq!(store.schema_version().unwrap(), crate::SCHEMA_VERSION);
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn database_and_sidecars_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let temp = TempDir::new();
        let path = temp.path().join("store.db");
        let store = Store::open(&path).unwrap();
        for file in [&path, &sidecar(&path, "-wal"), &sidecar(&path, "-shm")] {
            let metadata = std::fs::metadata(file).unwrap();
            assert_eq!(
                metadata.permissions().mode() & 0o777,
                0o600,
                "{}",
                file.display()
            );
        }
        drop(store);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let reopened = Store::open(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(reopened);
    }

    #[test]
    fn data_dir_creates_the_layout_and_opens_a_store() {
        let temp = TempDir::new();
        let data = crate::DataDir::new(temp.path().join("data"));
        let store = data.open_store().unwrap();
        assert_eq!(store.schema_version().unwrap(), crate::SCHEMA_VERSION);
        for path in [
            data.root(),
            &data.recordings_dir(),
            &data.logs_dir(),
            &data.profiles_dir(),
        ] {
            assert!(path.is_dir());
        }
    }
}
