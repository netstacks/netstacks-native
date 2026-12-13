//! Clipboard history: scrubbed copies from terminal tabs, with provenance.

use async_trait::async_trait;
use nsn_core::BackendError;

/// Where a clip came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClipOrigin {
    /// The user copied a selection in the terminal.
    Selection,
    /// The device wrote the clipboard with OSC 52.
    Osc52,
}

impl ClipOrigin {
    /// The stable name stored in `clips.source` and shown in the history.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::Osc52 => "osc52",
        }
    }

    /// The origin named by `name`, if it is one.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Selection, Self::Osc52]
            .into_iter()
            .find(|origin| origin.as_str() == name)
    }
}

/// Text the user copied from a terminal tab, before scrubbing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClipCopy {
    /// The copied text as it left the terminal.
    pub content: String,
    /// How it was copied.
    pub origin: ClipOrigin,
    /// The tab's title when it was copied.
    pub tab: String,
}

/// One entry of the history as the UI shows it. The content is already scrubbed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClipEntry {
    /// Stable identifier.
    pub id: String,
    /// Scrubbed text, inserted through the paste path.
    pub content: String,
    /// How it was copied.
    pub origin: ClipOrigin,
    /// The title of the tab it was copied from.
    pub tab: String,
    /// Seconds since the Unix epoch when it was copied.
    pub copied_at: i64,
    /// Whether retention must keep it.
    pub pinned: bool,
}

/// The clipboard history of one backend.
///
/// Every call runs on the runtime; the UI never waits on one. Content is
/// scrubbed with the credentials-only scrubber before it is stored, so a clip
/// never holds a credential form `docs/03` §4.3 names.
#[async_trait]
pub trait ClipboardHistory: Send + Sync {
    /// Scrub `copy`, store it, apply retention, and return the stored entry, or
    /// `None` when there was nothing worth keeping (blank, or larger than the
    /// history stores).
    async fn record(&self, copy: ClipCopy) -> Result<Option<ClipEntry>, BackendError>;

    /// Every entry: pinned first, then newest first.
    async fn list(&self) -> Result<Vec<ClipEntry>, BackendError>;

    /// Pin or unpin an entry. Returns whether it exists.
    async fn set_pinned(&self, id: &str, pinned: bool) -> Result<bool, BackendError>;

    /// Delete an entry. Returns whether it existed.
    async fn delete(&self, id: &str) -> Result<bool, BackendError>;

    /// Delete every unpinned entry and return how many were deleted. Pinned
    /// entries stay.
    async fn clear_unpinned(&self) -> Result<usize, BackendError>;
}
