//! The icon set and the one [`Icon`] widget that draws it (`docs/06` §10).
//!
//! Every icon is a 16 × 16 stroke SVG authored in `crates/nsn-ui/assets/icons`
//! in the style of the design concepts' inline icons: 1.4 to 1.6 px round
//! strokes, no fill. The files are compiled into the binary and served to GPUI
//! by [`Assets`], which the application installs with
//! `Application::with_assets`. GPUI draws an SVG as a mask in one colour, so an
//! icon takes the colour of the text beside it, or a state colour.
//!
//! No control draws a Unicode glyph as an icon: a button takes an [`IconName`],
//! and the source-scan test in `tests/components.rs` rejects glyph literals in
//! feature code.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, IntoElement, Pixels, SharedString, Window, prelude::*, px, svg};

/// One icon of the set.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub enum IconName {
    /// New tab.
    Plus,
    /// Find in the scrollback.
    Search,
    /// Session details.
    Info,
    /// Show or hide the sidebar.
    Sidebar,
    /// The Split menu.
    Split,
    /// Clipboard history.
    History,
    /// Snippets.
    Snippets,
    /// Close a tab, a bar, a popover or a window.
    Close,
    /// A closed folder; a picker's list.
    ChevronDown,
    /// Previous match.
    ChevronUp,
    /// A collapsed folder.
    ChevronRight,
    /// Host key; a credential profile.
    Key,
    /// A locked vault.
    Lock,
    /// Unlock the vault.
    Unlock,
    /// Copy.
    Copy,
    /// Paste.
    Paste,
    /// Connected.
    Ok,
    /// Waiting for the user; ended.
    Warning,
    /// Failed.
    Error,
    /// Closed.
    Closed,
    /// Connecting.
    Busy,
    /// Waiting for an answer.
    Question,
    /// A saved session with no open tab.
    Idle,
    /// Minimize the window.
    Minimize,
    /// Maximize the window.
    Maximize,
    /// The application menu (GNOME).
    Menu,
    /// The overflow menu.
    More,
    /// Reconnect.
    Reconnect,
    /// Quick connect.
    QuickConnect,
    /// New saved session.
    NewSession,
    /// Full screen.
    FullScreen,
    /// A checked checkbox.
    Check,
    /// Match case.
    MatchCase,
    /// Regular expression.
    Regex,
    /// The command palette.
    Command,
    /// Settings; the General settings section.
    Settings,
    /// The Terminal settings section.
    Terminal,
    /// The Appearance settings section.
    Appearance,
    /// The Keyboard settings section.
    Keyboard,
    /// The Trusted hosts settings section.
    Shield,
    /// Reset a setting to its default.
    Reset,
    /// A session that is not a favourite.
    Star,
    /// A favourite session.
    StarFilled,
    /// Change the sort order.
    Sort,
    /// Read the list again.
    Refresh,
    /// Connect a session.
    Connect,
    /// A folder.
    Folder,
    /// A file.
    File,
    /// Send files to the remote side.
    Upload,
    /// Fetch a file from the remote side.
    Download,
    /// Go to the folder that holds this one.
    ParentFolder,
    /// Show or hide hidden files.
    Eye,
    /// Make a new folder.
    FolderPlus,
    /// Play back a recording.
    Play,
    /// Pause a recording.
    Pause,
    /// Stop a recording or its playback.
    Stop,
    /// A recording is on.
    Record,
    /// Multi-send is on for a tab.
    Link,
    /// The AI settings; a provider.
    Sparkle,
}

macro_rules! icon_files {
    ($($name:ident => $file:literal),* $(,)?) => {
        impl IconName {
            /// Every icon, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$name),*];

            /// The asset path GPUI loads the icon from.
            #[must_use]
            pub const fn path(self) -> &'static str {
                match self {
                    $(Self::$name => concat!("icons/", $file, ".svg")),*
                }
            }

            /// The icon's SVG source.
            #[must_use]
            pub const fn svg(self) -> &'static [u8] {
                match self {
                    $(Self::$name => include_bytes!(concat!("../../assets/icons/", $file, ".svg"))),*
                }
            }
        }
    };
}

icon_files! {
    Plus => "plus",
    Search => "search",
    Info => "info",
    Sidebar => "sidebar",
    Split => "split",
    History => "history",
    Snippets => "snippets",
    Close => "close",
    ChevronDown => "chevron-down",
    ChevronUp => "chevron-up",
    ChevronRight => "chevron-right",
    Key => "key",
    Lock => "lock",
    Unlock => "unlock",
    Copy => "copy",
    Paste => "paste",
    Ok => "ok",
    Warning => "warning",
    Error => "error",
    Closed => "closed",
    Busy => "busy",
    Question => "question",
    Idle => "idle",
    Minimize => "minimize",
    Maximize => "maximize",
    Menu => "menu",
    More => "more",
    Reconnect => "reconnect",
    QuickConnect => "quick-connect",
    NewSession => "new-session",
    FullScreen => "fullscreen",
    Check => "check",
    MatchCase => "match-case",
    Regex => "regex",
    Command => "command",
    Settings => "settings",
    Terminal => "terminal",
    Appearance => "appearance",
    Keyboard => "keyboard",
    Shield => "shield",
    Reset => "reset",
    Star => "star",
    StarFilled => "star-filled",
    Sort => "sort",
    Refresh => "refresh",
    Connect => "connect",
    Folder => "folder",
    File => "file",
    Upload => "upload",
    Download => "download",
    ParentFolder => "parent-folder",
    Eye => "eye",
    FolderPlus => "folder-plus",
    Play => "play",
    Pause => "pause",
    Stop => "stop",
    Record => "record",
    Link => "link",
    Sparkle => "sparkle",
}

/// The application's assets: the icon set, compiled in.
///
/// Install it with `Application::with_assets(Assets)` before the first window
/// opens; without it GPUI finds no icon and draws nothing in its place.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(IconName::ALL
            .iter()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Borrowed(icon.svg())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(IconName::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|asset| asset.starts_with(path))
            .map(SharedString::new_static)
            .collect())
    }
}

/// One icon at a size, in a colour. It is decorative: the control that holds
/// it carries the accessible name.
#[derive(IntoElement)]
pub struct Icon {
    name: IconName,
    size: Pixels,
    color: Hsla,
}

impl Icon {
    /// `name` at `size` logical pixels square, drawn in `color`.
    #[must_use]
    pub fn new(name: IconName, size: Pixels, color: Hsla) -> Self {
        Self { name, size, color }
    }

    /// `name` at `size`, in a token colour: for chrome that may not pick
    /// colours of its own, such as a state icon in the shell.
    #[must_use]
    pub fn token(name: IconName, size: Pixels, color: crate::tokens::Color) -> Self {
        Self::new(name, size, super::gpui_color(color))
    }
}

impl RenderOnce for Icon {
    fn render(self, _window: &mut Window, _cx: &mut gpui::App) -> impl IntoElement {
        svg()
            .path(self.name.path())
            .flex_none()
            .size(self.size)
            .text_color(self.color)
    }
}

/// The side of an icon drawn in text of `text_size` points: a little larger
/// than the text, as the concepts draw them.
#[must_use]
pub fn icon_size(text_size: u16) -> Pixels {
    px(f32::from(text_size) + 2.)
}
