//! Whether the desktop wants frosted glass: COSMIC's Frosted Glass switch.
//!
//! The GNOME skin asks the compositor to blur the window only when the user's
//! COSMIC desktop does, because on any other desktop the window would show the
//! desktop through unblurred (`docs/06` §9). The switch is read from COSMIC's
//! own theme configuration files; there is no desktop call involved.

use std::path::PathBuf;

/// The file of COSMIC's theme configuration that holds the switch, under
/// `cosmic/<theme dir>/v1/`.
const KEY: &str = "v1/is_frosted";

/// Where COSMIC keeps the Frosted Glass switch for this user, found once.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopGlass {
    /// The user's configuration directory (`$XDG_CONFIG_HOME`).
    config: PathBuf,
    /// The system data directories (`$XDG_DATA_DIRS`), whose files are the
    /// default of a user who never set the switch.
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

    /// Whether COSMIC's Frosted Glass is on for a light or a dark window. The
    /// user's setting wins; without one the first system default decides, and
    /// without either the switch is off, COSMIC's own default. Reads files, so
    /// it belongs on a background executor.
    #[must_use]
    pub fn frosted(&self, light: bool) -> bool {
        let theme = if light {
            "cosmic/com.system76.CosmicTheme.Light"
        } else {
            "cosmic/com.system76.CosmicTheme.Dark"
        };
        let path = |root: &PathBuf| root.join(theme).join(KEY);
        std::iter::once(&self.config)
            .chain(&self.data)
            .find_map(|root| std::fs::read_to_string(path(root)).ok())
            .is_some_and(|text| parse(&text))
    }
}

/// The switch a configuration file holds: cosmic-config stores RON, so `true`
/// or `false`; anything else counts as off.
fn parse(text: &str) -> bool {
    text.trim() == "true"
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

        fn write(&self, theme: &str, text: &str) {
            let file = self
                .0
                .join(format!("cosmic/com.system76.CosmicTheme.{theme}"))
                .join(KEY);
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
    fn the_file_holds_true_false_or_nothing_usable() {
        for (text, frosted) in [
            ("true", true),
            ("true\n", true),
            ("  false ", false),
            ("maybe", false),
            ("", false),
        ] {
            let (config, data) = (Dir::new(), Dir::new());
            config.write("Dark", text);
            assert_eq!(probe(&config, &data).frosted(false), frosted, "{text:?}");
        }
        let (config, data) = (Dir::new(), Dir::new());
        assert!(!probe(&config, &data).frosted(false));
    }

    #[test]
    fn a_light_window_reads_the_light_theme_and_a_dark_one_the_dark() {
        let (config, data) = (Dir::new(), Dir::new());
        config.write("Dark", "true");
        config.write("Light", "false");
        let probe = probe(&config, &data);
        assert!(probe.frosted(false));
        assert!(!probe.frosted(true));
    }

    #[test]
    fn the_user_file_wins_and_the_system_default_fills_a_missing_one() {
        let (config, data) = (Dir::new(), Dir::new());
        data.write("Dark", "true");
        data.write("Light", "true");
        config.write("Dark", "false");
        let probe = probe(&config, &data);
        assert!(!probe.frosted(false), "the user turned it off");
        assert!(probe.frosted(true), "no user file, the system default");
    }
}
