//! The local topology library: `.drawio` files in a folder (`docs/12` M3-T10).
//!
//! A topology is a plain file; the file is the source of truth and nothing about
//! it is kept in the database (owner, 2026-12-13). The surface replaces the
//! controller-shaped snapshot and view skeleton: a controller backend serves no
//! topology (`Backend::topology` is `None`).

use std::path::PathBuf;

use async_trait::async_trait;
use nsn_core::BackendError;
use nsn_topology::{
    FileVersion, LibraryListing, LoadedTopology, Topology, TopologyEntry, TopologyLocation,
};

/// The folder of topology files, and the files in it.
///
/// Paths are library paths: `/`-separated, relative to the folder, with the
/// `.drawio` extension for a topology (`Sites/dc1.drawio`), and the empty string
/// for the top folder. A name that exists is refused (`BackendError::AlreadyExists`,
/// ignoring case), and a write over a file changed on disk since it was read is
/// refused (`BackendError::ChangedOnDisk`).
#[async_trait]
pub trait TopologyLibrary: Send + Sync {
    /// The folder on disk, for Reveal in Finder, Explorer or Files.
    fn folder(&self) -> PathBuf;

    /// Every folder and topology.
    async fn list(&self) -> Result<LibraryListing, BackendError>;

    /// Read a topology in the library or a file opened in place.
    async fn read(&self, at: TopologyLocation) -> Result<LoadedTopology, BackendError>;

    /// Write a topology over what `expected` was read, or create it when
    /// `expected` is `None`. Returns the version now on disk.
    async fn write(
        &self,
        at: TopologyLocation,
        topology: Topology,
        expected: Option<FileVersion>,
    ) -> Result<FileVersion, BackendError>;

    /// Create an empty topology called `name` in `folder`.
    async fn create(&self, folder: String, name: String) -> Result<TopologyEntry, BackendError>;

    /// Rename a topology (the file and the diagram's name). Returns its new path.
    async fn rename(&self, path: String, name: String) -> Result<String, BackendError>;

    /// Move a topology into `folder`. Returns its new path.
    async fn move_to(&self, path: String, folder: String) -> Result<String, BackendError>;

    /// Delete a topology file; the caller has asked the user.
    async fn delete(&self, path: String) -> Result<(), BackendError>;

    /// Create a folder. Returns its path.
    async fn create_folder(&self, parent: String, name: String) -> Result<String, BackendError>;

    /// Rename a folder. Returns its new path.
    async fn rename_folder(&self, path: String, name: String) -> Result<String, BackendError>;

    /// Move a folder into another. Returns its new path.
    async fn move_folder(&self, path: String, into: String) -> Result<String, BackendError>;

    /// What a folder holds, for the delete confirmation.
    async fn folder_contents(&self, path: String) -> Result<LibraryListing, BackendError>;

    /// Delete a folder with the topologies in it; the caller has shown
    /// [`TopologyLibrary::folder_contents`] and asked the user.
    async fn delete_folder(&self, path: String) -> Result<(), BackendError>;
}
