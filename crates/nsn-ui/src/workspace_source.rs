//! Where the application state and the saved layouts live, as the UI sees
//! them (`docs/11` M2-T14).
//!
//! The UI never waits on SQLite. Each call starts the work and returns a
//! [`SourceReply`] that the caller awaits on the GPUI foreground. Production
//! uses [`BackendWorkspaceSource`]; tests and the gallery use
//! [`FakeWorkspaceSource`], which answers at once from memory.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use nsn_backend::{AppCore, Backend, SavedLayoutInfo};
use nsn_core::{BackendError, BackendIdentity};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::sessions_source::{SourceFailure, SourceReply};

/// The workspace operations the shell and the settings window use.
pub trait WorkspaceSource {
    /// The text kept under `key`, if any.
    fn state(&self, key: &str) -> SourceReply<Option<String>>;

    /// Keep `value` under `key`.
    fn set_state(&self, key: &str, value: String) -> SourceReply<()>;

    /// The saved layouts by name.
    fn layouts(&self) -> SourceReply<Vec<SavedLayoutInfo>>;

    /// Save `definition` as a layout called `name`.
    fn save_layout(&self, name: String, definition: String) -> SourceReply<SavedLayoutInfo>;

    /// The definition of layout `id`, if there is such a layout.
    fn layout(&self, id: &str) -> SourceReply<Option<String>>;

    /// Rename layout `id`.
    fn rename_layout(&self, id: &str, name: String) -> SourceReply<()>;

    /// Delete layout `id`.
    fn delete_layout(&self, id: &str) -> SourceReply<()>;
}

/// The workspace state of one backend, run on the application runtime.
pub struct BackendWorkspaceSource {
    backend: Arc<dyn Backend>,
    runtime: Handle,
}

impl BackendWorkspaceSource {
    /// The local backend's workspace state, or `None` when `core` has no local
    /// backend or it keeps none. Saved layouts and the palette's history are
    /// hidden in that case.
    #[must_use]
    pub fn local(core: &AppCore) -> Option<Self> {
        let backend = core.backend(&BackendIdentity::Local)?;
        backend.workspace_state()?;
        Some(Self {
            backend,
            runtime: core.runtime().clone(),
        })
    }

    fn reply<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, BackendError>> + Send + 'static,
    ) -> SourceReply<T> {
        let (reply, receiver) = oneshot::channel();
        self.runtime.spawn(async move {
            let outcome = work
                .await
                .map_err(|error| SourceFailure::from_backend(&error));
            // Quitting or closing the page may not wait for the answer.
            let _ = reply.send(outcome);
        });
        receiver
    }
}

fn unavailable() -> BackendError {
    BackendError::Unavailable {
        service: "the workspace state".to_owned(),
    }
}

impl WorkspaceSource for BackendWorkspaceSource {
    fn state(&self, key: &str) -> SourceReply<Option<String>> {
        let (backend, key) = (Arc::clone(&self.backend), key.to_owned());
        self.reply(async move {
            let state = backend.workspace_state().ok_or_else(unavailable)?;
            state.state(&key).await
        })
    }

    fn set_state(&self, key: &str, value: String) -> SourceReply<()> {
        let (backend, key) = (Arc::clone(&self.backend), key.to_owned());
        self.reply(async move {
            let state = backend.workspace_state().ok_or_else(unavailable)?;
            state.set_state(&key, value).await
        })
    }

    fn layouts(&self) -> SourceReply<Vec<SavedLayoutInfo>> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let state = backend.workspace_state().ok_or_else(unavailable)?;
            state.layouts().await
        })
    }

    fn save_layout(&self, name: String, definition: String) -> SourceReply<SavedLayoutInfo> {
        let backend = Arc::clone(&self.backend);
        self.reply(async move {
            let state = backend.workspace_state().ok_or_else(unavailable)?;
            state.save_layout(name, definition).await
        })
    }

    fn layout(&self, id: &str) -> SourceReply<Option<String>> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            let state = backend.workspace_state().ok_or_else(unavailable)?;
            state.layout(&id).await
        })
    }

    fn rename_layout(&self, id: &str, name: String) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            let state = backend.workspace_state().ok_or_else(unavailable)?;
            if state.rename_layout(&id, name).await? {
                Ok(())
            } else {
                Err(BackendError::NotFound {
                    resource: "the layout".to_owned(),
                })
            }
        })
    }

    fn delete_layout(&self, id: &str) -> SourceReply<()> {
        let (backend, id) = (Arc::clone(&self.backend), id.to_owned());
        self.reply(async move {
            let state = backend.workspace_state().ok_or_else(unavailable)?;
            state.delete_layout(&id).await.map(|_| ())
        })
    }
}

/// A workspace state kept in memory, for tests and the gallery.
#[derive(Default)]
pub struct FakeWorkspaceSource {
    state: RefCell<BTreeMap<String, String>>,
    layouts: RefCell<Vec<(SavedLayoutInfo, String)>>,
    next: RefCell<u32>,
}

impl FakeWorkspaceSource {
    /// An empty state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep `definition` as a layout called `name`, as if it was saved before.
    pub fn seed_layout(&self, name: &str, definition: &str) {
        let id = format!("layout-{}", self.next.replace_with(|next| *next + 1));
        self.layouts.borrow_mut().push((
            SavedLayoutInfo {
                id,
                name: name.to_owned(),
                updated_at: 1_700_000_000,
            },
            definition.to_owned(),
        ));
    }

    /// The text kept under `key`, as the backend would hold it.
    #[must_use]
    pub fn kept(&self, key: &str) -> Option<String> {
        self.state.borrow().get(key).cloned()
    }

    /// Keep `value` under `key`, as if an earlier run had.
    pub fn keep(&self, key: &str, value: &str) {
        self.state
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
    }

    /// The definition of the layout called `name`.
    #[must_use]
    pub fn definition_of(&self, name: &str) -> Option<String> {
        self.layouts
            .borrow()
            .iter()
            .find(|(info, _)| info.name == name)
            .map(|(_, definition)| definition.clone())
    }

    fn name_taken(&self, name: &str, except: Option<&str>) -> bool {
        self.layouts.borrow().iter().any(|(info, _)| {
            Some(info.id.as_str()) != except && info.name.to_lowercase() == name.to_lowercase()
        })
    }
}

fn answered<T>(outcome: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    let _ = reply.send(outcome);
    receiver
}

impl WorkspaceSource for FakeWorkspaceSource {
    fn state(&self, key: &str) -> SourceReply<Option<String>> {
        answered(Ok(self.kept(key)))
    }

    fn set_state(&self, key: &str, value: String) -> SourceReply<()> {
        self.keep(key, &value);
        answered(Ok(()))
    }

    fn layouts(&self) -> SourceReply<Vec<SavedLayoutInfo>> {
        let mut layouts: Vec<_> = self
            .layouts
            .borrow()
            .iter()
            .map(|(info, _)| info.clone())
            .collect();
        layouts.sort_by_key(|info| info.name.to_lowercase());
        answered(Ok(layouts))
    }

    fn save_layout(&self, name: String, definition: String) -> SourceReply<SavedLayoutInfo> {
        let name = name.trim().to_owned();
        if name.is_empty() || self.name_taken(&name, None) {
            return answered(Err(SourceFailure::other("Check the entered values")));
        }
        self.seed_layout(&name, &definition);
        let info = self.layouts.borrow().last().map_or_else(
            || SavedLayoutInfo {
                id: String::new(),
                name,
                updated_at: 0,
            },
            |(info, _)| info.clone(),
        );
        answered(Ok(info))
    }

    fn layout(&self, id: &str) -> SourceReply<Option<String>> {
        answered(Ok(self
            .layouts
            .borrow()
            .iter()
            .find(|(info, _)| info.id == id)
            .map(|(_, definition)| definition.clone())))
    }

    fn rename_layout(&self, id: &str, name: String) -> SourceReply<()> {
        let name = name.trim().to_owned();
        if name.is_empty() || self.name_taken(&name, Some(id)) {
            return answered(Err(SourceFailure::other("Check the entered values")));
        }
        let mut layouts = self.layouts.borrow_mut();
        match layouts.iter_mut().find(|(info, _)| info.id == id) {
            Some((info, _)) => {
                info.name = name;
                answered(Ok(()))
            }
            None => answered(Err(SourceFailure::other("The layout was not found"))),
        }
    }

    fn delete_layout(&self, id: &str) -> SourceReply<()> {
        self.layouts.borrow_mut().retain(|(info, _)| info.id != id);
        answered(Ok(()))
    }
}
