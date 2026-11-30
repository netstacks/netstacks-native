//! Asciicast recording catalogue and playback streams.

use async_trait::async_trait;
use nsn_core::{BackendError, Recording};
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
}
