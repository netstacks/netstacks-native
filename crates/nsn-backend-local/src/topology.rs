//! The local topology library: `.drawio` files in `<data directory>/topologies/`
//! (`docs/12` M3-T10).
//!
//! Nothing about a topology is stored in `store.db` (owner, 2026-12-13): the
//! file is the source of truth, and every operation here is a file operation on
//! the blocking pool.

use std::path::PathBuf;

use async_trait::async_trait;
use nsn_backend::TopologyLibrary;
use nsn_core::{Acted, BackendError};
use nsn_log::warn;
use nsn_topology::{
    FileVersion, Library, LibraryError, LibraryListing, LoadedTopology, Topology, TopologyEntry,
    TopologyLocation,
};

use crate::db::correlation_id;

/// The library over one folder.
#[derive(Clone)]
pub(crate) struct LocalTopology {
    root: PathBuf,
}

impl LocalTopology {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Run `work` over the library on the blocking pool. The folder is made the
    /// first time it is needed.
    async fn run<T, F>(&self, work: F) -> Result<T, BackendError>
    where
        T: Send + 'static,
        F: FnOnce(&Library) -> Result<T, LibraryError> + Send + 'static,
    {
        let root = self.root.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            Library::open(root).and_then(|library| work(&library))
        })
        .await;
        match outcome {
            Ok(result) => result.map_err(|error| map_error(&error)),
            Err(_) => Err(failed()),
        }
    }
}

fn failed() -> BackendError {
    BackendError::OperationFailed {
        operation: "The topology file operation".to_owned(),
        correlation_id: correlation_id(),
        acted: Acted::Partial,
    }
}

/// A library failure as the UI's error. The file system's own text is never
/// passed on, and never a path.
fn map_error(error: &LibraryError) -> BackendError {
    match error {
        LibraryError::InvalidName => BackendError::InvalidInput {
            field: "name".to_owned(),
        },
        LibraryError::Exists => BackendError::AlreadyExists {
            resource: "A topology or folder with that name".to_owned(),
        },
        LibraryError::NotFound => BackendError::NotFound {
            resource: "The topology or folder".to_owned(),
        },
        LibraryError::ChangedOnDisk => BackendError::ChangedOnDisk {
            resource: "The topology file".to_owned(),
        },
        LibraryError::TooLarge | LibraryError::Read(_) => BackendError::InvalidInput {
            field: "file".to_owned(),
        },
        LibraryError::HoldsOtherFiles => BackendError::InUse {
            resource: "The folder".to_owned(),
            users: vec!["files that are not topologies".to_owned()],
        },
        LibraryError::Io(kind) => {
            let correlation_id = correlation_id();
            warn!(correlation_id = %correlation_id, kind = ?kind, "a topology file operation failed");
            BackendError::OperationFailed {
                operation: "The topology file operation".to_owned(),
                correlation_id,
                acted: Acted::Nothing,
            }
        }
    }
}

#[async_trait]
impl TopologyLibrary for LocalTopology {
    fn folder(&self) -> PathBuf {
        self.root.clone()
    }

    async fn list(&self) -> Result<LibraryListing, BackendError> {
        self.run(Library::list).await
    }

    async fn read(&self, at: TopologyLocation) -> Result<LoadedTopology, BackendError> {
        self.run(move |library| library.read(&at)).await
    }

    async fn write(
        &self,
        at: TopologyLocation,
        topology: Topology,
        expected: Option<FileVersion>,
    ) -> Result<FileVersion, BackendError> {
        self.run(move |library| library.write(&at, &topology, expected))
            .await
    }

    async fn create(&self, folder: String, name: String) -> Result<TopologyEntry, BackendError> {
        self.run(move |library| library.create(&folder, &name))
            .await
    }

    async fn rename(&self, path: String, name: String) -> Result<String, BackendError> {
        self.run(move |library| library.rename(&path, &name)).await
    }

    async fn move_to(&self, path: String, folder: String) -> Result<String, BackendError> {
        self.run(move |library| library.move_to(&path, &folder))
            .await
    }

    async fn delete(&self, path: String) -> Result<(), BackendError> {
        self.run(move |library| library.delete(&path)).await
    }

    async fn create_folder(&self, parent: String, name: String) -> Result<String, BackendError> {
        self.run(move |library| library.create_folder(&parent, &name))
            .await
    }

    async fn rename_folder(&self, path: String, name: String) -> Result<String, BackendError> {
        self.run(move |library| library.rename_folder(&path, &name))
            .await
    }

    async fn move_folder(&self, path: String, into: String) -> Result<String, BackendError> {
        self.run(move |library| library.move_folder(&path, &into))
            .await
    }

    async fn folder_contents(&self, path: String) -> Result<LibraryListing, BackendError> {
        self.run(move |library| library.folder_contents(&path))
            .await
    }

    async fn delete_folder(&self, path: String) -> Result<(), BackendError> {
        self.run(move |library| library.delete_folder(&path)).await
    }
}
