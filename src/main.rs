//! The `NetStacks` native desktop application.
//!
//! `main` builds the tokio runtime, opens the store in the platform data
//! directory, starts the rotating log file, builds the vault and the local
//! backend, and hands the resulting [`AppCore`] to the UI, which owns the main
//! thread from then on (`docs/01` §9).

#![forbid(unsafe_code)]

use std::fmt::Display;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use nsn_backend::{AppCore, Backend, WakeHub};
use nsn_backend_local::LocalBackend;
use nsn_store::DataDir;
use nsn_vault::{OsKeychain, Vault};

/// Most runtime worker threads (`docs/01` §5).
const MAX_WORKERS: usize = 8;

fn main() -> ExitCode {
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("NetStacks could not start: {message}");
            ExitCode::FAILURE
        }
    }
}

fn start() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(
            std::thread::available_parallelism().map_or(2, |cores| cores.get().min(MAX_WORKERS)),
        )
        .thread_name("nsn-runtime")
        .enable_all()
        .build()
        .map_err(reason("the runtime"))?;
    let data = DataDir::current().map_err(reason("the data directory"))?;
    let store = Arc::new(Mutex::new(data.open_store().map_err(reason("the store"))?));
    // Opening the store created the data directories with private permissions;
    // the log goes into one of them. Logging is a convenience: without it the
    // application still runs.
    let _log = match nsn_log::init(&data.logs_dir()) {
        Ok(guard) => Some(guard),
        Err(error) => {
            eprintln!("NetStacks is running without a log file: {error}");
            None
        }
    };
    nsn_log::info!(version = env!("CARGO_PKG_VERSION"), "NetStacks started");
    let vault = Vault::new(store.clone(), Arc::new(OsKeychain::new()));
    let wake = Arc::new(WakeHub::new());
    let local: Arc<dyn Backend> = Arc::new(LocalBackend::new(
        &store,
        vault,
        wake.clone(),
        data.sftp_edit_dir(),
    ));
    let core = AppCore::new(vec![local], runtime.handle().clone(), wake);
    nsn_ui::run(&core);
    // Keep the runtime alive for as long as the UI runs.
    drop(runtime);
    Ok(())
}

fn reason<E: Display>(what: &'static str) -> impl FnOnce(E) -> String {
    move |error| format!("{what} failed: {error}")
}
