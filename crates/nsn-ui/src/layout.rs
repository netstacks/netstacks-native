//! The window layout kept between runs (`docs/01` §8).
//!
//! The backend stores the text this module writes without reading it. It holds
//! each window's bounds and tabs, and each tab's panes with their layout and
//! targets. A target is what the tab was opened with: never a password, a key
//! or a session's contents. Reading is forgiving of damage: a window, tab or
//! pane that does not make sense is dropped and the rest is restored.

use nsn_core::{BackendIdentity, ConnectTarget, CredentialRef};
use serde::{Deserialize, Serialize};

use crate::panes::PaneLayout;

/// The format written now. A layout of another version is not restored.
const VERSION: u32 = 1;
/// Most windows restored from one layout.
const MAX_WINDOWS: usize = 16;
/// Most tabs restored into one window.
const MAX_TABS: usize = 64;
/// Smallest window edge restored, in logical pixels.
const MIN_EDGE: f32 = 240.0;

/// Everything the application restores at start.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct SavedLayout {
    version: u32,
    /// The windows, in the order they were opened.
    pub windows: Vec<SavedWindow>,
}

/// Where a window was and how it was shown.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct SavedBounds {
    /// Left edge in logical pixels.
    pub x: f32,
    /// Top edge in logical pixels.
    pub y: f32,
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
    /// Whether the window was maximized.
    pub maximized: bool,
}

/// One window of the layout.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SavedWindow {
    /// The window's bounds, when they were known.
    pub bounds: Option<SavedBounds>,
    /// The index of the tab that was selected.
    pub active: usize,
    /// The tabs, left to right.
    pub tabs: Vec<SavedTab>,
}

/// One tab: a pane layout and its panes in slot order.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SavedTab {
    /// The layout's stable name (see [`PaneLayout::name`]).
    pub layout: String,
    /// The slot of the pane that had focus.
    pub focused: usize,
    /// The panes, one per slot.
    pub panes: Vec<SavedPane>,
}

/// One pane: what it was connected to and what the tab called it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SavedPane {
    /// The title the pane had.
    pub title: String,
    /// What to connect to when the user reconnects.
    pub target: SavedTarget,
    /// Whole pixels the pane's zoom added to the terminal font size; 0 in a
    /// layout written before panes kept their zoom.
    #[serde(default)]
    pub zoom: i16,
}

/// The targets a restored pane can reconnect to.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedTarget {
    /// A local shell.
    Local,
    /// A saved session, by its identifier.
    Saved {
        /// The session's identifier.
        id: String,
    },
    /// A direct SSH target.
    Ssh {
        /// Host name or address as typed.
        host: String,
        /// TCP port.
        port: u16,
        /// The user name typed, if any.
        user: Option<String>,
        /// The credential profile chosen, if any.
        credential: Option<String>,
    },
}

impl SavedTarget {
    /// The saved form of `target`, or `None` for a target a restored tab cannot
    /// open yet or one of another backend.
    #[must_use]
    pub fn from_target(target: &ConnectTarget) -> Option<Self> {
        if *target.backend() != BackendIdentity::Local {
            return None;
        }
        match target {
            ConnectTarget::LocalShell { .. } => Some(Self::Local),
            ConnectTarget::Saved { id, .. } => Some(Self::Saved { id: id.clone() }),
            ConnectTarget::Ssh {
                host,
                port,
                user,
                credential,
                ..
            } => Some(Self::Ssh {
                host: host.clone(),
                port: *port,
                user: user.clone(),
                credential: credential
                    .as_ref()
                    .map(|reference| reference.as_str().to_owned()),
            }),
            ConnectTarget::Telnet { .. }
            | ConnectTarget::Serial { .. }
            | ConnectTarget::Console { .. } => None,
        }
    }

    /// The target to open again.
    #[must_use]
    pub fn to_target(&self) -> ConnectTarget {
        let backend = BackendIdentity::Local;
        match self {
            Self::Local => ConnectTarget::LocalShell { backend },
            Self::Saved { id } => ConnectTarget::Saved {
                backend,
                id: id.clone(),
            },
            Self::Ssh {
                host,
                port,
                user,
                credential,
            } => ConnectTarget::Ssh {
                backend,
                host: host.clone(),
                port: *port,
                user: user.clone(),
                credential: credential.as_deref().map(CredentialRef::new),
            },
        }
    }
}

impl SavedTab {
    /// The tab's layout, if its name and pane count agree.
    #[must_use]
    pub fn pane_layout(&self) -> Option<PaneLayout> {
        PaneLayout::parse(&self.layout).filter(|layout| layout.slots() == self.panes.len())
    }
}

impl SavedLayout {
    /// A layout of `windows`.
    #[must_use]
    pub fn new(windows: Vec<SavedWindow>) -> Self {
        Self {
            version: VERSION,
            windows,
        }
    }

    /// The text the backend stores.
    ///
    /// # Errors
    ///
    /// Returns the serializer's message; the layout holds only text and
    /// numbers, so this does not happen in practice.
    pub fn to_definition(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|error| error.to_string())
    }

    /// Read a stored definition, dropping whatever is damaged.
    ///
    /// Returns `None` when the text is not a layout of this version or nothing
    /// in it can be restored.
    #[must_use]
    pub fn from_definition(definition: &str) -> Option<Self> {
        let mut layout: Self = serde_json::from_str(definition).ok()?;
        if layout.version != VERSION {
            return None;
        }
        layout.windows.truncate(MAX_WINDOWS);
        for window in &mut layout.windows {
            window.tabs.truncate(MAX_TABS);
            window.tabs.retain(|tab| tab.pane_layout().is_some());
            for tab in &mut window.tabs {
                tab.focused = tab.focused.min(tab.panes.len().saturating_sub(1));
            }
            window.active = window.active.min(window.tabs.len().saturating_sub(1));
            window.bounds = window.bounds.filter(SavedBounds::is_sane);
        }
        layout.windows.retain(|window| !window.tabs.is_empty());
        (!layout.windows.is_empty()).then_some(layout)
    }
}

impl SavedBounds {
    fn is_sane(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.is_finite())
            && self.width >= MIN_EDGE
            && self.height >= MIN_EDGE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(title: &str, target: SavedTarget) -> SavedPane {
        SavedPane {
            title: title.to_owned(),
            target,
            zoom: 0,
        }
    }

    fn sample() -> SavedLayout {
        SavedLayout::new(vec![SavedWindow {
            bounds: Some(SavedBounds {
                x: 10.0,
                y: 20.0,
                width: 1200.0,
                height: 800.0,
                maximized: false,
            }),
            active: 1,
            tabs: vec![
                SavedTab {
                    layout: "single".to_owned(),
                    focused: 0,
                    panes: vec![pane("Local shell 1", SavedTarget::Local)],
                },
                SavedTab {
                    layout: "two_plus_one".to_owned(),
                    focused: 2,
                    panes: vec![
                        pane(
                            "core-rtr",
                            SavedTarget::Saved {
                                id: "s1".to_owned(),
                            },
                        ),
                        pane(
                            "edge",
                            SavedTarget::Ssh {
                                host: "edge.example".to_owned(),
                                port: 2222,
                                user: Some("admin".to_owned()),
                                credential: Some("p1".to_owned()),
                            },
                        ),
                        pane("Local shell 3", SavedTarget::Local),
                    ],
                },
            ],
        }])
    }

    #[test]
    fn a_layout_survives_a_round_trip() {
        let layout = sample();
        let text = layout.to_definition().expect("definition");
        assert_eq!(SavedLayout::from_definition(&text), Some(layout));
    }

    #[test]
    fn targets_convert_both_ways_and_unsupported_ones_are_not_saved() {
        let backend = BackendIdentity::Local;
        for target in [
            ConnectTarget::LocalShell {
                backend: backend.clone(),
            },
            ConnectTarget::Saved {
                backend: backend.clone(),
                id: "s1".to_owned(),
            },
            ConnectTarget::Ssh {
                backend: backend.clone(),
                host: "h".to_owned(),
                port: 22,
                user: None,
                credential: None,
            },
        ] {
            let saved = SavedTarget::from_target(&target).expect("saved");
            assert_eq!(saved.to_target(), target);
        }
        assert_eq!(
            SavedTarget::from_target(&ConnectTarget::Telnet {
                backend: backend.clone(),
                host: "h".to_owned(),
                port: 23,
                credential: None,
                auto_login: false,
            }),
            None
        );
        let controller = BackendIdentity::Controller {
            profile_id: "p".to_owned(),
            org: "o".to_owned(),
            url: "https://c.example".to_owned(),
        };
        assert_eq!(
            SavedTarget::from_target(&ConnectTarget::LocalShell {
                backend: controller
            }),
            None
        );
    }

    #[test]
    fn damage_drops_only_what_it_touches() {
        let mut layout = sample();
        // A tab whose pane count disagrees with its layout.
        layout.windows[0].tabs[1].panes.pop();
        layout.windows[0].active = 9;
        layout.windows[0].bounds = Some(SavedBounds {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
            maximized: false,
        });
        let text = layout.to_definition().expect("definition");
        let restored = SavedLayout::from_definition(&text).expect("restored");
        let window = &restored.windows[0];
        assert_eq!(window.tabs.len(), 1, "the inconsistent tab is dropped");
        assert_eq!(window.active, 0, "the selected tab is clamped");
        assert_eq!(window.bounds, None, "a tiny window is not restored");
    }

    #[test]
    fn a_window_without_tabs_and_unreadable_text_restore_nothing() {
        let empty = SavedLayout::new(vec![SavedWindow {
            bounds: None,
            active: 0,
            tabs: Vec::new(),
        }]);
        let text = empty.to_definition().expect("definition");
        assert_eq!(SavedLayout::from_definition(&text), None);
        assert_eq!(SavedLayout::from_definition("not json"), None);
        assert_eq!(SavedLayout::from_definition("{}"), None);
        let future = r#"{"version":2,"windows":[]}"#;
        assert_eq!(SavedLayout::from_definition(future), None);
    }

    #[test]
    fn a_pane_keeps_its_zoom_and_an_older_layout_reads_as_unzoomed() {
        let mut layout = sample();
        layout.windows[0].tabs[0].panes[0].zoom = 3;
        let text = layout.to_definition().expect("definition");
        let restored = SavedLayout::from_definition(&text).expect("restored");
        assert_eq!(restored.windows[0].tabs[0].panes[0].zoom, 3);
        let older = text.replace(",\"zoom\":3", "").replace(",\"zoom\":0", "");
        assert!(!older.contains("zoom"));
        let restored = SavedLayout::from_definition(&older).expect("restored");
        assert_eq!(restored.windows[0].tabs[0].panes[0].zoom, 0);
    }

    #[test]
    fn the_focused_pane_is_clamped_into_its_tab() {
        let mut layout = sample();
        layout.windows[0].tabs[1].focused = 40;
        let text = layout.to_definition().expect("definition");
        let restored = SavedLayout::from_definition(&text).expect("restored");
        assert_eq!(restored.windows[0].tabs[1].focused, 2);
    }

    #[test]
    fn no_secret_field_exists_in_the_definition() {
        let text = sample().to_definition().expect("definition");
        for word in ["password", "passphrase", "secret", "token"] {
            assert!(!text.contains(word), "{word} in {text}");
        }
    }
}
