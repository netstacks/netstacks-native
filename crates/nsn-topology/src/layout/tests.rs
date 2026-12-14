use std::time::Instant;

use super::*;
use crate::model::{DeviceDraft, Endpoint, Protocol};
use std::collections::BTreeSet;

fn device(topology: &mut Topology, name: &str) -> String {
    topology.add_device(
        DeviceDraft {
            name: name.to_owned(),
            ..DeviceDraft::default()
        },
        1,
    )
}

fn link(topology: &mut Topology, a: &str, b: &str) {
    let n = topology.links.len();
    topology
        .add_link(
            Endpoint::new(a, &format!("Gi0/{n}")),
            Endpoint::new(b, &format!("Gi1/{n}")),
            Protocol::Lldp,
            1,
        )
        .unwrap();
}

fn tree(depth_leaves: usize) -> Topology {
    let mut topology = Topology::new("t");
    let root = device(&mut topology, "core");
    for at in 0..depth_leaves {
        let child = device(&mut topology, &format!("dist-{at}"));
        link(&mut topology, &root, &child);
    }
    topology
}

fn positions(topology: &Topology) -> Vec<(f64, f64)> {
    topology
        .devices
        .iter()
        .map(|device| {
            let geometry = device.geometry.unwrap();
            (geometry.x, geometry.y)
        })
        .collect()
}

fn no_two_rooms_overlap(topology: &Topology) {
    let centres: Vec<(f64, f64)> = topology
        .devices
        .iter()
        .map(|device| centre_of(device.geometry.unwrap()))
        .collect();
    for (at, a) in centres.iter().enumerate() {
        for b in &centres[at + 1..] {
            assert!(!overlaps(*a, *b), "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn a_tree_is_layered_top_to_bottom_without_overlaps() {
    let mut topology = tree(4);
    assert_eq!(place(&mut topology, Direction::TopToBottom), 5);
    let core = topology.devices[0].geometry.unwrap();
    for leaf in &topology.devices[1..] {
        assert!(leaf.geometry.unwrap().y > core.y + SLOT_HEIGHT / 2.0);
    }
    no_two_rooms_overlap(&topology);
}

#[test]
fn left_to_right_runs_the_layers_along_x() {
    let mut topology = tree(3);
    place(&mut topology, Direction::LeftToRight);
    let core = topology.devices[0].geometry.unwrap();
    for leaf in &topology.devices[1..] {
        assert!(leaf.geometry.unwrap().x > core.x + SLOT_WIDTH / 2.0);
    }
    no_two_rooms_overlap(&topology);
}

#[test]
fn the_layout_is_deterministic() {
    let build = || {
        let mut topology = tree(30);
        let ids: Vec<String> = topology.devices.iter().map(|d| d.id.clone()).collect();
        for pair in ids[1..].windows(2) {
            link(&mut topology, &pair[0], &pair[1]);
        }
        topology
    };
    let mut first = build();
    let mut second = build();
    place(&mut first, Direction::TopToBottom);
    place(&mut second, Direction::TopToBottom);
    assert_eq!(positions(&first), positions(&second));
    let mut again = first.clone();
    again.devices.iter_mut().for_each(|d| d.geometry = None);
    place(&mut again, Direction::TopToBottom);
    assert_eq!(positions(&first), positions(&again));
}

#[test]
fn a_device_that_has_a_position_stays_where_it_is() {
    let mut topology = tree(3);
    let fixed = Geometry {
        x: 900.0,
        y: 700.0,
        width: 78.0,
        height: 53.0,
    };
    topology.devices[1].geometry = Some(fixed);
    assert_eq!(place(&mut topology, Direction::TopToBottom), 3);
    assert_eq!(topology.devices[1].geometry, Some(fixed));
    assert_eq!(place(&mut topology, Direction::TopToBottom), 0);
    no_two_rooms_overlap(&topology);
}

#[test]
fn new_devices_land_near_the_placed_ones_and_not_on_them() {
    let mut topology = tree(2);
    place(&mut topology, Direction::TopToBottom);
    let extra = device(&mut topology, "new");
    let core = topology.devices[0].id.clone();
    link(&mut topology, &core, &extra);
    place(&mut topology, Direction::TopToBottom);
    no_two_rooms_overlap(&topology);
    let anchor = topology.devices[0].geometry.unwrap();
    let added = topology.devices.last().unwrap().geometry.unwrap();
    assert!((added.y - anchor.y).abs() < 600.0);
}

#[test]
fn cycles_a_single_node_no_edges_and_self_loops_are_laid_out() {
    let mut cycle = Topology::new("ring");
    let ids: Vec<String> = (0..6)
        .map(|at| device(&mut cycle, &format!("r{at}")))
        .collect();
    for at in 0..6 {
        link(&mut cycle, &ids[at], &ids[(at + 1) % 6]);
    }
    assert_eq!(place(&mut cycle, Direction::TopToBottom), 6);
    no_two_rooms_overlap(&cycle);

    let mut single = Topology::new("one");
    device(&mut single, "a");
    assert_eq!(place(&mut single, Direction::TopToBottom), 1);

    let mut loose = Topology::new("loose");
    for at in 0..7 {
        device(&mut loose, &format!("d{at}"));
    }
    assert_eq!(place(&mut loose, Direction::LeftToRight), 7);
    no_two_rooms_overlap(&loose);

    let mut looped = Topology::new("loop");
    let a = device(&mut looped, "a");
    let b = device(&mut looped, "b");
    link(&mut looped, &a, &b);
    // A link to itself cannot be added through the model; a file can hold one.
    let mut own = looped.links[0].clone();
    own.id = "ns-link-self".to_owned();
    own.b = own.a.clone();
    looped.links.push(own);
    assert_eq!(place(&mut looped, Direction::TopToBottom), 2);

    let mut empty = Topology::new("empty");
    assert_eq!(place(&mut empty, Direction::TopToBottom), 0);
}

#[test]
fn separate_parts_sit_side_by_side_without_overlapping() {
    let mut topology = Topology::new("parts");
    for part in 0..4 {
        let root = device(&mut topology, &format!("root-{part}"));
        for at in 0..3 {
            let leaf = device(&mut topology, &format!("leaf-{part}-{at}"));
            link(&mut topology, &root, &leaf);
        }
    }
    place(&mut topology, Direction::TopToBottom);
    no_two_rooms_overlap(&topology);
    let roots: BTreeSet<(String, String)> = [0, 4, 8, 12]
        .iter()
        .map(|at| {
            let root = topology.devices[*at].geometry.unwrap();
            (format!("{:.0}", root.x), format!("{:.0}", root.y))
        })
        .collect();
    assert_eq!(roots.len(), 4, "each part has its own place");
}

#[test]
fn five_hundred_devices_lay_out_in_under_two_seconds() {
    let mut topology = Topology::new("big");
    let core: Vec<String> = (0..2)
        .map(|at| device(&mut topology, &format!("core-{at}")))
        .collect();
    link(&mut topology, &core[0], &core[1]);
    let dist: Vec<String> = (0..30)
        .map(|at| device(&mut topology, &format!("dist-{at}")))
        .collect();
    for d in &dist {
        for c in &core {
            link(&mut topology, c, d);
        }
    }
    for at in 0..468 {
        let access = device(&mut topology, &format!("access-{at}"));
        link(&mut topology, &dist[at % 30], &access);
        link(&mut topology, &dist[(at + 7) % 30], &access);
    }
    assert_eq!(topology.devices.len(), 500);
    let started = Instant::now();
    place(&mut topology, Direction::TopToBottom);
    assert!(
        started.elapsed().as_secs_f64() < 2.0,
        "{:?}",
        started.elapsed()
    );
    no_two_rooms_overlap(&topology);
}
