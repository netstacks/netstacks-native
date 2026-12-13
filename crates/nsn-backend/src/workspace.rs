//! What the application remembers between runs besides its settings: the
//! command palette's history and the layouts the user saved by name
//! (`docs/11` M2-T14).

use async_trait::async_trait;
use nsn_core::BackendError;

/// The `app_state` key of the command palette's history.
pub const PALETTE_HISTORY_KEY: &str = "palette.history";

/// A layout the user saved: its name, not its definition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedLayoutInfo {
    /// The layout's stable identifier.
    pub id: String,
    /// The name the user gave it.
    pub name: String,
    /// When it was last saved or renamed, in Unix seconds.
    pub updated_at: i64,
}

/// Application state and named layouts.
///
/// A layout's definition is opaque text that the UI writes and reads: targets
/// only, never a secret or a terminal's content. Every call runs on the runtime.
#[async_trait]
pub trait WorkspaceState: Send + Sync {
    /// The text kept under `key`, or `None` when nothing is.
    async fn state(&self, key: &str) -> Result<Option<String>, BackendError>;

    /// Keep `value` under `key`, replacing what was there.
    async fn set_state(&self, key: &str, value: String) -> Result<(), BackendError>;

    /// The saved layouts by name.
    async fn layouts(&self) -> Result<Vec<SavedLayoutInfo>, BackendError>;

    /// Save `definition` as a new layout called `name`. A blank name, or one
    /// another layout has (ignoring case), is `InvalidInput`.
    async fn save_layout(
        &self,
        name: String,
        definition: String,
    ) -> Result<SavedLayoutInfo, BackendError>;

    /// The definition of layout `id`, or `None` when there is no such layout.
    async fn layout(&self, id: &str) -> Result<Option<String>, BackendError>;

    /// Rename a layout; `false` when there is no such layout. A blank name, or
    /// one another layout has, is `InvalidInput`.
    async fn rename_layout(&self, id: &str, name: String) -> Result<bool, BackendError>;

    /// Delete a layout; `false` when there is no such layout.
    async fn delete_layout(&self, id: &str) -> Result<bool, BackendError>;
}
