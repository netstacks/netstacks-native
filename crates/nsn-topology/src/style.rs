//! The draw.io style of a device and a link, by kind and state.
//!
//! The shape names are draw.io's own, copied from its sidebar sources
//! (`src/main/webapp/js/diagramly/sidebar/Sidebar-Cisco.js` and `Sidebar-Network.js`
//! in `jgraph/drawio`, Apache-2.0, `dev` branch at commit `9d42d1cb`, read
//! 2026-12-13) and checked against a file the draw.io desktop app saved
//! (`tests/fixtures/drawio-desktop-save.drawio`). The sizes are the sidebar's
//! default sizes for the same shapes.
//!
//! The state of a cell (a vanished device, later a poll status) is applied by
//! [`with_state`] and nowhere else, so every writer styles it the same way.

use crate::model::{DeviceKind, State};

/// What draw.io draws for a kind: the style and the icon size.
struct Look {
    /// The `shape=` style, without the common label settings.
    style: &'static str,
    width: f64,
    height: f64,
}

const CISCO: &str = "sketch=0;html=1;pointerEvents=1;dashed=0;fillColor=#036897;strokeColor=#ffffff;strokeWidth=2;verticalLabelPosition=bottom;verticalAlign=top;align=center;outlineConnect=0;shape=mxgraph.cisco.";
const NETWORKS: &str = "html=1;outlineConnect=0;fillColor=#CCCCCC;strokeColor=#6881B3;gradientColor=none;gradientDirection=north;strokeWidth=2;verticalLabelPosition=bottom;verticalAlign=top;align=center;shape=mxgraph.networks.";
const PLAIN: &str =
    "rounded=1;whiteSpace=wrap;html=1;verticalLabelPosition=bottom;verticalAlign=top;";

/// The part of a style a kind chooses.
///
/// Kinds draw.io has a Cisco shape for use it; a load balancer, storage, a
/// virtual machine and an SD-WAN edge use its generic network shapes; an `IoT`
/// device and an unknown kind are a plain labelled rectangle (draw.io has no
/// shape for them in either sidebar).
fn look(kind: DeviceKind) -> Look {
    let cisco = |style, width, height| Look {
        style,
        width,
        height,
    };
    match kind {
        DeviceKind::Router => cisco("routers.router;", 78.0, 53.0),
        DeviceKind::Switch => cisco("switches.workgroup_switch;", 101.0, 50.0),
        DeviceKind::Firewall => cisco("security.firewall;", 29.0, 67.0),
        DeviceKind::Server => cisco("servers.standard_host;", 43.0, 62.0),
        DeviceKind::AccessPoint => cisco("misc.access_point;", 75.0, 34.0),
        DeviceKind::WanOptimizer => cisco("misc.wae;", 78.0, 54.0),
        DeviceKind::VoiceGateway => cisco("routers.ip_telephony_router;", 78.0, 69.0),
        DeviceKind::WirelessController => cisco("wireless.wlan_controller;", 101.0, 56.0),
        DeviceKind::Cloud => Look {
            style: "cloud;",
            width: 90.0,
            height: 60.0,
        },
        DeviceKind::LoadBalancer => Look {
            style: "load_balancer;",
            width: 100.0,
            height: 30.0,
        },
        DeviceKind::Storage => Look {
            style: "storage;",
            width: 100.0,
            height: 30.0,
        },
        DeviceKind::Virtual => Look {
            style: "virtual_server;",
            width: 100.0,
            height: 50.0,
        },
        DeviceKind::SdWan => Look {
            style: "router;",
            width: 100.0,
            height: 30.0,
        },
        DeviceKind::Iot | DeviceKind::Unknown => Look {
            style: "",
            width: 80.0,
            height: 60.0,
        },
    }
}

/// Whether draw.io's Cisco sidebar (and not its generic one) owns the shape.
fn is_cisco(kind: DeviceKind) -> bool {
    matches!(
        kind,
        DeviceKind::Router
            | DeviceKind::Switch
            | DeviceKind::Firewall
            | DeviceKind::Server
            | DeviceKind::AccessPoint
            | DeviceKind::WanOptimizer
            | DeviceKind::VoiceGateway
            | DeviceKind::WirelessController
    )
}

/// The style of a present device of `kind`, label below the icon.
#[must_use]
pub fn device_style(kind: DeviceKind) -> String {
    let look = look(kind);
    if look.style.is_empty() {
        PLAIN.to_owned()
    } else if is_cisco(kind) {
        format!("{CISCO}{}", look.style)
    } else {
        format!("{NETWORKS}{}", look.style)
    }
}

/// The size a device of `kind` is drawn at, in draw.io's units.
#[must_use]
pub fn device_size(kind: DeviceKind) -> (f64, f64) {
    let look = look(kind);
    (look.width, look.height)
}

/// The style of a present link: a plain line, no arrow heads.
#[must_use]
pub fn link_style() -> String {
    "endArrow=none;html=1;".to_owned()
}

/// `base` with the look of `state`: a vanished cell is dashed and faded.
#[must_use]
pub fn with_state(base: &str, state: State) -> String {
    match state {
        State::Present => base.to_owned(),
        State::Vanished => format!("{base}dashed=1;opacity=40;"),
    }
}

/// The style a device of `kind` in `state` has when the file holds no style of
/// its own for it.
#[must_use]
pub fn default_device_style(kind: DeviceKind, state: State) -> String {
    with_state(&device_style(kind), state)
}

/// The style a link in `state` has when the file holds none of its own.
#[must_use]
pub fn default_link_style(state: State) -> String {
    with_state(&link_style(), state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_style_with_its_label_below_and_a_size() {
        for kind in DeviceKind::ALL {
            let style = device_style(kind);
            assert!(style.contains("verticalLabelPosition=bottom"), "{kind:?}");
            let (width, height) = device_size(kind);
            assert!(width > 0.0 && height > 0.0);
        }
    }

    #[test]
    fn cisco_and_network_shapes_are_chosen_as_the_sidebar_names_them() {
        assert!(device_style(DeviceKind::Router).ends_with("shape=mxgraph.cisco.routers.router;"));
        assert!(
            device_style(DeviceKind::Firewall).ends_with("shape=mxgraph.cisco.security.firewall;")
        );
        assert!(device_style(DeviceKind::Cloud).ends_with("shape=mxgraph.networks.cloud;"));
        assert!(device_style(DeviceKind::Unknown).starts_with("rounded=1"));
    }

    #[test]
    fn a_vanished_cell_is_dashed_and_faded_by_the_one_function() {
        let style = default_device_style(DeviceKind::Switch, State::Vanished);
        assert!(style.ends_with("dashed=1;opacity=40;"));
        assert_eq!(
            default_device_style(DeviceKind::Switch, State::Present),
            device_style(DeviceKind::Switch)
        );
        assert!(default_link_style(State::Vanished).contains("opacity=40"));
    }
}
