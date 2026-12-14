//! The map as one coloured SVG: devices with their labels, links with the
//! interface name at each end.
//!
//! This is the picture the preview shows (`docs/12` T12) and the one PNG export
//! rasterises. It is built as an element tree, so every name that comes from a
//! device is escaped by the writer.

use std::collections::BTreeMap;

use crate::layout::{self, Direction};
use crate::model::{Device, DeviceKind, Geometry, Link, State, Topology};
use crate::xml::{self, Element};

/// Space kept round the drawing.
const MARGIN: f64 = 60.0;
/// Room under an icon for its label.
const LABEL_ROOM: f64 = 34.0;
/// The longest label drawn whole; longer ones end in an ellipsis (the full name
/// stays in the element's `<title>`).
const MAX_LABEL: usize = 24;
/// Gap between parallel links.
const PARALLEL_GAP: f64 = 16.0;
const FONT: &str = "sans-serif";

/// What the map looks like once drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    /// The SVG document.
    pub svg: String,
    /// Its width in user units.
    pub width: f64,
    /// Its height in user units.
    pub height: f64,
}

#[derive(Clone, Copy)]
enum Shape {
    Circle,
    Rounded,
    Switch,
    Bricks,
    Rack,
    Cloud,
    Triangle,
    Hexagon,
    Diamond,
    Cylinder,
    Octagon,
}

/// The shape and the fill of a kind's icon.
fn icon_of(kind: DeviceKind) -> (Shape, &'static str) {
    match kind {
        DeviceKind::Router => (Shape::Circle, "#036897"),
        DeviceKind::Switch => (Shape::Switch, "#1f8a70"),
        DeviceKind::Firewall => (Shape::Bricks, "#c4452d"),
        DeviceKind::Server => (Shape::Rack, "#5a6b7b"),
        DeviceKind::Cloud => (Shape::Cloud, "#7aa6d6"),
        DeviceKind::AccessPoint => (Shape::Triangle, "#4f9d3a"),
        DeviceKind::LoadBalancer => (Shape::Hexagon, "#8a5fb3"),
        DeviceKind::WanOptimizer => (Shape::Diamond, "#b07d2b"),
        DeviceKind::VoiceGateway => (Shape::Rounded, "#2d8f9e"),
        DeviceKind::WirelessController => (Shape::Triangle, "#4f7cc4"),
        DeviceKind::Storage => (Shape::Cylinder, "#7a6a58"),
        DeviceKind::Virtual => (Shape::Rack, "#4a6fa5"),
        DeviceKind::SdWan => (Shape::Hexagon, "#0b7fa8"),
        DeviceKind::Iot => (Shape::Octagon, "#8a8f2b"),
        DeviceKind::Unknown => (Shape::Rounded, "#888888"),
    }
}

fn n(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

fn el(name: &str, attrs: &[(&str, String)]) -> Element {
    let mut element = Element::new(name);
    for (key, value) in attrs {
        element.set_attr(key, value.clone());
    }
    element
}

fn text_el(content: &str, x: f64, y: f64, size: f64, halo: bool) -> Element {
    let mut text = el(
        "text",
        &[
            ("x", n(x)),
            ("y", n(y)),
            ("font-family", FONT.to_owned()),
            ("font-size", n(size)),
            ("text-anchor", "middle".to_owned()),
            ("fill", "#222222".to_owned()),
        ],
    );
    if halo {
        text.set_attr("stroke", "#ffffff");
        text.set_attr("stroke-width", "4");
        text.set_attr("stroke-linejoin", "round");
        text.set_attr("paint-order", "stroke");
    }
    text.children.push(xml::Node::Text(content.to_owned()));
    text
}

fn shorten(name: &str) -> String {
    if name.chars().count() <= MAX_LABEL {
        name.to_owned()
    } else {
        let head: String = name.chars().take(MAX_LABEL - 1).collect();
        format!("{head}\u{2026}")
    }
}

/// Draws one icon: the geometry and fill every part of it shares.
struct Pen {
    left: f64,
    top: f64,
    wide: f64,
    high: f64,
    fill: &'static str,
}

impl Pen {
    fn paint(&self, element: Element) -> Element {
        element
            .with_attr("fill", self.fill)
            .with_attr("stroke", "#ffffff")
            .with_attr("stroke-width", "2")
    }

    fn rect(&self, top: f64, high: f64, rx: f64) -> Element {
        self.paint(el(
            "rect",
            &[
                ("x", n(self.left)),
                ("y", n(top)),
                ("width", n(self.wide)),
                ("height", n(high)),
                ("rx", n(rx)),
            ],
        ))
    }

    fn ellipse(&self, centre: (f64, f64), radii: (f64, f64)) -> Element {
        self.paint(el(
            "ellipse",
            &[
                ("cx", n(centre.0)),
                ("cy", n(centre.1)),
                ("rx", n(radii.0)),
                ("ry", n(radii.1)),
            ],
        ))
    }

    fn polygon(&self, points: &[(f64, f64)]) -> Element {
        let list = points
            .iter()
            .map(|(px, py)| format!("{},{}", n(*px), n(*py)))
            .collect::<Vec<_>>()
            .join(" ");
        self.paint(el("polygon", &[("points", list)]))
    }

    fn line(from: (f64, f64), to: (f64, f64)) -> Element {
        el(
            "line",
            &[
                ("x1", n(from.0)),
                ("y1", n(from.1)),
                ("x2", n(to.0)),
                ("y2", n(to.1)),
                ("stroke", "#ffffff".to_owned()),
                ("stroke-width", "2".to_owned()),
            ],
        )
    }

    /// The point `fx` of the way across and `fy` of the way down the box.
    fn at(&self, fx: f64, fy: f64) -> (f64, f64) {
        (self.left + self.wide * fx, self.top + self.high * fy)
    }

    fn circle(&self) -> Vec<Element> {
        let radius = self.wide.min(self.high) / 2.0;
        let (mid_x, mid_y) = self.at(0.5, 0.5);
        vec![
            self.ellipse((mid_x, mid_y), (radius, radius)),
            Self::line(
                (mid_x - radius * 0.55, mid_y),
                (mid_x + radius * 0.55, mid_y),
            ),
            Self::line(
                (mid_x, mid_y - radius * 0.55),
                (mid_x, mid_y + radius * 0.55),
            ),
        ]
    }

    fn switch(&self) -> Vec<Element> {
        vec![
            self.rect(self.top, self.high, 8.0),
            Self::line(self.at(0.2, 0.38), self.at(0.8, 0.38)),
            Self::line(self.at(0.2, 0.62), self.at(0.8, 0.62)),
        ]
    }

    fn bricks(&self) -> Vec<Element> {
        vec![
            self.rect(self.top, self.high, 2.0),
            Self::line(self.at(0.0, 1.0 / 3.0), self.at(1.0, 1.0 / 3.0)),
            Self::line(self.at(0.0, 2.0 / 3.0), self.at(1.0, 2.0 / 3.0)),
            Self::line(self.at(0.5, 0.0), self.at(0.5, 1.0 / 3.0)),
            Self::line(self.at(1.0 / 3.0, 1.0 / 3.0), self.at(1.0 / 3.0, 2.0 / 3.0)),
            Self::line(self.at(0.5, 2.0 / 3.0), self.at(0.5, 1.0)),
        ]
    }

    fn rack(&self) -> Vec<Element> {
        let inset = 4.0 / self.wide;
        vec![
            self.rect(self.top, self.high, 3.0),
            Self::line(self.at(inset, 1.0 / 3.0), self.at(1.0 - inset, 1.0 / 3.0)),
            Self::line(self.at(inset, 2.0 / 3.0), self.at(1.0 - inset, 2.0 / 3.0)),
        ]
    }

    fn cloud(&self) -> Vec<Element> {
        let circle = |fx: f64, fy: f64, fr: f64| {
            self.ellipse(self.at(fx, fy), (self.high * fr, self.high * fr))
        };
        vec![
            self.ellipse(self.at(0.5, 0.62), (self.wide / 2.0, self.high * 0.38)),
            circle(0.34, 0.4, 0.3),
            circle(0.64, 0.34, 0.36),
        ]
    }

    fn cylinder(&self) -> Vec<Element> {
        let cap = self.high * 0.22;
        let radii = (self.wide / 2.0, cap);
        vec![
            self.rect(self.top + cap, self.high - 2.0 * cap, 0.0),
            self.ellipse(self.at(0.5, 1.0), radii)
                .with_attr("cy", n(self.top + self.high - cap)),
            self.ellipse(self.at(0.5, 0.0), radii)
                .with_attr("cy", n(self.top + cap)),
        ]
    }

    fn octagon(&self) -> Vec<Element> {
        let cut = self.wide.min(self.high) * 0.3;
        let (left, top) = (self.left, self.top);
        let (right, bottom) = (left + self.wide, top + self.high);
        vec![self.polygon(&[
            (left + cut, top),
            (right - cut, top),
            (right, top + cut),
            (right, bottom - cut),
            (right - cut, bottom),
            (left + cut, bottom),
            (left, bottom - cut),
            (left, top + cut),
        ])]
    }
}

fn shape_element(shape: Shape, geometry: Geometry, fill: &'static str) -> Vec<Element> {
    let pen = Pen {
        left: geometry.x,
        top: geometry.y,
        wide: geometry.width,
        high: geometry.height,
        fill,
    };
    match shape {
        Shape::Circle => pen.circle(),
        Shape::Rounded => vec![pen.rect(pen.top, pen.high, 8.0)],
        Shape::Switch => pen.switch(),
        Shape::Bricks => pen.bricks(),
        Shape::Rack => pen.rack(),
        Shape::Cloud => pen.cloud(),
        Shape::Triangle => {
            vec![pen.polygon(&[pen.at(0.5, 0.0), pen.at(1.0, 1.0), pen.at(0.0, 1.0)])]
        }
        Shape::Hexagon => vec![pen.polygon(&[
            pen.at(0.25, 0.0),
            pen.at(0.75, 0.0),
            pen.at(1.0, 0.5),
            pen.at(0.75, 1.0),
            pen.at(0.25, 1.0),
            pen.at(0.0, 0.5),
        ])],
        Shape::Diamond => vec![pen.polygon(&[
            pen.at(0.5, 0.0),
            pen.at(1.0, 0.5),
            pen.at(0.5, 1.0),
            pen.at(0.0, 0.5),
        ])],
        Shape::Octagon => pen.octagon(),
        Shape::Cylinder => pen.cylinder(),
    }
}

fn device_group(device: &Device, g: Geometry) -> Element {
    let (shape, fill) = icon_of(device.kind);
    let mut group = el("g", &[("id", device.id.clone())]);
    if device.state == State::Vanished {
        group.set_attr("opacity", "0.45");
    }
    let tip = match &device.address {
        Some(address) => format!("{} ({address})", device.name),
        None => device.name.clone(),
    };
    let mut title = Element::new("title");
    title.children.push(xml::Node::Text(tip));
    group.children.push(xml::Node::Element(title));
    for part in shape_element(shape, g, fill) {
        let part = if device.state == State::Vanished {
            part.with_attr("stroke-dasharray", "4 3")
        } else {
            part
        };
        group.children.push(xml::Node::Element(part));
    }
    group.children.push(xml::Node::Element(text_el(
        &shorten(&device.name),
        g.x + g.width / 2.0,
        g.y + g.height + 17.0,
        12.0,
        false,
    )));
    group
}

/// The icon and its label as one box: where links start and end, so a link
/// never runs through a name.
fn node_box(device: &Device, icon: Geometry) -> Geometry {
    let label = to_f64(shorten(&device.name).chars().count()) * 6.8 + 10.0;
    let width = icon.width.max(label);
    Geometry {
        x: icon.x + (icon.width - width) / 2.0,
        y: icon.y,
        width,
        height: icon.height + LABEL_ROOM - 8.0,
    }
}

/// A device as the links see it: the icon, and the icon with its label.
#[derive(Clone, Copy)]
struct Node {
    icon: Geometry,
    cluster: Geometry,
}

/// How far along the unit direction `(dx, dy)` from `from` a ray leaves `rect`.
fn exit_distance(from: (f64, f64), direction: (f64, f64), rect: Geometry) -> f64 {
    let along = |origin: f64, step: f64, low: f64, high: f64| {
        if step.abs() < 1e-9 {
            f64::INFINITY
        } else if step > 0.0 {
            (high - origin) / step
        } else {
            (low - origin) / step
        }
    };
    along(from.0, direction.0, rect.x, rect.x + rect.width).min(along(
        from.1,
        direction.1,
        rect.y,
        rect.y + rect.height,
    ))
}

fn to_f64(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

/// The two device ids of a link in a fixed order, to group parallel links.
fn pair_key(link: &Link) -> (&str, &str) {
    if link.a.device < link.b.device {
        (link.a.device.as_str(), link.b.device.as_str())
    } else {
        (link.b.device.as_str(), link.a.device.as_str())
    }
}

/// The links, each between its two devices.
fn link_elements(topology: &Topology, nodes: &BTreeMap<&str, Node>) -> Vec<Element> {
    let mut seen: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut total: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for link in &topology.links {
        *total.entry(pair_key(link)).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for link in &topology.links {
        let ends = (
            nodes.get(link.a.device.as_str()),
            nodes.get(link.b.device.as_str()),
        );
        let (Some(from), Some(to)) = ends else {
            continue;
        };
        if link.a.device == link.b.device {
            continue;
        }
        let pair = pair_key(link);
        let index = seen.entry(pair).or_insert(0);
        let shift = (to_f64(*index) - (to_f64(total[&pair]) - 1.0) / 2.0) * PARALLEL_GAP;
        *index += 1;
        out.push(link_group(link, *from, *to, shift));
    }
    out
}

fn centre(rect: Geometry) -> (f64, f64) {
    (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// A link: a line from icon to icon (a device's label hides the part of it
/// that passes under the name) and each interface name just outside the
/// device's label.
fn link_group(link: &Link, from: Node, to: Node, shift: f64) -> Element {
    let (start, end) = (centre(from.icon), centre(to.icon));
    let length = (end.0 - start.0).hypot(end.1 - start.1).max(1.0);
    let u = ((end.0 - start.0) / length, (end.1 - start.1) / length);
    let side = (-u.1 * shift, u.0 * shift);
    let backwards = (-u.0, -u.1);
    let leave = exit_distance(start, u, from.icon);
    let arrive = exit_distance(end, backwards, to.icon);
    let first = (
        start.0 + side.0 + u.0 * leave,
        start.1 + side.1 + u.1 * leave,
    );
    let last = (
        end.0 + side.0 + backwards.0 * arrive,
        end.1 + side.1 + backwards.1 * arrive,
    );
    let mut group = el("g", &[("id", link.id.clone())]);
    let mut stroke = el(
        "line",
        &[
            ("x1", n(first.0)),
            ("y1", n(first.1)),
            ("x2", n(last.0)),
            ("y2", n(last.1)),
            ("stroke", "#5b6670".to_owned()),
            ("stroke-width", "2".to_owned()),
        ],
    );
    if link.state == State::Vanished {
        stroke.set_attr("stroke-dasharray", "6 4");
        group.set_attr("opacity", "0.45");
    }
    group.children.push(xml::Node::Element(stroke));
    let cap = length * 0.45;
    for (interface, origin, direction, cluster) in [
        (&link.a.interface, start, u, from.cluster),
        (&link.b.interface, end, backwards, to.cluster),
    ] {
        if !interface.trim().is_empty() {
            // Far enough out that the name, which is centred on the line, clears the device.
            let half_text = to_f64(interface.chars().count()) * 3.4;
            let clear = (exit_distance(origin, direction, cluster)
                + 4.0
                + half_text * direction.0.abs()
                + 7.0 * direction.1.abs())
            .min(cap);
            let at = (
                origin.0 + side.0 + direction.0 * clear,
                origin.1 + side.1 + direction.1 * clear,
            );
            group.children.push(xml::Node::Element(text_el(
                interface,
                at.0,
                at.1 + 4.0,
                11.0,
                true,
            )));
        }
    }
    group
}

/// The bounding box of the node boxes.
fn extent(boxes: &[Geometry]) -> (f64, f64, f64, f64) {
    let left = boxes.iter().map(|g| g.x).fold(f64::INFINITY, f64::min);
    let top = boxes.iter().map(|g| g.y).fold(f64::INFINITY, f64::min);
    let right = boxes
        .iter()
        .map(|g| g.x + g.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let bottom = boxes
        .iter()
        .map(|g| g.y + g.height)
        .fold(f64::NEG_INFINITY, f64::max);
    (left, top, right, bottom)
}

/// Draw `topology`. Devices with no position are placed first, on a copy, so
/// the drawing is complete; the topology itself is not changed.
#[must_use]
pub fn render(topology: &Topology, direction: Direction) -> Drawing {
    let mut placed = topology.clone();
    layout::place(&mut placed, direction);
    let boxes: Vec<Geometry> = placed
        .devices
        .iter()
        .filter_map(|device| device.geometry.map(|g| node_box(device, g)))
        .collect();
    if boxes.is_empty() {
        return empty();
    }
    let (left, top, right, bottom) = extent(&boxes);
    let (width, height) = (
        (right - left + 2.0 * MARGIN).max(120.0),
        (bottom - top + 2.0 * MARGIN).max(120.0),
    );
    let (ox, oy) = (MARGIN - left, MARGIN - top);
    for device in &mut placed.devices {
        if let Some(g) = &mut device.geometry {
            g.x += ox;
            g.y += oy;
        }
    }
    let nodes: BTreeMap<&str, Node> = placed
        .devices
        .iter()
        .filter_map(|device| {
            device.geometry.map(|icon| {
                (
                    device.id.as_str(),
                    Node {
                        icon,
                        cluster: node_box(device, icon),
                    },
                )
            })
        })
        .collect();
    let mut root = el(
        "svg",
        &[
            ("xmlns", "http://www.w3.org/2000/svg".to_owned()),
            ("width", n(width)),
            ("height", n(height)),
            ("viewBox", format!("0 0 {} {}", n(width), n(height))),
        ],
    );
    root.children.push(xml::Node::Element(el(
        "rect",
        &[
            ("width", n(width)),
            ("height", n(height)),
            ("fill", "#ffffff".to_owned()),
        ],
    )));
    for link in link_elements(&placed, &nodes) {
        root.children.push(xml::Node::Element(link));
    }
    for device in &placed.devices {
        if let Some(g) = device.geometry {
            root.children
                .push(xml::Node::Element(device_group(device, g)));
        }
    }
    Drawing {
        svg: xml::write(&root),
        width,
        height,
    }
}

fn empty() -> Drawing {
    let mut root = el(
        "svg",
        &[
            ("xmlns", "http://www.w3.org/2000/svg".to_owned()),
            ("width", "240".to_owned()),
            ("height", "120".to_owned()),
            ("viewBox", "0 0 240 120".to_owned()),
        ],
    );
    root.children.push(xml::Node::Element(el(
        "rect",
        &[
            ("width", "240".to_owned()),
            ("height", "120".to_owned()),
            ("fill", "#ffffff".to_owned()),
        ],
    )));
    root.children.push(xml::Node::Element(text_el(
        "No devices",
        120.0,
        64.0,
        14.0,
        false,
    )));
    Drawing {
        svg: xml::write(&root),
        width: 240.0,
        height: 120.0,
    }
}
