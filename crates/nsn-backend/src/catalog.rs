//! Saved-session and folder catalogue service.

use async_trait::async_trait;
use nsn_core::{
    BackendError, Folder, FolderPatch, NewFolder, NewSavedSession, SavedSession, SavedSessionPatch,
};

/// One point-in-time view of the saved-session sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionCatalogSnapshot {
    /// Saved sessions in display order.
    pub sessions: Vec<SavedSession>,
    /// Folder tree in display order.
    pub folders: Vec<Folder>,
    /// Recently opened saved-session identifiers, most recent first.
    pub recents: Vec<String>,
}

/// Saved sessions, folders, ordering, and recents.
#[async_trait]
pub trait SessionCatalog: Send + Sync {
    /// Load the current sidebar snapshot.
    async fn list(&self) -> Result<SessionCatalogSnapshot, BackendError>;

    /// Create a saved session and return its persisted row.
    async fn create_session(&self, new: NewSavedSession) -> Result<SavedSession, BackendError>;

    /// Apply a typed patch and return the updated row.
    async fn update_session(
        &self,
        id: &str,
        patch: SavedSessionPatch,
        updated_at: i64,
    ) -> Result<SavedSession, BackendError>;

    /// Delete a saved session, returning whether it existed.
    async fn delete_session(&self, id: &str) -> Result<bool, BackendError>;

    /// Create a folder and return its persisted row.
    async fn create_folder(&self, new: NewFolder) -> Result<Folder, BackendError>;

    /// Apply a typed folder patch and return the updated row.
    async fn update_folder(
        &self,
        id: &str,
        patch: FolderPatch,
        updated_at: i64,
    ) -> Result<Folder, BackendError>;

    /// Delete a folder, moving its sessions and subfolders to the root.
    async fn delete_folder(&self, id: &str) -> Result<bool, BackendError>;
}
