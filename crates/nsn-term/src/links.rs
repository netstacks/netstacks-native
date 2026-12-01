//! Links in a snapshot: OSC 8 hyperlinks and plain `http(s)` URLs.
//!
//! Detection works on the visible rows. A URL that the terminal wrapped onto
//! the next rows is one link across them, found in the rows joined at their
//! wraps; a link that starts above the top row is the part that is visible. Opening a link
//! is the UI's decision and needs a modifier-click (`docs/03` §7); [`is_openable`]
//! is the allow-list for what may be handed to the system.

use crate::model::{RenderRun, TerminalSnapshot};

/// A link on the visible rows: on one row, or across rows the terminal wrapped.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Link {
    /// The target the system would open.
    pub url: String,
    /// Zero-based visible row the link starts on.
    pub line: usize,
    /// First column of the link, on [`Link::line`].
    pub start: usize,
    /// Zero-based visible row the link ends on; [`Link::line`] unless it wraps.
    pub end_line: usize,
    /// Last column of the link, inclusive, on [`Link::end_line`].
    pub end: usize,
    /// Whether the program declared the link (OSC 8) rather than it being
    /// recognised in the text.
    pub declared: bool,
}

impl Link {
    /// Whether the cell at `line` and `column` is on the link.
    #[must_use]
    pub const fn contains(&self, line: usize, column: usize) -> bool {
        self.extent().contains(line, column)
    }

    /// The link's part on each row it covers, as `(line, first column, last
    /// column)`, in a view `columns` wide.
    #[must_use]
    pub fn rows(&self, columns: usize) -> Vec<(usize, usize, usize)> {
        self.extent().rows(columns)
    }

    /// The cells the link covers.
    #[must_use]
    pub const fn extent(&self) -> Extent {
        Extent {
            line: self.line,
            start: self.start,
            end_line: self.end_line,
            end: self.end,
        }
    }
}

/// A run of cells on the visible rows: on one row, or across rows the
/// terminal wrapped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Extent {
    /// Zero-based visible row the run starts on.
    pub line: usize,
    /// First column, on [`Extent::line`].
    pub start: usize,
    /// Zero-based visible row the run ends on.
    pub end_line: usize,
    /// Last column, inclusive, on [`Extent::end_line`].
    pub end: usize,
}

impl Extent {
    /// Whether the cell at `line` and `column` is in the run.
    #[must_use]
    pub const fn contains(&self, line: usize, column: usize) -> bool {
        (line > self.line || (line == self.line && column >= self.start))
            && (line < self.end_line || (line == self.end_line && column <= self.end))
    }

    /// The run's part on each row it covers, as `(line, first column, last
    /// column)`, in a view `columns` wide.
    #[must_use]
    pub fn rows(&self, columns: usize) -> Vec<(usize, usize, usize)> {
        let last = columns.saturating_sub(1);
        (self.line..=self.end_line)
            .map(|line| {
                let start = if line == self.line { self.start } else { 0 };
                let end = if line == self.end_line {
                    self.end
                } else {
                    last
                };
                (line, start, end)
            })
            .collect()
    }
}

/// The schemes a terminal link may open. Anything else (a `file:` path, an
/// application's own scheme) is shown but never handed to the system, because
/// device output chose the text.
const OPENABLE_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// Whether `url` may be opened: an allowed scheme and no control characters or spaces.
#[must_use]
pub fn is_openable(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    OPENABLE_SCHEMES
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        && !rest.is_empty()
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl TerminalSnapshot {
    /// The link at a visible cell, if any. A declared OSC 8 link wins over a
    /// URL recognised in the text.
    #[must_use]
    pub fn link_at(&self, line: usize, column: usize) -> Option<Link> {
        let runs = &self.lines.get(line)?.runs;
        declared_link(runs, line, column).or_else(|| self.detected_link(line, column))
    }

    /// The URL recognised in the text at a visible cell: in the row and the
    /// rows it wraps onto or from, joined as one line of text.
    fn detected_link(&self, line: usize, column: usize) -> Option<Link> {
        let columns = self.columns.max(1);
        let (first, cells) = self.wrapped_cells(line);
        let at = (line - first) * columns + column;
        detected_spans(&cells)
            .into_iter()
            .find(|(start, end)| *start <= at && at < *end)
            .map(|(start, end)| Link {
                url: cells[start..end].iter().collect(),
                line: first + start / columns,
                start: start % columns,
                end_line: first + (end - 1) / columns,
                end: (end - 1) % columns,
                declared: false,
            })
    }
}

impl TerminalSnapshot {
    /// The text of the row `line` and the rows it wraps onto or from, one
    /// character per column, and the visible row the text starts on.
    pub(crate) fn wrapped_cells(&self, line: usize) -> (usize, Vec<char>) {
        let columns = self.columns.max(1);
        let mut first = line;
        while first > 0 && self.lines[first - 1].wrapped {
            first -= 1;
        }
        let mut last = line;
        while last + 1 < self.lines.len() && self.lines[last].wrapped {
            last += 1;
        }
        let mut cells = Vec::new();
        for (row, line) in self.lines[first..=last].iter().enumerate() {
            let mut text = row_cells(&line.runs);
            text.truncate(columns);
            if first + row < last {
                // A wrapped row is full; its blanks at the end are cells too.
                text.resize(columns, ' ');
            }
            cells.extend(text);
        }
        (first, cells)
    }
}

fn declared_link(runs: &[RenderRun], line: usize, column: usize) -> Option<Link> {
    let at = runs
        .iter()
        .position(|run| run.column <= column && column < run.column + run.columns)?;
    let url = runs[at].hyperlink.as_ref()?;
    let touching = |left: &RenderRun, right: &RenderRun| {
        left.column + left.columns == right.column && left.hyperlink == right.hyperlink
    };
    let mut first = at;
    while first > 0 && touching(&runs[first - 1], &runs[first]) {
        first -= 1;
    }
    let mut last = at;
    while last + 1 < runs.len() && touching(&runs[last], &runs[last + 1]) {
        last += 1;
    }
    Some(Link {
        url: url.clone(),
        line,
        start: runs[first].column,
        end_line: line,
        end: runs[last].column + runs[last].columns - 1,
        declared: true,
    })
}

/// The row as one character per column: blanks where no run is, and a NUL for
/// the second column of a wide glyph.
fn row_cells(runs: &[RenderRun]) -> Vec<char> {
    let mut cells: Vec<char> = Vec::new();
    for run in runs {
        cells.resize(run.column, ' ');
        for glyph in run.text.chars() {
            cells.push(glyph);
            if run.style.wide {
                cells.push('\0');
            }
        }
    }
    cells
}

/// Where the URLs in `cells` are, each as its first cell and the cell after it.
fn detected_spans(cells: &[char]) -> Vec<(usize, usize)> {
    let mut links = Vec::new();
    let mut at = 0;
    while at < cells.len() {
        let Some(length) = scheme_length(&cells[at..]) else {
            at += 1;
            continue;
        };
        // A scheme glued to a word ("xhttp://") is not a link start.
        if at > 0 && cells[at - 1].is_ascii_alphanumeric() {
            at += length;
            continue;
        }
        let mut end = at + length;
        while end < cells.len() && is_url_char(cells[end]) {
            end += 1;
        }
        let end = trim_url_end(&cells[at..end]) + at;
        if end > at + length {
            links.push((at, end));
        }
        at = end.max(at + 1);
    }
    links
}

/// The length of `http://` or `https://` at the start of `cells`.
fn scheme_length(cells: &[char]) -> Option<usize> {
    ["https://", "http://"].into_iter().find_map(|scheme| {
        let matches = cells.len() >= scheme.len()
            && scheme
                .chars()
                .zip(cells)
                .all(|(expected, found)| expected == found.to_ascii_lowercase());
        matches.then_some(scheme.len())
    })
}

fn is_url_char(glyph: char) -> bool {
    !glyph.is_control()
        && !glyph.is_whitespace()
        && glyph != '\0'
        && !matches!(glyph, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^')
}

/// The length of `url` without the sentence punctuation and unmatched closing
/// brackets that usually follow a URL in prose.
fn trim_url_end(url: &[char]) -> usize {
    let mut end = url.len();
    while end > 0 {
        let last = url[end - 1];
        let open = match last {
            ')' => '(',
            ']' => '[',
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' => {
                end -= 1;
                continue;
            }
            _ => break,
        };
        let inside = &url[..end];
        let opened = inside.iter().filter(|glyph| **glyph == open).count();
        let closed = inside.iter().filter(|glyph| **glyph == last).count();
        if closed > opened {
            end -= 1;
        } else {
            break;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use crate::TerminalModel;

    use super::*;

    fn snapshot(text: &[u8]) -> TerminalSnapshot {
        let mut model = TerminalModel::new(80, 4, 10);
        model.feed(text);
        model.snapshot()
    }

    #[test]
    fn a_url_in_text_is_a_link_without_the_punctuation_after_it() {
        let snapshot = snapshot(b"see https://example.com/a_(b).");
        let link = snapshot.link_at(0, 10).expect("link");
        assert_eq!(link.url, "https://example.com/a_(b)");
        assert_eq!((link.start, link.end), (4, 28));
        assert!(!link.declared);
        assert!(snapshot.link_at(0, 3).is_none());
        assert!(snapshot.link_at(0, 29).is_none());
        assert!(snapshot.link_at(1, 10).is_none());
    }

    #[test]
    fn brackets_and_quotes_around_a_url_are_left_out() {
        let snapshot = snapshot(b"(http://a.test/x) and [https://b.test] 'http://c.test/'");
        let urls: Vec<_> = (0..80)
            .filter_map(|column| snapshot.link_at(0, column))
            .map(|link| link.url)
            .collect();
        assert!(urls.contains(&"http://a.test/x".to_owned()));
        assert!(urls.contains(&"https://b.test".to_owned()));
        assert!(urls.contains(&"http://c.test/".to_owned()));
    }

    #[test]
    fn a_scheme_without_a_host_or_inside_a_word_is_not_a_link() {
        let snapshot = snapshot(b"http:// xhttp://a.test https://");
        assert!((0..80).all(|column| snapshot.link_at(0, column).is_none()));
    }

    #[test]
    fn an_osc8_link_covers_its_text_and_wins_over_the_text() {
        let snapshot =
            snapshot(b"go \x1b]8;;https://real.test/\x07https://fake.test\x1b]8;;\x07 now");
        let link = snapshot.link_at(0, 5).expect("link");
        assert_eq!(link.url, "https://real.test/");
        assert!(link.declared);
        assert_eq!((link.start, link.end), (3, 19));
        assert!(snapshot.link_at(0, 2).is_none());
        assert!(snapshot.link_at(0, 20).is_none());
    }

    #[test]
    fn an_osc8_link_spanning_styles_is_one_link() {
        let snapshot = snapshot(b"\x1b]8;;http://x.test\x07ab\x1b[1mcd\x1b[0m\x1b]8;;\x07");
        let link = snapshot.link_at(0, 3).expect("link");
        assert_eq!((link.start, link.end), (0, 3));
    }

    #[test]
    fn a_url_the_terminal_wrapped_is_one_link_across_the_rows() {
        let mut model = TerminalModel::new(20, 4, 10);
        model.feed(b"go https://example.com/a/long/path ok");
        let snapshot = model.snapshot();
        assert!(snapshot.lines[0].wrapped && !snapshot.lines[1].wrapped);
        let url = "https://example.com/a/long/path";
        for (line, column) in [(0, 3), (0, 19), (1, 0), (1, 13)] {
            let link = snapshot.link_at(line, column).expect("link");
            assert_eq!(link.url, url, "{line}:{column}");
            assert_eq!(
                (link.line, link.start, link.end_line, link.end),
                (0, 3, 1, 13)
            );
        }
        let link = snapshot.link_at(1, 0).expect("link");
        assert_eq!(link.rows(20), [(0, 3, 19), (1, 0, 13)]);
        assert!(link.contains(1, 13) && !link.contains(1, 14) && !link.contains(0, 2));
        assert!(snapshot.link_at(1, 15).is_none());
    }

    #[test]
    fn rows_that_were_not_wrapped_are_not_joined() {
        let mut model = TerminalModel::new(20, 4, 10);
        model.feed(b"https://a.test/x\r\nmore");
        let snapshot = model.snapshot();
        assert!(!snapshot.lines[0].wrapped);
        assert_eq!(
            snapshot.link_at(0, 0).expect("link").url,
            "https://a.test/x"
        );
        assert!(snapshot.link_at(1, 0).is_none());
    }

    #[test]
    fn only_web_and_mail_schemes_open() {
        assert!(is_openable("https://example.com/"));
        assert!(is_openable("HTTP://example.com"));
        assert!(is_openable("mailto:a@example.com"));
        assert!(!is_openable("file:///etc/passwd"));
        assert!(!is_openable("ssh://host"));
        assert!(!is_openable("https://a b"));
        assert!(!is_openable("https:\u{7}"));
        assert!(!is_openable("example.com"));
        assert!(!is_openable("https:"));
    }
}
