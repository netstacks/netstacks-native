//! The owned terminal model and renderer-facing snapshots.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll as AlacScroll};
use alacritty_terminal::index::{Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Flags, Hyperlink};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::search::{RegexIter, RegexSearch};
use alacritty_terminal::term::{
    Config, LineDamageBounds, Osc52, Term, TermDamage, TermMode, point_to_viewport,
    viewport_to_point,
};
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle, NamedColor, Processor, Rgb};

use crate::highlight::{
    HighlightRule, HighlightSpan, HighlightStyle, MAX_MATCHES_PER_LINE, PatternError,
};
use crate::input::encode_paste;
use crate::osc7::Osc7Scanner;
use crate::theme::TerminalTheme;

/// OSC 52 policy for one terminal session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Osc52Policy {
    /// Ignore device clipboard reads and writes.
    #[default]
    Disabled,
    /// Permit device clipboard writes, but never device clipboard reads.
    OnlyCopy,
}

/// Logical terminal dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSize {
    /// Number of columns.
    pub columns: usize,
    /// Number of visible lines.
    pub lines: usize,
}

impl Dimensions for TerminalSize {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// Viewport scrolling operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    /// Positive values move into scrollback; negative values move towards the prompt.
    Delta(i32),
    /// Move one viewport into scrollback.
    PageUp,
    /// Move one viewport towards the prompt.
    PageDown,
    /// Show the oldest retained line.
    Top,
    /// Follow live output.
    Bottom,
}

/// One inclusive damaged column range on a visible line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineDamage {
    /// Zero-based visible line.
    pub line: usize,
    /// First damaged column.
    pub left: usize,
    /// Last damaged column, inclusive.
    pub right: usize,
}

/// Owned damage, independent of a subsequent model mutation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Damage {
    /// Repaint the complete viewport.
    Full,
    /// Repaint only these line ranges.
    Partial(Vec<LineDamage>),
}

/// Text decoration style for a rendered cell or run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnderlineStyle {
    /// No underline.
    #[default]
    None,
    /// One straight underline.
    Single,
    /// Two straight underlines.
    Double,
    /// Curly underline.
    Curly,
    /// Dotted underline.
    Dotted,
    /// Dashed underline.
    Dashed,
}

/// Fully resolved renderer attributes.
// Independent VT attributes map directly to booleans; a state machine would lose combinations.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellStyle {
    /// Resolved foreground colour.
    pub foreground: Rgb,
    /// Resolved background colour.
    pub background: Rgb,
    /// Resolved underline colour when explicitly supplied.
    pub underline_color: Option<Rgb>,
    /// Bold attribute.
    pub bold: bool,
    /// Dim attribute.
    pub dim: bool,
    /// Italic attribute.
    pub italic: bool,
    /// Hidden attribute; hidden glyphs are replaced by spaces in snapshot text.
    pub hidden: bool,
    /// Strike-through attribute.
    pub strikeout: bool,
    /// Underline variant.
    pub underline: UnderlineStyle,
    /// Whether this glyph occupies two terminal columns.
    pub wide: bool,
}

/// Consecutive visible cells with identical resolved attributes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderRun {
    /// First zero-based column occupied by this run.
    pub column: usize,
    /// Glyph text, including combining characters but excluding wide-cell spacers.
    pub text: String,
    /// Number of terminal columns occupied by this run.
    pub columns: usize,
    /// Resolved run attributes.
    pub style: CellStyle,
    /// OSC 8 hyperlink target shared by the run.
    pub hyperlink: Option<String>,
}

/// Owned runs for one visible terminal line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotLine {
    /// Attribute runs in column order.
    pub runs: Vec<RenderRun>,
    /// Whether the terminal wrapped this row's text onto the next row.
    pub wrapped: bool,
}

/// Owned cursor data for the visible viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorSnapshot {
    /// Zero-based viewport column.
    pub column: usize,
    /// Zero-based viewport line.
    pub line: usize,
    /// Current cursor shape; [`CursorShape::Hidden`] means not to draw it.
    pub shape: CursorShape,
    /// Whether the cursor should blink.
    pub blinking: bool,
}

/// An owned, bounded snapshot of one viewport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSnapshot {
    /// Runs for every visible line.
    pub lines: Vec<SnapshotLine>,
    /// Cursor, absent when its logical line is outside the viewport.
    pub cursor: Option<CursorSnapshot>,
    /// Number of columns in the viewport.
    pub columns: usize,
    /// Number of lines scrolled into history.
    pub display_offset: usize,
    /// Active terminal modes.
    pub mode: TermMode,
    /// The stretches the highlight rules matched, the winning rule first
    /// where they overlap.
    pub highlights: Vec<HighlightSpan>,
}

impl TerminalSnapshot {
    /// The highlight span that covers the cell at `line` and `column`: the
    /// one of the most important rule where several overlap.
    #[must_use]
    pub fn highlight_at(&self, line: usize, column: usize) -> Option<&HighlightSpan> {
        self.highlights
            .iter()
            .find(|span| span.contains(line, column))
    }

    /// Visible plain text with trailing spaces removed from each line.
    #[must_use]
    pub fn plain_text(&self) -> String {
        let mut output = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            if index != 0 {
                output.push('\n');
            }
            let mut text = String::new();
            let mut next_column = 0;
            for run in &line.runs {
                while next_column < run.column {
                    text.push(' ');
                    next_column += 1;
                }
                text.push_str(&run.text);
                next_column = next_column.max(run.column + run.columns);
            }
            output.push_str(text.trim_end());
        }
        output
    }
}

/// A grid point, with negative lines representing scrollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GridPoint {
    /// Logical terminal line; viewport line zero is the current screen's top line.
    pub line: i32,
    /// Zero-based terminal column.
    pub column: usize,
}

/// One inclusive regex match in terminal grid coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    /// First matched cell.
    pub start: GridPoint,
    /// Last matched cell, inclusive.
    pub end: GridPoint,
}

/// How a find-bar query is turned into a search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Match letter case exactly.
    pub case_sensitive: bool,
    /// Treat the query as a regular expression instead of literal text.
    pub regex: bool,
}

/// Current search cardinality and selected match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchStatus {
    /// Number of matches across the visible screen and retained scrollback.
    pub match_count: usize,
    /// Zero-based current match, absent until the first navigation.
    pub current: Option<usize>,
}

/// Cell side used for precise drag boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionSide {
    /// Boundary at the left edge of the cell.
    Left,
    /// Boundary at the right edge of the cell.
    Right,
}

#[derive(Clone, Debug)]
struct SearchState {
    pattern: String,
    regex: RegexSearch,
    matches: Vec<SearchMatch>,
    current: Option<usize>,
    history_size: usize,
    revision: u64,
}

const EVENT_QUEUE_CAPACITY: usize = 1024;

/// A bounded queue that coalesces consecutive `PtyWrite` events in order. `PtyWrite` bytes are
/// never dropped; `Wakeup`s are the first to go, and other events are dropped oldest-first only
/// under sustained overflow. If only writes remain, an incoming non-write event is dropped.
#[derive(Clone, Default)]
struct EventQueue {
    events: Arc<Mutex<VecDeque<Event>>>,
}

impl EventQueue {
    fn lock(&self) -> MutexGuard<'_, VecDeque<Event>> {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl EventListener for EventQueue {
    fn send_event(&self, event: Event) {
        let mut events = self.lock();
        if let Event::PtyWrite(text) = &event
            && let Some(Event::PtyWrite(back)) = events.back_mut()
        {
            back.push_str(text);
            return;
        }
        if events.len() >= EVENT_QUEUE_CAPACITY {
            let disposable = events
                .iter()
                .position(|queued| matches!(queued, Event::Wakeup))
                .or_else(|| {
                    events
                        .iter()
                        .position(|queued| !matches!(queued, Event::PtyWrite(..)))
                });
            if let Some(index) = disposable {
                let _ = events.remove(index);
            } else {
                return;
            }
        }
        events.push_back(event);
    }
}

/// A byte-fed terminal with owned events, damage, selection, search, and snapshots.
pub struct TerminalModel {
    term: Term<EventQueue>,
    parser: Processor,
    size: TerminalSize,
    config: Config,
    events: EventQueue,
    theme: TerminalTheme,
    highlight_rules: Vec<HighlightRule>,
    search: Option<SearchState>,
    revision: u64,
    bytes_fed: u64,
    overlay_damage: bool,
    osc7: Osc7Scanner,
    working_directory: Option<String>,
    working_directory_changed: bool,
}

impl TerminalModel {
    /// Construct a terminal. Dimensions are clamped to Alacritty's minimum of two columns and one line.
    #[must_use]
    pub fn new(columns: usize, lines: usize, scrollback: usize) -> Self {
        let size = TerminalSize {
            columns: columns.max(2),
            lines: lines.max(1),
        };
        let config = Config {
            scrolling_history: scrollback,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let events = EventQueue::default();
        let term = Term::new(config.clone(), &size, events.clone());
        Self {
            term,
            parser: Processor::new(),
            size,
            config,
            events,
            theme: TerminalTheme::default(),
            highlight_rules: Vec::new(),
            search: None,
            revision: 0,
            bytes_fed: 0,
            overlay_damage: false,
            osc7: Osc7Scanner::default(),
            working_directory: None,
            working_directory_changed: false,
        }
    }

    /// Feed device bytes into the VT parser without performing I/O.
    pub fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.parser.advance(&mut self.term, bytes);
        if let Some(report) = self.osc7.feed(bytes)
            && self.working_directory.as_deref() != Some(report.as_str())
        {
            self.working_directory = Some(report);
            self.working_directory_changed = true;
        }
        self.bytes_fed = self.bytes_fed.saturating_add(bytes.len() as u64);
        self.revision = self.revision.wrapping_add(1);
    }

    /// The working directory the shell last reported with OSC 7, as the
    /// `file://host/path` URL it sent.
    #[must_use]
    pub fn working_directory(&self) -> Option<&str> {
        self.working_directory.as_deref()
    }

    /// The working directory, once each time it changes: `Some` after a feed
    /// that reported a different one, `None` until it changes again.
    pub fn take_working_directory(&mut self) -> Option<String> {
        if std::mem::replace(&mut self.working_directory_changed, false) {
            self.working_directory.clone()
        } else {
            None
        }
    }

    /// Total number of device bytes fed to this model.
    #[must_use]
    pub const fn bytes_fed(&self) -> u64 {
        self.bytes_fed
    }

    /// The text of the line the cursor is on, up to the cursor, without trailing
    /// spaces: what a prompt looks like to code that waits for one.
    #[must_use]
    pub fn text_before_cursor(&self) -> String {
        let grid = self.term.grid();
        let cursor = grid.cursor.point;
        let row = &grid[cursor.line];
        let mut text = String::new();
        for column in 0..cursor.column.0.min(grid.columns()) {
            let cell = &row[Column(column)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            text.push(if cell.c == '\0' { ' ' } else { cell.c });
        }
        text.trim_end().to_owned()
    }

    /// Drain real events emitted by the VT engine.
    ///
    /// Clipboard-load requests are discarded even if a future configuration error
    /// were to enable them, preserving the no-device-clipboard-read boundary.
    pub fn drain_events(&mut self) -> Vec<Event> {
        let mut events = self.events.lock();
        let mut events = std::mem::take(&mut *events);
        events.retain(|event| !matches!(event, Event::ClipboardLoad(..)));
        events.into_iter().collect()
    }

    /// Resize the grid and reflow retained content. Invalid zero/tiny sizes are ignored.
    pub fn resize(&mut self, columns: usize, lines: usize) {
        if columns < 2 || lines < 1 || (columns == self.size.columns && lines == self.size.lines) {
            return;
        }
        self.size = TerminalSize { columns, lines };
        self.term.resize(self.size);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Current logical dimensions.
    #[must_use]
    pub const fn size(&self) -> TerminalSize {
        self.size
    }

    /// Scroll the visible viewport.
    pub fn scroll(&mut self, scroll: Scroll) {
        self.term.scroll_display(match scroll {
            Scroll::Delta(delta) => AlacScroll::Delta(delta),
            Scroll::PageUp => AlacScroll::PageUp,
            Scroll::PageDown => AlacScroll::PageDown,
            Scroll::Top => AlacScroll::Top,
            Scroll::Bottom => AlacScroll::Bottom,
        });
    }

    /// Resume following live output.
    pub fn scroll_to_bottom(&mut self) {
        self.scroll(Scroll::Bottom);
    }

    /// Number of lines currently scrolled into history.
    #[must_use]
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Number of retained scrollback lines.
    #[must_use]
    pub fn history_lines(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Take owned damage and reset the engine's damage accumulator.
    pub fn take_damage(&mut self) -> Damage {
        let damage = if self.overlay_damage {
            Damage::Full
        } else {
            match self.term.damage() {
                TermDamage::Full => Damage::Full,
                TermDamage::Partial(lines) => Damage::Partial(
                    lines
                        .map(|LineDamageBounds { line, left, right }| LineDamage {
                            line,
                            left,
                            right,
                        })
                        .collect(),
                ),
            }
        };
        self.term.reset_damage();
        self.overlay_damage = false;
        damage
    }

    /// Replace the active colour theme.
    pub fn set_theme(&mut self, theme: TerminalTheme) {
        self.theme = theme;
        self.overlay_damage = true;
    }

    /// Active terminal colour theme.
    #[must_use]
    pub const fn theme(&self) -> &TerminalTheme {
        &self.theme
    }

    /// Resolve a terminal colour-query index, including program overrides.
    ///
    /// Alacritty indices 0–255 select the palette, 256–258 select foreground,
    /// background, and cursor, and 259–268 select the dim and bright variants.
    #[must_use]
    pub fn query_color(&self, index: usize) -> Option<Rgb> {
        let overridden = (index <= 268).then(|| self.term.colors()[index]).flatten();
        overridden.or_else(|| {
            let theme = self.theme();
            match index {
                0..=255 => u8::try_from(index)
                    .ok()
                    .map(|index| indexed_color(index, theme)),
                256 | 267 => Some(theme.foreground),
                257 => Some(theme.background),
                258 => Some(theme.cursor),
                259..=266 => Some(dim_color(theme.palette[index - 259])),
                268 => Some(dim_color(theme.background)),
                _ => None,
            }
        })
    }

    /// Change this session's OSC 52 policy.
    pub fn set_osc52_policy(&mut self, policy: Osc52Policy) {
        self.config.osc52 = match policy {
            Osc52Policy::Disabled => Osc52::Disabled,
            Osc52Policy::OnlyCopy => Osc52::OnlyCopy,
        };
        self.term.set_options(self.config.clone());
    }

    /// Current session OSC 52 policy.
    #[must_use]
    pub fn osc52_policy(&self) -> Osc52Policy {
        match self.config.osc52 {
            Osc52::OnlyCopy => Osc52Policy::OnlyCopy,
            _ => Osc52Policy::Disabled,
        }
    }

    /// Active terminal modes for mouse and keyboard integration.
    #[must_use]
    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    /// Encode user paste according to the device's current bracketed-paste mode.
    #[must_use]
    pub fn encode_paste(&self, text: &str) -> String {
        encode_paste(text, self.term.mode().contains(TermMode::BRACKETED_PASTE))
    }

    /// Start a click selection at the supplied cell edge.
    ///
    /// Click count two selects a word and three or more selects a line. The side should
    /// correspond to the pointer's left or right half of the cell.
    pub fn select_click(
        &mut self,
        column: usize,
        line: usize,
        click_count: u8,
        side: SelectionSide,
    ) {
        let kind = match click_count {
            2 => SelectionType::Semantic,
            3.. => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        let point = self.viewport_point(column, line);
        self.term.selection = Some(Selection::new(kind, point, to_side(side)));
        self.overlay_damage = true;
    }

    /// Start a rectangular selection at the supplied cell edge (Alt-drag).
    pub fn select_block(&mut self, column: usize, line: usize, side: SelectionSide) {
        let point = self.viewport_point(column, line);
        self.term.selection = Some(Selection::new(SelectionType::Block, point, to_side(side)));
        self.overlay_damage = true;
    }

    /// Extend the active selection through the supplied cell edge.
    pub fn select_drag(&mut self, column: usize, line: usize, side: SelectionSide) {
        self.update_selection(column, line, side);
    }

    /// Extend the active selection to an explicit cell edge.
    pub fn update_selection(&mut self, column: usize, line: usize, side: SelectionSide) {
        let point = self.viewport_point(column, line);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, to_side(side));
            self.overlay_damage = true;
        }
    }

    /// Clear the active selection.
    pub fn clear_selection(&mut self) {
        if self.term.selection.take().is_some() {
            self.overlay_damage = true;
        }
    }

    /// Select everything the terminal holds: the scrollback and the screen.
    pub fn select_all(&mut self) {
        let grid = self.term.grid();
        let start = Point::new(grid.topmost_line(), Column(0));
        let end = Point::new(grid.bottommost_line(), grid.last_column());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
        self.overlay_damage = true;
    }

    /// Whether anything is selected. A click without a drag selects nothing.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.term
            .selection
            .as_ref()
            .is_some_and(|selection| !selection.is_empty())
    }

    /// Mark the whole viewport damaged, so the next frame repaints all of it.
    pub fn redraw(&mut self) {
        self.overlay_damage = true;
    }

    /// Forget the scrollback and keep the screen.
    pub fn clear_scrollback(&mut self) {
        self.advance_local(b"\x1b[3J");
    }

    /// Reset the terminal as `reset` does at a shell: modes, charsets, tab
    /// stops and the alternate screen go back to their defaults, and the screen
    /// and the scrollback are cleared. Only this model changes; nothing is sent
    /// to the device.
    pub fn reset(&mut self) {
        self.advance_local(b"\x1bc\x1b[3J");
    }

    /// Run `bytes` through the parser as a local command, not as device output.
    fn advance_local(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
        self.overlay_damage = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// The cursor the terminal shows until a program asks for another with
    /// DECSCUSR: its shape and whether it blinks.
    pub fn set_default_cursor(&mut self, shape: CursorShape, blinking: bool) {
        self.config.default_cursor_style = CursorStyle { shape, blinking };
        self.term.set_options(self.config.clone());
        self.overlay_damage = true;
    }

    /// The text of the cursor's logical line up to the cursor: the rows a long
    /// line wrapped onto joined, wide-character spacers skipped. It is what
    /// the device has echoed, prompt included, and is `None` while the
    /// alternate screen shows a full-screen program.
    #[must_use]
    pub fn cursor_line_text(&self) -> Option<String> {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let grid = self.term.grid();
        let cursor = grid.cursor.point;
        let mut first = cursor.line;
        let top = grid.topmost_line();
        while first > top {
            let above = Line(first.0 - 1);
            if grid[Point::new(above, Column(self.size.columns - 1))]
                .flags
                .contains(Flags::WRAPLINE)
            {
                first = above;
            } else {
                break;
            }
        }
        let mut text = String::new();
        let mut line = first;
        while line <= cursor.line {
            let last = if line == cursor.line {
                cursor.column.0
            } else {
                self.size.columns
            };
            for column in 0..last {
                let cell = &grid[Point::new(line, Column(column))];
                if !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    text.push(cell.c);
                }
            }
            line = Line(line.0 + 1);
        }
        Some(text)
    }

    /// Copy the active selection as plain text, without escape sequences or attributes.
    #[must_use]
    pub fn copy_selection(&self) -> Option<String> {
        self.term.selection_to_string()
    }

    fn viewport_point(&self, column: usize, line: usize) -> Point {
        viewport_to_point(
            self.display_offset(),
            Point::new(
                line.min(self.size.lines - 1),
                Column(column.min(self.size.columns - 1)),
            ),
        )
    }

    /// Replace the active search. An empty or invalid pattern has no matches.
    ///
    /// # Errors
    /// Returns [`PatternError`] when Alacritty cannot compile the regex.
    pub fn set_search(&mut self, pattern: &str) -> Result<SearchStatus, PatternError> {
        match RegexSearch::new(pattern) {
            Ok(regex) => {
                self.search = Some(SearchState {
                    pattern: pattern.to_owned(),
                    regex,
                    matches: Vec::new(),
                    current: None,
                    history_size: self.term.grid().history_size(),
                    revision: u64::MAX,
                });
                self.refresh_search();
                self.overlay_damage = true;
                Ok(self.search_status())
            }
            Err(error) => {
                self.search = None;
                self.overlay_damage = true;
                Err(PatternError::new(error.to_string()))
            }
        }
    }

    /// Replace the active search with a user query and its find-bar options.
    ///
    /// A literal query is escaped before compiling. Case is decided by
    /// [`SearchOptions::case_sensitive`], never by the query's letters. An empty
    /// query clears the search.
    ///
    /// # Errors
    /// Returns [`PatternError`] when a regex query does not compile.
    pub fn set_search_query(
        &mut self,
        query: &str,
        options: SearchOptions,
    ) -> Result<SearchStatus, PatternError> {
        if query.is_empty() {
            self.clear_search();
            return Ok(SearchStatus::default());
        }
        let mut pattern = String::with_capacity(query.len() + 4);
        // Alacritty's search is smart-case: a pattern with no uppercase letter is
        // case-insensitive. `(?U:)` is an empty group whose only effect is the
        // uppercase flag letter, which forces the exact-case compile.
        pattern.push_str(if options.case_sensitive {
            "(?U:)"
        } else {
            "(?i)"
        });
        if options.regex {
            pattern.push_str(query);
        } else {
            escape_literal(query, &mut pattern);
        }
        self.set_search(&pattern)
    }

    /// Clear the active search.
    pub fn clear_search(&mut self) {
        if self.search.take().is_some() {
            self.overlay_damage = true;
        }
    }

    /// Active regex source.
    #[must_use]
    pub fn search_pattern(&self) -> Option<&str> {
        self.search.as_ref().map(|search| search.pattern.as_str())
    }

    /// Refresh and return all matches after any intervening feed or resize.
    #[must_use]
    pub fn search_matches(&mut self) -> &[SearchMatch] {
        self.refresh_search();
        self.search
            .as_ref()
            .map_or(&[], |search| search.matches.as_slice())
    }

    /// Refresh and return match count and navigation state.
    #[must_use]
    pub fn search_status(&mut self) -> SearchStatus {
        self.refresh_search();
        self.search
            .as_ref()
            .map_or(SearchStatus::default(), |search| SearchStatus {
                match_count: search.matches.len(),
                current: search.current,
            })
    }

    /// Select the next match, wrapping at the end, and scroll it into view.
    pub fn search_next(&mut self) -> Option<SearchMatch> {
        self.navigate_search(Direction::Right)
    }

    /// Select the previous match, wrapping at the beginning, and scroll it into view.
    pub fn search_previous(&mut self) -> Option<SearchMatch> {
        self.navigate_search(Direction::Left)
    }

    fn navigate_search(&mut self, direction: Direction) -> Option<SearchMatch> {
        self.refresh_search();
        let origin = self.term.grid().cursor.point;
        let search = self.search.as_mut()?;
        if search.matches.is_empty() {
            return None;
        }
        let index = match (direction, search.current) {
            (Direction::Right, Some(current)) => (current + 1) % search.matches.len(),
            (Direction::Left, Some(current)) => {
                if current == 0 {
                    search.matches.len() - 1
                } else {
                    current - 1
                }
            }
            (Direction::Right, None) => search
                .matches
                .iter()
                .position(|candidate| to_point(candidate.start) >= origin)
                .unwrap_or(0),
            (Direction::Left, None) => search
                .matches
                .iter()
                .rposition(|candidate| to_point(candidate.end) <= origin)
                .unwrap_or(search.matches.len() - 1),
        };
        search.current = Some(index);
        let found = search.matches[index];
        self.overlay_damage = true;
        self.term.scroll_to_point(to_point(found.start));
        Some(found)
    }

    fn refresh_search(&mut self) {
        let revision = self.revision;
        let Some(search) = self.search.as_mut() else {
            return;
        };
        if search.revision == revision {
            return;
        }
        let history_size = self.term.grid().history_size();
        let previous = search
            .current
            .and_then(|current| search.matches.get(current).copied())
            .map(|found| absolute_search_match(found, search.history_size));
        let start = Point::new(self.term.grid().topmost_line(), Column(0));
        let end = Point::new(
            self.term.grid().bottommost_line(),
            self.term.grid().last_column(),
        );
        search.matches =
            RegexIter::new(start, end, Direction::Right, &self.term, &mut search.regex)
                .map(|found| SearchMatch {
                    start: from_point(*found.start()),
                    end: from_point(*found.end()),
                })
                .collect();
        search.current = previous.and_then(|old| {
            search
                .matches
                .iter()
                .position(|found| absolute_search_match(*found, history_size) == old)
        });
        search.history_size = history_size;
        search.revision = revision;
    }

    /// Replace all regex highlight overlays. Where rules overlap, the one with the
    /// lowest priority number wins, attribute by attribute.
    pub fn set_highlight_rules(&mut self, mut rules: Vec<HighlightRule>) {
        rules.sort_by_key(HighlightRule::priority);
        self.highlight_rules = rules;
        self.overlay_damage = true;
    }

    /// Current highlight rules, most important first.
    #[must_use]
    pub fn highlight_rules(&self) -> &[HighlightRule] {
        &self.highlight_rules
    }

    /// Build an owned viewport snapshot while holding no borrowed terminal data.
    ///
    /// Work is bounded by the viewport and the supplied highlight rules, not by
    /// scrollback size. The terminal grid itself is never modified.
    #[must_use]
    pub fn snapshot(&mut self) -> TerminalSnapshot {
        let (overlays, highlights) = self.visible_highlights();
        let search_marks = self.visible_search_marks();
        let content = self.term.renderable_content();
        let mut lines: Vec<SnapshotLine> = (0..self.size.lines)
            .map(|_| SnapshotLine {
                runs: Vec::new(),
                wrapped: false,
            })
            .collect();
        let mut previous_line = usize::MAX;
        let mut previous_hyperlink: Option<Hyperlink> = None;
        let selection = content.selection;
        for indexed in content.display_iter {
            let line = indexed.point.line.0;
            let column = indexed.point.column.0;
            if column >= self.size.columns {
                continue;
            }
            let display_offset = i32::try_from(content.display_offset).unwrap_or(i32::MAX);
            let Some(viewport_line) = line.checked_add(display_offset) else {
                continue;
            };
            let Ok(line_index) = usize::try_from(viewport_line) else {
                continue;
            };
            if line_index >= self.size.lines {
                continue;
            }
            let cell = indexed.cell;
            lines[line_index].wrapped |=
                column + 1 == self.size.columns && cell.flags.contains(Flags::WRAPLINE);
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }

            let overlay = if overlays.is_empty() {
                HighlightStyle::default()
            } else {
                overlays[line_index][column]
            };
            let mut style = resolved_style(
                cell.fg,
                cell.bg,
                cell.flags,
                cell.underline_color(),
                content.colors,
                &self.theme,
            );
            apply_highlight(&mut style, overlay);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut style.foreground, &mut style.background);
            }
            apply_search_mark(
                &mut style,
                search_marks.get(line_index).map_or(0, |row| row[column]),
                &self.theme,
            );
            if selection.is_some_and(|range| {
                range.contains_cell(&indexed, content.cursor.point, content.cursor.shape)
            }) {
                style.background = self.theme.selection;
            }

            let text = cell_text(cell);
            let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            if previous_line != line_index {
                previous_line = line_index;
                previous_hyperlink = None;
            }
            push_render_run(
                &mut lines[line_index].runs,
                column,
                text,
                width,
                style,
                cell.hyperlink(),
                &mut previous_hyperlink,
            );
        }

        TerminalSnapshot {
            lines,
            cursor: self.cursor_snapshot(
                content.display_offset,
                content.cursor.point,
                content.cursor.shape,
            ),
            columns: self.size.columns,
            display_offset: content.display_offset,
            mode: content.mode,
            highlights,
        }
    }

    /// The cursor as the viewport shows it, absent when its line is off screen.
    fn cursor_snapshot(
        &self,
        display_offset: usize,
        point: Point,
        shape: CursorShape,
    ) -> Option<CursorSnapshot> {
        let blinking = self.term.cursor_style().blinking;
        point_to_viewport(display_offset, point)
            .filter(|viewport| viewport.line < self.size.lines)
            .map(|viewport| CursorSnapshot {
                column: viewport.column.0,
                line: viewport.line,
                shape,
                blinking,
            })
    }

    /// Per-cell search marks for the viewport. Empty when no search has matches.
    fn visible_search_marks(&mut self) -> Vec<Vec<u8>> {
        self.refresh_search();
        let Some(search) = self
            .search
            .as_ref()
            .filter(|search| !search.matches.is_empty())
        else {
            return Vec::new();
        };
        let offset = i32::try_from(self.display_offset()).unwrap_or(i32::MAX);
        let mut marks = vec![vec![0_u8; self.size.columns]; self.size.lines];
        for (index, found) in search.matches.iter().enumerate() {
            let mark = if search.current == Some(index) {
                SEARCH_CURRENT
            } else {
                SEARCH_MATCH
            };
            for logical_line in found.start.line..=found.end.line {
                let Some(viewport_line) = logical_line.checked_add(offset) else {
                    continue;
                };
                let Ok(viewport_line) = usize::try_from(viewport_line) else {
                    continue;
                };
                let Some(row) = marks.get_mut(viewport_line) else {
                    continue;
                };
                let first = if logical_line == found.start.line {
                    found.start.column
                } else {
                    0
                };
                let last = if logical_line == found.end.line {
                    found.end.column
                } else {
                    self.size.columns - 1
                };
                for cell in row.iter_mut().take(last + 1).skip(first) {
                    *cell = mark;
                }
            }
        }
        marks
    }

    fn visible_highlights(&mut self) -> (Vec<Vec<HighlightStyle>>, Vec<HighlightSpan>) {
        if self.highlight_rules.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let columns = self.size.columns;
        let offset = i32::try_from(self.display_offset()).unwrap_or(i32::MAX);
        let top = Line(-offset);
        let last_line = i32::try_from(self.size.lines - 1).unwrap_or(i32::MAX);
        let bottom = Line(last_line - offset);
        let start = Point::new(top, Column(0));
        let end = Point::new(bottom, self.term.grid().last_column());
        // Rules are kept most important first, so they take the per-line
        // budget before the ones they would hide.
        let mut counts = vec![0_usize; self.size.lines];
        let mut spans = Vec::new();
        let mut painted: Vec<(HighlightStyle, usize, usize, usize)> = Vec::new();
        for rule in &mut self.highlight_rules {
            let (style, id, name) = (rule.style, rule.id().to_owned(), rule.name().to_owned());
            let matches = RegexIter::new(start, end, Direction::Right, &self.term, &mut rule.regex);
            for found in matches {
                let first_line = found.start().line.0.max(top.0);
                let last_line = found.end().line.0.min(bottom.0);
                let Ok(first_row) = usize::try_from(first_line + offset) else {
                    continue;
                };
                if counts
                    .get(first_row)
                    .is_none_or(|count| *count >= MAX_MATCHES_PER_LINE)
                {
                    continue;
                }
                for logical_line in first_line..=last_line {
                    let Ok(viewport_line) = usize::try_from(logical_line + offset) else {
                        continue;
                    };
                    let first_column = if logical_line == found.start().line.0 {
                        found.start().column.0
                    } else {
                        0
                    };
                    let last_column = if logical_line == found.end().line.0 {
                        found.end().column.0.min(columns - 1)
                    } else {
                        columns - 1
                    };
                    if let Some(count) = counts.get_mut(viewport_line) {
                        *count += 1;
                    }
                    painted.push((style, viewport_line, first_column, last_column));
                    spans.push(HighlightSpan {
                        line: viewport_line,
                        start: first_column,
                        end: last_column,
                        rule_id: id.clone(),
                        rule_name: name.clone(),
                    });
                }
            }
        }
        // The most important rule paints last, so its attributes win.
        let mut overlays = vec![vec![HighlightStyle::default(); columns]; self.size.lines];
        for (style, line, first, last) in painted.into_iter().rev() {
            for cell in overlays[line].iter_mut().take(last + 1).skip(first) {
                cell.overlay(style);
            }
        }
        (overlays, spans)
    }
}

fn push_render_run(
    runs: &mut Vec<RenderRun>,
    column: usize,
    text: String,
    width: usize,
    style: CellStyle,
    hyperlink: Option<Hyperlink>,
    previous_hyperlink: &mut Option<Hyperlink>,
) {
    let hyperlink_uri = hyperlink.as_ref().map(|link| link.uri().to_owned());
    match runs.last_mut() {
        Some(run)
            if run.style == style
                && run.hyperlink == hyperlink_uri
                && *previous_hyperlink == hyperlink
                && !run.style.wide
                && !style.wide
                && run.column + run.columns == column =>
        {
            run.text.push_str(&text);
            run.columns += width;
        }
        _ => runs.push(RenderRun {
            column,
            text,
            columns: width,
            style,
            hyperlink: hyperlink_uri,
        }),
    }
    *previous_hyperlink = hyperlink;
}

/// Search mark for a cell inside a match.
const SEARCH_MATCH: u8 = 1;
/// Search mark for a cell inside the current match.
const SEARCH_CURRENT: u8 = 2;

/// Recolour a cell inside a search match: matches swap colours, the current match
/// takes the cursor colours.
fn apply_search_mark(style: &mut CellStyle, mark: u8, theme: &TerminalTheme) {
    match mark {
        SEARCH_MATCH => std::mem::swap(&mut style.foreground, &mut style.background),
        SEARCH_CURRENT => {
            style.background = theme.cursor;
            style.foreground = theme.cursor_accent;
        }
        _ => {}
    }
}

/// The glyph text of one cell: a space for hidden or empty cells, with combining marks.
fn cell_text(cell: &alacritty_terminal::term::cell::Cell) -> String {
    let hidden = cell.flags.contains(Flags::HIDDEN);
    let mut text = String::new();
    text.push(if hidden || cell.c == '\0' {
        ' '
    } else {
        cell.c
    });
    if !hidden {
        for character in cell.zerowidth().into_iter().flatten() {
            text.push(*character);
        }
    }
    text
}

/// Escape regex metacharacters so a query matches as literal text.
fn escape_literal(query: &str, out: &mut String) {
    for character in query.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(character) {
            out.push('\\');
        }
        out.push(character);
    }
}

fn absolute_search_match(found: SearchMatch, history_size: usize) -> (i64, usize, i64, usize) {
    let absolute_line = |line| {
        i64::try_from(history_size)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(line))
    };
    (
        absolute_line(found.start.line),
        found.start.column,
        absolute_line(found.end.line),
        found.end.column,
    )
}

fn to_side(side: SelectionSide) -> Side {
    match side {
        SelectionSide::Left => Side::Left,
        SelectionSide::Right => Side::Right,
    }
}

fn to_point(point: GridPoint) -> Point {
    Point::new(Line(point.line), Column(point.column))
}

fn from_point(point: Point) -> GridPoint {
    GridPoint {
        line: point.line.0,
        column: point.column.0,
    }
}

/// `over` laid on `under` with `alpha` out of 255.
fn blend(under: Rgb, over: Rgb, alpha: u8) -> Rgb {
    let mix = |under: u8, over: u8| {
        let alpha = u16::from(alpha);
        let mixed = (u16::from(over) * alpha + u16::from(under) * (255 - alpha) + 127) / 255;
        u8::try_from(mixed).unwrap_or(u8::MAX)
    };
    Rgb {
        r: mix(under.r, over.r),
        g: mix(under.g, over.g),
        b: mix(under.b, over.b),
    }
}

/// The least contrast a rule's colour keeps against the cell it paints on (WCAG
/// non-text contrast).
const MIN_HIGHLIGHT_CONTRAST: f64 = 3.0;

fn linear(channel: u8) -> f64 {
    let value = f64::from(channel) / 255.;
    if value <= 0.039_28 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(colour: Rgb) -> f64 {
    0.2126 * linear(colour.r) + 0.7152 * linear(colour.g) + 0.0722 * linear(colour.b)
}

fn contrast(first: Rgb, second: Rgb) -> f64 {
    let (first, second) = (luminance(first), luminance(second));
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

/// `colour`, or the nearest shade of it toward black (on a light `background`)
/// or white (on a dark one) that reads on `background`.
fn readable_on(colour: Rgb, background: Rgb) -> Rgb {
    if contrast(colour, background) >= MIN_HIGHLIGHT_CONTRAST {
        return colour;
    }
    let toward = if luminance(background) > 0.179 {
        Rgb { r: 0, g: 0, b: 0 }
    } else {
        Rgb {
            r: 255,
            g: 255,
            b: 255,
        }
    };
    (1..=u8::MAX)
        .map(|alpha| blend(colour, toward, alpha))
        .find(|shade| contrast(*shade, background) >= MIN_HIGHLIGHT_CONTRAST)
        .unwrap_or(toward)
}

fn apply_highlight(style: &mut CellStyle, overlay: HighlightStyle) {
    if let Some(background) = overlay.background {
        style.background = match overlay.background_tint {
            Some(tint) => blend(style.background, background, tint),
            None => background,
        };
    }
    if let Some(foreground) = overlay.foreground {
        // A rule is written once for every theme: a colour that suits a dark
        // background (a pale yellow) is darkened on a light one, and the other way round.
        style.foreground = readable_on(foreground, style.background);
    }
    if let Some(bold) = overlay.bold {
        style.bold = bold;
    }
    if let Some(italic) = overlay.italic {
        style.italic = italic;
    }
    if let Some(underline) = overlay.underline {
        style.underline = if underline {
            UnderlineStyle::Single
        } else {
            UnderlineStyle::None
        };
    }
}

fn resolved_style(
    foreground: Color,
    background: Color,
    flags: Flags,
    underline_color: Option<Color>,
    colors: &Colors,
    theme: &TerminalTheme,
) -> CellStyle {
    let underline = if flags.contains(Flags::DOUBLE_UNDERLINE) {
        UnderlineStyle::Double
    } else if flags.contains(Flags::UNDERCURL) {
        UnderlineStyle::Curly
    } else if flags.contains(Flags::DOTTED_UNDERLINE) {
        UnderlineStyle::Dotted
    } else if flags.contains(Flags::DASHED_UNDERLINE) {
        UnderlineStyle::Dashed
    } else if flags.contains(Flags::UNDERLINE) {
        UnderlineStyle::Single
    } else {
        UnderlineStyle::None
    };
    let dim = flags.contains(Flags::DIM);
    let mut resolved_foreground = resolve_color(foreground, colors, theme);
    if dim {
        resolved_foreground = dim_color(resolved_foreground);
    }
    CellStyle {
        foreground: resolved_foreground,
        background: resolve_color(background, colors, theme),
        underline_color: underline_color.map(|color| resolve_color(color, colors, theme)),
        bold: flags.contains(Flags::BOLD),
        dim,
        italic: flags.contains(Flags::ITALIC),
        hidden: flags.contains(Flags::HIDDEN),
        strikeout: flags.contains(Flags::STRIKEOUT),
        underline,
        wide: flags.contains(Flags::WIDE_CHAR),
    }
}

fn resolve_color(color: Color, colors: &Colors, theme: &TerminalTheme) -> Rgb {
    match color {
        Color::Spec(color) => color,
        Color::Indexed(index) => {
            colors[index as usize].unwrap_or_else(|| indexed_color(index, theme))
        }
        Color::Named(named) => colors[named].unwrap_or_else(|| named_color(named, theme)),
    }
}

fn indexed_color(index: u8, theme: &TerminalTheme) -> Rgb {
    match index {
        0..=15 => theme.palette[index as usize],
        16..=231 => {
            let index = index - 16;
            let component = |value: u8| if value == 0 { 0 } else { 55 + value * 40 };
            Rgb {
                r: component(index / 36),
                g: component((index % 36) / 6),
                b: component(index % 6),
            }
        }
        232..=255 => {
            let value = 8 + (index - 232) * 10;
            Rgb {
                r: value,
                g: value,
                b: value,
            }
        }
    }
}

fn dim_color(color: Rgb) -> Rgb {
    let channel = |value| u8::try_from(u16::from(value) * 2 / 3).unwrap_or(u8::MAX);
    Rgb {
        r: channel(color.r),
        g: channel(color.g),
        b: channel(color.b),
    }
}

fn named_color(named: NamedColor, theme: &TerminalTheme) -> Rgb {
    match named {
        NamedColor::Black
        | NamedColor::Red
        | NamedColor::Green
        | NamedColor::Yellow
        | NamedColor::Blue
        | NamedColor::Magenta
        | NamedColor::Cyan
        | NamedColor::White
        | NamedColor::BrightBlack
        | NamedColor::BrightRed
        | NamedColor::BrightGreen
        | NamedColor::BrightYellow
        | NamedColor::BrightBlue
        | NamedColor::BrightMagenta
        | NamedColor::BrightCyan
        | NamedColor::BrightWhite => theme.palette[named as usize],
        NamedColor::Foreground | NamedColor::BrightForeground => theme.foreground,
        NamedColor::DimForeground => dim_color(theme.foreground),
        NamedColor::Background => theme.background,
        NamedColor::Cursor => theme.cursor,
        NamedColor::DimBlack
        | NamedColor::DimRed
        | NamedColor::DimGreen
        | NamedColor::DimYellow
        | NamedColor::DimBlue
        | NamedColor::DimMagenta
        | NamedColor::DimCyan
        | NamedColor::DimWhite => {
            dim_color(theme.palette[named as usize - NamedColor::DimBlack as usize])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_working_directory_is_taken_once_per_change() {
        let mut terminal = TerminalModel::new(80, 24, 100);
        assert_eq!(terminal.take_working_directory(), None);
        terminal.feed(b"\x1b]7;file://mac/Users/me\x07$ ");
        assert_eq!(terminal.working_directory(), Some("file://mac/Users/me"));
        assert_eq!(
            terminal.take_working_directory().as_deref(),
            Some("file://mac/Users/me")
        );
        assert_eq!(terminal.take_working_directory(), None);
        // The same directory again is no change; the report draws nothing.
        terminal.feed(b"\x1b]7;file://mac/Users/me\x07");
        assert_eq!(terminal.take_working_directory(), None);
        assert!(!terminal.snapshot().plain_text().contains("file://"));
        terminal.feed(b"\x1b]7;file://mac/tmp\x1b\\");
        assert_eq!(
            terminal.take_working_directory().as_deref(),
            Some("file://mac/tmp")
        );
    }

    #[test]
    fn no_highlight_rules_allocate_no_overlay_grid() {
        let mut terminal = TerminalModel::new(80, 24, 100);
        let (overlays, spans) = terminal.visible_highlights();
        assert!(overlays.is_empty() && spans.is_empty());
    }

    #[test]
    fn event_queue_is_capped_and_drops_oldest_wakeups_first() {
        let queue = EventQueue::default();
        queue.send_event(Event::PtyWrite("first".to_owned()));
        for _ in 0..1100 {
            queue.send_event(Event::Wakeup);
            assert!(queue.lock().len() <= EVENT_QUEUE_CAPACITY);
        }
        queue.send_event(Event::PtyWrite("last".to_owned()));

        let events = queue.lock();
        assert_eq!(events.len(), EVENT_QUEUE_CAPACITY);
        let writes = events
            .iter()
            .filter_map(|event| match event {
                Event::PtyWrite(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(writes, "firstlast");
    }

    #[test]
    fn named_dim_colors_use_two_thirds_channel_scaling() {
        let theme = TerminalTheme::default();
        assert_eq!(
            named_color(NamedColor::DimRed, &theme),
            Rgb {
                r: 136,
                g: 32,
                b: 32,
            }
        );
        assert_eq!(
            named_color(NamedColor::DimForeground, &theme),
            Rgb {
                r: 136,
                g: 136,
                b: 136,
            }
        );
    }

    #[test]
    fn query_color_resolves_theme_indices_and_program_overrides() {
        let mut terminal = TerminalModel::new(20, 4, 100);
        let theme = terminal.theme().clone();
        assert_eq!(terminal.query_color(0), Some(theme.palette[0]));
        assert_eq!(terminal.query_color(256), Some(theme.foreground));
        assert_eq!(terminal.query_color(257), Some(theme.background));
        assert_eq!(terminal.query_color(258), Some(theme.cursor));
        assert_eq!(terminal.query_color(269), None);

        terminal.feed(b"\x1b]10;#010203\x1b\\");
        assert_eq!(terminal.query_color(256), Some(Rgb { r: 1, g: 2, b: 3 }));
    }
}
