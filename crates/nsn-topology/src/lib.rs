#![forbid(unsafe_code)]
//! Topology files for `NetStacks` (`docs/12` M3-T10).
//!
//! A topology is a plain `.drawio` file (owner, 2026-12-13: no topology data in
//! the database). This crate holds the model with stable ids, reading and
//! writing the file, the matching of discovered devices to the file's, and the
//! folder library. It has no toolkit and no database dependency.

pub mod drawio;
pub mod export;
pub mod identity;
pub mod ids;
pub mod layout;
pub mod library;
pub mod model;
pub mod style;
pub mod svg;
pub mod xml;

pub use identity::{Candidate, Match, Observed};
pub use layout::{Direction, place};
pub use library::{
    EXTENSION, FileVersion, Library, LibraryError, LibraryListing, LoadedTopology, TopologyEntry,
    TopologyLocation,
};
pub use model::{
    Device, DeviceDraft, DeviceKind, Endpoint, Geometry, Link, Protocol, State, Timestamp, Topology,
};
