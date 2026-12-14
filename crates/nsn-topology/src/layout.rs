//! Placing devices that have no position yet.
//!
//! A layered layout (`rust-sugiyama`, `docs/01` §6.13) puts devices that have no
//! geometry in the file where a Graphviz-style `dot` drawing would. A device
//! that already has a position is never moved; the geometry in the file is the
//! only copy of a position.

use std::collections::BTreeSet;

use rust_sugiyama::configure::Config;

use crate::model::{Geometry, Topology};
use crate::style::device_size;

/// The way the layers run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// Layers are rows, the first at the top.
    #[default]
    TopToBottom,
    /// Layers are columns, the first at the left.
    LeftToRight,
}

/// The room one device takes, icon and label: draw.io units.
const SLOT_WIDTH: f64 = 150.0;
const SLOT_HEIGHT: f64 = 110.0;
/// The gap kept between two devices' rooms.
const SPACING: f64 = 40.0;
/// Where a laid-out drawing starts, as draw.io's own pages do.
const MARGIN: f64 = 40.0;

/// One component of the graph, laid out on its own.
struct Component {
    /// Device index and the centre of its room.
    members: Vec<(usize, (f64, f64))>,
    width: f64,
    height: f64,
}

/// Give every device without a position one, and return how many were placed.
///
/// Devices with a position stay. When some devices are placed already the new
/// ones are laid out with them in mind: the layout is shifted to agree with
/// where the placed devices are, and a new device never lands on another.
pub fn place(topology: &mut Topology, direction: Direction) -> usize {
    let unplaced: Vec<usize> = topology
        .devices
        .iter()
        .enumerate()
        .filter(|(_, device)| device.geometry.is_none())
        .map(|(at, _)| at)
        .collect();
    if unplaced.is_empty() {
        return 0;
    }
    let centres = layout_centres(topology, direction);
    let shift = shift_to_placed(topology, &centres);
    let mut taken: Vec<(f64, f64)> = topology
        .devices
        .iter()
        .filter_map(|device| device.geometry.map(centre_of))
        .collect();
    for at in &unplaced {
        let (mut x, mut y) = (centres[*at].0 + shift.0, centres[*at].1 + shift.1);
        while taken.iter().any(|&other| overlaps((x, y), other)) {
            y += SLOT_HEIGHT + SPACING;
        }
        taken.push((x, y));
        let (width, height) = device_size(topology.devices[*at].kind);
        x -= width / 2.0;
        topology.devices[*at].geometry = Some(Geometry {
            x: x.round(),
            y: (y - SLOT_HEIGHT / 2.0 + 10.0).round(),
            width,
            height,
        });
    }
    unplaced.len()
}

fn centre_of(geometry: Geometry) -> (f64, f64) {
    (
        geometry.x + geometry.width / 2.0,
        geometry.y + SLOT_HEIGHT / 2.0 - 10.0,
    )
}

fn overlaps(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < SLOT_WIDTH && (a.1 - b.1).abs() < SLOT_HEIGHT
}

/// The offset that carries the layout onto the devices already placed: the
/// mean difference between where they are and where the layout would put them.
fn shift_to_placed(topology: &Topology, centres: &[(f64, f64)]) -> (f64, f64) {
    let mut count = 0.0;
    let mut total = (0.0, 0.0);
    for (device, centre) in topology.devices.iter().zip(centres) {
        if let Some(geometry) = device.geometry {
            let at = centre_of(geometry);
            total.0 += at.0 - centre.0;
            total.1 += at.1 - centre.1;
            count += 1.0;
        }
    }
    if count == 0.0 {
        (MARGIN + SLOT_WIDTH / 2.0, MARGIN + SLOT_HEIGHT / 2.0)
    } else {
        ((total.0 / count).round(), (total.1 / count).round())
    }
}

/// The centre of every device's room, indexed like `topology.devices`.
fn layout_centres(topology: &Topology, direction: Direction) -> Vec<(f64, f64)> {
    let count = topology.devices.len();
    let sideways = direction == Direction::LeftToRight;
    let size = if sideways {
        (SLOT_HEIGHT, SLOT_WIDTH)
    } else {
        (SLOT_WIDTH, SLOT_HEIGHT)
    };
    let vertices: Vec<(u32, (f64, f64))> = (0..count)
        .map(|at| (u32::try_from(at).unwrap_or(u32::MAX), size))
        .collect();
    let mut seen = BTreeSet::new();
    let mut edges = Vec::new();
    for link in &topology.links {
        let ends = [&link.a.device, &link.b.device].map(|id| {
            topology
                .devices
                .iter()
                .position(|device| &device.id == id)
                .and_then(|at| u32::try_from(at).ok())
        });
        // A link from a device to itself is not drawn, and `rust-sugiyama`
        // panics on one; a repeated pair is one edge to the layout.
        if let [Some(a), Some(b)] = ends
            && a != b
            && seen.insert((a.min(b), a.max(b)))
        {
            edges.push((a, b));
        }
    }
    let config = Config {
        vertex_spacing: SPACING,
        ..Config::default()
    };
    let mut components: Vec<Component> =
        rust_sugiyama::from_vertices_and_edges(&vertices, &edges, &config)
            .into_iter()
            .map(|(members, _, _)| component(members, size))
            .collect();
    let in_a_component: BTreeSet<usize> = components
        .iter()
        .flat_map(|part| part.members.iter().map(|(at, _)| *at))
        .collect();
    // Anything the layout did not return is a device with no links.
    for at in (0..count).filter(|at| !in_a_component.contains(at)) {
        components.push(Component {
            members: vec![(at, (size.0 / 2.0, size.1 / 2.0))],
            width: size.0,
            height: size.1,
        });
    }
    pack(&mut components);
    let mut centres = vec![(0.0, 0.0); count];
    for part in &components {
        for &(at, (x, y)) in &part.members {
            centres[at] = if sideways { (y, x) } else { (x, y) };
        }
    }
    centres
}

/// A component with its members moved so its room starts at the origin.
fn component(members: Vec<(usize, (f64, f64))>, size: (f64, f64)) -> Component {
    let left = members
        .iter()
        .map(|(_, (x, _))| x - size.0 / 2.0)
        .fold(f64::INFINITY, f64::min);
    let top = members
        .iter()
        .map(|(_, (_, y))| y - size.1 / 2.0)
        .fold(f64::INFINITY, f64::min);
    let right = members
        .iter()
        .map(|(_, (x, _))| x + size.0 / 2.0)
        .fold(f64::NEG_INFINITY, f64::max);
    let bottom = members
        .iter()
        .map(|(_, (_, y))| y + size.1 / 2.0)
        .fold(f64::NEG_INFINITY, f64::max);
    Component {
        members: members
            .into_iter()
            .map(|(at, (x, y))| (at, (x - left, y - top)))
            .collect(),
        width: right - left,
        height: bottom - top,
    }
}

/// Put the components side by side in rows, the biggest first. A row wraps
/// when it would be wider than a square of the whole area, so many separate
/// devices do not make one very long line.
fn pack(components: &mut [Component]) {
    components.sort_by(|a, b| {
        b.members.len().cmp(&a.members.len()).then_with(|| {
            a.members
                .first()
                .map(|m| m.0)
                .cmp(&b.members.first().map(|m| m.0))
        })
    });
    let area: f64 = components
        .iter()
        .map(|part| (part.width + SPACING) * (part.height + SPACING))
        .sum();
    let widest = components.iter().map(|part| part.width).fold(0.0, f64::max);
    let limit = widest.max((area * 1.5).sqrt());
    let (mut x, mut y, mut row_height) = (0.0, 0.0, 0.0_f64);
    for part in components.iter_mut() {
        if x > 0.0 && x + part.width > limit {
            x = 0.0;
            y += row_height + SPACING;
            row_height = 0.0;
        }
        for (_, centre) in &mut part.members {
            centre.0 += x;
            centre.1 += y;
        }
        x += part.width + SPACING;
        row_height = row_height.max(part.height);
    }
}

#[cfg(test)]
mod tests;
