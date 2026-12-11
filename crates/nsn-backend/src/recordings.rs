//! Asciicast recording catalogue and playback streams.

use async_trait::async_trait;
use std::path::Path;

use nsn_core::{BackendError, Recording, SessionId};
use tokio::sync::mpsc;

/// One timed output item from an asciicast recording.
#[derive(Clone)]
pub enum RecordingEvent {
    /// Output bytes to feed into a fresh playback `TerminalModel`.
    Output {
        /// Milliseconds from the start of the recording.
        elapsed_ms: u64,
        /// Recorded, sanitized device output.
        bytes: Vec<u8>,
    },
    /// Resize the playback terminal before the output that follows.
    Resize {
        /// Milliseconds from the start of the recording.
        elapsed_ms: u64,
        /// New terminal width.
        columns: u16,
        /// New terminal height.
        rows: u16,
    },
    /// Playback reached the end of the recording.
    Finished,
}

/// A recording metadata row and its timed playback stream.
pub struct RecordingPlayback {
    /// Recording being played.
    pub recording: Recording,
    /// Timed output or a typed playback error.
    pub events: mpsc::Receiver<Result<RecordingEvent, BackendError>>,
}

/// Lists and plays local or controller-recorded terminal sessions.
#[async_trait]
pub trait RecordingStore: Send + Sync {
    /// List recordings newest first.
    async fn list(&self) -> Result<Vec<Recording>, BackendError>;

    /// Open one recording for timed playback in a fresh terminal tab.
    async fn playback(&self, id: &str) -> Result<RecordingPlayback, BackendError>;

    /// Start recording the open session `session` at `columns` by `rows`, under
    /// `name`.
    async fn start(
        &self,
        session: &SessionId,
        name: String,
        columns: u16,
        rows: u16,
    ) -> Result<Recording, BackendError>;

    /// Stop recording the open session `session` and return its final row.
    async fn stop(&self, session: &SessionId) -> Result<Option<Recording>, BackendError>;

    /// Give a recording another display name.
    async fn rename(&self, id: &str, name: &str) -> Result<(), BackendError>;

    /// Delete a recording and its file.
    async fn delete(&self, id: &str) -> Result<(), BackendError>;

    /// Copy a recording's `.cast` file to `destination`.
    async fn export(&self, id: &str, destination: &Path) -> Result<(), BackendError>;
}
