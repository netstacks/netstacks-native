//! The custom terminal theme, read from JSON.
//!
//! The old app's custom theme was colours merged over a built-in base
//! (`lib/terminalThemes.ts`, `buildCustomTheme`), with xterm.js colour names.
//! The same JSON works here, so a theme written for xterm.js imports as it is:
//!
//! ```json
//! { "name": "Harbour", "base": "nord", "background": "#101820", "red": "#ff5f56" }
//! ```
//!
//! `base` is a built-in theme's id (`default` when absent). Every colour is
//! optional, `#rrggbb`, and replaces the base's. Unknown names are refused, so
//! a typo does not pass silently.

use std::fmt;

use nsn_term::{Rgb, TerminalTheme};
use serde_json::{Map, Value};

/// The xterm.js names of the sixteen palette colours, normal then bright.
const PALETTE: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightMagenta",
    "brightCyan",
    "brightWhite",
];

/// Why a custom theme cannot be read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ThemeError {
    /// The text is not a JSON object.
    NotAnObject,
    /// `base` names no built-in theme.
    UnknownBase(String),
    /// A name that is not a theme field.
    UnknownField(String),
    /// A colour that is not `#rrggbb`.
    BadColour(String),
    /// `name` is not text.
    BadName,
}

impl fmt::Display for ThemeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnObject => formatter.write_str("The theme must be a JSON object."),
            Self::UnknownBase(base) => write!(formatter, "\"{base}\" is not a built-in theme."),
            Self::UnknownField(field) => write!(formatter, "\"{field}\" is not a theme colour."),
            Self::BadColour(field) => {
                write!(formatter, "\"{field}\" must be a colour like \"#1e1e1e\".")
            }
            Self::BadName => formatter.write_str("\"name\" must be text."),
        }
    }
}

/// A custom terminal theme: a built-in base with some colours replaced.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomTheme {
    theme: TerminalTheme,
}

impl CustomTheme {
    /// The id the custom theme has in the theme picker and the settings.
    pub const ID: &'static str = "custom";

    /// Read a theme from `json`.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with the JSON.
    pub fn parse(json: &str) -> Result<Self, ThemeError> {
        let value: Value = serde_json::from_str(json).map_err(|_| ThemeError::NotAnObject)?;
        let Value::Object(fields) = value else {
            return Err(ThemeError::NotAnObject);
        };
        let base = match fields.get("base") {
            None => "default".to_owned(),
            Some(Value::String(base)) => base.clone(),
            Some(other) => return Err(ThemeError::UnknownBase(other.to_string())),
        };
        let base_theme =
            TerminalTheme::builtin(&base).ok_or_else(|| ThemeError::UnknownBase(base.clone()))?;
        let name = match fields.get("name") {
            None => "Custom".to_owned(),
            Some(Value::String(name)) if !name.trim().is_empty() => name.trim().to_owned(),
            Some(_) => return Err(ThemeError::BadName),
        };
        let mut theme = TerminalTheme::custom(Self::ID, name, &base_theme);
        apply_colours(&mut theme, &fields)?;
        Ok(Self { theme })
    }

    /// The theme's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.theme.name
    }

    /// The terminal theme.
    #[must_use]
    pub fn theme(&self) -> TerminalTheme {
        self.theme.clone()
    }
}

fn apply_colours(theme: &mut TerminalTheme, fields: &Map<String, Value>) -> Result<(), ThemeError> {
    for (field, value) in fields {
        if matches!(field.as_str(), "name" | "base") {
            continue;
        }
        let colour = colour(value).ok_or_else(|| ThemeError::BadColour(field.clone()))?;
        match field.as_str() {
            "foreground" => theme.foreground = colour,
            "background" => theme.background = colour,
            "cursor" => theme.cursor = colour,
            "cursorAccent" => theme.cursor_accent = colour,
            "selectionBackground" => theme.selection = colour,
            other => {
                let index = PALETTE
                    .iter()
                    .position(|name| *name == other)
                    .ok_or_else(|| ThemeError::UnknownField(other.to_owned()))?;
                theme.palette[index] = colour;
            }
        }
    }
    Ok(())
}

fn colour(value: &Value) -> Option<Rgb> {
    let text = value.as_str()?.strip_prefix('#')?;
    if text.len() != 6 || !text.chars().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16).ok().map(nsn_term::rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_replace_the_base_and_the_rest_stays() {
        let custom = CustomTheme::parse(
            r##"{"name":"Harbour","base":"nord","background":"#101820","brightRed":"#FF0000"}"##,
        )
        .expect("a theme");
        let nord = TerminalTheme::builtin("nord").expect("nord");
        let theme = custom.theme();
        assert_eq!(custom.name(), "Harbour");
        assert_eq!(theme.id, CustomTheme::ID);
        assert_eq!(theme.background, nsn_term::rgb(0x0010_1820));
        assert_eq!(theme.palette[9], nsn_term::rgb(0x00ff_0000));
        assert_eq!(theme.foreground, nord.foreground);
        assert_eq!(theme.palette[0], nord.palette[0]);
    }

    #[test]
    fn the_base_defaults_to_default_dark() {
        let theme = CustomTheme::parse("{}").expect("a theme").theme();
        assert_eq!(
            theme.palette,
            TerminalTheme::builtin("default").expect("default").palette
        );
        assert_eq!(theme.name, "Custom");
    }

    #[test]
    fn mistakes_are_named() {
        assert_eq!(CustomTheme::parse("[1]"), Err(ThemeError::NotAnObject));
        assert_eq!(CustomTheme::parse("not json"), Err(ThemeError::NotAnObject));
        assert_eq!(
            CustomTheme::parse(r#"{"base":"neon"}"#),
            Err(ThemeError::UnknownBase("neon".to_owned()))
        );
        assert_eq!(
            CustomTheme::parse(r##"{"purple":"#123456"}"##),
            Err(ThemeError::UnknownField("purple".to_owned()))
        );
        assert_eq!(
            CustomTheme::parse(r#"{"red":"red"}"#),
            Err(ThemeError::BadColour("red".to_owned()))
        );
        assert_eq!(
            CustomTheme::parse(r#"{"name":7}"#),
            Err(ThemeError::BadName)
        );
        assert!(
            ThemeError::BadColour("red".to_owned())
                .to_string()
                .contains("#1e1e1e")
        );
    }
}
