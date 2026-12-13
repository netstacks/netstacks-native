//! Hostname display: strip repetitive domain suffixes from a name for
//! display only (`docs/11` M2-T14). A connection always uses the full name.
//!
//! The patterns are case-insensitive regular expressions applied in order, as
//! the old app's `hostnameStrip.ts` applied them, so an imported list reads
//! the same.

use regex::{Regex, RegexBuilder};

/// The most compiled size of one pattern, so a pasted pattern cannot take much
/// memory.
const SIZE_LIMIT: usize = 256 * 1024;

/// A pattern that is not a valid regular expression.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PatternProblem {
    /// What is wrong with the pattern, in a line.
    pub message: String,
}

fn compile(pattern: &str) -> Result<Regex, PatternProblem> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(SIZE_LIMIT)
        .build()
        .map_err(|error| PatternProblem {
            message: error
                .to_string()
                .lines()
                .last()
                .unwrap_or("not a valid pattern")
                .trim()
                .trim_start_matches("error: ")
                .to_owned(),
        })
}

/// Whether `pattern` can be used to strip names.
///
/// # Errors
///
/// The [`PatternProblem`] of a pattern that is not a valid regular expression.
pub fn check_pattern(pattern: &str) -> Result<(), PatternProblem> {
    compile(pattern).map(|_| ())
}

/// An ordered list of patterns, compiled.
#[derive(Clone, Debug, Default)]
pub struct HostnameStrip {
    patterns: Vec<Regex>,
}

impl HostnameStrip {
    /// The strip of `patterns`, in order. A blank or invalid pattern is
    /// skipped; [`check_pattern`] says why one is invalid.
    #[must_use]
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> Self {
        Self {
            patterns: patterns
                .iter()
                .map(AsRef::as_ref)
                .filter(|pattern| !pattern.trim().is_empty())
                .filter_map(|pattern| compile(pattern).ok())
                .collect(),
        }
    }

    /// Whether the strip has any pattern to apply.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// `name` with every pattern removed in order, stray dots and spaces
    /// trimmed. A name that would end up empty is returned as it was.
    #[must_use]
    pub fn apply(&self, name: &str) -> String {
        if self.patterns.is_empty() || name.trim().is_empty() {
            return name.to_owned();
        }
        let mut result = name.to_owned();
        for pattern in &self.patterns {
            result = pattern.replace_all(&result, "").into_owned();
        }
        let mut collapsed = String::with_capacity(result.len());
        for character in result.chars() {
            if character == '.' && collapsed.ends_with('.') {
                continue;
            }
            collapsed.push(character);
        }
        let trimmed = collapsed.trim_matches('.').trim();
        if trimmed.is_empty() {
            name.to_owned()
        } else {
            trimmed.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(patterns: &[&str], name: &str) -> String {
        HostnameStrip::new(patterns).apply(name)
    }

    #[test]
    fn a_suffix_pattern_strips_the_domain_and_ignores_case() {
        assert_eq!(
            strip(&[r"\.net\.example\.com$"], "core01-lab.dc1.NET.example.com"),
            "core01-lab.dc1"
        );
    }

    #[test]
    fn patterns_apply_in_order_and_dots_are_tidied() {
        assert_eq!(
            strip(&[r"\.example\.com$", r"\.dc1"], "core01.dc1.example.com"),
            "core01"
        );
        assert_eq!(strip(&["dc1"], "core.dc1.lab"), "core.lab");
    }

    #[test]
    fn a_name_that_would_vanish_stays_as_it_was() {
        assert_eq!(strip(&[".*"], "core01"), "core01");
        assert_eq!(strip(&[r"\.lab$"], "  "), "  ");
    }

    #[test]
    fn blank_and_invalid_patterns_are_skipped_and_checked() {
        assert_eq!(strip(&["", "(", r"\.lab$"], "r1.lab"), "r1");
        assert!(check_pattern("(").is_err());
        assert!(check_pattern(r"\.lab$").is_ok());
        assert!(HostnameStrip::new(&["(".to_owned()]).is_empty());
    }
}
