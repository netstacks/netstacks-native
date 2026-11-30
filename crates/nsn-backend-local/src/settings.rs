//! The `settings` table, read and written for the UI.

use async_trait::async_trait;
use nsn_backend::{SettingsChanged, SettingsStore};
use nsn_core::BackendError;
use nsn_store::NewSetting;
use tokio::sync::broadcast;

use crate::db::{Db, now};

/// Changes queued per subscriber before a slow one starts missing them.
const CHANGE_BUFFER: usize = 64;

/// The settings over the shared store.
#[derive(Clone)]
pub(crate) struct LocalSettings {
    db: Db,
    changes: broadcast::Sender<SettingsChanged>,
}

impl LocalSettings {
    pub(crate) fn new(db: Db) -> Self {
        let (changes, _) = broadcast::channel(CHANGE_BUFFER);
        Self { db, changes }
    }

    fn announce(&self, keys: Vec<String>) {
        if !keys.is_empty() {
            // Nobody listening is fine: a later reader reads the table.
            let _ = self.changes.send(SettingsChanged { keys });
        }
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

    async fn set(&self, key: &str, value: &str) -> Result<(), BackendError> {
        let setting = NewSetting {
            key: key.to_owned(),
            value: value.to_owned(),
            updated_at: now(),
        };
        self.db
            .run("saving a setting", move |store| {
                store.settings().put(&setting)
            })
            .await?;
        self.announce(vec![key.to_owned()]);
        Ok(())
    }

    async fn reset(&self, keys: &[String]) -> Result<(), BackendError> {
        let owned = keys.to_vec();
        let removed = self
            .db
            .run("resetting settings", move |store| {
                let settings = store.settings();
                let mut removed = Vec::new();
                for key in owned {
                    if settings.delete(&key)? {
                        removed.push(key);
                    }
                }
                Ok(removed)
            })
            .await?;
        self.announce(removed);
        Ok(())
    }

    fn changes(&self) -> broadcast::Receiver<SettingsChanged> {
        self.changes.subscribe()
    }
}
