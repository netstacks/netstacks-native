//! Reading and writing a topology as an uncompressed `.drawio` file.
//!
//! Every `NetStacks` fact is an attribute on the cell it describes: a device or a
//! link is an `<object>` carrying `netstacks_*` attributes around an `mxCell`,
//! and the topology's own facts sit on one hidden cell, `ns-meta`. Cells that
//! `NetStacks` did not make are kept as they were. The style tables, SVG and the
//! merge are later tasks (`docs/12` T11 and T13); this module is the file format
//! itself.

use std::collections::BTreeSet;

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::ids::mint;
use crate::model::{
    Device, DeviceKind, Endpoint, Frame, Geometry, Link, Protocol, State, Timestamp, Topology,
};
use crate::style;
use crate::xml::{self, Element, Node, XmlError};

/// The id of the hidden cell that holds the topology's own facts.
pub const META_ID: &str = "ns-meta";
/// The version of the attribute scheme written to `netstacks_format`.
pub const FORMAT_VERSION: &str = "1";

const META_STYLE: &str = "text;html=1;";

/// Why a file is not read as a topology.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The file is not well-formed XML.
    #[error(transparent)]
    Xml(#[from] XmlError),
    /// The XML is not a draw.io file.
    #[error("the file is not a draw.io diagram")]
    NotDrawio,
    /// The page is saved compressed; draw.io's File > Properties > Compressed
    /// turns that off. Reading compressed pages is `docs/12` T13.
    #[error("the diagram is saved compressed; turn off File > Properties > Compressed in draw.io")]
    Compressed,
}

pub(crate) fn rfc3339(seconds: Timestamp) -> String {
    OffsetDateTime::from_unix_timestamp(seconds)
        .ok()
        .and_then(|moment| moment.format(&Rfc3339).ok())
        .unwrap_or_default()
}

pub(crate) fn parse_time(text: &str) -> Option<Timestamp> {
    OffsetDateTime::parse(text.trim(), &Rfc3339)
        .ok()
        .map(OffsetDateTime::unix_timestamp)
}

fn number(text: Option<&str>) -> f64 {
    text.and_then(|text| text.trim().parse().ok())
        .unwrap_or(0.0)
}

fn fmt_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

/// The cell inside an `<object>`, or the element itself when it is a bare `mxCell`.
fn inner_cell(element: &Element) -> Option<&Element> {
    if element.name == "mxCell" {
        Some(element)
    } else {
        element.child("mxCell")
    }
}

fn geometry_of(cell: &Element) -> Option<Geometry> {
    let geometry = cell.child("mxGeometry")?;
    Some(Geometry {
        x: number(geometry.attr("x")),
        y: number(geometry.attr("y")),
        width: number(geometry.attr("width")),
        height: number(geometry.attr("height")),
    })
}

fn is_object(element: &Element) -> bool {
    element.name == "object" || element.name == "UserObject"
}

const DEVICE_KEYS: [&str; 12] = [
    "id",
    "label",
    "netstacks_device_id",
    "netstacks_kind",
    "netstacks_address",
    "netstacks_chassis_id",
    "netstacks_session_id",
    "netstacks_vendor",
    "netstacks_platform",
    "netstacks_first_seen",
    "netstacks_last_seen",
    "netstacks_state",
];

const LINK_KEYS: [&str; 13] = [
    "id",
    "label",
    "netstacks_link_id",
    "netstacks_a_device",
    "netstacks_a_interface",
    "netstacks_b_device",
    "netstacks_b_interface",
    "netstacks_protocol",
    "netstacks_first_seen",
    "netstacks_last_seen",
    "netstacks_state",
    "netstacks_kind",
    "netstacks_ignored",
];

fn extras(element: &Element, known: &[&str]) -> Vec<(String, String)> {
    element
        .attrs
        .iter()
        .filter(|(key, _)| !known.contains(&key.as_str()))
        .cloned()
        .collect()
}

/// The cell's own style, or `None` when it is the one `NetStacks` writes by default.
fn custom_style(cell: &Element, default: &str) -> Option<String> {
    non_empty(cell.attr("style").map(str::to_owned)).filter(|style| style != default)
}

fn read_device(element: &Element) -> Option<Device> {
    let cell = inner_cell(element)?;
    let id = element.attr("netstacks_device_id")?.to_owned();
    let attr = |key: &str| non_empty(element.attr(key).map(str::to_owned));
    let kind = DeviceKind::from_key(element.attr("netstacks_kind").unwrap_or_default());
    let state = State::from_key(element.attr("netstacks_state").unwrap_or_default());
    Some(Device {
        id,
        name: label_text(element.attr("label").unwrap_or_default()),
        kind,
        address: attr("netstacks_address"),
        chassis_id: attr("netstacks_chassis_id"),
        session_id: attr("netstacks_session_id"),
        vendor: attr("netstacks_vendor"),
        platform: attr("netstacks_platform"),
        first_seen: element.attr("netstacks_first_seen").and_then(parse_time),
        last_seen: element.attr("netstacks_last_seen").and_then(parse_time),
        state,
        geometry: geometry_of(cell),
        style: custom_style(cell, &style::default_device_style(kind, state)),
        extra: extras(element, &DEVICE_KEYS),
    })
}

fn read_link(element: &Element) -> Option<Link> {
    let cell = inner_cell(element)?;
    let id = element.attr("netstacks_link_id")?.to_owned();
    let state = State::from_key(element.attr("netstacks_state").unwrap_or_default());
    let end = |cell_key: &str, device_key: &str, interface_key: &str| Endpoint {
        device: cell
            .attr(cell_key)
            .or_else(|| element.attr(device_key))
            .unwrap_or_default()
            .to_owned(),
        interface: element.attr(interface_key).unwrap_or_default().to_owned(),
    };
    Some(Link {
        id,
        a: end("source", "netstacks_a_device", "netstacks_a_interface"),
        b: end("target", "netstacks_b_device", "netstacks_b_interface"),
        protocol: Protocol::from_key(element.attr("netstacks_protocol").unwrap_or_default()),
        first_seen: element.attr("netstacks_first_seen").and_then(parse_time),
        last_seen: element.attr("netstacks_last_seen").and_then(parse_time),
        state,
        style: custom_style(cell, &style::default_link_style(state)),
        label: element.attr("label").map(str::to_owned),
        extra: extras(element, &LINK_KEYS),
    })
}

fn split_ids(text: Option<&str>) -> BTreeSet<String> {
    text.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The object id of a cell element (its `id`).
fn cell_id(element: &Element) -> &str {
    element.attr("id").unwrap_or_default()
}

/// Read a topology from the text of a `.drawio` file.
///
/// # Errors
///
/// [`ReadError`] when the text is not XML, is not a draw.io diagram, or holds a
/// compressed page.
pub fn read(text: &str) -> Result<Topology, ReadError> {
    let root = xml::parse(text)?;
    let (mxfile, mut diagrams) = if root.name == "mxfile" {
        (
            root.attrs.clone(),
            root.elements()
                .filter(|element| element.name == "diagram")
                .cloned()
                .collect::<Vec<_>>(),
        )
    } else if root.name == "mxGraphModel" {
        (
            Vec::new(),
            vec![Element::new("diagram").with_child(root.clone())],
        )
    } else {
        return Err(ReadError::NotDrawio);
    };
    if diagrams.is_empty() {
        return Err(ReadError::NotDrawio);
    }
    let first = diagrams.remove(0);
    let Some(model) = first.child("mxGraphModel") else {
        return Err(if first.text().trim().is_empty() {
            ReadError::NotDrawio
        } else {
            ReadError::Compressed
        });
    };
    let cells = model.child("root").ok_or(ReadError::NotDrawio)?;
    let mut topology = Topology::new(first.attr("name").unwrap_or_default());
    topology.frame = Frame {
        mxfile,
        diagram_id: first.attr("id").map(str::to_owned),
        graph: model.attrs.clone(),
        other_pages: diagrams,
    };
    sort_cells(&mut topology, cells);
    Ok(topology)
}

/// Put each cell of the page where it belongs.
fn sort_cells(topology: &mut Topology, cells: &Element) {
    let mut originals: Vec<Element> = Vec::new();
    let mut links: Vec<(Link, Element)> = Vec::new();
    let mut stored_ever = BTreeSet::new();
    let mut stored_removed = BTreeSet::new();
    for element in cells.elements() {
        if element.name == "mxCell" && matches!(cell_id(element), "0" | "1") {
            continue;
        }
        if is_object(element) && cell_id(element) == META_ID {
            element
                .attr("netstacks_topology_id")
                .unwrap_or_default()
                .clone_into(&mut topology.id);
            topology.discovered_at = element.attr("netstacks_discovered_at").and_then(parse_time);
            stored_ever = split_ids(element.attr("netstacks_ids_written"));
            stored_removed = split_ids(element.attr("netstacks_ids_removed"));
        } else if let Some(device) = is_object(element).then(|| read_device(element)).flatten() {
            place_device(topology, &mut originals, device, element);
        } else if let Some(link) = is_object(element).then(|| read_link(element)).flatten() {
            links.push((link, element.clone()));
        } else {
            topology.other_cells.push(element.clone());
        }
    }
    for (link, source) in links {
        if topology.links.iter().any(|kept| kept.id == link.id)
            || topology.device(&link.a.device).is_none()
            || topology.device(&link.b.device).is_none()
        {
            topology.other_cells.push(strip_identity(source));
        } else {
            topology.links.push(link);
        }
    }
    let present: BTreeSet<String> = topology
        .devices
        .iter()
        .map(|device| device.id.clone())
        .chain(topology.links.iter().map(|link| link.id.clone()))
        .collect();
    // Whatever the file once held and no longer does, the user removed.
    let mut removed = stored_removed;
    removed.extend(stored_ever.difference(&present).cloned());
    removed.retain(|id| !present.contains(id));
    topology.ids_ever = stored_ever.union(&present).cloned().collect();
    topology.ids_removed = removed;
}

/// Add a device, or set a duplicate aside as a plain cell. A copy pasted in
/// draw.io keeps the `netstacks_device_id` attribute; the cell whose own id is
/// the device id is the device.
fn place_device(
    topology: &mut Topology,
    originals: &mut Vec<Element>,
    device: Device,
    element: &Element,
) {
    let Some(at) = topology
        .devices
        .iter()
        .position(|kept| kept.id == device.id)
    else {
        topology.devices.push(device);
        originals.push(element.clone());
        return;
    };
    let new_is_own = cell_id(element) == device.id;
    let old_is_own = cell_id(&originals[at]) == device.id;
    if new_is_own && !old_is_own {
        topology.devices[at] = device;
        let displaced = std::mem::replace(&mut originals[at], element.clone());
        topology.other_cells.push(strip_identity(displaced));
    } else {
        topology.other_cells.push(strip_identity(element.clone()));
    }
}

/// A cell kept as a plain draw.io shape: without `NetStacks` identity, so it is
/// not read as a device or link again.
fn strip_identity(mut element: Element) -> Element {
    element
        .attrs
        .retain(|(key, _)| !key.starts_with("netstacks_"));
    element
}

fn put(object: &mut Element, key: &str, value: Option<&str>) {
    if let Some(value) = value {
        object.set_attr(key, value);
    }
}

fn geometry_element(geometry: Geometry) -> Element {
    Element::new("mxGeometry")
        .with_attr("x", fmt_number(geometry.x))
        .with_attr("y", fmt_number(geometry.y))
        .with_attr("width", fmt_number(geometry.width))
        .with_attr("height", fmt_number(geometry.height))
        .with_attr("as", "geometry")
}

fn device_cell(device: &Device) -> Element {
    let mut cell = Element::new("mxCell")
        .with_attr(
            "style",
            device
                .style
                .clone()
                .unwrap_or_else(|| style::default_device_style(device.kind, device.state)),
        )
        .with_attr("vertex", "1")
        .with_attr("parent", "1");
    if let Some(geometry) = device.geometry {
        cell = cell.with_child(geometry_element(geometry));
    }
    cell
}

fn device_object(device: &Device) -> Element {
    let mut object = Element::new("object")
        .with_attr("label", html_label(&device.name))
        .with_attr("id", device.id.clone())
        .with_attr("netstacks_device_id", device.id.clone())
        .with_attr("netstacks_kind", device.kind.key());
    put(&mut object, "netstacks_address", device.address.as_deref());
    put(
        &mut object,
        "netstacks_chassis_id",
        device.chassis_id.as_deref(),
    );
    put(
        &mut object,
        "netstacks_session_id",
        device.session_id.as_deref(),
    );
    put(&mut object, "netstacks_vendor", device.vendor.as_deref());
    put(
        &mut object,
        "netstacks_platform",
        device.platform.as_deref(),
    );
    if let Some(seen) = device.first_seen {
        object.set_attr("netstacks_first_seen", rfc3339(seen));
    }
    if let Some(seen) = device.last_seen {
        object.set_attr("netstacks_last_seen", rfc3339(seen));
    }
    object.set_attr("netstacks_state", device.state.key());
    object.attrs.extend(device.extra.iter().cloned());
    object.with_child(device_cell(device))
}

/// The label draw.io shows on a link: `Gi0/1 — Gi0/2`.
#[must_use]
pub fn default_link_label(link: &Link) -> String {
    format!("{} \u{2014} {}", link.a.interface, link.b.interface)
}

fn link_object(link: &Link) -> Element {
    let label = link
        .label
        .clone()
        .unwrap_or_else(|| html_label(&default_link_label(link)));
    let mut object = Element::new("object")
        .with_attr("label", label)
        .with_attr("id", link.id.clone())
        .with_attr("netstacks_link_id", link.id.clone())
        .with_attr("netstacks_a_device", link.a.device.clone())
        .with_attr("netstacks_a_interface", link.a.interface.clone())
        .with_attr("netstacks_b_device", link.b.device.clone())
        .with_attr("netstacks_b_interface", link.b.interface.clone())
        .with_attr("netstacks_protocol", link.protocol.key());
    if let Some(seen) = link.first_seen {
        object.set_attr("netstacks_first_seen", rfc3339(seen));
    }
    if let Some(seen) = link.last_seen {
        object.set_attr("netstacks_last_seen", rfc3339(seen));
    }
    object.set_attr("netstacks_state", link.state.key());
    object.attrs.extend(link.extra.iter().cloned());
    let cell = Element::new("mxCell")
        .with_attr(
            "style",
            link.style
                .clone()
                .unwrap_or_else(|| style::default_link_style(link.state)),
        )
        .with_attr("edge", "1")
        .with_attr("parent", "1")
        .with_attr("source", link.a.device.clone())
        .with_attr("target", link.b.device.clone())
        .with_child(
            Element::new("mxGeometry")
                .with_attr("relative", "1")
                .with_attr("as", "geometry"),
        );
    object.with_child(cell)
}

fn meta_object(topology: &Topology, ever: &BTreeSet<String>) -> Element {
    let join = |ids: &BTreeSet<String>| ids.iter().cloned().collect::<Vec<_>>().join(",");
    let mut object = Element::new("object")
        .with_attr("label", "")
        .with_attr("id", META_ID)
        .with_attr("netstacks_topology_id", topology.id.clone())
        .with_attr("netstacks_format", FORMAT_VERSION);
    if let Some(at) = topology.discovered_at {
        object.set_attr("netstacks_discovered_at", rfc3339(at));
    }
    object.set_attr("netstacks_ids_written", join(ever));
    object.set_attr("netstacks_ids_removed", join(&topology.ids_removed));
    let cell = Element::new("mxCell")
        .with_attr("style", META_STYLE)
        .with_attr("vertex", "1")
        .with_attr("visible", "0")
        .with_attr("parent", "1")
        .with_child(geometry_element(Geometry {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }));
    object.with_child(cell)
}

fn default_graph() -> Vec<(String, String)> {
    [
        ("dx", "0"),
        ("dy", "0"),
        ("grid", "1"),
        ("gridSize", "10"),
        ("guides", "1"),
        ("tooltips", "1"),
        ("connect", "1"),
        ("arrows", "1"),
        ("fold", "1"),
        ("page", "1"),
        ("pageScale", "1"),
        ("pageWidth", "1169"),
        ("pageHeight", "827"),
        ("math", "0"),
        ("shadow", "0"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect()
}

/// The element tree of a topology's file.
#[must_use]
pub fn to_element(topology: &Topology) -> Element {
    let mut ever = topology.ids_ever.clone();
    ever.extend(topology.devices.iter().map(|device| device.id.clone()));
    ever.extend(topology.links.iter().map(|link| link.id.clone()));
    let mut root = Element::new("root")
        .with_child(Element::new("mxCell").with_attr("id", "0"))
        .with_child(
            Element::new("mxCell")
                .with_attr("id", "1")
                .with_attr("parent", "0"),
        )
        .with_child(meta_object(topology, &ever));
    for device in &topology.devices {
        root.children.push(Node::Element(device_object(device)));
    }
    for link in &topology.links {
        root.children.push(Node::Element(link_object(link)));
    }
    for other in &topology.other_cells {
        root.children.push(Node::Element(other.clone()));
    }
    let mut model = Element::new("mxGraphModel");
    model.attrs = if topology.frame.graph.is_empty() {
        default_graph()
    } else {
        topology.frame.graph.clone()
    };
    let model = model.with_child(root);
    let diagram_id = topology
        .frame
        .diagram_id
        .clone()
        .unwrap_or_else(|| mint("ns-page-", &BTreeSet::new()));
    let mut file = Element::new("mxfile");
    file.attrs = if topology.frame.mxfile.is_empty() {
        vec![
            ("host".to_owned(), "NetStacks".to_owned()),
            ("agent".to_owned(), "NetStacks".to_owned()),
        ]
    } else {
        topology.frame.mxfile.clone()
    };
    let mut file = file.with_child(
        Element::new("diagram")
            .with_attr("id", diagram_id)
            .with_attr("name", topology.name.clone())
            .with_child(model),
    );
    for page in &topology.frame.other_pages {
        file.children.push(Node::Element(page.clone()));
    }
    file
}

/// Write a topology as the text of an uncompressed `.drawio` file.
#[must_use]
pub fn write(topology: &Topology) -> String {
    xml::write(&to_element(topology))
}

/// A name as the `label` of a cell whose style has `html=1`: draw.io reads the
/// label as HTML, so `<` and `&` are escaped and a newline is a `<br>`.
fn html_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("<br>"),
            other => out.push(other),
        }
    }
    out
}

/// The text of a `label` that draw.io holds as HTML: line breaks become newlines,
/// other tags are dropped and the entities decoded.
fn label_text(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut rest = label;
    while let Some(character) = rest.chars().next() {
        if character == '<'
            && let Some(end) = rest.find('>')
        {
            let tag = rest[1..end]
                .trim()
                .trim_end_matches('/')
                .trim()
                .to_ascii_lowercase();
            if tag == "br" {
                out.push('\n');
            }
            rest = &rest[end + 1..];
        } else if character == '&'
            && let Some(end) = rest.find(';').filter(|end| *end <= 8)
            && let Some(decoded) = entity(&rest[1..end])
        {
            out.push(decoded);
            rest = &rest[end + 1..];
        } else {
            out.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    out
}

fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" | "#39" => Some('\''),
        "nbsp" => Some(' '),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
