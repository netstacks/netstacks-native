//! Paste presets: ordered clean-up steps for the paste review (`docs/11` M2-T13).

use async_trait::async_trait;
use nsn_core::{BackendError, PastePreset};

/// The fields of a paste preset the user edits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PastePresetDraft {
    /// The name; must not be blank.
    pub name: String,
    /// The step ids; stored in the order the steps run.
    pub steps: Vec<String>,
    /// The CLI flavour ids the preset is picked for. A flavour picks one preset
    /// only: saving takes it from the others.
    pub auto_for: Vec<String>,
}

/// The paste presets of one backend.
///
/// Every call runs on the runtime; the UI never waits on one.
#[async_trait]
pub trait PastePresets: Send + Sync {
    /// Every preset, in list order.
    async fn list(&self) -> Result<Vec<PastePreset>, BackendError>;

    /// Create a preset (`id` is none) or replace the fields of one, and return
    /// it. A blank name, an unknown step or an unknown flavour is
    /// `InvalidInput`; an unknown `id` is `NotFound`.
    async fn save(
        &self,
        id: Option<&str>,
        draft: PastePresetDraft,
    ) -> Result<PastePreset, BackendError>;

    /// Delete a preset. A built-in preset is never deleted; the answer is
    /// `false` for it and for an unknown id.
    async fn delete(&self, id: &str) -> Result<bool, BackendError>;

    /// Put the built-in presets back as shipped. The user's own stay.
    async fn restore_built_ins(&self) -> Result<(), BackendError>;
}
