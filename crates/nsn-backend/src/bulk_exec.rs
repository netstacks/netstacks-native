//! Broadcast Command: one command run on many saved sessions (`docs/11` M2-T12).

use async_trait::async_trait;
use nsn_core::{BackendError, BulkEvent, BulkRequest};
use tokio::sync::mpsc;

/// Runs a command on each target over its own connection and exec channel.
///
/// Served by the Local backend only: a controller has no bulk surface until its
/// relay contract exists (`docs/11` open question 3), so it returns `None`.
#[async_trait]
pub trait BulkExec: Send + Sync {
    /// Start `request` and return the events as they happen: first the targets
    /// left out or held, then one `Finished` per target as it ends. The
    /// receiver closes when every target has ended; dropping it stops the
    /// targets still running.
    ///
    /// Every target logs in as a terminal would (its credential profile, jump
    /// chain and trusted host keys) but never asks the user anything: an
    /// untrusted or changed host key, or a missing secret, ends that target.
    async fn run(&self, request: BulkRequest) -> Result<mpsc::Receiver<BulkEvent>, BackendError>;
}
