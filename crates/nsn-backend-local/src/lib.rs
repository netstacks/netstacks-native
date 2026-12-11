//! Standalone backend: saved sessions, credentials, host keys and terminals.
//!
//! [`LocalBackend`] implements `nsn_backend::Backend` over `nsn-store`,
//! `nsn-vault`, `nsn-ssh` and `nsn-term`, including the SFTP file browser.
//! Topology, the assistant and recordings are later milestones and are absent
//! (`None`), never stubbed.
//! Every SQLite statement and vault operation runs on the blocking pool, and
//! secrets are resolved inside the session task, never on the UI thread.

#![forbid(unsafe_code)]

mod backend;
mod catalog;
mod clips;
mod credentials;
mod db;
mod enrich;
mod files;
mod guard;
mod highlights;
mod host_keys;
mod jump;
mod layouts;
mod local_shell;
mod session;
mod settings;
mod snippets;
mod ssh;
mod telnet;
mod terminals;
mod tunnels;
mod vault_service;

pub use backend::{LocalBackend, capabilities_for};
