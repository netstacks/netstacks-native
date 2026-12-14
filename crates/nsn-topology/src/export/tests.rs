use std::collections::BTreeSet;

use super::*;
use crate::layout::Direction;
use crate::model::{DeviceDraft, State};

const NOW: Timestamp = 1_790_000_000;

/// Ten devices with fixed ids, the shape of a small campus: two cores, two
/// distribution switches, a firewall, a cloud, a server, an access point, a
/// load balancer and one device that vanished.
pub(crate) fn campus() -> Topology {
    let kinds = [
        ("core-1", DeviceKind::Switch),
        ("core-2", DeviceKind::Switch),
        ("dist-1", DeviceKind::Router),
        ("dist-2", DeviceKind::Router),
        ("edge-fw", DeviceKind::Firewall),
        ("Internet", DeviceKind::Cloud),
        ("db-1 <primary> & \"quoted\"", DeviceKind::Server),
        ("ap-lobby", DeviceKind::AccessPoint),
        ("lb-1", DeviceKind::LoadBalancer),
        ("old-sw", DeviceKind::Unknown),
    ];
    let mut topology = Topology::new("Campus");
    topology.id = "ns-topo-00000001".to_owned();
    topology.discovered_at = Some(NOW);
    topology.frame.diagram_id = Some("ns-page-00000001".to_owned());
    for (at, (name, kind)) in kinds.into_iter().enumerate() {
        let id = topology.add_device(
            DeviceDraft {
                name: name.to_owned(),
                kind,
                address: Some(format!("10.0.0.{}", at + 1)),
                platform: Some("test".to_owned()),
                ..DeviceDraft::default()
            },
            NOW,
        );
        let fixed = format!("ns-dev-{:08}", at + 1);
        topology.ids_ever.remove(&id);
        topology.ids_ever.insert(fixed.clone());
        topology.devices[at].id = fixed;
    }
    topology.devices[9].state = State::Vanished;
    let pairs = [
        (0, 1, "Te1/0/1", "Te1/0/1"),
        (0, 2, "Te1/0/2", "Gi0/0"),
        (0, 3, "Te1/0/3", "Gi0/0"),
        (1, 2, "Te1/0/2", "Gi0/1"),
        (1, 3, "Te1/0/3", "Gi0/1"),
        (0, 4, "Te1/0/4", "Gi0/0"),
        (4, 5, "Gi0/1", "ge-0/0/0"),
        (2, 6, "Gi0/2", "eth0"),
        (3, 7, "Gi0/2", "eth0"),
        (3, 8, "Gi0/3", "port1"),
        (3, 9, "Gi0/4", "Fa0/1"),
    ];
    for (at, (a, b, ia, ib)) in pairs.into_iter().enumerate() {
        let (da, db) = (
            topology.devices[a].id.clone(),
            topology.devices[b].id.clone(),
        );
        let id = topology
            .add_link(
                Endpoint::new(&da, ia),
                Endpoint::new(&db, ib),
                Protocol::Lldp,
                NOW,
            )
            .unwrap();
        let fixed = format!("ns-link-{:08}", at + 1);
        topology.ids_ever.remove(&id);
        topology.ids_ever.insert(fixed.clone());
        topology.links[at].id = fixed;
    }
    topology.links[10].state = State::Vanished;
    topology
}

fn ids_in(document: &roxmltree::Document<'_>) -> Vec<String> {
    document
        .descendants()
        .filter(|node| node.is_element() && matches!(node.tag_name().name(), "object" | "mxCell"))
        .filter_map(|node| node.attribute("id"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_drawio_export_is_the_golden_file_and_well_formed_with_unique_ids() {
    let text = drawio(&campus(), Direction::default());
    assert_eq!(
        text,
        include_str!("../../tests/fixtures/ten-devices.drawio")
    );
    let document = roxmltree::Document::parse(&text).unwrap();
    let ids = ids_in(&document);
    let unique: BTreeSet<&String> = ids.iter().collect();
    assert_eq!(ids.len(), unique.len(), "ids are unique");
    assert!(ids.iter().any(|id| id == "ns-meta"));
    assert_eq!(ids.len(), 2 + 1 + 10 + 11);
    let styled = document
        .descendants()
        .filter(|node| node.has_tag_name("mxCell") && node.attribute("vertex") == Some("1"))
        .count();
    assert_eq!(styled, 11, "ten devices and the hidden cell");
}

#[test]
fn the_drawio_export_places_devices_and_reads_back() {
    let mut unplaced = campus();
    assert!(unplaced.devices.iter().all(|d| d.geometry.is_none()));
    let read_back = drawio::read(&drawio(&unplaced, Direction::default())).unwrap();
    assert!(read_back.devices.iter().all(|d| d.geometry.is_some()));
    // The export placed a copy: the topology itself is as it was.
    assert!(unplaced.devices.iter().all(|d| d.geometry.is_none()));
    unplaced.devices.iter_mut().for_each(|d| d.geometry = None);
    assert_eq!(read_back.devices.len(), 10);
    assert_eq!(read_back.links.len(), 11);
    assert_eq!(read_back.devices[9].state, State::Vanished);
}

#[test]
fn vanished_cells_are_styled_by_the_one_function() {
    let text = drawio(&campus(), Direction::default());
    let document = roxmltree::Document::parse(&text).unwrap();
    let faded: Vec<&str> = document
        .descendants()
        .filter(|node| node.has_tag_name("mxCell"))
        .filter_map(|node| node.attribute("style"))
        .filter(|style| style.contains("opacity=40"))
        .collect();
    assert_eq!(faded.len(), 2, "the vanished device and its link");
}

#[test]
fn the_svg_parses_and_names_every_device_and_interface() {
    let text = svg(&campus(), Direction::default());
    let tree = resvg::usvg::Tree::from_str(&text, &resvg::usvg::Options::default()).unwrap();
    assert!(tree.size().width() > 300.0);
    let document = roxmltree::Document::parse(&text).unwrap();
    let labels: Vec<String> = document
        .descendants()
        .filter(|node| node.has_tag_name("text"))
        .filter_map(|node| node.text())
        .map(str::to_owned)
        .collect();
    for wanted in ["core-1", "Internet", "Te1/0/1", "ge-0/0/0", "eth0"] {
        assert!(labels.iter().any(|label| label == wanted), "{wanted}");
    }
    assert!(text.contains("db-1 &lt;primary&gt; &amp;"));
    let mut empty = Topology::new("none");
    empty.devices.clear();
    assert!(svg(&empty, Direction::default()).contains("No devices"));
}

fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let read = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (read(16), read(20))
}

#[test]
fn the_png_has_the_size_of_the_drawing_at_each_scale() {
    let topology = campus();
    let drawing = svg::render(&topology, Direction::default());
    let one = png(&topology, Scale::X1, Direction::default()).unwrap();
    let two = png(&topology, Scale::X2, Direction::default()).unwrap();
    let (w1, h1) = png_size(&one);
    let (w2, h2) = png_size(&two);
    assert!((f64::from(w1) - drawing.width).abs() <= 1.0);
    assert!((f64::from(h1) - drawing.height).abs() <= 1.0);
    assert_eq!((w2, h2), (w1 * 2, h1 * 2));
}

#[test]
fn a_map_too_large_for_a_png_is_refused_not_allocated() {
    let mut topology = Topology::new("wide");
    for at in 0..2 {
        topology.add_device(
            DeviceDraft {
                name: format!("d{at}"),
                ..DeviceDraft::default()
            },
            NOW,
        );
    }
    topology.devices[0].geometry = Some(Geometry {
        x: 0.0,
        y: 0.0,
        width: 80.0,
        height: 60.0,
    });
    topology.devices[1].geometry = Some(Geometry {
        x: 30_000.0,
        y: 0.0,
        width: 80.0,
        height: 60.0,
    });
    assert_eq!(
        png(&topology, Scale::X1, Direction::default()),
        Err(ExportError::TooLarge(1))
    );
}

#[test]
fn json_round_trips_with_a_version() {
    let mut topology = campus();
    topology.devices[0].geometry = Some(Geometry {
        x: 120.0,
        y: 40.0,
        width: 101.0,
        height: 50.0,
    });
    let text = json(&topology);
    assert!(text.contains("\"version\": 1"));
    let back = from_json(&text).unwrap();
    assert_eq!(back.name, topology.name);
    assert_eq!(back.id, topology.id);
    assert_eq!(back.devices.len(), 10);
    assert_eq!(back.links.len(), 11);
    for (a, b) in back.devices.iter().zip(&topology.devices) {
        assert_eq!((&a.id, &a.name, a.kind), (&b.id, &b.name, b.kind));
        assert_eq!(
            (&a.address, a.first_seen, a.state),
            (&b.address, b.first_seen, b.state)
        );
    }
    assert_eq!(back.links[3].a, topology.links[3].a);
    assert_eq!(
        back.devices[0].geometry.map(|g| (g.x, g.y)),
        Some((120.0, 40.0))
    );
    assert_eq!(back.devices[1].geometry, None);
    assert_eq!(json(&back), text);
}

#[test]
fn json_that_is_not_ours_or_is_newer_is_refused() {
    assert!(matches!(from_json("{"), Err(ExportError::Json(_))));
    assert!(matches!(
        from_json(
            r#"{"format":"other","version":1,"id":"","name":"","discovered_at":null,"devices":[],"links":[]}"#
        ),
        Err(ExportError::Json(_))
    ));
    assert!(matches!(
        from_json(
            r#"{"format":"netstacks-topology","version":99,"id":"","name":"","discovered_at":null,"devices":[],"links":[]}"#
        ),
        Err(ExportError::Json(_))
    ));
}

#[test]
fn no_export_holds_a_community_string() {
    // The model holds no secret, so a community that a poll used cannot reach
    // an export; the canary proves it by scanning every format.
    let community = "CANARY-community-7f3a91";
    let topology = campus();
    let mut exports = vec![
        drawio(&topology, Direction::default()),
        svg(&topology, Direction::default()),
        json(&topology),
    ];
    exports.push(
        String::from_utf8_lossy(&png(&topology, Scale::X1, Direction::default()).unwrap())
            .into_owned(),
    );
    for export in exports {
        assert!(!export.contains(community));
    }
}

#[test]
fn sample_exports_are_written_when_a_directory_is_named() {
    let Some(directory) = std::env::var_os("NSN_EXPORT_SAMPLE_DIR") else {
        return;
    };
    let directory = std::path::Path::new(&directory);
    let topology = campus();
    std::fs::write(
        directory.join("campus.drawio"),
        drawio(&topology, Direction::default()),
    )
    .unwrap();
    std::fs::write(
        directory.join("campus.svg"),
        svg(&topology, Direction::default()),
    )
    .unwrap();
    std::fs::write(
        directory.join("campus.png"),
        png(&topology, Scale::X2, Direction::default()).unwrap(),
    )
    .unwrap();
    std::fs::write(directory.join("campus.json"), json(&topology)).unwrap();
}

#[test]
fn every_format_is_written_to_a_file_with_its_extension() {
    let directory = tempfile::tempdir().unwrap();
    let topology = campus();
    for format in [
        Format::Drawio,
        Format::Svg,
        Format::Png(Scale::X2),
        Format::Json,
    ] {
        let path = directory
            .path()
            .join(format!("campus.{}", format.extension()));
        write_to(&topology, format, Direction::LeftToRight, &path).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 100, "{path:?}");
    }
    let missing = directory.path().join("no-such-folder").join("x.svg");
    assert!(matches!(
        write_to(&topology, Format::Svg, Direction::default(), &missing),
        Err(ExportError::Io(_))
    ));
}

#[test]
fn the_direction_changes_where_unplaced_devices_go() {
    let topology = campus();
    let down = drawio::read(&drawio(&topology, Direction::TopToBottom)).unwrap();
    let across = drawio::read(&drawio(&topology, Direction::LeftToRight)).unwrap();
    let spread = |read: &Topology, pick: fn(&Geometry) -> f64| {
        let values: Vec<f64> = read
            .devices
            .iter()
            .filter_map(|d| d.geometry.as_ref().map(pick))
            .collect();
        values.iter().copied().fold(f64::MIN, f64::max)
            - values.iter().copied().fold(f64::MAX, f64::min)
    };
    // Layers run down the page in one and across it in the other.
    assert!(spread(&down, |g| g.y) > 0.0 && spread(&across, |g| g.x) > 0.0);
    assert_ne!(
        down.devices[0].geometry.map(|g| (g.x, g.y)),
        across.devices[0].geometry.map(|g| (g.x, g.y))
    );
}

#[test]
fn writing_to_the_library_places_the_devices_that_have_no_position() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("campus.drawio");
    let topology = campus();
    crate::library::write_file(&path, &topology, None).unwrap();
    let read_back = drawio::read(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(read_back.devices.iter().all(|d| d.geometry.is_some()));
}
