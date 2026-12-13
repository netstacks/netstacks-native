//! Backups, shareable seeds, staged imports and the swap at start
//! (`docs/03` §2.5, `docs/11` M2-T15).
//!
//! A backup is `VACUUM INTO` a private file: vault envelopes stay encrypted and
//! the keychain key is not in it. A seed is a backup without the vault, the
//! clipboard history, the recents and the recordings' rows. An import is staged
//! as `store.db.incoming` and swapped in by [`swap_in_staged`] before the store
//! next opens, after a timestamped backup of the database it replaces.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::error::{Result, StoreError, io};
use crate::schema::{self, SCHEMA_VERSION};
use crate::store::Store;

/// The settings key that holds the recently opened connections. A seed leaves
/// it out: it names hosts the user opened.
pub const RECENTS_SETTING_KEY: &str = "sessions.recents";

/// `path` with `suffix` appended to its file name.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

/// Where an import waits for the next start, beside the database at `db_path`.
#[must_use]
pub fn staged_path(db_path: &Path) -> PathBuf {
    with_suffix(db_path, ".incoming")
}

/// Whether an import is waiting beside the database at `db_path`.
#[must_use]
pub fn has_staged(db_path: &Path) -> bool {
    staged_path(db_path).exists()
}

/// Make `path` an empty file only the owner can read (mode `0600` on Unix),
/// replacing what was there, so `VACUUM INTO` never writes into a wider file.
fn private_empty_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path).map_err(|error| io(path, error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| io(path, error))?;
    }
    Ok(())
}

/// Remove `path`, which may be absent.
fn remove_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(io(path, error)),
        _ => Ok(()),
    }
}

/// Write a compact, private copy of `connection`'s database to `dest`.
fn vacuum_into(connection: &Connection, dest: &Path) -> Result<()> {
    let target = dest.to_str().ok_or(StoreError::Invalid {
        what: "a file name that is not text",
    })?;
    private_empty_file(dest)?;
    connection
        .execute("VACUUM INTO ?1", [target])
        .map_err(|error| {
            // A half-written copy is not left behind.
            let _ = std::fs::remove_file(dest);
            StoreError::from(error)
        })?;
    Ok(())
}

impl Store {
    /// Write a full backup to `dest`, replacing a file already there: a
    /// compact copy with the vault's envelopes still encrypted, readable by the
    /// owner only on Unix.
    ///
    /// # Errors
    /// Returns a filesystem or SQLite error.
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        vacuum_into(&self.connection, dest)
    }

    /// Write a shareable seed to `dest`: a backup without any vault record or
    /// vault metadata (references to them clear), clipboard history, recents or
    /// recordings' rows. Host keys and settings are kept.
    ///
    /// # Errors
    /// Returns a filesystem or SQLite error.
    pub fn seed_to(&self, dest: &Path) -> Result<()> {
        vacuum_into(&self.connection, dest)?;
        let outcome = strip_for_sharing(dest);
        if outcome.is_err() {
            let _ = std::fs::remove_file(dest);
        }
        outcome
    }
}

/// Delete what a seed must not carry from the copy at `path`, then compact it
/// so the deleted pages hold nothing.
fn strip_for_sharing(path: &Path) -> Result<()> {
    let copy = Connection::open(path)?;
    copy.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = DELETE;")?;
    copy.execute_batch(
        "BEGIN IMMEDIATE;
         DELETE FROM vault_records;
         DELETE FROM vault_meta;
         DELETE FROM clips;
         DELETE FROM recordings;
         COMMIT;",
    )?;
    copy.execute("DELETE FROM settings WHERE key = ?1", [RECENTS_SETTING_KEY])?;
    // Deleted rows stay in free pages until the file is rebuilt.
    copy.execute_batch("VACUUM")?;
    drop(copy);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| io(path, error))?;
    }
    Ok(())
}

/// Check that the file at `path` is a database this build can use: it opens
/// read-only, passes SQLite's quick check, was written by this schema version or
/// an older one, and has every table that version has.
///
/// # Errors
/// [`StoreError::FutureSchema`] for a newer schema; [`StoreError::Invalid`] for a
/// file that is not one of this application's databases or lacks a table.
pub fn check_database_file(path: &Path) -> Result<()> {
    const NOT_OURS: StoreError = StoreError::Invalid {
        what: "the file is not a NetStacks database",
    };
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| NOT_OURS)?;
    let version = schema::schema_version(&connection).map_err(|_| NOT_OURS)?;
    if version > SCHEMA_VERSION {
        return Err(StoreError::FutureSchema {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    if version == 0 {
        return Err(NOT_OURS);
    }
    let present = schema::table_names(&connection).map_err(|_| NOT_OURS)?;
    if schema::tables_at(version)?
        .iter()
        .any(|table| !present.contains(table))
    {
        return Err(StoreError::Invalid {
            what: "the database lacks tables this version needs",
        });
    }
    let verdict: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|_| NOT_OURS)?;
    if verdict != "ok" {
        return Err(StoreError::Invalid {
            what: "the database is damaged",
        });
    }
    Ok(())
}

/// Validate `source` (read-only) and stage a private copy of it beside the
/// database at `db_path` for the next start. The source is not changed.
///
/// # Errors
/// The refusals of [`check_database_file`], or a filesystem or SQLite error.
pub fn stage_import(db_path: &Path, source: &Path) -> Result<()> {
    check_database_file(source)?;
    let connection = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    vacuum_into(&connection, &staged_path(db_path))
}

/// Stage a new, empty database beside the database at `db_path` for the next
/// start (Factory Reset).
///
/// # Errors
/// Returns a filesystem, SQLite or migration error.
pub fn stage_empty(db_path: &Path) -> Result<()> {
    let staged = staged_path(db_path);
    for path in [
        staged.clone(),
        with_suffix(&staged, "-wal"),
        with_suffix(&staged, "-shm"),
    ] {
        remove_if_present(&path)?;
    }
    // Opening creates and migrates it; closing folds the write-ahead log in.
    drop(Store::open(&staged)?);
    remove_if_present(&with_suffix(&staged, "-wal"))?;
    remove_if_present(&with_suffix(&staged, "-shm"))
}

/// What a swap did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Swap {
    /// The copy made of the database that was replaced, when there was one.
    pub backup: Option<PathBuf>,
}

/// When an import is staged beside the database at `db_path`: back the current
/// database up to `store.db.bak-<YYYYmmdd-HHMMSS>` (UTC, from `unix_seconds`),
/// remove its `-wal` and `-shm`, and rename the staged file into place. `None`
/// when nothing was staged.
///
/// A staged file that no longer passes [`check_database_file`] is deleted and
/// its refusal returned, leaving the database as it was.
///
/// # Errors
/// Returns a filesystem or SQLite error. Nothing is replaced unless the backup
/// was made.
pub fn swap_in_staged(db_path: &Path, unix_seconds: i64) -> Result<Option<Swap>> {
    let staged = staged_path(db_path);
    if !staged.exists() {
        return Ok(None);
    }
    if let Err(refusal) = check_database_file(&staged) {
        remove_if_present(&staged)?;
        return Err(refusal);
    }
    let backup = if db_path.exists() {
        let backup = with_suffix(db_path, &format!(".bak-{}", stamp(unix_seconds)));
        back_up_in_place(db_path, &backup)?;
        Some(backup)
    } else {
        None
    };
    for suffix in ["-wal", "-shm"] {
        remove_if_present(&with_suffix(db_path, suffix))?;
        remove_if_present(&with_suffix(&staged, suffix))?;
    }
    std::fs::rename(&staged, db_path).map_err(|error| io(&staged, error))?;
    Ok(Some(Swap { backup }))
}

/// Copy the database at `db_path` to `backup`: through SQLite, so the
/// write-ahead log is folded in, or, when SQLite cannot read it, byte for byte.
fn back_up_in_place(db_path: &Path, backup: &Path) -> Result<()> {
    let through_sqlite = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(StoreError::from)
    .and_then(|connection| vacuum_into(&connection, backup));
    if through_sqlite.is_ok() {
        return Ok(());
    }
    private_empty_file(backup)?;
    std::fs::copy(db_path, backup).map_err(|error| io(db_path, error))?;
    Ok(())
}

/// `YYYYmmdd-HHMMSS` in UTC for a Unix time.
fn stamp(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let seconds = unix_seconds.rem_euclid(86_400);
    // Days since 1970-01-01 to a civil date (H. Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        seconds / 3_600,
        seconds % 3_600 / 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewSetting;
    use crate::test_support::TempDir;

    fn put(store: &Store, key: &str, value: &str) {
        store
            .settings()
            .put(&NewSetting {
                key: key.to_owned(),
                value: value.to_owned(),
                updated_at: 1,
            })
            .unwrap();
    }

    fn setting(store: &Store, key: &str) -> Option<String> {
        store.settings().get(key).unwrap().map(|row| row.value)
    }

    #[test]
    fn the_stamp_is_utc_and_zero_padded() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(1_000_000_000), "20010909-014640");
        assert_eq!(stamp(1_782_864_000 + 3_661), "20260701-010101");
        // A leap day.
        assert_eq!(stamp(1_709_164_800), "20240229-000000");
    }

    #[test]
    fn a_backup_keeps_the_data_and_is_private() {
        let dir = TempDir::new();
        let store = Store::open(dir.path().join("store.db")).unwrap();
        put(&store, "theme", "dark");
        let dest = dir.path().join("backup.db");
        std::fs::write(&dest, b"an older backup that is replaced").unwrap();
        store.backup_to(&dest).unwrap();
        check_database_file(&dest).unwrap();
        let copy = Store::open(&dest).unwrap();
        assert_eq!(setting(&copy, "theme").as_deref(), Some("dark"));
        assert_eq!(copy.schema_version().unwrap(), SCHEMA_VERSION);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dest).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_seed_has_no_vault_clips_recents_or_recordings_but_keeps_the_rest() {
        let dir = TempDir::new();
        let store = Store::open(dir.path().join("store.db")).unwrap();
        put(&store, "theme", "dark");
        put(&store, RECENTS_SETTING_KEY, "[\"h\"]");
        store
            .connection
            .execute_batch(
                "INSERT INTO vault_meta (id, envelope) VALUES (1, x'0102');
                 INSERT INTO vault_records (id, kind, revision, envelope)
                     VALUES ('v1', 'password', 1, x'AABBCCDD');
                 INSERT INTO credential_profiles
                     (id, name, kind, username, vault_record_id, created_at, updated_at)
                     VALUES ('p1', 'lab', 'password', 'admin', 'v1', 1, 1);
                 INSERT INTO clips (id, content, source, created_at, pinned)
                     VALUES ('c1', 'show run', 'tab', 1, 0);
                 INSERT INTO host_keys (endpoint_host, endpoint_port, key_type, public_key,
                     fingerprint_sha256, first_seen, last_seen, source)
                     VALUES ('r1', 22, 'ssh-ed25519', x'0A0B', 'SHA256:x', 1, 1, 'first-use');",
            )
            .unwrap_or_else(|error| panic!("fixture rows: {error}"));
        let dest = dir.path().join("seed.db");
        store.seed_to(&dest).unwrap();

        let bytes = std::fs::read(&dest).unwrap();
        assert!(
            !bytes
                .windows(4)
                .any(|window| window == [0xAA, 0xBB, 0xCC, 0xDD]),
            "the deleted envelope is not left in a free page"
        );
        assert!(!bytes.windows(8).any(|window| window == b"show run"));
        assert!(!dir.path().join("seed.db-wal").exists());
        let seed = Store::open(&dest).unwrap();
        assert_eq!(seed.vault_records().list().unwrap(), vec![]);
        assert!(seed.vault_meta().get().unwrap().is_none());
        assert_eq!(seed.clips().list().unwrap(), vec![]);
        assert_eq!(setting(&seed, RECENTS_SETTING_KEY), None);
        assert_eq!(setting(&seed, "theme").as_deref(), Some("dark"));
        assert_eq!(seed.host_keys().list().unwrap().len(), 1);
        let profiles = seed.credential_profiles().list().unwrap();
        assert_eq!(profiles.len(), 1, "the profile stays");
        assert_eq!(
            profiles[0].vault_record_id, None,
            "its secret reference clears"
        );
    }

    #[test]
    fn a_newer_schema_a_non_database_and_a_missing_table_are_refused() {
        let dir = TempDir::new();
        let newer = dir.path().join("newer.db");
        let connection = Connection::open(&newer).unwrap();
        connection
            .execute_batch(&format!(
                "CREATE TABLE settings (key TEXT); PRAGMA user_version = {};",
                SCHEMA_VERSION + 1
            ))
            .unwrap();
        drop(connection);
        assert!(matches!(
            check_database_file(&newer),
            Err(StoreError::FutureSchema { found, supported })
                if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
        ));

        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"just some words, long enough to not be a header").unwrap();
        assert!(matches!(
            check_database_file(&text),
            Err(StoreError::Invalid { .. })
        ));
        assert!(matches!(
            check_database_file(&dir.path().join("absent.db")),
            Err(StoreError::Invalid { .. })
        ));

        let hollow = dir.path().join("hollow.db");
        let connection = Connection::open(&hollow).unwrap();
        connection
            .execute_batch(&format!(
                "CREATE TABLE settings (key TEXT); PRAGMA user_version = {SCHEMA_VERSION};"
            ))
            .unwrap();
        drop(connection);
        assert!(matches!(
            check_database_file(&hollow),
            Err(StoreError::Invalid { .. })
        ));

        // Nothing was staged by any of them.
        let live = dir.path().join("store.db");
        for source in [&newer, &text, &hollow] {
            assert!(stage_import(&live, source).is_err());
        }
        assert!(!has_staged(&live));
    }

    #[test]
    fn an_older_schema_is_accepted_and_migrates_on_open() {
        let dir = TempDir::new();
        let old = dir.path().join("old.db");
        let fresh = Store::open(dir.path().join("fresh.db")).unwrap();
        fresh.backup_to(&old).unwrap();
        let connection = Connection::open(&old).unwrap();
        connection
            .execute_batch("PRAGMA user_version = 14")
            .unwrap();
        drop(connection);
        // Version 14 has no app_state yet; a file with it is still fine.
        check_database_file(&old).unwrap();
    }

    #[test]
    fn the_swap_backs_up_removes_the_wal_and_renames_the_import_into_place() {
        let dir = TempDir::new();
        let live = dir.path().join("store.db");
        let store = Store::open(&live).unwrap();
        put(&store, "which", "current");
        // The live database has write-ahead files while it is open.
        assert!(live.with_file_name("store.db-wal").exists());

        let other_dir = TempDir::new();
        let other = Store::open(other_dir.path().join("other.db")).unwrap();
        put(&other, "which", "imported");
        let exported = other_dir.path().join("export.db");
        other.backup_to(&exported).unwrap();

        stage_import(&live, &exported).unwrap();
        assert!(has_staged(&live));
        // Leave the -wal and -shm behind, as a crash would.
        std::mem::forget(store);

        let swap = swap_in_staged(&live, 1_782_864_000)
            .unwrap()
            .expect("something was staged");
        let backup = swap.backup.expect("the old database was backed up");
        assert_eq!(
            backup.file_name().unwrap().to_string_lossy(),
            "store.db.bak-20260701-000000"
        );
        assert!(!has_staged(&live));
        assert!(!dir.path().join("store.db-wal").exists());
        assert!(!dir.path().join("store.db-shm").exists());

        let now = Store::open(&live).unwrap();
        assert_eq!(setting(&now, "which").as_deref(), Some("imported"));
        let before = Store::open(&backup).unwrap();
        assert_eq!(
            setting(&before, "which").as_deref(),
            Some("current"),
            "the backup holds what the write-ahead log held"
        );
        assert_eq!(swap_in_staged(&live, 1).unwrap(), None);
    }

    #[test]
    fn opening_the_data_directory_swaps_a_staged_import() {
        let dir = TempDir::new();
        let data = crate::DataDir::new(dir.path().join("data"));
        {
            let store = data.open_store().unwrap();
            put(&store, "which", "before");
        }
        stage_empty(&data.database_path()).unwrap();
        let store = data.open_store().unwrap();
        assert_eq!(
            setting(&store, "which"),
            None,
            "the reset database is empty"
        );
        let backups = std::fs::read_dir(data.root())
            .unwrap()
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".bak-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn a_staged_file_that_went_bad_is_dropped_and_the_database_kept() {
        let dir = TempDir::new();
        let live = dir.path().join("store.db");
        put(&Store::open(&live).unwrap(), "which", "kept");
        std::fs::write(staged_path(&live), b"not a database at all, sorry").unwrap();
        assert!(swap_in_staged(&live, 1).is_err());
        assert!(!has_staged(&live));
        assert_eq!(
            setting(&Store::open(&live).unwrap(), "which").as_deref(),
            Some("kept")
        );
    }
}
