//! Stored values read through their declarations.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;

use gpui::{Keystroke, OperatingSystem};
use nsn_term::TerminalTheme;
use nsn_term::hostname::HostnameStrip;

use super::theme::CustomTheme;
use super::{Kind, Registry, Setting, keys};
use crate::skin::{ChromeAction, KeyChord, UserShortcuts, user_chord};

/// A setting's value, read from its stored text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    /// On or off.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// A choice's value, a font family, a theme id, JSON or a chord.
    Text(String),
}

impl Value {
    /// The value as the `settings` table stores it.
    #[must_use]
    pub fn encode(&self) -> String {
        self.to_string()
    }

    /// The value as text, or the empty string for a flag or a number.
    #[must_use]
    pub fn as_text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Bool(_) | Self::Int(_) => "",
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(on) => write!(formatter, "{on}"),
            Self::Int(number) => write!(formatter, "{number}"),
            Self::Text(text) => formatter.write_str(text),
        }
    }
}

/// Why a value cannot be stored, in words for the setting's row.
pub type Refusal = String;

impl Setting {
    /// Read `stored` as this setting's value, or say why it cannot be.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with `stored` for this kind of setting.
    // One arm per kind of setting.
    #[allow(clippy::too_many_lines)]
    pub fn parse(&self, stored: &str) -> Result<Value, Refusal> {
        let trimmed = stored.trim();
        match self.kind {
            Kind::Bool => match trimmed {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err("Choose on or off.".to_owned()),
            },
            Kind::Int { min, max } => trimmed
                .parse::<i64>()
                .ok()
                .filter(|number| (min..=max).contains(number))
                .map(Value::Int)
                .ok_or_else(|| format!("Enter a whole number from {min} to {max}.")),
            Kind::Percent { min, max, step } => {
                if trimmed.is_empty() || trimmed == "auto" {
                    return Ok(Value::Text("auto".to_owned()));
                }
                trimmed
                    .parse::<i64>()
                    .ok()
                    .filter(|percent| (min..=max).contains(percent) && (percent - min) % step == 0)
                    .map(Value::Int)
                    .ok_or_else(|| format!("Choose a percentage from {min} to {max}, or auto."))
            }
            Kind::Choice(choices) => choices
                .iter()
                .find(|choice| choice.value == trimmed)
                .map(|choice| Value::Text(choice.value.to_owned()))
                .ok_or_else(|| "Choose one of the listed values.".to_owned()),
            Kind::FontFamily | Kind::UiFont | Kind::Path | Kind::Text => {
                Ok(Value::Text(trimmed.to_owned()))
            }
            Kind::StripPatterns | Kind::Lines => Ok(Value::Text(
                stored
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )),
            Kind::CustomPatterns => {
                if trimmed.is_empty() {
                    return Ok(Value::Text(String::new()));
                }
                if serde_json::from_str::<Vec<nsn_backend::CustomPatternDraft>>(trimmed).is_ok() {
                    Ok(Value::Text(trimmed.to_owned()))
                } else {
                    Err("The custom patterns are not readable.".to_owned())
                }
            }
            Kind::Url => {
                if trimmed.is_empty() {
                    return Ok(Value::Text(String::new()));
                }
                let looks_like_address = (trimmed.starts_with("http://")
                    || trimmed.starts_with("https://"))
                    && !trimmed.chars().any(char::is_whitespace);
                if looks_like_address {
                    Ok(Value::Text(trimmed.trim_end_matches('/').to_owned()))
                } else {
                    Err(
                        "Enter the service's address, starting with http:// or https://."
                            .to_owned(),
                    )
                }
            }
            Kind::TerminalTheme => {
                if trimmed.is_empty()
                    || trimmed == CustomTheme::ID
                    || TerminalTheme::builtin(trimmed).is_some()
                {
                    Ok(Value::Text(trimmed.to_owned()))
                } else {
                    Err("Choose one of the listed themes.".to_owned())
                }
            }
            Kind::ThemeJson => {
                if trimmed.is_empty() {
                    return Ok(Value::Text(String::new()));
                }
                CustomTheme::parse(trimmed)
                    .map(|_| Value::Text(stored.to_owned()))
                    .map_err(|error| error.to_string())
            }
            Kind::Colour => {
                if trimmed.is_empty() {
                    Ok(Value::Text(String::new()))
                } else {
                    nsn_backend::normalize_colour(trimmed)
                        .map(Value::Text)
                        .ok_or_else(|| "Enter a colour such as #00d4d4.".to_owned())
                }
            }
            Kind::Chord(_) => {
                if trimmed.is_empty()
                    || Keystroke::parse_with_os(trimmed, OperatingSystem::Mac).is_ok()
                {
                    Ok(Value::Text(trimmed.to_owned()))
                } else {
                    Err("Record a shortcut with a modifier key.".to_owned())
                }
            }
        }
    }
}

/// The light or dark choice of the application's windows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppTheme {
    /// Whichever the system uses.
    System,
    /// Light windows.
    Light,
    /// Dark windows.
    Dark,
}

/// The stored settings, each read through its declaration: an absent value,
/// or one its declaration cannot read, is the declared default.
#[derive(Clone, Debug)]
pub struct Settings {
    registry: Rc<Registry>,
    stored: BTreeMap<String, String>,
}

impl PartialEq for Settings {
    fn eq(&self, other: &Self) -> bool {
        self.stored == other.stored && self.registry == other.registry
    }
}

impl Settings {
    /// The settings in `stored`, as `(key, value)` rows of the `settings`
    /// table. A declared value that cannot be read is logged once here and
    /// reads as its default; rows nothing declares are kept for whoever owns
    /// them (the session catalogue's recents).
    #[must_use]
    pub fn from_stored(registry: Rc<Registry>, stored: Vec<(String, String)>) -> Self {
        for (key, value) in &stored {
            if let Some(setting) = registry.get(key)
                && setting.parse(value).is_err()
            {
                nsn_log::warn!(setting = %key, "a setting has an unreadable value; using the default");
            }
        }
        Self {
            registry,
            stored: stored.into_iter().collect(),
        }
    }

    /// Every setting at its default.
    #[must_use]
    pub fn defaults(registry: Rc<Registry>) -> Self {
        Self {
            registry,
            stored: BTreeMap::new(),
        }
    }

    /// The declarations these values are read through.
    #[must_use]
    pub fn registry(&self) -> &Rc<Registry> {
        &self.registry
    }

    /// The value of `setting`: the stored one, else the default.
    #[must_use]
    pub fn value(&self, setting: &Setting) -> Value {
        self.stored
            .get(setting.key.as_ref())
            .and_then(|stored| setting.parse(stored).ok())
            .unwrap_or_else(|| setting.default.clone())
    }

    /// The value of the setting `key`, or `None` when nothing declares it.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Value> {
        self.registry.get(key).map(|setting| self.value(setting))
    }

    /// Whether `setting` has a readable value of its own that differs from
    /// its default, so Reset would change something.
    #[must_use]
    pub fn is_changed(&self, setting: &Setting) -> bool {
        self.value(setting) != setting.default
    }

    /// Whether the `settings` table has a row for `setting`, readable or not.
    #[must_use]
    pub fn is_stored(&self, setting: &Setting) -> bool {
        self.stored.contains_key(setting.key.as_ref())
    }

    /// The flag `key`, or `false` when `key` is no flag.
    #[must_use]
    pub fn flag(&self, key: &str) -> bool {
        matches!(self.get(key), Some(Value::Bool(true)))
    }

    /// The number `key`, or `0` when `key` is no number.
    #[must_use]
    pub fn number(&self, key: &str) -> i64 {
        match self.get(key) {
            Some(Value::Int(number)) => number,
            _ => 0,
        }
    }

    /// The text `key`, or the empty string when `key` is no text.
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::Text(text)) => text,
            _ => String::new(),
        }
    }

    /// The application theme.
    #[must_use]
    pub fn app_theme(&self) -> AppTheme {
        match self.text(keys::APP_THEME).as_str() {
            "light" => AppTheme::Light,
            "dark" => AppTheme::Dark,
            _ => AppTheme::System,
        }
    }

    /// Whether the window material shows through the chrome. A skin without
    /// the setting (GNOME) has no material, so it is `false` there.
    #[must_use]
    pub fn translucent_panels(&self) -> bool {
        self.flag(keys::TRANSLUCENT_PANELS)
    }

    /// The window opacity the user chose, in percent; `None` matches the
    /// desktop.
    #[must_use]
    pub fn window_opacity(&self) -> Option<u8> {
        match self.get(keys::WINDOW_OPACITY) {
            Some(Value::Int(percent)) => u8::try_from(percent).ok(),
            _ => None,
        }
    }

    /// The alpha of the window root the user chose: the opacity's percent of
    /// 255, rounded; `None` matches the desktop.
    #[must_use]
    pub fn window_alpha(&self) -> Option<u8> {
        self.window_opacity()
            .and_then(|percent| u8::try_from((u32::from(percent) * 255 + 50) / 100).ok())
    }

    /// The percentage of the skin's type sizes the Text size setting gives.
    #[must_use]
    pub fn text_scale(&self) -> u16 {
        super::text_scale_percent(&self.text(keys::TEXT_SIZE))
    }

    /// The interface font family the user chose, or empty for the skin's.
    #[must_use]
    pub fn ui_font(&self) -> String {
        self.text(keys::UI_FONT)
    }

    /// The hostname strip, with no patterns while stripping is off.
    #[must_use]
    pub fn hostname_strip(&self) -> HostnameStrip {
        if !self.flag(keys::HOSTNAME_STRIP) {
            return HostnameStrip::default();
        }
        let patterns: Vec<String> = self
            .text(keys::HOSTNAME_PATTERNS)
            .lines()
            .map(str::to_owned)
            .collect();
        HostnameStrip::new(&patterns)
    }

    /// The stored custom terminal theme, when there is a readable one.
    #[must_use]
    pub fn custom_theme(&self) -> Option<CustomTheme> {
        CustomTheme::parse(&self.text(keys::CUSTOM_THEME)).ok()
    }

    /// The terminal colours of a tab whose saved session names no theme:
    /// `None` matches the application's content colour.
    #[must_use]
    pub fn terminal_theme(&self) -> Option<TerminalTheme> {
        match self.text(keys::TERMINAL_THEME).as_str() {
            "" => None,
            CustomTheme::ID => self.custom_theme().map(|custom| custom.theme()),
            id => TerminalTheme::builtin(id),
        }
    }

    /// The minutes without input after which the vault locks; `None` never.
    #[must_use]
    pub fn idle_lock_minutes(&self) -> Option<u64> {
        self.text(keys::IDLE_LOCK_MINUTES)
            .parse::<u64>()
            .ok()
            .filter(|minutes| *minutes > 0)
    }

    /// The chords the user chose, for the registry's skin.
    #[must_use]
    pub fn shortcuts(&self) -> UserShortcuts {
        let skin = self.registry.skin();
        let mut overrides: BTreeMap<ChromeAction, Option<KeyChord>> = BTreeMap::new();
        for setting in self.registry.all() {
            let Kind::Chord(action) = setting.kind else {
                continue;
            };
            if !self.is_changed(setting) {
                continue;
            }
            let chosen = self.value(setting);
            let chord = match chosen.as_text() {
                "" => None,
                text => match user_chord(action, text, skin) {
                    Some(chord) => Some(chord),
                    None => continue,
                },
            };
            overrides.insert(action, chord);
        }
        UserShortcuts::new(overrides)
    }

    /// Store `value` under `key`, as a write to the table does.
    pub fn store(&mut self, key: &str, value: String) {
        self.stored.insert(key.to_owned(), value);
    }

    /// Forget the stored values of `keys`, as a reset does.
    pub fn forget(&mut self, keys: &[String]) {
        for key in keys {
            self.stored.remove(key);
        }
    }

    /// The keys whose values differ between `self` and `other`.
    #[must_use]
    pub fn changed_keys(&self, other: &Self) -> BTreeSet<String> {
        self.stored
            .iter()
            .filter(|(key, value)| other.stored.get(*key) != Some(*value))
            .chain(
                other
                    .stored
                    .iter()
                    .filter(|(key, _)| !self.stored.contains_key(*key)),
            )
            .map(|(key, _)| key.clone())
            .collect()
    }
}
