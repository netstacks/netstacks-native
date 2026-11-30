//! Topology snapshots, editable views, live updates, and discovery.

use async_trait::async_trait;
use nsn_core::{
    BackendError, DiscoveryRequest, DiscoveryTarget, TopologySnapshot, TopologySnapshotSummary,
    TopologyView,
};
use tokio::sync::broadcast;

/// A refreshed live topology graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopologyEvent {
    /// Complete snapshot after a local poll or controller update.
    pub snapshot: TopologySnapshot,
}

/// Progress and target events for one discovery job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscoveryEvent {
    /// Completed work units, with a total when the backend can determine it.
    Progress {
        /// Number of completed work units.
        completed: u64,
        /// Total work units, absent for an open-ended local discovery.
        total: Option<u64>,
    },
    /// One discovered target for the progress popover.
    Target(DiscoveryTarget),
    /// Discovery finished normally.
    Finished,
}

/// A running discovery operation.
pub struct DiscoveryJob {
    /// Stable backend-local job identifier.
    pub id: String,
    /// Progress and discovered-target stream.
    pub events: broadcast::Receiver<DiscoveryEvent>,
}

/// Read-only topology facts plus capability-gated views, live updates, and discovery.
#[async_trait]
pub trait TopologyService: Send + Sync {
    /// List snapshots for the snapshot picker.
    async fn list_snapshots(&self) -> Result<Vec<TopologySnapshotSummary>, BackendError>;

    /// Load one complete graph in the UI's versioned canvas grammar.
    async fn snapshot(&self, id: &str) -> Result<TopologySnapshot, BackendError>;

    /// List saved topology views and their optimistic revisions.
    async fn list_views(&self) -> Result<Vec<TopologyView>, BackendError>;

    /// Create or update a view using its optimistic revision.
    async fn save_view(&self, view: TopologyView) -> Result<TopologyView, BackendError>;

    /// Subscribe to live graph refreshes when `TOPOLOGY_LIVE` is advertised.
    fn live_events(&self) -> broadcast::Receiver<TopologyEvent>;

    /// Launch local neighbour discovery or a controller discovery definition.
    async fn discover(&self, request: DiscoveryRequest) -> Result<DiscoveryJob, BackendError>;
}
