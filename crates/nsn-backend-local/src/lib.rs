//! Standalone backend: saved sessions, credentials, host keys and terminals.
//!
//! [`LocalBackend`] implements `nsn_backend::Backend` over `nsn-store`,
//! `nsn-vault`, `nsn-ssh` and `nsn-term`, including the SFTP file browser and
//! session recordings, the assistant (M3-T3) and the topology file library (`.drawio`
//! files in a folder beside the database).
//! Every SQLite statement and vault operation runs on the blocking pool, and
//! secrets are resolved inside the session task, never on the UI thread.

#![forbid(unsafe_code)]

mod ai_settings;
mod assistant;
mod backend;
mod bulk_exec;
mod cast;
mod catalog;
mod clips;
mod credentials;
mod data_files;
mod db;
mod enrich;
mod files;
mod guard;
mod highlights;
mod host_keys;
mod import_rows;
mod jump;
mod layouts;
mod local_shell;
mod mapped_keys;
mod netstacks;
mod paste_presets;
mod recordings;
mod serial;
mod session;
mod session_files;
mod session_log;
mod settings;
mod snippets;
mod ssh;
mod telnet;
mod terminals;
mod topology;
mod tunnels;
mod vault_service;
mod workspace_state;

pub use backend::{LocalBackend, capabilities_for};
pub use netstacks::ImportPlaces;
