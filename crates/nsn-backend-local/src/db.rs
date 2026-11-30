//! SQLite work on the blocking pool, and the error mapping shared by the services.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use nsn_core::{Acted, BackendError};
use nsn_log::warn;
use nsn_store::{Store, StoreError};
use nsn_vault::{SharedStore, VaultError};

/// A correlation id for a log line and the error that reports it.
pub(crate) fn correlation_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("{nanos:x}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Seconds since the Unix epoch, as the store records timestamps.
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// The shared store, used only from the blocking pool.
#[derive(Clone)]
pub(crate) struct Db {
    store: SharedStore,
}

impl Db {
    pub(crate) fn new(store: SharedStore) -> Self {
        Self { store }
    }

    /// Run `work` against the store on the blocking pool.
    ///
    /// `operation` names the action for the error shown to the user. A failure
    /// is logged with a correlation id and carries no store detail.
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        operation: &'static str,
        work: impl FnOnce(&Store) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, BackendError> {
        let store = self.store.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let guard = store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            work(&guard)
        })
        .await;
        match joined {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => {
                let correlation_id = correlation_id();
                warn!(operation = operation, correlation_id = %correlation_id, error = %error, "store operation failed");
                Err(BackendError::OperationFailed {
                    operation: operation.to_owned(),
                    correlation_id,
                    acted: Acted::Nothing,
                })
            }
            Err(_) => {
                let correlation_id = correlation_id();
                warn!(operation = operation, correlation_id = %correlation_id, "store task did not finish");
                Err(BackendError::OperationFailed {
                    operation: operation.to_owned(),
                    correlation_id,
                    acted: Acted::Partial,
                })
            }
        }
    }
}

/// Map a vault failure to the error the UI reacts to.
///
/// A locked vault is the typed [`BackendError::VaultLocked`]; everything else
/// is logged by code and reported with a correlation id.
pub(crate) fn vault_error(error: &VaultError) -> BackendError {
    use nsn_core::UserFacing;

    match error {
        VaultError::Locked => BackendError::VaultLocked,
        VaultError::NotCreated => BackendError::NotFound {
            resource: "vault".to_owned(),
        },
        other => {
            let correlation_id = correlation_id();
            warn!(code = other.code(), correlation_id = %correlation_id, "vault operation failed");
            BackendError::OperationFailed {
                operation: "vault access".to_owned(),
                correlation_id,
                acted: Acted::Nothing,
            }
        }
    }
}
