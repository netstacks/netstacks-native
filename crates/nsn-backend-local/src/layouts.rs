//! The window layout of the last run, in the `window_layouts` table.

use async_trait::async_trait;
use nsn_backend::LayoutStore;
use nsn_core::BackendError;
use nsn_store::{NewWindowLayout, RequiredPatch, WindowLayoutPatch};

use crate::db::{Db, now};

/// The one row that holds the layout of the last run.
const LAYOUT_ID: &str = "last-session";
const LAYOUT_NAME: &str = "Last session";

/// The layout over the shared store.
#[derive(Clone)]
pub(crate) struct LocalLayouts {
    db: Db,
}

impl LocalLayouts {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

#[async_trait]
impl LayoutStore for LocalLayouts {
    async fn load(&self) -> Result<Option<String>, BackendError> {
        self.db
            .run("loading the window layout", |store| {
                Ok(store
                    .window_layouts()
                    .get(LAYOUT_ID)?
                    .map(|layout| layout.definition))
            })
            .await
    }

    async fn save(&self, definition: String) -> Result<(), BackendError> {
        self.db
            .run("saving the window layout", move |store| {
                let layouts = store.window_layouts();
                let stamp = now();
                let patch = WindowLayoutPatch {
                    name: RequiredPatch::Keep,
                    definition: RequiredPatch::Set(definition.clone()),
                };
                if layouts.update(LAYOUT_ID, patch, stamp)? {
                    return Ok(());
                }
                layouts.create(&NewWindowLayout {
                    id: LAYOUT_ID.to_owned(),
                    name: LAYOUT_NAME.to_owned(),
                    definition,
                    created_at: stamp,
                    updated_at: stamp,
                })
            })
            .await
    }
}
