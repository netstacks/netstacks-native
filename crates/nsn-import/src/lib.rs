//! Importers for other tools' session files (`docs/11` M2-T16): `SecureCRT` XML,
//! `PuTTY` sessions and `.reg` exports, an OpenSSH `ssh_config` and an OpenSSH
//! `known_hosts`.
//!
//! The parsers are pure functions over text. They never read a password, a key
//! file or any secret, and nothing here writes to the files it reads. A parse
//! gives a [`Preview`] of [`ImportSession`]s for the person to choose from;
//! [`Preview::rows`] turns the chosen ones into the [`ImportRow`]s a backend
//! creates. [`load`] is the only part that touches the disk, and only to read.
#![forbid(unsafe_code)]

mod known_hosts;
mod load;
mod model;
mod openssh;
mod putty;
mod securecrt;

pub use known_hosts::{KnownHostKey, KnownHosts, parse_known_hosts, parse_old_app_known_hosts};
pub use load::{Source, default_path, load, read_known_hosts};
pub use model::{
    ImportError, ImportRow, ImportSession, Parity, Preview, SerialLine, StopBits, Target,
};
pub use openssh::parse_ssh_config;
pub use putty::{parse_putty_files, parse_putty_reg};
pub use securecrt::parse_securecrt;
