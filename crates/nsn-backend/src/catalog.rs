//! Saved-session and folder catalogue service.

use async_trait::async_trait;
use nsn_core::{
    BackendError, Folder, FolderPatch, JumpHost, JumpHostPatch, NewFolder, NewJumpHost,
    NewSavedSession, Placement, SavedSession, SavedSessionPatch,
};

/// One point-in-time view of the saved-session sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionCatalogSnapshot {
    /// Saved sessions in display order.
    pub sessions: Vec<SavedSession>,
    /// Folder tree in display order.
    pub folders: Vec<Folder>,
    /// Recently opened connections, most recent first.
    pub recents: Vec<RecentConnection>,
    /// Dedicated SSH jump hosts in display order.
    pub jump_hosts: Vec<JumpHost>,
}

/// A connection that was opened lately, saved or typed into Quick connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentConnection {
    /// Stable identifier of the entry: the saved session's id, or `ssh:` and the
    /// endpoint for a connection that was not saved.
    pub key: String,
    /// The saved session this opened, when it was one and it still exists.
    pub saved_session_id: Option<String>,
    /// Host name or address.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// User name typed for a connection that was not saved.
    pub user: Option<String>,
    /// Credential profile chosen for a connection that was not saved.
    pub credential_profile_id: Option<String>,
    /// When it was opened, in seconds since the Unix epoch.
    pub connected_at: i64,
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

    /// Place sessions and folders in the tree, all or none: each goes into its
    /// folder at its position. Fails, changing nothing, when a folder would end
    /// up inside itself.
    async fn arrange(
        &self,
        placements: Vec<Placement>,
        updated_at: i64,
    ) -> Result<(), BackendError>;

    /// Forget one recent connection by its key, returning whether it was there.
    async fn remove_recent(&self, key: &str) -> Result<bool, BackendError>;

    /// Create a jump host and return its persisted row.
    async fn create_jump_host(&self, _new: NewJumpHost) -> Result<JumpHost, BackendError> {
        Err(BackendError::Unavailable {
            service: "jump hosts".to_owned(),
        })
    }

    /// Apply a typed jump-host patch and return the updated row.
    async fn update_jump_host(
        &self,
        _id: &str,
        _patch: JumpHostPatch,
        _updated_at: i64,
    ) -> Result<JumpHost, BackendError> {
        Err(BackendError::Unavailable {
            service: "jump hosts".to_owned(),
        })
    }

    /// Delete a jump host, refusing if any session, profile or jump host still uses it.
    async fn delete_jump_host(&self, _id: &str) -> Result<bool, BackendError> {
        Err(BackendError::Unavailable {
            service: "jump hosts".to_owned(),
        })
    }
}
