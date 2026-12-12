//! COSMIC's own theme, read from its configuration files, for the GNOME skin
//! on a COSMIC desktop (`docs/06` §2). Parsing is separate from reading:
//! [`CosmicTheme::read`] takes a closure that returns the text of a file, so
//! it runs on the fixture files of the tests as it does on the user's.
//!
//! cosmic-config stores each field of a theme as one RON file under
//! `cosmic/com.system76.CosmicTheme.{Dark,Light}/v2/`; only the few fields
//! this app maps are read, by hand, and each is optional: a file COSMIC did
//! not write leaves our own token in place.

use crate::desktop_glass::{BACKGROUND, DEFAULT_ALPHA, SWITCH, base_alpha, switch};
use crate::tokens::Color;

/// COSMIC's mode switch, relative to `cosmic/`; its `is_dark` file holds a bool.
const MODE: &str = "com.system76.CosmicTheme.Mode/v1/is_dark";

/// The fields of a COSMIC theme this app follows, as read at one moment.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CosmicTheme {
    /// Whether COSMIC is in its light mode (`is_dark` false); dark when unset.
    pub system_light: bool,
    /// The alpha of a frosted window, or `None` when windows are not frosted.
    pub frosted: Option<u8>,
    /// Whether maximized windows stay frosted (`frosted_maximized_apps`).
    pub frosted_maximized: bool,
    /// The accent colour (`accent_button.base`).
    pub accent: Option<Color>,
    /// Text on the accent colour (`accent_button.on`).
    pub on_accent: Option<Color>,
    /// The window background (`background.base`).
    pub background: Option<Color>,
    /// Text on the window background (`background.on`).
    pub background_on: Option<Color>,
    /// The container background of panels and chrome (`primary.base`).
    pub primary: Option<Color>,
    /// Text on a container (`primary.on`).
    pub primary_on: Option<Color>,
    /// The popover, menu and dialog background (`secondary.base`).
    pub secondary: Option<Color>,
    /// The divider of a window (`background.divider`).
    pub divider: Option<Color>,
    /// The border of a control (`primary.component.border`).
    pub border: Option<Color>,
    /// The success colour.
    pub success: Option<Color>,
    /// The warning colour.
    pub warning: Option<Color>,
    /// The destructive colour.
    pub destructive: Option<Color>,
    /// The small corner radius, in logical pixels (`radius_s`).
    pub radius_s: Option<u16>,
    /// The medium corner radius, in logical pixels (`radius_m`).
    pub radius_m: Option<u16>,
}

impl CosmicTheme {
    /// The theme of a light or dark window, where `light` is the app's own
    /// choice, or `None` to follow COSMIC's mode. `read` returns the text of a
    /// file named relative to `cosmic/`, the user's file before a system one.
    #[must_use]
    pub fn read(light: Option<bool>, read: &dyn Fn(&str) -> Option<String>) -> Self {
        let system_light = read(MODE).is_some_and(|text| text.trim() == "false");
        let dir = if light.unwrap_or(system_light) {
            "com.system76.CosmicTheme.Light"
        } else {
            "com.system76.CosmicTheme.Dark"
        };
        let file = |key: &str| read(&format!("{dir}/v2/{key}"));
        let frosted = read(&format!("{dir}/{SWITCH}"))
            .is_some_and(|text| switch(&text))
            .then(|| {
                read(&format!("{dir}/{BACKGROUND}"))
                    .and_then(|text| base_alpha(&text))
                    .unwrap_or(DEFAULT_ALPHA)
            });
        let container = |key: &str| file(key).unwrap_or_default();
        let (background, primary, secondary) = (
            container("background"),
            container("primary"),
            container("secondary"),
        );
        let accent = container("accent_button");
        let status = |key: &str, palette: &str| {
            colour(&container(key), 4, "base").or_else(|| colour(&container("palette"), 4, palette))
        };
        let radii = file("corner_radii")
            .or_else(|| read(&format!("{dir}.Builder/v2/corner_radii")))
            .unwrap_or_default();
        Self {
            system_light,
            frosted,
            frosted_maximized: file("frosted_maximized_apps").is_some_and(|text| switch(&text)),
            accent: colour(&accent, 4, "base"),
            on_accent: colour(&accent, 4, "on"),
            background: colour(&background, 4, "base"),
            background_on: colour(&background, 4, "on"),
            primary: colour(&primary, 4, "base"),
            primary_on: colour(&primary, 4, "on"),
            secondary: colour(&secondary, 4, "base"),
            divider: colour(&background, 4, "divider"),
            border: colour(&primary, 8, "border"),
            success: status("success", "accent_green"),
            warning: status("warning", "accent_yellow"),
            destructive: status("destructive", "accent_red"),
            radius_s: radius(&radii, "radius_s"),
            radius_m: radius(&radii, "radius_m"),
        }
    }
}

/// The `#RRGGBBAA` (or `#RRGGBB`) colour of the line `key: "#…"` indented by
/// `indent` spaces: four for a container's own fields, eight inside its
/// `component`.
fn colour(text: &str, indent: usize, key: &str) -> Option<Color> {
    text.lines().find_map(|line| {
        let rest = line.trim_start();
        if line.len() - rest.len() != indent {
            return None;
        }
        let value = rest.strip_prefix(key)?.strip_prefix(':')?;
        hex(value.trim().trim_end_matches(',').trim_matches('"'))
    })
}

fn hex(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    if !matches!(digits.len(), 6 | 8) || !digits.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    let alpha = if digits.len() == 8 { channel(6)? } else { 255 };
    Some(Color::rgba(channel(0)?, channel(2)?, channel(4)?, alpha))
}

/// The first number of a corner radius `key: (8.0, 8.0, 8.0, 8.0)`, rounded.
fn radius(text: &str, key: &str) -> Option<u16> {
    let rest = text.split_once(&format!("{key}:"))?.1;
    let number = rest
        .trim_start()
        .strip_prefix('(')?
        .split(',')
        .next()?
        .trim()
        .parse::<f32>()
        .ok()?;
    format!("{number:.0}").parse().ok()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn data() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/cosmic")
    }

    /// The fixture: `theme-dark-v2` stands for the Dark theme's `v2` directory,
    /// and the builder file for the Builder's `corner_radii`.
    fn fixture(path: &str) -> Option<String> {
        if let Some(key) = path.strip_prefix("com.system76.CosmicTheme.Dark/v2/") {
            return std::fs::read_to_string(data().join("theme-dark-v2").join(key)).ok();
        }
        (path == "com.system76.CosmicTheme.Dark.Builder/v2/corner_radii").then(|| {
            std::fs::read_to_string(data().join("builder-dark.ron"))
                .expect("builder")
                .split_once("corner_radii:")
                .expect("radii")
                .1
                .to_string()
        })
    }

    #[test]
    fn the_owner_s_dark_theme_reads_from_the_fixture() {
        let theme = CosmicTheme::read(Some(false), &fixture);
        assert_eq!(theme.accent, Some(Color::rgb(0xff, 0xad, 0x00)));
        assert_eq!(theme.on_accent, Some(Color::rgb(0x05, 0x05, 0x05)));
        assert_eq!(theme.background, Some(Color::rgb(0x1b, 0x1b, 0x1b)));
        assert_eq!(theme.background_on, Some(Color::rgb(0xf5, 0xf5, 0xf5)));
        assert_eq!(theme.primary, Some(Color::rgb(0x27, 0x27, 0x27)));
        assert_eq!(theme.primary_on, Some(Color::rgb(0xff, 0xff, 0xff)));
        assert_eq!(theme.secondary, Some(Color::rgb(0x34, 0x34, 0x34)));
        assert_eq!(theme.divider, Some(Color::rgb(0x47, 0x47, 0x47)));
        assert_eq!(theme.border, Some(Color::rgb(0xbe, 0xbe, 0xbe)));
        assert_eq!(theme.success, Some(Color::rgb(0x92, 0xcf, 0x9c)));
        assert_eq!(theme.warning, Some(Color::rgb(0xf7, 0xe0, 0x62)));
        assert_eq!(theme.destructive, Some(Color::rgb(0xfd, 0xa1, 0xa0)));
        assert_eq!((theme.radius_s, theme.radius_m), (Some(8), Some(16)));
        assert_eq!(theme.frosted, Some(0xc2));
        assert!(!theme.frosted_maximized);
        assert!(!theme.system_light);
    }

    #[test]
    fn a_missing_file_leaves_its_fields_empty() {
        let theme = CosmicTheme::read(Some(true), &fixture);
        assert_eq!(theme, CosmicTheme::default());
        let theme = CosmicTheme::read(Some(false), &|_| None);
        assert_eq!(theme, CosmicTheme::default());
    }

    #[test]
    fn the_mode_file_decides_light_unless_the_app_chooses() {
        let light = |path: &str| (path == MODE).then(|| "false\n".to_string());
        assert!(CosmicTheme::read(None, &light).system_light);
        assert!(CosmicTheme::read(Some(false), &light).system_light);
        let dark = |path: &str| (path == MODE).then(|| "true".to_string());
        assert!(!CosmicTheme::read(None, &dark).system_light);
    }

    #[test]
    fn colours_are_found_by_indent_and_key() {
        let text = "(\n    base: \"#11223344\",\n    component: (\n        base: \"#556677FF\",\n        on: \"#010203\",\n    ),\n)";
        assert_eq!(
            colour(text, 4, "base"),
            Some(Color::rgba(0x11, 0x22, 0x33, 0x44))
        );
        assert_eq!(colour(text, 8, "base"), Some(Color::rgb(0x55, 0x66, 0x77)));
        assert_eq!(colour(text, 8, "on"), Some(Color::rgb(1, 2, 3)));
        assert_eq!(colour(text, 4, "on"), None);
        assert_eq!(hex("#12345"), None);
        assert_eq!(hex("#12345G"), None);
        assert_eq!(hex("112233"), None);
    }

    #[test]
    fn radii_round_and_reject_nonsense() {
        assert_eq!(radius("radius_s: (7.6, 0.0)", "radius_s"), Some(8));
        assert_eq!(radius("radius_s: (-3.0)", "radius_s"), None);
        assert_eq!(radius("radius_s: (x)", "radius_s"), None);
        assert_eq!(radius("radius_xs: (4.0)", "radius_s"), None);
    }

    #[test]
    fn maximized_frosting_is_its_own_switch() {
        let read = |path: &str| {
            path.ends_with("v2/frosted_maximized_apps")
                .then(|| "true".to_string())
        };
        assert!(CosmicTheme::read(Some(false), &read).frosted_maximized);
    }
}
