//! Regex-backed style overlays that never modify terminal cells.
//!
//! A rule is applied when a viewport is built (`TerminalModel::snapshot`), over
//! the cells on screen, so it covers scrollback and matches that were split
//! across reads. At most [`MAX_MATCHES_PER_LINE`] matches are applied on one
//! screen line.

use std::error::Error;
use std::fmt::{self, Display, Formatter};

use alacritty_terminal::term::search::RegexSearch;
use alacritty_terminal::vte::ansi::Rgb;

/// The most matches applied on one screen line, all rules together.
pub const MAX_MATCHES_PER_LINE: usize = 64;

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
    /// How much of [`HighlightStyle::background`] covers the cell's own
    /// background, `0` to `255`; `None` covers it fully.
    pub background_tint: Option<u8>,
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
            self.background_tint = later.background_tint;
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

/// What a pattern means and how it is matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatternMode {
    /// The pattern is a regex, not literal text.
    pub regex: bool,
    /// Letters match only in the case written.
    pub case_sensitive: bool,
    /// A match must start and end at a word boundary.
    pub whole_word: bool,
}

impl PatternMode {
    /// The regex source for `pattern` under this mode: literal text is
    /// escaped, case is stated explicitly (Alacritty's own default is smart
    /// case), and whole-word matching adds boundaries.
    #[must_use]
    pub fn source(self, pattern: &str) -> String {
        let body = if self.regex {
            pattern.to_owned()
        } else {
            escape_literal(pattern)
        };
        let case = if self.case_sensitive { "(?-i)" } else { "(?i)" };
        if self.whole_word {
            format!("{case}\\b(?:{body})\\b")
        } else {
            format!("{case}{body}")
        }
    }
}

/// Escape every regex metacharacter of `text`.
#[must_use]
pub fn escape_literal(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// `pattern` with its word boundaries (`\b`, `\B`) made ASCII ones: the
/// search engine cannot build Unicode word boundaries. Classes are left alone.
fn ascii_word_boundaries(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let (mut escaped, mut in_class) = (false, false);
    for character in pattern.chars() {
        if escaped {
            escaped = false;
            if !in_class && (character == 'b' || character == 'B') {
                out.push_str("(?-u:\\");
                out.push(character);
                out.push(')');
            } else {
                out.push('\\');
                out.push(character);
            }
            continue;
        }
        match character {
            '\\' => escaped = true,
            '[' => {
                in_class = true;
                out.push(character);
            }
            ']' => {
                in_class = false;
                out.push(character);
            }
            _ => out.push(character),
        }
    }
    if escaped {
        out.push('\\');
    }
    out
}

/// A compiled regex and the attributes applied to its matches.
#[derive(Clone, Debug)]
pub struct HighlightRule {
    pattern: String,
    pub(crate) regex: RegexSearch,
    pub(crate) style: HighlightStyle,
    id: String,
    name: String,
    priority: i64,
}

impl HighlightRule {
    /// Compile a highlight rule from regex source.
    ///
    /// # Errors
    /// Returns [`PatternError`] when the pattern is empty or Alacritty rejects the regex.
    pub fn new(pattern: impl Into<String>, style: HighlightStyle) -> Result<Self, PatternError> {
        let pattern = pattern.into();
        if pattern.is_empty() {
            return Err(PatternError::new("highlight pattern must not be empty"));
        }
        let regex = RegexSearch::new(&ascii_word_boundaries(&pattern))
            .map_err(|error| PatternError::new(error.to_string()))?;
        Ok(Self {
            pattern,
            regex,
            style,
            id: String::new(),
            name: String::new(),
            priority: 100,
        })
    }

    /// Compile a rule from what the user wrote: `pattern` read under `mode`.
    ///
    /// # Errors
    /// Returns [`PatternError`] when the pattern is empty or not a valid regex.
    pub fn from_pattern(
        pattern: &str,
        mode: PatternMode,
        style: HighlightStyle,
    ) -> Result<Self, PatternError> {
        if pattern.is_empty() {
            return Err(PatternError::new("highlight pattern must not be empty"));
        }
        let mut rule = Self::new(mode.source(pattern), style)?;
        pattern.clone_into(&mut rule.pattern);
        Ok(rule)
    }

    /// Name the rule, so a hover can say which rule matched, and rank it: a
    /// lower number wins where rules overlap.
    #[must_use]
    pub fn with_identity(mut self, id: &str, name: &str, priority: i64) -> Self {
        id.clone_into(&mut self.id);
        name.clone_into(&mut self.name);
        self.priority = priority;
        self
    }

    /// The pattern as the user wrote it.
    #[must_use]
    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// Attributes applied to matching cells.
    #[must_use]
    pub const fn style(&self) -> HighlightStyle {
        self.style
    }

    /// The rule's identifier, empty for a rule that has none.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The rule's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The rule's rank; a lower number wins.
    #[must_use]
    pub const fn priority(&self) -> i64 {
        self.priority
    }
}

/// One highlighted stretch of one screen line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    /// The screen line.
    pub line: usize,
    /// First column.
    pub start: usize,
    /// Last column, inclusive.
    pub end: usize,
    /// The identifier of the rule that matched.
    pub rule_id: String,
    /// The name of the rule that matched.
    pub rule_name: String,
}

impl HighlightSpan {
    /// Whether the span covers the cell at `line` and `column`.
    #[must_use]
    pub const fn contains(&self, line: usize, column: usize) -> bool {
        self.line == line && column >= self.start && column <= self.end
    }
}

/// The part of a line of sample text a rule matched, in columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextMatch {
    /// Zero-based line of the sample.
    pub line: usize,
    /// First column.
    pub start: usize,
    /// Last column, inclusive.
    pub end: usize,
}

/// Where `rule` matches in `sample`, found the way the terminal finds it: the
/// sample is laid out on a grid as wide as its widest line.
#[must_use]
pub fn matches_in_text(rule: HighlightRule, sample: &str) -> Vec<TextMatch> {
    let lines = sample.lines().count().max(1);
    let columns = sample
        .lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
        .max(2);
    let mut model = crate::model::TerminalModel::new(columns, lines, 0);
    model.feed(sample.replace('\n', "\r\n").as_bytes());
    model.set_highlight_rules(vec![rule]);
    model
        .snapshot()
        .highlights
        .iter()
        .map(|span| TextMatch {
            line: span.line,
            start: span.start,
            end: span.end,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_empty_rule_is_an_error() {
        assert!(HighlightRule::new("(", HighlightStyle::default()).is_err());
        assert!(HighlightRule::new("", HighlightStyle::default()).is_err());
        let mode = PatternMode {
            regex: true,
            case_sensitive: false,
            whole_word: false,
        };
        assert!(HighlightRule::from_pattern("", mode, HighlightStyle::default()).is_err());
        assert!(HighlightRule::from_pattern("(", mode, HighlightStyle::default()).is_err());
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

    #[test]
    fn word_boundaries_become_ascii_ones_outside_classes() {
        assert_eq!(
            ascii_word_boundaries(r"\bup\b \\b [\b] \B"),
            r"(?-u:\b)up(?-u:\b) \\b [\b] (?-u:\B)"
        );
        assert!(HighlightRule::new(r"\bup\b", HighlightStyle::default()).is_ok());
        assert!(HighlightRule::new("\\", HighlightStyle::default()).is_err());
    }

    #[test]
    fn literal_text_is_escaped_and_modes_are_explicit() {
        let literal = PatternMode {
            regex: false,
            case_sensitive: true,
            whole_word: true,
        };
        assert_eq!(literal.source("a.b"), "(?-i)\\b(?:a\\.b)\\b");
        let pattern = PatternMode {
            regex: true,
            case_sensitive: false,
            whole_word: false,
        };
        assert_eq!(pattern.source("a.b"), "(?i)a.b");
    }

    #[test]
    fn matches_in_text_reports_columns_of_each_line() {
        let rule = HighlightRule::from_pattern(
            "down",
            PatternMode {
                regex: false,
                case_sensitive: false,
                whole_word: true,
            },
            HighlightStyle::default(),
        )
        .expect("rule");
        let found = matches_in_text(rule, "Gi0/1 is down\nGi0/2 is up\nbreakdown down");
        assert_eq!(
            found,
            vec![
                TextMatch {
                    line: 0,
                    start: 9,
                    end: 12
                },
                TextMatch {
                    line: 2,
                    start: 10,
                    end: 13
                },
            ]
        );
    }
}
