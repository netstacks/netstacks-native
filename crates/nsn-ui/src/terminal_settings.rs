//! The terminal-area settings, as the terminal view applies them.
//!
//! Each is declared once in the settings registry ([`crate::settings`]); this
//! is the typed view the shell hands to every terminal when the settings
//! change, so a change shows at once in every pane.

use gpui::{App, SharedString};
use nsn_term::CursorShape;

use crate::settings::{DEFAULT_FONT_SIZE, EnrichSettings, Settings, keys};
use crate::widgets::PickerOption;

/// The monospace families offered when installed, the old app's first
/// (`components/SettingsPanel.tsx:158`), then the common ones of each system.
const MONOSPACE_FAMILIES: &[&str] = &[
    "Menlo",
    "SF Mono",
    "JetBrains Mono",
    "Fira Code",
    "Cascadia Code",
    "Cascadia Mono",
    "Source Code Pro",
    "Consolas",
    "Monaco",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Ubuntu Mono",
    "Hack",
    "IBM Plex Mono",
    "Roboto Mono",
];

/// The terminal fonts to choose from: `none_label` for no choice (empty value),
/// then each of the usual monospace families that is installed, then `chosen`
/// itself when it is neither.
pub(crate) fn font_family_options(cx: &App, chosen: &str, none_label: &str) -> Vec<PickerOption> {
    let installed = cx.text_system().all_font_names();
    let mut options = vec![PickerOption::new("", none_label)];
    for family in MONOSPACE_FAMILIES {
        if installed.iter().any(|name| name == family) {
            options.push(PickerOption::new(*family, *family));
        }
    }
    if !chosen.is_empty() && !options.iter().any(|option| option.value == chosen) {
        options.push(PickerOption::new(chosen, chosen));
    }
    options
}

/// The interface fonts to choose from: `none_label` for the look's own (empty
/// value), then every installed family by name, then `chosen` itself when it
/// is not installed (a font that was removed since).
pub(crate) fn ui_font_options(cx: &App, chosen: &str, none_label: &str) -> Vec<PickerOption> {
    let mut families = cx.text_system().all_font_names();
    // The platform lists some system fonts under names that begin with a dot;
    // they are not meant to be chosen.
    families.retain(|name| !name.starts_with('.'));
    families.sort_by_key(|name| name.to_lowercase());
    families.dedup();
    let mut options = vec![PickerOption::new("", none_label)];
    options.extend(
        families
            .iter()
            .map(|family| PickerOption::new(family.as_str(), family.as_str())),
    );
    if !chosen.is_empty() && !options.iter().any(|option| option.value == chosen) {
        options.push(PickerOption::new(chosen, chosen));
    }
    options
}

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

/// How heavy the terminal's text is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextWeight {
    /// The font's regular weight; bold text is bold.
    #[default]
    Normal,
    /// Everything bold; bold text heavier still.
    Bold,
}

/// The settings of the terminal area.
#[derive(Clone, Debug, Eq, PartialEq)]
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
    /// The monospace font family; `None` is the skin's (`font.mono`).
    pub font_family: Option<SharedString>,
    /// The font size in logical pixels, before a tab's zoom.
    pub font_size: u16,
    /// How heavy the text is.
    pub weight: TextWeight,
    /// Hover cards and identifier detection.
    pub enrich: EnrichSettings,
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
            font_family: None,
            font_size: u16::try_from(DEFAULT_FONT_SIZE).unwrap_or(14),
            weight: TextWeight::Normal,
            enrich: EnrichSettings::default(),
        }
    }
}

impl TerminalSettings {
    /// The terminal settings of `settings`, each the declared default when
    /// nothing readable is stored.
    #[must_use]
    pub fn from_settings(settings: &Settings) -> Self {
        let family = settings.text(keys::FONT_FAMILY);
        Self {
            copy_on_select: settings.flag(keys::COPY_ON_SELECT),
            middle_click_paste: settings.flag(keys::MIDDLE_CLICK_PASTE),
            right_click: match settings.text(keys::RIGHT_CLICK).as_str() {
                "paste" => RightClick::Paste,
                _ => RightClick::Menu,
            },
            cursor_style: match settings.text(keys::CURSOR_STYLE).as_str() {
                "bar" => CursorStyle::Bar,
                "underline" => CursorStyle::Underline,
                _ => CursorStyle::Block,
            },
            cursor_blink: settings.flag(keys::CURSOR_BLINK),
            bell: match settings.text(keys::BELL).as_str() {
                "none" => Bell::None,
                _ => Bell::Visual,
            },
            font_family: (!family.is_empty()).then(|| SharedString::from(family)),
            font_size: u16::try_from(settings.number(keys::FONT_SIZE))
                .unwrap_or(Self::default().font_size),
            weight: if settings.text(keys::FONT_WEIGHT) == "bold" {
                TextWeight::Bold
            } else {
                TextWeight::Normal
            },
            enrich: EnrichSettings::from_settings(settings),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::settings::Registry;
    use crate::tokens::Skin;

    fn read(pairs: &[(&str, &str)]) -> TerminalSettings {
        let stored = pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        TerminalSettings::from_settings(&Settings::from_stored(
            Rc::new(Registry::new(
                Skin::MacOs,
                &crate::skin::ActionSet::local_shell(Skin::MacOs, true),
            )),
            stored,
        ))
    }

    #[test]
    fn nothing_stored_is_the_defaults() {
        let settings = read(&[]);
        assert_eq!(settings, TerminalSettings::default());
        assert!(!settings.copy_on_select);
        assert!(settings.middle_click_paste);
        assert_eq!(settings.right_click, RightClick::Menu);
        assert_eq!(settings.cursor_style, CursorStyle::Block);
        assert!(!settings.cursor_blink);
        assert_eq!(settings.bell, Bell::Visual);
        assert_eq!(settings.font_family, None);
        assert_eq!(settings.font_size, 14);
        assert_eq!(settings.weight, TextWeight::Normal);
    }

    #[test]
    fn stored_values_override_the_defaults() {
        let settings = read(&[
            (keys::COPY_ON_SELECT, "true"),
            (keys::MIDDLE_CLICK_PASTE, " false "),
            (keys::RIGHT_CLICK, "paste"),
            (keys::CURSOR_STYLE, "bar"),
            (keys::CURSOR_BLINK, "true"),
            (keys::BELL, "none"),
            (keys::FONT_FAMILY, "JetBrains Mono"),
            (keys::FONT_SIZE, "18"),
            (keys::FONT_WEIGHT, "bold"),
        ]);
        assert!(settings.copy_on_select);
        assert!(!settings.middle_click_paste);
        assert_eq!(settings.right_click, RightClick::Paste);
        assert_eq!(settings.cursor_style, CursorStyle::Bar);
        assert!(settings.cursor_blink);
        assert_eq!(settings.bell, Bell::None);
        assert_eq!(settings.font_family.as_deref(), Some("JetBrains Mono"));
        assert_eq!(settings.font_size, 18);
        assert_eq!(settings.weight, TextWeight::Bold);
    }

    #[test]
    fn an_unreadable_value_keeps_its_default_and_others_still_apply() {
        let settings = read(&[
            (keys::COPY_ON_SELECT, "yes"),
            (keys::RIGHT_CLICK, "sideways"),
            (keys::BELL, "beep"),
            (keys::CURSOR_STYLE, "underline"),
            (keys::FONT_SIZE, "big"),
            ("terminal.unknown", "x"),
        ]);
        assert_eq!(
            settings,
            TerminalSettings {
                cursor_style: CursorStyle::Underline,
                ..TerminalSettings::default()
            }
        );
    }
}
