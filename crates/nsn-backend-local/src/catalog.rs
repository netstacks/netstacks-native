//! Saved sessions, folders and recents over the store.

use async_trait::async_trait;
use nsn_backend::{SessionCatalog, SessionCatalogSnapshot};
use nsn_core::Patch;
use nsn_core::{
    BackendError, Folder, FolderPatch, NewFolder, NewSavedSession, SavedSession, SavedSessionPatch,
};
use nsn_store::{NewSetting, NewTerminalTheme, SettingPatch, Store, StoreError};
use nsn_term::TerminalTheme;

use crate::db::{Db, correlation_id, now};

/// The settings key that holds recently opened saved-session ids, newest first.
const RECENTS_KEY: &str = "sessions.recents";
/// How many recents are kept.
const RECENTS_LIMIT: usize = 10;

/// Saved sessions, folders and recents in `store.db`.
#[derive(Clone)]
pub(crate) struct LocalCatalog {
    db: Db,
}

impl LocalCatalog {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }

    /// Move `id` to the front of the recents. Called when a saved session opens.
    pub(crate) async fn record_recent(&self, id: &str) -> Result<(), BackendError> {
        let id = id.to_owned();
        self.db
            .run("recording a recent session", move |store| {
                let mut recents = read_recents(store)?;
                recents.retain(|recent| *recent != id);
                recents.insert(0, id);
                recents.truncate(RECENTS_LIMIT);
                write_recents(store, &recents)
            })
            .await
    }
}

fn read_recents(store: &Store) -> Result<Vec<String>, StoreError> {
    Ok(store
        .settings()
        .get(RECENTS_KEY)?
        .map_or_else(Vec::new, |setting| {
            setting
                .value
                .lines()
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        }))
}

fn write_recents(store: &Store, recents: &[String]) -> Result<(), StoreError> {
    let value = recents.join("\n");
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

/// The theme id a saved session is about to reference, when it is a known built-in.
///
/// A session's theme is a foreign key into `terminal_themes`, which starts
/// empty: the built-in row is written the first time a session uses it.
fn known_theme(id: Option<&str>) -> Result<Option<TerminalTheme>, BackendError> {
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

fn ensure_theme(store: &Store, theme: Option<&TerminalTheme>) -> Result<(), StoreError> {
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
                let folders = store.folders().list()?;
                let mut recents = read_recents(store)?;
                // A deleted session must not linger in the recents.
                recents.retain(|id| sessions.iter().any(|session| session.id == *id));
                Ok(SessionCatalogSnapshot {
                    sessions,
                    folders,
                    recents,
                })
            })
            .await
    }

    async fn create_session(&self, new: NewSavedSession) -> Result<SavedSession, BackendError> {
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
}
