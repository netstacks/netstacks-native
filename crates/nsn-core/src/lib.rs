//! Domain types shared by the UI and backends.

#![forbid(unsafe_code)]

pub mod assistant;
pub mod capabilities;
pub mod error;
pub mod file;
pub mod patch;
pub mod records;
pub mod secret;
pub mod target;
pub mod topology;

pub use assistant::*;
pub use capabilities::Capabilities;
pub use error::{Acted, BackendError, ConnectError, ControllerError, NextAction, Page, UserFacing};
pub use file::{FileEntry, FileKind};
pub use patch::{Patch, RequiredPatch};
pub use records::*;
pub use secret::Secret;
pub use target::*;
pub use topology::*;
