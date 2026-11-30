//! Application settings kept by a backend, as plain key and value text.

use async_trait::async_trait;
use nsn_core::BackendError;
use tokio::sync::broadcast;

/// Which settings a write changed, announced after the write is on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsChanged {
    /// The keys that were set or reset, in the order they were written.
    pub keys: Vec<String>,
}

/// The `settings` table, as the UI reads and writes it.
///
/// Values are opaque text; the declaring feature parses them and falls back to
/// its default for an absent or unreadable one. Settings hold no secrets (the
/// vault does). Every call runs on the runtime; a write is announced to every
/// subscriber of [`SettingsStore::changes`] once it is stored, whoever made it.
#[async_trait]
pub trait SettingsStore: Send + Sync {
    /// Every setting whose key starts with `prefix`, as `(key, value)` in key order.
    async fn with_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, BackendError>;

    /// Store `value` under `key`, replacing what was there.
    async fn set(&self, key: &str, value: &str) -> Result<(), BackendError>;

    /// Forget the stored values of `keys`, so each has its default again. A key
    /// with no stored value is left alone.
    async fn reset(&self, keys: &[String]) -> Result<(), BackendError>;

    /// The changes made from now on.
    fn changes(&self) -> broadcast::Receiver<SettingsChanged>;
}
