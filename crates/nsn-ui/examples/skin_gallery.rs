//! Renders the shell in one skin with fake tabs, a fake catalogue and an
//! optional open dialog or popover, for visual checks on any host.
//!
//! ```text
//! cargo run -p nsn-ui --example skin_gallery -- <macos|windows|gnome|gnome-cosmic> [scene] [--size WxH] [--light] [--empty]
//! ```
//!
//! `--relight` opens in the dark theme and then restyles the open window light,
//! as switching the theme in Settings does. //! `--light` uses the light theme; `--empty` gives the window an empty
//! catalogue and one local shell, to show the sidebar's empty state.
//! Scenes: `none` (the default), `hostkey` (a changed host key), `hostkey-new`,
//! `session-form`, `session-form-terminal`, `session-form-inherit`,
//! `session-form-telnet`, `session-form-console`, `folder-form`, `profile-form`
//! (and `-connection`, `-terminal`), `quick-connect`, `quick-connect-telnet`, `password`,
//! `delete`, `popover` (Session details), `host-key-popover`, `menu` (`macos-drawn-menu`: the macOS skin's own, off-Mac),
//! `vault-create` (the Create Vault modal, on a window with no vault yet),
//! `context-menu` (the global Edit menu over the terminal, with a disabled item,
//! shortcuts, a check item and an open submenu), `terminal-menu` (the terminal's
//! own right-click menu with a selection), `terminal-menu-link` (the same
//! over a link), `palette` (the command palette with an empty query),
//! `palette-query` (the same after typing `ne`), `snippets` (the Snippets popover
//! over a few snippets, one with a folder and one limited to the active tab's
//! host), `snippet-form` (its Edit dialog), `tab-menu` (the tab context menu),
//! `split` (three panes with their headers), `pane-menu` (a pane header's
//! menu), `drop` (a tab dragged over the right half of the terminal area, with
//! its drop zone) and `tab-drop` (a tab dragged over the strip, with its drop
//! line), `settings` (the settings window on General), `settings-<section>`
//! (the window on another section: `settings-terminal`, `settings-keyboard`,
//! `settings-appearance`, …) and `settings-search` (a search for "copy").
//! line), `sidebar-search` (a search with results and the count footer),
//! `sidebar-multi` (three rows selected), `sidebar-menu` (a session's context
//! menu), `sidebar-hover` (the pointer over a session row: its host and port
//! and its buttons), `sidebar-drag` (a session dragged over a folder, with its preview and
//! drop zone), `quick-connect-recent` (Quick connect with its recent list),
//! `sidebar-folder-menu`, `sidebar-recent-menu` and `sidebar-empty-menu` (the
//! menus of a folder, a recent connection and the empty area),
//! `sidebar-collapsed` (the Recent section collapsed behind its heading),
//! `sidebar-hidden` (the sidebar hidden, with the Show sidebar button),
//! `sidebar-auto-hide` (auto-hide on, the sidebar shown over the content) and
//! `idle-countdown` (the status line counting down to the vault's idle lock),
//! `command-warning` (the alert for a reload), `command-warning-indicator` (its
//! badge while the line is typed), `guard-hold` (Session Guard's hold),
//! `settings-highlighting` (the rule list), `highlight-editor` (a rule's form with
//! its live preview), `highlight-colour` (the colour palette open in it),
//! `highlight-import` (Import Preset), `terminal-highlight` (the Network and
//! Cisco presets over the recorded output) and `highlight-tooltip` (the pointer
//! over a highlighted word), `files-tab` (a Files tab with a folder open),
//! `files-menu` (a file's context menu), `files-path-entry` (the path bar as a
//! field), `files-transfers` (the transfers panel mid-transfer), `files-conflict`
//! (Replace or Skip), `files-drop` (local files dragged over a folder row) and
//! `terminal-drop-upload` (the question after files are dropped on an SSH tab),
//! `tab-console-pill` (a console tab with its "console host:port" badge) and
//! `sidebar-console-icon` (a session row that has console access, with the
//! console icon), `playback-tab` (a recording playing back in a read-only tab),
//! `badge-rec` (the REC badge while a session records),
//! `session-details-recording` (Session details with its recording row on),
//! `settings-keyboard-mapped` (the Mapped Keys group, scrolled into view),
//! `mapped-key-form` (the New Mapped Key modal),
//! `settings-clipboard` (the Clipboard page: history rows, Clear History…, the paste
//! presets), `paste-preset-editor` (the Edit paste preset modal) and
//! `paste-review-presets` (the paste review with its preset picker),
//! `settings-recordings` (the Recordings page of the settings window),
//! `log-start` (the Start Session Log modal), `badge-log` (the LOG badge while
//! a session logs), `session-details-log` (Session details with its log file
//! row on) and `settings-session-logs` (the Session logs page) and
//! `reconnect-banner` (a tab waiting to reconnect, with its three buttons),
//! `multisend-confirm` (the Broadcast confirm, listing targets and tabs left out),
//! `broadcast-dialog` (the Broadcast Command modal over seven sessions) and
//! `broadcast-results` (its results, one row open)
//! and `tab-multisend` (tabs with the multi-send link).
//! `settings-general-data` (the Data group), `factory-reset` (its typed-confirmation
//! alert), `import-dialog` (the shared Import dialog over a `SecureCRT` export),
//! `import-progress` (it part-way through, with Cancel), `import-results` (it
//! finished, with warnings) and `trusted-hosts-import` (Import from `known_hosts`),
//! `import-netstacks-password`, `import-netstacks-preview` and
//! `import-netstacks-results` (Import from `NetStacks` Terminal, at each step) and
//! `first-run-import` (the first-start offer).
//! Everything comes from fakes: no network, no PTY, no files.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, ExternalPaths, FileDropEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, PlatformInput, WindowBounds, px, size,
};
use nsn_backend::{
    ActiveForward, DeviceKeyAvailability, EnrichRequest, EnrichSource, Fact, GuardAnswer,
    GuardPrompt, HostKeyPrompt, HostKeyPromptKind, Outcome, SecretPrompt, SecretPromptKind,
    SessionCatalogSnapshot, SessionPrompt, SessionStats, Snippet, SnippetDraft, SourceAnswer,
    VaultFailure, VaultState,
};
use nsn_backend::{
    ConflictAnswer, ConflictPrompt, FileEvent, TransferDirection, TransferId, TransferOutcome,
    TransferRequest,
};
use nsn_core::{
    BackendIdentity, BulkEvent, BulkOutcome, BulkRequest, BulkResult, ConnectTarget, FileEntry,
    FileKind, TreeCount,
};
use nsn_core::{
    CredentialKind, CredentialProfile, Folder, HostKeyEndpoint, HostKeyFingerprint, HostKeyRecord,
    HostKeySource, LogFile, LogRequest, Osc52Policy, PresentedHostKey, Recording, SavedSession,
    Secret, SessionId, SessionLog, SessionLogFormat, SessionProtocol,
};
use nsn_term::{Matchers, SelectionSide, TokenKind};
use nsn_topology::{DeviceDraft, DeviceKind, Endpoint, Protocol, Topology, TopologyLocation};
use nsn_ui::bulk_source::BulkSource;
use nsn_ui::cosmic_theme::CosmicTheme;
use nsn_ui::data_source::FakeDataSource;
use nsn_ui::enrichment_source::EnrichmentSource;
use nsn_ui::files_source::{FilesEvent, FilesSource};
use nsn_ui::host_key_source::HostKeySource as TrustStore;
use nsn_ui::inbox::EventSender;
use nsn_ui::palette::{History, ItemKey};
use nsn_ui::playback::{PlaybackEvent, PlaybackEventKind};
use nsn_ui::recordings_source::{PlaybackData, RecordingSource};
use nsn_ui::session_logs_source::SessionLogSource;
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceFailure,
    SourceReply,
};
use nsn_ui::settings::{
    Registry, Section, Served, SettingsModel, SettingsServices, SettingsWindow, Value, keys,
};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::shell::{
    ShellView, TabCommand, TabEvent, TabEventSender, TabGuardHold, TabPrompt, TabRequest, TabSource,
};
use nsn_ui::skin::actions::ToggleSidebar;
use nsn_ui::skin::{
    ActionSet, ChromeAction, SidebarEvent, context_items, install_chrome, window_options,
};
use nsn_ui::snippets_source::SnippetsSource;
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::topology_source::FolderTopologySource;
use nsn_ui::vault_source::{VaultInfo, VaultReply, VaultSource};
use nsn_ui::views::{FilesKey, TerminalViewEvent};
use nsn_ui::widgets::{Assets, ContextMenuItem, MenuPlacement};
use nsn_ui::workspace_source::FakeWorkspaceSource;
use russh::keys::ssh_key::{HashAlg, PublicKey};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

const NEW_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIsfoHGGvNfLgsWJdbSVF3pKaaCrtkfFbfYGq7u6Ruei";
const OLD_KEY: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBP1fcG9iiVxSKU9vOJ3ul3V9mIjCMA8dLfqVzzQGTTrBep7mVIoWK6xMxQgKjYACmTtx8P1gcXT3VMsWsnfaEh8=";

const OUTPUT: &str = "\x1b[32mRP/0/RP0/CPU0:core-rtr-01#\x1b[0m show bgp ipv4 unicast summary\r\n\
\x1b[90mSun Nov 29 16:02:11.418 UTC\x1b[0m\r\n\
BGP router identifier 192.0.2.11, local AS number 64512\r\n\
BGP generic scan interval 60 secs\r\n\
BGP table state: \x1b[32mActive\x1b[0m\r\n\
Table ID: 0xe0000000   RD version: 418822\r\n\
BGP main routing table version 418822\r\n\
\r\n\
Process       RcvTblVer   bRIB/RIB   LabelVer  ImportVer  SendTblVer  StandbyVer\r\n\
Speaker          418822     418822     418822     418822      418822      418822\r\n\
\r\n\
Neighbor        Spk    AS MsgRcvd MsgSent   TblVer  InQ OutQ  Up/Down  St/PfxRcd\r\n\
192.0.2.12        0 64512  884120  871003   418822    0    0     6w2d      \x1b[34m412906\x1b[0m\r\n\
192.0.2.21        0 64512  201877  640112   418822    0    0     6w2d       \x1b[34m18240\x1b[0m\r\n\
192.0.2.22        0 64512  201902  640120   418822    0    0     3d04h      \x1b[34m18240\x1b[0m\r\n\
198.51.100.1      0 64496 1204418   90211   418822    0    0     2w5d      \x1b[34m931175\x1b[0m\r\n\
198.51.100.9      0 64497       0       0        0    0    0 00:04:12 \x1b[31mIdle\x1b[0m\r\n\
203.0.113.5       0 64499  610233   90188   418822    0    0     1w0d      \x1b[34m204811\x1b[0m\r\n\
\r\n\
\x1b[32mRP/0/RP0/CPU0:core-rtr-01#\x1b[0m ";

/// The saved sessions the gallery opens as tabs, by id and name.
const OPEN: [(&str, &str); 3] = [
    ("s1", "core-rtr-01"),
    ("s2", "core-rtr-02"),
    ("s4", "pe-avl-01"),
];

/// What a local shell prints and the title it sets, as Oh My Zsh does.
const LOCAL_OUTPUT: &str = "Last login: Mon Nov 30 11:43:54 on ttys002\r\n\x1b[1;32m\u{279c}\x1b[0m  \x1b[1;36mnetstacks-native\x1b[0m \x1b[1;34mgit:(\x1b[31mmain\x1b[34m)\x1b[0m ";
const LOCAL_TITLE: &str = "cwdavis@DNWLHW5C:~/src/netstacks-native";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scene {
    None,
    HostKeyChanged,
    HostKeyNew,
    HostKeyHop,
    SessionForm,
    SessionFormConnection,
    SessionFormTerminal,
    SessionFormInherit,
    SessionFormForwards,
    SessionFormTelnet,
    SessionFormConsole,
    SessionFormSerial,
    FolderForm,
    ProfileForm,
    ProfileFormConnection,
    ProfileFormTerminal,
    QuickConnect,
    QuickConnectTelnet,
    QuickConnectSerial,
    Password,
    Delete,
    Details,
    SessionDetailsChain,
    BadgeVia,
    TunnelsPopover,
    TunnelMenu,
    StatusFwdDots,
    HostKeyPopover,
    Menu,
    VaultCreate,
    ContextMenu,
    TerminalMenu,
    TerminalMenuLink,
    /// The lookup card of a MAC, an address, a prefix and an interface, as
    /// the pointer opens it. The interface scene has its integrations
    /// configured, so the Crawler and `NetBox` sections show.
    EnrichMac,
    EnrichIp,
    EnrichCidr,
    EnrichInterface,
    /// The terminal's menu over an address.
    TokenMenu,
    Palette,
    PaletteQuery,
    /// The palette after some commands were used: the used ones lead.
    PaletteHistory,
    /// The macOS drawn menu, with the Tools group.
    MenuTools,
    /// The shared Import dialog over a `SecureCRT` export, every session chosen.
    ImportDialog,
    /// The Import dialog part-way through, with Cancel.
    ImportProgress,
    /// The Import dialog's results of a session import, with some warnings.
    ImportResults,
    /// Import from `NetStacks` Terminal, asking for the old master password.
    NetStacksPassword,
    /// Import from `NetStacks` Terminal, showing what the old database holds.
    NetStacksPreview,
    /// Import from `NetStacks` Terminal, showing what was created.
    NetStacksResults,
    /// The first-start offer to import from `NetStacks` Terminal.
    FirstRunImport,
    PaletteSettingsHit,
    Snippets,
    SnippetForm,
    TabMenu,
    Split,
    PaneMenu,
    Drop,
    TabDrop,
    SidebarSearch,
    SidebarMulti,
    SidebarMenu,
    SidebarDrag,
    SidebarHover,
    QuickConnectRecent,
    SidebarFolderMenu,
    SidebarRecentMenu,
    SidebarEmptyMenu,
    SidebarTopologies,
    TopologyMenu,
    TopologyFolderMenu,
    TopologyNew,
    TopologyTabNoPreview,
    TopologyExportMenu,
    TopologyUnsaved,
    SidebarCollapsed,
    SidebarHidden,
    SidebarAutoHide,
    SidebarConsoleIcon,
    TabConsolePill,
    IdleCountdown,
    CommandWarning,
    CommandWarningIndicator,
    GuardHold,
    /// The Cisco and Network presets over the recorded output.
    TerminalHighlight,
    /// The same, with the pointer over a highlighted word.
    HighlightTooltip,
    /// A Files tab with a folder open and a file selected.
    FilesTab,
    /// A file's context menu in the Files tab.
    FilesMenu,
    /// The path bar turned into a field.
    FilesPathEntry,
    /// The transfers panel with a finished, a running and a queued transfer.
    FilesTransfers,
    /// An upload onto an existing name: Replace or Skip.
    FilesConflict,
    /// Local files dragged over a folder row.
    FilesDrop,
    /// Files dropped on an SSH terminal: the upload question.
    TerminalDropUpload,
    /// A playback tab, playing a recording back.
    PlaybackTab,
    /// The REC badge while the active session records.
    BadgeRec,
    /// Session details with its recording row on.
    SessionDetailsRecording,
    /// The Start Session Log modal (`docs/11` M2-T11).
    LogStart,
    /// The LOG badge while the active session logs.
    BadgeLog,
    /// Session details with its log file row on.
    SessionDetailsLog,
    /// The in-tab banner of a tab waiting to reconnect (`docs/11` M2-T12).
    ReconnectBanner,
    /// The Broadcast confirm before multi-send turns on (`docs/11` M2-T12).
    MultiSendConfirm,
    /// The Broadcast Command modal over a multi-selection (`docs/11` M2-T12).
    BroadcastDialog,
    /// The Broadcast Command results, with the first row open.
    BroadcastResults,
    /// Tabs with multi-send on, each with its link icon.
    TabMultiSend,
    /// The paste review, with its preset picker on a preset that cleans.
    PasteReviewPresets,
    /// The settings window on a section, or on a search.
    Settings(SettingsScene),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsScene {
    Section(Section),
    Search,
    JumpHostForm,
    TunnelForm,
    HighlightEditor,
    HighlightColour,
    HighlightImport,
    MappedKeys,
    MappedKeyForm,
    PastePresetEditor,
    Layouts,
    StatusBar,
    AppearanceText,
    VaultWipe,
    Data,
    FactoryReset,
    TrustedHostsImport,
    AiTlsOff,
    AiProviders,
    AiCustom,
    AiTlsWarning,
    AiUsage,
}

struct Options {
    skin: Skin,
    scene: Scene,
    size: (f32, f32),
    light: bool,
    relight: bool,
    empty: bool,
    cosmic: Option<CosmicTheme>,
}

/// The owner's COSMIC dark theme, from the test fixtures: the `gnome-cosmic`
/// scene shows the GNOME skin as it looks on that desktop.
fn fixture_cosmic() -> CosmicTheme {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cosmic");
    CosmicTheme::read(Some(false), &|path| {
        if let Some(key) = path.strip_prefix("com.system76.CosmicTheme.Dark/v2/") {
            return std::fs::read_to_string(data.join("theme-dark-v2").join(key)).ok();
        }
        (path == "com.system76.CosmicTheme.Dark.Builder/v2/corner_radii")
            .then(|| std::fs::read_to_string(data.join("builder-dark.ron")).ok())
            .flatten()
            .and_then(|text| Some(text.split_once("corner_radii:")?.1.to_string()))
    })
}

#[allow(clippy::too_many_lines)]
fn options() -> Options {
    let mut skin = Skin::MacOs;
    let mut scene = Scene::None;
    let mut size = (1440., 900.);
    let (mut light, mut empty, mut relight, mut cosmic) = (false, false, false, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "macos" => skin = Skin::MacOs,
            "windows" => skin = Skin::Windows11,
            "gnome" => skin = Skin::Gnome,
            "gnome-cosmic" => {
                skin = Skin::Gnome;
                cosmic = true;
            }
            "none" => scene = Scene::None,
            "hostkey" => scene = Scene::HostKeyChanged,
            "hostkey-new" => scene = Scene::HostKeyNew,
            "hostkey-hop" => scene = Scene::HostKeyHop,
            "session-form" => scene = Scene::SessionForm,
            "session-form-connection" => scene = Scene::SessionFormConnection,
            "folder-form" => scene = Scene::FolderForm,
            "profile-form" => scene = Scene::ProfileForm,
            "profile-form-connection" => scene = Scene::ProfileFormConnection,
            "profile-form-terminal" => scene = Scene::ProfileFormTerminal,
            "session-form-terminal" => scene = Scene::SessionFormTerminal,
            "session-form-inherit" => scene = Scene::SessionFormInherit,
            "session-form-forwards" => scene = Scene::SessionFormForwards,
            "session-form-telnet" => scene = Scene::SessionFormTelnet,
            "session-form-console" => scene = Scene::SessionFormConsole,
            "quick-connect-telnet" => scene = Scene::QuickConnectTelnet,
            "session-form-serial" => scene = Scene::SessionFormSerial,
            "jump-host-form" => scene = Scene::Settings(SettingsScene::JumpHostForm),
            "tunnel-form" => scene = Scene::Settings(SettingsScene::TunnelForm),
            "tunnels-popover" => scene = Scene::TunnelsPopover,
            "tunnel-menu" => scene = Scene::TunnelMenu,
            "status-fwd-dots" => scene = Scene::StatusFwdDots,
            "session-details-chain" => scene = Scene::SessionDetailsChain,
            "badge-via" => scene = Scene::BadgeVia,
            "quick-connect" => scene = Scene::QuickConnect,
            "quick-connect-serial" => scene = Scene::QuickConnectSerial,
            "password" => scene = Scene::Password,
            "delete" => scene = Scene::Delete,
            "popover" => scene = Scene::Details,
            "host-key-popover" => scene = Scene::HostKeyPopover,
            "menu" => scene = Scene::Menu,
            "macos-drawn-menu" => {
                skin = Skin::MacOs;
                scene = Scene::Menu;
            }
            "vault-create" => scene = Scene::VaultCreate,
            "context-menu" => scene = Scene::ContextMenu,
            "terminal-menu" => scene = Scene::TerminalMenu,
            "terminal-menu-link" => scene = Scene::TerminalMenuLink,
            "enrich-popover-mac" => scene = Scene::EnrichMac,
            "enrich-popover-ip" => scene = Scene::EnrichIp,
            "enrich-popover-cidr" => scene = Scene::EnrichCidr,
            "enrich-popover-if" => scene = Scene::EnrichInterface,
            "token-menu" => scene = Scene::TokenMenu,
            "palette" => scene = Scene::Palette,
            "palette-query" => scene = Scene::PaletteQuery,
            "palette-history" => scene = Scene::PaletteHistory,
            "palette-settings-hit" => scene = Scene::PaletteSettingsHit,
            "menu-tools" => scene = Scene::MenuTools,
            "settings-general-data" => scene = Scene::Settings(SettingsScene::Data),
            "factory-reset" => scene = Scene::Settings(SettingsScene::FactoryReset),
            "import-dialog" => scene = Scene::ImportDialog,
            "import-progress" => scene = Scene::ImportProgress,
            "import-results" => scene = Scene::ImportResults,
            "import-netstacks-password" => scene = Scene::NetStacksPassword,
            "import-netstacks-preview" => scene = Scene::NetStacksPreview,
            "import-netstacks-results" => scene = Scene::NetStacksResults,
            "first-run-import" => scene = Scene::FirstRunImport,
            "trusted-hosts-import" => scene = Scene::Settings(SettingsScene::TrustedHostsImport),
            "vault-wipe" => scene = Scene::Settings(SettingsScene::VaultWipe),
            "settings-layouts" => scene = Scene::Settings(SettingsScene::Layouts),
            "settings-general-statusbar" => scene = Scene::Settings(SettingsScene::StatusBar),
            "settings-appearance-text" => scene = Scene::Settings(SettingsScene::AppearanceText),
            "snippets" => scene = Scene::Snippets,
            "snippet-form" => scene = Scene::SnippetForm,
            "tab-menu" => scene = Scene::TabMenu,
            "split" => scene = Scene::Split,
            "pane-menu" => scene = Scene::PaneMenu,
            "drop" => scene = Scene::Drop,
            "tab-drop" => scene = Scene::TabDrop,
            "settings" => scene = Scene::Settings(SettingsScene::Section(Section::General)),
            "settings-search" => scene = Scene::Settings(SettingsScene::Search),
            "settings-ai-providers" => scene = Scene::Settings(SettingsScene::AiProviders),
            "settings-ai-custom" => scene = Scene::Settings(SettingsScene::AiCustom),
            "settings-ai-tls-warning" => scene = Scene::Settings(SettingsScene::AiTlsWarning),
            "settings-ai-tls-off" => scene = Scene::Settings(SettingsScene::AiTlsOff),
            "settings-ai-usage" => scene = Scene::Settings(SettingsScene::AiUsage),
            "settings-ai-security" => {
                scene = Scene::Settings(SettingsScene::Section(Section::AiSecurity));
            }
            "settings-keyboard-mapped" => scene = Scene::Settings(SettingsScene::MappedKeys),
            "mapped-key-form" => scene = Scene::Settings(SettingsScene::MappedKeyForm),
            "paste-preset-editor" => scene = Scene::Settings(SettingsScene::PastePresetEditor),
            "paste-review-presets" => scene = Scene::PasteReviewPresets,
            other if other.starts_with("settings-") => {
                let id = other.trim_start_matches("settings-");
                let Some(section) = Section::from_id(id) else {
                    eprintln!("unknown settings section {id}");
                    std::process::exit(2);
                };
                scene = Scene::Settings(SettingsScene::Section(section));
            }
            "sidebar-search" => scene = Scene::SidebarSearch,
            "sidebar-multi" => scene = Scene::SidebarMulti,
            "sidebar-menu" => scene = Scene::SidebarMenu,
            "sidebar-drag" => scene = Scene::SidebarDrag,
            "sidebar-hover" => scene = Scene::SidebarHover,
            "quick-connect-recent" => scene = Scene::QuickConnectRecent,
            "sidebar-folder-menu" => scene = Scene::SidebarFolderMenu,
            "sidebar-recent-menu" => scene = Scene::SidebarRecentMenu,
            "sidebar-empty-menu" => scene = Scene::SidebarEmptyMenu,
            "sidebar-topologies" => scene = Scene::SidebarTopologies,
            "topology-menu" => scene = Scene::TopologyMenu,
            "topology-folder-menu" => scene = Scene::TopologyFolderMenu,
            "topology-new" => scene = Scene::TopologyNew,
            "topology-tab-nopreview" => scene = Scene::TopologyTabNoPreview,
            "topology-export-menu" => scene = Scene::TopologyExportMenu,
            "topology-unsaved" => scene = Scene::TopologyUnsaved,
            "sidebar-collapsed" => scene = Scene::SidebarCollapsed,
            "sidebar-hidden" => scene = Scene::SidebarHidden,
            "sidebar-auto-hide" => scene = Scene::SidebarAutoHide,
            "sidebar-console-icon" => scene = Scene::SidebarConsoleIcon,
            "tab-console-pill" => scene = Scene::TabConsolePill,
            "idle-countdown" => scene = Scene::IdleCountdown,
            "command-warning" => scene = Scene::CommandWarning,
            "command-warning-indicator" => scene = Scene::CommandWarningIndicator,
            "guard-hold" => scene = Scene::GuardHold,
            "terminal-highlight" => scene = Scene::TerminalHighlight,
            "highlight-tooltip" => scene = Scene::HighlightTooltip,
            "highlight-editor" => scene = Scene::Settings(SettingsScene::HighlightEditor),
            "highlight-colour" => scene = Scene::Settings(SettingsScene::HighlightColour),
            "highlight-import" => scene = Scene::Settings(SettingsScene::HighlightImport),
            "files-tab" => scene = Scene::FilesTab,
            "files-menu" => scene = Scene::FilesMenu,
            "files-path-entry" => scene = Scene::FilesPathEntry,
            "files-transfers" => scene = Scene::FilesTransfers,
            "files-conflict" => scene = Scene::FilesConflict,
            "files-drop" => scene = Scene::FilesDrop,
            "terminal-drop-upload" => scene = Scene::TerminalDropUpload,
            "playback-tab" => scene = Scene::PlaybackTab,
            "badge-rec" => scene = Scene::BadgeRec,
            "session-details-recording" => scene = Scene::SessionDetailsRecording,
            "log-start" => scene = Scene::LogStart,
            "badge-log" => scene = Scene::BadgeLog,
            "reconnect-banner" => scene = Scene::ReconnectBanner,
            "multisend-confirm" => scene = Scene::MultiSendConfirm,
            "broadcast-dialog" => scene = Scene::BroadcastDialog,
            "broadcast-results" => scene = Scene::BroadcastResults,
            "tab-multisend" => scene = Scene::TabMultiSend,
            "session-details-log" => scene = Scene::SessionDetailsLog,
            "--light" => light = true,
            "--relight" => relight = true,
            "--empty" => empty = true,
            "--size" => {
                let value = args.next().unwrap_or_default();
                let (width, height) = value.split_once('x').unwrap_or(("1440", "900"));
                size = (
                    width.parse().unwrap_or(1440.),
                    height.parse().unwrap_or(900.),
                );
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    Options {
        skin,
        scene,
        size,
        light,
        relight,
        empty,
        cosmic: cosmic.then(fixture_cosmic),
    }
}

fn key(text: &str) -> PublicKey {
    PublicKey::from_openssh(text).expect("a valid public key")
}

fn presented(text: &str) -> PresentedHostKey {
    let key = key(text);
    PresentedHostKey {
        key_type: key.algorithm().to_string(),
        public_key: key.to_bytes().expect("key bytes"),
        fingerprint: HostKeyFingerprint::new(key.fingerprint(HashAlg::Sha256).to_string()),
    }
}

fn host_key_prompt(changed: bool) -> SessionPrompt {
    let endpoint = HostKeyEndpoint::new("core-rtr-01.example.net", 22);
    let (respond, _answers) = tokio_mpsc::channel(1);
    let kind = if changed {
        let old = presented(OLD_KEY);
        HostKeyPromptKind::Changed {
            previous: HostKeyRecord {
                endpoint_host: endpoint.host().to_owned(),
                endpoint_port: i64::from(endpoint.port()),
                key_type: old.key_type,
                public_key: old.public_key,
                fingerprint_sha256: old.fingerprint,
                first_seen: 0,
                last_seen: 0,
                source: HostKeySource::FirstUse,
            },
        }
    } else {
        HostKeyPromptKind::Unknown
    };
    SessionPrompt::HostKey(HostKeyPrompt {
        endpoint,
        presented: presented(NEW_KEY),
        kind,
        hop: None,
        respond,
    })
}

fn host_key_hop_prompt() -> SessionPrompt {
    let endpoint = HostKeyEndpoint::new("bastion-east.example.net", 22);
    let (respond, _answers) = tokio_mpsc::channel(1);
    SessionPrompt::HostKey(HostKeyPrompt {
        endpoint,
        presented: presented(NEW_KEY),
        kind: HostKeyPromptKind::Unknown,
        hop: Some(Box::new(nsn_backend::HopLabel {
            name: "Bastion East".to_owned(),
            index: 1,
            total: 3,
        })),
        respond,
    })
}

/// Tabs that show canned router output; the first can ask a question.
struct FakeTabs {
    scene: Scene,
    opened: Cell<usize>,
    sessions: RefCell<Vec<TabEventSender>>,
    /// The answer ends of holds, kept so that a hold stays open.
    holds: RefCell<Vec<tokio_mpsc::Receiver<GuardAnswer>>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let index = self.opened.get();
        self.opened.set(index + 1);
        if matches!(request.target, ConnectTarget::LocalShell { .. }) {
            request.model.lock().feed(LOCAL_OUTPUT.as_bytes());
            events.send(TabEvent::Title(LOCAL_TITLE.to_owned()));
        } else {
            request.model.lock().feed(OUTPUT.as_bytes());
            // A device's own title never renames a saved session's tab.
            events.send(TabEvent::Title("RP/0/RP0/CPU0:core-rtr-01".to_owned()));
            if self.scene == Scene::StatusFwdDots {
                // Two per-session port forwards ride on the session.
                let stats = Arc::new(SessionStats::default());
                stats.set_forwards(vec![
                    ActiveForward {
                        name: "Web UI".to_owned(),
                        spec: "L 127.0.0.1:8443 -> 10.0.0.9:443".to_owned(),
                    },
                    ActiveForward {
                        name: "Syslog".to_owned(),
                        spec: "R 0.0.0.0:5140 -> 127.0.0.1:514".to_owned(),
                    },
                ]);
                events.send(TabEvent::Stats(stats));
            }
            if self.scene == Scene::TerminalDropUpload {
                // Where the device's shell says it is: dropped files go there.
                events.send(TabEvent::WorkingDirectory(
                    "file://core-rtr-01/home/admin/configs".to_owned(),
                ));
            }
            if matches!(
                self.scene,
                Scene::BadgeRec
                    | Scene::SessionDetailsRecording
                    | Scene::LogStart
                    | Scene::BadgeLog
                    | Scene::SessionDetailsLog
            ) {
                // The shell needs the backend's session id to record or log
                // this tab.
                events.send(TabEvent::SessionId(SessionId::new("sess-core-rtr-01")));
            }
        }
        events.send(TabEvent::Running);
        events.send(TabEvent::Output);
        if index == 0 && self.scene == Scene::ReconnectBanner {
            // The first session was up and its transport broke.
            events.send(TabEvent::ConnectionLost(
                "The connection was lost".to_owned(),
            ));
        }
        if index == 0 {
            let prompt = match self.scene {
                Scene::HostKeyChanged => Some(host_key_prompt(true)),
                Scene::HostKeyNew => Some(host_key_prompt(false)),
                Scene::HostKeyHop => Some(host_key_hop_prompt()),
                Scene::GuardHold => {
                    let (respond, answers) = tokio_mpsc::channel(1);
                    self.holds.borrow_mut().push(answers);
                    events.send(TabEvent::GuardHold(TabGuardHold(GuardPrompt {
                        line: "shutdown".to_owned(),
                        rule: "iface:core-rtr-01:GigabitEthernet1/0/24 carries this session and VLAN 10 has no spanning-tree alternate; this command will sever the session".to_owned(),
                        objects: vec!["iface:core-rtr-01:GigabitEthernet1/0/24".to_owned()],
                        block_lines: 1,
                        respond,
                    })));
                    None
                }
                Scene::Password => {
                    let (respond, _answers) = tokio_mpsc::channel::<Secret<String>>(1);
                    Some(SessionPrompt::Secret(SecretPrompt {
                        kind: SecretPromptKind::Password,
                        message: "Password for admin@core-rtr-01.example.net".to_owned(),
                        echo: false,
                        respond,
                    }))
                }
                _ => None,
            };
            if let Some(prompt) = prompt {
                events.send(TabEvent::Prompt(TabPrompt(prompt)));
            }
        }
        self.sessions.borrow_mut().push(events);
        Ok(mpsc::channel().0)
    }
}

fn reply<T: Send + 'static>(value: T) -> oneshot::Receiver<T> {
    let (sender, receiver) = oneshot::channel();
    let _ = sender.send(value);
    receiver
}

/// A serial port source with two representative console adapters, for the
/// serial-form gallery scenes (`docs/11` M2-T7).
struct FakeSerialPortSource;

impl nsn_ui::serial_source::SerialPortSource for FakeSerialPortSource {
    fn list(&self) -> nsn_ui::sessions_source::SourceReply<Vec<nsn_core::SerialPortInfo>> {
        let (sender, receiver) = oneshot::channel();
        let _ = sender.send(Ok(
            nsn_ui::serial_source::FakeSerialPortSource::seeded_list(),
        ));
        receiver
    }
}

/// An unlocked vault that accepts anything, or no vault yet.
struct FakeVault {
    exists: bool,
}

impl VaultSource for FakeVault {
    fn info(&self) -> VaultReply<VaultInfo> {
        reply(Ok(VaultInfo {
            state: VaultState {
                exists: self.exists,
                unlocked: self.exists,
                device_key_enabled: false,
            },
            device_key: DeviceKeyAvailability::Available,
        }))
    }

    fn create(
        &self,
        _password: Secret<String>,
        _remember: bool,
    ) -> VaultReply<Option<VaultFailure>> {
        reply(Ok(None))
    }

    fn unlock(
        &self,
        _password: Secret<String>,
        _remember: bool,
    ) -> VaultReply<Option<VaultFailure>> {
        reply(Ok(None))
    }

    fn change_password(&self, _current: Secret<String>, _new: Secret<String>) -> VaultReply<()> {
        reply(Ok(()))
    }

    fn set_remember(&self, _remember: bool) -> VaultReply<()> {
        reply(Ok(()))
    }

    fn lock(&self) -> VaultReply<()> {
        reply(Ok(()))
    }

    fn wipe(&self) -> VaultReply<()> {
        reply(Ok(()))
    }

    fn watch(&self, _changes: EventSender<()>) {}
}

fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
    Folder {
        id: id.to_owned(),
        name: name.to_owned(),
        parent_id: parent.map(str::to_owned),
        position: 0,
        created_at: 0,
        updated_at: 0,
    }
}

fn saved(id: &str, name: &str, folder: Option<&str>, host: &str) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: name.to_owned(),
        folder_id: folder.map(str::to_owned),
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some(host.to_owned()),
        port: Some(22),
        credential_profile_id: Some("p1".to_owned()),
        credential_override_id: None,
        jump_host_id: None,
        jump_session_id: None,
        jump_direct: false,
        sftp_start_path: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: Some(10_000),
        local_echo: false,
        auto_reconnect: false,
        reconnect_delay: None,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        console_protocol: None,
        console_profile_id: None,
        console_legacy_algorithms: false,
        telnet_auto_login: false,
        serial_device: None,
        serial_baud_rate: None,
        serial_data_bits: None,

        serial_parity: None,

        serial_stop_bits: None,
        serial_flow_control: None,

        legacy_algorithms: false,
        keepalive_seconds: Some(30),
        auto_commands: None,
        osc52_policy: Osc52Policy::Disabled,
        log_to_file: false,
        record: false,
        agent_forwarding: false,
        favorite: false,
        created_at: 0,
        updated_at: 0,
    }
}

/// A recent connection of saved session `id`.
fn recent(id: &str, host: &str, seconds_ago: i64) -> nsn_backend::RecentConnection {
    nsn_backend::RecentConnection {
        key: id.to_owned(),
        saved_session_id: Some(id.to_owned()),
        host: host.to_owned(),
        port: 22,
        user: None,
        credential_profile_id: None,
        connected_at: unix_now() - seconds_ago,
    }
}

/// A connection that was typed into Quick connect, `seconds_ago` ago.
fn typed_recent(user: &str, host: &str, seconds_ago: i64) -> nsn_backend::RecentConnection {
    nsn_backend::RecentConnection {
        key: format!("ssh:{user}:22"),
        saved_session_id: None,
        host: host.to_owned(),
        port: 22,
        user: Some(user.to_owned()),
        credential_profile_id: Some("p1".to_owned()),
        connected_at: unix_now() - seconds_ago,
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// A catalogue of folders and sessions that never changes, or an empty one.
struct FakeCatalog {
    empty: bool,
}

impl SessionsSource for FakeCatalog {
    fn load(&self) -> SourceReply<CatalogData> {
        if self.empty {
            return reply(Ok(CatalogData::default()));
        }
        reply(Ok(CatalogData {
            snapshot: SessionCatalogSnapshot {
                folders: vec![
                    folder("core", "Core", None),
                    folder("edge", "Edge", None),
                    folder("lab", "Lab", None),
                ],
                sessions: vec![
                    SavedSession {
                        // The reconnect-banner scene needs a session that reconnects.
                        auto_reconnect: true,
                        // Long enough that the banner is still up when the scene is looked at.
                        reconnect_delay: Some(60),
                        ..saved("s1", "core-rtr-01", Some("core"), "core-rtr-01.example.net")
                    },
                    SavedSession {
                        favorite: true,
                        ..saved("s2", "core-rtr-02", Some("core"), "core-rtr-02.example.net")
                    },
                    saved("s3", "core-rr-01", Some("core"), "core-rr-01.example.net"),
                    SavedSession {
                        console_host: Some("oob-ts-01.example.net".to_owned()),
                        console_port: Some(3001),
                        console_protocol: Some(SessionProtocol::Ssh),
                        ..saved("s4", "pe-avl-01", Some("edge"), "pe-avl-01.example.net")
                    },
                    saved("s5", "pe-avl-02", Some("edge"), "pe-avl-02.example.net"),
                    saved("s6", "pe-clt-01", Some("edge"), "pe-clt-01.example.net"),
                    saved("s7", "xrd-lab-1", Some("lab"), "xrd-lab-1.example.net"),
                    saved("s8", "xrd-lab-2", Some("lab"), "xrd-lab-2.example.net"),
                ],
                recents: vec![
                    recent("s1", "core-rtr-01.example.net", 120),
                    typed_recent("noc", "oob-gw.example.net", 3_600 * 3),
                    recent("s4", "pe-avl-01.example.net", 3_600 * 30),
                ],
                jump_hosts: vec![
                    nsn_core::JumpHost {
                        id: "j1".to_owned(),
                        name: "bastion-east".to_owned(),
                        host: "bastion-east.example.net".to_owned(),
                        port: 22,
                        credential_profile_id: Some("p1".to_owned()),
                        parent_jump_host_id: None,
                        position: 0,
                        created_at: 0,
                        updated_at: 0,
                    },
                    nsn_core::JumpHost {
                        id: "j2".to_owned(),
                        name: "dc-jump-02".to_owned(),
                        host: "10.200.0.2".to_owned(),
                        port: 2222,
                        credential_profile_id: Some("p1".to_owned()),
                        parent_jump_host_id: Some("j1".to_owned()),
                        position: 1,
                        created_at: 0,
                        updated_at: 0,
                    },
                ],
            },
            profiles: vec![CredentialProfile {
                id: "p1".to_owned(),
                name: "NOC admin".to_owned(),
                kind: CredentialKind::Key,
                username: Some("admin".to_owned()),
                vault_record_id: None,
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: Some("j1".to_owned()),
                jump_session_id: None,
                certificate_public_key: None,
                settings: nsn_core::ProfileSettings {
                    default_port: Some(2222),
                    keepalive_seconds: Some(60),
                    scrollback_lines: Some(50_000),
                    font_size: Some(12),
                    ..nsn_core::ProfileSettings::default()
                },
                created_at: 0,
                updated_at: 0,
            }],
        }))
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        reply(Ok("saved".to_owned()))
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn remove_recent(&self, _key: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_session(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_folder(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete_profile(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }
}

/// A few snippets for the popover: plain, in a folder, with line breaks and
/// limited to the host of the active tab.
struct FakeSnippets;

impl SnippetsSource for FakeSnippets {
    fn list(&self) -> SourceReply<Vec<Snippet>> {
        let snippet =
            |id: &str, name: &str, body: &str, folder: Option<&str>, host: Option<&str>| Snippet {
                id: id.to_owned(),
                name: name.to_owned(),
                body: body.to_owned(),
                folder: folder.map(str::to_owned),
                host_filter: host.map(str::to_owned),
            };
        reply(Ok(vec![
            snippet(
                "a",
                "BGP summary",
                "show bgp ipv4 unicast summary",
                Some("Cisco"),
                None,
            ),
            snippet("b", "Clock", "show clock", None, None),
            snippet(
                "c",
                "Interfaces up",
                "show ip interface brief | include up",
                Some("Cisco"),
                None,
            ),
            snippet(
                "d",
                "Save config",
                "copy running-config startup-config\n",
                Some("Cisco"),
                Some("core-rtr-01.example.net"),
            ),
            snippet("e", "Version", "show version", None, None),
        ]))
    }

    fn save(&self, _id: Option<&str>, _draft: SnippetDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }
}

/// One output event of the fake playback.
fn rec_event(elapsed_ms: u64, text: &str) -> PlaybackEvent {
    PlaybackEvent {
        elapsed_ms,
        kind: PlaybackEventKind::Output(text.as_bytes().to_vec()),
    }
}

/// Recordings held in memory: two finished rows for the catalogue, a start
/// that succeeds, and a scripted `show version` for the player.
struct FakeRecordings;

impl FakeRecordings {
    /// The catalogue's first row, as the scenes open it.
    fn sample() -> Recording {
        Recording {
            id: "r1".to_owned(),
            name: "core-rtr-01".to_owned(),
            session_id: None,
            path: "/recordings/r1.cast".to_owned(),
            started_at: 1_765_000_000,
            ended_at: Some(1_765_000_075),
            size_bytes: 4_300,
            duration_ms: 75_000,
            columns: 80,
            rows: 24,
        }
    }
}

impl RecordingSource for FakeRecordings {
    fn list(&self) -> SourceReply<Vec<Recording>> {
        reply(Ok(vec![
            Self::sample(),
            Recording {
                id: "r2".to_owned(),
                name: "edge-fw".to_owned(),
                started_at: 1_764_000_000,
                ended_at: Some(1_764_000_042),
                size_bytes: 2_850,
                duration_ms: 42_000,
                ..Self::sample()
            },
        ]))
    }

    fn playback(&self, _id: &str) -> SourceReply<PlaybackData> {
        reply(Ok(PlaybackData {
            recording: Self::sample(),
            columns: 80,
            rows: 24,
            events: vec![
                rec_event(
                    0,
                    "\x1b[32mRP/0/RP0/CPU0:core-rtr-01#\x1b[0m show version\r\n",
                ),
                rec_event(
                    500,
                    "Cisco IOS XR Software, Version 7.9.2 [Default]\r\n\
                     Copyright (c) 2022 by Cisco Systems, Inc.\r\n\r\n\
                     ROM: BYIM System Bootstrap, Version 1.0\r\n",
                ),
                rec_event(
                    1_200,
                    "core-rtr-01 uptime is 41 weeks, 2 days, 6 hours, 14 minutes\r\n\r\n\
                     RP/0/RP0/CPU0 processor with 8192K bytes of memory.\r\n\
                     1 Gigabit Ethernet interface, 2 Ten Gigabit Ethernet interfaces.\r\n",
                ),
                rec_event(2_000, "\x1b[32mRP/0/RP0/CPU0:core-rtr-01#\x1b[0m "),
            ],
        }))
    }

    fn start(
        &self,
        _session: &SessionId,
        name: String,
        columns: u16,
        rows: u16,
    ) -> SourceReply<Recording> {
        reply(Ok(Recording {
            id: "r-live".to_owned(),
            name,
            session_id: None,
            path: "/recordings/r-live.cast".to_owned(),
            started_at: 1_765_100_000,
            ended_at: None,
            size_bytes: 0,
            duration_ms: 0,
            columns,
            rows,
        }))
    }

    fn stop(&self, _session: &SessionId) -> SourceReply<Option<Recording>> {
        reply(Ok(None))
    }

    fn rename(&self, _id: &str, _name: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn export(&self, _id: &str, _destination: &std::path::Path) -> SourceReply<()> {
        reply(Ok(()))
    }
}

/// Broadcast Command results held in memory: five finished targets, one held
/// by Session Guard and one left out (`docs/11` M2-T12).
struct FakeBulk;

impl BulkSource for FakeBulk {
    fn run(&self, _request: BulkRequest) -> SourceReply<tokio_mpsc::Receiver<BulkEvent>> {
        let (events, receiver) = tokio_mpsc::channel(16);
        let result = |id: &str, name: &str, outcome: BulkOutcome, output: &str| {
            BulkEvent::Finished(BulkResult {
                session_id: id.to_owned(),
                name: name.to_owned(),
                host: format!("{name}.example.net"),
                outcome,
                output: output.to_owned(),
                truncated: false,
                elapsed: Duration::from_millis(800),
            })
        };
        let script = [
            result(
                "s1",
                "core-rtr-01",
                BulkOutcome::Success,
                "Cisco IOS XE Software, Version 17.09.04a\nuptime is 41 weeks, 2 days\n",
            ),
            result(
                "s2",
                "core-rtr-02",
                BulkOutcome::Success,
                "Cisco IOS XE Software, Version 17.09.04a\n",
            ),
            result("s3", "core-rr-01", BulkOutcome::AuthFailed, ""),
            result("s5", "pe-avl-02", BulkOutcome::Timeout, ""),
            result(
                "s6",
                "pe-clt-01",
                BulkOutcome::Error(
                    "Could not connect: pe-clt-01.example.net refused the connection.".to_owned(),
                ),
                "",
            ),
            BulkEvent::Held {
                session_id: "s7".to_owned(),
                name: "xrd-lab-1".to_owned(),
                reason: "Session Guard holds a command that shuts an interface".to_owned(),
            },
            BulkEvent::Excluded {
                session_id: "s4".to_owned(),
                name: "pe-avl-01".to_owned(),
                reason: "console has no exec channel".to_owned(),
            },
        ];
        for event in script {
            let _ = events.try_send(event);
        }
        reply(Ok(receiver))
    }

    fn export(&self, _path: &Path, _text: String) -> SourceReply<()> {
        reply(Ok(()))
    }
}

/// Session logs held in memory: two finished files for the settings page and
/// a start that succeeds (`docs/11` M2-T11).
struct FakeSessionLogs;

impl FakeSessionLogs {
    /// The first row, as the settings page lists it.
    fn sample() -> LogFile {
        LogFile {
            name: "core-rtr-01-20251206-093000.log".to_owned(),
            path: "/session-logs/core-rtr-01-20251206-093000.log".to_owned(),
            size_bytes: 18_400,
            modified_at: 1_765_011_000,
        }
    }
}

impl SessionLogSource for FakeSessionLogs {
    fn files(&self, _directory: Option<&str>) -> SourceReply<Vec<LogFile>> {
        reply(Ok(vec![
            Self::sample(),
            LogFile {
                name: "edge-fw-20251205-141500.ansi.log".to_owned(),
                path: "/session-logs/edge-fw-20251205-141500.ansi.log".to_owned(),
                size_bytes: 6_150,
                modified_at: 1_764_951_300,
            },
        ]))
    }

    fn start(&self, _session: &SessionId, request: LogRequest) -> SourceReply<SessionLog> {
        reply(Ok(SessionLog {
            name: format!("{}-20251206-100000.log", request.name),
            path: format!("/session-logs/{}-20251206-100000.log", request.name),
            format: request.format,
            timestamps: request.timestamps,
            started_at: 1_765_014_000,
            size_bytes: 0,
        }))
    }

    fn stop(&self, _session: &SessionId) -> SourceReply<Option<SessionLog>> {
        reply(Ok(Some(SessionLog {
            name: "core-rtr-01-20251206-100000.log".to_owned(),
            path: "/session-logs/core-rtr-01-20251206-100000.log".to_owned(),
            format: SessionLogFormat::Plain,
            timestamps: true,
            started_at: 1_765_014_000,
            size_bytes: 1_240,
        })))
    }

    fn delete(&self, _directory: Option<&str>, _name: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn export(
        &self,
        _directory: Option<&str>,
        _name: &str,
        _destination: &std::path::Path,
    ) -> SourceReply<()> {
        reply(Ok(()))
    }
}

/// What the scene does once the window is up.
// One arm per scene reads best as one function.
#[allow(clippy::too_many_lines)]
fn act(
    scene: Scene,
    skin: Skin,
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let select = |shell: &ShellView, row: &str, cx: &mut gpui::Context<ShellView>| {
        if let Some(sidebar) = shell.sidebar() {
            sidebar.update(cx, |sidebar, cx| sidebar.select(row, cx));
        }
    };
    match scene {
        Scene::SessionForm => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::EditSelection, window, cx);
        }
        Scene::SessionFormConnection => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::EditSelection, window, cx);
            if let Some(dialog) = shell.session_dialog() {
                dialog.update(cx, |dialog, _| {
                    assert!(dialog.pages().select_label("Connection"));
                });
            }
        }
        Scene::FolderForm => shell.perform(ChromeAction::NewFolder, window, cx),
        Scene::SessionFormTerminal | Scene::SessionFormInherit => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::EditSelection, window, cx);
            fill_session_form(scene == Scene::SessionFormInherit, shell, cx);
        }
        Scene::SessionFormForwards => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::EditSelection, window, cx);
            if let Some(dialog) = shell.session_dialog() {
                dialog.update(cx, |dialog, _| {
                    assert!(dialog.pages().select_label("Forwards"));
                });
            }
        }
        Scene::TunnelsPopover | Scene::TunnelMenu => {
            if let Some(view) = shell.tunnels_view() {
                view.update(cx, |view, cx| view.toggle(window, cx));
            }
        }
        Scene::SessionFormTelnet => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::EditSelection, window, cx);
            if let Some(dialog) = shell.session_dialog() {
                dialog.update(cx, |dialog, cx| {
                    dialog
                        .protocol_picker()
                        .update(cx, |picker, cx| picker.choose("telnet", cx));
                    dialog.toggle_telnet_auto_login(cx);
                });
            }
        }
        Scene::SessionFormConsole => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::EditSelection, window, cx);
            if let Some(dialog) = shell.session_dialog() {
                dialog.update(cx, |dialog, cx| {
                    assert!(dialog.pages().select_label("Console"));
                    dialog
                        .console_host_field()
                        .update(cx, |field, cx| field.set_text("oob-ts-01.example.net", cx));
                    dialog
                        .console_port_field()
                        .update(cx, |field, cx| field.set_text("3001", cx));
                    dialog
                        .console_auth_picker()
                        .update(cx, |picker, cx| picker.choose("p1", cx));
                });
            }
        }
        Scene::SessionFormSerial => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::EditSelection, window, cx);
            if let Some(dialog) = shell.session_dialog() {
                dialog.update(cx, |dialog, dialog_cx| {
                    dialog
                        .protocol_picker()
                        .update(dialog_cx, |picker, picker_cx| {
                            picker.choose("serial", picker_cx);
                        });
                    // Show the Serial page, where the line settings live.
                    assert!(dialog.pages().select_label("Serial"));
                });
            }
        }
        Scene::ProfileForm | Scene::ProfileFormConnection | Scene::ProfileFormTerminal => {
            shell.perform(ChromeAction::NewProfile, window, cx);
            let page = match scene {
                Scene::ProfileFormConnection => "Connection",
                Scene::ProfileFormTerminal => "Terminal",
                _ => "General",
            };
            show_profile_page(page, shell, cx);
        }
        Scene::QuickConnect
        | Scene::QuickConnectTelnet
        | Scene::QuickConnectSerial
        | Scene::QuickConnectRecent => {
            shell.perform(ChromeAction::QuickConnect, window, cx);
            if scene == Scene::QuickConnectTelnet
                && let Some(quick) = shell.quick_connect_dialog()
            {
                quick.update(cx, |quick, cx| {
                    quick
                        .protocol_picker()
                        .update(cx, |picker, cx| picker.choose("telnet", cx));
                    quick.toggle_auto_login();
                });
            }
            if scene == Scene::QuickConnectSerial
                && let Some(dialog) = shell.quick_connect_dialog()
            {
                dialog.update(cx, |dialog, dialog_cx| {
                    dialog
                        .protocol_picker()
                        .update(dialog_cx, |picker, picker_cx| {
                            picker.choose("serial", picker_cx);
                        });
                });
            }
        }
        Scene::TabConsolePill => {
            shell.open_target(
                ConnectTarget::Console {
                    backend: BackendIdentity::Local,
                    host: "oob-ts-01.example.net".to_owned(),
                    port: 3001,
                    transport: nsn_core::ConsoleTransport::Ssh,
                    credential: Some(nsn_core::CredentialRef::from("p1")),
                    legacy_algorithms: false,
                    wake_delay_ms: 300,
                },
                "pe-avl-01 — console",
                window,
                cx,
            );
        }
        Scene::SidebarSearch => {
            if let Some(sidebar) = shell.sidebar() {
                let field = sidebar.read(cx).search_field();
                field.update(cx, |field, cx| field.set_text("core", cx));
            }
        }
        Scene::SidebarMulti => {
            if let Some(sidebar) = shell.sidebar() {
                sidebar.update(cx, |sidebar, cx| {
                    sidebar.select("session:s1", cx);
                    sidebar.toggle_selected("session:s4", cx);
                    sidebar.toggle_selected("session:s7", cx);
                });
            }
        }
        Scene::SidebarMenu
        | Scene::SidebarFolderMenu
        | Scene::SidebarRecentMenu
        | Scene::SidebarEmptyMenu => {
            let (row, at) = match scene {
                Scene::SidebarFolderMenu => (Some("folder:lab"), sidebar_point(skin, true)),
                Scene::SidebarRecentMenu => (Some("recent:s1"), recent_point(skin)),
                Scene::SidebarEmptyMenu => (None, sidebar_point(skin, true)),
                _ => (Some("session:s4"), sidebar_point(skin, false)),
            };
            if let Some(sidebar) = shell.sidebar() {
                sidebar.update(cx, |sidebar, cx| {
                    if let Some(row) = row {
                        sidebar.select(row, cx);
                    }
                    cx.emit(SidebarEvent::ContextMenu {
                        id: row.map(str::to_owned),
                        position: at,
                    });
                });
            }
        }
        Scene::SidebarTopologies
        | Scene::TopologyMenu
        | Scene::TopologyFolderMenu
        | Scene::TopologyNew => topology_scene(scene, skin, shell, window, cx),
        Scene::TopologyUnsaved => {
            shell.open_unsaved_topology(discovered_topology(), window, cx);
        }
        Scene::TopologyTabNoPreview | Scene::TopologyExportMenu => shell.open_topology(
            TopologyLocation::Library("Sites/dc1.drawio".to_owned()),
            window,
            cx,
        ),
        Scene::SidebarHidden => shell.perform(ChromeAction::ToggleSidebar, window, cx),
        Scene::SidebarCollapsed => {
            if let Some(sidebar) = shell.sidebar() {
                sidebar.update(cx, |sidebar, cx| sidebar.toggle_section("recent", cx));
            }
        }
        Scene::CommandWarning | Scene::CommandWarningIndicator => {
            type_reload(scene == Scene::CommandWarning, shell, cx);
        }
        Scene::IdleCountdown => {
            cx.set_global(nsn_ui::idle::LockCountdown(Some(24)));
            cx.notify();
        }
        Scene::EnrichMac
        | Scene::EnrichIp
        | Scene::EnrichCidr
        | Scene::EnrichInterface
        | Scene::TokenMenu => {
            if scene == Scene::EnrichInterface {
                // As if the user had configured both integrations, so the
                // card shows what those sources answer.
                let mut settings = shell.terminal_settings().clone();
                "https://crawler.lab.example.net".clone_into(&mut settings.enrich.crawler_url);
                "https://netbox.lab.example.net".clone_into(&mut settings.enrich.netbox_url);
                "tok0_live_read_only".clone_into(&mut settings.enrich.netbox_api_token);
                shell.apply_terminal_settings(settings, cx);
            }
            print_identifiers(shell, cx);
        }
        Scene::Delete => {
            select(shell, "session:s1", cx);
            shell.perform(ChromeAction::DeleteSelection, window, cx);
        }
        Scene::Details | Scene::SessionDetailsChain => {
            shell.perform(ChromeAction::ShowSessionDetails, window, cx);
        }
        Scene::HostKeyPopover => shell.perform(ChromeAction::ShowHostKey, window, cx),
        Scene::Menu => {
            // The macOS skin draws this menu where the host has no menu bar.
            shell.set_native_menu_bar(false, cx);
        }
        Scene::VaultCreate => shell.perform(ChromeAction::CreateVault, window, cx),
        Scene::ContextMenu => open_context_menu(skin, shell, window, cx),
        Scene::TerminalMenu | Scene::TerminalMenuLink => {
            right_click_terminal(scene == Scene::TerminalMenuLink, shell, window, cx);
        }
        Scene::Palette => shell.perform(ChromeAction::CommandPalette, window, cx),
        Scene::MenuTools => {
            shell.set_native_menu_bar(false, cx);
            shell.perform(ChromeAction::OpenMenu, window, cx);
        }
        Scene::PaletteHistory => {
            for action in [
                ChromeAction::Snippets,
                ChromeAction::QuickConnect,
                ChromeAction::SplitHorizontal,
            ] {
                History::record(cx, ItemKey::Action(action));
            }
            shell.perform(ChromeAction::CommandPalette, window, cx);
        }
        Scene::ImportDialog | Scene::ImportProgress | Scene::ImportResults => {
            let preview =
                nsn_import::parse_securecrt(SECURECRT_EXPORT).expect("a SecureCRT export");
            shell.show_import(
                nsn_import::Source::SecureCrt,
                "/home/casey/Documents/securecrt-sessions.xml".into(),
                preview,
                None,
                window,
                cx,
            );
            if scene != Scene::ImportDialog
                && let Some(dialog) = shell.import_dialog()
            {
                dialog.update(cx, |dialog, dialog_cx| dialog.start(window, dialog_cx));
            }
        }
        Scene::NetStacksPassword | Scene::NetStacksPreview | Scene::NetStacksResults => {
            shell.show_netstacks_import(NETSTACKS_DATABASE.into(), window, cx);
            if scene != Scene::NetStacksPassword
                && let Some(dialog) = shell.netstacks_import_dialog()
            {
                dialog.update(cx, |dialog, dialog_cx| {
                    dialog
                        .password_field()
                        .update(dialog_cx, |field, field_cx| {
                            field.set_text(NETSTACKS_PASSWORD, field_cx);
                        });
                    dialog.submit(window, dialog_cx);
                });
            }
        }
        Scene::FirstRunImport => shell.show_netstacks_offer(NETSTACKS_DATABASE.into(), window, cx),
        // The palette opens once the layouts have been asked for, so its query is typed later.
        Scene::PaletteSettingsHit | Scene::PaletteQuery => {
            shell.perform(ChromeAction::CommandPalette, window, cx);
        }
        Scene::Snippets | Scene::SnippetForm => shell.perform(ChromeAction::Snippets, window, cx),
        Scene::PasteReviewPresets => {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                "! uplink\ninterface Gi0/1  \n  description core\n\n\n  no shutdown  \n".to_owned(),
            ));
            shell.perform(ChromeAction::Paste, window, cx);
            shell
                .paste_picker()
                .update(cx, |picker, cx| picker.choose("ios-clean", cx));
        }
        Scene::TabMenu => open_tab_menu(shell, window, cx),
        Scene::Split => split_panes(shell, window, cx),
        Scene::PaneMenu => {
            split_panes(shell, window, cx);
            open_pane_menu(shell, window, cx);
        }
        Scene::FilesTab
        | Scene::FilesMenu
        | Scene::FilesPathEntry
        | Scene::FilesTransfers
        | Scene::FilesConflict
        | Scene::FilesDrop => shell.perform(ChromeAction::OpenFileBrowser, window, cx),
        Scene::BadgeRec | Scene::SessionDetailsRecording => {
            // The fake answers at once, so the badge is up by the next frame.
            shell.perform(ChromeAction::StartRecording, window, cx);
        }
        Scene::LogStart | Scene::BadgeLog | Scene::SessionDetailsLog => {
            // The modal asks for the name, the format and the timestamps; the
            // badge scenes confirm it further down.
            shell.perform(ChromeAction::StartSessionLog, window, cx);
        }
        Scene::BroadcastDialog | Scene::BroadcastResults => {
            if let Some(sidebar) = shell.sidebar() {
                sidebar.update(cx, |sidebar, cx| {
                    sidebar.select("session:s1", cx);
                    for id in ["s2", "s3", "s4", "s5", "s6", "s7"] {
                        sidebar.toggle_selected(&format!("session:{id}"), cx);
                    }
                });
            }
            shell.perform(ChromeAction::BroadcastCommand, window, cx);
            if let Some(dialog) = shell.broadcast_dialog() {
                let area = dialog.read(cx).command_area();
                area.update(cx, |area, area_cx| area.set_text("show version", area_cx));
            }
        }
        Scene::MultiSendConfirm | Scene::TabMultiSend => {
            shell.perform(ChromeAction::ToggleMultiSend, window, cx);
        }
        Scene::PlaybackTab => {
            shell.open_playback(&FakeRecordings::sample(), window, cx);
        }
        Scene::None
        | Scene::TerminalDropUpload
        | Scene::BadgeVia
        | Scene::StatusFwdDots
        | Scene::TerminalHighlight
        | Scene::HighlightTooltip
        | Scene::Drop
        | Scene::SidebarDrag
        | Scene::SidebarHover
        | Scene::SidebarAutoHide
        | Scene::TabDrop
        | Scene::HostKeyChanged
        | Scene::HostKeyNew
        | Scene::HostKeyHop
        | Scene::Password
        | Scene::GuardHold
        | Scene::ReconnectBanner
        | Scene::SidebarConsoleIcon
        | Scene::Settings(_) => {}
    }
}

/// Confirm the Broadcast confirm that is open, as a click on its button does.
fn confirm_multi_send(
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    if let Some(dialog) = shell.multi_send_dialog() {
        let modal = dialog.read(cx).modal();
        modal.update(cx, |modal, modal_cx| modal.confirm(window, modal_cx));
    }
}

/// Show the page labelled `page` of the open profile form.
fn show_profile_page(page: &str, shell: &ShellView, cx: &mut gpui::Context<ShellView>) {
    if let Some(dialog) = shell.profile_dialog() {
        dialog.update(cx, |dialog, _| {
            assert!(dialog.pages().select_label(page));
        });
    }
}

/// Show the session form's Terminal page: inheriting from a profile, or with its own values.
fn fill_session_form(inherit: bool, shell: &ShellView, cx: &mut gpui::Context<ShellView>) {
    let Some(dialog) = shell.session_dialog() else {
        return;
    };
    dialog.update(cx, |dialog, cx| {
        assert!(dialog.pages().select_label("Terminal"));
        if inherit {
            dialog
                .auth_picker()
                .update(cx, |picker, cx| picker.choose("p1", cx));
        } else {
            dialog.toggle_local_echo(cx);
            for command in ["terminal length 0", "show clock"] {
                dialog
                    .command_field()
                    .update(cx, |field, cx| field.set_text(command, cx));
                dialog.add_typed_command(cx);
            }
        }
    });
}

/// Right-click the second tab, as the pointer does: it is selected and its menu opens.
fn open_tab_menu(
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let second = shell.tab_strip().read(cx).tabs().get(1).map(|tab| tab.id);
    let viewport = window.viewport_size();
    let at = gpui::point(viewport.width * 0.5, px(44.));
    if let Some(id) = second {
        shell
            .tab_strip()
            .update(cx, |strip, cx| strip.open_menu(id, at, cx));
    }
}

/// Three panes: the first tab split side by side, then with one across the bottom.
fn split_panes(
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    shell.perform(ChromeAction::SplitHorizontal, window, cx);
    shell.perform(ChromeAction::SplitTwoPlusOne, window, cx);
}

/// Open the menu of the first pane of the split.
fn open_pane_menu(
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let viewport = window.viewport_size();
    let at = gpui::point(viewport.width * 0.4, viewport.height * 0.3);
    if let Some(header) = shell.pane_headers(cx).first() {
        shell.open_pane_menu(header.pane, at, window, cx);
    }
}

/// Press on the third tab and drag, leaving the button down: over the right
/// half of the terminal area (`over_area`), or over the first tab.
fn drag_tab(skin: Skin, over_area: bool, window: &mut gpui::Window, cx: &mut App) {
    let viewport = window.viewport_size();
    let (third, first) = tab_points(skin);
    let from = gpui::point(px(third.0), px(third.1));
    let to = if over_area {
        gpui::point(viewport.width * 0.75, viewport.height * 0.5)
    } else {
        gpui::point(px(first.0), px(first.1))
    };
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }),
        PlatformInput::MouseMove(MouseMoveEvent {
            position: from + gpui::point(px(6.), px(6.)),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }),
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }),
    ] {
        window.dispatch_event(event, cx);
    }
}

/// Where the sidebar's rows are, as the skin lays it out in the gallery's
/// window: the "pe-avl-01" row, or the "Lab" folder, for the scenes that
/// open a menu or drag a row.
fn sidebar_point(skin: Skin, folder: bool) -> gpui::Point<gpui::Pixels> {
    let (session, lab) = match skin {
        Skin::MacOs => (499., 589.),
        Skin::Windows11 => (545., 653.),
        Skin::Gnome => (608., 722.),
    };
    gpui::point(px(110.), px(if folder { lab } else { session }))
}

/// Where the first Recent row ("core-rtr-01") is, for the scene that opens its menu.
fn recent_point(skin: Skin) -> gpui::Point<gpui::Pixels> {
    let y = match skin {
        Skin::MacOs => 222.,
        Skin::Windows11 => 218.,
        Skin::Gnome => 257.,
    };
    gpui::point(px(110.), px(y))
}

/// Press on a session row and drag it over a folder, leaving the button down.
fn drag_sidebar_row(skin: Skin, window: &mut gpui::Window, cx: &mut App) {
    let from = sidebar_point(skin, false);
    let to = sidebar_point(skin, true);
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }),
        PlatformInput::MouseMove(MouseMoveEvent {
            position: from + gpui::point(px(6.), px(6.)),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }),
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }),
    ] {
        window.dispatch_event(event, cx);
    }
}

/// Where the third and the first tab are in a 1200 x 760 window, as the skin
/// lays the strip out, for the scenes that drag a tab.
const fn tab_points(skin: Skin) -> ((f32, f32), (f32, f32)) {
    match skin {
        Skin::MacOs => ((763., 31.), (558., 31.)),
        Skin::Windows11 => ((440., 23.), (153., 23.)),
        Skin::Gnome => ((675., 24.), (365., 24.)),
    }
}

/// Open the window's context menu over the terminal: the Edit actions from the
/// action model (Cut is disabled over a terminal), Find, a check item and a
/// submenu of the split layouts.
fn open_context_menu(
    skin: Skin,
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let state = shell.menu_state(window, cx);
    let mut items = context_items(
        &[
            &[
                ChromeAction::Cut,
                ChromeAction::Copy,
                ChromeAction::Paste,
                ChromeAction::SelectAll,
            ],
            &[ChromeAction::Find],
        ],
        &state,
        skin,
    );
    items.push(ContextMenuItem::separator());
    items.push(
        ContextMenuItem::entry("sidebar", "Show Sidebar", |window, cx| {
            window.dispatch_action(Box::new(ToggleSidebar), cx);
        })
        .with_checked(true),
    );
    items.push(ContextMenuItem::submenu(
        "split",
        "Split",
        context_items(
            &[&[
                ChromeAction::SplitHorizontal,
                ChromeAction::SplitVertical,
                ChromeAction::SplitTwoPlusOne,
                ChromeAction::SplitOnePlusTwo,
            ]],
            &state,
            skin,
        ),
    ));
    let viewport = window.viewport_size();
    let at = gpui::point(viewport.width * 0.5, viewport.height * 0.4);
    shell.context_menu().update(cx, |menu, cx| {
        menu.open("Terminal", items, MenuPlacement::Pointer(at), window, cx);
    });
}

/// Right-click the active terminal as the pointer does: the terminal asks for
/// its menu, with the link under the pointer when there is one. With
/// `over_link` the pointer is on a URL the output printed; otherwise a word of
/// output is selected, so Copy works.
fn right_click_terminal(
    over_link: bool,
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let Some(terminal) = shell.active_terminal(cx) else {
        return;
    };
    terminal.update(cx, |terminal, cx| {
        terminal.feed(
            b"\r\nSee https://docs.netstacks.example/guide for the release notes.\r\n",
            cx,
        );
    });
    let snapshot = terminal.read(cx).model().lock().snapshot();
    let link = (0..snapshot.lines.len())
        .find_map(|line| (0..snapshot.columns).find_map(|column| snapshot.link_at(line, column)));
    if !over_link && let Some(link) = &link {
        let model = terminal.read(cx).model();
        let mut model = model.lock();
        model.select_click(link.start, link.line, 1, SelectionSide::Left);
        model.select_drag(link.end, link.line, SelectionSide::Right);
    }
    let viewport = window.viewport_size();
    let position = gpui::point(viewport.width * 0.5, viewport.height * 0.4);
    terminal.update(cx, |terminal, cx| {
        terminal.notify_damage(cx);
        cx.emit(TerminalViewEvent::ContextMenu {
            position,
            link: link.filter(|_| over_link),
            token: None,
        });
    });
}

/// An enrichment source that answers at once with what a lab would.
struct FakeEnrichment;

impl EnrichmentSource for FakeEnrichment {
    fn lookup(&self, request: EnrichRequest) -> tokio::sync::mpsc::UnboundedReceiver<SourceAnswer> {
        let (answers, receiver) = tokio::sync::mpsc::unbounded_channel();
        for source in request.sources {
            let outcome = match (source, request.kind) {
                (EnrichSource::OuiVendor, _) => Outcome::Facts(vec![
                    Fact::new("Vendor", "Cisco Systems, Inc"),
                    Fact::new("Registry", "MA-L 001B21"),
                ]),
                (EnrichSource::MacType, _) => Outcome::Nothing,
                (EnrichSource::Dns, _) => {
                    Outcome::Facts(vec![Fact::new("PTR", "gw-avl-01.lab.example.net")])
                }
                (EnrichSource::Asn, _) => Outcome::NotFound("No origin AS".to_owned()),
                (EnrichSource::Subnet, _) => Outcome::Facts(vec![
                    Fact::new("Network", "10.20.30.0/24"),
                    Fact::new("Netmask", "255.255.255.0"),
                    Fact::new("Wildcard", "0.0.0.255"),
                    Fact::new("Broadcast", "10.20.30.255"),
                    Fact::new("First host", "10.20.30.1"),
                    Fact::new("Last host", "10.20.30.254"),
                    Fact::new("Usable hosts", "254"),
                ]),
                (EnrichSource::CrawlerDevice, _) => Outcome::Facts(vec![
                    Fact::new("Name", "core-rtr-01.lab.example.net"),
                    Fact::new("Vendor", "Arista"),
                    Fact::new("Model", "7050X3-48"),
                    Fact::new("OS", "EOS 4.34.2F"),
                    Fact::new("Uptime", "214d"),
                ]),
                (EnrichSource::CrawlerMac, _) => Outcome::Facts(vec![
                    Fact::new("Switch", "acc-sw-12.lab.example.net"),
                    Fact::new("Port", "Gi0/1"),
                    Fact::new("VLAN", "120"),
                    Fact::new("Last Seen", "4 min ago"),
                ]),
                (EnrichSource::CrawlerPort, _) => Outcome::Facts(vec![
                    Fact::new("Port", "Gi0/1"),
                    Fact::new("Remote", "spine-sw-01.lab.example.net"),
                    Fact::new("Remote Port", "Eth49"),
                ]),
                (EnrichSource::CrawlerNeighbor, _) => Outcome::Facts(vec![
                    Fact::new("Remote IP", "10.20.0.2"),
                    Fact::new("Remote DNS", "spine-sw-01.lab.example.net"),
                    Fact::new("Remote Port", "Eth49"),
                    Fact::new("Platform", "Arista vEOS"),
                ]),
                (EnrichSource::NetboxIp, _) => Outcome::Facts(vec![
                    Fact::new("Device", "core-rtr-01"),
                    Fact::new("VRF", "production"),
                    Fact::toned("Status", "Active", nsn_backend::FactTone::Success),
                ]),
                (EnrichSource::NetboxInterface, _) => Outcome::Facts(vec![
                    Fact::new("Type", "10GBase-T (1000BASE-T)"),
                    Fact::new("MTU", "9216"),
                    Fact::toned("Enabled", "Enabled", nsn_backend::FactTone::Success),
                    Fact::new("Mode", "Access"),
                ]),
            };
            // An integration also keeps the JSON it answered with.
            let outcome = match outcome {
                Outcome::Facts(facts) if source.is_integration() => Outcome::Record {
                    raw: format!(
                        "{{\n  \"count\": 1,\n  \"results\": [\n    {{\n      \"id\": {}\n    }}\n  ]\n}}",
                        facts.len()
                    ),
                    facts,
                },
                other => other,
            };
            let _ = answers.send(SourceAnswer { source, outcome });
        }
        receiver
    }
}

/// The kind of identifier a scene shows, and the output that contains it.
const fn token_scene(scene: Scene) -> Option<TokenKind> {
    match scene {
        Scene::EnrichMac => Some(TokenKind::Mac),
        Scene::EnrichCidr => Some(TokenKind::Cidr),
        Scene::EnrichInterface => Some(TokenKind::Interface),
        Scene::EnrichIp | Scene::TokenMenu => Some(TokenKind::Ipv4),
        _ => None,
    }
}

/// Print a few lines with identifiers in them on the active terminal.
fn print_identifiers(shell: &mut ShellView, cx: &mut gpui::Context<ShellView>) {
    if let Some(terminal) = shell.active_terminal(cx) {
        terminal.update(cx, |terminal, cx| {
            terminal.feed(
                b"\r\ncore-rtr-01#show ip arp\r\nAddress        Age  Hardware Addr     Interface\r\n10.20.30.40     12  001b.213c.4d5e   Gi0/1\r\n10.20.30.0/24 is directly connected, Gi0/1\r\n",
                cx,
            );
        });
    }
}

/// The pointer is on the first identifier of the scene's kind: the card opens
/// as the hover delay would open it, or the menu as a right-click does.
/// Where the invented old database is, and the password that opens it.
const NETSTACKS_DATABASE: &str = "/home/casey/.local/share/netstacks/netstacks.db";
const NETSTACKS_PASSWORD: &str = "invented-old-password";

/// What the fake old database holds and what importing it creates.
fn netstacks_answers(data: &FakeDataSource) {
    use nsn_backend::{ImportItem, NetStacksPreview, NetStacksReport};
    let not_imported = vec![
        "Session colours and icons are dropped".to_owned(),
        "Documents, scripts, change records, topologies and the other areas this app does not have are not imported".to_owned(),
    ];
    data.netstacks_password(NETSTACKS_PASSWORD);
    data.netstacks_answers(
        NetStacksPreview {
            path: NETSTACKS_DATABASE.into(),
            found: vec![
                (ImportItem::Folders, 3),
                (ImportItem::CredentialProfiles, 4),
                (ImportItem::Sessions, 12),
                (ImportItem::Snippets, 5),
                (ImportItem::ApiKeys, 2),
                (ImportItem::Shortcuts, 6),
            ],
            existing: 2,
            not_imported: not_imported.clone(),
        },
        NetStacksReport {
            created: vec![
                (ImportItem::Folders, 3),
                (ImportItem::CredentialProfiles, 4),
                (ImportItem::Sessions, 12),
                (ImportItem::Snippets, 5),
                (ImportItem::ApiKeys, 2),
                (ImportItem::Shortcuts, 6),
            ],
            skipped: 2,
            not_imported,
            warnings: vec![
                "Profile 'Lab Admin': the key file /home/casey/.ssh/id_lab was not found; no key was saved".to_owned(),
                "Session 'Edge 3': the theme 'Solarized Nova' is not here; the default theme is used".to_owned(),
            ],
        },
    );
}

fn point_at_identifier(scene: Scene, shell: &mut ShellView, cx: &mut gpui::Context<ShellView>) {
    let (Some(kind), Some(terminal)) = (token_scene(scene), shell.active_terminal(cx)) else {
        return;
    };
    let snapshot = terminal.read(cx).model().lock().snapshot();
    let found = (0..snapshot.lines.len()).find_map(|line| {
        (0..snapshot.columns).find_map(|column| {
            snapshot
                .token_at(line, column, Matchers::all())
                .filter(|token| token.kind == kind)
        })
    });
    let Some(token) = found else {
        return;
    };
    let target = terminal.read(cx).token_target(token);
    terminal.update(cx, |_terminal, cx| {
        if scene == Scene::TokenMenu {
            cx.emit(TerminalViewEvent::ContextMenu {
                position: target.anchor.origin
                    + gpui::point(target.anchor.size.width, target.anchor.size.height),
                link: None,
                token: Some(target),
            });
        } else {
            cx.emit(TerminalViewEvent::TokenHover(target));
        }
    });
}

// One window set-up and the scenes that need a second step after it opens.
#[allow(clippy::too_many_lines)]
fn main() {
    let Options {
        skin,
        scene,
        size: (width, height),
        light,
        relight,
        empty,
        cosmic,
    } = options();
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            let theme = tokens(skin, if light { Theme::light() } else { Theme::dark() });
            let theme = if let Some(cosmic) = &cosmic {
                theme.with_cosmic(cosmic)
            } else {
                theme
            };
            if let Scene::Settings(settings) = scene {
                open_settings_scene(skin, theme, settings, cx);
                return;
            }
            let actions = ActionSet::local_shell(skin, false)
                .with_windows()
                .with_vault()
                .with_sessions()
                .with_snippets()
                .with_files()
                .with_recordings()
                .with_session_logs()
                .with_multi_send()
                .with_broadcast()
                .with_settings()
                .with_workspace();
            let topologies = matches!(
                scene,
                Scene::SidebarTopologies
                    | Scene::TopologyMenu
                    | Scene::TopologyFolderMenu
                    | Scene::TopologyNew
                    | Scene::TopologyTabNoPreview
                    | Scene::TopologyExportMenu
                    | Scene::TopologyUnsaved
            )
            .then(sample_library);
            let actions = if topologies.is_some() {
                actions.with_topology()
            } else {
                actions
            };
            // The library scenes show the sidebar with no saved sessions, so the
            // Topologies section is in view under the empty state.
            let empty = empty
                || (topologies.is_some()
                    && !matches!(
                        scene,
                        Scene::TopologyTabNoPreview
                            | Scene::TopologyExportMenu
                            | Scene::TopologyUnsaved
                    ));
            let actions = if scene == Scene::HostKeyPopover {
                actions.with_host_keys()
            } else {
                actions
            };
            let files = Rc::new(FakeFiles {
                scene,
                events: RefCell::default(),
                conflicts: RefCell::default(),
            });
            let shell_files = Rc::clone(&files);
            install_chrome(cx, skin, &actions).expect("chrome installs");
            let mut options = window_options(skin);
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(width), px(height)),
                cx,
            )));
            let window = cx
                .open_window(options, |window, cx| {
                    cx.new(|cx| {
                        let mut shell = ShellView::new_empty(
                            skin,
                            theme,
                            actions,
                            Rc::new(FakeTabs {
                                scene,
                                opened: Cell::new(0),
                                sessions: RefCell::default(),
                                holds: RefCell::default(),
                            }),
                            window,
                            cx,
                        );
                        let exists = scene != Scene::VaultCreate;
                        shell.set_vault_source(Rc::new(FakeVault { exists }), window, cx);
                        shell.set_sessions_source(Rc::new(FakeCatalog { empty }), window, cx);
                        shell.set_serial_source(
                            Rc::new(FakeSerialPortSource),
                            nsn_ui::serial_source::FakeSerialPortSource::seeded_list(),
                        );
                        shell.set_snippets_source(Rc::new(FakeSnippets), window, cx);
                        shell.set_enrichment_source(Rc::new(FakeEnrichment), cx);
                        shell.set_files_source(shell_files, cx);
                        if let Some(topologies) = topologies {
                            shell.set_topology_source(topologies, cx);
                        }
                        shell.set_recordings_source(Rc::new(FakeRecordings), window, cx);
                        shell.set_session_logs_source(Rc::new(FakeSessionLogs), window, cx);
                        shell.set_bulk_source(Rc::new(FakeBulk), window, cx);
                        shell.set_workspace_source(Rc::new(sample_workspace()), window, cx);
                        let data = Rc::new(FakeDataSource::new(
                            "/home/casey/.local/share/netstacks-native/store.db",
                        ));
                        netstacks_answers(&data);
                        if scene == Scene::ImportProgress {
                            // Two sessions are made and the third is under way.
                            data.hold_rows_after(2);
                        }
                        shell.set_data_source(data);
                        shell.set_served(Served {
                            sessions: true,
                            vault: true,
                            ..Served::default()
                        });
                        shell.set_paste_presets_source(Rc::new(FakePastePresets), window, cx);
                        if scene == Scene::HostKeyPopover {
                            shell.set_host_key_source(Rc::new(FakeTrust));
                        }
                        if matches!(
                            scene,
                            Scene::TunnelsPopover | Scene::TunnelMenu | Scene::StatusFwdDots
                        ) {
                            shell.set_tunnels_source(Rc::new(FakeTunnels), window, cx);
                        }
                        if matches!(scene, Scene::TerminalHighlight | Scene::HighlightTooltip) {
                            shell.set_highlights_source(
                                Rc::new(FakeHighlights::sample()),
                                window,
                                cx,
                            );
                        }
                        if !empty {
                            for (id, name) in OPEN {
                                let target = ConnectTarget::Saved {
                                    backend: BackendIdentity::Local,
                                    id: id.to_owned(),
                                };
                                shell.open_target(target, name, window, cx);
                            }
                        }
                        shell.new_local_tab(None, window, cx);
                        if !empty {
                            // The concept shows the first session active.
                            shell.tab_strip().update(cx, |strip, cx| strip.go_to(1, cx));
                        }
                        shell
                    })
                })
                .expect("the gallery window opens");
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
                let _ = window.update(cx, |shell, window, cx| act(scene, skin, shell, window, cx));
                if relight {
                    // Restyle the open window, as switching the theme in Settings does.
                    let _ = window.update(cx, |shell, window, cx| {
                        shell.set_theme(tokens(skin, Theme::light()), window, cx);
                    });
                }
                if scene == Scene::NetStacksResults {
                    // The old password was checked; import what the preview showed.
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        if let Some(dialog) = shell.netstacks_import_dialog() {
                            dialog.update(cx, |dialog, dialog_cx| dialog.submit(window, dialog_cx));
                        }
                    });
                }
                if scene == Scene::TopologyExportMenu {
                    // The tab has read its file and drawn: open Export under its button.
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        if let Some(view) = shell.active_topology_view(cx) {
                            view.update(cx, |view, view_cx| view.open_export_menu(window, view_cx));
                        }
                    });
                }
                if scene == Scene::SessionDetailsRecording {
                    // The recording has landed; open the details over it.
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        shell.perform(ChromeAction::ShowSessionDetails, window, cx);
                    });
                }
                if matches!(scene, Scene::BadgeLog | Scene::SessionDetailsLog) {
                    // The modal is up; confirm it so the log starts.
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        if let Some(dialog) = shell.session_log_dialog() {
                            dialog.update(cx, |dialog, dialog_cx| {
                                dialog.submit(window, dialog_cx);
                            });
                        }
                    });
                }
                if scene == Scene::BroadcastResults {
                    // Execute, then open the first row once the results are in.
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        if let Some(dialog) = shell.broadcast_dialog() {
                            dialog.update(cx, |dialog, dialog_cx| dialog.submit(window, dialog_cx));
                        }
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = window.update(cx, |shell, _window, cx| {
                        if let Some(dialog) = shell.broadcast_results_dialog() {
                            dialog.update(cx, |dialog, dialog_cx| dialog.toggle(0, dialog_cx));
                        }
                    });
                }
                if scene == Scene::TabMultiSend {
                    // Turn it on for the first tab, then for the second, so
                    // two tabs show the link.
                    for step in 0..2 {
                        cx.background_executor()
                            .timer(Duration::from_millis(150))
                            .await;
                        let _ = window.update(cx, |shell, window, cx| {
                            confirm_multi_send(shell, window, cx);
                            if step == 0 {
                                shell.perform(ChromeAction::GoToTab(2), window, cx);
                                shell.perform(ChromeAction::ToggleMultiSend, window, cx);
                            }
                        });
                    }
                }
                if matches!(scene, Scene::PaletteQuery | Scene::PaletteSettingsHit) {
                    // The palette is up; type into its search.
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let query = if scene == Scene::PaletteQuery {
                        "ne"
                    } else {
                        "text size"
                    };
                    let _ = window.update(cx, |shell, _window, cx| {
                        if let Some(palette) = shell.palette_dialog() {
                            palette.update(cx, |palette, cx| palette.set_query(query, cx));
                        }
                    });
                }
                if scene == Scene::TunnelMenu {
                    // The popover has its rows; open the menu of the first, as its row action does.
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        open_tunnel_menu(shell, window, cx);
                    });
                }
                if scene == Scene::SidebarAutoHide {
                    // Auto-hide goes on once the settings model has read its (empty)
                    // table; then the pointer reaches the edge and the sidebar shows
                    // over the content.
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = window.update(cx, |shell, _window, cx| {
                        give_settings(skin, shell, cx);
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = window.update(cx, |shell, _window, cx| {
                        if let Some(model) = shell.settings_model() {
                            model.update(cx, |model, cx| {
                                let _ = model.set(keys::SIDEBAR_AUTO_HIDE, &Value::Bool(true), cx);
                            });
                        }
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        shell.perform(ChromeAction::ShowSessions, window, cx);
                    });
                }
                if scene == Scene::SessionDetailsLog {
                    // The log has landed; open the details over it.
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        shell.perform(ChromeAction::ShowSessionDetails, window, cx);
                    });
                }
                if token_scene(scene).is_some() {
                    // The output has been painted, so the cells have a place.
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = window.update(cx, |shell, _window, cx| {
                        point_at_identifier(scene, shell, cx);
                    });
                }
                if scene == Scene::HighlightTooltip {
                    // The first move marks the stretch, the second reaches its tooltip.
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let at = window
                        .update(cx, |shell, _window, cx| highlight_point(shell, cx))
                        .ok()
                        .flatten();
                    for _ in 0..2 {
                        cx.background_executor()
                            .timer(Duration::from_millis(400))
                            .await;
                        let any: AnyWindowHandle = window.into();
                        let _ = any.update(cx, |_root, window, cx| {
                            window.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position: at.unwrap_or_default(),
                                    pressed_button: None,
                                    modifiers: Modifiers::none(),
                                }),
                                cx,
                            );
                        });
                    }
                }
                if scene == Scene::SidebarHover {
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let any: AnyWindowHandle = window.into();
                    let _ = any.update(cx, |_root, window, cx| {
                        window.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position: sidebar_point(skin, false),
                                pressed_button: None,
                                modifiers: Modifiers::none(),
                            }),
                            cx,
                        );
                    });
                }
                if scene == Scene::SidebarDrag {
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let any: AnyWindowHandle = window.into();
                    let _ = any.update(cx, |_root, window, cx| {
                        drag_sidebar_row(skin, window, cx);
                    });
                }
                if matches!(scene, Scene::Drop | Scene::TabDrop) {
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let any: AnyWindowHandle = window.into();
                    let _ = any.update(cx, |_root, window, cx| {
                        drag_tab(skin, scene == Scene::Drop, window, cx);
                    });
                }
                if matches!(
                    scene,
                    Scene::FilesTab
                        | Scene::FilesMenu
                        | Scene::FilesPathEntry
                        | Scene::FilesTransfers
                        | Scene::FilesDrop
                        | Scene::TerminalDropUpload
                ) {
                    // The listing has arrived; act on the browser, or drop on the terminal.
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    files.progress();
                    let _ = window.update(cx, |shell, window, cx| {
                        files_scene(scene, skin, shell, window, cx);
                    });
                    if matches!(scene, Scene::FilesDrop | Scene::TerminalDropUpload) {
                        // The browser has been laid out, so the rows can be hit.
                        cx.background_executor()
                            .timer(Duration::from_millis(400))
                            .await;
                        let any: AnyWindowHandle = window.into();
                        let _ = any.update(cx, |_root, window, cx| {
                            drop_files(scene, skin, window, cx);
                        });
                    }
                }
                if scene == Scene::SnippetForm {
                    // Choose Edit on the first row, as the keyboard does: Tab
                    // steps from the search field to the rows.
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let any: AnyWindowHandle = window.into();
                    let _ = any.update(cx, |_root, window, cx| {
                        for key in ["tab", "e"] {
                            if let Ok(keystroke) = Keystroke::parse(key) {
                                window.dispatch_keystroke(keystroke, cx);
                            }
                        }
                    });
                }
                if scene == Scene::Menu {
                    // The button has a place now: open the menu under it, with
                    // the File submenu cascaded, as resting the pointer on it does.
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = window.update(cx, |shell, window, cx| {
                        shell.perform(ChromeAction::OpenMenu, window, cx);
                        shell
                            .application_menu()
                            .update(cx, |menu, cx| menu.expand("File", cx));
                    });
                }
                if scene == Scene::MenuTools {
                    // The menu is open; cascade Tools, as resting the pointer on it does.
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = window.update(cx, |shell, _window, cx| {
                        shell
                            .application_menu()
                            .update(cx, |menu, cx| menu.expand("Tools", cx));
                    });
                }
                if scene == Scene::ContextMenu {
                    // Show the submenu open, as the keyboard opens it.
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    // The untyped handle does not hold the shell, which a key may update.
                    let any: AnyWindowHandle = window.into();
                    let _ = any.update(cx, |_root, window, cx| {
                        for key in ["end", "right"] {
                            if let Ok(keystroke) = Keystroke::parse(key) {
                                window.dispatch_keystroke(keystroke, cx);
                            }
                        }
                    });
                }
            })
            .detach();
            cx.activate(true);
        });
}

/// A settings table held in memory, with a few values changed so the
/// window shows its reset buttons.
#[derive(Default)]
struct FakeSettings {
    rows: RefCell<Vec<(String, String)>>,
}

impl SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        reply(Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()))
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        let mut rows = self.rows.borrow_mut();
        rows.retain(|(stored, _)| stored != key);
        rows.push((key.to_owned(), value.to_owned()));
        reply(Ok(()))
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|(stored, _)| !keys.contains(stored));
        reply(Ok(()))
    }

    fn watch(&self, _changes: EventSender<Vec<String>>) {}
}

/// A `SecureCRT` export as a person has it: nested folders, a Telnet session, a
/// session at the root and one without a hostname.
const SECURECRT_EXPORT: &str = r#"<VanDyke version="3.0"><key name="Sessions">
  <key name="Lab"><key name="Core">
    <key name="core-rtr-1"><dword name="Is Session">00000001</dword><string name="Hostname">10.1.0.1</string><string name="Protocol Name">SSH2</string></key>
    <key name="core-rtr-2"><dword name="Is Session">00000001</dword><string name="Hostname">10.1.0.2</string><string name="Protocol Name">SSH2</string><dword name="[SSH2] Port">000008ae</dword></key>
    <key name="core-sw-3"><dword name="Is Session">00000001</dword><string name="Hostname">10.1.0.3</string><string name="Protocol Name">Telnet</string></key>
  </key>
  <key name="edge-sw-1"><dword name="Is Session">00000001</dword><string name="Hostname">10.2.0.1</string><string name="Protocol Name">SSH2</string></key>
  <key name="edge-sw-2"><dword name="Is Session">00000001</dword><string name="Hostname">10.2.0.2</string><string name="Protocol Name">SSH2</string></key></key>
  <key name="Branches">
    <key name="branch-fw"><dword name="Is Session">00000001</dword><string name="Hostname">172.16.0.1</string><string name="Protocol Name">SSH2</string></key>
    <key name="branch-unfinished"><dword name="Is Session">00000001</dword><string name="Protocol Name">SSH2</string></key>
  </key>
  <key name="jump-box"><dword name="Is Session">00000001</dword><string name="Hostname">192.0.2.10</string><string name="Protocol Name">SSH2</string></key>
</key></VanDyke>"#;

/// The trusted keys the Trusted Hosts section lists.
struct FakeTrust;

impl TrustStore for FakeTrust {
    fn trusted(&self, _endpoint: &HostKeyEndpoint) -> SourceReply<Vec<HostKeyRecord>> {
        reply(Ok(trusted_keys()))
    }

    fn unpin(&self, _key: &HostKeyRecord) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn all(&self) -> SourceReply<Vec<HostKeyRecord>> {
        reply(Ok(trusted_keys()))
    }

    fn clear(&self) -> SourceReply<()> {
        reply(Ok(()))
    }
}

fn trusted_keys() -> Vec<HostKeyRecord> {
    [("10.0.0.1", NEW_KEY), ("10.0.0.2", OLD_KEY)]
        .into_iter()
        .map(|(host, text)| {
            let presented = presented(text);
            HostKeyRecord {
                endpoint_host: host.to_owned(),
                endpoint_port: 22,
                key_type: presented.key_type.clone(),
                public_key: presented.public_key.clone(),
                fingerprint_sha256: presented.fingerprint.clone(),
                first_seen: 1_764_460_800,
                last_seen: 1_764_460_800,
                source: HostKeySource::FirstUse,
            }
        })
        .collect()
}

/// Open the settings window alone, on `scene`.
#[allow(clippy::too_many_lines)]
fn open_settings_scene(skin: Skin, theme: Theme, scene: SettingsScene, cx: &mut App) {
    let actions = ActionSet::local_shell(skin, false)
        .with_windows()
        .with_vault()
        .with_sessions()
        .with_snippets()
        .with_settings();
    install_chrome(cx, skin, &actions).expect("chrome installs");
    let source = Rc::new(FakeSettings {
        rows: RefCell::new(vec![
            (keys::FONT_SIZE.to_owned(), "15".to_owned()),
            (keys::COPY_ON_SELECT.to_owned(), "true".to_owned()),
            (nsn_backend::SANITIZE_IPV4.to_owned(), "true".to_owned()),
            (
                nsn_backend::SANITIZE_HOSTNAMES.to_owned(),
                "true".to_owned(),
            ),
            (
                nsn_backend::SANITIZE_CUSTOM.to_owned(),
                r#"[{"name":"Ticket numbers","regex":"TKT-[0-9]{6}","replacement":"[TICKET]"}]"#
                    .to_owned(),
            ),
            (
                nsn_backend::SANITIZE_ALLOWLIST.to_owned(),
                "10.0.0.1".to_owned(),
            ),
            (
                nsn_ui::settings::chord_key(ChromeAction::Find, skin).expect("a key"),
                if skin == Skin::MacOs {
                    "cmd-shift-f".to_owned()
                } else {
                    "ctrl-alt-f".to_owned()
                },
            ),
        ]),
    });
    let model = cx.new(|cx| {
        SettingsModel::new(
            Rc::new(Registry::new(skin, &actions)),
            Some(source as Rc<dyn SettingsSource>),
            cx,
        )
    });
    let services = SettingsServices {
        sessions: Some(Rc::new(FakeCatalog { empty: false })),
        host_keys: Some(Rc::new(FakeTrust)),
        snippets: Some(Rc::new(FakeSnippets)),
        highlights: Some(Rc::new(FakeHighlights::sample())),
        vault: Some(Rc::new(FakeVault { exists: true })),
        enrichment: Some(Rc::new(FakeEnrichment)),
        tunnels: Some(Rc::new(FakeTunnels)),
        recordings: Some(Rc::new(FakeRecordings)),
        session_logs: Some(Rc::new(FakeSessionLogs)),
        mapped_keys: Some(Rc::new(FakeMappedKeys)),
        paste_presets: Some(Rc::new(FakePastePresets)),
        ai: Some(Rc::new(FakeAi)),
        clips: Some(Rc::new(FakeClips)),
        workspace: Some(Rc::new(sample_workspace())),
        // The Layouts scene scrolls to the end of the page, so the Data group
        // that follows Layouts is left out of it.
        data: (scene != SettingsScene::Layouts).then(|| {
            Rc::new(FakeDataSource::new(
                "/home/casey/.local/share/netstacks-native/store.db",
            )) as Rc<dyn nsn_ui::data_source::DataSource>
        }),
    };
    let mut options = window_options(skin);
    let (width, height) = match skin {
        Skin::MacOs => (1040., 560.),
        Skin::Windows11 => (1000., 700.),
        Skin::Gnome => (900., 680.),
    };
    // The AI pages are long; their scenes show a page whole, in a taller window.
    let height = match scene {
        SettingsScene::AiProviders | SettingsScene::Section(Section::AiSecurity) => 1300.,
        SettingsScene::AiTlsOff => 1700.,
        SettingsScene::AiCustom => 2200.,
        _ => height,
    };
    if let Some(titlebar) = options.titlebar.as_mut() {
        titlebar.title = Some("Settings".into());
        if skin == Skin::MacOs {
            titlebar.traffic_light_position = Some(gpui::point(px(12.), px(12.)));
        }
    }
    options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
        None,
        size(px(width), px(height)),
        cx,
    )));
    let window = cx
        .open_window(options, move |window, cx| {
            cx.new(|cx| SettingsWindow::new(skin, theme, model, actions, services, window, cx))
        })
        .expect("the settings window opens");
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        let _ = window.update(cx, |view, window, cx| match scene {
            SettingsScene::Section(section) => view.select(section, window, cx),
            SettingsScene::Search => {
                let field = view.search_field();
                field.update(cx, |field, cx| field.set_text("copy", cx));
            }
            SettingsScene::JumpHostForm => {
                view.select(Section::JumpHosts, window, cx);
                let hop = view.jump_hosts().first().cloned();
                view.open_jump_host_dialog(hop.as_ref(), window, cx);
            }
            SettingsScene::TunnelForm => {
                view.select(Section::Tunnels, window, cx);
                let tunnel = view.tunnels().first().map(|s| s.tunnel.clone());
                view.open_tunnel_dialog(tunnel.as_ref(), window, cx);
            }
            SettingsScene::HighlightEditor | SettingsScene::HighlightColour => {
                view.select(Section::Highlighting, window, cx);
                let rule = view.highlight_rules().first().cloned();
                view.open_highlight(rule, false, window, cx);
            }
            SettingsScene::MappedKeys => {
                view.select(Section::Keyboard, window, cx);
                view.scroll_page_to_end();
            }
            SettingsScene::MappedKeyForm => {
                view.select(Section::Keyboard, window, cx);
                view.open_mapped_key(None, window, cx);
            }
            SettingsScene::PastePresetEditor => {
                view.select(Section::Clipboard, window, cx);
                let preset = view.paste_presets().first().cloned();
                view.open_paste_preset(preset, window, cx);
            }
            SettingsScene::TrustedHostsImport => {
                view.select(Section::TrustedHosts, window, cx);
                view.open_known_hosts_import(window, cx);
            }
            SettingsScene::FactoryReset => {
                view.select(Section::General, window, cx);
                view.confirm_factory_reset(window, cx);
            }
            SettingsScene::Layouts | SettingsScene::Data => {
                view.select(Section::General, window, cx);
                view.scroll_page_to_end();
            }
            // A search by group name lists the group's rows alone, however far
            // down the page they sit.
            SettingsScene::StatusBar => {
                let field = view.search_field();
                field.update(cx, |field, cx| field.set_text("General Status line", cx));
            }
            SettingsScene::AppearanceText => {
                let field = view.search_field();
                field.update(cx, |field, cx| field.set_text("Appearance Application", cx));
            }
            SettingsScene::VaultWipe => {
                view.select(Section::Security, window, cx);
                view.confirm_wipe_vault(window, cx);
            }
            SettingsScene::HighlightImport => {
                view.select(Section::Highlighting, window, cx);
                view.open_import_presets(window, cx);
            }
            SettingsScene::AiProviders => {
                view.select(Section::AiProviders, window, cx);
                // One of each state: configured, connected, an error, not configured.
                view.test_ai_provider(nsn_backend::AiProviderKind::OpenAi, window, cx);
                view.test_ai_provider(nsn_backend::AiProviderKind::Ollama, window, cx);
            }
            SettingsScene::AiCustom => {
                view.select(Section::AiProviders, window, cx);
                view.open_ai_card(nsn_backend::AiProviderKind::Custom, cx);
            }
            SettingsScene::AiTlsOff => {
                view.select(Section::AiProviders, window, cx);
                view.open_ai_card(nsn_backend::AiProviderKind::LiteLlm, cx);
            }
            SettingsScene::AiTlsWarning => {
                view.select(Section::AiProviders, window, cx);
                view.open_ai_card(nsn_backend::AiProviderKind::Custom, cx);
                view.set_ai_verify(nsn_backend::AiProviderKind::Custom, false, window, cx);
            }
            SettingsScene::AiUsage => {
                view.select(Section::AiProviders, window, cx);
                view.scroll_page_to_end();
            }
        });
        if scene == SettingsScene::HighlightColour {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = window.update(cx, |view, window, cx| {
                if let Some(field) = view
                    .highlight_dialog()
                    .and_then(|dialog| dialog.read(cx).foreground_field())
                {
                    let popover = field.read(cx).popover();
                    popover.update(cx, |popover, popover_cx| popover.open(window, popover_cx));
                }
            });
        }
    })
    .detach();
    cx.activate(true);
}

/// The user has typed a reload and the device echoed it; then Enter, or one more key.
fn type_reload(enter: bool, shell: &ShellView, cx: &mut gpui::Context<ShellView>) {
    if let Some(terminal) = shell.active_terminal(cx) {
        terminal.update(cx, |terminal, cx| {
            terminal.feed(b"reload in 5", cx);
            cx.emit(TerminalViewEvent::Input(if enter {
                b"\r".to_vec()
            } else {
                b" ".to_vec()
            }));
        });
    }
}

/// Highlight rules held in memory: the Network and Cisco presets, a rule for
/// one saved session and a rule that is off.
struct FakeTunnels;

impl nsn_ui::tunnels_source::TunnelsSource for FakeTunnels {
    fn list(&self) -> SourceReply<Vec<nsn_backend::TunnelSnapshot>> {
        reply(Ok(vec![
            nsn_backend::TunnelSnapshot {
                tunnel: nsn_core::Tunnel {
                    id: "t1".to_owned(),
                    name: "Postgres prod".to_owned(),
                    session_id: None,
                    host: Some("bastion-east.example.net".to_owned()),
                    port: Some(22),
                    credential_profile_id: Some("p1".to_owned()),
                    jump_host_id: None,
                    jump_session_id: None,
                    direction: nsn_core::TunnelDirection::Local,
                    listen_host: "127.0.0.1".to_owned(),
                    listen_port: 5432,
                    target_host: Some("10.10.0.5".to_owned()),
                    target_port: Some(5432),
                    enabled: true,
                    auto_start: true,
                    auto_reconnect: true,
                    max_retries: 5,
                    created_at: 0,
                    updated_at: 0,
                },
                status: nsn_backend::TunnelStatus::Connected,
                uptime_secs: Some(10_800),
                bytes_tx: 4096,
                bytes_rx: 8192,
                last_error: None,
                retry_count: 0,
                via_host: "bastion-east.example.net".to_owned(),
            },
            nsn_backend::TunnelSnapshot {
                tunnel: nsn_core::Tunnel {
                    id: "t2".to_owned(),
                    name: "Lab SOCKS5".to_owned(),
                    session_id: None,
                    host: Some("lab-gw.example.net".to_owned()),
                    port: Some(22),
                    credential_profile_id: Some("p1".to_owned()),
                    jump_host_id: None,
                    jump_session_id: None,
                    direction: nsn_core::TunnelDirection::Dynamic,
                    listen_host: "127.0.0.1".to_owned(),
                    listen_port: 1080,
                    target_host: None,
                    target_port: None,
                    enabled: true,
                    auto_start: false,
                    auto_reconnect: true,
                    max_retries: 5,
                    created_at: 0,
                    updated_at: 0,
                },
                status: nsn_backend::TunnelStatus::Reconnecting,
                uptime_secs: None,
                bytes_tx: 0,
                bytes_rx: 0,
                last_error: Some("Connection lost".to_owned()),
                retry_count: 2,
                via_host: "lab-gw.example.net".to_owned(),
            },
        ]))
    }

    fn list_for_session(&self, _session_id: &str) -> SourceReply<Vec<nsn_core::Tunnel>> {
        reply(Ok(Vec::new()))
    }

    fn save(&self, tunnel: nsn_core::Tunnel) -> SourceReply<nsn_core::Tunnel> {
        reply(Ok(tunnel))
    }

    fn replace_session_forwards(
        &self,
        _session_id: &str,
        forwards: Vec<nsn_core::Tunnel>,
    ) -> SourceReply<Vec<nsn_core::Tunnel>> {
        reply(Ok(forwards))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn start(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn stop(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn reconnect(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn start_auto_tunnels(&self) {}

    fn watch(&self, _events: EventSender<nsn_backend::TunnelEvent>) {}
}

struct FakeHighlights {
    rules: Vec<nsn_backend::HighlightRule>,
}

impl FakeHighlights {
    fn sample() -> Self {
        let mut drafts = nsn_backend::presets()
            .iter()
            .filter(|preset| matches!(preset.id, "network" | "cisco"))
            .flat_map(|preset| preset.rules.clone())
            .collect::<Vec<_>>();
        let mut scoped = nsn_backend::HighlightRuleDraft::new("Core loopback", "192.0.2.11");
        scoped.foreground = Some("#ffcc00".to_owned());
        scoped.bold = true;
        scoped.priority = 5;
        scoped.session_id = Some("s1".to_owned());
        let mut off = nsn_backend::HighlightRuleDraft::new("Maintenance", "maintenance");
        off.enabled = false;
        off.foreground = Some("#c586c0".to_owned());
        drafts.push(scoped);
        drafts.push(off);
        Self {
            rules: drafts
                .into_iter()
                .enumerate()
                .map(|(index, draft)| nsn_backend::HighlightRule {
                    id: format!("h{index}"),
                    draft,
                })
                .collect(),
        }
    }
}

impl nsn_ui::highlights_source::HighlightsSource for FakeHighlights {
    fn list(&self) -> SourceReply<Vec<nsn_backend::HighlightRule>> {
        reply(Ok(self.rules.clone()))
    }

    fn save(&self, _id: Option<&str>, _draft: nsn_backend::HighlightRuleDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn import(&self, drafts: Vec<nsn_backend::HighlightRuleDraft>) -> SourceReply<usize> {
        reply(Ok(drafts.len()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }
}

/// A point over the first highlighted stretch of the recorded output that is no
/// address (an address opens its lookup card instead), for the tooltip scene:
/// where the terminal painted it, from the cells of an address it also shows.
fn highlight_point(shell: &ShellView, cx: &gpui::App) -> Option<gpui::Point<gpui::Pixels>> {
    let terminal = shell.active_terminal(cx)?;
    let snapshot = terminal.read(cx).model().lock().snapshot();
    let span = snapshot.highlights.iter().find(|span| {
        snapshot
            .token_at(span.line, span.start, Matchers::all())
            .is_none()
    })?;
    let template = (0..snapshot.lines.len()).find_map(|line| {
        (0..snapshot.columns).find_map(|column| snapshot.token_at(line, column, Matchers::all()))
    })?;
    let cell = nsn_term::Token {
        extent: nsn_term::Extent {
            line: span.line,
            start: span.start,
            end_line: span.line,
            end: span.start,
        },
        ..template
    };
    let anchor = terminal.read(cx).token_target(cell).anchor;
    Some(anchor.origin + gpui::point(anchor.size.width * 0.5, anchor.size.height * 0.5))
}

/// A device's home folder held in memory, for the Files scenes.
struct FakeFiles {
    scene: Scene,
    events: RefCell<Option<EventSender<FilesEvent>>>,
    /// The answer ends of conflicts, kept so the question stays open.
    conflicts: RefCell<Vec<tokio_mpsc::Receiver<ConflictAnswer>>>,
}

const FILES_HOME: &str = "/home/admin";

fn file_entry(path: &str, kind: FileKind, size: Option<u64>, minutes_ago: i64) -> FileEntry {
    FileEntry {
        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        path: path.to_owned(),
        kind,
        symlink: false,
        size_bytes: size,
        modified_at: Some(1_765_400_000 - minutes_ago * 60),
        permissions: Some(if kind == FileKind::Directory {
            0o755
        } else {
            0o644
        }),
    }
}

fn files_listing(path: &str) -> Vec<FileEntry> {
    use FileKind::{Directory, File};
    match path {
        FILES_HOME => vec![
            file_entry("/home/admin/backups", Directory, None, 2_880),
            file_entry("/home/admin/configs", Directory, None, 45),
            file_entry("/home/admin/logs", Directory, None, 3),
            file_entry("/home/admin/.ssh", Directory, None, 90_000),
            file_entry("/home/admin/running-config.cfg", File, Some(14_872), 45),
            file_entry("/home/admin/startup-config.cfg", File, Some(14_310), 4_320),
            file_entry("/home/admin/show-tech.txt", File, Some(2_457_600), 1_200),
            file_entry(
                "/home/admin/iosxrv9k-24.1.1.iso",
                File,
                Some(1_288_490_188),
                20_000,
            ),
        ],
        "/home/admin/configs" => vec![
            file_entry("/home/admin/configs/acl-edge.cfg", File, Some(3_412), 45),
            file_entry("/home/admin/configs/bgp-peers.cfg", File, Some(8_190), 300),
            file_entry(
                "/home/admin/configs/qos-policy.cfg",
                File,
                Some(2_048),
                9_000,
            ),
        ],
        _ => Vec::new(),
    }
}

impl FakeFiles {
    fn send(&self, event: FilesEvent) {
        if let Some(events) = self.events.borrow().as_ref() {
            events.send(event);
        }
    }

    fn file(&self, event: FileEvent) {
        self.send(FilesEvent::File(event));
    }

    fn queue(&self, id: u64, direction: TransferDirection, name: &str) {
        self.file(FileEvent::Queued {
            transfer: TransferId(id),
            direction,
            name: name.to_owned(),
            local: std::path::PathBuf::from(format!("/Users/admin/Downloads/{name}")),
            remote: format!("{FILES_HOME}/{name}"),
        });
    }

    /// The scene's transfers once the listing is shown: one done, one under
    /// way, one waiting; or an upload that meets an existing file.
    fn start_transfers(&self) {
        match self.scene {
            Scene::FilesTransfers => {
                self.queue(1, TransferDirection::Download, "running-config.cfg");
                self.queue(2, TransferDirection::Download, "iosxrv9k-24.1.1.iso");
                self.queue(3, TransferDirection::Upload, "acl-edge.cfg");
                self.file(FileEvent::Started {
                    transfer: TransferId(1),
                    total_bytes: Some(14_872),
                });
                self.file(FileEvent::Finished {
                    transfer: TransferId(1),
                    outcome: TransferOutcome::Completed,
                });
                self.file(FileEvent::Started {
                    transfer: TransferId(2),
                    total_bytes: Some(1_288_490_188),
                });
            }
            Scene::FilesConflict => {
                self.queue(1, TransferDirection::Upload, "running-config.cfg");
                self.file(FileEvent::Started {
                    transfer: TransferId(1),
                    total_bytes: Some(14_872),
                });
                let (answer, receiver) = tokio_mpsc::channel(1);
                self.conflicts.borrow_mut().push(receiver);
                self.file(FileEvent::Conflict(ConflictPrompt {
                    transfer: TransferId(1),
                    direction: TransferDirection::Upload,
                    destination: format!("{FILES_HOME}/running-config.cfg"),
                    answer,
                }));
            }
            _ => {}
        }
    }

    /// Half a second into the scene: the large download has moved on.
    fn progress(&self) {
        if self.scene == Scene::FilesTransfers {
            self.file(FileEvent::Progress {
                transfer: TransferId(2),
                bytes_transferred: 412_316_860,
            });
        }
    }
}

impl FilesSource for FakeFiles {
    fn open(&self, _target: ConnectTarget, events: EventSender<FilesEvent>) -> SourceReply<String> {
        events.send(FilesEvent::Ready {
            start: FILES_HOME.to_owned(),
        });
        *self.events.borrow_mut() = Some(events);
        self.start_transfers();
        reply(Ok("sftp-1".to_owned()))
    }

    fn list(&self, _session: &str, path: &str) -> SourceReply<Vec<FileEntry>> {
        reply(Ok(files_listing(path)))
    }

    fn stat(&self, _session: &str, path: &str) -> SourceReply<FileEntry> {
        let parent = path
            .rsplit_once('/')
            .map_or(FILES_HOME, |(parent, _)| parent);
        reply(
            files_listing(parent)
                .into_iter()
                .find(|entry| entry.path == path)
                .ok_or_else(|| SourceFailure::other("No such file")),
        )
    }

    fn create_dir(&self, _session: &str, _path: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn measure(&self, _session: &str, paths: Vec<String>) -> SourceReply<TreeCount> {
        reply(Ok(TreeCount {
            files: paths.len() as u64,
            folders: 0,
        }))
    }

    fn remove(&self, _session: &str, _paths: Vec<String>) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn rename(&self, _session: &str, _from: &str, _to: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn transfer(&self, _session: &str, _request: TransferRequest) -> SourceReply<TransferId> {
        reply(Ok(TransferId(9)))
    }

    fn cancel(&self, _session: &str, _transfer: TransferId) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn edit_path(&self, _session: &str, remote: &str) -> SourceReply<std::path::PathBuf> {
        reply(Ok(
            std::path::Path::new("/tmp/sftp-edit").join(remote.trim_start_matches('/'))
        ))
    }

    fn local_modified(&self, paths: Vec<std::path::PathBuf>) -> SourceReply<Vec<Option<i64>>> {
        reply(Ok(vec![None; paths.len()]))
    }

    fn close(&self, _session: &str) {}
}

/// Put the Files tab in the scene's state.
fn files_scene(
    scene: Scene,
    skin: Skin,
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let Some(view) = shell.active_files_view(cx) else {
        return;
    };
    view.update(cx, |view, cx| match scene {
        Scene::FilesTab => {
            view.toggle("/home/admin/configs", cx);
            let table = view.table();
            table.update(cx, |table, cx| {
                table.select_only(&"/home/admin/running-config.cfg".into(), cx);
            });
        }
        Scene::FilesMenu => {
            let file = "/home/admin/running-config.cfg";
            let table = view.table();
            table.update(cx, |table, cx| table.select_only(&file.into(), cx));
            let (x, y) = files_row_point(skin, 4.);
            view.open_menu(Some(file), gpui::point(px(x + 60.), px(y)), window, cx);
        }
        Scene::FilesPathEntry => {
            view.run_key(FilesKey::EnterPath, window, cx);
            let field = view.path_bar().read(cx).field();
            field.update(cx, |field, cx| field.set_text("/var/log/", cx));
        }
        _ => {}
    });
}

/// Where row `row` of the Files list is in the gallery's window, as the skin
/// lays it out: the centre of the row, measured from the skin's header, tab
/// strip and path bar above the list.
fn files_row_point(skin: Skin, row: f32) -> (f32, f32) {
    let (x, top, height): (f32, f32, f32) = match skin {
        Skin::MacOs => (520., 132., 24.),
        Skin::Windows11 => (560., 182., 32.),
        Skin::Gnome => (560., 146., 34.),
    };
    (x, height.mul_add(row, top))
}

/// Drag two local files into the window and hold them: over the "backups"
/// folder row of the Files tab, or drop them on the SSH terminal.
fn drop_files(scene: Scene, skin: Skin, window: &mut gpui::Window, cx: &mut App) {
    let viewport = window.viewport_size();
    let position = if scene == Scene::FilesDrop {
        let (x, y) = files_row_point(skin, 0.);
        gpui::point(px(x), px(y))
    } else {
        gpui::point(viewport.width * 0.6, viewport.height * 0.5)
    };
    let paths = ExternalPaths(
        [
            "/Users/admin/Desktop/acl-edge.cfg",
            "/Users/admin/Desktop/banner.txt",
        ]
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect(),
    );
    let mut events = vec![
        PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }),
        PlatformInput::FileDrop(FileDropEvent::Pending { position }),
    ];
    if scene == Scene::TerminalDropUpload {
        events.push(PlatformInput::FileDrop(FileDropEvent::Submit { position }));
    }
    for event in events {
        window.dispatch_event(event, cx);
    }
}

/// Mapped keys for the settings page: one in the clear, one secret
/// (`docs/11` M2-T13).
struct FakeMappedKeys;

impl nsn_ui::mapped_keys_source::MappedKeysSource for FakeMappedKeys {
    fn list(&self) -> SourceReply<Vec<nsn_core::MappedKey>> {
        let key =
            |id: &str, chord: &str, description: &str, command: Option<&str>| nsn_core::MappedKey {
                id: id.to_owned(),
                chord: chord.to_owned(),
                description: description.to_owned(),
                command: command.map(str::to_owned),
                cleared: false,
            };
        reply(Ok(vec![
            key("a", "ctrl-alt-1", "Show version", Some("show version")),
            key("b", "ctrl-alt-2", "Enable", None),
        ]))
    }

    fn save(&self, _id: Option<&str>, _draft: nsn_backend::MappedKeyDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn can_reveal(&self) -> bool {
        true
    }

    fn reveal(&self, _id: &str) -> SourceReply<Secret<String>> {
        reply(Ok(Secret::new("enable secret".to_owned())))
    }
}

/// The built-in paste presets and one of the user's own, for the Clipboard page
/// and the paste review (`docs/11` M2-T13).
struct FakePastePresets;

impl nsn_ui::paste_presets_source::PastePresetsSource for FakePastePresets {
    fn list(&self) -> SourceReply<Vec<nsn_core::PastePreset>> {
        let preset = |id: &str, name: &str, steps: &[&str], built_in: bool| {
            let own = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
            nsn_core::PastePreset {
                id: id.to_owned(),
                name: name.to_owned(),
                steps: own(steps),
                built_in,
            }
        };
        reply(Ok(vec![
            preset(
                "ios-clean",
                "IOS clean paste",
                &[
                    "normalize-lf",
                    "strip-trailing-ws",
                    "collapse-blank-lines",
                    "strip-comments",
                ],
                true,
            ),
            preset(
                "junos-set",
                "Junos set-mode",
                &["normalize-lf", "strip-trailing-ws", "display-set-to-set"],
                true,
            ),
            preset(
                "panos",
                "PAN-OS",
                &["normalize-lf", "strip-trailing-ws"],
                true,
            ),
            preset("linux-shell", "Linux shell", &["normalize-lf"], true),
            preset("raw", "Raw", &[], true),
            preset("lab", "Lab snippets", &["normalize-lf", "dedent"], false),
        ]))
    }

    fn save(&self, _id: Option<&str>, _draft: nsn_backend::PastePresetDraft) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn delete(&self, _id: &str) -> SourceReply<()> {
        reply(Ok(()))
    }

    fn restore_built_ins(&self) -> SourceReply<()> {
        reply(Ok(()))
    }
}

/// A clipboard history with clips to clear.
struct FakeClips;

impl nsn_ui::clip_source::ClipSource for FakeClips {
    fn record(&self, _copy: nsn_backend::ClipCopy) {}

    fn list(&self) -> nsn_ui::clip_source::ClipReply<Vec<nsn_backend::ClipEntry>> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let clip = |id: &str, pinned: bool| nsn_backend::ClipEntry {
            id: id.to_owned(),
            content: format!("show version {id}"),
            origin: nsn_backend::ClipOrigin::Selection,
            tab: "core-rtr".to_owned(),
            copied_at: 1,
            pinned,
        };
        let _ = sender.send(Ok(vec![
            clip("a", false),
            clip("b", true),
            clip("c", false),
        ]));
        receiver
    }

    fn set_pinned(&self, _id: &str, _pinned: bool) -> nsn_ui::clip_source::ClipReply<()> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(Ok(()));
        receiver
    }

    fn delete(&self, _id: &str) -> nsn_ui::clip_source::ClipReply<()> {
        self.set_pinned("", false)
    }

    fn clear_unpinned(&self) -> nsn_ui::clip_source::ClipReply<usize> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = sender.send(Ok(2));
        receiver
    }
}

/// Two saved layouts, as the layouts list shows them.
fn sample_workspace() -> FakeWorkspaceSource {
    let source = FakeWorkspaceSource::new();
    source.seed_layout("Core site", "{}");
    source.seed_layout("Branch rollout", "{}");
    source
}

/// Open the context menu of the first tunnel in the Tunnels popover.
fn open_tunnel_menu(
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let Some(view) = shell.tunnels_view() else {
        return;
    };
    let Some(snapshot) = view.read(cx).snapshots().first().cloned() else {
        return;
    };
    let items = view.read(cx).context_menu_items(&snapshot, cx);
    let viewport = window.viewport_size();
    let at = gpui::point(viewport.width * 0.5, viewport.height * 0.6);
    shell.context_menu().update(cx, |menu, cx| {
        menu.open(
            snapshot.tunnel.name.clone(),
            items,
            MenuPlacement::Pointer(at),
            window,
            cx,
        );
    });
}

/// Give the window a settings model over an empty table.
fn give_settings(skin: Skin, shell: &mut ShellView, cx: &mut gpui::Context<ShellView>) {
    let actions = ActionSet::local_shell(skin, false).with_sessions();
    let model = cx.new(|cx| {
        SettingsModel::new(
            Rc::new(Registry::new(skin, &actions)),
            Some(Rc::new(FakeSettings::default()) as Rc<dyn SettingsSource>),
            cx,
        )
    });
    shell.set_settings(model, cx);
}

/// The Topologies section's scenes: the section with the Credentials, Recent
/// and Favorites sections folded so it is in view, a row's menu, a folder's
/// menu and the New Topology modal.
fn topology_scene(
    scene: Scene,
    skin: Skin,
    shell: &mut ShellView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<ShellView>,
) {
    let Some(sidebar) = shell.sidebar() else {
        return;
    };
    sidebar.update(cx, |sidebar, cx| {
        for section in ["favorites", "recent", "profiles"] {
            if !sidebar.section_collapsed(section) {
                sidebar.toggle_section(section, cx);
            }
        }
        match scene {
            Scene::TopologyMenu => {
                sidebar.select("topology:Sites/dc1.drawio", cx);
                cx.emit(SidebarEvent::ContextMenu {
                    id: Some("topology:Sites/dc1.drawio".to_owned()),
                    position: topology_point(skin, false),
                });
            }
            Scene::TopologyFolderMenu => {
                sidebar.select("tfolder:Sites", cx);
                cx.emit(SidebarEvent::ContextMenu {
                    id: Some("tfolder:Sites".to_owned()),
                    position: topology_point(skin, true),
                });
            }
            Scene::TopologyNew => sidebar.select("tfolder:Sites", cx),
            _ => sidebar.select("topology:Sites/dc1.drawio", cx),
        }
    });
    if scene == Scene::TopologyNew {
        shell.perform(ChromeAction::NewTopology, window, cx);
        if let Some(dialog) = shell.topology_dialog()
            && let Some(name) = dialog.read(cx).name_field()
        {
            name.update(cx, |field, cx| field.set_text("Branch offices", cx));
        }
    }
}

/// Where the `dc1` row, or the `Sites` folder row, is, for the scenes that open
/// its menu.
fn topology_point(skin: Skin, folder: bool) -> gpui::Point<gpui::Pixels> {
    let (site, dc1) = match skin {
        Skin::MacOs => (379., 409.),
        Skin::Windows11 => (385., 421.),
        Skin::Gnome => (449., 487.),
    };
    gpui::point(px(110.), px(if folder { site } else { dc1 }))
}

/// The topology library of the Topologies scenes, in a folder of its own: a
/// `Sites` folder with two topologies (`dc1` has devices and links), a `Lab`
/// folder and two topologies at the top.
fn sample_library() -> Rc<FolderTopologySource> {
    let folder =
        std::env::temp_dir().join(format!("nsn-gallery-topologies-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let source = FolderTopologySource::open(folder).expect("the sample library opens");
    let library = source.library();
    for path in [
        "Sites/dc1",
        "Sites/dc2",
        "Lab/spine-leaf",
        "campus",
        "wan-edge",
    ] {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        if !folder.is_empty() {
            let _ = library.create_folder("", folder);
        }
        library.create(folder, name).expect("a sample topology");
    }
    let location = TopologyLocation::Library("Sites/dc1.drawio".to_owned());
    let loaded = library.read(&location).expect("the sample reads");
    library
        .write(&location, &sample_topology(), Some(loaded.version))
        .expect("the sample is written");
    Rc::new(source)
}

/// What discovery would hand over: a topology with no file yet.
fn discovered_topology() -> Topology {
    let mut topology = sample_topology();
    "Discovery 2026-12-13".clone_into(&mut topology.name);
    topology
}

/// The sample topology a tab reads: a spine-leaf pair with a firewall.
fn sample_topology() -> Topology {
    let mut topology = Topology::new("dc1");
    let draft = |name: &str, kind: DeviceKind| DeviceDraft {
        name: name.to_owned(),
        kind,
        address: None,
        chassis_id: None,
        session_id: None,
        vendor: None,
        platform: None,
    };
    let spines: Vec<String> = ["spine-1", "spine-2"]
        .into_iter()
        .map(|name| topology.add_device(draft(name, DeviceKind::Switch), 0))
        .collect();
    let leaves: Vec<String> = ["leaf-1", "leaf-2", "leaf-3", "leaf-4"]
        .into_iter()
        .map(|name| topology.add_device(draft(name, DeviceKind::Switch), 0))
        .collect();
    let firewall = topology.add_device(draft("fw-edge", DeviceKind::Firewall), 0);
    for (index, leaf) in leaves.iter().enumerate() {
        for spine in &spines {
            topology.add_link(
                Endpoint::new(spine, &format!("Eth1/{}", index + 1)),
                Endpoint::new(leaf, "Eth1/49"),
                Protocol::Lldp,
                0,
            );
        }
    }
    for spine in &spines {
        topology.add_link(
            Endpoint::new(spine, "Eth1/32"),
            Endpoint::new(&firewall, "Gi0/1"),
            Protocol::Lldp,
            0,
        );
    }
    topology
}
/// The assistant's providers for the Settings > AI scenes (`docs/12` M3-T4):
/// one of each state, so a page shows them all at once.
struct FakeAi;

fn ai_reply<T>(value: Result<T, nsn_ui::ai_source::AiFailure>) -> nsn_ui::ai_source::AiReply<T> {
    let (sender, receiver) = oneshot::channel();
    let _ = sender.send(value);
    receiver
}

impl nsn_ui::ai_source::AiSource for FakeAi {
    fn providers(&self) -> nsn_ui::ai_source::AiReply<Vec<nsn_backend::AiProviderInfo>> {
        use nsn_backend::{AiProviderInfo, AiProviderKind, KeyState, Protection};
        let info = |kind: AiProviderKind| AiProviderInfo {
            kind,
            enabled: false,
            base_url: String::new(),
            default_model: None,
            models: Vec::new(),
            max_tokens: None,
            header_names: Vec::new(),
            verify_tls: true,
            ca_pem: String::new(),
            key: KeyState::Missing,
            is_default: false,
            saved: false,
            protection: Protection::Tls,
        };
        let mut anthropic = info(AiProviderKind::Anthropic);
        anthropic.enabled = true;
        anthropic.saved = true;
        anthropic.key = KeyState::Saved;
        anthropic.is_default = true;
        anthropic.models = vec![
            "claude-sonnet-5-5".to_owned(),
            "claude-haiku-4-5".to_owned(),
        ];
        anthropic.default_model = Some("claude-sonnet-5-5".to_owned());
        let mut openai = info(AiProviderKind::OpenAi);
        openai.enabled = true;
        openai.saved = true;
        openai.key = KeyState::Saved;
        let mut ollama = info(AiProviderKind::Ollama);
        ollama.enabled = true;
        ollama.saved = true;
        "http://192.168.1.20:11434".clone_into(&mut ollama.base_url);
        ollama.protection = Protection::PlainPrivate;
        let mut litellm = info(AiProviderKind::LiteLlm);
        litellm.enabled = true;
        litellm.saved = true;
        litellm.key = KeyState::Saved;
        "https://litellm.lab.example.net".clone_into(&mut litellm.base_url);
        litellm.verify_tls = false;
        let mut custom = info(AiProviderKind::Custom);
        custom.enabled = true;
        custom.saved = true;
        custom.key = KeyState::Saved;
        "https://llm.example.net/v1".clone_into(&mut custom.base_url);
        custom.header_names = vec!["X-Gateway-Token".to_owned()];
        "-----BEGIN CERTIFICATE-----\nMIIBszCCAVmgAwIBAgIUQ0xhYiBDQQ==\n-----END CERTIFICATE-----"
            .clone_into(&mut custom.ca_pem);
        ai_reply(Ok(vec![
            anthropic,
            openai,
            ollama,
            info(AiProviderKind::OpenRouter),
            litellm,
            custom,
        ]))
    }

    fn save(&self, _draft: nsn_backend::AiProviderDraft) -> nsn_ui::ai_source::AiReply<()> {
        ai_reply(Ok(()))
    }

    fn remove_key(&self, _kind: nsn_backend::AiProviderKind) -> nsn_ui::ai_source::AiReply<()> {
        ai_reply(Ok(()))
    }

    fn test(&self, draft: nsn_backend::AiProviderDraft) -> nsn_ui::ai_source::AiReply<Vec<String>> {
        if draft.kind == nsn_backend::AiProviderKind::Ollama {
            return ai_reply(Err(nsn_ui::ai_source::AiFailure {
                kind: nsn_ui::sessions_source::FailureKind::Other,
                title: "Cannot connect".to_owned(),
                detail: "Nothing answered at http://192.168.1.20:11434. Check that the server is running and the address is right.".to_owned(),
            }));
        }
        ai_reply(Ok(vec![
            "gpt-5".to_owned(),
            "gpt-5-mini".to_owned(),
            "o4-mini".to_owned(),
        ]))
    }

    fn set_default(&self, _kind: nsn_backend::AiProviderKind) -> nsn_ui::ai_source::AiReply<()> {
        ai_reply(Ok(()))
    }

    fn usage(&self) -> nsn_ui::ai_source::AiReply<Vec<nsn_backend::ProviderUsage>> {
        ai_reply(Ok(vec![
            nsn_backend::ProviderUsage {
                kind: nsn_backend::AiProviderKind::Anthropic,
                usage: nsn_core::TokenUsage {
                    requests: 14,
                    input: 18_420,
                    output: 3_105,
                    estimated: false,
                },
            },
            nsn_backend::ProviderUsage {
                kind: nsn_backend::AiProviderKind::Ollama,
                usage: nsn_core::TokenUsage {
                    requests: 3,
                    input: 1_200,
                    output: 640,
                    estimated: true,
                },
            },
        ]))
    }

    fn reset_usage(&self) -> nsn_ui::ai_source::AiReply<()> {
        ai_reply(Ok(()))
    }

    fn try_sanitizer(&self, trial: &nsn_backend::SanitizerTrial) -> nsn_backend::SanitizerOutcome {
        let mut output = trial.sample.clone();
        let mut redactions = 0;
        if trial.ipv4 && output.contains("10.20.30.40") {
            output = output.replace("10.20.30.40", "[IP-1]");
            redactions += 1;
        }
        nsn_backend::SanitizerOutcome {
            output,
            redactions,
            problems: Vec::new(),
        }
    }

    fn mandatory_rules(&self) -> nsn_backend::MandatoryRules {
        nsn_backend::MandatoryRules {
            version: 2,
            rules: vec![
                nsn_backend::MandatoryRule {
                    name: "Passwords and secrets",
                    detail: "Enable, user and Type 5, 7 and 9 secrets.",
                },
                nsn_backend::MandatoryRule {
                    name: "SNMP communities",
                    detail: "Community strings on snmp-server lines.",
                },
                nsn_backend::MandatoryRule {
                    name: "Private keys",
                    detail: "PEM private key blocks.",
                },
            ],
        }
    }
}
