//! Terminal emulation, owned render snapshots, selection, search, and input policy.

#![forbid(unsafe_code)]

pub mod command_line;
pub mod flavour;
pub mod generator;
pub mod guard;
pub mod highlight;
pub mod hostname;
pub mod input;
pub mod links;
pub mod local_shell;
pub mod model;
mod osc7;
pub mod paste;
pub mod safety;
pub mod theme;
pub mod tokens;

pub use alacritty_terminal::event::{Event as TerminalEvent, WindowSize};
pub use alacritty_terminal::sync::FairMutex;
pub use alacritty_terminal::term::{ClipboardType, TermMode};
pub use alacritty_terminal::tty::{ChildEvent, Options as LocalShellOptions, Shell};
pub use alacritty_terminal::vte::ansi::{
    Attr, Color, CursorShape, Handler, NamedColor, Processor, Rgb,
};
pub use flavour::CliFlavour;
pub use generator::OutputGenerator;
pub use highlight::{
    HighlightRule, HighlightSpan, HighlightStyle, MAX_MATCHES_PER_LINE, PatternError, PatternMode,
    TextMatch, escape_literal, matches_in_text,
};
pub use input::{paste_line_count, paste_needs_review};
pub use links::{Extent, Link, is_openable};
pub use model::{
    CellStyle, CursorSnapshot, Damage, GridPoint, LineDamage, Osc52Policy, RenderRun, Scroll,
    SearchMatch, SearchOptions, SearchStatus, SelectionSide, SnapshotLine, TerminalModel,
    TerminalSize, TerminalSnapshot, UnderlineStyle,
};
pub use paste::{PasteStep, apply_steps};
pub use theme::{TerminalTheme, rgb};
pub use tokens::{Matcher, Matchers, Token, TokenKind};
