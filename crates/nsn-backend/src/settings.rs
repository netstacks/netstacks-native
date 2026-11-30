//! Application settings kept by a backend, as plain key and value text.

use async_trait::async_trait;
use nsn_core::BackendError;

/// The `settings` table, as the UI reads it.
///
/// Values are opaque text; the declaring feature parses them and falls back to
/// its default for an absent or unreadable one. Settings hold no secrets (the
/// vault does). Every call runs on the runtime.
#[async_trait]
pub trait SettingsStore: Send + Sync {
    /// Every setting whose key starts with `prefix`, as `(key, value)` in key order.
    async fn with_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, BackendError>;
}
