//! SSH client core: connect, host-key decision, authentication chain and a PTY shell.
//!
//! The crate is a thin, typed layer over `russh`. It owns the policy that the
//! architecture documents require and nothing else:
//!
//! - modern algorithm defaults, with a per-session legacy switch that is logged;
//! - host-key verification through a caller-supplied hook, bounded by
//!   [`nsn_backend::HOST_KEY_PROMPT_TIMEOUT`];
//! - an ordered authentication chain whose interactive secrets come from an
//!   async callback and are never stored, formatted or logged;
//! - a PTY shell exposed as a byte stream with resize and a typed close reason;
//! - jump chains, port forwards and agent forwarding;
//! - SFTP on its own login or riding on a terminal's connection.

#![forbid(unsafe_code)]

mod agent;
mod auth;
mod client;
mod config;
mod error;
mod forward;
mod handler;
mod hooks;
mod sftp;
mod shell;

pub use agent::{default_agent_configured, is_reachable as agent_reachable};
pub use auth::validate_user_certificate;
pub use client::{Algorithms, ExecOutput, Hop, SshConnection, connect, connect_chain};
pub use config::{AgentLocation, AuthMethod, ConnectConfig, Keepalive, PtyRequest};
pub use error::SshError;
pub use forward::{ForwardCounters, ForwardHandle};
pub use hooks::{HostKeyHook, SecretSource};
pub use sftp::{SftpClient, SftpFailure, SftpOpener, TransferControl};
pub use shell::{ShellEvent, ShellSession};
