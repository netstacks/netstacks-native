//! Exporting a topology: a `.drawio` copy, SVG, PNG and JSON.
//!
//! Every format is built from the model alone and written by this crate; there
//! is no Graphviz, no `dot` and no other process. Devices that have no position
//! are placed first, on a copy, so an export is always complete. Nothing here
//! sees a secret: the model holds none.

use serde::{Deserialize, Serialize};

use crate::drawio::{parse_time, rfc3339};
use crate::layout::{self, Direction};
use crate::model::{
    Device, DeviceKind, Endpoint, Geometry, Link, Protocol, State, Timestamp, Topology,
};
use crate::{drawio, svg};

/// The largest side of a PNG, in pixels.
pub const MAX_PNG_SIDE: u32 = 16_384;
/// The `format` field of the JSON export.
pub const JSON_FORMAT: &str = "netstacks-topology";
/// The version of the JSON export.
pub const JSON_VERSION: u32 = 1;

/// Why an export or an import failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    /// The map is too large to rasterise at this scale.
    #[error("the map is too large for a PNG at {0}x; use SVG or a smaller scale")]
    TooLarge(u32),
    /// The SVG did not render.
    #[error("the map could not be drawn: {0}")]
    Render(String),
    /// The PNG did not encode.
    #[error("the PNG could not be written: {0}")]
    Encode(String),
    /// The JSON is not a topology export.
    #[error("the JSON is not a NetStacks topology: {0}")]
    Json(String),
    /// The file could not be written.
    #[error("the file could not be written: {0}")]
    Io(String),
}

/// How many pixels per drawing unit a PNG has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    /// One pixel per unit.
    #[default]
    X1,
    /// Two pixels per unit.
    X2,
}

impl Scale {
    /// The factor as a whole number, for messages.
    #[must_use]
    pub fn times(self) -> u32 {
        match self {
            Self::X1 => 1,
            Self::X2 => 2,
        }
    }

    /// The factor.
    #[must_use]
    pub fn factor(self) -> f32 {
        match self {
            Self::X1 => 1.0,
            Self::X2 => 2.0,
        }
    }
}

/// The topology as it is drawn: devices without a position are placed in `direction`.
fn placed(topology: &Topology, direction: Direction) -> Topology {
    let mut copy = topology.clone();
    layout::place(&mut copy, direction);
    copy
}

/// The text of an uncompressed `.drawio` file for `topology`.
#[must_use]
pub fn drawio(topology: &Topology, direction: Direction) -> String {
    drawio::write(&placed(topology, direction))
}

/// The map as an SVG document.
#[must_use]
pub fn svg(topology: &Topology, direction: Direction) -> String {
    svg::render(topology, direction).svg
}

fn font_database() -> resvg::usvg::fontdb::Database {
    let mut database = resvg::usvg::fontdb::Database::new();
    database.load_system_fonts();
    let has = |database: &resvg::usvg::fontdb::Database, family: &str| {
        database
            .faces()
            .any(|face| face.families.iter().any(|(name, _)| name == family))
    };
    let preferred = [
        "Helvetica Neue",
        "Segoe UI",
        "Arial",
        "DejaVu Sans",
        "Noto Sans",
        "Liberation Sans",
        "Ubuntu",
        "Cantarell",
    ];
    let chosen = preferred
        .iter()
        .find(|family| has(&database, family))
        .map(|family| (*family).to_owned())
        .or_else(|| {
            database
                .faces()
                .next()
                .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
        });
    if let Some(family) = chosen {
        database.set_sans_serif_family(family);
    }
    database
}

/// The map as PNG bytes at `scale`.
///
/// # Errors
///
/// [`ExportError`] when the map is larger than [`MAX_PNG_SIDE`] pixels at that
/// scale, or cannot be drawn or encoded.
pub fn png(
    topology: &Topology,
    scale: Scale,
    direction: Direction,
) -> Result<Vec<u8>, ExportError> {
    let drawing = svg::render(topology, direction);
    let mut options = resvg::usvg::Options::default();
    *options.fontdb_mut() = font_database();
    let tree = resvg::usvg::Tree::from_str(&drawing.svg, &options)
        .map_err(|error| ExportError::Render(error.to_string()))?;
    let factor = scale.factor();
    let size = tree
        .size()
        .to_int_size()
        .scale_by(factor)
        .filter(|size| size.width() <= MAX_PNG_SIDE && size.height() <= MAX_PNG_SIDE)
        .ok_or(ExportError::TooLarge(scale.times()))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or_else(|| ExportError::Render("the picture has no size".to_owned()))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(factor, factor),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|error| ExportError::Encode(error.to_string()))
}

/// One of the export formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A `.drawio` file.
    Drawio,
    /// A coloured SVG.
    Svg,
    /// A PNG at a scale.
    Png(Scale),
    /// Versioned JSON.
    Json,
}

impl Format {
    /// The file name extension, without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Drawio => "drawio",
            Self::Svg => "svg",
            Self::Png(_) => "png",
            Self::Json => "json",
        }
    }

    /// The bytes of `topology` in this format, devices without a position placed
    /// in `direction`.
    ///
    /// # Errors
    ///
    /// [`ExportError`] when a PNG is too large or fails to render.
    pub fn render(self, topology: &Topology, direction: Direction) -> Result<Vec<u8>, ExportError> {
        match self {
            Self::Drawio => Ok(drawio(topology, direction).into_bytes()),
            Self::Svg => Ok(svg(topology, direction).into_bytes()),
            Self::Png(scale) => png(topology, scale, direction),
            Self::Json => Ok(json(topology).into_bytes()),
        }
    }
}

/// Write `topology` to `path` in `format`.
///
/// # Errors
///
/// [`ExportError`] when rendering or writing fails.
pub fn write_to(
    topology: &Topology,
    format: Format,
    direction: Direction,
    path: &std::path::Path,
) -> Result<(), ExportError> {
    let bytes = format.render(topology, direction)?;
    std::fs::write(path, bytes).map_err(|error| ExportError::Io(error.to_string()))
}

#[derive(Serialize, Deserialize)]
struct JsonFile {
    format: String,
    version: u32,
    id: String,
    name: String,
    discovered_at: Option<String>,
    devices: Vec<JsonDevice>,
    links: Vec<JsonLink>,
}

#[derive(Serialize, Deserialize)]
struct JsonDevice {
    id: String,
    name: String,
    kind: String,
    address: Option<String>,
    chassis_id: Option<String>,
    session_id: Option<String>,
    vendor: Option<String>,
    platform: Option<String>,
    first_seen: Option<String>,
    last_seen: Option<String>,
    state: String,
    x: Option<f64>,
    y: Option<f64>,
}

#[derive(Serialize, Deserialize)]
struct JsonLink {
    id: String,
    a: JsonEnd,
    b: JsonEnd,
    protocol: String,
    first_seen: Option<String>,
    last_seen: Option<String>,
    state: String,
}

#[derive(Serialize, Deserialize)]
struct JsonEnd {
    device: String,
    interface: String,
}

fn stamp(time: Option<Timestamp>) -> Option<String> {
    time.map(rfc3339)
}

/// The devices and links with their `NetStacks` attributes, as versioned JSON
/// for scripts. Positions are those in the file; a device without one has none.
///
/// # Panics
///
/// Never: the document is plain data.
#[must_use]
pub fn json(topology: &Topology) -> String {
    let file = JsonFile {
        format: JSON_FORMAT.to_owned(),
        version: JSON_VERSION,
        id: topology.id.clone(),
        name: topology.name.clone(),
        discovered_at: stamp(topology.discovered_at),
        devices: topology
            .devices
            .iter()
            .map(|device| JsonDevice {
                id: device.id.clone(),
                name: device.name.clone(),
                kind: device.kind.key().to_owned(),
                address: device.address.clone(),
                chassis_id: device.chassis_id.clone(),
                session_id: device.session_id.clone(),
                vendor: device.vendor.clone(),
                platform: device.platform.clone(),
                first_seen: stamp(device.first_seen),
                last_seen: stamp(device.last_seen),
                state: device.state.key().to_owned(),
                x: device.geometry.map(|g| g.x),
                y: device.geometry.map(|g| g.y),
            })
            .collect(),
        links: topology
            .links
            .iter()
            .map(|link| JsonLink {
                id: link.id.clone(),
                a: JsonEnd {
                    device: link.a.device.clone(),
                    interface: link.a.interface.clone(),
                },
                b: JsonEnd {
                    device: link.b.device.clone(),
                    interface: link.b.interface.clone(),
                },
                protocol: link.protocol.key().to_owned(),
                first_seen: stamp(link.first_seen),
                last_seen: stamp(link.last_seen),
                state: link.state.key().to_owned(),
            })
            .collect(),
    };
    let mut text = serde_json::to_string_pretty(&file).unwrap_or_default();
    text.push('\n');
    text
}

/// Read what [`json`] wrote.
///
/// # Errors
///
/// [`ExportError::Json`] when the text is not JSON, is not a `NetStacks`
/// topology export, or is a newer version than this build reads.
pub fn from_json(text: &str) -> Result<Topology, ExportError> {
    let file: JsonFile =
        serde_json::from_str(text).map_err(|error| ExportError::Json(error.to_string()))?;
    if file.format != JSON_FORMAT {
        return Err(ExportError::Json(format!("format {:?}", file.format)));
    }
    if file.version > JSON_VERSION {
        return Err(ExportError::Json(format!(
            "version {} is newer than this build reads",
            file.version
        )));
    }
    let mut topology = Topology::new(&file.name);
    if !file.id.is_empty() {
        topology.id = file.id;
    }
    topology.discovered_at = file.discovered_at.as_deref().and_then(parse_time);
    for device in file.devices {
        topology.ids_ever.insert(device.id.clone());
        topology.devices.push(Device {
            id: device.id,
            name: device.name,
            kind: DeviceKind::from_key(&device.kind),
            address: device.address,
            chassis_id: device.chassis_id,
            session_id: device.session_id,
            vendor: device.vendor,
            platform: device.platform,
            first_seen: device.first_seen.as_deref().and_then(parse_time),
            last_seen: device.last_seen.as_deref().and_then(parse_time),
            state: State::from_key(&device.state),
            geometry: device.x.zip(device.y).map(|(x, y)| {
                let (width, height) = crate::style::device_size(DeviceKind::from_key(&device.kind));
                Geometry {
                    x,
                    y,
                    width,
                    height,
                }
            }),
            style: None,
            extra: Vec::new(),
        });
    }
    for link in file.links {
        topology.ids_ever.insert(link.id.clone());
        topology.links.push(Link {
            id: link.id,
            a: Endpoint {
                device: link.a.device,
                interface: link.a.interface,
            },
            b: Endpoint {
                device: link.b.device,
                interface: link.b.interface,
            },
            protocol: Protocol::from_key(&link.protocol),
            first_seen: link.first_seen.as_deref().and_then(parse_time),
            last_seen: link.last_seen.as_deref().and_then(parse_time),
            state: State::from_key(&link.state),
            style: None,
            label: None,
            extra: Vec::new(),
        });
    }
    Ok(topology)
}

#[cfg(test)]
mod tests;
