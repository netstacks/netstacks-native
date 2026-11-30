//! The `settings` table, read for the UI.

use async_trait::async_trait;
use nsn_backend::SettingsStore;
use nsn_core::BackendError;

use crate::db::Db;

/// The settings over the shared store.
#[derive(Clone)]
pub(crate) struct LocalSettings {
    db: Db,
}

impl LocalSettings {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SettingsStore for LocalSettings {
    async fn with_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, BackendError> {
        let prefix = prefix.to_owned();
        self.db
            .run("reading the settings", move |store| {
                Ok(store
                    .settings()
                    .list()?
                    .into_iter()
                    .filter(|setting| setting.key.starts_with(&prefix))
                    .map(|setting| (setting.key, setting.value))
                    .collect())
            })
            .await
    }
}
