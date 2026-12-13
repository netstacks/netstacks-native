//! Import from `NetStacks Terminal`, the old application (`docs/11` M2-T17).
//!
//! `nsn_store::read_terminal_database` copies the old database and reads the
//! copy; `nsn_vault::OldVault` decrypts its blobs on the blocking pool; the
//! secrets go straight into the new vault. See `apply.rs` for the mapping.

mod apply;
mod apply_rest;
mod map;
mod secrets;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use nsn_backend::{
    ImportItem, NetStacksImport, NetStacksPreview, OLD_KEYBINDING_ACTIONS, SessionCatalog,
    SettingsStore,
};
use nsn_core::{BackendError, Secret};
use nsn_store::{DataDirEnv, OldDatabase, Platform};
use nsn_vault::{OldVault, OldVaultError, Vault};

use crate::catalog::LocalCatalog;
use crate::db::Db;
use crate::host_keys::LocalHostKeys;
use crate::settings::LocalSettings;

/// The setting that remembers a declined first-run offer.
const DECLINED_KEY: &str = "import.netstacks_declined";

/// The largest `known_hosts` file read, in bytes.
const MAX_KNOWN_HOSTS: u64 = 16 * 1024 * 1024;

/// Where the old app keeps its files, and where the copy of its database goes.
/// Tests give it a fake data directory and home.
#[derive(Clone, Debug)]
pub struct ImportPlaces {
    /// The operating system's data-directory rules.
    pub platform: Platform,
    /// The environment the old app's folder and `~/.ssh` come from.
    pub environment: DataDirEnv,
    /// The value of `NETSTACKS_DB_PATH`.
    pub database_override: Option<PathBuf>,
    /// The folder the private copy of the database is made in: this app's
    /// own data directory.
    pub scratch: PathBuf,
}

impl ImportPlaces {
    /// The places of this process and operating system, with copies made in
    /// `scratch`.
    #[must_use]
    pub fn current(scratch: PathBuf) -> Self {
        let platform = if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        };
        Self {
            platform,
            environment: DataDirEnv::current(),
            database_override: std::env::var_os("NETSTACKS_DB_PATH").map(PathBuf::from),
            scratch,
        }
    }

    fn known_hosts(&self) -> Option<PathBuf> {
        self.environment
            .home
            .as_ref()
            .map(|home| home.join(".ssh/known_hosts"))
    }
}

/// The import over the shared store, vault, catalogue, settings and host keys.
#[derive(Clone)]
pub(crate) struct LocalNetStacksImport {
    db: Db,
    vault: Vault,
    catalog: LocalCatalog,
    settings: LocalSettings,
    host_keys: LocalHostKeys,
    places: ImportPlaces,
}

impl LocalNetStacksImport {
    pub(crate) fn new(
        db: Db,
        vault: Vault,
        catalog: LocalCatalog,
        settings: LocalSettings,
        host_keys: LocalHostKeys,
        places: ImportPlaces,
    ) -> Self {
        Self {
            db,
            vault,
            catalog,
            settings,
            host_keys,
            places,
        }
    }

    pub(crate) fn set_places(&mut self, places: ImportPlaces) {
        self.places = places;
    }

    /// Copy and read the database at `source`, and check `password` against its
    /// vault. Argon2 runs here, on the blocking pool.
    async fn open(
        &self,
        source: PathBuf,
        password: Secret<String>,
    ) -> Result<(OldDatabase, OldVault), BackendError> {
        let scratch = self.places.scratch.clone();
        tokio::task::spawn_blocking(move || {
            let shown = source.display().to_string();
            let database = nsn_store::read_terminal_database(&source, &scratch)
                .map_err(|_| unreadable(&shown))?;
            let mut old = OldVault::new(&password);
            if let Some(verification) = &database.verification {
                old.verify(verification).map_err(|error| match error {
                    OldVaultError::PasswordWrong => BackendError::InvalidInput {
                        field: nsn_backend::OLD_PASSWORD_FIELD.to_owned(),
                    },
                    OldVaultError::Malformed | OldVaultError::Undecryptable => unreadable(&shown),
                })?;
            }
            Ok((database, old))
        })
        .await
        .map_err(|_| BackendError::OperationFailed {
            operation: "reading the old database".to_owned(),
            correlation_id: crate::db::correlation_id(),
            acted: nsn_core::Acted::Nothing,
        })?
    }

    /// The identifiers that exist in this application's store.
    async fn existing(&self) -> Result<Existing, BackendError> {
        self.db
            .run("reading what exists", |store| {
                Ok(Existing {
                    folders: store
                        .folders()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                    profiles: store
                        .credential_profiles()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                    jump_hosts: store
                        .jump_hosts()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                    sessions: store
                        .saved_sessions()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                    tunnels: store
                        .tunnels()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                    snippets: store
                        .snippets()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                    highlights: store
                        .highlight_rules()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                    mapped_keys: store
                        .mapped_keys()
                        .list()?
                        .into_iter()
                        .map(|row| row.id)
                        .collect(),
                })
            })
            .await
    }

    /// The keys the old app wrote to `~/.ssh/known_hosts`. The file is only read.
    async fn old_host_keys(&self) -> nsn_import::KnownHosts {
        let Some(path) = self.places.known_hosts() else {
            return nsn_import::KnownHosts::default();
        };
        tokio::task::spawn_blocking(move || {
            let small = std::fs::metadata(&path).is_ok_and(|meta| meta.len() <= MAX_KNOWN_HOSTS);
            let text = if small {
                std::fs::read_to_string(&path).unwrap_or_default()
            } else {
                String::new()
            };
            nsn_import::parse_old_app_known_hosts(&text)
        })
        .await
        .unwrap_or_default()
    }

    /// The old shortcuts that have a counterpart here, by action id: the old
    /// action's `{mac, windows}` spellings.
    pub(super) fn shortcuts(database: &OldDatabase) -> Vec<(&'static str, String, String)> {
        Self::split_shortcuts(database).0
    }

    /// The old shortcuts that have a counterpart here and may be written, and
    /// one warning for each that is left out on purpose: a rebinding of an
    /// action whose chord must stay (Settings keeps `Ctrl+,` so it can always
    /// be reached), and a chord an earlier imported action already takes on
    /// the same keyboard.
    pub(super) fn split_shortcuts(
        database: &OldDatabase,
    ) -> (Vec<(&'static str, String, String)>, Vec<String>) {
        let Some(json) = database
            .settings
            .iter()
            .find(|(key, _)| key == "keybindings")
            .and_then(|(_, value)| serde_json::from_str::<serde_json::Value>(value).ok())
        else {
            return (Vec::new(), Vec::new());
        };
        let mut kept: Vec<(&'static str, String, String)> = Vec::new();
        let mut warnings = Vec::new();
        for (old, action) in OLD_KEYBINDING_ACTIONS {
            let Some(entry) = json.get(old) else {
                continue;
            };
            let (Some(mac), Some(windows)) = (
                entry.get("mac").and_then(serde_json::Value::as_str),
                entry.get("windows").and_then(serde_json::Value::as_str),
            ) else {
                continue;
            };
            if KEPT_CHORD_ACTIONS.contains(&action) {
                warnings.push(format!(
                    "The shortcut for {action} was not imported: this app keeps its own so that {action} can always be reached"
                ));
                continue;
            }
            let taken = kept.iter().find(|(_, other_mac, other_windows)| {
                same_chord(other_mac, mac) || same_chord(other_windows, windows)
            });
            if let Some((other, _, _)) = taken {
                warnings.push(format!(
                    "The shortcut for {action} was not imported: {mac} / {windows} is already {other}'s"
                ));
                continue;
            }
            kept.push((action, mac.to_owned(), windows.to_owned()));
        }
        (kept, warnings)
    }
}

/// The actions whose chord an import never changes.
const KEPT_CHORD_ACTIONS: [&str; 1] = ["OpenSettings"];

/// Whether two old binding spellings are one chord.
fn same_chord(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The identifiers that exist in the store, by table.
#[derive(Default)]
pub(super) struct Existing {
    pub(super) folders: HashSet<String>,
    pub(super) profiles: HashSet<String>,
    pub(super) jump_hosts: HashSet<String>,
    pub(super) sessions: HashSet<String>,
    pub(super) tunnels: HashSet<String>,
    pub(super) snippets: HashSet<String>,
    pub(super) highlights: HashSet<String>,
    pub(super) mapped_keys: HashSet<String>,
}

fn unreadable(path: &str) -> BackendError {
    BackendError::FileRefused {
        operation: "read".to_owned(),
        path: path.to_owned(),
        reason: "it is not a NetStacks Terminal database that can be read".to_owned(),
    }
}

/// What an import leaves out, one line each, for what `database` holds.
fn not_imported(database: &OldDatabase, shortcuts: usize) -> Vec<String> {
    let mut lines = vec![
        "Settings the old app kept in its web view (its local storage), such as panel layout and custom themes, are not in its database and cannot be read".to_owned(),
        "Session colours and icons are dropped".to_owned(),
        "The CLI flavor sessions and profiles declared is dropped: this app has no such setting".to_owned(),
        "Documents, scripts, change records, topologies and the other areas this app does not have are not imported".to_owned(),
    ];
    if database.cert_auth {
        lines.push(
            "The SSH certificate sign-in state belongs to the controller and is not imported"
                .to_owned(),
        );
    }
    if database.recordings > 0 {
        lines.push(format!(
            "{} recording{} stay where {} are: the old files hold raw keystrokes, passwords included",
            database.recordings,
            if database.recordings == 1 { "" } else { "s" },
            if database.recordings == 1 { "it" } else { "they" },
        ));
    }
    let others: Vec<&str> = database
        .settings
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| *key != "keybindings")
        .collect();
    if !others.is_empty() {
        lines.push(format!(
            "{} other setting{} have no counterpart here: {}",
            others.len(),
            if others.len() == 1 { "" } else { "s" },
            others.join(", ")
        ));
    }
    let bindings = database
        .settings
        .iter()
        .find(|(key, _)| key == "keybindings")
        .and_then(|(_, value)| serde_json::from_str::<serde_json::Value>(value).ok())
        .and_then(|json| json.as_object().map(serde_json::Map::len))
        .unwrap_or(0);
    if bindings > shortcuts {
        lines.push(format!(
            "{} changed keyboard shortcut{} are for actions this app does not have or does not let you rebind, or for a key another action uses",
            bindings - shortcuts,
            if bindings - shortcuts == 1 { "" } else { "s" },
        ));
    }
    lines
}

/// How many forwards the sessions of `database` keep.
fn forward_count(database: &OldDatabase) -> usize {
    database
        .sessions
        .iter()
        .map(|session| map::forwards(session.port_forwards.as_deref()).len())
        .sum()
}

#[async_trait]
impl NetStacksImport for LocalNetStacksImport {
    async fn find_database(&self) -> Option<PathBuf> {
        let places = self.places.clone();
        tokio::task::spawn_blocking(move || {
            nsn_store::find_terminal_database(
                places.platform,
                &places.environment,
                places.database_override.as_deref(),
            )
        })
        .await
        .ok()
        .flatten()
    }

    async fn first_run_offer(&self) -> Result<Option<PathBuf>, BackendError> {
        if self.vault.status().await.is_ok_and(|status| status.exists) {
            return Ok(None);
        }
        let snapshot = self.catalog.list().await?;
        if !snapshot.sessions.is_empty() || !snapshot.folders.is_empty() {
            return Ok(None);
        }
        let declined = self.settings.with_prefix(DECLINED_KEY).await?;
        if !declined.is_empty() {
            return Ok(None);
        }
        Ok(self.find_database().await)
    }

    async fn decline_offer(&self) -> Result<(), BackendError> {
        self.settings.set(DECLINED_KEY, "true").await
    }

    async fn preview(
        &self,
        source: PathBuf,
        password: Secret<String>,
    ) -> Result<NetStacksPreview, BackendError> {
        let (database, _old) = self.open(source.clone(), password).await?;
        let existing = self.existing().await?;
        let session_folders = database
            .folders
            .iter()
            .filter(|folder| folder.scope == "session")
            .collect::<Vec<_>>();
        let shortcuts = Self::shortcuts(&database);
        let host_keys = self.old_host_keys().await.keys.len();
        let mut found = vec![
            (ImportItem::Folders, session_folders.len()),
            (ImportItem::CredentialProfiles, database.profiles.len()),
            (ImportItem::JumpHosts, database.jump_hosts.len()),
            (ImportItem::Sessions, database.sessions.len()),
            (
                ImportItem::Tunnels,
                database.tunnels.len() + forward_count(&database),
            ),
            (ImportItem::Snippets, database.snippets.len()),
            (ImportItem::HighlightRules, database.highlights.len()),
            (ImportItem::MappedKeys, database.mapped_keys.len()),
            (ImportItem::ApiKeys, database.api_keys.len()),
            (ImportItem::Shortcuts, shortcuts.len()),
            (ImportItem::HostKeys, host_keys),
        ];
        found.retain(|(_, count)| *count > 0);
        let here = |ids: &HashSet<String>, old: &mut dyn Iterator<Item = &str>| {
            old.filter(|id| ids.contains(*id)).count()
        };
        let existing_rows = here(
            &existing.folders,
            &mut session_folders.iter().map(|row| row.id.as_str()),
        ) + here(
            &existing.profiles,
            &mut database.profiles.iter().map(|row| row.id.as_str()),
        ) + here(
            &existing.jump_hosts,
            &mut database.jump_hosts.iter().map(|row| row.id.as_str()),
        ) + here(
            &existing.sessions,
            &mut database.sessions.iter().map(|row| row.id.as_str()),
        ) + here(
            &existing.tunnels,
            &mut database.tunnels.iter().map(|row| row.id.as_str()),
        ) + here(
            &existing.snippets,
            &mut database.snippets.iter().map(|row| row.id.as_str()),
        ) + here(
            &existing.highlights,
            &mut database.highlights.iter().map(|row| row.id.as_str()),
        ) + here(
            &existing.mapped_keys,
            &mut database.mapped_keys.iter().map(|row| row.id.as_str()),
        );
        Ok(NetStacksPreview {
            path: source,
            found,
            existing: existing_rows,
            not_imported: not_imported(&database, shortcuts.len()),
        })
    }

    async fn import(
        &self,
        source: PathBuf,
        password: Secret<String>,
    ) -> Result<nsn_backend::NetStacksReport, BackendError> {
        self.require_unlocked().await?;
        let (database, old) = self.open(source, password).await?;
        self.apply(database, old).await
    }
}

impl LocalNetStacksImport {
    /// Writing secrets needs an unlocked vault; say which way it is not.
    async fn require_unlocked(&self) -> Result<(), BackendError> {
        if self.vault.is_unlocked() {
            return Ok(());
        }
        match self.vault.status().await {
            Ok(status) if status.exists => Err(BackendError::VaultLocked),
            Ok(_) => Err(BackendError::NotFound {
                resource: "vault".to_owned(),
            }),
            Err(error) => Err(crate::db::vault_error(&error)),
        }
    }
}

/// The folder the private copy of the old database is made in: the data
/// directory beside the store, or the system temporary folder for an in-memory
/// store.
pub(crate) fn scratch_for(store_path: Option<&Path>) -> PathBuf {
    store_path
        .and_then(Path::parent)
        .map_or_else(std::env::temp_dir, Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_bindings(json: &str) -> OldDatabase {
        OldDatabase {
            settings: vec![("keybindings".to_owned(), json.to_owned())],
            ..OldDatabase::default()
        }
    }

    #[test]
    fn the_settings_chord_is_never_rebound_by_an_import() {
        let database = with_bindings(
            r#"{"settings":{"mac":"Cmd+.","windows":"Ctrl+."},"quickConnect":{"mac":"Cmd+Shift+K","windows":"Ctrl+Shift+K"}}"#,
        );
        let (kept, warnings) = LocalNetStacksImport::split_shortcuts(&database);
        assert_eq!(
            kept.iter()
                .map(|(action, _, _)| *action)
                .collect::<Vec<_>>(),
            ["QuickConnect"]
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("OpenSettings"), "{warnings:?}");
    }

    #[test]
    fn a_chord_an_earlier_imported_action_takes_is_left_out_and_reported() {
        let database = with_bindings(
            r#"{"newTerminal":{"mac":"Cmd+J","windows":"Ctrl+J"},"newSession":{"mac":"Cmd+K","windows":"ctrl+j"}}"#,
        );
        let (kept, warnings) = LocalNetStacksImport::split_shortcuts(&database);
        assert_eq!(
            kept.iter()
                .map(|(action, _, _)| *action)
                .collect::<Vec<_>>(),
            ["NewTab"]
        );
        assert!(warnings[0].contains("NewSession"), "{warnings:?}");
        assert!(warnings[0].contains("NewTab"), "{warnings:?}");
    }
}
