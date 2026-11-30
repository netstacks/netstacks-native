//! The window layout kept between runs: windows, bounds, tabs and panes.

use async_trait::async_trait;
use nsn_core::BackendError;

/// Where the layout of the last run is kept.
///
/// The backend stores the definition as the opaque text it is given; its shape
/// belongs to the UI that writes and reads it. One layout is kept: saving
/// replaces the last one. Every call runs on the runtime.
#[async_trait]
pub trait LayoutStore: Send + Sync {
    /// The saved definition, or `None` when none was saved yet.
    async fn load(&self) -> Result<Option<String>, BackendError>;

    /// Replace the saved definition with `definition`.
    async fn save(&self, definition: String) -> Result<(), BackendError>;
}
