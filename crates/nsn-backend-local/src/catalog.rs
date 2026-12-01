//! Saved sessions, folders and recents over the store.

use async_trait::async_trait;
use nsn_backend::{RecentConnection, SessionCatalog, SessionCatalogSnapshot};
use nsn_core::{
    BackendError, CredentialProfile, Folder, FolderPatch, NewFolder, NewSavedSession, Patch,
    Placement, SavedSession, SavedSessionPatch, out_of_range_field,
};
use nsn_store::{NewSetting, NewTerminalTheme, SettingPatch, Store, StoreError};
use nsn_term::TerminalTheme;

use crate::db::{Db, correlation_id, now};

/// The settings key that holds recently opened connections, newest first.
const RECENTS_KEY: &str = "sessions.recents";
/// How many recents are kept.
const RECENTS_LIMIT: usize = 10;

/// One stored recent: a saved session or a direct SSH connection.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StoredRecent {
    Saved {
        id: String,
        at: i64,
    },
    Ssh {
        host: String,
        port: u16,
        user: Option<String>,
        credential: Option<String>,
        at: i64,
    },
}

impl StoredRecent {
    /// The entry's key: a saved session's id, or `ssh:user@host:port`.
    fn key(&self) -> String {
        match self {
            Self::Saved { id, .. } => id.clone(),
            Self::Ssh {
                host, port, user, ..
            } => format!("ssh:{}@{host}:{port}", user.as_deref().unwrap_or("")),
        }
    }

    /// Read one line; a line with no tab is a saved id from before times were kept.
    /// Anything unreadable is `None`.
    fn parse(line: &str) -> Option<Self> {
        if line.is_empty() {
            return None;
        }
        let fields = line.split('\t').collect::<Vec<_>>();
        let optional = |field: &str| (!field.is_empty()).then(|| field.to_owned());
        match fields.as_slice() {
            [id] => Some(Self::Saved {
                id: (*id).to_owned(),
                at: 0,
            }),
            ["saved", id, at] if !id.is_empty() => Some(Self::Saved {
                id: (*id).to_owned(),
                at: at.parse().ok()?,
            }),
            ["ssh", host, port, user, credential, at] if !host.is_empty() => Some(Self::Ssh {
                host: (*host).to_owned(),
                port: port.parse().ok()?,
                user: optional(user),
                credential: optional(credential),
                at: at.parse().ok()?,
            }),
            _ => None,
        }
    }

    fn format(&self) -> String {
        match self {
            Self::Saved { id, at } => format!("saved\t{id}\t{at}"),
            Self::Ssh {
                host,
                port,
                user,
                credential,
                at,
            } => format!(
                "ssh\t{host}\t{port}\t{}\t{}\t{at}",
                user.as_deref().unwrap_or(""),
                credential.as_deref().unwrap_or("")
            ),
        }
    }
}

/// Saved sessions, folders and recents in `store.db`.
#[derive(Clone)]
pub(crate) struct LocalCatalog {
    db: Db,
}

impl LocalCatalog {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }

    /// Move a saved session to the front of the recents. Called when one opens.
    pub(crate) async fn record_recent(&self, id: &str) -> Result<(), BackendError> {
        self.push_recent(StoredRecent::Saved {
            id: id.to_owned(),
            at: now(),
        })
        .await
    }

    /// Move a direct SSH connection to the front of the recents. Called when one opens.
    pub(crate) async fn record_recent_direct(
        &self,
        host: &str,
        port: u16,
        user: Option<&str>,
        credential: Option<&str>,
    ) -> Result<(), BackendError> {
        self.push_recent(StoredRecent::Ssh {
            host: host.to_owned(),
            port,
            user: user.map(str::to_owned),
            credential: credential.map(str::to_owned),
            at: now(),
        })
        .await
    }

    async fn push_recent(&self, recent: StoredRecent) -> Result<(), BackendError> {
        self.db
            .run("recording a recent connection", move |store| {
                let key = recent.key();
                let mut recents = read_recents(store)?;
                recents.retain(|stored| stored.key() != key);
                recents.insert(0, recent);
                recents.truncate(RECENTS_LIMIT);
                write_recents(store, &recents)
            })
            .await
    }
}

fn read_recents(store: &Store) -> Result<Vec<StoredRecent>, StoreError> {
    Ok(store
        .settings()
        .get(RECENTS_KEY)?
        .map_or_else(Vec::new, |setting| {
            setting
                .value
                .lines()
                .filter_map(StoredRecent::parse)
                .collect()
        }))
}

fn write_recents(store: &Store, recents: &[StoredRecent]) -> Result<(), StoreError> {
    let value = recents
        .iter()
        .map(StoredRecent::format)
        .collect::<Vec<_>>()
        .join("\n");
    let settings = store.settings();
    if settings.get(RECENTS_KEY)?.is_some() {
        settings.update(
            RECENTS_KEY,
            SettingPatch {
                value: nsn_store::RequiredPatch::Set(value),
            },
            now(),
        )?;
    } else {
        settings.create(&NewSetting {
            key: RECENTS_KEY.to_owned(),
            value,
            updated_at: now(),
        })?;
    }
    Ok(())
}

/// A stored recent as the snapshot shows it; a saved one whose session is gone is dropped.
fn recent_connection(
    stored: StoredRecent,
    sessions: &[SavedSession],
    profiles: &[CredentialProfile],
) -> Option<RecentConnection> {
    let key = stored.key();
    match stored {
        StoredRecent::Saved { id, at } => {
            let session = sessions.iter().find(|session| session.id == id)?;
            Some(RecentConnection {
                key,
                saved_session_id: Some(id),
                host: session.host.clone().unwrap_or_default(),
                port: u16::try_from(
                    session.effective_port(
                        session
                            .credential_profile_id
                            .as_deref()
                            .and_then(|id| profiles.iter().find(|profile| profile.id == id)),
                    ),
                )
                .unwrap_or(22),
                user: None,
                credential_profile_id: session.credential_profile_id.clone(),
                connected_at: at,
            })
        }
        StoredRecent::Ssh {
            host,
            port,
            user,
            credential,
            at,
        } => Some(RecentConnection {
            key,
            saved_session_id: None,
            host,
            port,
            user,
            credential_profile_id: credential,
            connected_at: at,
        }),
    }
}

/// The theme id a saved session is about to reference, when it is a known built-in.
///
/// A session's theme is a foreign key into `terminal_themes`, which starts
/// empty: the built-in row is written the first time a session uses it.
pub(crate) fn known_theme(id: Option<&str>) -> Result<Option<TerminalTheme>, BackendError> {
    match id {
        None => Ok(None),
        Some(id) => {
            TerminalTheme::builtin(id)
                .map(Some)
                .ok_or_else(|| BackendError::InvalidInput {
                    field: "theme".to_owned(),
                })
        }
    }
}

pub(crate) fn ensure_theme(store: &Store, theme: Option<&TerminalTheme>) -> Result<(), StoreError> {
    let Some(theme) = theme else {
        return Ok(());
    };
    if store.terminal_themes().get(&theme.id)?.is_none() {
        store.terminal_themes().create(&NewTerminalTheme {
            id: theme.id.clone(),
            name: theme.name.clone(),
            definition: format!("{{\"builtin\":\"{}\"}}", theme.id),
            is_builtin: true,
            created_at: now(),
            updated_at: now(),
        })?;
    }
    Ok(())
}

fn not_found(resource: &str) -> BackendError {
    BackendError::NotFound {
        resource: resource.to_owned(),
    }
}

/// A row that was just written must read back; if not, report the failure.
fn vanished(operation: &str) -> BackendError {
    BackendError::OperationFailed {
        operation: operation.to_owned(),
        correlation_id: correlation_id(),
        acted: nsn_core::Acted::Partial,
    }
}

#[async_trait]
impl SessionCatalog for LocalCatalog {
    async fn list(&self) -> Result<SessionCatalogSnapshot, BackendError> {
        self.db
            .run("loading saved sessions", |store| {
                let sessions = store.saved_sessions().list()?;
                let profiles = store.credential_profiles().list()?;
                let folders = store.folders().list()?;
                // A deleted session must not linger in the recents.
                let recents = read_recents(store)?
                    .into_iter()
                    .filter_map(|stored| recent_connection(stored, &sessions, &profiles))
                    .collect();
                Ok(SessionCatalogSnapshot {
                    sessions,
                    folders,
                    recents,
                })
            })
            .await
    }

    async fn create_session(&self, new: NewSavedSession) -> Result<SavedSession, BackendError> {
        if let Some(field) =
            out_of_range_field(new.scrollback_lines, new.font_size, new.keepalive_seconds)
        {
            return Err(BackendError::InvalidInput {
                field: field.to_owned(),
            });
        }
        let id = new.id.clone();
        let theme = known_theme(new.terminal_theme_id.as_deref())?;
        self.db
            .run("creating a saved session", move |store| {
                ensure_theme(store, theme.as_ref())?;
                store.saved_sessions().create(&new)?;
                store.saved_sessions().get(&id)
            })
            .await?
            .ok_or_else(|| vanished("creating a saved session"))
    }

    async fn update_session(
        &self,
        id: &str,
        patch: SavedSessionPatch,
        updated_at: i64,
    ) -> Result<SavedSession, BackendError> {
        let set = |patch: &Patch<i64>| match patch {
            Patch::Set(value) => Some(*value),
            Patch::Clear | Patch::Keep => None,
        };
        if let Some(field) = out_of_range_field(
            set(&patch.scrollback_lines),
            set(&patch.font_size),
            set(&patch.keepalive_seconds),
        ) {
            return Err(BackendError::InvalidInput {
                field: field.to_owned(),
            });
        }
        let id = id.to_owned();
        let theme = match &patch.terminal_theme_id {
            Patch::Set(theme) => known_theme(Some(theme))?,
            Patch::Clear | Patch::Keep => None,
        };
        self.db
            .run("updating a saved session", move |store| {
                ensure_theme(store, theme.as_ref())?;
                if store.saved_sessions().update(&id, patch, updated_at)? {
                    store.saved_sessions().get(&id)
                } else {
                    Ok(None)
                }
            })
            .await?
            .ok_or_else(|| not_found("saved session"))
    }

    async fn delete_session(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("deleting a saved session", move |store| {
                store.saved_sessions().delete(&id)
            })
            .await
    }

    async fn create_folder(&self, new: NewFolder) -> Result<Folder, BackendError> {
        let id = new.id.clone();
        self.db
            .run("creating a folder", move |store| {
                store.folders().create(&new)?;
                store.folders().get(&id)
            })
            .await?
            .ok_or_else(|| vanished("creating a folder"))
    }

    async fn update_folder(
        &self,
        id: &str,
        patch: FolderPatch,
        updated_at: i64,
    ) -> Result<Folder, BackendError> {
        let id = id.to_owned();
        self.db
            .run("updating a folder", move |store| {
                if store.folders().update(&id, patch, updated_at)? {
                    store.folders().get(&id)
                } else {
                    Ok(None)
                }
            })
            .await?
            .ok_or_else(|| not_found("folder"))
    }

    async fn delete_folder(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("deleting a folder", move |store| {
                store.folders().delete(&id)
            })
            .await
    }

    async fn arrange(
        &self,
        placements: Vec<Placement>,
        updated_at: i64,
    ) -> Result<(), BackendError> {
        if placements.is_empty() {
            return Ok(());
        }
        self.db
            .run("arranging the session tree", move |store| {
                store.arrange(&placements, updated_at)
            })
            .await
    }

    async fn remove_recent(&self, key: &str) -> Result<bool, BackendError> {
        let key = key.to_owned();
        self.db
            .run("forgetting a recent connection", move |store| {
                let mut recents = read_recents(store)?;
                let before = recents.len();
                recents.retain(|stored| stored.key() != key);
                if recents.len() == before {
                    return Ok(false);
                }
                write_recents(store, &recents)?;
                Ok(true)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::StoredRecent;

    #[test]
    fn a_line_with_no_tab_is_a_saved_id_from_before_times_were_kept() {
        assert_eq!(
            StoredRecent::parse("core-rtr"),
            Some(StoredRecent::Saved {
                id: "core-rtr".into(),
                at: 0
            })
        );
    }

    #[test]
    fn lines_round_trip_and_keys_tell_connections_apart() {
        let saved = StoredRecent::Saved {
            id: "s1".into(),
            at: 7,
        };
        let direct = StoredRecent::Ssh {
            host: "h.example".into(),
            port: 2222,
            user: Some("ops".into()),
            credential: None,
            at: 9,
        };
        for recent in [saved, direct] {
            assert_eq!(StoredRecent::parse(&recent.format()), Some(recent));
        }
        assert_eq!(
            StoredRecent::Ssh {
                host: "h".into(),
                port: 22,
                user: None,
                credential: Some("p".into()),
                at: 1
            }
            .key(),
            "ssh:@h:22"
        );
    }

    #[test]
    fn junk_lines_are_ignored() {
        for line in [
            "",
            "saved\t\t1",
            "saved\ts1\tx",
            "ssh\t\t22\t\t\t1",
            "ssh\th\tport\t\t\t1",
            "ssh\th\t22",
            "other\t1\t2",
        ] {
            assert_eq!(StoredRecent::parse(line), None, "{line:?}");
        }
    }
}
