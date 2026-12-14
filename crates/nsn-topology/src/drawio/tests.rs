use super::*;
use crate::identity::Candidate;
use crate::model::DeviceDraft;

const NOW: Timestamp = 1_790_000_000;

fn sample() -> Topology {
    let mut topology = Topology::new("Campus");
    topology.discovered_at = Some(NOW);
    let mut core = DeviceDraft {
        name: "core-1".into(),
        kind: DeviceKind::Switch,
        address: Some("10.0.0.1".into()),
        chassis_id: Some("aa:bb".into()),
        session_id: Some("sess-1".into()),
        vendor: Some("Arista".into()),
        platform: Some("7050".into()),
    };
    let a = topology.add_device(core.clone(), NOW);
    core.name = "edge <1> & \"2\"\nline".into();
    core.session_id = None;
    core.chassis_id = None;
    core.address = None;
    core.kind = DeviceKind::Router;
    let b = topology.add_device(core, NOW);
    topology.devices[0].geometry = Some(Geometry {
        x: 10.0,
        y: 20.5,
        width: 80.0,
        height: 60.0,
    });
    topology
        .add_link(
            Endpoint::new(&a, "Gi0/1"),
            Endpoint::new(&b, "Gi0/2"),
            Protocol::Lldp,
            NOW,
        )
        .unwrap();
    topology
}

#[test]
fn a_topology_round_trips_through_the_file() {
    let topology = sample();
    let text = write(&topology);
    let read_back = read(&text).unwrap();
    assert_eq!(read_back.name, "Campus");
    assert_eq!(read_back.id, topology.id);
    assert_eq!(read_back.discovered_at, Some(NOW));
    assert_eq!(read_back.devices, topology.devices);
    assert_eq!(read_back.links, {
        let mut links = topology.links.clone();
        links[0].label = Some(default_link_label(&links[0]));
        links
    });
    assert_eq!(read_back.ids_ever, topology.ids_ever);
    assert_eq!(read_back.ids_removed.len(), 0);
    // Writing what was read changes nothing.
    assert_eq!(write(&read_back), text);
}

#[test]
fn the_file_is_draw_io_shaped_with_unique_cell_ids_and_a_hidden_meta_cell() {
    let text = write(&sample());
    let root = xml::parse(&text).unwrap();
    assert_eq!(root.name, "mxfile");
    let model = root
        .child("diagram")
        .unwrap()
        .child("mxGraphModel")
        .unwrap();
    let cells = model.child("root").unwrap();
    let ids: Vec<&str> = cells
        .elements()
        .map(|cell| cell.attr("id").unwrap())
        .collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len());
    assert_eq!(&ids[..3], &["0", "1", META_ID]);
    let meta = cells.elements().nth(2).unwrap();
    assert_eq!(meta.child("mxCell").unwrap().attr("visible"), Some("0"));
    assert_eq!(meta.attr("netstacks_format"), Some(FORMAT_VERSION));
    let edge = cells
        .elements()
        .find(|cell| cell.attr("netstacks_link_id").is_some())
        .unwrap();
    let edge_cell = edge.child("mxCell").unwrap();
    assert_eq!(edge_cell.attr("edge"), Some("1"));
    assert!(edge_cell.attr("source").unwrap().starts_with("ns-dev-"));
}

#[test]
fn cells_netstacks_did_not_make_and_unknown_attributes_survive() {
    let mut topology = sample();
    topology.devices[0]
        .extra
        .push(("tooltip".into(), "hand written".into()));
    topology.other_cells.push(
        Element::new("mxCell")
            .with_attr("id", "note-1")
            .with_attr("value", "Rack 4")
            .with_attr("style", "shape=note;")
            .with_attr("vertex", "1")
            .with_attr("parent", "1")
            .with_child(Element::new("mxGeometry").with_attr("as", "geometry")),
    );
    topology.frame.other_pages.push(
        Element::new("diagram")
            .with_attr("id", "page-2")
            .with_attr("name", "Notes")
            .with_child(Element::new("mxGraphModel")),
    );
    let read_back = read(&write(&topology)).unwrap();
    assert_eq!(read_back.other_cells, topology.other_cells);
    assert_eq!(read_back.devices[0].extra, topology.devices[0].extra);
    assert_eq!(read_back.frame.other_pages, topology.frame.other_pages);
}

#[test]
fn a_file_draw_io_made_with_no_netstacks_cells_reads_as_other_cells() {
    let text = r#"<mxfile host="app.diagrams.net" version="24.0.0">
  <diagram id="abc" name="Page-1">
    <mxGraphModel dx="1" dy="1" grid="1">
      <root>
        <mxCell id="0"/>
        <mxCell id="1" parent="0"/>
        <mxCell id="2" value="Hello" style="rounded=0;" vertex="1" parent="1">
          <mxGeometry x="40" y="40" width="120" height="60" as="geometry"/>
        </mxCell>
      </root>
    </mxGraphModel>
  </diagram>
</mxfile>"#;
    let topology = read(text).unwrap();
    assert_eq!(topology.name, "Page-1");
    assert_eq!(topology.devices.len(), 0);
    assert_eq!(topology.other_cells.len(), 1);
    let again = read(&write(&topology)).unwrap();
    assert_eq!(again.other_cells, topology.other_cells);
    assert_eq!(again.frame.mxfile, topology.frame.mxfile);
    assert_eq!(again.frame.graph, topology.frame.graph);
}

#[test]
fn compressed_and_foreign_files_are_refused_with_a_reason() {
    let compressed =
        r#"<mxfile><diagram id="a" name="P">jZJNb4MwDIZ/DfdpJzKfbqt2atRe</diagram></mxfile>"#;
    assert_eq!(read(compressed), Err(ReadError::Compressed));
    assert_eq!(read("<svg/>"), Err(ReadError::NotDrawio));
    assert_eq!(read("<mxfile/>"), Err(ReadError::NotDrawio));
    assert!(matches!(read("not xml <"), Err(ReadError::Xml(_))));
}

#[test]
fn an_id_the_user_removed_in_draw_io_is_remembered_and_not_reused() {
    let mut topology = sample();
    let gone = topology.devices[1].id.clone();
    let text = write(&topology);
    // The user deletes the second device and its link in draw.io.
    let mut file = xml::parse(&text).unwrap();
    let cells = &mut file.children;
    let Node::Element(diagram) = &mut cells[0] else {
        unreachable!()
    };
    let Node::Element(model) = &mut diagram.children[0] else {
        unreachable!()
    };
    let Node::Element(root) = &mut model.children[0] else {
        unreachable!()
    };
    root.children.retain(|node| match node {
        Node::Element(cell) => {
            cell.attr("id") != Some(gone.as_str()) && cell.attr("netstacks_link_id").is_none()
        }
        Node::Text(_) => true,
    });
    topology = read(&xml::write(&file)).unwrap();
    assert_eq!(topology.devices.len(), 1);
    assert_eq!(topology.links.len(), 0);
    assert!(topology.ids_removed.contains(&gone));
    assert!(topology.ids_ever.contains(&gone));
    // It survives a save and a read, and a new device never gets the id.
    let kept = read(&write(&topology)).unwrap();
    assert!(kept.ids_removed.contains(&gone));
    let mut kept = kept;
    for _ in 0..30 {
        let id = kept.add_device(DeviceDraft::default(), NOW);
        assert_ne!(id, gone);
    }
}

#[test]
fn a_device_pasted_as_a_copy_is_a_plain_cell_and_the_original_stays_the_device() {
    let topology = sample();
    let first = topology.devices[0].id.clone();
    let text = write(&topology);
    let mut file = xml::parse(&text).unwrap();
    let Node::Element(diagram) = &mut file.children[0] else {
        unreachable!()
    };
    let Node::Element(model) = &mut diagram.children[0] else {
        unreachable!()
    };
    let Node::Element(root) = &mut model.children[0] else {
        unreachable!()
    };
    let original = root
        .elements()
        .find(|cell| cell.attr("id") == Some(first.as_str()))
        .cloned()
        .unwrap();
    // draw.io gives the copy a new cell id and keeps the attributes, and puts it first.
    let mut copy = original;
    copy.set_attr("id", "copy-1");
    root.children.insert(2, Node::Element(copy));
    let read_back = read(&xml::write(&file)).unwrap();
    assert_eq!(read_back.devices.len(), 2);
    assert_eq!(read_back.devices[0].id, first);
    assert_eq!(read_back.other_cells.len(), 1);
    assert_eq!(read_back.other_cells[0].attr("id"), Some("copy-1"));
    assert!(
        read_back.other_cells[0]
            .attr("netstacks_device_id")
            .is_none()
    );
}

#[test]
fn a_link_whose_device_is_gone_is_kept_as_a_plain_cell() {
    let topology = sample();
    let text = write(&topology).replace("netstacks_b_device=\"ns-dev-", "netstacks_b_device=\"x-");
    let text = text.replace(
        &format!("target=\"{}\"", topology.devices[1].id),
        "target=\"missing\"",
    );
    let read_back = read(&text).unwrap();
    assert_eq!(read_back.links.len(), 0);
    assert_eq!(read_back.other_cells.len(), 1);
}

#[test]
fn vanished_state_and_times_round_trip() {
    let mut topology = sample();
    topology.devices[1].state = State::Vanished;
    topology.links[0].state = State::Vanished;
    topology.devices[1].last_seen = None;
    let read_back = read(&write(&topology)).unwrap();
    assert_eq!(read_back.devices[1].state, State::Vanished);
    assert_eq!(read_back.devices[1].last_seen, None);
    assert_eq!(read_back.links[0].state, State::Vanished);
}

#[test]
fn rediscovery_matches_a_device_read_from_the_file() {
    let topology = sample();
    let mut read_back = read(&write(&topology)).unwrap();
    let seen = Candidate {
        draft: DeviceDraft {
            name: "Core-1".into(),
            ..DeviceDraft::default()
        },
        system_name: None,
    };
    let observed = read_back.observe(seen, NOW + 60);
    assert_eq!(observed.id(), topology.devices[0].id);
    assert_eq!(read_back.devices.len(), 2);
}

#[test]
fn a_name_is_written_as_html_and_read_back_as_text() {
    assert_eq!(
        html_label("a <b> & \"c\"\nd"),
        "a &lt;b&gt; &amp; \"c\"<br>d"
    );
    for name in [
        "plain",
        "a <b> & \"c\"\nd",
        "x &amp; y",
        "&lt;",
        "ünï — ok",
        "a&b;c",
    ] {
        assert_eq!(label_text(&html_label(name)), name, "{name}");
    }
    assert_eq!(label_text("<b>bold</b> &nbsp;x<br/>y"), "bold  x\ny");
    assert_eq!(label_text("lone < sign"), "lone < sign");
}

/// A file the draw.io desktop app (31.1.8, `drawio -x -f xml -u`) wrote after
/// opening a file that `NetStacks` had written: draw.io re-serialised every
/// cell, reordered attributes and changed the page settings.
const SAVED_BY_DRAWIO: &str = include_str!("../../tests/fixtures/drawio-desktop-save.drawio");

#[test]
fn a_file_saved_by_the_drawio_desktop_app_keeps_the_attributes_and_the_hidden_cell() {
    assert!(
        SAVED_BY_DRAWIO.contains("host=\"Electron\""),
        "draw.io wrote it"
    );
    let topology = read(SAVED_BY_DRAWIO).unwrap();
    assert_eq!(topology.id, "ns-topo-00000001", "the hidden cell survived");
    assert!(topology.discovered_at.is_some());
    assert_eq!(topology.devices.len(), 10);
    assert_eq!(topology.links.len(), 11);
    assert_eq!(topology.ids_ever.len(), 21);
    assert!(topology.ids_removed.is_empty());
    assert_eq!(topology.other_cells.len(), 0);
    let first = &topology.devices[0];
    assert_eq!(first.id, "ns-dev-00000001");
    assert_eq!(first.kind, DeviceKind::Switch);
    assert_eq!(first.address.as_deref(), Some("10.0.0.1"));
    assert_eq!(topology.devices[9].state, State::Vanished);
    // Reading draw.io's own copy finds our style names unchanged: no device
    // or link carries a style of its own, so each is the table's.
    assert!(topology.devices.iter().all(|device| device.style.is_none()));
    assert!(topology.links.iter().all(|link| link.style.is_none()));
    assert!(
        topology
            .devices
            .iter()
            .all(|device| device.geometry.is_some())
    );
    // The hidden cell stays hidden when we write it back.
    let rewritten = write(&topology);
    assert!(rewritten.contains("visible=\"0\""));
    assert_eq!(read(&rewritten).unwrap().devices, topology.devices);
}

#[test]
fn the_style_names_in_the_table_are_the_ones_draw_io_kept() {
    let saved = xml::parse(SAVED_BY_DRAWIO).unwrap();
    let mut styles = Vec::new();
    let mut stack = vec![&saved];
    while let Some(element) = stack.pop() {
        if element.name == "mxCell"
            && let Some(style) = element.attr("style")
        {
            styles.push(style.to_owned());
        }
        stack.extend(element.elements());
    }
    for kind in [
        DeviceKind::Switch,
        DeviceKind::Router,
        DeviceKind::Firewall,
        DeviceKind::Cloud,
        DeviceKind::Server,
        DeviceKind::AccessPoint,
        DeviceKind::LoadBalancer,
    ] {
        let wanted = crate::style::device_style(kind);
        assert!(styles.contains(&wanted), "{kind:?}: {wanted}");
    }
    let vanished = crate::style::default_device_style(DeviceKind::Unknown, State::Vanished);
    assert!(styles.contains(&vanished), "{vanished}");
}
