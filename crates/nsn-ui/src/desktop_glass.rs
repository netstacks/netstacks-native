//! Whether the desktop wants frosted glass, and how opaque: COSMIC's
//! "Frosted glass for windows" switch and its window background alpha.
//!
//! The GNOME skin asks the compositor to blur the window only when the user's
//! COSMIC desktop frosts its own windows, because on any other desktop the
//! window would show the desktop through unblurred (`docs/06` §9). Both values
//! are read from COSMIC's theme configuration files (cosmic-config, theme
//! version 2, one RON file per field); there is no desktop call involved.

use std::path::PathBuf;

/// The file holding the switch, under `cosmic/<theme dir>/`.
const SWITCH: &str = "v2/frosted_windows";

/// The file holding the window background COSMIC paints frosted windows with;
/// its `base` colour's alpha is how much of the window stays opaque.
const BACKGROUND: &str = "v2/transparent_background";

/// The alpha of COSMIC's default blur strength (`AlphaMap::medium`, 0.76154),
/// for a desktop whose background file cannot be read.
pub const DEFAULT_ALPHA: u8 = 194;

/// Where COSMIC keeps its theme for this user, found once.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopGlass {
    /// The user's configuration directory (`$XDG_CONFIG_HOME`).
    config: PathBuf,
    /// The system data directories (`$XDG_DATA_DIRS`), whose files are the
    /// default of a user who never changed the theme.
    data: Vec<PathBuf>,
}

impl DesktopGlass {
    /// The probe of the running desktop, or `None` when it is not COSMIC.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let var = |name: &str| std::env::var(name).ok();
        Self::detect(
            var("XDG_CURRENT_DESKTOP").as_deref(),
            var("XDG_CONFIG_HOME").as_deref(),
            var("HOME").as_deref(),
            var("XDG_DATA_DIRS").as_deref(),
        )
    }

    /// The probe for a desktop named as `XDG_CURRENT_DESKTOP` is, with the
    /// directories the other variables name; `None` unless the list names COSMIC.
    #[must_use]
    pub fn detect(
        desktop: Option<&str>,
        config_home: Option<&str>,
        home: Option<&str>,
        data_dirs: Option<&str>,
    ) -> Option<Self> {
        let cosmic = desktop?
            .split(':')
            .any(|name| name.trim().eq_ignore_ascii_case("COSMIC"));
        if !cosmic {
            return None;
        }
        let config = non_empty(config_home)
            .map(PathBuf::from)
            .or_else(|| non_empty(home).map(|home| PathBuf::from(home).join(".config")))?;
        let data = non_empty(data_dirs)
            .unwrap_or("/usr/local/share:/usr/share")
            .split(':')
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .collect();
        Some(Self { config, data })
    }

    /// The alpha of a frosted light or dark window, or `None` when COSMIC does
    /// not frost windows. The user's files win; without one the first system
    /// default decides, and without either the switch is off, COSMIC's own
    /// default. Reads files, so it belongs on a background executor.
    #[must_use]
    pub fn frosted(&self, light: bool) -> Option<u8> {
        let theme = if light {
            "cosmic/com.system76.CosmicTheme.Light"
        } else {
            "cosmic/com.system76.CosmicTheme.Dark"
        };
        let read = |key: &str| {
            std::iter::once(&self.config)
                .chain(&self.data)
                .find_map(|root| std::fs::read_to_string(root.join(theme).join(key)).ok())
        };
        if !read(SWITCH).is_some_and(|text| switch(&text)) {
            return None;
        }
        Some(
            read(BACKGROUND)
                .and_then(|text| base_alpha(&text))
                .unwrap_or(DEFAULT_ALPHA),
        )
    }
}

/// The switch a configuration file holds: cosmic-config stores RON, so `true`
/// or `false`; anything else counts as off.
fn switch(text: &str) -> bool {
    text.trim() == "true"
}

/// The alpha of the first `base: "#RRGGBBAA"` colour of a RON container: the
/// window background itself, ahead of its component colours.
fn base_alpha(text: &str) -> Option<u8> {
    let start = text.find("base:")?;
    let rest = text[start..].split_once('"')?.1;
    let hex = rest.split_once('"')?.0.strip_prefix('#')?;
    (hex.len() == 8)
        .then(|| u8::from_str_radix(&hex[6..], 16).ok())
        .flatten()
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "nsn-glass-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }

        fn write(&self, theme: &str, key: &str, text: &str) {
            let file = self
                .0
                .join(format!("cosmic/com.system76.CosmicTheme.{theme}"))
                .join(key);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dirs");
            std::fs::write(file, text).expect("write");
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn probe(config: &Dir, data: &Dir) -> DesktopGlass {
        DesktopGlass::detect(
            Some("COSMIC"),
            config.path().to_str(),
            None,
            data.path().to_str(),
        )
        .expect("COSMIC")
    }

    /// The start of a real COSMIC 1.0 `transparent_background` file.
    const BACKGROUND_FILE: &str = "(\n    base: \"#1B1B1BC2\",\n    component: (\n        base: \"#2E2E2EC2\",\n        hover: \"#424242C8\",\n";

    #[test]
    fn only_a_desktop_list_naming_cosmic_is_cosmic() {
        let detect = |desktop| DesktopGlass::detect(desktop, Some("/c"), None, None).is_some();
        assert!(detect(Some("COSMIC")));
        assert!(detect(Some("pop:COSMIC")));
        assert!(detect(Some("cosmic")));
        assert!(!detect(Some("GNOME")));
        assert!(!detect(Some("ubuntu:GNOME")));
        assert!(!detect(Some("")));
        assert!(!detect(None));
    }

    #[test]
    fn the_config_home_falls_back_to_home_and_the_data_dirs_to_the_usual() {
        let probe = DesktopGlass::detect(Some("COSMIC"), Some(""), Some("/h"), None).expect("a");
        assert_eq!(probe.config, PathBuf::from("/h/.config"));
        assert_eq!(
            probe.data,
            [
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share")
            ]
        );
        assert!(DesktopGlass::detect(Some("COSMIC"), None, None, None).is_none());
    }

    #[test]
    fn the_switch_holds_true_false_or_nothing_usable() {
        for (text, frosted) in [
            ("true", true),
            ("true\n", true),
            ("  false ", false),
            ("maybe", false),
            ("", false),
        ] {
            let (config, data) = (Dir::new(), Dir::new());
            config.write("Dark", SWITCH, text);
            assert_eq!(
                probe(&config, &data).frosted(false).is_some(),
                frosted,
                "{text:?}"
            );
        }
        let (config, data) = (Dir::new(), Dir::new());
        assert_eq!(probe(&config, &data).frosted(false), None);
    }

    #[test]
    fn the_alpha_is_the_window_background_s_and_defaults_to_medium() {
        let (config, data) = (Dir::new(), Dir::new());
        config.write("Dark", SWITCH, "true");
        assert_eq!(probe(&config, &data).frosted(false), Some(DEFAULT_ALPHA));
        config.write("Dark", BACKGROUND, BACKGROUND_FILE);
        assert_eq!(probe(&config, &data).frosted(false), Some(0xC2));
        config.write("Dark", BACKGROUND, "(base: \"#1B1B1B\")");
        assert_eq!(probe(&config, &data).frosted(false), Some(DEFAULT_ALPHA));
    }

    #[test]
    fn the_first_base_colour_is_the_window_s() {
        assert_eq!(base_alpha(BACKGROUND_FILE), Some(0xC2));
        assert_eq!(base_alpha("(base: \"#00000080\")"), Some(0x80));
        assert_eq!(base_alpha("(component: ())"), None);
        assert_eq!(base_alpha("(base: \"#0000008\")"), None);
    }

    #[test]
    fn a_light_window_reads_the_light_theme_and_a_dark_one_the_dark() {
        let (config, data) = (Dir::new(), Dir::new());
        config.write("Dark", SWITCH, "true");
        config.write("Light", SWITCH, "false");
        let probe = probe(&config, &data);
        assert!(probe.frosted(false).is_some());
        assert!(probe.frosted(true).is_none());
    }

    #[test]
    fn the_user_file_wins_and_the_system_default_fills_a_missing_one() {
        let (config, data) = (Dir::new(), Dir::new());
        data.write("Dark", SWITCH, "true");
        data.write("Light", SWITCH, "true");
        config.write("Dark", SWITCH, "false");
        let probe = probe(&config, &data);
        assert!(probe.frosted(false).is_none(), "the user turned it off");
        assert!(
            probe.frosted(true).is_some(),
            "no user file, the system default"
        );
    }
}
