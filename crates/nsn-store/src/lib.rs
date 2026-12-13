//! SQLite schema, versioned migrations, and application repositories.
//!
//! Records use caller-supplied string identifiers and Unix-style `i64`
//! timestamps. JSON stored in settings, theme definitions, and window layouts is
//! opaque to this crate; validation and serialization belong to their consumers.
//! Vault envelopes are opaque encrypted bytes and are never interpreted here.

#![forbid(unsafe_code)]

mod error;
mod old_terminal;
mod patch;
mod paths;
mod repository;
mod schema;
mod store;
mod transfer;

pub use error::{Result, StoreError};
pub use old_terminal::{
    OldBlob, OldDatabase, OldFolder, OldHighlight, OldJumpHost, OldMappedKey, OldProfile,
    OldSession, OldSnippet, OldTunnel, find_terminal_database, read_terminal_database,
    terminal_data_dir,
};
pub use patch::{Patch, RequiredPatch};
pub use paths::{DataDir, DataDirEnv, Platform};
pub use repository::*;
pub use schema::SCHEMA_VERSION;
pub use store::Store;
pub use transfer::{
    RECENTS_SETTING_KEY, Swap, check_database_file, has_staged, stage_empty, stage_import,
    staged_path, swap_in_staged,
};

#[cfg(test)]
mod test_support {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

    pub(crate) struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        pub(crate) fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "nsn-store-test-{}-{nonce}-{sequence}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self { path }
        }

        pub(crate) fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}
