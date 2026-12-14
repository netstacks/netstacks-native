//! Where the topology files are, as the UI sees them (`docs/12` M3-T10).
//!
//! The UI never waits on the disk. Each call starts the work and returns a
//! [`SourceReply`] that the caller awaits on the GPUI foreground. Production
//! uses [`BackendTopologySource`]; tests use a fake that answers at once.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend};
use nsn_core::{BackendError, BackendIdentity};
use nsn_topology::export::{self, Format};
use nsn_topology::{
    Direction, FileVersion, Library, LibraryError, LibraryListing, LoadedTopology, Topology,
    TopologyEntry, TopologyLocation,
};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The topology library operations the sidebar, its dialogs and the tabs use.
/// Paths are library paths (`docs/01` §3 "M3-T10 decisions").
pub trait TopologySource {
    /// The folder on disk, for Reveal.
    fn folder(&self) -> PathBuf;

    /// Every folder and topology.
    fn list(&self) -> SourceReply<LibraryListing>;

    /// Read a topology.
    fn read(&self, at: TopologyLocation) -> SourceReply<LoadedTopology>;

    /// Write a topology over what `expected` was read.
    fn write(
        &self,
        at: TopologyLocation,
        topology: Topology,
        expected: Option<FileVersion>,
    ) -> SourceReply<FileVersion>;

    /// Create an empty topology in `folder`.
    fn create(&self, folder: &str, name: &str) -> SourceReply<TopologyEntry>;

    /// Rename a topology; the reply is its new path.
    fn rename(&self, path: &str, name: &str) -> SourceReply<String>;

    /// Move a topology into `folder`; the reply is its new path.
    fn move_to(&self, path: &str, folder: &str) -> SourceReply<String>;

    /// Delete a topology.
    fn delete(&self, path: &str) -> SourceReply<()>;

    /// Create a folder; the reply is its path.
    fn create_folder(&self, parent: &str, name: &str) -> SourceReply<String>;

    /// Rename a folder; the reply is its new path.
    fn rename_folder(&self, path: &str, name: &str) -> SourceReply<String>;

    /// Move a folder; the reply is its new path.
    fn move_folder(&self, path: &str, into: &str) -> SourceReply<String>;

    /// What a folder holds, for the delete confirmation.
    fn folder_contents(&self, path: &str) -> SourceReply<LibraryListing>;

    /// Delete a folder with what it holds.
    fn delete_folder(&self, path: &str) -> SourceReply<()>;

    /// Write `topology` to `path` in `format`, off the UI thread. Devices with
    /// no position are placed in `direction` first.
    fn export(
        &self,
        topology: Topology,
        format: Format,
        direction: Direction,
        path: PathBuf,
    ) -> SourceReply<()>;
}

/// The topology library of one backend, run on the application runtime.
pub struct BackendTopologySource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
    folder: PathBuf,
}

impl BackendTopologySource {
    /// The local backend's library, or `None` when `core` has no local backend
    /// or it serves none: the topology feature is hidden then.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        let folder = backend.topology()?.folder();
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
            folder,
        })
    }

    fn reply<T: Send + 'static, F, Fut>(&self, work: F) -> SourceReply<T>
    where
        F: FnOnce(Arc<dyn Backend>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, BackendError>> + Send + 'static,
    {
        let (reply, receiver) = oneshot::channel();
        let backend = Arc::clone(&self.backend);
        self.runtime.spawn(async move {
            let outcome = work(backend)
                .await
                .map_err(|error| SourceFailure::from_backend(&error));
            // The caller may have gone; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }
}

fn missing() -> BackendError {
    BackendError::Unavailable {
        service: "The topology library".to_owned(),
    }
}

/// Run `$call` on the backend's library, or fail as unavailable.
macro_rules! library {
    ($self:ident, |$library:ident| $call:expr) => {
        $self.reply(move |backend| async move {
            match backend.topology() {
                Some($library) => $call.await,
                None => Err(missing()),
            }
        })
    };
}

impl TopologySource for BackendTopologySource {
    fn folder(&self) -> PathBuf {
        self.folder.clone()
    }

    fn list(&self) -> SourceReply<LibraryListing> {
        library!(self, |library| library.list())
    }

    fn read(&self, at: TopologyLocation) -> SourceReply<LoadedTopology> {
        library!(self, |library| library.read(at))
    }

    fn write(
        &self,
        at: TopologyLocation,
        topology: Topology,
        expected: Option<FileVersion>,
    ) -> SourceReply<FileVersion> {
        library!(self, |library| library.write(at, topology, expected))
    }

    fn create(&self, folder: &str, name: &str) -> SourceReply<TopologyEntry> {
        let (folder, name) = (folder.to_owned(), name.to_owned());
        library!(self, |library| library.create(folder, name))
    }

    fn rename(&self, path: &str, name: &str) -> SourceReply<String> {
        let (path, name) = (path.to_owned(), name.to_owned());
        library!(self, |library| library.rename(path, name))
    }

    fn move_to(&self, path: &str, folder: &str) -> SourceReply<String> {
        let (path, folder) = (path.to_owned(), folder.to_owned());
        library!(self, |library| library.move_to(path, folder))
    }

    fn delete(&self, path: &str) -> SourceReply<()> {
        let path = path.to_owned();
        library!(self, |library| library.delete(path))
    }

    fn create_folder(&self, parent: &str, name: &str) -> SourceReply<String> {
        let (parent, name) = (parent.to_owned(), name.to_owned());
        library!(self, |library| library.create_folder(parent, name))
    }

    fn rename_folder(&self, path: &str, name: &str) -> SourceReply<String> {
        let (path, name) = (path.to_owned(), name.to_owned());
        library!(self, |library| library.rename_folder(path, name))
    }

    fn move_folder(&self, path: &str, into: &str) -> SourceReply<String> {
        let (path, into) = (path.to_owned(), into.to_owned());
        library!(self, |library| library.move_folder(path, into))
    }

    fn folder_contents(&self, path: &str) -> SourceReply<LibraryListing> {
        let path = path.to_owned();
        library!(self, |library| library.folder_contents(path))
    }

    fn delete_folder(&self, path: &str) -> SourceReply<()> {
        let path = path.to_owned();
        library!(self, |library| library.delete_folder(path))
    }

    fn export(
        &self,
        topology: Topology,
        format: Format,
        direction: Direction,
        path: PathBuf,
    ) -> SourceReply<()> {
        let (reply, receiver) = oneshot::channel();
        let runtime = self.runtime.clone();
        runtime.spawn(async move {
            let outcome = tokio::task::spawn_blocking(move || {
                export::write_to(&topology, format, direction, &path)
            })
            .await
            .map_err(|_| SourceFailure::other("The export did not finish."))
            .and_then(|result| result.map_err(|error| SourceFailure::other(error.to_string())));
            // The caller may have gone; nobody is waiting then.
            let _ = reply.send(outcome);
        });
        receiver
    }
}

/// A topology library over a folder, answered at once on the calling thread,
/// for tests and the gallery. It is the real library, so what it answers is what
/// the application would.
pub struct FolderTopologySource {
    library: Library,
    folder: PathBuf,
}

impl FolderTopologySource {
    /// Open the library at `folder`, which is made when it is missing.
    ///
    /// # Errors
    ///
    /// [`LibraryError`] when the folder cannot be made or read.
    pub fn open(folder: PathBuf) -> Result<Self, LibraryError> {
        Ok(Self {
            library: Library::open(folder.clone())?,
            folder,
        })
    }

    /// The library itself, so a test can change the folder the way another
    /// program would.
    #[must_use]
    pub const fn library(&self) -> &Library {
        &self.library
    }
}

fn answered<T: Send + 'static>(outcome: Result<T, LibraryError>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    // The receiver is held by the caller; a dropped one means nobody waits.
    let _ = reply.send(outcome.map_err(|error| SourceFailure::other(error.to_string())));
    receiver
}

impl TopologySource for FolderTopologySource {
    fn folder(&self) -> PathBuf {
        self.folder.clone()
    }

    fn list(&self) -> SourceReply<LibraryListing> {
        answered(self.library.list())
    }

    fn read(&self, at: TopologyLocation) -> SourceReply<LoadedTopology> {
        answered(self.library.read(&at))
    }

    fn write(
        &self,
        at: TopologyLocation,
        topology: Topology,
        expected: Option<FileVersion>,
    ) -> SourceReply<FileVersion> {
        answered(self.library.write(&at, &topology, expected))
    }

    fn create(&self, folder: &str, name: &str) -> SourceReply<TopologyEntry> {
        answered(self.library.create(folder, name))
    }

    fn rename(&self, path: &str, name: &str) -> SourceReply<String> {
        answered(self.library.rename(path, name))
    }

    fn move_to(&self, path: &str, folder: &str) -> SourceReply<String> {
        answered(self.library.move_to(path, folder))
    }

    fn delete(&self, path: &str) -> SourceReply<()> {
        answered(self.library.delete(path))
    }

    fn create_folder(&self, parent: &str, name: &str) -> SourceReply<String> {
        answered(self.library.create_folder(parent, name))
    }

    fn rename_folder(&self, path: &str, name: &str) -> SourceReply<String> {
        answered(self.library.rename_folder(path, name))
    }

    fn move_folder(&self, path: &str, into: &str) -> SourceReply<String> {
        answered(self.library.move_folder(path, into))
    }

    fn folder_contents(&self, path: &str) -> SourceReply<LibraryListing> {
        answered(self.library.folder_contents(path))
    }

    fn delete_folder(&self, path: &str) -> SourceReply<()> {
        answered(self.library.delete_folder(path))
    }

    fn export(
        &self,
        topology: Topology,
        format: Format,
        direction: Direction,
        path: PathBuf,
    ) -> SourceReply<()> {
        let (reply, receiver) = oneshot::channel();
        let outcome = export::write_to(&topology, format, direction, &path)
            .map_err(|error| SourceFailure::other(error.to_string()));
        let _ = reply.send(outcome);
        receiver
    }
}
