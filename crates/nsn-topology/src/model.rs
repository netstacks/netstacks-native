//! The topology model: devices and links with stable ids.
//!
//! Everything here lives in a `.drawio` file (`crate::drawio`); nothing else
//! persists it (owner, 2026-12-13: no topology data in the database).

use std::collections::BTreeSet;

use crate::ids::{DEVICE_PREFIX, LINK_PREFIX, mint};
use crate::xml::Element;

/// Seconds since the Unix epoch, UTC.
pub type Timestamp = i64;

/// The kind of a device, from the old app's list (`topology.ts:294-318`, commit
/// `f3d2a9f9` of `netstacks-terminal`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    /// A router.
    Router,
    /// A switch.
    Switch,
    /// A firewall.
    Firewall,
    /// A server.
    Server,
    /// A cloud or an outside network.
    Cloud,
    /// A wireless access point.
    AccessPoint,
    /// A load balancer.
    LoadBalancer,
    /// A WAN optimiser.
    WanOptimizer,
    /// A voice gateway.
    VoiceGateway,
    /// A wireless controller.
    WirelessController,
    /// A storage array.
    Storage,
    /// A virtual machine or appliance.
    Virtual,
    /// An SD-WAN edge.
    SdWan,
    /// An Internet-of-Things device.
    Iot,
    /// Not known.
    #[default]
    Unknown,
}

impl DeviceKind {
    /// Every kind, in the old app's order.
    pub const ALL: [DeviceKind; 15] = [
        Self::Router,
        Self::Switch,
        Self::Firewall,
        Self::Server,
        Self::Cloud,
        Self::AccessPoint,
        Self::LoadBalancer,
        Self::WanOptimizer,
        Self::VoiceGateway,
        Self::WirelessController,
        Self::Storage,
        Self::Virtual,
        Self::SdWan,
        Self::Iot,
        Self::Unknown,
    ];

    /// The name written to the file (the old app's wire name).
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Router => "router",
            Self::Switch => "switch",
            Self::Firewall => "firewall",
            Self::Server => "server",
            Self::Cloud => "cloud",
            Self::AccessPoint => "access-point",
            Self::LoadBalancer => "load-balancer",
            Self::WanOptimizer => "wan-optimizer",
            Self::VoiceGateway => "voice-gateway",
            Self::WirelessController => "wireless-controller",
            Self::Storage => "storage",
            Self::Virtual => "virtual",
            Self::SdWan => "sd-wan",
            Self::Iot => "iot",
            Self::Unknown => "unknown",
        }
    }

    /// The kind written as `key`; an unrecognised name reads as `Unknown`.
    #[must_use]
    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|kind| kind.key() == key.trim())
            .unwrap_or(Self::Unknown)
    }
}

/// Whether a device or link was seen in the last discovery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Seen.
    #[default]
    Present,
    /// Not seen any more. Kept in the file, greyed, never deleted.
    Vanished,
}

impl State {
    /// The name written to the file.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Vanished => "vanished",
        }
    }

    pub(crate) fn from_key(key: &str) -> Self {
        if key.trim() == "vanished" {
            Self::Vanished
        } else {
            Self::Present
        }
    }
}

/// A cell's place and size in the drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// One device.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// `ns-dev-<uuid>`, assigned once.
    pub id: String,
    /// The label.
    pub name: String,
    /// The kind.
    pub kind: DeviceKind,
    /// The management address.
    pub address: Option<String>,
    /// The LLDP or CDP chassis id.
    pub chassis_id: Option<String>,
    /// The saved session this device links to.
    pub session_id: Option<String>,
    /// The vendor.
    pub vendor: Option<String>,
    /// The platform or model.
    pub platform: Option<String>,
    /// When it was first seen.
    pub first_seen: Option<Timestamp>,
    /// When it was last seen.
    pub last_seen: Option<Timestamp>,
    /// Seen or vanished.
    pub state: State,
    /// Where it is drawn; `None` until it is placed.
    pub geometry: Option<Geometry>,
    /// The cell's `style`, as draw.io keeps it.
    pub style: Option<String>,
    /// Attributes on the `<object>` that `NetStacks` does not own, kept as they were.
    pub extra: Vec<(String, String)>,
}

/// What a new device is made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceDraft {
    /// The label.
    pub name: String,
    /// The kind.
    pub kind: DeviceKind,
    /// The management address.
    pub address: Option<String>,
    /// The chassis id.
    pub chassis_id: Option<String>,
    /// The saved session link.
    pub session_id: Option<String>,
    /// The vendor.
    pub vendor: Option<String>,
    /// The platform.
    pub platform: Option<String>,
}

/// One end of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// The device id.
    pub device: String,
    /// The interface name, as the device reports it.
    pub interface: String,
}

impl Endpoint {
    /// An end on `device` at `interface`.
    #[must_use]
    pub fn new(device: &str, interface: &str) -> Self {
        Self {
            device: device.to_owned(),
            interface: interface.to_owned(),
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.device == other.device
            && self
                .interface
                .trim()
                .eq_ignore_ascii_case(other.interface.trim())
    }
}

/// How a link was learned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Protocol {
    /// Link Layer Discovery Protocol.
    Lldp,
    /// Cisco Discovery Protocol.
    Cdp,
    /// A traceroute hop.
    Traceroute,
    /// Drawn by hand.
    #[default]
    Manual,
}

impl Protocol {
    /// The name written to the file.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Lldp => "lldp",
            Self::Cdp => "cdp",
            Self::Traceroute => "traceroute",
            Self::Manual => "manual",
        }
    }

    pub(crate) fn from_key(key: &str) -> Self {
        match key.trim() {
            "lldp" => Self::Lldp,
            "cdp" => Self::Cdp,
            "traceroute" => Self::Traceroute,
            _ => Self::Manual,
        }
    }
}

/// One link between two devices.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// `ns-link-<uuid>`, assigned once.
    pub id: String,
    /// One end.
    pub a: Endpoint,
    /// The other end.
    pub b: Endpoint,
    /// How it was learned.
    pub protocol: Protocol,
    /// When it was first seen.
    pub first_seen: Option<Timestamp>,
    /// When it was last seen.
    pub last_seen: Option<Timestamp>,
    /// Seen or vanished.
    pub state: State,
    /// The edge's `style`.
    pub style: Option<String>,
    /// The edge's label as draw.io holds it.
    pub label: Option<String>,
    /// Attributes on the `<object>` that `NetStacks` does not own.
    pub extra: Vec<(String, String)>,
}

/// A topology: what a `.drawio` file holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Topology {
    /// The diagram's name (the file name without its extension).
    pub name: String,
    /// The topology's own id, `ns-topo-<uuid>`.
    pub id: String,
    /// When discovery last ran.
    pub discovered_at: Option<Timestamp>,
    /// The devices.
    pub devices: Vec<Device>,
    /// The links.
    pub links: Vec<Link>,
    /// Every device and link id the file has ever held.
    pub ids_ever: BTreeSet<String>,
    /// Ids that were in the file and are no longer: the user removed them, and
    /// discovery must not bring them back by the same id.
    pub ids_removed: BTreeSet<String>,
    /// Cells `NetStacks` did not make, kept as they were.
    pub other_cells: Vec<Element>,
    /// The `mxfile`, `diagram` and `mxGraphModel` attributes and other pages.
    pub(crate) frame: Frame,
}

/// What the file holds around the cells, kept so a save changes nothing else.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Frame {
    pub(crate) mxfile: Vec<(String, String)>,
    pub(crate) diagram_id: Option<String>,
    pub(crate) graph: Vec<(String, String)>,
    pub(crate) other_pages: Vec<Element>,
}

impl Topology {
    /// An empty topology called `name`.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            id: mint("ns-topo-", &BTreeSet::new()),
            discovered_at: None,
            devices: Vec::new(),
            links: Vec::new(),
            ids_ever: BTreeSet::new(),
            ids_removed: BTreeSet::new(),
            other_cells: Vec::new(),
            frame: Frame::default(),
        }
    }

    fn taken(&self) -> BTreeSet<String> {
        let mut taken = self.ids_ever.clone();
        taken.extend(self.ids_removed.iter().cloned());
        taken.extend(self.devices.iter().map(|device| device.id.clone()));
        taken.extend(self.links.iter().map(|link| link.id.clone()));
        taken
    }

    /// Add a device with a fresh id, seen at `now`, and return its id.
    pub fn add_device(&mut self, draft: DeviceDraft, now: Timestamp) -> String {
        let id = mint(DEVICE_PREFIX, &self.taken());
        self.ids_ever.insert(id.clone());
        self.devices.push(Device {
            id: id.clone(),
            name: draft.name,
            kind: draft.kind,
            address: draft.address,
            chassis_id: draft.chassis_id,
            session_id: draft.session_id,
            vendor: draft.vendor,
            platform: draft.platform,
            first_seen: Some(now),
            last_seen: Some(now),
            state: State::Present,
            geometry: None,
            style: None,
            extra: Vec::new(),
        });
        id
    }

    /// The device with `id`.
    #[must_use]
    pub fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|device| device.id == id)
    }

    /// The link between `a` and `b`, in either order.
    #[must_use]
    pub fn find_link(&self, a: &Endpoint, b: &Endpoint) -> Option<&Link> {
        self.links
            .iter()
            .find(|link| (link.a.same(a) && link.b.same(b)) || (link.a.same(b) && link.b.same(a)))
    }

    /// Add the link between `a` and `b`, or mark the existing one seen at `now`.
    /// Returns its id, or `None` when an end names a device not in the topology
    /// or both ends are the same.
    pub fn add_link(
        &mut self,
        a: Endpoint,
        b: Endpoint,
        protocol: Protocol,
        now: Timestamp,
    ) -> Option<String> {
        if self.device(&a.device).is_none() || self.device(&b.device).is_none() || a.same(&b) {
            return None;
        }
        if let Some(existing) = self.find_link(&a, &b).map(|link| link.id.clone()) {
            if let Some(link) = self.links.iter_mut().find(|link| link.id == existing) {
                link.last_seen = Some(now);
                link.state = State::Present;
            }
            return Some(existing);
        }
        let id = mint(LINK_PREFIX, &self.taken());
        self.ids_ever.insert(id.clone());
        self.links.push(Link {
            id: id.clone(),
            a,
            b,
            protocol,
            first_seen: Some(now),
            last_seen: Some(now),
            state: State::Present,
            style: None,
            label: None,
            extra: Vec::new(),
        });
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> DeviceDraft {
        DeviceDraft {
            name: name.to_owned(),
            ..DeviceDraft::default()
        }
    }

    #[test]
    fn the_kinds_are_the_old_fifteen_and_round_trip() {
        assert_eq!(DeviceKind::ALL.len(), 15);
        for kind in DeviceKind::ALL {
            assert_eq!(DeviceKind::from_key(kind.key()), kind);
        }
        assert_eq!(DeviceKind::from_key("toaster"), DeviceKind::Unknown);
    }

    #[test]
    fn a_link_is_one_link_in_either_direction() {
        let mut topology = Topology::new("t");
        let a = topology.add_device(named("a"), 1);
        let b = topology.add_device(named("b"), 1);
        let first = topology
            .add_link(
                Endpoint::new(&a, "Gi0/1"),
                Endpoint::new(&b, "Gi0/2"),
                Protocol::Lldp,
                2,
            )
            .unwrap();
        let again = topology
            .add_link(
                Endpoint::new(&b, "gi0/2"),
                Endpoint::new(&a, "Gi0/1"),
                Protocol::Cdp,
                3,
            )
            .unwrap();
        assert_eq!(first, again);
        assert_eq!(topology.links.len(), 1);
        assert_eq!(topology.links[0].last_seen, Some(3));
        let other = topology
            .add_link(
                Endpoint::new(&a, "Gi0/3"),
                Endpoint::new(&b, "Gi0/2"),
                Protocol::Lldp,
                3,
            )
            .unwrap();
        assert_ne!(first, other);
    }

    #[test]
    fn a_link_needs_two_devices_that_exist() {
        let mut topology = Topology::new("t");
        let a = topology.add_device(named("a"), 1);
        assert!(
            topology
                .add_link(
                    Endpoint::new(&a, "x"),
                    Endpoint::new("ns-dev-missing", "y"),
                    Protocol::Lldp,
                    1
                )
                .is_none()
        );
        assert!(
            topology
                .add_link(
                    Endpoint::new(&a, "x"),
                    Endpoint::new(&a, "x"),
                    Protocol::Lldp,
                    1
                )
                .is_none()
        );
    }

    #[test]
    fn an_id_is_never_reused_after_the_device_is_gone() {
        let mut topology = Topology::new("t");
        let gone = topology.add_device(named("a"), 1);
        topology.devices.clear();
        assert!(topology.ids_ever.contains(&gone));
        for _ in 0..50 {
            let id = topology.add_device(named("b"), 2);
            assert_ne!(id, gone);
        }
    }
}
