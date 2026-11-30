//! Backend-neutral topology and discovery data.

use crate::SessionId;

/// Summary used by the topology snapshot picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopologySnapshotSummary {
    /// Stable backend-local snapshot identifier.
    pub id: String,
    /// Display name.
    pub name: String,
}

/// One complete topology graph.
///
/// `definition` uses the UI's versioned ADR-0014 canvas grammar. It is not a
/// controller API shape; controller backends translate contract nodes and edges
/// into this grammar before returning it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopologySnapshot {
    /// Stable backend-local snapshot identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Versioned canvas grammar containing nodes, links, and annotations.
    pub definition: String,
}

/// A user-editable arrangement over a topology snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopologyView {
    /// Existing view identifier, or `None` when creating a view.
    pub id: Option<String>,
    /// Display name.
    pub name: String,
    /// Snapshot whose facts this view arranges.
    pub snapshot_id: String,
    /// Expected optimistic revision, or `None` when creating a view.
    pub revision: Option<u64>,
    /// Versioned canvas grammar containing positions, styles, and annotations.
    pub definition: String,
}

/// Input needed to launch a discovery operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscoveryRequest {
    /// Run local CLI/SNMP neighbour discovery through an existing session.
    Session(SessionId),
    /// Launch a controller discovery definition.
    Definition(String),
}

/// One discovered target shown in the progress popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryTarget {
    /// Address or controller target identifier, with no credential material.
    pub address: String,
    /// UI-safe discovery status.
    pub status: String,
}
