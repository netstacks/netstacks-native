//! Regex-backed style overlays that never modify terminal cells.

use std::error::Error;
use std::fmt::{self, Display, Formatter};

use alacritty_terminal::term::search::RegexSearch;
use alacritty_terminal::vte::ansi::Rgb;

/// A regex could not be compiled by Alacritty's search engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternError {
    message: String,
}

impl PatternError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl Display for PatternError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for PatternError {}

/// Optional attributes applied by one highlight rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HighlightStyle {
    /// Replacement foreground, or no foreground change.
    pub foreground: Option<Rgb>,
    /// Replacement background, or no background change.
    pub background: Option<Rgb>,
    /// Replacement bold state.
    pub bold: Option<bool>,
    /// Replacement italic state.
    pub italic: Option<bool>,
    /// Replacement underline state.
    pub underline: Option<bool>,
}

impl HighlightStyle {
    pub(crate) fn overlay(&mut self, later: Self) {
        if later.foreground.is_some() {
            self.foreground = later.foreground;
        }
        if later.background.is_some() {
            self.background = later.background;
        }
        if later.bold.is_some() {
            self.bold = later.bold;
        }
        if later.italic.is_some() {
            self.italic = later.italic;
        }
        if later.underline.is_some() {
            self.underline = later.underline;
        }
    }
}

/// A compiled regex and the attributes applied to its matches.
#[derive(Clone, Debug)]
pub struct HighlightRule {
    pattern: String,
    pub(crate) regex: RegexSearch,
    pub(crate) style: HighlightStyle,
}

impl HighlightRule {
    /// Compile a highlight rule.
    ///
    /// # Errors
    /// Returns [`PatternError`] when the pattern is empty or Alacritty rejects the regex.
    pub fn new(pattern: impl Into<String>, style: HighlightStyle) -> Result<Self, PatternError> {
        let pattern = pattern.into();
        if pattern.is_empty() {
            return Err(PatternError::new("highlight pattern must not be empty"));
        }
        let regex =
            RegexSearch::new(&pattern).map_err(|error| PatternError::new(error.to_string()))?;
        Ok(Self {
            pattern,
            regex,
            style,
        })
    }

    /// Original regex source.
    #[must_use]
    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// Attributes applied to matching cells.
    #[must_use]
    pub const fn style(&self) -> HighlightStyle {
        self.style
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_empty_rule_is_an_error() {
        assert!(HighlightRule::new("(", HighlightStyle::default()).is_err());
        assert!(HighlightRule::new("", HighlightStyle::default()).is_err());
    }

    #[test]
    fn later_rules_override_only_specified_attributes() {
        let mut base = HighlightStyle {
            foreground: Some(Rgb { r: 1, g: 2, b: 3 }),
            bold: Some(true),
            ..HighlightStyle::default()
        };
        base.overlay(HighlightStyle {
            bold: Some(false),
            ..HighlightStyle::default()
        });
        assert_eq!(base.foreground, Some(Rgb { r: 1, g: 2, b: 3 }));
        assert_eq!(base.bold, Some(false));
    }
}
