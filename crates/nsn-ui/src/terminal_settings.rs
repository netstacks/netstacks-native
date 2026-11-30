//! The terminal-area settings: their keys, their values and their defaults.
//!
//! The keys are declared once, here. The settings window (M1.5-T7) lists them
//! and writes them; until then they are read from the `settings` table, and an
//! absent or unreadable value is the default.

use nsn_term::CursorShape;

/// Every terminal setting's key starts with this.
pub const PREFIX: &str = "terminal.";
/// Copy the selection when the mouse button is released: `true` or `false`.
pub const COPY_ON_SELECT: &str = "terminal.copy_on_select";
/// Middle-click pastes the clipboard: `true` or `false`.
pub const MIDDLE_CLICK_PASTE: &str = "terminal.middle_click_paste";
/// What a right-click does: `menu` or `paste`.
pub const RIGHT_CLICK: &str = "terminal.right_click";
/// The cursor's shape until a program picks its own: `block`, `bar` or `underline`.
pub const CURSOR_STYLE: &str = "terminal.cursor_style";
/// Whether the cursor blinks until a program says otherwise: `true` or `false`.
pub const CURSOR_BLINK: &str = "terminal.cursor_blink";
/// What the bell does: `none` or `visual`.
pub const BELL: &str = "terminal.bell";

/// What a right-click on the terminal does.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RightClick {
    /// Open the context menu.
    #[default]
    Menu,
    /// Paste, as `PuTTY` does. Shift+right-click still opens the menu.
    Paste,
}

/// The cursor's shape.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CursorStyle {
    /// A filled cell.
    #[default]
    Block,
    /// A vertical bar at the left of the cell.
    Bar,
    /// A line under the cell.
    Underline,
}

impl CursorStyle {
    /// The terminal model's name for the shape.
    #[must_use]
    pub const fn shape(self) -> CursorShape {
        match self {
            Self::Block => CursorShape::Block,
            Self::Bar => CursorShape::Beam,
            Self::Underline => CursorShape::Underline,
        }
    }
}

/// What the bell character does.
///
/// A system beep needs a platform call that GPUI does not offer, so v1 has no
/// such choice (`docs/05` §5).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Bell {
    /// Nothing.
    None,
    /// The terminal flashes once.
    #[default]
    Visual,
}

/// The settings of the terminal area.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalSettings {
    /// Copy the selection when the mouse button is released.
    pub copy_on_select: bool,
    /// Middle-click pastes the clipboard.
    pub middle_click_paste: bool,
    /// What a right-click does.
    pub right_click: RightClick,
    /// The cursor's shape.
    pub cursor_style: CursorStyle,
    /// Whether the cursor blinks.
    pub cursor_blink: bool,
    /// What the bell does.
    pub bell: Bell,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            copy_on_select: false,
            middle_click_paste: true,
            right_click: RightClick::default(),
            cursor_style: CursorStyle::default(),
            cursor_blink: false,
            bell: Bell::default(),
        }
    }
}

impl TerminalSettings {
    /// The settings in `stored`, as `(key, value)` pairs from the `settings`
    /// table. A value that cannot be read keeps its default and is logged.
    #[must_use]
    pub fn from_stored(stored: &[(String, String)]) -> Self {
        let mut settings = Self::default();
        for (name, value) in stored {
            if !settings.apply(name, value.trim()) {
                nsn_log::warn!(setting = %name, "a terminal setting has an unreadable value; using the default");
            }
        }
        settings
    }

    /// Set the setting `name` from `value`. False when `value` is not one of
    /// its values; a name that is no terminal setting is ignored.
    fn apply(&mut self, name: &str, value: &str) -> bool {
        match name {
            COPY_ON_SELECT => flag(value).map(|on| self.copy_on_select = on).is_some(),
            MIDDLE_CLICK_PASTE => flag(value).map(|on| self.middle_click_paste = on).is_some(),
            CURSOR_BLINK => flag(value).map(|on| self.cursor_blink = on).is_some(),
            RIGHT_CLICK => {
                let parsed = match value {
                    "menu" => Some(RightClick::Menu),
                    "paste" => Some(RightClick::Paste),
                    _ => None,
                };
                parsed.map(|choice| self.right_click = choice).is_some()
            }
            CURSOR_STYLE => {
                let parsed = match value {
                    "block" => Some(CursorStyle::Block),
                    "bar" => Some(CursorStyle::Bar),
                    "underline" => Some(CursorStyle::Underline),
                    _ => None,
                };
                parsed.map(|choice| self.cursor_style = choice).is_some()
            }
            BELL => {
                let parsed = match value {
                    "none" => Some(Bell::None),
                    "visual" => Some(Bell::Visual),
                    _ => None,
                };
                parsed.map(|choice| self.bell = choice).is_some()
            }
            _ => true,
        }
    }
}

fn flag(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn nothing_stored_is_the_defaults() {
        let settings = TerminalSettings::from_stored(&[]);
        assert_eq!(settings, TerminalSettings::default());
        assert!(!settings.copy_on_select);
        assert!(settings.middle_click_paste);
        assert_eq!(settings.right_click, RightClick::Menu);
        assert_eq!(settings.cursor_style, CursorStyle::Block);
        assert!(!settings.cursor_blink);
        assert_eq!(settings.bell, Bell::Visual);
    }

    #[test]
    fn stored_values_override_the_defaults() {
        let settings = TerminalSettings::from_stored(&stored(&[
            (COPY_ON_SELECT, "true"),
            (MIDDLE_CLICK_PASTE, " false "),
            (RIGHT_CLICK, "paste"),
            (CURSOR_STYLE, "bar"),
            (CURSOR_BLINK, "true"),
            (BELL, "none"),
        ]));
        assert!(settings.copy_on_select);
        assert!(!settings.middle_click_paste);
        assert_eq!(settings.right_click, RightClick::Paste);
        assert_eq!(settings.cursor_style, CursorStyle::Bar);
        assert!(settings.cursor_blink);
        assert_eq!(settings.bell, Bell::None);
    }

    #[test]
    fn an_unreadable_value_keeps_its_default_and_others_still_apply() {
        let settings = TerminalSettings::from_stored(&stored(&[
            (COPY_ON_SELECT, "yes"),
            (RIGHT_CLICK, "sideways"),
            (BELL, "beep"),
            (CURSOR_STYLE, "underline"),
            ("terminal.unknown", "x"),
        ]));
        assert_eq!(
            settings,
            TerminalSettings {
                cursor_style: CursorStyle::Underline,
                ..TerminalSettings::default()
            }
        );
    }

    #[test]
    fn every_key_lives_under_the_prefix() {
        for key in [
            COPY_ON_SELECT,
            MIDDLE_CLICK_PASTE,
            RIGHT_CLICK,
            CURSOR_STYLE,
            CURSOR_BLINK,
            BELL,
        ] {
            assert!(key.starts_with(PREFIX), "{key}");
        }
    }
}
