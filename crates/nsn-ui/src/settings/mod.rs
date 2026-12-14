//! The settings registry: one declaration per setting (`docs/10` M1.5-T7).
//!
//! Every setting the application keeps is declared here once, with its key,
//! its kind, its default, its section and group, its label and help, its
//! search keywords and whether a saved session can override it. Storage
//! ([`Settings`]), live application (the typed views such as
//! [`TerminalSettings`](crate::terminal_settings::TerminalSettings)), the
//! settings window and its search all read these declarations, so a setting
//! cannot exist in one place and be missing from another.
//!
//! The keyboard shortcuts are declarations too: one per rebindable action and
//! skin, generated from the action table (`keyboard.<skin>.<action>`).
//!
//! Later milestones add sections and declarations here (jump hosts, tunnels,
//! highlighting, enrichment, recordings, logs and mapped keys in M2; AI in
//! M3; controllers in M5), with the kinds they need (a colour, a path).

mod ai;
mod enrichment;
mod model;
mod theme;
mod values;
mod window;

use gpui::SharedString;

pub use ai::{ALLOWLIST_GROUP, OPTIONAL_GROUP, OPTIONAL_RULES, PATTERNS_GROUP};
pub use enrichment::{EnrichSettings, matcher_key, source_key};
pub use model::{SettingsChanged, SettingsModel};
pub use theme::{CustomTheme, ThemeError};
pub use values::{AppTheme, Settings, Value};
pub use window::{
    BACKUP_NAME, CLEAR_CONFIRMATION, EXPORT_NAME, FINISH_NOTE, ImportFormat, RESET_CONFIRMATION,
    SEED_NAME, SettingsServices, SettingsWindow, SettingsWindowEvent, WIPE_CONFIRMATION,
    reveal_label,
};

use crate::skin::{ActionSet, ChromeAction, menu_plan, shortcut};
use crate::tokens::Skin;
use crate::widgets::IconName;

/// A page of the settings window.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Section {
    /// Start-up and the status line.
    General,
    /// The terminal: font, cursor, scrollback, mouse and bell.
    Terminal,
    /// The application theme and the terminal colours.
    Appearance,
    /// The keyboard shortcuts.
    Keyboard,
    /// The clipboard history.
    Clipboard,
    /// The credential profiles.
    Profiles,
    /// The dedicated SSH jump hosts.
    JumpHosts,
    /// The standalone SSH tunnels.
    Tunnels,
    /// The trusted host keys.
    TrustedHosts,
    /// The snippets.
    Snippets,
    /// The highlight rules.
    Highlighting,
    /// The recordings.
    Recordings,
    /// The session logs: their directory, format and files.
    SessionLogs,
    /// The vault.
    Security,
    /// Hover cards and detected identifiers.
    Enrichment,
    /// The assistant's providers, keys and token usage.
    AiProviders,
    /// What the assistant's requests redact.
    AiSecurity,
}

impl Section {
    /// Every section, in the order the window lists them.
    pub const ALL: [Self; 17] = [
        Self::General,
        Self::Terminal,
        Self::Appearance,
        Self::Keyboard,
        Self::Clipboard,
        Self::Profiles,
        Self::JumpHosts,
        Self::Tunnels,
        Self::TrustedHosts,
        Self::Snippets,
        Self::Highlighting,
        Self::Recordings,
        Self::SessionLogs,
        Self::Enrichment,
        Self::AiProviders,
        Self::AiSecurity,
        Self::Security,
    ];

    /// The section's name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Terminal => "Terminal",
            Self::Appearance => "Appearance",
            Self::Keyboard => "Keyboard",
            Self::Clipboard => "Clipboard",
            Self::Profiles => "Credential Profiles",
            Self::JumpHosts => "Jump Hosts",
            Self::Tunnels => "Tunnels",
            Self::TrustedHosts => "Trusted Hosts",
            Self::Snippets => "Snippets",
            Self::Highlighting => "Highlighting",
            Self::Recordings => "Recordings",
            Self::SessionLogs => "Session Logs",
            Self::Security => "Security",
            Self::Enrichment => "Enrichment",
            Self::AiProviders => "AI Providers",
            Self::AiSecurity => "AI Data Security",
        }
    }

    /// A stable name for element ids and the settings window's navigation.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Terminal => "terminal",
            Self::Appearance => "appearance",
            Self::Keyboard => "keyboard",
            Self::Clipboard => "clipboard",
            Self::Profiles => "profiles",
            Self::JumpHosts => "jump-hosts",
            Self::Tunnels => "tunnels",
            Self::TrustedHosts => "trusted-hosts",
            Self::Snippets => "snippets",
            Self::Highlighting => "highlighting",
            Self::Recordings => "recordings",
            Self::SessionLogs => "session-logs",
            Self::Security => "security",
            Self::Enrichment => "enrichment",
            Self::AiProviders => "ai-providers",
            Self::AiSecurity => "ai-security",
        }
    }

    /// The section's icon in the toolbar or the navigation list.
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::General => IconName::Settings,
            Self::Terminal => IconName::Terminal,
            Self::Appearance => IconName::Appearance,
            Self::Keyboard => IconName::Keyboard,
            Self::Clipboard => IconName::Paste,
            Self::Profiles => IconName::Key,
            Self::JumpHosts => IconName::Connect,
            Self::Tunnels => IconName::Split,
            Self::Snippets => IconName::Snippets,
            Self::Highlighting => IconName::Regex,
            Self::Recordings => IconName::Record,
            Self::SessionLogs => IconName::File,
            Self::TrustedHosts | Self::AiSecurity => IconName::Shield,
            Self::Security => IconName::Lock,
            Self::Enrichment => IconName::Info,
            Self::AiProviders => IconName::Sparkle,
        }
    }

    /// Words that find the section in a search, besides its name.
    #[must_use]
    pub const fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::General => &["startup", "restore"],
            Self::Terminal => &["font", "cursor", "scrollback", "mouse", "bell"],
            Self::Appearance => &["theme", "colour", "color", "dark", "light"],
            Self::Keyboard => &["shortcut", "chord", "keybinding", "keys"],
            Self::Clipboard => &["copy", "paste", "history", "clips"],
            Self::Profiles => &[
                "credential",
                "password",
                "key",
                "certificate",
                "login",
                "user",
            ],
            Self::JumpHosts => &["jump", "bastion", "proxy", "hop", "ssh"],
            Self::Tunnels => &["tunnel", "forward", "socks", "socks5", "port", "ssh"],
            Self::TrustedHosts => &["host key", "fingerprint", "known hosts", "ssh", "unpin"],
            Self::Snippets => &["command", "text", "insert"],
            Self::Highlighting => &[
                "keyword",
                "colour",
                "color",
                "rule",
                "preset",
                "regex",
                "securecrt",
            ],
            Self::Recordings => &[
                "record",
                "recording",
                "cast",
                "asciicast",
                "playback",
                "play",
            ],
            Self::SessionLogs => &[
                "log",
                "logging",
                "session log",
                "transcript",
                "text",
                "html",
            ],
            Self::Security => &["vault", "master password", "lock", "remember", "idle"],
            Self::Enrichment => &["hover", "lookup", "dns", "oui", "asn", "detect", "popup"],
            Self::AiProviders => &[
                "assistant",
                "ai",
                "model",
                "api key",
                "anthropic",
                "openai",
                "ollama",
                "openrouter",
                "litellm",
                "tokens",
                "certificate",
            ],
            Self::AiSecurity => &[
                "assistant",
                "ai",
                "sanitize",
                "redact",
                "privacy",
                "allowlist",
                "patterns",
            ],
        }
    }

    /// The section a [`Section::id`] names.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.id() == id)
    }
}

/// Which services the settings window has, which decides which sections it
/// lists. The palette lists exactly the pages and rows the window shows.
#[allow(clippy::struct_excessive_bools)] // one flag per optional service
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Served {
    /// The catalogue: credential profiles and jump hosts.
    pub sessions: bool,
    /// Standalone tunnels.
    pub tunnels: bool,
    /// Trusted host keys.
    pub host_keys: bool,
    /// Snippets.
    pub snippets: bool,
    /// Highlight rules.
    pub highlights: bool,
    /// Recordings.
    pub recordings: bool,
    /// Session logs.
    pub session_logs: bool,
    /// The vault.
    pub vault: bool,
    /// Hover enrichment.
    pub enrichment: bool,
    /// The assistant's provider settings.
    pub ai: bool,
    /// The clipboard history.
    pub clips: bool,
    /// Paste presets.
    pub paste_presets: bool,
}

impl Served {
    /// Whether the window lists `section`.
    #[must_use]
    pub const fn serves(self, section: Section) -> bool {
        match section {
            Section::Profiles | Section::JumpHosts => self.sessions,
            Section::Tunnels => self.tunnels,
            Section::TrustedHosts => self.host_keys,
            Section::Snippets => self.snippets,
            Section::Highlighting => self.highlights,
            Section::Recordings => self.recordings,
            Section::SessionLogs => self.session_logs,
            Section::Security => self.vault,
            Section::Enrichment => self.enrichment,
            Section::AiProviders | Section::AiSecurity => self.ai,
            Section::Clipboard => self.clips || self.paste_presets,
            Section::General | Section::Terminal | Section::Appearance | Section::Keyboard => true,
        }
    }
}

/// Where the settings window opens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SettingsTarget {
    /// A page, with no search.
    Section(Section),
    /// The row of this setting key, found by searching for it.
    Setting(String),
    /// Trusted Hosts, narrowed to this host.
    TrustedHost(String),
}

/// One of a choice setting's values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Choice {
    /// What is stored.
    pub value: &'static str,
    /// What the picker shows.
    pub label: &'static str,
}

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

/// What a setting holds, which decides its control and how a stored value is read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// On or off: a checkbox on macOS, a switch on Windows and GNOME.
    Bool,
    /// A whole number in `min..=max`: a text field.
    Int {
        /// The smallest value.
        min: i64,
        /// The largest value.
        max: i64,
    },
    /// A percentage from `min` to `max` in steps of `step`, or `auto` for the
    /// skin's own value: a slider with a **Match desktop** switch above it.
    /// Stored as the whole percent, or `auto`.
    Percent {
        /// The smallest percentage.
        min: i64,
        /// The largest percentage.
        max: i64,
        /// What one slider step moves.
        step: i64,
    },
    /// One of a fixed list: a picker.
    Choice(&'static [Choice]),
    /// Any text, or empty: a text field. An API token or other secret-like
    /// value lives here, stored as typed.
    Text,
    /// A service's base URL, or empty for unconfigured: a text field that
    /// refuses anything that is not `http://` or `https://`.
    Url,
    /// A monospace font family, or the skin's own (empty): a picker of the
    /// installed families.
    FontFamily,
    /// Any installed font family for the interface, or the skin's own (empty):
    /// a picker of every installed family.
    UiFont,
    /// Hostname strip patterns: regular expressions, one per line, applied in
    /// order. A multi-line editor and a live test, on the Appearance page.
    StripPatterns,
    /// A terminal colour theme: empty (match the application), a built-in
    /// theme's id or `custom`.
    TerminalTheme,
    /// A custom terminal theme as JSON (see [`CustomTheme`]), or empty.
    ThemeJson,
    /// The chord of an action, in GPUI's syntax, or empty for none.
    Chord(ChromeAction),
    /// A colour as `#rrggbb` or `#rrggbbaa`, or empty for none: a swatch and a
    /// palette popover.
    Colour,
    /// A directory path: a text field with a **Choose…** button that opens the
    /// system's folder picker.
    Path,
    /// Several lines of text, one entry per line; blank lines are dropped: a
    /// multi-line editor.
    Lines,
    /// The sanitizer's custom patterns as JSON, or empty: edited by the Data
    /// security page's own list, not by a field.
    CustomPatterns,
}

/// Where a setting's value applies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    /// Everywhere.
    Global,
    /// Everywhere, except in a tab opened from a saved session that sets its own.
    SessionOverrides,
}

/// One setting's declaration.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    /// The `settings` table key.
    pub key: SharedString,
    /// What it holds.
    pub kind: Kind,
    /// Its value when nothing (or nothing readable) is stored.
    pub default: Value,
    /// The page it is on.
    pub section: Section,
    /// The group on that page.
    pub group: &'static str,
    /// Its title.
    pub label: SharedString,
    /// A sentence under the title.
    pub help: SharedString,
    /// Words that find it in a search, besides its label and help.
    pub keywords: &'static [&'static str],
    /// Whether a saved session can override it.
    pub scope: Scope,
}

impl Setting {
    /// Whether every word of `query` is in the label, the help, the
    /// keywords, the group or the section's name, ignoring case.
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        let haystack = format!(
            "{} {} {} {} {}",
            self.label,
            self.help,
            self.keywords.join(" "),
            self.group,
            self.section.label()
        )
        .to_lowercase();
        let words = query.split_whitespace().collect::<Vec<_>>();
        !words.is_empty()
            && words
                .iter()
                .all(|word| haystack.contains(&word.to_lowercase()))
    }
}

/// The keys of the settings that code reads by name.
pub mod keys {
    /// Open the windows of the last run at start.
    pub const RESTORE_WINDOWS: &str = "general.restore_windows";
    /// Show the command palette button in the status line.
    pub const PALETTE_BUTTON: &str = "general.palette_button";
    /// Show the status line at all.
    pub const STATUS_BAR: &str = "general.status_bar";
    /// Show the connection's state in the status line.
    pub const STATUS_CONNECTION: &str = "general.status_connection";
    /// Show the active session's name in the status line.
    pub const STATUS_SESSION: &str = "general.status_session";
    /// Show the Settings button in the status line.
    pub const STATUS_SETTINGS_BUTTON: &str = "general.status_settings_button";
    /// Show chord hints in the status line.
    pub const STATUS_SHORTCUTS: &str = "general.status_shortcuts";
    /// How large the interface's text is: `small`, `default` or `large`.
    pub const TEXT_SIZE: &str = "appearance.text_size";
    /// The interface font family; empty is the skin's.
    pub const UI_FONT: &str = "appearance.ui_font";
    /// Whether hostnames are shown with their strip patterns applied.
    pub const HOSTNAME_STRIP: &str = "hostname.strip_enabled";
    /// The hostname strip patterns, one per line.
    pub const HOSTNAME_PATTERNS: &str = "hostname.strip_patterns";
    /// How wide the sidebar is, in logical pixels; `0` is the skin's own width.
    pub const SIDEBAR_WIDTH: &str = "sidebar.width";
    /// How the sidebar orders its sessions: `manual`, `name` or `recent`.
    pub const SIDEBAR_SORT: &str = "sidebar.sort";
    /// The terminal font family; empty is the skin's.
    pub const FONT_FAMILY: &str = "terminal.font_family";
    /// The terminal font size in logical pixels.
    pub const FONT_SIZE: &str = "terminal.font_size";
    /// The terminal font weight: `normal` or `bold`.
    pub const FONT_WEIGHT: &str = "terminal.font_weight";
    /// The cursor's shape: `block`, `bar` or `underline`.
    pub const CURSOR_STYLE: &str = "terminal.cursor_style";
    /// Whether the cursor blinks.
    pub const CURSOR_BLINK: &str = "terminal.cursor_blink";
    /// Scrollback lines of a tab that is not a saved session.
    pub const SCROLLBACK: &str = "terminal.scrollback";
    /// Copy the selection when the mouse button is released.
    pub const COPY_ON_SELECT: &str = "terminal.copy_on_select";
    /// Middle-click pastes.
    pub const MIDDLE_CLICK_PASTE: &str = "terminal.middle_click_paste";
    /// What a right-click does: `menu` or `paste`.
    pub const RIGHT_CLICK: &str = "terminal.right_click";
    /// What the bell does: `visual` or `none`.
    pub const BELL: &str = "terminal.bell";
    /// The application theme: `system`, `light` or `dark`.
    pub const APP_THEME: &str = "appearance.theme";
    /// The window layout's skin: `auto`, `macos`, `windows` or `gnome`.
    pub const APP_SKIN: &str = "appearance.skin";
    /// Whether the window material shows through the chrome: translucent panels.
    pub const TRANSLUCENT_PANELS: &str = "appearance.translucent_panels";
    /// How opaque the window material is, in percent, or `auto` to match the
    /// desktop.
    pub const WINDOW_OPACITY: &str = "appearance.window_opacity";
    /// Whether the sidebar stays hidden and shows over the content when the
    /// pointer touches the window's left edge.
    pub const SIDEBAR_AUTO_HIDE: &str = "appearance.sidebar_auto_hide";
    /// The terminal colour theme of tabs that name none.
    pub const TERMINAL_THEME: &str = "terminal.theme";
    /// The custom terminal theme, as JSON.
    pub const CUSTOM_THEME: &str = "terminal.custom_theme";
    /// Unpinned clips kept at most (read by the backend's clipboard history).
    pub const CLIPS_MAX_COUNT: &str = "clips.max_count";
    /// Days an unpinned clip is kept (read by the backend's clipboard history).
    pub const CLIPS_MAX_AGE_DAYS: &str = "clips.max_age_days";
    /// Whether copies from a terminal are kept in the clipboard history.
    pub const CLIPS_RECORD: &str = "clips.record";
    /// Seconds of idle time before SSH sends a keepalive; `0` sends none.
    pub const SSH_KEEPALIVE: &str = "ssh.keepalive_seconds";
    /// Seconds an SSH connection may take to open.
    pub const SSH_CONNECT_TIMEOUT: &str = "ssh.connect_timeout_seconds";
    /// Minutes without input before the vault locks; `0` never.
    pub const IDLE_LOCK_MINUTES: &str = "vault.idle_lock_minutes";
    /// Warn before a dangerous command is sent (the command warning).
    pub const COMMAND_SAFETY: &str = "command_safety.enabled";
    /// Session Guard: hold a command that would cut the session's own connection.
    pub const GUARD_ENABLED: &str = "guard.enabled";
    /// What Session Guard does when it trips: `dry-run` or `enforce`.
    pub const GUARD_MODE: &str = "guard.mode";
    /// Every keyboard shortcut's key starts with this.
    pub const KEYBOARD_PREFIX: &str = "keyboard.";
    /// Colour matches of the highlight rules in terminal output.
    pub const HIGHLIGHT_ENABLED: &str = "highlight.enabled";
    /// The directory session logs are written to; empty is the data directory.
    pub const SESSION_LOGS_DIRECTORY: &str = "session_logs.directory";
    /// The format a new session log is written in: `plain`, `raw` or `html`.
    pub const SESSION_LOGS_FORMAT: &str = "session_logs.format";
    /// Whether every line of a session log starts with its timestamp.
    pub const SESSION_LOGS_TIMESTAMPS: &str = "session_logs.timestamps";
}

/// The choices of the session log format.
pub const SESSION_LOG_FORMATS: &[Choice] = &[
    choice("plain", "Plain text"),
    choice("raw", "Raw (with escape sequences)"),
    choice("html", "HTML"),
];

/// The choices of the sidebar's sort order.
pub const SIDEBAR_SORTS: &[Choice] = &[
    choice("manual", "Your order"),
    choice("name", "Name"),
    choice("recent", "Recently used"),
];
/// The narrowest and widest the sidebar can be, in logical pixels.
pub const SIDEBAR_WIDTH_RANGE: (i64, i64) = (200, 520);

/// The choices of the cursor shape.
pub const CURSOR_STYLES: &[Choice] = &[
    choice("block", "Block"),
    choice("bar", "Bar"),
    choice("underline", "Underline"),
];
/// The choices of the font weight.
pub const FONT_WEIGHTS: &[Choice] = &[choice("normal", "Normal"), choice("bold", "Bold")];
/// The choices of the right-click behaviour.
pub const RIGHT_CLICKS: &[Choice] = &[choice("menu", "Show the menu"), choice("paste", "Paste")];
/// The choices of the bell.
pub const BELLS: &[Choice] = &[
    choice("visual", "Flash the terminal"),
    choice("none", "Nothing"),
];
/// The choices of the application theme.
pub const APP_THEMES: &[Choice] = &[
    choice("system", "Match the system"),
    choice("light", "Light"),
    choice("dark", "Dark"),
];
/// The group of the hostname display settings on the Appearance page, which
/// ends with a live test.
pub const HOSTNAME_GROUP: &str = "Hostname display";

/// The choices of the interface text size, with the percentage of the skin's
/// own type sizes each gives.
pub const TEXT_SIZES: &[Choice] = &[
    choice("small", "Small"),
    choice("default", "Default"),
    choice("large", "Large"),
];

/// The percentage of the skin's type sizes that a [`TEXT_SIZES`] value gives:
/// 90 for small, 100 for default and 115 for large. Anything else is 100.
#[must_use]
pub fn text_scale_percent(size: &str) -> u16 {
    match size {
        "small" => 90,
        "large" => 115,
        _ => 100,
    }
}

/// The choices of the window layout's skin. `auto` keeps the computer's own.
pub const SKINS: &[Choice] = &[
    choice("auto", "Auto (this computer)"),
    choice("macos", "macOS"),
    choice("windows", "Windows 11"),
    choice("gnome", "GNOME"),
];
/// The choices of the idle lock, in minutes.
pub const IDLE_LOCKS: &[Choice] = &[
    choice("1", "After 1 minute"),
    choice("5", "After 5 minutes"),
    choice("15", "After 15 minutes"),
    choice("30", "After 30 minutes"),
    choice("60", "After 1 hour"),
    choice("0", "Never"),
];

/// The choices of Session Guard's mode.
pub const GUARD_MODES: &[Choice] = &[
    choice("dry-run", "Dry run: only log what would be held"),
    choice("enforce", "Enforce: hold the command and ask"),
];

/// The smallest and largest terminal font size, as zoom allows.
pub const FONT_SIZE_RANGE: (i64, i64) = (8, 32);
/// The default terminal font size, the old app's.
pub const DEFAULT_FONT_SIZE: i64 = 14;
/// The most scrollback lines a terminal keeps, as `alacritty_terminal` allows.
pub const MAX_SCROLLBACK: i64 = 100_000;
/// The default scrollback, the same as a new saved session's.
pub const DEFAULT_SCROLLBACK: i64 = 10_000;

fn text(value: &'static str) -> Value {
    Value::Text(value.to_owned())
}

/// A declaration with no keywords and global scope; the table below adds them.
fn declare(
    key: &'static str,
    kind: Kind,
    default: Value,
    (section, group): (Section, &'static str),
    label: &'static str,
    help: &'static str,
) -> Setting {
    Setting {
        key: SharedString::new_static(key),
        kind,
        default,
        section,
        group,
        label: SharedString::new_static(label),
        help: SharedString::new_static(help),
        keywords: &[],
        scope: Scope::Global,
    }
}

impl Setting {
    const fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    const fn session_overrides(mut self) -> Self {
        self.scope = Scope::SessionOverrides;
        self
    }
}

/// The settings that are not keyboard shortcuts, in the window's order.
// One table of every setting reads best as one function.
#[allow(clippy::too_many_lines)]
fn fixed_declarations() -> Vec<Setting> {
    use Section::{Appearance, Clipboard, General, Highlighting, Security, SessionLogs, Terminal};
    vec![
        declare(
            keys::RESTORE_WINDOWS,
            Kind::Bool,
            Value::Bool(true),
            (General, "Startup"),
            "Restore windows at start",
            "Open the windows and tabs of the last run, every tab disconnected.",
        )
        .keywords(&["reopen", "session", "launch"]),
        declare(
            keys::PALETTE_BUTTON,
            Kind::Bool,
            Value::Bool(true),
            (General, "Status line"),
            "Command palette button",
            "Show the button that opens the command palette in the status line.",
        )
        .keywords(&["status bar", "command"]),
        declare(
            keys::STATUS_BAR,
            Kind::Bool,
            Value::Bool(true),
            (General, "Status line"),
            "Show status bar",
            "Show the status line along the bottom of the window. Turn it off for more room; everything it shows is still in the menus.",
        )
        .keywords(&["status line", "capsule", "bottom bar", "hide"]),
        declare(
            keys::STATUS_CONNECTION,
            Kind::Bool,
            Value::Bool(true),
            (General, "Status line"),
            "Connection status",
            "Show the tab's connection state in the status line.",
        )
        .keywords(&["status bar", "connected", "state"]),
        declare(
            keys::STATUS_SESSION,
            Kind::Bool,
            Value::Bool(false),
            (General, "Status line"),
            "Active session",
            "Show the name of the active session in the status line.",
        )
        .keywords(&["status bar", "tab", "name"]),
        declare(
            keys::STATUS_SETTINGS_BUTTON,
            Kind::Bool,
            Value::Bool(true),
            (General, "Status line"),
            "Settings button",
            "Show the button that opens Settings in the status line.",
        )
        .keywords(&["status bar", "gear", "preferences"]),
        declare(
            keys::STATUS_SHORTCUTS,
            Kind::Bool,
            Value::Bool(false),
            (General, "Status line"),
            "Show keyboard shortcuts",
            "Show the shortcuts of the command palette, Quick Connect, Find and New Tab in the status line.",
        )
        .keywords(&["status bar", "chord", "hints", "keys"]),
        declare(
            keys::SIDEBAR_WIDTH,
            Kind::Int {
                min: 0,
                max: SIDEBAR_WIDTH_RANGE.1,
            },
            Value::Int(0),
            (General, "Sidebar"),
            "Sidebar width",
            "In pixels, from 200 to 520, or 0 for the look's own width. Drag the sidebar's edge to change it.",
        )
        .keywords(&["panel", "resize", "navigation"]),
        declare(
            keys::SIDEBAR_SORT,
            Kind::Choice(SIDEBAR_SORTS),
            text("manual"),
            (General, "Sidebar"),
            "Sort sessions",
            "How the sidebar orders folders and sessions. Your order is the one dragging sets.",
        )
        .keywords(&["order", "alphabetical", "recent"]),
        declare(
            keys::FONT_FAMILY,
            Kind::FontFamily,
            text(""),
            (Terminal, "Font"),
            "Font",
            "The monospace font of every terminal that its credential profile or saved session does not set.",
        )
        .keywords(&["typeface", "family", "monospace"])
        .session_overrides(),
        declare(
            keys::FONT_SIZE,
            Kind::Int {
                min: FONT_SIZE_RANGE.0,
                max: FONT_SIZE_RANGE.1,
            },
            Value::Int(DEFAULT_FONT_SIZE),
            (Terminal, "Font"),
            "Font size",
            "In points, from 8 to 32. A credential profile or a saved session can set its own. Zoom changes one tab's size on top of it.",
        )
        .keywords(&["text size", "zoom"])
        .session_overrides(),
        declare(
            keys::FONT_WEIGHT,
            Kind::Choice(FONT_WEIGHTS),
            text("normal"),
            (Terminal, "Font"),
            "Font weight",
            "Bold makes all terminal text heavier.",
        )
        .keywords(&["bold"]),
        declare(
            keys::CURSOR_STYLE,
            Kind::Choice(CURSOR_STYLES),
            text("block"),
            (Terminal, "Cursor"),
            "Cursor shape",
            "Until a program chooses its own.",
        )
        .keywords(&["caret", "block", "bar", "underline"]),
        declare(
            keys::CURSOR_BLINK,
            Kind::Bool,
            Value::Bool(false),
            (Terminal, "Cursor"),
            "Blink the cursor",
            "While the terminal has the keyboard, until a program says otherwise.",
        )
        .keywords(&["caret", "flash"]),
        declare(
            keys::SCROLLBACK,
            Kind::Int {
                min: 0,
                max: MAX_SCROLLBACK,
            },
            Value::Int(DEFAULT_SCROLLBACK),
            (Terminal, "Scrollback"),
            "Scrollback lines",
            "Lines kept above the screen, up to 100000. A credential profile or a saved session can set its own.",
        )
        .keywords(&["history", "buffer", "lines"])
        .session_overrides(),
        declare(
            keys::COPY_ON_SELECT,
            Kind::Bool,
            Value::Bool(false),
            (Terminal, "Mouse"),
            "Copy on select",
            "Copy the selection as soon as the mouse button is released.",
        )
        .keywords(&["clipboard", "selection"]),
        declare(
            keys::MIDDLE_CLICK_PASTE,
            Kind::Bool,
            Value::Bool(true),
            (Terminal, "Mouse"),
            "Middle-click pastes",
            "Text with a line break opens paste review first.",
        )
        .keywords(&["clipboard", "mouse button"]),
        declare(
            keys::RIGHT_CLICK,
            Kind::Choice(RIGHT_CLICKS),
            text("menu"),
            (Terminal, "Mouse"),
            "Right-click",
            "Paste works like PuTTY; Shift+right-click still shows the menu.",
        )
        .keywords(&["context menu", "putty", "secondary click"]),
        declare(
            keys::BELL,
            Kind::Choice(BELLS),
            text("visual"),
            (Terminal, "Bell"),
            "Bell",
            "What happens when a program rings the bell.",
        )
        .keywords(&["beep", "alert", "flash"]),
        declare(
            keys::APP_THEME,
            Kind::Choice(APP_THEMES),
            text("system"),
            (Appearance, "Application"),
            "Theme",
            "Light or dark windows, or whichever the system uses. Every window changes at once.",
        )
        .keywords(&["dark mode", "light mode", "appearance"]),
        declare(
            keys::APP_SKIN,
            Kind::Choice(SKINS),
            text("auto"),
            (Appearance, "Application"),
            "Window layout",
            "The look and arrangement windows take, whichever computer they run on: this computer's own, macOS, Windows 11 or GNOME. A change applies the next time the app starts.",
        )
        .keywords(&[
            "skin",
            "layout",
            "chrome",
            "title bar",
            "sidebar",
            "arrangement",
        ]),
        declare(
            keys::TRANSLUCENT_PANELS,
            Kind::Bool,
            Value::Bool(true),
            (Appearance, "Application"),
            "Translucent panels",
            "Let the window material show through the sidebar, title bar and window background on macOS and Windows; off makes them opaque. Every window changes at once.",
        )
        .keywords(&["transparency", "blur", "vibrancy", "mica", "glass", "opaque"]),
        declare(
            keys::WINDOW_OPACITY,
            Kind::Percent {
                min: 50,
                max: 100,
                step: 5,
            },
            text("auto"),
            (Appearance, "Application"),
            "Window opacity",
            "How much of the window is solid, where the desktop frosts it: macOS, Windows and GNOME on COSMIC. Match desktop follows the desktop's own and the slider shows it; moving the slider unchecks Match desktop and stores your own. The sidebar and title bar are a quarter more see-through. Every window changes as you move it.",
        )
        .keywords(&["transparency", "alpha", "blur", "frosted", "glass", "opaque"]),
        declare(
            keys::SIDEBAR_AUTO_HIDE,
            Kind::Bool,
            Value::Bool(false),
            (Appearance, "Application"),
            "Auto-hide sidebar",
            "Keep the sessions sidebar out of the way: it shows over the content when the pointer touches the window's left edge or the Show sidebar button, and hides a moment after the pointer leaves it. Off keeps it docked until you hide it. Every window changes at once.",
        )
        .keywords(&["sessions", "panel", "hover", "overlay", "collapse"]),
        declare(
            keys::TEXT_SIZE,
            Kind::Choice(TEXT_SIZES),
            text("default"),
            (Appearance, "Application"),
            "Text size",
            "The size of the text in menus, lists, forms and the status line: small is 90%, large 115% of the look's own. The terminal has its own font size. Every window changes at once.",
        )
        .keywords(&["font size", "zoom", "scale", "bigger", "smaller", "accessibility"]),
        declare(
            keys::UI_FONT,
            Kind::UiFont,
            text(""),
            (Appearance, "Application"),
            "Interface font",
            "The font of menus, lists, forms and the status line: the look's own, or any installed family. The terminal has its own font. Every window changes at once.",
        )
        .keywords(&["typeface", "family", "font family"]),
        declare(
            keys::TERMINAL_THEME,
            Kind::TerminalTheme,
            text(""),
            (Appearance, "Terminal colours"),
            "Terminal colours",
            "For tabs whose saved session names no theme of its own.",
        )
        .keywords(&["theme", "palette", "color scheme", "colour scheme"])
        .session_overrides(),
        declare(
            keys::CUSTOM_THEME,
            Kind::ThemeJson,
            text(""),
            (Appearance, "Terminal colours"),
            "Custom theme",
            "Paste a theme as JSON, in xterm.js colour names over a built-in base, then Import.",
        )
        .keywords(&["json", "import", "xterm", "colors", "colours"]),
        declare(
            keys::HOSTNAME_STRIP,
            Kind::Bool,
            Value::Bool(false),
            (Appearance, HOSTNAME_GROUP),
            "Strip patterns from hostnames",
            "Show hostnames in tab and sidebar titles without a repeated domain. Only the display changes: a connection always uses the full name.",
        )
        .keywords(&["domain", "suffix", "fqdn", "shorten", "dns"]),
        declare(
            keys::HOSTNAME_PATTERNS,
            Kind::StripPatterns,
            text(""),
            (Appearance, HOSTNAME_GROUP),
            "Strip patterns",
            "Regular expressions, one per line, ignoring case and applied in order, such as \\.net\\.example\\.com$. A line that is not a valid pattern is skipped.",
        )
        .keywords(&["regex", "regular expression", "domain", "suffix", "fqdn"]),
        declare(
            keys::SSH_KEEPALIVE,
            Kind::Int {
                min: *nsn_core::limits::KEEPALIVE_SECONDS.start(),
                max: *nsn_core::limits::KEEPALIVE_SECONDS.end(),
            },
            Value::Int(30),
            (General, "Connections"),
            "SSH keepalive",
            "Seconds of idle time before a keepalive, or 0 for none. A credential profile or a saved session can set its own.",
        )
        .keywords(&["keep alive", "idle", "timeout", "ssh"])
        .session_overrides(),
        declare(
            keys::SSH_CONNECT_TIMEOUT,
            Kind::Int {
                min: *nsn_core::limits::CONNECT_TIMEOUT_SECONDS.start(),
                max: *nsn_core::limits::CONNECT_TIMEOUT_SECONDS.end(),
            },
            Value::Int(30),
            (General, "Connections"),
            "Connection timeout",
            "Seconds to wait for an SSH connection to open, from 1 to 300. A credential profile can set its own.",
        )
        .keywords(&["connect", "timeout", "ssh", "wait"])
        .session_overrides(),
        declare(
            keys::CLIPS_RECORD,
            Kind::Bool,
            Value::Bool(true),
            (Clipboard, "History"),
            "Record copies in history",
            "Keep what you copy from a terminal in the clipboard history. Turn it off to stop recording; what is kept stays until you clear it.",
        )
        .keywords(&["clipboard history", "record", "copies", "off"]),
        declare(
            keys::CLIPS_MAX_COUNT,
            Kind::Int { min: 10, max: 5000 },
            Value::Int(200),
            (Clipboard, "History"),
            "Clips kept",
            "Unpinned clips kept at most, from 10 to 5000. Pinned clips are always kept.",
        )
        .keywords(&["clipboard history", "retention", "count"]),
        declare(
            keys::CLIPS_MAX_AGE_DAYS,
            Kind::Int { min: 1, max: 365 },
            Value::Int(30),
            (Clipboard, "History"),
            "Days kept",
            "Unpinned clips older than this are removed, from 1 to 365 days.",
        )
        .keywords(&["clipboard history", "retention", "age", "expire"]),
        declare(
            keys::HIGHLIGHT_ENABLED,
            Kind::Bool,
            Value::Bool(true),
            (Highlighting, "Output"),
            "Highlight output",
            "Colour the text that matches a rule below. Turn it off to see the device's own colours.",
        )
        .keywords(&["keyword", "colour", "color", "rules"]),
        declare(
            keys::SESSION_LOGS_DIRECTORY,
            Kind::Path,
            Value::Text(String::new()),
            (SessionLogs, "Location"),
            "Log directory",
            "Where session logs are written. Empty is the data directory, beside the recordings.",
        )
        .keywords(&["folder", "path", "location", "choose"]),
        declare(
            keys::SESSION_LOGS_FORMAT,
            Kind::Choice(SESSION_LOG_FORMATS),
            Value::Text("plain".to_owned()),
            (SessionLogs, "Logging"),
            "Default format",
            "The format Start Session Log… begins with: plain text, raw bytes, or one HTML document in the session's colours.",
        )
        .keywords(&["plain", "raw", "html", "escape"]),
        declare(
            keys::SESSION_LOGS_TIMESTAMPS,
            Kind::Bool,
            Value::Bool(false),
            (SessionLogs, "Logging"),
            "Line timestamps",
            "Start every line of a new log with its timestamp in your local time.",
        )
        .keywords(&["time", "stamp", "clock"]),
        declare(
            keys::IDLE_LOCK_MINUTES,
            Kind::Choice(IDLE_LOCKS),
            text("15"),
            (Security, "Vault"),
            "Lock when idle",
            "Lock the vault after this long with no typing or clicking in any window.",
        )
        .keywords(&["timeout", "auto lock", "inactivity"]),
        declare(
            keys::COMMAND_SAFETY,
            Kind::Bool,
            Value::Bool(true),
            (Security, "Command safety"),
            "Warn on dangerous commands",
            "Ask before Enter sends a line such as reload or write erase, and offer safer commands instead.",
        )
        .keywords(&["command warning", "reload", "destructive", "confirm"]),
        declare(
            keys::GUARD_ENABLED,
            Kind::Bool,
            Value::Bool(false),
            (Security, "Session Guard"),
            "Session Guard",
            "Recognise a command that would cut this session's own connection. Applies to new sessions, and only to Cisco IOS or IOS-XE sessions.",
        )
        .keywords(&["guard", "sever", "shutdown", "lockout", "ios"]),
        declare(
            keys::GUARD_MODE,
            Kind::Choice(GUARD_MODES),
            text("dry-run"),
            (Security, "Session Guard"),
            "Guard mode",
            "Dry run only logs what would have been held. Enforce holds the command and asks.",
        )
        .keywords(&["guard", "dry run", "enforce", "hold"]),
    ]
}

/// The skin's name in a keyboard setting's key.
#[must_use]
pub const fn skin_key(skin: Skin) -> &'static str {
    match skin {
        Skin::MacOs => "macos",
        Skin::Windows11 => "windows",
        Skin::Gnome => "gnome",
    }
}

/// The key of `action`'s chord on `skin`, or `None` for an action that
/// cannot be bound.
#[must_use]
pub fn chord_key(action: ChromeAction, skin: Skin) -> Option<String> {
    action
        .id()
        .map(|id| format!("{}{}.{id}", keys::KEYBOARD_PREFIX, skin_key(skin)))
}

/// One declaration per rebindable action of `actions` in the menus, grouped
/// by menu.
fn chord_declarations(skin: Skin, actions: &ActionSet) -> Vec<Setting> {
    let mut seen = Vec::new();
    let mut declarations = Vec::new();
    for (menu, sections) in menu_plan() {
        for action in sections.into_iter().flatten() {
            if !action.rebindable() || !actions.contains(action) || seen.contains(&action) {
                continue;
            }
            seen.push(action);
            let Some(key) = chord_key(action, skin) else {
                continue;
            };
            let default = shortcut(action, skin).map_or("", |chord| chord.gpui);
            declarations.push(Setting {
                key: SharedString::from(key),
                kind: Kind::Chord(action),
                default: Value::Text(default.to_owned()),
                section: Section::Keyboard,
                group: if menu == "NetStacks" {
                    "Application"
                } else {
                    menu
                },
                label: action.menu_label(),
                help: SharedString::new_static(""),
                keywords: &["shortcut", "chord", "key"],
                scope: Scope::Global,
            });
        }
    }
    declarations
}

/// Every setting of the application on one skin.
#[derive(Clone, Debug, PartialEq)]
pub struct Registry {
    skin: Skin,
    settings: Vec<Setting>,
}

impl Registry {
    /// The declarations for `skin`: the fixed ones and the shortcuts of the
    /// application's `actions` on the skin, for a desktop that is not COSMIC.
    /// An action the application does not have has no shortcut setting.
    #[must_use]
    pub fn new(skin: Skin, actions: &ActionSet) -> Self {
        Self::on_desktop(skin, actions, false)
    }

    /// Like [`Registry::new`], told whether the desktop probe says COSMIC: the
    /// GNOME skin has a window material (and so **Window opacity**) only there.
    #[must_use]
    pub fn on_desktop(skin: Skin, actions: &ActionSet, cosmic: bool) -> Self {
        let mut settings = fixed_declarations();
        settings.extend(enrichment::declarations());
        settings.extend(ai::declarations());
        // GNOME frosts its window by the desktop's own switch, not by a setting.
        if skin == Skin::Gnome {
            settings.retain(|setting| setting.key != keys::TRANSLUCENT_PANELS);
            if !cosmic {
                settings.retain(|setting| setting.key != keys::WINDOW_OPACITY);
            }
        }
        settings.extend(chord_declarations(skin, actions));
        Self { skin, settings }
    }

    /// The skin the shortcuts are for.
    #[must_use]
    pub const fn skin(&self) -> Skin {
        self.skin
    }

    /// Every declaration, in the window's order.
    #[must_use]
    pub fn all(&self) -> &[Setting] {
        &self.settings
    }

    /// The declaration of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|setting| setting.key == key)
    }

    /// The declarations shown on `section`, in order.
    pub fn section(&self, section: Section) -> impl Iterator<Item = &Setting> {
        self.settings
            .iter()
            .filter(move |setting| setting.section == section)
    }

    /// The declarations that match `query`, in the window's order.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<&Setting> {
        self.settings
            .iter()
            .filter(|setting| setting.matches(query))
            .collect()
    }

    /// The declaration of `action`'s chord.
    #[must_use]
    pub fn chord(&self, action: ChromeAction) -> Option<&Setting> {
        self.settings
            .iter()
            .find(|setting| setting.kind == Kind::Chord(action))
    }
}

#[cfg(test)]
mod tests;
