//! Application state and named layouts in `store.db` (`docs/11` M2-T14).
//!
//! A named layout is a row of `window_layouts` whose id starts with
//! [`LAYOUT_PREFIX`]; the one row of the last run (`layouts.rs`) is not listed.

use async_trait::async_trait;
use nsn_backend::{SavedLayoutInfo, WorkspaceState};
use nsn_core::BackendError;
use nsn_store::{NewWindowLayout, RequiredPatch, WindowLayout, WindowLayoutPatch};

use crate::db::{Db, correlation_id, now};

/// What every saved layout's id starts with.
const LAYOUT_PREFIX: &str = "layout-";
/// The longest layout name kept, in characters.
const MAX_NAME_CHARS: usize = 120;
/// The longest key kept in the application state.
const MAX_KEY_BYTES: usize = 120;
/// The largest value kept in the application state, or layout definition.
const MAX_VALUE_BYTES: usize = 1024 * 1024;

/// The workspace state over the shared store.
#[derive(Clone)]
pub(crate) struct LocalWorkspaceState {
    db: Db,
}

impl LocalWorkspaceState {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

fn invalid(field: &str) -> BackendError {
    BackendError::InvalidInput {
        field: field.to_owned(),
    }
}

fn is_saved(layout: &WindowLayout) -> bool {
    layout.id.starts_with(LAYOUT_PREFIX)
}

fn info(layout: WindowLayout) -> SavedLayoutInfo {
    SavedLayoutInfo {
        id: layout.id,
        name: layout.name,
        updated_at: layout.updated_at,
    }
}

/// The name as kept: trimmed, not blank, not long.
fn checked_name(name: &str) -> Result<String, BackendError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(invalid("name"));
    }
    Ok(name.to_owned())
}

/// Whether another saved layout than `except` already has `name`.
fn name_taken(
    store: &nsn_store::Store,
    name: &str,
    except: Option<&str>,
) -> Result<bool, nsn_store::StoreError> {
    Ok(store.window_layouts().list()?.iter().any(|layout| {
        is_saved(layout)
            && Some(layout.id.as_str()) != except
            && layout.name.to_lowercase() == name.to_lowercase()
    }))
}

#[async_trait]
impl WorkspaceState for LocalWorkspaceState {
    async fn state(&self, key: &str) -> Result<Option<String>, BackendError> {
        let key = key.to_owned();
        self.db
            .run("reading the application state", move |store| {
                store.app_state().get(&key)
            })
            .await
    }

    async fn set_state(&self, key: &str, value: String) -> Result<(), BackendError> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(invalid("key"));
        }
        if value.len() > MAX_VALUE_BYTES {
            return Err(invalid("value"));
        }
        let key = key.to_owned();
        self.db
            .run("saving the application state", move |store| {
                store.app_state().put(&key, &value, now())
            })
            .await
    }

    async fn layouts(&self) -> Result<Vec<SavedLayoutInfo>, BackendError> {
        self.db
            .run("listing the saved layouts", |store| {
                Ok(store
                    .window_layouts()
                    .list()?
                    .into_iter()
                    .filter(is_saved)
                    .map(info)
                    .collect())
            })
            .await
    }

    async fn save_layout(
        &self,
        name: String,
        definition: String,
    ) -> Result<SavedLayoutInfo, BackendError> {
        let name = checked_name(&name)?;
        if definition.len() > MAX_VALUE_BYTES {
            return Err(invalid("definition"));
        }
        let id = format!("{LAYOUT_PREFIX}{}", correlation_id());
        let taken = self
            .db
            .run("saving a layout", {
                let (id, name) = (id.clone(), name.clone());
                move |store| {
                    if name_taken(store, &name, None)? {
                        return Ok(None);
                    }
                    let stamp = now();
                    store.window_layouts().create(&NewWindowLayout {
                        id: id.clone(),
                        name: name.clone(),
                        definition,
                        created_at: stamp,
                        updated_at: stamp,
                    })?;
                    Ok(Some(SavedLayoutInfo {
                        id,
                        name,
                        updated_at: stamp,
                    }))
                }
            })
            .await?;
        taken.ok_or_else(|| invalid("name"))
    }

    async fn layout(&self, id: &str) -> Result<Option<String>, BackendError> {
        let id = id.to_owned();
        self.db
            .run("opening a layout", move |store| {
                Ok(store
                    .window_layouts()
                    .get(&id)?
                    .filter(is_saved)
                    .map(|layout| layout.definition))
            })
            .await
    }

    async fn rename_layout(&self, id: &str, name: String) -> Result<bool, BackendError> {
        let name = checked_name(&name)?;
        let id = id.to_owned();
        let renamed = self
            .db
            .run("renaming a layout", move |store| {
                if !id.starts_with(LAYOUT_PREFIX) {
                    return Ok(Some(false));
                }
                if name_taken(store, &name, Some(&id))? {
                    return Ok(None);
                }
                store
                    .window_layouts()
                    .update(
                        &id,
                        WindowLayoutPatch {
                            name: RequiredPatch::Set(name),
                            definition: RequiredPatch::Keep,
                        },
                        now(),
                    )
                    .map(Some)
            })
            .await?;
        renamed.ok_or_else(|| invalid("name"))
    }

    async fn delete_layout(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("deleting a layout", move |store| {
                if !id.starts_with(LAYOUT_PREFIX) {
                    return Ok(false);
                }
                store.window_layouts().delete(&id)
            })
            .await
    }
}
