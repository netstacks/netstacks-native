//! Skinned application shell backed by real local-shell tabs.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClipboardItem, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, Role,
    ScrollHandle, SharedString, Size, Subscription, Task, WeakEntity, Window, WindowButton,
    WindowButtonLayout, WindowControlArea, WindowHandle, div, point, prelude::*, px, size,
};
use nsn_backend::{
    ClipCopy, ClipOrigin, GuardPrompt, HostKeyPromptKind, SessionPrompt, SessionStats, TermSignal,
    VaultFailure,
};
use nsn_core::{
    BackendIdentity, ConnectTarget, ConsoleTransport, CredentialRef, NextAction, SessionId,
    SessionLog, UserFacing,
};
use nsn_term::{
    FairMutex, Link, Shell, TerminalModel, TerminalTheme, WindowSize, paste_needs_review,
};
use nsn_topology::TopologyLocation;

use crate::bulk_source::BulkSource;
use crate::catalog_tree::{RowRef, SortOrder, folder_row};
use crate::clip_source::ClipSource;
use crate::command_safety::CommandWatch;
use crate::dialogs::{
    BroadcastDialog, BroadcastDraft, BroadcastResultsDialog, CommandWarningDialog, DeleteDialog,
    DialogEvent, FilesDialog, FilesQuestion, FolderDialog, GuardHoldDialog, HostKeyDialog,
    ImportDialog, ImportResultsDialog, LayoutNameDialog, MultiSendDialog, NetStacksImportDialog,
    NetStacksOfferDialog, PaletteDialog, PreviewTarget, ProfileDialog, QuickConnectDialog,
    SaveSessionDialog, SecretDialog, SessionDialog, SessionLogDialog, SnippetDialog,
    TerminalPreview, TopologyDialog, TopologyJob, UnpinDialog, VaultDialog, VaultDialogKind,
};
use crate::files_source::FilesSource;
use crate::host_key_source::HostKeySource;
use crate::inbox::{EventQueue, EventSender, event_channel};
use crate::palette::{self, LAYOUT_LABEL};
use crate::panes::{Direction, Edge, PaneLayout};
use crate::recordings_source::RecordingSource;
use crate::session_logs_source::SessionLogSource;
use crate::session_settings::{
    Application, Origin, PROMPT_WINDOW_BYTES, effective, ends_in_prompt, local_echo_bytes,
};
use crate::sessions_source::{CatalogData, SessionsSource};
use crate::settings::{Registry, Settings, SettingsModel, keys as setting_keys};
use crate::skin::actions;
use crate::skin::{
    ActionSet, ActionState, ChromeAction, MenuGroup, Sidebar, SidebarEvent, TabConnectionState,
    TabStrip, TabStripEvent, UserShortcuts, context_items, install_menus, menu_tree,
    native_menu_bar, shortcut,
};
use crate::terminal_settings::TerminalSettings;
use crate::titles;
use crate::tokens::{Skin, Theme};
use crate::tunnels_source::TunnelsSource;
use crate::vault_source::{VaultInfo, VaultSource};
use crate::views::{
    ClipHistoryView, EnrichCard, FindBar, FindBarEvent, GridFit, SnippetsView, TerminalView,
    TerminalViewEvent, TokenTarget, TunnelsView, default_terminal_theme, resolve_font_family,
};
use crate::widgets::icon::icon_size;
use crate::widgets::{
    Badge, Button, ButtonVariant, ContextMenu, ContextMenuEvent, ContextMenuItem, EmptyState, Icon,
    IconName, InfoPopover, InfoSpec, MenuPlacement, Modal, ModalEvent, Picker, PickerEvent,
    Popover, PopoverItem, PopoverKind, ResizeDrag, ResizeGhost, Surface, TextRole, Tone, badge_row,
    resize_handle, surface, text, title_block,
};
use nsn_core::HostKeyRecord;

mod ai;
mod arrange;
mod broadcast;
mod details;
mod enrich;
mod files;
mod groups;
mod highlights;
mod mapped_keys;
mod netstacks;
mod session_files;
mod status_line;
mod workspace;
pub use workspace::restore_palette_history;
mod multisend;
mod paste;
mod reconnect;
mod recordings;
mod safety;
mod session_logs;
mod sidebar_motion;
use sidebar_motion::SidebarMotion;
mod snippets;
mod topologies;
mod tree;

pub use arrange::PaneHeaderAccessibility;
pub(crate) use details::{format_bytes, format_date, format_uptime};
pub use groups::{MovedTab, WindowSeed, WindowSpawner};
pub use paste::PasteReview;
pub(crate) use recordings::clock_time;

/// Events emitted by the application shell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellEvent {
    /// The last tab closed and the window was asked to close.
    WindowCloseRequested,
    /// The window's tabs, panes or selected tab changed, so the layout kept
    /// between runs is out of date.
    LayoutChanged,
    /// The system switched between light and dark, which the theme may follow.
    AppearanceChanged,
}

/// Where a pane's session events are delivered: the window that shows the pane
/// now and the pane's id there. A tab moved to another window changes it, so
/// the session keeps reporting to whoever shows it.
type Route = Rc<RefCell<Option<(WindowHandle<ShellView>, u64)>>>;

/// One pane: a terminal with its session. A tab holds one pane, or several when
/// it is split (see [`TabGroup`]).
struct LocalTab {
    id: u64,
    /// Counts the sessions this pane has opened; events of an older one are stale.
    generation: u64,
    target: ConnectTarget,
    program: Option<Shell>,
    /// The colour theme of the saved session this pane opened, or the
    /// default one whose background is `bg.content`.
    theme: TerminalTheme,
    /// The name the pane starts with: the saved session's, the host, or
    /// "Local shell" (or what a restored pane was called).
    default_title: String,
    /// The title the device last set, if any.
    device_title: Option<String>,
    /// Where a local shell is, from its OSC 7 report, as a person reads it.
    place: Option<String>,
    /// The folder the session last reported with OSC 7, as the server names
    /// it: where files dropped on an SSH terminal go.
    remote_dir: Option<String>,
    /// The name the pane shows, before any number that tells it from another
    /// tab (see [`titles`]).
    title: SharedString,
    state: TabConnectionState,
    detail: Option<SharedString>,
    failure: Option<TabFailure>,
    /// Whether a lost transport reconnects this pane by itself.
    standing: reconnect::Standing,
    /// Whether input typed here goes to the other panes with this on, and theirs here.
    multi_send: bool,
    /// The reconnect cycle, from a lost transport until it is up again or stops.
    reconnect: Option<reconnect::Reconnect>,
    terminal: Entity<TerminalView>,
    find: Entity<FindBar>,
    input: mpsc::Sender<TabCommand>,
    /// Byte counts and negotiated algorithms of the open session.
    stats: Option<Arc<SessionStats>>,
    /// When the open session came up.
    connected_at: Option<Instant>,
    /// The backend's id for the session, for starting and stopping a recording.
    session: Option<SessionId>,
    /// The recording running for this pane, if any, by its display name.
    recording: Option<SharedString>,
    /// Whether this pane's saved session asked to start recording on connect.
    auto_record: bool,
    /// The session log running for this pane, if any (`docs/11` M2-T11).
    session_log: Option<SessionLog>,
    /// Whether this pane's saved session asked to start logging on connect.
    auto_log: bool,
    /// The playback tab's state, when this pane plays back a recording.
    playback: Option<recordings::PlaybackState>,
    route: Route,
    /// What was typed since the last Enter, for the command warning.
    watch: CommandWatch,
    /// The timer that looks at an Enter waiting for the device's echo.
    enter_timer: Option<Task<()>>,
    /// Commands still to send after connecting.
    auto: Option<AutoCommands>,
    /// Listeners of the window that shows the pane; replaced when it moves.
    subscriptions: Vec<Subscription>,
}

/// The commands a saved session sends once its device shows a prompt, in order.
struct AutoCommands {
    remaining: VecDeque<String>,
    /// Bytes of output received when the last command was sent.
    after: u64,
    /// Whether a command was sent, so the next waits for the output it causes.
    sent_any: bool,
}

/// One tab: its panes in slot order, how they are laid out and which has focus.
struct TabGroup {
    /// The tab's id in the strip.
    id: u64,
    layout: PaneLayout,
    /// Pane ids, one per slot of `layout`.
    panes: Vec<u64>,
    /// The slot of the focused pane.
    focused: usize,
}

/// A prompt that waits for its modal, with the session it came from.
struct PendingPrompt {
    tab: u64,
    generation: u64,
    prompt: PromptKind,
}

/// What a session asks the user.
enum PromptKind {
    /// A host key, password, passphrase or keyboard-interactive answer.
    Session(SessionPrompt),
    /// Session Guard held a line.
    Guard(GuardPrompt),
    /// A Files tab asks: a new folder's name, a delete, a conflict.
    Files(FilesQuestion),
}

enum DialogKind {
    HostKey(Entity<HostKeyDialog>),
    Secret(Entity<SecretDialog>),
    Vault(Entity<VaultDialog>),
    QuickConnect(Entity<QuickConnectDialog>),
    Palette(Entity<PaletteDialog>),
    Session(Entity<SessionDialog>),
    Folder(Entity<FolderDialog>),
    Profile(Entity<ProfileDialog>),
    Delete(Entity<DeleteDialog>),
    Unpin(Entity<UnpinDialog>),
    Snippet(Entity<SnippetDialog>),
    SaveSession(Entity<SaveSessionDialog>),
    /// Save Layout: the name (`docs/11` M2-T14).
    LayoutName(Entity<LayoutNameDialog>),
    /// New Topology, New Topology Folder and the topology Delete (`docs/12` M3-T10).
    Topology(Entity<TopologyDialog>),
    /// The command warning, before a risky line is sent.
    Warning(Entity<CommandWarningDialog>),
    /// The command warning over a mapped key's command, which it sends once answered.
    MappedKeyWarning(Entity<CommandWarningDialog>, String),
    /// Session Guard held a line.
    Hold(Entity<GuardHoldDialog>),
    /// A Files tab's question, or the upload of files dropped on a terminal.
    Files(Entity<FilesDialog>),
    /// The Start Session Log modal (`docs/11` M2-T11).
    SessionLog(Entity<SessionLogDialog>),
    /// The Broadcast confirm, before multi-send turns on (`docs/11` M2-T12).
    MultiSend(Entity<MultiSendDialog>),
    /// Broadcast Command: the command and its timeout (`docs/11` M2-T12).
    Broadcast(Entity<BroadcastDialog>),
    /// The command warning over a broadcast, with what Execute asked for.
    BroadcastWarning(
        Entity<CommandWarningDialog>,
        broadcast::Targets,
        BroadcastDraft,
    ),
    /// What each target of a broadcast answered.
    BroadcastResults(Entity<BroadcastResultsDialog>),
    /// What an import of sessions created and skipped (`docs/11` M2-T15).
    ImportResults(Entity<ImportResultsDialog>),
    Import(Entity<ImportDialog>),
    /// Import from `NetStacks` Terminal (`docs/11` M2-T17).
    NetStacksImport(Entity<NetStacksImportDialog>),
    /// The first-start offer of that import.
    NetStacksOffer(Entity<NetStacksOfferDialog>),
}

/// The modal that is open. At most one is, besides the paste review.
struct ActiveDialog {
    /// The tab whose session asked, for prompts.
    tab: Option<u64>,
    kind: DialogKind,
    /// Whether the sidebar had the keyboard when the modal opened, so it gets it back.
    from_sidebar: bool,
    _subscription: Subscription,
}

/// The trust store behind the Host key popover and the keys it lists.
struct HostKeysUi {
    source: Rc<dyn HostKeySource>,
    keys: Vec<HostKeyRecord>,
}

struct VaultUi {
    source: Rc<dyn VaultSource>,
    info: Option<VaultInfo>,
}

/// The saved-session catalogue of the window and the sidebar that shows it.
struct SessionsUi {
    source: Rc<dyn SessionsSource>,
    sidebar: Entity<Sidebar>,
    data: CatalogData,
    /// Ids of the folder rows that are open, kept across reloads.
    expanded: BTreeSet<String>,
    /// Every folder id the sidebar has shown, so only a new folder starts open.
    seen_folders: BTreeSet<String>,
    _subscription: Subscription,
}

/// What the Edit actions (Cut, Copy, Paste, Paste Raw, Select All) act on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditTarget {
    /// The active terminal: the keyboard is in it, or in the window's chrome.
    Terminal,
    /// The element that has the keyboard, which handles the actions itself
    /// (a text field) or not at all (the sidebar).
    Focused,
    /// Nothing: a right-click on a surface that takes no keyboard.
    Nothing,
}

/// A closed tab, kept so Reopen Closed Tab can open it again: each pane's
/// target, name and program, and how the panes were laid out.
#[derive(Clone)]
struct ClosedTab {
    layout: PaneLayout,
    focused: usize,
    panes: Vec<(ConnectTarget, String, Option<Shell>)>,
}

/// What a drag over a pane of the selected tab would do if it were dropped now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PaneDrop {
    /// A dragged tab joins the split on `edge` of the pane in `slot`.
    Split {
        /// The pane the pointer is over.
        slot: usize,
        /// The side of it the new pane takes.
        edge: Edge,
    },
    /// A dragged pane takes the place of the pane in `slot`, and that one its place.
    Swap {
        /// The pane the pointer is over.
        slot: usize,
    },
    /// Dragged sessions open in tabs of their own; `slot` is the pane the pointer is over.
    Open {
        /// The pane the pointer is over.
        slot: usize,
    },
}

/// What a pane header carries while it is dragged to reorder the panes.
#[derive(Clone, Debug)]
struct PaneDrag {
    pane: u64,
}

/// The most recently closed tabs of every window, newest first.
#[derive(Default)]
struct ClosedTabs(VecDeque<ClosedTab>);

impl gpui::Global for ClosedTabs {}

/// How many closed tabs Reopen Closed Tab remembers.
/// What the auto-hidden sidebar is doing.
#[derive(Clone, Copy, Default)]
struct Peek {
    /// It is showing over the content.
    shown: bool,
    /// The pointer is over it.
    hovered: bool,
}

/// How long the auto-hidden sidebar stays after the pointer leaves it.
const PEEK_DELAY: Duration = Duration::from_millis(300);
/// The width of the window-edge strip that shows the auto-hidden sidebar.
const HOT_ZONE: f32 = 6.;

const CLOSED_TAB_LIMIT: usize = 10;

/// The Edit actions of the global context menu, for any surface without a
/// menu of its own (`docs/00` §16.8).
const FALLBACK_MENU: [ChromeAction; 4] = [
    ChromeAction::Cut,
    ChromeAction::Copy,
    ChromeAction::Paste,
    ChromeAction::SelectAll,
];

/// The terminal's context menu, in sections. The link actions join it, after
/// the first section, when the right-click was over a link; Edit Session… is
/// there only for a saved session's tab (`ShellView::tab_menu_state`).
const TERMINAL_MENU: [&[ChromeAction]; 6] = [
    &[
        ChromeAction::Copy,
        ChromeAction::Paste,
        ChromeAction::PasteRaw,
        ChromeAction::SelectAll,
        ChromeAction::Find,
    ],
    &[
        ChromeAction::ClearScrollback,
        ChromeAction::ResetTerminal,
        ChromeAction::SendBreak,
        ChromeAction::ScrollToTop,
        ChromeAction::ScrollToBottom,
    ],
    &[ChromeAction::SplitHorizontal, ChromeAction::SplitVertical],
    &[ChromeAction::StartRecording, ChromeAction::StopRecording],
    &[ChromeAction::StartSessionLog, ChromeAction::StopSessionLog],
    &[ChromeAction::EditSession],
];

/// The tab context menu, in sections (`docs/00` §16.5). Choosing the tab's
/// right-click selects it first, so every item acts on it. Edit Session… is
/// there only for a tab opened from a saved session (`ShellView::tab_menu_state`).
const TAB_MENU: [&[ChromeAction]; 7] = [
    &[ChromeAction::DuplicateTab, ChromeAction::EditSession],
    &[
        ChromeAction::OpenFileBrowser,
        ChromeAction::CloseFileBrowser,
        ChromeAction::OpenConsole,
    ],
    &[ChromeAction::SplitHorizontal, ChromeAction::SplitVertical],
    &[ChromeAction::ToggleMultiSend],
    &[ChromeAction::PopOutTab],
    &[
        ChromeAction::CloseTab,
        ChromeAction::CloseOtherTabs,
        ChromeAction::CloseTabsToRight,
        ChromeAction::CloseAllTabs,
    ],
    &[ChromeAction::ReopenClosedTab],
];

/// The pane header's context menu (`docs/00` §16.6): Remove from Split, the
/// Add Tab to Split submenu, Close Pane, the multi-send toggles, then the exits. The Move items come
/// first, only in the directions that have a pane to swap with.
const PANE_MENU: [&[ChromeAction]; 4] = [
    &[ChromeAction::RemoveFromSplit],
    &[ChromeAction::ClosePane],
    &[
        ChromeAction::ToggleMultiSend,
        ChromeAction::ToggleMultiSendAll,
    ],
    &[ChromeAction::ExitSplitView, ChromeAction::CloseAllAndExit],
];

const INITIAL_SIZE: WindowSize = WindowSize {
    num_lines: 24,
    num_cols: 80,
    cell_width: 8,
    cell_height: 16,
};

/// The console target a saved session opens, or none when no console access is
/// set: its host and port go together (`docs/11` M2-T6).
fn console_target_for(session: &nsn_core::SavedSession) -> Option<ConnectTarget> {
    let host = session.console_host.as_deref()?.trim();
    if host.is_empty() {
        return None;
    }
    let port = u16::try_from(session.console_port?).ok()?;
    if port == 0 {
        return None;
    }
    let transport = match session.console_protocol {
        Some(nsn_core::SessionProtocol::Telnet) => ConsoleTransport::Telnet,
        _ => ConsoleTransport::Ssh,
    };
    let wake_delay_ms = session
        .console_wake_delay_ms
        .and_then(|ms| u64::try_from(ms).ok())
        .unwrap_or(300)
        .clamp(1, 60_000);
    Some(ConnectTarget::Console {
        backend: BackendIdentity::Local,
        host: host.to_owned(),
        port,
        transport,
        credential: session.console_profile_id.clone().map(CredentialRef::from),
        legacy_algorithms: session.console_legacy_algorithms,
        wake_delay_ms,
    })
}

fn new_model(scrollback: usize) -> Arc<FairMutex<TerminalModel>> {
    Arc::new(FairMutex::new(TerminalModel::new(80, 24, scrollback)))
}

/// A request from the shell to a tab's I/O source.
#[derive(Debug)]
pub enum TabCommand {
    /// Bytes the user typed or pasted, to send to the remote side.
    Write(Vec<u8>),
    /// The terminal grid changed size.
    Resize(WindowSize),
    /// An out-of-band signal: interrupt, suspend, quit, or break.
    Signal(TermSignal),
    /// Hold the serial break line (`docs/11` M2-T7). Transports without one ignore it.
    Break,
    /// Type the command of the secret mapped key with this id, then Enter
    /// (`docs/11` M2-T13). The runtime reads it from the vault.
    MappedKey(String),
}

/// A report from a tab's I/O source, delivered on the GPUI foreground.
#[derive(Debug)]
pub enum TabEvent {
    /// The backend's id for the session behind this tab, before it is up.
    SessionId(SessionId),
    /// The session is up.
    Running,
    /// The session's terminal model exists now; show it in place of the placeholder.
    Attached(AttachedModel),
    /// The session's byte counts and negotiated algorithms, for its details.
    Stats(Arc<SessionStats>),
    /// The terminal model changed and needs a redraw.
    Output,
    /// Session Guard held a line and waits for the user's answer on the prompt's own channel.
    GuardHold(TabGuardHold),
    /// The session needs the user: a host key, a password, a passphrase or an answer.
    ///
    /// The shell queues the prompt, shows its modal and sends the answer on the
    /// prompt's own channel.
    Prompt(TabPrompt),
    /// The session could not start or broke.
    Failed(TabFailure),
    /// The session ended.
    Closed(String),
    /// The transport broke under a session that was up: a reset, a timeout, a
    /// missed keepalive, an unplugged port. The text is as for [`TabEvent::Closed`];
    /// a tab whose saved session asks for it reconnects by itself.
    ConnectionLost(String),
    /// The remote side set a title.
    Title(String),
    /// The remote side reset the title.
    ResetTitle,
    /// The shell reported its working directory (OSC 7) as a `file://` URL.
    WorkingDirectory(String),
    /// The remote side stored text on the clipboard.
    Clipboard(String),
    /// The remote side rang the bell.
    Bell,
}

/// A prompt from a session, handed to the shell to show.
///
/// It has no useful `Debug`: a secret prompt's channel carries what the user types.
#[derive(Clone)]
pub struct TabPrompt(pub SessionPrompt);

impl fmt::Debug for TabPrompt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TabPrompt")
    }
}

/// A line Session Guard held, handed to the shell to show.
///
/// It has no useful `Debug`: the line is something the user typed.
#[derive(Clone)]
pub struct TabGuardHold(pub GuardPrompt);

impl fmt::Debug for TabGuardHold {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TabGuardHold")
    }
}

/// Why a session failed, in the words of [`UserFacing`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabFailure {
    /// Short heading.
    pub title: String,
    /// What happened and what to do.
    pub detail: String,
    /// The next safe action the error offers.
    pub next: Option<NextAction>,
}

impl TabFailure {
    /// The title, detail and next action of `error`.
    #[must_use]
    pub fn from_error(error: &impl UserFacing) -> Self {
        Self {
            title: error.title().to_owned(),
            detail: error.detail(),
            next: error.next(),
        }
    }

    /// A failure that has only a message.
    #[must_use]
    pub fn message(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            next: None,
        }
    }

    /// The text for the status line.
    #[must_use]
    pub fn text(&self) -> String {
        format!("{}: {}", self.title, self.detail)
    }
}

/// A session's terminal model, handed to the shell when the session creates it.
#[derive(Clone)]
pub struct AttachedModel(pub Arc<FairMutex<TerminalModel>>);

impl fmt::Debug for AttachedModel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AttachedModel")
    }
}

/// Everything a source needs to open one tab's I/O.
pub struct TabRequest {
    /// The shell's id for this tab.
    pub id: u64,
    /// What to open: a local shell or a saved or ad-hoc SSH target.
    pub target: ConnectTarget,
    /// A program to run, for sources that run one.
    pub program: Option<Shell>,
    /// The terminal model the source feeds with remote output.
    pub model: Arc<FairMutex<TerminalModel>>,
    /// The id of the window that owns the tab.
    pub window_id: u64,
    /// The initial terminal grid size.
    pub size: WindowSize,
}

/// Opens the I/O behind a tab. The production source opens a
/// `TerminalService` session (see `backend_source`); tests use fakes.
pub trait TabSource {
    /// Start the session. Events go to `events`; the returned sender takes
    /// commands from the shell.
    ///
    /// # Errors
    ///
    /// Returns an error if the session's I/O cannot be started.
    fn open(
        &self,
        request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>>;
}

/// Sends events from a tab's I/O source to the shell and wakes it.
pub type TabEventSender = EventSender<TabEvent>;

/// One GPUI window with skin chrome and a focused local terminal.
pub struct ShellView {
    skin: Skin,
    theme: Theme,
    actions: ActionSet,
    weak_self: WeakEntity<Self>,
    source: Rc<dyn TabSource>,
    /// Every pane of the window, in the order they were opened.
    tabs: Vec<LocalTab>,
    /// The window's tabs, in strip order, each with its panes' ids.
    groups: Vec<TabGroup>,
    next_tab_id: u64,
    tab_strip: Entity<TabStrip>,
    sessions: Option<SessionsUi>,
    sidebar_visible: bool,
    /// The user opened the sidebar while the window is narrower than the breakpoint.
    sidebar_opened_narrow: bool,
    /// The auto-hidden sidebar: shown over the content, and under the pointer.
    peek: Peek,
    /// How the sidebar slides open and closed.
    sidebar_motion: SidebarMotion,
    /// How open the sidebar is in this frame: 0 closed, 1 open.
    sidebar_open: f32,
    /// The terminals keep their grid while the sidebar pushes the content.
    fit: GridFit,
    /// The loop that hides the shown sidebar once nothing keeps it open.
    peek_close: Option<Task<()>>,
    /// The window's size at the last render, for the responsive layout.
    viewport: Size<Pixels>,
    /// Where the macOS traffic lights were last put.
    traffic_lights: Option<Point<Pixels>>,
    /// The header or command-row actions that did not fit at the last render
    /// and are reached through the "…" menu instead.
    overflowed: Vec<ChromeAction>,
    /// The drawn application menu: a cascading context menu, rebuilt from the
    /// menu state each time it opens.
    app_menu: Entity<ContextMenu>,
    /// The keyboard focus of the hamburger or overflow button that opens it.
    app_menu_anchor: FocusHandle,
    /// The button's bounds in the window, where the menu hangs from.
    app_menu_bounds: ScrollHandle,
    /// Whether the menu was open when the pointer went down on its button:
    /// that press already closed it, so the click must not open it again.
    app_menu_pressed_open: Rc<Cell<bool>>,
    /// Whether the host draws the macOS menu bar; without one the header
    /// always carries the application menu button.
    native_menu_bar: bool,
    /// The Split menu of the chrome: the layouts and Close Pane that work now.
    split_menu: Entity<Popover>,
    /// The Session details popover.
    details: InfoPopover,
    /// The Host key popover.
    host_key_popover: InfoPopover,
    /// The trusted keys the Host key popover shows, for its Unpin actions.
    host_keys: Option<HostKeysUi>,
    /// Opens windows for moved tabs, when the host can.
    spawner: Option<Rc<dyn WindowSpawner>>,
    clip_history: Option<Entity<ClipHistoryView>>,
    snippets: Option<Entity<SnippetsView>>,
    /// The recordings a backend keeps, for recording and playback.
    recordings: Option<Rc<dyn RecordingSource>>,
    /// The session logs a backend keeps, for logging (`docs/11` M2-T11).
    session_logs: Option<Rc<dyn SessionLogSource>>,
    ai: Option<ai::AiState>,
    /// The mapped keys a backend keeps (`docs/11` M2-T13).
    mapped: Option<mapped_keys::MappedKeyState>,
    /// Saved layouts and what the palette remembers.
    workspace: Option<Rc<dyn crate::workspace_source::WorkspaceSource>>,
    /// Session files and database transfers (`docs/11` M2-T15).
    data: Option<Rc<dyn crate::data_source::DataSource>>,
    /// Which settings pages exist, for the palette.
    served: crate::settings::Served,
    /// What the status line says about a mapped key waiting for the vault.
    mapped_hint: Option<SharedString>,
    /// Broadcast Command, when the backend serves it (`docs/11` M2-T12).
    bulk: Option<Rc<dyn BulkSource>>,
    /// Reads the results of the broadcast that is open; dropping it stops the targets.
    broadcast_run: Option<Task<()>>,
    /// The lookup card of identifiers in the terminal, when the backend serves enrichment.
    enrich: Option<Entity<EnrichCard>>,
    /// The highlight rules this window applies.
    highlights: Option<highlights::HighlightState>,
    /// Standalone tunnels and active per-session forwards, when the backend serves them.
    tunnels: Option<(Rc<dyn TunnelsSource>, Entity<TunnelsView>)>,
    /// SFTP, when the backend serves it.
    files: Option<Rc<dyn FilesSource>>,
    /// The window's Files tabs, which the strip shows beside the terminal tabs.
    files_tabs: Vec<files::FilesTab>,
    /// Files dropped on an SSH terminal, waiting for the upload question.
    files_drop: Option<files::FilesDrop>,
    /// The topology library, when the backend serves it (`docs/12` M3-T10).
    topologies: Option<topologies::TopologiesUi>,
    /// The window's topology tabs, which the strip shows beside the terminal tabs.
    topology_tabs: Vec<topologies::TopologyTab>,
    paste_modal: Entity<Modal>,
    paste_review: Rc<RefCell<Option<PasteReview>>>,
    /// The preset picker of the paste review.
    paste_picker: Entity<Picker>,
    /// The paste presets, when the backend keeps them.
    paste_presets: Option<paste::PresetState>,
    prompts: VecDeque<PendingPrompt>,
    dialog: Option<ActiveDialog>,
    /// A form that waits behind the vault modal it asked for.
    parked: Option<ActiveDialog>,
    vault: Option<VaultUi>,
    note: Option<SharedString>,
    /// The actions that work now, for the chrome's buttons (see [`Self::available_actions`]).
    shown_actions: ActionSet,
    /// What the menus show: every action that exists and whether it works now.
    menu_state: ActionState,
    /// The window's context menu.
    context_menu: Entity<ContextMenu>,
    /// What the open context menu's Edit actions act on.
    context_target: Option<EditTarget>,
    /// The link the terminal's context menu was opened over, for Copy Link and
    /// Open Link, until the menu has done its work.
    context_link: Option<Link>,
    /// What the tab or pane being dragged over the selected tab's panes would
    /// do if dropped now, with the pane the pointer is over.
    pane_drop: Option<(u64, PaneDrop)>,
    /// How wide the sidebar is, in logical pixels.
    sidebar_width: f32,
    /// How the sidebar orders its sessions.
    sidebar_sort: SortOrder,
    /// The keyboard focus of the sidebar's resize handle.
    resize_focus: FocusHandle,
    /// The terminal-area settings every pane follows.
    terminal_settings: TerminalSettings,
    /// The application's settings, which the window follows as they change.
    settings: Option<(Entity<SettingsModel>, Subscription)>,
    /// The settings as last applied: the model's, or the defaults without one.
    current: Settings,
    /// The Appearance setting's terminal colours, for tabs that name none.
    default_theme: Option<TerminalTheme>,
    /// A font the open session or profile form shows in the tabs it applies to.
    preview: Option<TerminalPreview>,
    action_focus: BTreeMap<ChromeAction, FocusHandle>,
    root_focus: FocusHandle,
    resolved_ui_font: SharedString,
    /// The user's home folder, so a local shell's folder reads `~/…`.
    home: Option<String>,
    /// The serial ports the session and quick-connect forms enumerate (`docs/11`
    /// M2-T7). The shell holds the source the runtime answers and the current
    /// list, so a picker can refresh.
    serial_source: Option<Rc<dyn crate::serial_source::SerialPortSource>>,
    serial_ports: Vec<nsn_core::SerialPortInfo>,
    _tab_strip_subscription: Subscription,
    _paste_modal_subscription: Subscription,
    _paste_picker_subscription: Subscription,
    _activation_subscription: Subscription,
    _appearance_subscription: Subscription,
    _context_menu_subscription: Subscription,
    _app_menu_subscription: Subscription,
}

impl ShellView {
    /// Create a shell and immediately open one real local-shell tab.
    #[must_use]
    pub fn new(
        skin: Skin,
        theme: Theme,
        actions: ActionSet,
        source: Rc<dyn TabSource>,
        initial_shell: Option<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut shell = Self::new_empty(skin, theme, actions, source, window, cx);
        shell.new_local_tab(initial_shell, window, cx);
        shell.refresh_actions(window, cx);
        shell
    }

    /// Create a shell with no tab. The caller fills it: with a tab of its own,
    /// with tabs restored from the last run (see [`ShellView::restore`]) or with
    /// a tab moved from another window (see [`ShellView::adopt`]).
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub fn new_empty(
        skin: Skin,
        theme: Theme,
        actions: ActionSet,
        source: Rc<dyn TabSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tab_strip = cx.new(|tab_cx| TabStrip::new(skin, theme, tab_cx));
        let tab_strip_subscription =
            cx.subscribe_in(&tab_strip, window, |this, _strip, event, window, cx| {
                this.on_tab_strip_event(event, window, cx);
            });
        let weak_shell = cx.weak_entity();
        let app_menu = cx.new(|menu_cx| ContextMenu::new("application-menu", theme, menu_cx));
        // The button shows the menu open; it follows the menu closing.
        let app_menu_subscription = cx.subscribe(&app_menu, |_this, _menu, _event, cx| cx.notify());
        let split_menu = build_split_menu(skin, theme, cx);
        let (details, host_key_popover) = build_info_popovers(skin, theme, &weak_shell, cx);
        let action_focus = actions
            .iter()
            .map(|action| (action, cx.focus_handle().tab_stop(true)))
            .collect();
        let resolved_ui_font = resolve_font_family(
            theme.typography.font_ui,
            "sans-serif",
            cx.text_system().as_ref(),
        );
        let root_focus = cx.focus_handle().tab_stop(true);
        let paste_review = Rc::new(RefCell::new(None));
        let paste_picker = paste::build_picker(theme, cx);
        let paste_modal = paste::build_modal(theme, &paste_review, &paste_picker, &root_focus, cx);
        let paste_picker_subscription = cx.subscribe_in(
            &paste_picker,
            window,
            |this, picker, _: &PickerEvent, _window, cx| {
                let chosen = picker.read(cx).selected().to_owned();
                this.choose_paste_preset(&chosen, cx);
            },
        );
        let paste_modal_subscription =
            cx.subscribe_in(&paste_modal, window, |this, _modal, event, window, cx| {
                this.on_paste_modal_event(*event, window, cx);
            });
        // Typing works as soon as the window is the active one again, with no
        // click: the keyboard goes back to the terminal when nothing else of
        // the window holds it, and the cursor redraws filled or hollow.
        let activation_subscription = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.focus_terminal_if_unclaimed(window, cx);
            }
            cx.notify();
        });
        // The theme may follow the system's light or dark.
        let appearance_subscription = cx.observe_window_appearance(window, |_this, _window, cx| {
            cx.emit(ShellEvent::AppearanceChanged);
        });
        let (context_menu, context_menu_subscription) = Self::build_context_menu(theme, window, cx);
        let current = Settings::defaults(Rc::new(Registry::new(skin, &actions)));
        let mut shell = Self {
            skin,
            theme,
            actions,
            weak_self: weak_shell,
            source,
            tabs: Vec::new(),
            groups: Vec::new(),
            next_tab_id: 1,
            tab_strip,
            sessions: None,
            sidebar_visible: true,
            sidebar_opened_narrow: false,
            peek: Peek::default(),
            sidebar_motion: SidebarMotion::new(true, Instant::now()),
            sidebar_open: 1.,
            fit: GridFit::Follow,
            peek_close: None,
            viewport: gpui::DEFAULT_WINDOW_SIZE,
            traffic_lights: None,
            overflowed: Vec::new(),
            app_menu,
            app_menu_anchor: cx.focus_handle().tab_stop(true),
            app_menu_bounds: ScrollHandle::new(),
            app_menu_pressed_open: Rc::new(Cell::new(false)),
            native_menu_bar: native_menu_bar(),
            split_menu,
            details,
            host_key_popover,
            host_keys: None,
            spawner: None,
            clip_history: None,
            snippets: None,
            recordings: None,
            session_logs: None,
            ai: None,
            mapped: None,
            workspace: None,
            data: None,
            served: crate::settings::Served::default(),
            mapped_hint: None,
            bulk: None,
            broadcast_run: None,
            enrich: None,
            highlights: None,
            tunnels: None,
            files: None,
            files_tabs: Vec::new(),
            files_drop: None,
            topologies: None,
            topology_tabs: Vec::new(),
            paste_modal,
            paste_review,
            paste_picker,
            paste_presets: None,
            prompts: VecDeque::new(),
            dialog: None,
            parked: None,
            vault: None,
            note: None,
            shown_actions: ActionSet::from_actions([]),
            menu_state: ActionState::default(),
            context_menu,
            context_target: None,
            pane_drop: None,
            sidebar_width: f32::from(theme.size.sidebar),
            sidebar_sort: SortOrder::default(),
            resize_focus: cx.focus_handle().tab_stop(true),
            context_link: None,
            terminal_settings: TerminalSettings::default(),
            settings: None,
            current,
            default_theme: None,
            preview: None,
            action_focus,
            root_focus,
            resolved_ui_font,
            home: std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .ok(),
            serial_source: None,
            serial_ports: Vec::new(),
            _tab_strip_subscription: tab_strip_subscription,
            _paste_modal_subscription: paste_modal_subscription,
            _paste_picker_subscription: paste_picker_subscription,
            _activation_subscription: activation_subscription,
            _appearance_subscription: appearance_subscription,
            _context_menu_subscription: context_menu_subscription,
            _app_menu_subscription: app_menu_subscription,
        };
        shell.refresh_actions(window, cx);
        shell
    }

    /// The window's context menu, and what its closing does.
    fn build_context_menu(
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Entity<ContextMenu>, Subscription) {
        let context_menu = cx.new(|menu_cx| ContextMenu::new("context-menu", theme, menu_cx));
        let subscription =
            cx.subscribe_in(&context_menu, window, |this, _menu, event, window, cx| {
                let ContextMenuEvent::Closed = event;
                this.context_target = None;
                this.refresh_actions(window, cx);
                // The chosen item runs after this; the link goes once it has.
                cx.spawn_in(window, async move |this, cx| {
                    let _ = this.update(cx, ShellView::forget_context_link);
                })
                .detach();
            });
        (context_menu, subscription)
    }

    /// Give the window a clipboard history. Copies from terminal tabs are stored
    /// through `source`, and the history popover appears in the chrome.
    ///
    /// Call it once, right after [`ShellView::new`], only when the history works:
    /// a window without one shows no history control (`docs/06` §10).
    pub fn set_clip_source(&mut self, source: Rc<dyn ClipSource>, cx: &mut Context<Self>) {
        let theme = self.theme;
        let shell = cx.weak_entity();
        // An icon like the other header buttons; the Windows command row adds its label.
        let (variant, labelled) = match self.skin {
            Skin::MacOs => (ButtonVariant::Capsule, false),
            Skin::Windows11 => (ButtonVariant::Quiet, true),
            Skin::Gnome => (ButtonVariant::Quiet, false),
        };
        self.clip_history = Some(cx.new(|history_cx| {
            ClipHistoryView::new(theme, variant, labelled, source, shell, history_cx)
        }));
        cx.notify();
    }

    /// Give the window the tunnel service behind the status line's **Tunnels**
    /// popover and per-session port forwards (`docs/11` M2-T9).
    pub fn set_tunnels_source(
        &mut self,
        source: Rc<dyn TunnelsSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let shell = self.weak_self.clone();
        let view_source = Rc::clone(&source);
        let view = cx.new(|view_cx| TunnelsView::new(theme, view_source, shell, window, view_cx));
        view.update(cx, |v, vcx| v.reload(window, vcx));
        let (sender, queue) = event_channel::<nsn_backend::TunnelEvent>();
        source.watch(sender);
        let queue = Rc::new(queue);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = queue.next().await {
                let alive = this
                    .update_in(cx, |shell, window, cx| match event {
                        nsn_backend::TunnelEvent::Updated => {
                            if let Some((_, view)) = &shell.tunnels {
                                view.update(cx, |v, vcx| v.reload(window, vcx));
                            }
                            cx.notify();
                        }
                        nsn_backend::TunnelEvent::Prompt(prompt) => {
                            shell.prompts.push_back(PendingPrompt {
                                tab: 0,
                                generation: 0,
                                prompt: PromptKind::Session(prompt),
                            });
                            shell.pump_prompts(window, cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    return;
                }
            }
        })
        .detach();
        self.tunnels = Some((source, view));
        cx.notify();
    }

    /// The Tunnels popover view, when the backend serves tunnels.
    #[must_use]
    pub fn tunnels_view(&self) -> Option<Entity<TunnelsView>> {
        self.tunnels.as_ref().map(|(_, view)| view.clone())
    }

    /// Open Settings directly on the Tunnels section.
    pub(crate) fn open_tunnels_settings(&self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(spawner) = &self.spawner {
            spawner.open_settings_section(crate::settings::Section::Tunnels, cx);
        }
    }

    /// Show a short non-secret note in the status line.
    pub(crate) fn set_status_note(
        &mut self,
        note: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.note = Some(note.into());
        cx.notify();
    }

    /// Follow the application's settings: apply them to every pane now, and
    /// again whenever they change. Without a model every setting has its default.
    pub fn set_settings(&mut self, model: Entity<SettingsModel>, cx: &mut Context<Self>) {
        let subscription = cx.observe(&model, |this, _model, cx| {
            this.apply_settings(cx);
        });
        self.settings = Some((model, subscription));
        self.apply_settings(cx);
    }

    /// The settings model the window follows, when it has one.
    #[must_use]
    pub fn settings_model(&self) -> Option<Entity<SettingsModel>> {
        self.settings.as_ref().map(|(model, _)| model.clone())
    }

    fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let Some((model, _)) = &self.settings else {
            return;
        };
        let settings = model.read(cx).settings().clone();
        let terminal = TerminalSettings::from_settings(&settings);
        let default_theme = settings.terminal_theme();
        if default_theme != self.default_theme {
            self.default_theme = default_theme;
            self.repaint_unsaved_tabs(cx);
        }
        self.apply_sidebar_settings(&settings, cx);
        let highlighting_changed = self.current.flag(setting_keys::HIGHLIGHT_ENABLED)
            != settings.flag(setting_keys::HIGHLIGHT_ENABLED);
        self.current = settings;
        self.apply_hostname_strip(cx);
        if !self.auto_hide() {
            // Back to the pinned sidebar, at once.
            self.peek.shown = false;
            self.peek_close = None;
        }
        self.apply_terminal_settings(terminal, cx);
        if highlighting_changed {
            self.apply_highlights(cx);
        }
        cx.notify();
    }

    /// Shorten hostnames in tab titles and session names as the settings say.
    fn apply_hostname_strip(&mut self, cx: &mut Context<Self>) {
        let names = self.current.hostname_strip();
        self.tab_strip.update(cx, |strip, cx| {
            strip.set_hostname_strip(names.clone(), cx);
        });
        if let Some(sidebar) = self.sidebar() {
            sidebar.update(cx, |sidebar, cx| sidebar.set_hostname_strip(names, cx));
        }
    }

    /// The theme the window is drawn with.
    #[must_use]
    pub const fn theme(&self) -> Theme {
        self.theme
    }

    /// Give the tabs whose saved session names no theme the default colours.
    fn repaint_unsaved_tabs(&mut self, cx: &mut Context<Self>) {
        let theme = self.default_terminal_theme();
        let unsaved = self
            .tabs
            .iter()
            .filter(|tab| self.saved_theme(&tab.target).is_none())
            .map(|tab| tab.id)
            .collect::<Vec<_>>();
        for tab in self.tabs.iter_mut().filter(|tab| unsaved.contains(&tab.id)) {
            tab.theme = theme.clone();
            tab.terminal.update(cx, |terminal, terminal_cx| {
                terminal.model().lock().set_theme(theme.clone());
                terminal_cx.notify();
            });
        }
    }

    /// Restyle the whole window with `theme`, as when the Appearance setting
    /// or the system switches between light and dark: the chrome, every
    /// popover and menu, the paste review and every pane. Tabs that name no
    /// terminal theme take the new content colour; an open dialog keeps its
    /// look until it closes.
    pub fn set_theme(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        self.resolved_ui_font = resolve_font_family(
            theme.typography.font_ui,
            "sans-serif",
            cx.text_system().as_ref(),
        );
        self.tab_strip
            .update(cx, |strip, cx| strip.set_theme(theme, cx));
        if let Some(sidebar) = self.sidebar() {
            sidebar.update(cx, |sidebar, cx| sidebar.set_theme(theme, cx));
        }
        self.split_menu
            .update(cx, |popover, cx| popover.set_theme(theme, cx));
        self.app_menu
            .update(cx, |menu, cx| menu.set_theme(theme, cx));
        self.details.set_theme(theme, cx);
        self.host_key_popover.set_theme(theme, cx);
        if let Some(history) = &self.clip_history {
            history.update(cx, |history, cx| history.set_theme(theme, cx));
        }
        if let Some(snippets) = &self.snippets {
            snippets.update(cx, |snippets, cx| snippets.set_theme(theme, cx));
        }
        if let Some(card) = &self.enrich {
            card.update(cx, |card, cx| card.set_theme(theme, cx));
        }
        if let Some((_, tunnels)) = &self.tunnels {
            tunnels.update(cx, |tunnels, cx| tunnels.set_theme(theme, cx));
        }
        self.theme_files(cx);
        self.theme_topologies(cx);
        self.paste_modal
            .update(cx, |modal, cx| modal.set_theme(theme, cx));
        self.context_menu
            .update(cx, |menu, cx| menu.set_theme(theme, cx));
        for tab in &self.tabs {
            tab.terminal
                .update(cx, |terminal, cx| terminal.set_theme(theme, cx));
            tab.find.update(cx, |find, cx| find.set_theme(theme, cx));
        }
        if self.default_theme.is_none() {
            self.repaint_unsaved_tabs(cx);
        }
        window.refresh();
        cx.notify();
    }

    /// The terminal colours of a tab whose saved session names none: the
    /// Appearance setting's, else the application's content colour.
    fn default_terminal_theme(&self) -> TerminalTheme {
        self.default_theme
            .clone()
            .unwrap_or_else(|| default_terminal_theme(&self.theme))
    }

    /// Scrollback lines for a new terminal on `target`: the saved session's,
    /// else the Terminal setting's.
    fn scrollback_for(&self, target: &ConnectTarget) -> usize {
        let lines = self.effective_for(target).map_or_else(
            || self.current.number(setting_keys::SCROLLBACK),
            |values| values.scrollback_lines.value,
        );
        usize::try_from(lines.clamp(0, crate::settings::MAX_SCROLLBACK)).unwrap_or_default()
    }

    /// What a saved session's tab uses: the session's values, then its credential
    /// profile's, then the settings (`docs/01` §3), with the font a form is
    /// previewing. `None` for a tab that is not a saved session.
    fn effective_for(&self, target: &ConnectTarget) -> Option<crate::session_settings::Effective> {
        let ConnectTarget::Saved { id, .. } = target else {
            return None;
        };
        let mut session = self.session(id)?.clone();
        let mut profile = session
            .credential_profile_id
            .as_deref()
            .and_then(|profile| self.profile(profile))
            .cloned();
        if let Some(preview) = &self.preview {
            match &preview.target {
                PreviewTarget::Session(previewed) if previewed == id => {
                    session.font_family.clone_from(&preview.font_family);
                    session.font_size = preview.font_size;
                }
                PreviewTarget::Profile(previewed) => {
                    if let Some(profile) =
                        profile.as_mut().filter(|profile| profile.id == *previewed)
                    {
                        profile
                            .settings
                            .font_family
                            .clone_from(&preview.font_family);
                        profile.settings.font_size = preview.font_size;
                    }
                }
                PreviewTarget::Session(_) => {}
            }
        }
        Some(effective(
            &session,
            profile.as_ref(),
            &Application::from_settings(&self.current),
        ))
    }

    /// The terminal-area settings of the pane opened on `target`: the window's,
    /// with the font its saved session or profile sets.
    fn tab_settings(&self, target: &ConnectTarget) -> TerminalSettings {
        let mut settings = self.served_terminal_settings();
        if let Some(values) = self.effective_for(target) {
            if values.font_family.origin != Origin::Application {
                settings.font_family = (!values.font_family.value.is_empty())
                    .then(|| SharedString::from(values.font_family.value));
            }
            if values.font_size.origin != Origin::Application
                && let Ok(size) = u16::try_from(values.font_size.value)
            {
                settings.font_size = size;
            }
        }
        settings
    }

    /// Apply each open tab's terminal colours and font again: a session, a
    /// profile or a setting it inherits from changed.
    fn refresh_tab_settings(&mut self, cx: &mut Context<Self>) {
        let default = self.default_terminal_theme();
        for index in 0..self.tabs.len() {
            let target = self.tabs[index].target.clone();
            let theme = self.saved_theme(&target).unwrap_or_else(|| default.clone());
            let settings = self.tab_settings(&target);
            let tab = &mut self.tabs[index];
            if tab.theme != theme {
                tab.theme = theme.clone();
                tab.terminal.update(cx, |terminal, terminal_cx| {
                    terminal.model().lock().set_theme(theme);
                    terminal_cx.notify();
                });
            }
            tab.terminal.update(cx, |terminal, terminal_cx| {
                terminal.set_settings(settings, terminal_cx);
            });
        }
    }

    /// Apply `settings` to every pane of the window, and to those opened later.
    pub fn apply_terminal_settings(&mut self, settings: TerminalSettings, cx: &mut Context<Self>) {
        self.terminal_settings = settings;
        self.refresh_tab_settings(cx);
    }

    /// The terminal settings new panes take, as last applied.
    #[must_use]
    pub const fn terminal_settings(&self) -> &TerminalSettings {
        &self.terminal_settings
    }

    /// The clipboard history popover view, when the window has a history.
    #[must_use]
    pub fn clip_history(&self) -> Option<Entity<ClipHistoryView>> {
        self.clip_history.clone()
    }

    /// Open another real local shell, optionally with a specific program.
    pub fn new_local_tab(
        &mut self,
        program: Option<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let target = ConnectTarget::LocalShell {
            backend: BackendIdentity::Local,
        };
        self.open_tab(target, titles::LOCAL_SHELL.to_owned(), program, window, cx)
    }

    /// Open a tab for `target` through the tab source and select it.
    ///
    /// `title` names the tab until the device sets its own. The tab keeps
    /// `target`, so **Reconnect** opens the same target again.
    pub fn open_target(
        &mut self,
        target: ConnectTarget,
        title: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.open_tab(target, title.into(), None, window, cx)
    }

    fn open_tab(
        &mut self,
        target: ConnectTarget,
        title: String,
        program: Option<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let (id, model) = self.create_pane(target, title, program, window, cx);
        self.add_group(id, PaneLayout::Single, vec![id], 0, cx);
        self.start_session(id, model, window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        id
    }

    /// Make a pane: its terminal, find bar and listeners, with no session and
    /// no place in a tab yet. Returns its id and the model its session feeds.
    fn create_pane(
        &mut self,
        target: ConnectTarget,
        title: String,
        program: Option<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (u64, Arc<FairMutex<TerminalModel>>) {
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.saturating_add(1);
        let theme = self
            .saved_theme(&target)
            .unwrap_or_else(|| self.default_terminal_theme());
        let model = new_model(self.scrollback_for(&target));
        model.lock().set_theme(theme.clone());
        model
            .lock()
            .set_highlight_rules(self.highlights_for(&target));
        let terminal = cx.new(|terminal_cx| {
            let mut terminal = TerminalView::from_shared(model.clone(), self.theme, terminal_cx);
            terminal.set_settings(self.tab_settings(&target), terminal_cx);
            terminal
        });
        let find = cx.new(|find_cx| FindBar::new(terminal.clone(), self.theme, find_cx));
        let subscriptions = Self::wire_pane(id, &terminal, &find, window, cx);
        let auto_record = self.auto_record_for(&target);
        let auto_log = self.auto_log_for(&target);
        self.tabs.push(LocalTab {
            id,
            generation: 0,
            target,
            program,
            theme,
            default_title: title.clone(),
            device_title: None,
            place: None,
            remote_dir: None,
            title: SharedString::from(title),
            state: TabConnectionState::Connecting,
            detail: None,
            failure: None,
            standing: reconnect::Standing::NeverUp,
            multi_send: false,
            reconnect: None,
            terminal,
            find,
            input: mpsc::channel().0,
            stats: None,
            connected_at: None,
            session: None,
            recording: None,
            auto_record,
            session_log: None,
            auto_log,
            playback: None,
            route: Rc::new(RefCell::new(
                window
                    .window_handle()
                    .downcast::<Self>()
                    .map(|handle| (handle, id)),
            )),
            watch: CommandWatch::default(),
            enter_timer: None,
            auto: None,
            subscriptions,
        });
        (id, model)
    }

    /// The listeners that tie a pane's terminal and find bar to this window.
    fn wire_pane(
        id: u64,
        terminal: &Entity<TerminalView>,
        find: &Entity<FindBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let terminal_events = cx.subscribe_in(
            terminal,
            window,
            move |this, _terminal, event, window, cx| {
                this.on_terminal_event(id, event, window, cx);
            },
        );
        let find_events = cx.subscribe_in(find, window, move |this, _find, event, window, cx| {
            let FindBarEvent::Closed = event;
            if this.active_pane_id(cx) == Some(id) {
                this.focus_active_terminal_unchecked(window, cx);
            }
        });
        let focus = terminal.read(cx).focus_handle(cx);
        let focused = cx.on_focus_in(&focus, window, move |this, window, cx| {
            this.note_pane_focused(id, window, cx);
        });
        vec![terminal_events, find_events, focused]
    }

    /// The commands the saved session on `target` sends after connecting: its
    /// own list, else its profile's. A console never gets them.
    fn auto_commands_for(&self, target: &ConnectTarget) -> Option<AutoCommands> {
        let ConnectTarget::Saved { id, .. } = target else {
            return None;
        };
        let session = self.session(id)?;
        if session.protocol == nsn_core::SessionProtocol::Console {
            return None;
        }
        let profile = session
            .credential_profile_id
            .as_deref()
            .and_then(|profile| self.profile(profile));
        let commands = crate::session_settings::auto_commands(session, profile);
        (!commands.is_empty()).then(|| AutoCommands {
            remaining: commands.into(),
            after: 0,
            sent_any: false,
        })
    }

    /// Send the next auto command when the device shows a prompt: output that
    /// ends in `>`, `#`, `$` or `%`, within 8 KB of the last command (or of
    /// connecting). Each goes through the path typing takes, so the command
    /// warning sees it. Past the window the rest are dropped.
    fn advance_auto_commands(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        if tab.state != TabConnectionState::Connected {
            return;
        }
        let Some(auto) = tab.auto.as_mut() else {
            return;
        };
        let received = tab.stats.as_ref().map_or(0, |stats| stats.received());
        if received.saturating_sub(auto.after) > PROMPT_WINDOW_BYTES {
            tab.auto = None;
            return;
        }
        if auto.sent_any && received <= auto.after {
            return;
        }
        let line = tab.terminal.read(cx).model().lock().text_before_cursor();
        if !ends_in_prompt(&line) {
            return;
        }
        let Some(command) = auto.remaining.pop_front() else {
            tab.auto = None;
            return;
        };
        auto.after = received;
        auto.sent_any = true;
        if auto.remaining.is_empty() {
            tab.auto = None;
        }
        let mut bytes = command.into_bytes();
        bytes.push(b'\r');
        self.on_terminal_event(id, &TerminalViewEvent::Input(bytes), window, cx);
    }

    /// Open the tab's session on a fresh terminal model and watch its events.
    fn start_session(
        &mut self,
        id: u64,
        model: Arc<FairMutex<TerminalModel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let auto = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| self.auto_commands_for(&tab.target));
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        tab.auto = auto;
        tab.generation = tab.generation.saturating_add(1);
        tab.failure = None;
        tab.stats = None;
        tab.connected_at = None;
        let generation = tab.generation;
        let route = Rc::clone(&tab.route);
        let (events, event_queue) = event_channel();
        let request = TabRequest {
            id,
            target: tab.target.clone(),
            program: tab.program.clone(),
            model,
            window_id: window.window_handle().window_id().as_u64(),
            size: INITIAL_SIZE,
        };
        match self.source.open(request, events) {
            Ok(input) => {
                tab.input = input;
                Self::spawn_event_bridge(generation, event_queue, route, cx);
            }
            Err(error) => {
                tab.input = mpsc::channel().0;
                let failure = TabFailure::message("Could not start the session", error.to_string());
                self.fail_tab(id, failure, window, cx);
            }
        }
    }

    /// The data-driven tab list used by the current skin.
    #[must_use]
    pub fn tab_strip(&self) -> Entity<TabStrip> {
        self.tab_strip.clone()
    }

    /// The active terminal entity, if a tab remains.
    #[must_use]
    pub fn active_terminal(&self, cx: &App) -> Option<Entity<TerminalView>> {
        let active = self.active_pane_id(cx)?;
        self.terminal(active)
    }

    fn focus_active_terminal(&self, window: &mut Window, cx: &mut App) {
        if self.terminal_focus_is_allowed(window, cx) || self.files_own_focus(window, cx) {
            self.focus_active_terminal_unchecked(window, cx);
        }
    }

    /// Give the keyboard to the active terminal when nothing in the window has
    /// it, or only the window itself does: after launch, and when the window
    /// becomes active again.
    pub(crate) fn focus_terminal_if_unclaimed(&self, window: &mut Window, cx: &mut App) {
        let unclaimed = window
            .focused(cx)
            .is_none_or(|focused| focused == self.root_focus);
        if unclaimed {
            self.focus_active_terminal_unchecked(window, cx);
        }
    }

    fn focus_active_terminal_unchecked(&self, window: &mut Window, cx: &mut App) {
        if self.focus_active_files(window, cx) {
            return;
        }
        if let Some(terminal) = self.active_terminal(cx) {
            let focus = terminal.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    fn terminal_focus_is_allowed(&self, window: &Window, cx: &App) -> bool {
        let Some(focused) = window.focused(cx) else {
            return true;
        };
        if focused == self.root_focus
            || self.action_focus.values().any(|focus| *focus == focused)
            || self.tab_strip.read(cx).owns_focus(window, cx)
        {
            return true;
        }
        if self.paste_modal.read(cx).is_open() || self.dialog.is_some() {
            return false;
        }
        if self
            .app_menu
            .read(cx)
            .focus_handle()
            .contains_focused(window, cx)
            || self.app_menu_anchor == focused
        {
            return true;
        }
        self.tabs.iter().any(|tab| {
            let terminal_focus = tab.terminal.read(cx).focus_handle(cx);
            terminal_focus == focused
                || terminal_focus.contains(&focused, window)
                || tab.find.read(cx).owns_focus(window, cx)
        })
    }

    /// Whether the drawn Windows or GNOME application menu is open.
    #[must_use]
    pub fn is_menu_open(&self, cx: &App) -> bool {
        self.app_menu.read(cx).is_open()
    }

    /// The drawn application menu of the Windows overflow, the macOS "…" and
    /// the GNOME hamburger. Open, it has one submenu row per menu group.
    #[must_use]
    pub fn application_menu(&self) -> Entity<ContextMenu> {
        self.app_menu.clone()
    }

    /// Focus handle for the drawn hamburger or overflow button.
    #[must_use]
    pub fn menu_anchor_focus_handle(&self, _cx: &App) -> FocusHandle {
        self.app_menu_anchor.clone()
    }

    /// Open the application menu under its button, built from what works now,
    /// or close it when it is open. The keyboard moves to the button first, so
    /// Escape gives it back there.
    fn toggle_app_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_menu.read(cx).is_open() {
            self.app_menu.update(cx, |menu, cx| menu.close(window, cx));
            return;
        }
        self.refresh_actions(window, cx);
        let state = self.menu_state(window, cx);
        let items = menu_items(menu_tree(&state, self.skin), &cx.weak_entity());
        let anchor = self.app_menu_bounds.bounds();
        window.focus(&self.app_menu_anchor, cx);
        self.app_menu.update(cx, |menu, cx| {
            menu.open(
                "Application menu",
                items,
                MenuPlacement::Below(anchor),
                window,
                cx,
            );
        });
        cx.notify();
    }

    /// The hamburger (GNOME) or "…" (Windows, macOS) button that opens the
    /// application menu.
    fn app_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (icon, variant) = match self.skin {
            Skin::MacOs => (IconName::More, ButtonVariant::Capsule),
            Skin::Windows11 => (IconName::More, ButtonVariant::Quiet),
            Skin::Gnome => (IconName::Menu, ButtonVariant::Quiet),
        };
        let open = self.app_menu.read(cx).is_open();
        let bounds = self.app_menu_bounds.clone();
        let shell = cx.weak_entity();
        let pressed_open = self.app_menu_pressed_open.clone();
        let at_press = pressed_open.clone();
        let menu = self.app_menu.downgrade();
        let button = Button::icon("application-menu", icon, "Application menu", self.theme)
            .variant(variant)
            .focus(&self.app_menu_anchor)
            .selected(open)
            .on_click(move |_event, window, cx| {
                // A press on the button closes an open menu (a press outside
                // it); the click that follows leaves it closed.
                if pressed_open.replace(false) {
                    return;
                }
                let _ = shell.update(cx, |shell, cx| shell.toggle_app_menu(window, cx));
            })
            .hook(move |element| {
                element
                    .aria_expanded(open)
                    .track_scroll(&bounds)
                    // Capture runs before the menu's own press-outside close.
                    .capture_any_mouse_down(move |_event, _window, cx| {
                        at_press.set(menu.upgrade().is_some_and(|menu| menu.read(cx).is_open()));
                    })
            });
        // The GNOME header starts a window move on a press; the button is not
        // part of the drag area.
        div()
            .id("application-menu-hold")
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_event, _window, cx| {
                cx.stop_propagation();
            })
            .child(button)
    }

    /// Perform an available action from a button, shortcut, or menu.
    // One arm per action: the dispatch table of the whole chrome.
    #[allow(clippy::too_many_lines)]
    pub fn perform(&mut self, action: ChromeAction, window: &mut Window, cx: &mut Context<Self>) {
        if action != ChromeAction::OpenMenu && !self.available_actions(cx).contains(action) {
            return;
        }
        if self.perform_topology_selection(action, window, cx) {
            return;
        }
        match action {
            ChromeAction::NewTab => {
                self.new_local_tab(None, window, cx);
            }
            ChromeAction::ConnectSelected
            | ChromeAction::ConnectSession
            | ChromeAction::ConnectInNewTab
            | ChromeAction::ConnectInSplit
            | ChromeAction::DisconnectSession
            | ChromeAction::ConnectAll
            | ChromeAction::DuplicateSelection
            | ChromeAction::AddFavorite
            | ChromeAction::RemoveFavorite
            | ChromeAction::CopyHost
            | ChromeAction::NewSessionInFolder
            | ChromeAction::NewSubfolder
            | ChromeAction::RenameSelection
            | ChromeAction::ExpandAll
            | ChromeAction::CollapseAll
            | ChromeAction::SaveRecent
            | ChromeAction::RemoveRecent
            | ChromeAction::SortSessions
            | ChromeAction::RefreshSessions
            | ChromeAction::ExportSessionsJson
            | ChromeAction::ExportSessionsCsv
            | ChromeAction::ImportSessions
            | ChromeAction::ImportSecureCrt
            | ChromeAction::ImportPutty
            | ChromeAction::ImportPuttyFolder
            | ChromeAction::ImportOpenSshConfig
            | ChromeAction::DownloadCsvTemplate
            | ChromeAction::ExportSession
            | ChromeAction::ExportFolder
            | ChromeAction::OpenSessionFiles => self.perform_tree(action, window, cx),
            ChromeAction::NewTopology
            | ChromeAction::NewTopologyFolder
            | ChromeAction::SortTopologies
            | ChromeAction::RefreshTopologies
            | ChromeAction::OpenTopologyFile
            | ChromeAction::OpenTopology
            | ChromeAction::ExportTopologyDrawio
            | ChromeAction::ExportTopologySvg
            | ChromeAction::ExportTopologyPng
            | ChromeAction::ExportTopologyJson
            | ChromeAction::RevealTopologies => self.perform_topology(action, window, cx),
            ChromeAction::ImportNetStacks => self.open_netstacks_import(window, cx),
            ChromeAction::CloseTab | ChromeAction::CloseAllAndExit => {
                if let Some(active) = self.tab_strip.read(cx).active_id() {
                    self.tab_strip
                        .update(cx, |strip, cx| strip.close(active, cx));
                }
            }
            ChromeAction::SplitHorizontal => self.split(PaneLayout::Horizontal, window, cx),
            ChromeAction::SplitVertical => self.split(PaneLayout::Vertical, window, cx),
            ChromeAction::SplitTwoPlusOne => self.split(PaneLayout::TwoPlusOne, window, cx),
            ChromeAction::SplitOnePlusTwo => self.split(PaneLayout::OnePlusTwo, window, cx),
            ChromeAction::ClosePane => self.close_focused_pane(window, cx),
            ChromeAction::FocusPaneLeft => self.focus_neighbor(Direction::Left, window, cx),
            ChromeAction::FocusPaneRight => self.focus_neighbor(Direction::Right, window, cx),
            ChromeAction::FocusPaneUp => self.focus_neighbor(Direction::Up, window, cx),
            ChromeAction::FocusPaneDown => self.focus_neighbor(Direction::Down, window, cx),
            ChromeAction::PopOutTab => self.pop_out_active_tab(window, cx),
            ChromeAction::ShowSessionDetails => self.show_session_details(window, cx),
            ChromeAction::ShowHostKey => self.show_host_keys(window, cx),
            ChromeAction::EditSession => self.edit_tab_session(window, cx),
            ChromeAction::OpenFileBrowser => self.open_active_files(window, cx),
            ChromeAction::CloseFileBrowser => self.close_active_files(cx),
            ChromeAction::SendBreak => self.send_break(window, cx),
            ChromeAction::OpenConsole => self.open_console_for_selection(window, cx),
            ChromeAction::NextTab => {
                self.tab_strip.update(cx, TabStrip::next);
            }
            ChromeAction::PreviousTab => {
                self.tab_strip.update(cx, TabStrip::previous);
            }
            ChromeAction::GoToTab(number) => {
                self.tab_strip
                    .update(cx, |strip, cx| strip.go_to(number, cx));
            }
            ChromeAction::GoToLastTab => {
                self.tab_strip.update(cx, TabStrip::go_to_last);
            }
            ChromeAction::NewWindow => self.open_new_window(window, cx),
            ChromeAction::DuplicateTab => self.duplicate_tab(window, cx),
            ChromeAction::CloseOtherTabs => self.close_other_tabs(cx),
            ChromeAction::MovePaneUp => self.move_pane(Direction::Up, window, cx),
            ChromeAction::MovePaneDown => self.move_pane(Direction::Down, window, cx),
            ChromeAction::MovePaneLeft => self.move_pane(Direction::Left, window, cx),
            ChromeAction::MovePaneRight => self.move_pane(Direction::Right, window, cx),
            ChromeAction::RemoveFromSplit => self.remove_from_split(window, cx),
            ChromeAction::ExitSplitView => self.exit_split_view(window, cx),
            ChromeAction::CloseAllTabs => self.close_tabs(false, cx),
            ChromeAction::CloseTabsToRight => self.close_tabs(true, cx),
            ChromeAction::ReopenClosedTab => self.reopen_closed_tab(window, cx),
            ChromeAction::MoveTabLeft => self.move_active_tab(-1, cx),
            ChromeAction::MoveTabRight => self.move_active_tab(1, cx),
            // Only a text field cuts: the action goes to whatever has the keyboard.
            ChromeAction::Cut => window.dispatch_action(Box::new(actions::Cut), cx),
            ChromeAction::Copy => self.copy_selection(cx),
            ChromeAction::Paste | ChromeAction::PasteRaw => Self::paste_clipboard(window, cx),
            ChromeAction::SelectAll => {
                if let Some(terminal) = self.active_terminal(cx) {
                    terminal.update(cx, TerminalView::select_all);
                }
            }
            ChromeAction::Redraw => self.update_terminal(cx, TerminalView::redraw),
            ChromeAction::ZoomIn => {
                self.update_terminal(cx, |terminal, cx| terminal.zoom_by(1, cx));
            }
            ChromeAction::ZoomOut => {
                self.update_terminal(cx, |terminal, cx| terminal.zoom_by(-1, cx));
            }
            ChromeAction::ActualSize => self.update_terminal(cx, TerminalView::zoom_reset),
            ChromeAction::ClearScrollback => {
                self.update_terminal(cx, TerminalView::clear_scrollback);
            }
            ChromeAction::ResetTerminal => self.update_terminal(cx, TerminalView::reset_terminal),
            ChromeAction::ScrollToTop => self.update_terminal(cx, TerminalView::scroll_to_top),
            ChromeAction::ScrollToBottom => {
                self.update_terminal(cx, TerminalView::scroll_to_bottom);
            }
            ChromeAction::CopyLink => {
                if let Some(link) = self.context_link.take() {
                    cx.write_to_clipboard(ClipboardItem::new_string(link.url));
                }
            }
            ChromeAction::OpenLink => {
                if let Some(link) = self.context_link.take()
                    && nsn_term::is_openable(&link.url)
                {
                    cx.open_url(&link.url);
                }
            }
            ChromeAction::Snippets => self.toggle_snippets(window, cx),
            ChromeAction::CancelReconnect => self.cancel_reconnect(window, cx),
            ChromeAction::DisableAutoReconnect => self.disable_auto_reconnect(window, cx),
            ChromeAction::StartRecording => self.start_recording(window, cx),
            ChromeAction::StopRecording => self.stop_recording(window, cx),
            ChromeAction::StartSessionLog => self.open_session_log_dialog(window, cx),
            ChromeAction::StopSessionLog => self.stop_session_log(window, cx),
            ChromeAction::ToggleMultiSend => self.toggle_multi_send(window, cx),
            ChromeAction::ToggleMultiSendAll => self.toggle_multi_send_all(window, cx),
            ChromeAction::BroadcastCommand => self.open_broadcast(window, cx),
            ChromeAction::MappedKeysSettings => {
                if let Some(spawner) = &self.spawner {
                    spawner.open_settings_section(crate::settings::Section::Keyboard, cx);
                }
            }
            ChromeAction::AiSettings => {
                self.open_settings_page(crate::settings::Section::AiProviders, cx);
            }
            ChromeAction::TrustedHostsSettings => {
                self.open_settings_page(crate::settings::Section::TrustedHosts, cx);
            }
            ChromeAction::RecordingsSettings => {
                self.open_settings_page(crate::settings::Section::Recordings, cx);
            }
            ChromeAction::SavedLayoutsSettings | ChromeAction::CustomizeStatusBar => {
                self.open_settings_page(crate::settings::Section::General, cx);
            }
            ChromeAction::SaveLayout => self.save_layout(window, cx),
            ChromeAction::OpenLayout => self.open_palette_on(Some(LAYOUT_LABEL), window, cx),
            ChromeAction::SessionLogsSettings => {
                if let Some(spawner) = &self.spawner {
                    spawner.open_settings_section(crate::settings::Section::SessionLogs, cx);
                }
            }
            ChromeAction::Settings => {
                if let Some(spawner) = self.spawner.clone() {
                    spawner.open_settings(cx);
                }
            }
            ChromeAction::ClipboardHistory => {
                if let Some(history) = self.clip_history.clone() {
                    history.update(cx, |history, history_cx| history.toggle(window, history_cx));
                }
            }
            ChromeAction::Find => {
                if let Some(active) = self.active_pane_id(cx)
                    && let Some(find) = self.tabs.iter().find(|tab| tab.id == active)
                {
                    find.find.update(cx, |find, cx| find.open(window, cx));
                }
            }
            ChromeAction::ShowSessions | ChromeAction::ShowTopology => {
                if self.auto_hide() {
                    self.set_peek(self.sessions.is_some(), window, cx);
                } else if !self.sidebar_shown(cx) {
                    if self.is_narrow() {
                        self.sidebar_opened_narrow = true;
                    } else {
                        self.sidebar_visible = true;
                    }
                }
                if action == ChromeAction::ShowTopology {
                    self.reveal_topology_section(cx);
                }
                if let Some(sidebar) = self.sidebar() {
                    let handle = sidebar.read(cx).focus_handle();
                    window.focus(&handle, cx);
                }
                cx.notify();
            }
            ChromeAction::ToggleSidebar if self.auto_hide() => {
                let open = !self.peek.shown && self.sessions.is_some();
                self.set_peek(open, window, cx);
                if open && let Some(sidebar) = self.sidebar() {
                    let handle = sidebar.read(cx).focus_handle();
                    window.focus(&handle, cx);
                }
            }
            ChromeAction::ToggleSidebar => {
                if self.is_narrow() {
                    self.sidebar_opened_narrow = !self.sidebar_opened_narrow;
                } else {
                    self.sidebar_visible = !self.sidebar_visible;
                }
                if !self.sidebar_shown(cx)
                    && self
                        .sidebar()
                        .is_some_and(|sidebar| sidebar.read(cx).owns_focus(window, cx))
                {
                    self.focus_active_terminal_unchecked(window, cx);
                }
                cx.notify();
            }
            ChromeAction::FullScreen => window.toggle_fullscreen(),
            ChromeAction::Minimize => window.minimize_window(),
            ChromeAction::Maximize => window.zoom_window(),
            ChromeAction::CloseWindow => {
                cx.emit(ShellEvent::WindowCloseRequested);
                window.remove_window();
            }
            ChromeAction::Quit => cx.quit(),
            ChromeAction::Reconnect => {
                self.note = None;
                if self.reconnect_active_files(window, cx) {
                    return;
                }
                if let Some(active) = self.active_pane_id(cx) {
                    self.reconnect(active, window, cx);
                }
            }
            ChromeAction::CreateVault => {
                self.open_vault_dialog(VaultDialogKind::Create, window, cx);
            }
            ChromeAction::UnlockVault => {
                self.open_vault_dialog(VaultDialogKind::Unlock, window, cx);
            }
            ChromeAction::LockVault => self.lock_vault(window, cx),
            ChromeAction::QuickConnect => self.open_quick_connect(window, cx),
            ChromeAction::CommandPalette => self.open_palette(window, cx),
            ChromeAction::NewSession => self.open_session_dialog(false, window, cx),
            ChromeAction::NewFolder => self.open_folder_dialog(false, window, cx),
            ChromeAction::NewProfile => self.open_profile_dialog(false, window, cx),
            ChromeAction::EditSelection => self.edit_selection(window, cx),
            ChromeAction::DeleteSelection => self.delete_selection(window, cx),
            ChromeAction::OpenMenu => {
                self.toggle_app_menu(window, cx);
            }
        }
    }

    /// Deliver a session's events to the window that shows its pane.
    ///
    /// The route changes when the pane moves to another window, so the task
    /// belongs to the application, not to a window.
    fn spawn_event_bridge(
        generation: u64,
        queue: Rc<EventQueue<TabEvent>>,
        route: Route,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |_this, cx| {
            while let Ok(event) = queue.next().await {
                let Some((handle, id)) = *route.borrow() else {
                    return;
                };
                if handle
                    .update(cx, |shell, window, cx| {
                        shell.on_tab_event(id, generation, event, window, cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
            // Every sender is gone: the session task has ended.
            let Some((handle, id)) = *route.borrow() else {
                return;
            };
            let _ = handle.update(cx, |shell, window, cx| {
                shell.on_session_gone(id, generation, window, cx);
            });
        })
        .detach();
    }

    /// Whether events of `generation` of tab `id` still count. A Files tab's
    /// browser drops the events of a connection it has closed itself.
    fn tab_is_current(&self, id: u64, generation: u64) -> bool {
        self.is_files_tab(id)
            || self
                .tabs
                .iter()
                .any(|tab| tab.id == id && tab.generation == generation)
    }

    fn tab_state(&self, id: u64) -> Option<TabConnectionState> {
        self.tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.state)
    }

    /// The session's event source ended without reporting an end.
    fn on_session_gone(
        &mut self,
        id: u64,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_is_current(id, generation)
            && matches!(
                self.tab_state(id),
                Some(
                    TabConnectionState::Connecting
                        | TabConnectionState::Prompting
                        | TabConnectionState::Connected
                )
            )
        {
            self.clear_reconnect(id);
            self.set_connection_state(
                id,
                TabConnectionState::Closed,
                Some(SharedString::new_static("The session stopped unexpectedly")),
                cx,
            );
            self.refresh_actions(window, cx);
        }
    }

    // A flat match over every tab event, one arm per event.
    #[allow(clippy::too_many_lines)]
    fn on_tab_event(
        &mut self,
        id: u64,
        generation: u64,
        event: TabEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tab_is_current(id, generation) {
            // An earlier session of a tab that has reconnected, or a closed tab.
            return;
        }
        let mut state_changed = true;
        match event {
            TabEvent::SessionId(session) => {
                state_changed = false;
                // A new session starts without a recording or a log; any
                // recording or log of the one before ended with it.
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.session = Some(session);
                    tab.recording = None;
                    tab.session_log = None;
                }
            }
            TabEvent::Running => {
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.connected_at = Some(Instant::now());
                    tab.standing = tab.standing.up();
                    tab.reconnect = None;
                }
                self.set_connection_state(id, TabConnectionState::Connected, None, cx);
                self.advance_auto_commands(id, window, cx);
                self.on_session_running(id, window, cx);
                self.on_session_log_running(id, window, cx);
            }
            TabEvent::Stats(stats) => {
                state_changed = false;
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.stats = Some(stats);
                }
            }
            TabEvent::Attached(AttachedModel(model)) => {
                state_changed = false;
                if let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) {
                    model.lock().set_theme(tab.theme.clone());
                    model
                        .lock()
                        .set_highlight_rules(self.highlights_for(&tab.target));
                }
                if let Some(terminal) = self.terminal(id) {
                    terminal.update(cx, |terminal, cx| terminal.attach_model(model, cx));
                }
                // Opening a saved session made it the newest recent.
                if self
                    .tabs
                    .iter()
                    .any(|tab| tab.id == id && matches!(tab.target, ConnectTarget::Saved { .. }))
                {
                    self.reload_sessions(window, cx);
                }
            }
            TabEvent::Output => {
                state_changed = false;
                if let Some(terminal) = self.terminal(id) {
                    terminal.update(cx, TerminalView::notify_damage);
                }
                self.on_echo_output(id, window, cx);
                self.advance_auto_commands(id, window, cx);
            }
            TabEvent::Prompt(TabPrompt(prompt)) => {
                self.on_prompt(id, generation, prompt, window, cx);
            }
            TabEvent::GuardHold(TabGuardHold(prompt)) => {
                state_changed = false;
                self.on_guard_hold(id, generation, prompt, window, cx);
            }
            TabEvent::Failed(failure) => {
                self.session_ended(id);
                self.log_session_ended(id);
                self.fail_tab(id, failure, window, cx);
            }
            TabEvent::ConnectionLost(detail) => {
                self.session_ended(id);
                self.log_session_ended(id);
                self.on_connection_lost(id, detail, window, cx);
            }
            TabEvent::Closed(detail) => {
                self.session_ended(id);
                self.log_session_ended(id);
                self.clear_reconnect(id);
                self.set_connection_state(
                    id,
                    TabConnectionState::Closed,
                    Some(SharedString::from(detail)),
                    cx,
                );
            }
            TabEvent::Title(title) => {
                state_changed = false;
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.device_title = Some(title).filter(|title| !title.trim().is_empty());
                }
                self.refresh_pane_title(id, cx);
            }
            TabEvent::ResetTitle => {
                state_changed = false;
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.device_title = None;
                }
                self.refresh_pane_title(id, cx);
            }
            TabEvent::WorkingDirectory(url) => {
                state_changed = false;
                let home = self.home.clone();
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
                    && let Some(path) = titles::path_from_osc7(&url)
                {
                    tab.place = Some(titles::display_path(&path, home.as_deref()));
                    tab.remote_dir = Some(path);
                }
                self.refresh_pane_title(id, cx);
            }
            TabEvent::Bell => {
                state_changed = false;
                if let Some(terminal) = self.terminal(id) {
                    terminal.update(cx, TerminalView::ring_bell);
                }
            }
            TabEvent::Clipboard(text) => {
                state_changed = false;
                self.record_clip(id, text.clone(), ClipOrigin::Osc52, cx);
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
        if state_changed {
            self.refresh_actions(window, cx);
        }
        cx.notify();
    }

    fn set_connection_state(
        &mut self,
        id: u64,
        state: TabConnectionState,
        detail: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.state = state;
            tab.detail = detail;
        }
        self.sync_strip_for_pane(id, cx);
    }

    /// Work out the pane's name again from what it knows (`docs/06` §10): a
    /// local shell is "Local shell" and its folder, from OSC 7 or else its
    /// title; any other pane keeps the name it was opened with.
    fn refresh_pane_title(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            let local = matches!(tab.target, ConnectTarget::LocalShell { .. });
            let place = tab.place.clone().or_else(|| {
                tab.device_title
                    .as_deref()
                    .and_then(titles::place_from_title)
            });
            tab.title = SharedString::from(match place {
                Some(place) if local => titles::local_title(Some(&place)),
                _ => tab.default_title.clone(),
            });
        }
        self.sync_strip_for_pane(id, cx);
    }

    /// Show `failure` in the tab and keep it for the next-action buttons.
    fn fail_tab(
        &mut self,
        id: u64,
        failure: TabFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.retry_after_failure(id, &failure, window, cx) {
            return;
        }
        let text = SharedString::from(failure.text());
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.failure = Some(failure);
        }
        self.set_connection_state(id, TabConnectionState::Failed, Some(text), cx);
    }

    /// Open the tab's target again, on a fresh terminal. Only a closed or failed tab reconnects.
    fn reconnect(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.tab_state(id),
            Some(
                TabConnectionState::Closed
                    | TabConnectionState::Failed
                    | TabConnectionState::Reconnecting
            )
        ) {
            return;
        }
        self.begin_reconnect_attempt(id);
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let model = new_model(self.scrollback_for(&tab.target));
        model.lock().set_theme(tab.theme.clone());
        model
            .lock()
            .set_highlight_rules(self.highlights_for(&tab.target));
        tab.terminal
            .update(cx, |terminal, cx| terminal.attach_model(model.clone(), cx));
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.device_title = None;
            tab.place = None;
            tab.remote_dir = None;
        }
        self.refresh_pane_title(id, cx);
        self.set_connection_state(id, TabConnectionState::Connecting, None, cx);
        self.start_session(id, model, window, cx);
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// Stop connecting: the session task ends when its input channel does.
    fn abandon(&mut self, id: u64, reason: &'static str, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        tab.generation = tab.generation.saturating_add(1);
        tab.input = mpsc::channel().0;
        tab.reconnect = None;
        self.set_connection_state(
            id,
            TabConnectionState::Closed,
            Some(SharedString::new_static(reason)),
            cx,
        );
    }

    /// Whether `action` exists in this window: the window's set holds it and
    /// the feature behind it is there (a catalogue, a trust store, a vault, a
    /// host that opens windows). An action that does not exist is in no menu.
    fn action_shown(&self, action: ChromeAction) -> bool {
        let vault = self.vault.as_ref().and_then(|vault| vault.info.as_ref());
        match action {
            ChromeAction::ShowHostKey | ChromeAction::TrustedHostsSettings => {
                self.host_keys.is_some()
            }
            ChromeAction::Snippets => self.snippets.is_some(),
            ChromeAction::StartRecording
            | ChromeAction::StopRecording
            | ChromeAction::RecordingsSettings => self.recordings.is_some(),
            ChromeAction::StartSessionLog
            | ChromeAction::StopSessionLog
            | ChromeAction::SessionLogsSettings => self.session_logs.is_some(),
            ChromeAction::BroadcastCommand => self.bulk.is_some(),
            ChromeAction::ExportSessionsJson
            | ChromeAction::ExportSessionsCsv
            | ChromeAction::ImportSessions
            | ChromeAction::ImportSecureCrt
            | ChromeAction::ImportPutty
            | ChromeAction::ImportPuttyFolder
            | ChromeAction::ImportOpenSshConfig
            | ChromeAction::ImportNetStacks
            | ChromeAction::DownloadCsvTemplate
            | ChromeAction::ExportSession
            | ChromeAction::ExportFolder => self.data.is_some(),
            ChromeAction::MappedKeysSettings => self.mapped.is_some(),
            ChromeAction::AiSettings => self.ai.is_some(),
            ChromeAction::SaveLayout
            | ChromeAction::OpenLayout
            | ChromeAction::SavedLayoutsSettings => self.workspace.is_some(),
            ChromeAction::ToggleSidebar
            | ChromeAction::ShowSessions
            | ChromeAction::QuickConnect
            | ChromeAction::NewSession
            | ChromeAction::NewFolder
            | ChromeAction::NewProfile
            | ChromeAction::EditSelection
            | ChromeAction::DeleteSelection
            | ChromeAction::EditSession
            | ChromeAction::ConnectSelected
            | ChromeAction::ConnectSession
            | ChromeAction::ConnectInNewTab
            | ChromeAction::ConnectInSplit
            | ChromeAction::DisconnectSession
            | ChromeAction::ConnectAll
            | ChromeAction::DuplicateSelection
            | ChromeAction::AddFavorite
            | ChromeAction::RemoveFavorite
            | ChromeAction::CopyHost
            | ChromeAction::NewSessionInFolder
            | ChromeAction::NewSubfolder
            | ChromeAction::RenameSelection
            | ChromeAction::ExpandAll
            | ChromeAction::CollapseAll
            | ChromeAction::SaveRecent
            | ChromeAction::RemoveRecent
            | ChromeAction::SortSessions
            | ChromeAction::RefreshSessions => self.sessions.is_some(),
            // Create is offered until a vault exists; Unlock and Lock after that.
            ChromeAction::CreateVault => vault.is_some_and(|info| !info.state.exists),
            ChromeAction::UnlockVault | ChromeAction::LockVault => {
                vault.is_some_and(|info| info.state.exists)
            }
            ChromeAction::PopOutTab | ChromeAction::NewWindow | ChromeAction::Settings => {
                self.spawner.is_some()
            }
            ChromeAction::OpenFileBrowser
            | ChromeAction::CloseFileBrowser
            | ChromeAction::OpenSessionFiles => self.files.is_some(),
            ChromeAction::NewTopology
            | ChromeAction::NewTopologyFolder
            | ChromeAction::SortTopologies
            | ChromeAction::RefreshTopologies
            | ChromeAction::OpenTopologyFile
            | ChromeAction::OpenTopology
            | ChromeAction::ExportTopologyDrawio
            | ChromeAction::ExportTopologySvg
            | ChromeAction::ExportTopologyPng
            | ChromeAction::ExportTopologyJson
            | ChromeAction::RevealTopologies
            | ChromeAction::ShowTopology => self.topologies.is_some(),
            _ => true,
        }
    }

    /// Whether `action`, which exists, does something now, wherever the keyboard is.
    fn action_works(&self, action: ChromeAction, cx: &App) -> bool {
        if let Some(works) = self.tree_action_works(action, cx) {
            return works;
        }
        if let Some(works) = self.terminal_action_works(action, cx) {
            return works;
        }
        if let Some(works) = self.broadcast_action_works(action, cx) {
            return works;
        }
        if let Some(works) = self.multi_send_action_works(action, cx) {
            return works;
        }
        if let Some(works) = self.reconnect_action_works(action, cx) {
            return works;
        }
        let strip = self.tab_strip.read(cx);
        let tabs = strip.tabs().len();
        let active_index = strip
            .active_id()
            .and_then(|active| strip.tabs().iter().position(|tab| tab.id == active));
        let panes = self.active_pane_count(cx);
        match action {
            ChromeAction::SplitHorizontal => self.can_split(PaneLayout::Horizontal, cx),
            ChromeAction::SplitVertical => self.can_split(PaneLayout::Vertical, cx),
            ChromeAction::SplitTwoPlusOne => self.can_split(PaneLayout::TwoPlusOne, cx),
            ChromeAction::SplitOnePlusTwo => self.can_split(PaneLayout::OnePlusTwo, cx),
            ChromeAction::ClosePane
            | ChromeAction::RemoveFromSplit
            | ChromeAction::ExitSplitView
            | ChromeAction::CloseAllAndExit => panes > 1,
            ChromeAction::FocusPaneLeft | ChromeAction::MovePaneLeft => {
                self.neighbor_slot(Direction::Left, cx).is_some()
            }
            ChromeAction::FocusPaneRight | ChromeAction::MovePaneRight => {
                self.neighbor_slot(Direction::Right, cx).is_some()
            }
            ChromeAction::FocusPaneUp | ChromeAction::MovePaneUp => {
                self.neighbor_slot(Direction::Up, cx).is_some()
            }
            ChromeAction::FocusPaneDown | ChromeAction::MovePaneDown => {
                self.neighbor_slot(Direction::Down, cx).is_some()
            }
            ChromeAction::PopOutTab => self.can_pop_out(cx),
            ChromeAction::CopyLink | ChromeAction::OpenLink => self.context_link.is_some(),
            // A playback tab takes no input and has no device to reset.
            ChromeAction::Snippets
            | ChromeAction::Redraw
            | ChromeAction::ResetTerminal
            | ChromeAction::Paste
            | ChromeAction::PasteRaw => {
                panes > 0
                    && !self
                        .active_pane_id(cx)
                        .is_some_and(|pane| self.is_playback(pane))
            }
            ChromeAction::ShowSessionDetails | ChromeAction::SelectAll | ChromeAction::Find => {
                panes > 0
            }
            ChromeAction::ShowHostKey => self.active_host_key_endpoint(cx).is_some(),
            ChromeAction::EditSession => self.active_saved_session(cx).is_some(),
            ChromeAction::OpenFileBrowser => self.can_open_files(cx),
            ChromeAction::CloseFileBrowser => self.can_close_files(cx),
            // A playback tab is not duplicated: it shows a recording, not a session.
            ChromeAction::DuplicateTab => {
                self.active_group(cx).is_some()
                    && !self
                        .active_pane_id(cx)
                        .is_some_and(|pane| self.is_playback(pane))
            }
            // A tab can send a break when its session is Telnet: a direct
            // Telnet target, a saved Telnet session, or a Telnet console. The
            // SSH break request is not supported (`docs/11` M2-T6).
            ChromeAction::SendBreak => self
                .active_pane_id(cx)
                .is_some_and(|pane| self.pane_can_break(pane)),
            ChromeAction::OpenConsole => self.active_session_any(cx).is_some(),
            ChromeAction::UnlockVault | ChromeAction::LockVault => {
                let unlocked = self
                    .vault
                    .as_ref()
                    .and_then(|vault| vault.info.as_ref())
                    .is_some_and(|info| info.state.unlocked);
                unlocked == (action == ChromeAction::LockVault)
            }
            ChromeAction::NextTab | ChromeAction::PreviousTab | ChromeAction::CloseOtherTabs => {
                tabs > 1
            }
            ChromeAction::GoToTab(number) => usize::from(number) <= tabs,
            ChromeAction::CloseTab | ChromeAction::CloseAllTabs | ChromeAction::GoToLastTab => {
                tabs > 0
            }
            ChromeAction::CloseTabsToRight | ChromeAction::MoveTabRight => {
                active_index.is_some_and(|index| index + 1 < tabs)
            }
            ChromeAction::MoveTabLeft => active_index.is_some_and(|index| index > 0),
            ChromeAction::ReopenClosedTab => cx
                .try_global::<ClosedTabs>()
                .is_some_and(|closed| !closed.0.is_empty()),
            ChromeAction::StartRecording => self.can_start_recording(cx),
            ChromeAction::StopRecording => self.can_stop_recording(cx),
            ChromeAction::StartSessionLog => self.can_start_log(cx),
            ChromeAction::StopSessionLog => self.can_stop_log(cx),
            _ => true,
        }
    }

    /// Whether an action on the active terminal's view (copy, zoom, scrollback)
    /// does something now, or `None` when `action` is not one of them.
    fn terminal_action_works(&self, action: ChromeAction, cx: &App) -> Option<bool> {
        let terminal = self.active_terminal(cx);
        let view = || terminal.as_ref().map(|terminal| terminal.read(cx));
        Some(match action {
            ChromeAction::Copy => view().is_some_and(TerminalView::has_selection),
            ChromeAction::ZoomIn => view().is_some_and(TerminalView::can_zoom_in),
            ChromeAction::ZoomOut => view().is_some_and(TerminalView::can_zoom_out),
            ChromeAction::ActualSize => view().is_some_and(TerminalView::is_zoomed),
            ChromeAction::ClearScrollback => view().is_some_and(|view| view.scrollback().1 > 0),
            ChromeAction::ScrollToTop => view().is_some_and(|view| {
                let (offset, history) = view.scrollback();
                offset < history
            }),
            ChromeAction::ScrollToBottom => view().is_some_and(|view| view.scrollback().0 > 0),
            _ => return None,
        })
    }

    /// Whether the sidebar's selected row is one Edit can open.
    pub(super) fn selection_is_editable(&self, cx: &App) -> bool {
        self.only_selected(cx)
            .as_deref()
            .and_then(RowRef::parse)
            .is_some_and(|row| match row {
                RowRef::Session(_) | RowRef::Favorite(_) | RowRef::Recent(_) => row
                    .saved_session(self.catalog().unwrap_or(&CatalogData::default()))
                    .and_then(|id| self.session(id))
                    .is_some_and(|session| {
                        use nsn_core::SessionProtocol::{Serial, Ssh, Telnet};
                        matches!(session.protocol, Ssh | Telnet | Serial)
                    }),
                RowRef::Folder(_) => true,
                RowRef::Profile(id) => self
                    .profile(id)
                    .is_some_and(|profile| profile.kind != nsn_core::CredentialKind::Certificate),
            })
    }

    /// The actions that exist and work right now, wherever the keyboard is
    /// (`docs/06` §10). The chrome shows a button only for one of these, and
    /// [`Self::perform`] runs only these.
    #[must_use]
    pub fn available_actions(&self, cx: &App) -> ActionSet {
        self.current_actions(cx)
            .filtered(|action| self.action_shown(action) && self.action_works(action, cx))
    }

    /// The window's actions, the link actions while a context menu is
    /// open over a link, and the serial Send Break action while a serial tab
    /// is active.
    fn current_actions(&self, cx: &App) -> ActionSet {
        let mut actions = self.actions.clone();
        if self.context_link.is_some() {
            actions = actions.with_link_actions();
        }
        if self.active_pane_id(cx).is_some_and(|id| {
            self.tabs
                .iter()
                .find(|tab| tab.id == id)
                .is_some_and(|tab| self.tab_is_serial(&tab.target))
        }) {
            actions = actions.with_serial();
        }
        actions
    }

    /// Choose whether the host draws the macOS menu bar, which is what the
    /// running host does by default; without one the macOS header carries the
    /// application menu button.
    pub fn set_native_menu_bar(&mut self, native: bool, cx: &mut Context<Self>) {
        self.native_menu_bar = native;
        cx.notify();
    }

    /// Whether the macOS header always shows the application menu button:
    /// its menu is nowhere else when the host has no native menu bar.
    fn shows_menu_button(&self) -> bool {
        self.skin == Skin::MacOs && !self.native_menu_bar
    }

    /// What the menus show now: the actions that exist, each enabled when it
    /// works with the keyboard where it is (see [`Self::edit_target`]).
    #[must_use]
    pub fn menu_state(&self, window: &Window, cx: &App) -> ActionState {
        self.action_state(self.edit_target(window, cx), window, cx)
    }

    /// The state a tab's or a terminal's context menu is built from: Edit
    /// Session… is there only when the selected tab was opened from a saved
    /// session, as in the old app (`docs/00` §16.4, §16.5).
    fn tab_menu_state(&self, target: EditTarget, window: &Window, cx: &App) -> ActionState {
        let state = self.action_state(target, window, cx);
        // The file browser items show only where they apply (`docs/11` M2-T10).
        // Edit Session… and Open Console live here only for a tab opened from a
        // saved session: a console tab has no saved session of its own, and a
        // direct target cannot name one.
        let mut hidden = self.files_menu_hides(cx);
        if self.active_saved_session(cx).is_none() {
            hidden.push(ChromeAction::EditSession);
        }
        if self.active_session_any(cx).is_none() {
            hidden.push(ChromeAction::OpenConsole);
        }
        hidden.into_iter().fold(state, ActionState::hiding)
    }

    fn action_state(&self, target: EditTarget, window: &Window, cx: &App) -> ActionState {
        let shown = self
            .current_actions(cx)
            .filtered(|action| self.action_shown(action));
        ActionState::new(shown, |action| {
            if !action.follows_focus() {
                return self.action_works(action, cx);
            }
            match target {
                // The terminal copies, pastes and selects, but has nothing to cut.
                EditTarget::Terminal => {
                    action != ChromeAction::Cut && self.action_works(action, cx)
                }
                // A text field handles an edit action only while it applies.
                EditTarget::Focused => action
                    .gpui_action()
                    .is_some_and(|gpui_action| window.is_action_available(&*gpui_action, cx)),
                EditTarget::Nothing => false,
            }
        })
        .with_on(self.multi_send_on(cx))
        .with_shortcuts(
            &cx.try_global::<UserShortcuts>()
                .cloned()
                .unwrap_or_default(),
        )
    }

    /// What the Edit actions act on with the keyboard where it is now. While
    /// the context menu has the keyboard, it is what the menu opened over.
    fn edit_target(&self, window: &Window, cx: &App) -> EditTarget {
        if self.context_menu.read(cx).is_open() {
            return self.context_target.unwrap_or(EditTarget::Focused);
        }
        let in_find_bar = self
            .tabs
            .iter()
            .any(|tab| tab.find.read(cx).owns_focus(window, cx));
        if self.terminal_focus_is_allowed(window, cx) && !in_find_bar {
            EditTarget::Terminal
        } else {
            EditTarget::Focused
        }
    }

    /// Whether the keyboard is in one of the window's terminals.
    fn terminal_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        let Some(focused) = window.focused(cx) else {
            return false;
        };
        self.tabs.iter().any(|tab| {
            let terminal = tab.terminal.read(cx).focus_handle(cx);
            terminal == focused || terminal.contains(&focused, window)
        })
    }

    /// The window's context menu.
    #[must_use]
    pub fn context_menu(&self) -> Entity<ContextMenu> {
        self.context_menu.clone()
    }

    /// Open the global context menu at `position`: Cut, Copy, Paste and Select
    /// All, each enabled for what the right-click landed on (`docs/00` §16.8).
    /// A text field takes all four; the terminal copies, pastes and selects;
    /// any other surface has none of them.
    ///
    /// The shell calls it for a right-click that no surface took for a menu of
    /// its own. A right-click moves the keyboard to the focusable element under
    /// the pointer first, so the menu acts on what was clicked.
    pub fn open_fallback_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A focusable element under the pointer took the keyboard; otherwise
        // the click landed on bare chrome.
        let target = if !window.default_prevented() {
            EditTarget::Nothing
        } else if self.terminal_has_keyboard(window, cx) {
            EditTarget::Terminal
        } else {
            EditTarget::Focused
        };
        // The menu takes the keyboard; the window's root does not take it back.
        window.prevent_default();
        let state = self.action_state(target, window, cx);
        let items = context_items(&[&FALLBACK_MENU], &state, self.skin);
        self.context_target = Some(target);
        self.context_menu.update(cx, |menu, cx| {
            menu.open("Edit", items, MenuPlacement::Pointer(position), window, cx);
        });
        self.refresh_actions(window, cx);
    }

    /// Bring the drawn menus and the native menus in line with what exists and
    /// works now ([`Self::menu_state`]), and the chrome's buttons with
    /// [`Self::available_actions`].
    fn refresh_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let available = self.available_actions(cx);
        let state = self.menu_state(window, cx);
        if available == self.shown_actions && state == self.menu_state {
            return;
        }
        self.shown_actions = available.clone();
        let weak = cx.weak_entity();
        if state != self.menu_state {
            self.menu_state = state.clone();
            install_menus(cx, self.skin, &state);
        }
        // On GNOME the tabs share the header bar, and New Tab follows them.
        let new_tab =
            (self.skin == Skin::Gnome && available.contains(ChromeAction::NewTab)).then(|| {
                crate::skin::NewTabButton {
                    shortcut: self
                        .menu_state
                        .chord(ChromeAction::NewTab, self.skin)
                        .map(|chord| SharedString::from(chord.display)),
                }
            });
        self.tab_strip
            .update(cx, |strip, cx| strip.set_new_tab_button(new_tab, cx));
        let split_items = split_items(&available, self.skin, &weak, cx);
        self.split_menu.update(cx, |popover, popover_cx| {
            popover.set_items(split_items, window, popover_cx);
        });
        cx.notify();
    }

    // ----- window and tab actions ---------------------------------------------

    /// Open a new window with one local shell, through the host.
    fn open_new_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spawner) = self.spawner.clone() else {
            return;
        };
        if spawner.open_window(WindowSeed::Fresh, cx).is_err() {
            self.note = Some(SharedString::new_static(
                "The new window could not be opened",
            ));
            self.refresh_actions(window, cx);
            cx.notify();
        }
    }

    /// Close every tab, or only those to the right of the selected one. Closing
    /// the last tab closes the window, as closing it alone does.
    fn close_tabs(&mut self, to_the_right: bool, cx: &mut Context<Self>) {
        let strip = self.tab_strip.read(cx);
        let ids = strip.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>();
        let first = if to_the_right {
            let Some(active) = strip
                .active_id()
                .and_then(|active| ids.iter().position(|id| *id == active))
            else {
                return;
            };
            active + 1
        } else {
            0
        };
        // Right to left, so the selected tab stays selected while others close.
        for id in ids.into_iter().skip(first).rev() {
            self.tab_strip.update(cx, |strip, cx| strip.close(id, cx));
        }
    }

    /// What it takes to open `group` again: each pane's target, name and
    /// program, and the layout.
    fn recipe_of(&self, group: &TabGroup) -> Option<ClosedTab> {
        let panes = group
            .panes
            .iter()
            .filter_map(|pane| self.tabs.iter().find(|tab| tab.id == *pane))
            .filter(|tab| tab.playback.is_none())
            .map(|tab| {
                (
                    tab.target.clone(),
                    tab.default_title.clone(),
                    tab.program.clone(),
                )
            })
            .collect::<Vec<_>>();
        (!panes.is_empty()).then_some(ClosedTab {
            layout: group.layout,
            focused: group.focused,
            panes,
        })
    }

    /// Keep a tab that is closing, newest first, for Reopen Closed Tab.
    fn remember_closed(&self, group: &TabGroup, cx: &mut App) {
        if let Some(recipe) = self.recipe_of(group) {
            let closed = &mut cx.default_global::<ClosedTabs>().0;
            closed.push_front(recipe);
            closed.truncate(CLOSED_TAB_LIMIT);
        }
    }

    /// Open the most recently closed tab again.
    fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(recipe) = cx.default_global::<ClosedTabs>().0.pop_front() {
            self.open_recipe(recipe, window, cx);
        }
    }

    /// Open a tab from its recipe, with its panes in their layout, each on a
    /// fresh session to the same target, and select it. Returns the tab's id.
    fn open_recipe(
        &mut self,
        recipe: ClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let mut created = Vec::new();
        for (target, title, program) in recipe.panes {
            created.push(self.create_pane(target, title, program, window, cx));
        }
        let ids = created.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let group_id = ids.first().copied()?;
        let focused = recipe.focused.min(ids.len() - 1);
        self.add_group(group_id, recipe.layout, ids, focused, cx);
        for (id, model) in created {
            self.start_session(id, model, window, cx);
        }
        self.focus_active_terminal_unchecked(window, cx);
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
        Some(group_id)
    }

    // ----- prompts and modals -------------------------------------------------

    fn on_prompt(
        &mut self,
        id: u64,
        generation: u64,
        prompt: SessionPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detail = match &prompt {
            SessionPrompt::HostKey(prompt) => {
                let target = prompt.hop.as_ref().map_or_else(
                    || format!("{}:{}", prompt.endpoint.host(), prompt.endpoint.port()),
                    ToString::to_string,
                );
                match prompt.kind {
                    HostKeyPromptKind::Unknown => format!("Check the host key of {target}"),
                    HostKeyPromptKind::Changed { .. } => {
                        format!("The host key of {target} changed")
                    }
                }
            }
            SessionPrompt::Secret(prompt) => prompt.message.clone(),
        };
        self.set_connection_state(
            id,
            TabConnectionState::Prompting,
            Some(SharedString::from(detail)),
            cx,
        );
        self.prompts.push_back(PendingPrompt {
            tab: id,
            generation,
            prompt: PromptKind::Session(prompt),
        });
        self.pump_prompts(window, cx);
    }

    /// Show the next queued prompt when no modal is open.
    fn pump_prompts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() || self.paste_modal.read(cx).is_open() {
            return;
        }
        while let Some(pending) = self.prompts.pop_front() {
            if pending.tab == 0 || self.tab_is_current(pending.tab, pending.generation) {
                self.show_prompt(pending, window, cx);
                return;
            }
        }
    }

    fn opener_for(&self, tab: u64, cx: &App) -> FocusHandle {
        if let Some(opener) = self.files_opener(tab, cx) {
            return opener;
        }
        self.terminal(tab).map_or_else(
            || self.root_focus.clone(),
            |terminal| terminal.read(cx).focus_handle(cx),
        )
    }

    fn show_prompt(&mut self, pending: PendingPrompt, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.theme;
        let opener = self.opener_for(pending.tab, cx);
        let (kind, subscription) = match pending.prompt {
            PromptKind::Files(question) => {
                let Some(shown) = self.show_files_question(pending.tab, question, window, cx)
                else {
                    return;
                };
                shown
            }
            PromptKind::Guard(prompt) => {
                let dialog =
                    cx.new(|dialog_cx| GuardHoldDialog::new(&prompt, theme, window, dialog_cx));
                let subscription = Self::subscribe_dialog(&dialog, window, cx);
                dialog.update(cx, |dialog, dialog_cx| {
                    dialog.open(&opener, window, dialog_cx);
                });
                (DialogKind::Hold(dialog), subscription)
            }
            PromptKind::Session(SessionPrompt::HostKey(prompt)) => {
                let dialog =
                    cx.new(|dialog_cx| HostKeyDialog::new(&prompt, theme, window, dialog_cx));
                let subscription = Self::subscribe_dialog(&dialog, window, cx);
                dialog.update(cx, |dialog, dialog_cx| {
                    dialog.open(&opener, window, dialog_cx);
                });
                (DialogKind::HostKey(dialog), subscription)
            }
            PromptKind::Session(SessionPrompt::Secret(prompt)) => {
                let dialog =
                    cx.new(|dialog_cx| SecretDialog::new(&prompt, theme, window, dialog_cx));
                let subscription = Self::subscribe_dialog(&dialog, window, cx);
                dialog.update(cx, |dialog, dialog_cx| {
                    dialog.open(&opener, window, dialog_cx);
                });
                (DialogKind::Secret(dialog), subscription)
            }
        };
        self.dialog = Some(ActiveDialog {
            tab: Some(pending.tab),
            kind,
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn subscribe_dialog<D: EventEmitter<DialogEvent>>(
        dialog: &Entity<D>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            dialog,
            window,
            |this, _dialog, event: &DialogEvent, window, cx| {
                this.on_dialog_event(event, window, cx);
            },
        )
    }

    /// A form that saved keeps its font on show until the catalogue it saved to
    /// arrives; one that was dismissed gives the tabs their own back.
    fn end_preview(&mut self, event: &DialogEvent, cx: &mut Context<Self>) {
        if !matches!(event, DialogEvent::Answered { .. }) && self.preview.take().is_some() {
            self.refresh_tab_settings(cx);
        }
    }

    #[allow(clippy::too_many_lines)]
    fn on_dialog_event(
        &mut self,
        event: &DialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let DialogEvent::NeedsVault(kind) = event {
            self.park_for_vault(*kind, window, cx);
            return;
        }
        if let DialogEvent::Preview(preview) = event {
            self.preview = Some(preview.clone());
            self.refresh_tab_settings(cx);
            return;
        }
        let Some(finished) = self.dialog.take() else {
            return;
        };
        let mut keyboard_returned = false;
        self.end_preview(event, cx);
        if matches!(finished.kind, DialogKind::Palette(_)) {
            self.save_palette_history(cx);
        }
        match (&finished.kind, event) {
            (DialogKind::HostKey(_) | DialogKind::Secret(_), DialogEvent::Answered { .. }) => {
                if let Some(tab) = finished.tab
                    && self.tab_state(tab) == Some(TabConnectionState::Prompting)
                {
                    self.set_connection_state(tab, TabConnectionState::Connecting, None, cx);
                }
            }
            (DialogKind::Secret(_), DialogEvent::Cancelled) => {
                if let Some(tab) = finished.tab {
                    self.abandon(tab, "Cancelled at the prompt", cx);
                }
            }
            // The handshake reports the refused key itself.
            (DialogKind::HostKey(_), DialogEvent::Cancelled) => {
                if let Some(tab) = finished.tab {
                    self.set_connection_state(
                        tab,
                        TabConnectionState::Connecting,
                        Some(SharedString::new_static("Host key not trusted")),
                        cx,
                    );
                }
            }
            (DialogKind::Vault(_), DialogEvent::Answered { note }) => {
                self.note = note.clone().map(SharedString::from);
                self.refresh_vault(window, cx);
                self.retry_after_unlock(window, cx);
            }
            (DialogKind::Palette(_), DialogEvent::Settings(target)) => {
                self.return_keyboard(finished.from_sidebar, window, cx);
                keyboard_returned = true;
                if let Some(spawner) = self.spawner.clone() {
                    spawner.open_settings_target(target, cx);
                }
            }
            (DialogKind::Palette(_), DialogEvent::OpenTopology(path)) => {
                self.return_keyboard(finished.from_sidebar, window, cx);
                keyboard_returned = true;
                self.open_topology(TopologyLocation::Library(path.clone()), window, cx);
            }
            (DialogKind::Palette(_), DialogEvent::OpenLayout(id)) => {
                self.return_keyboard(finished.from_sidebar, window, cx);
                keyboard_returned = true;
                if let Some(spawner) = self.spawner.clone() {
                    spawner.open_saved_layout(id, cx);
                }
            }
            (DialogKind::Palette(_), DialogEvent::Command(action)) => {
                // The keyboard goes back first, so a command that moves it (Find)
                // keeps what it moved it to.
                self.return_keyboard(finished.from_sidebar, window, cx);
                keyboard_returned = true;
                self.perform(*action, window, cx);
            }
            (
                DialogKind::QuickConnect(_)
                | DialogKind::Palette(_)
                | DialogKind::SaveSession(_)
                | DialogKind::Session(_),
                DialogEvent::Connect { target, title },
            ) => {
                if matches!(
                    finished.kind,
                    DialogKind::SaveSession(_) | DialogKind::Session(_)
                ) {
                    self.reload_sessions(window, cx);
                }
                self.open_target(target.clone(), title.clone(), window, cx);
                self.focus_active_terminal_unchecked(window, cx);
            }
            (
                DialogKind::Session(_)
                | DialogKind::Folder(_)
                | DialogKind::Profile(_)
                | DialogKind::Delete(_)
                | DialogKind::SaveSession(_)
                | DialogKind::Import(_)
                | DialogKind::NetStacksImport(_),
                DialogEvent::Answered { note },
            ) => {
                self.note = note.clone().map(SharedString::from);
                self.reload_sessions(window, cx);
            }
            (DialogKind::NetStacksOffer(dialog), event) => {
                let path = dialog.read(cx).path().to_owned();
                let imports = matches!(event, DialogEvent::Answered { .. });
                self.on_netstacks_offer_answer(path, imports, window, cx);
            }
            (DialogKind::QuickConnect(_), DialogEvent::ConnectAndSave { target, title }) => {
                self.save_and_connect(target, title, window, cx);
                keyboard_returned = true;
            }
            (DialogKind::SessionLog(_), DialogEvent::SessionLog(request)) => {
                if let Some(pane) = finished.tab {
                    self.start_session_log_pane(pane, request.clone(), window, cx);
                }
            }
            (DialogKind::Broadcast(dialog), DialogEvent::Broadcast(draft)) => {
                let targets = dialog.read(cx).targets().to_vec();
                self.on_broadcast_composed(targets, draft.clone(), window, cx);
            }
            (DialogKind::BroadcastWarning(_, targets, draft), event) => {
                self.on_broadcast_warning_answer(targets, draft, event, window, cx);
            }
            (DialogKind::BroadcastResults(_), _) => self.broadcast_run = None,
            (DialogKind::Warning(_), event) => self.on_warning_answer(finished.tab, event, cx),
            (DialogKind::MappedKeyWarning(_, command), event) => {
                self.on_mapped_warning_answer(finished.tab, command, event, cx);
            }
            (DialogKind::MultiSend(dialog), event) => {
                let plan = dialog.read(cx).plan().clone();
                self.on_multi_send_answer(&plan, event, window, cx);
            }
            (DialogKind::Unpin(_) | DialogKind::LayoutName(_), DialogEvent::Answered { note }) => {
                self.note = note.clone().map(SharedString::from);
            }
            (DialogKind::Topology(dialog), DialogEvent::Answered { note }) => {
                self.note = note.clone().map(SharedString::from);
                match dialog.read(cx).job().clone() {
                    TopologyJob::Delete(items) => self.topologies_deleted(&items, cx),
                    TopologyJob::Save { tab, folder, .. } => {
                        let name = dialog
                            .read(cx)
                            .name_field()
                            .map_or_default(|field| field.read(cx).text().trim().to_owned());
                        self.topology_saved(tab, &folder, &name, cx);
                    }
                    TopologyJob::Discard { tab, .. } => self.discard_topology_tab(tab),
                    TopologyJob::NewTopology { .. } | TopologyJob::NewFolder { .. } => {}
                }
                self.reload_topologies(cx);
            }
            (DialogKind::Topology(dialog), DialogEvent::Cancelled) => {
                if let TopologyJob::Discard { tab, .. } = dialog.read(cx).job().clone() {
                    self.keep_topology_tab(tab, window, cx);
                }
            }
            (DialogKind::Snippet(_), DialogEvent::Answered { note }) => {
                self.note = note.clone().map(SharedString::from);
                self.snippets_changed(window, cx);
            }
            (DialogKind::Files(dialog), event) => {
                if matches!(dialog.read(cx).question(), FilesQuestion::UploadDrop { .. }) {
                    let confirmed = matches!(event, DialogEvent::Answered { .. });
                    self.finish_files_drop(confirmed, window, cx);
                    keyboard_returned = confirmed;
                } else if let DialogEvent::Answered { note: Some(note) } = event {
                    self.note = Some(SharedString::from(note.clone()));
                }
            }
            _ => {}
        }
        if matches!(finished.kind, DialogKind::Vault(_))
            && let Some(parked) = self.parked.take()
        {
            // The form that asked for the vault comes back, and saves again when
            // the vault is open now.
            let opened = matches!(event, DialogEvent::Answered { .. });
            if let DialogKind::Profile(profile) = &parked.kind {
                profile.update(cx, |profile, profile_cx| {
                    profile.resume(opened, window, profile_cx);
                });
            } else if let DialogKind::NetStacksImport(import) = &parked.kind {
                import.update(cx, |import, import_cx| {
                    import.resume(opened, window, import_cx);
                });
            }
            self.dialog = Some(parked);
        }
        self.refresh_actions(window, cx);
        self.pump_prompts(window, cx);
        if self.dialog.is_none() && !keyboard_returned {
            // The modal that closed is gone, and so is the focus it restores; put
            // the keyboard back where the user was.
            self.return_keyboard(finished.from_sidebar, window, cx);
        }
        cx.notify();
    }

    /// Give the keyboard to the sidebar when a modal opened from it, else to the
    /// active terminal.
    fn return_keyboard(&self, from_sidebar: bool, window: &mut Window, cx: &mut App) {
        match self.sidebar().filter(|_| from_sidebar) {
            Some(sidebar) => {
                let focus = sidebar.read(cx).focus_handle();
                window.focus(&focus, cx);
            }
            None => self.focus_active_terminal_unchecked(window, cx),
        }
    }

    /// Cancel everything that waits for an answer from `tab`, which is going away.
    fn drop_prompts_of(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.prompts.retain(|pending| pending.tab != tab);
        if let Some(active) = &self.dialog
            && active.tab == Some(tab)
        {
            match &active.kind {
                DialogKind::HostKey(dialog) => {
                    dialog.update(cx, |dialog, dialog_cx| dialog.cancel(window, dialog_cx));
                }
                DialogKind::Secret(dialog) => {
                    dialog.update(cx, |dialog, dialog_cx| dialog.cancel(window, dialog_cx));
                }
                DialogKind::Warning(dialog) | DialogKind::MappedKeyWarning(dialog, _) => {
                    dialog.update(cx, |dialog, dialog_cx| dialog.cancel(window, dialog_cx));
                }
                DialogKind::Hold(dialog) => {
                    dialog.update(cx, |dialog, dialog_cx| dialog.cancel(window, dialog_cx));
                }
                DialogKind::Files(dialog) => {
                    let modal = dialog.read(cx).modal();
                    modal.update(cx, |modal, modal_cx| modal.close(window, modal_cx));
                }
                _ => {}
            }
        }
    }

    /// The modal that is open, if any, for the inert page.
    fn open_modal(&self, cx: &App) -> Entity<Modal> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::HostKey(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Secret(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Vault(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::QuickConnect(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Palette(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Session(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Folder(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Profile(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Delete(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Unpin(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Snippet(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::SaveSession(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::LayoutName(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Topology(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::SessionLog(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::MultiSend(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Broadcast(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::BroadcastResults(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::ImportResults(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Import(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::NetStacksImport(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::NetStacksOffer(dialog)) => dialog.read(cx).modal(),
            Some(
                DialogKind::Warning(dialog)
                | DialogKind::BroadcastWarning(dialog, ..)
                | DialogKind::MappedKeyWarning(dialog, _),
            ) => dialog.read(cx).modal(),
            Some(DialogKind::Hold(dialog)) => dialog.read(cx).modal(),
            Some(DialogKind::Files(dialog)) => dialog.read(cx).modal(),
            None => self.paste_modal.clone(),
        }
    }

    /// The dialog that is open, as an element.
    fn dialog_element(&self) -> AnyElement {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::HostKey(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Secret(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Vault(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::QuickConnect(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Palette(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Session(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Folder(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Profile(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Delete(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Unpin(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Snippet(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::SaveSession(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::LayoutName(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Topology(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::SessionLog(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::MultiSend(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Broadcast(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::BroadcastResults(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::ImportResults(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Import(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::NetStacksImport(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::NetStacksOffer(dialog)) => dialog.clone().into_any_element(),
            Some(
                DialogKind::Warning(dialog)
                | DialogKind::BroadcastWarning(dialog, ..)
                | DialogKind::MappedKeyWarning(dialog, _),
            ) => dialog.clone().into_any_element(),
            Some(DialogKind::Hold(dialog)) => dialog.clone().into_any_element(),
            Some(DialogKind::Files(dialog)) => dialog.clone().into_any_element(),
            None => gpui::Empty.into_any_element(),
        }
    }

    /// The open host-key dialog, for tests and tools.
    #[must_use]
    pub fn host_key_dialog(&self) -> Option<Entity<HostKeyDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::HostKey(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open password, passphrase or keyboard-interactive dialog.
    #[must_use]
    pub fn secret_dialog(&self) -> Option<Entity<SecretDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Secret(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open vault dialog.
    #[must_use]
    pub fn vault_dialog(&self) -> Option<Entity<VaultDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Vault(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    // ----- the vault ----------------------------------------------------------

    /// Give the window a vault. The vault actions appear in the menus when they
    /// work: Create while there is no vault, Unlock while it is locked, Lock while
    /// it is unlocked.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend keeps a
    /// vault, and build the action set with [`ActionSet::with_vault`].
    pub fn set_vault_source(
        &mut self,
        source: Rc<dyn VaultSource>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (sender, changes) = event_channel::<()>();
        source.watch(sender);
        self.vault = Some(VaultUi { source, info: None });
        cx.spawn_in(window, async move |this, cx| {
            while changes.next().await.is_ok() {
                if this
                    .update_in(cx, |shell, window, cx| shell.refresh_vault(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        self.refresh_vault(window, cx);
    }

    /// Read the vault's state again on the runtime and apply it when it arrives.
    fn refresh_vault(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            return;
        };
        let reply = vault.source.info();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(info) = reply.await {
                let _ = this.update_in(cx, |shell, window, cx| {
                    shell.apply_vault_info(info, window, cx);
                });
            }
        })
        .detach();
    }

    fn apply_vault_info(
        &mut self,
        info: Result<VaultInfo, VaultFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = &mut self.vault else {
            return;
        };
        match info {
            Ok(info) => {
                if info.state.unlocked {
                    self.mapped_hint = None;
                }
                vault.info = Some(info);
            }
            Err(failure) => {
                vault.info = None;
                self.note = Some(SharedString::from(format!(
                    "{}: {}",
                    failure.title(),
                    failure.detail()
                )));
            }
        }
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// The vault's last known state, once it has been read.
    #[must_use]
    pub fn vault_info(&self) -> Option<&VaultInfo> {
        self.vault.as_ref().and_then(|vault| vault.info.as_ref())
    }

    /// Open the create or unlock modal.
    fn open_vault_dialog(
        &mut self,
        kind: VaultDialogKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.paste_modal.read(cx).is_open() {
            return;
        }
        let Some(vault) = &self.vault else {
            return;
        };
        let Some(info) = vault.info.clone() else {
            return;
        };
        let source = Rc::clone(&vault.source);
        let theme = self.theme;
        let opener = self
            .active_pane_id(cx)
            .map_or_else(|| self.root_focus.clone(), |id| self.opener_for(id, cx));
        let dialog =
            cx.new(|dialog_cx| VaultDialog::new(kind, &info, source, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: None,
            kind: DialogKind::Vault(dialog),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn lock_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            return;
        };
        let reply = vault.source.lock();
        cx.spawn_in(window, async move |this, cx| {
            if reply.await.is_ok() {
                let _ = this.update_in(cx, |shell, window, cx| {
                    shell.note = Some(SharedString::new_static("Vault locked"));
                    shell.refresh_vault(window, cx);
                });
            }
        })
        .detach();
    }

    /// After an unlock, open again every tab that failed because the vault was locked.
    fn retry_after_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = self
            .tabs
            .iter()
            .filter(|tab| {
                tab.failure
                    .as_ref()
                    .is_some_and(|failure| failure.next == Some(NextAction::UnlockVault))
            })
            .map(|tab| tab.id)
            .collect::<Vec<_>>();
        for id in waiting {
            self.reconnect(id, window, cx);
        }
    }

    // ----- saved sessions -----------------------------------------------------

    /// Give the window a catalogue of saved sessions. The sidebar shows it, and
    /// Quick connect, New session, New folder and New credential profile appear
    /// in the menus.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend keeps
    /// a catalogue, and build the action set with [`ActionSet::with_sessions`].
    /// The sidebar has no rows, and so is not drawn, until the catalogue holds
    /// something (`docs/06` §10).
    /// The serial ports the session and quick-connect forms enumerate.
    pub fn set_serial_source(
        &mut self,
        source: Rc<dyn crate::serial_source::SerialPortSource>,
        ports: Vec<nsn_core::SerialPortInfo>,
    ) {
        self.serial_source = Some(source);
        self.serial_ports = ports;
    }

    /// Serial ports of the local backend, for the forms to enumerate.
    #[must_use]
    pub fn serial_ports(&self) -> &[nsn_core::SerialPortInfo] {
        &self.serial_ports
    }

    /// Give the window a session catalogue and show the sidebar for it.
    ///
    /// Quick connect, New session, New folder and New credential profile appear
    /// in the menus.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend keeps
    /// a catalogue, and build the action set with [`ActionSet::with_sessions`].
    /// The sidebar has no rows, and so is not drawn, until the catalogue holds
    /// something (`docs/06` §10).
    pub fn set_sessions_source(
        &mut self,
        source: Rc<dyn SessionsSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (skin, theme) = (self.skin, self.theme);
        let sidebar = cx.new(|sidebar_cx| Sidebar::new(skin, Vec::new(), theme, sidebar_cx));
        let subscription = cx.subscribe_in(
            &sidebar,
            window,
            |this, _sidebar, event: &SidebarEvent, window, cx| {
                this.on_sidebar_event(event, window, cx);
            },
        );
        self.sessions = Some(SessionsUi {
            source,
            sidebar,
            data: CatalogData::default(),
            expanded: BTreeSet::new(),
            seen_folders: BTreeSet::new(),
            _subscription: subscription,
        });
        self.refresh_actions(window, cx);
        self.reload_sessions(window, cx);
    }

    /// The sidebar tree, when the window has a catalogue.
    #[must_use]
    pub fn sidebar(&self) -> Option<Entity<Sidebar>> {
        self.sessions
            .as_ref()
            .map(|sessions| sessions.sidebar.clone())
    }

    /// Whether the saved sessions have anything to show; without, the sidebar shows
    /// its empty state (over the topology library, when the window has one).
    fn sidebar_has_rows(&self, cx: &App) -> bool {
        self.sessions.as_ref().is_some_and(|sessions| {
            sessions
                .sidebar
                .read(cx)
                .has_rows_outside(crate::topology_tree::TOPOLOGIES)
        })
    }

    /// The header or command-row actions that did not fit the window at the
    /// last render; the "…" menu holds them (`docs/06` §8).
    #[must_use]
    pub fn overflowed_actions(&self) -> &[ChromeAction] {
        &self.overflowed
    }

    /// Whether the sidebar auto-hides: it shows over the content, not beside it.
    fn auto_hide(&self) -> bool {
        self.current.flag(setting_keys::SIDEBAR_AUTO_HIDE)
    }

    /// Move the sidebar's slide on to this frame, ask for the next frame while
    /// it moves, and keep the terminals' grids from refitting on every one of
    /// them. Focus and input already follow the target, not this slide.
    fn advance_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let shown = self.sidebar_shown(cx);
        let duration = if shown {
            self.theme.motion.normal()
        } else {
            self.theme.motion.fast()
        };
        let layout = (self.auto_hide(), self.sessions.is_some());
        self.sidebar_motion.retarget(shown, layout, duration, now);
        self.sidebar_open = self.sidebar_motion.openness(now);
        let moving = self.sidebar_motion.is_moving(now);
        if moving {
            window.request_animation_frame();
        }
        // A docked sidebar resizes the content on every frame; the terminal
        // keeps the grid it had until the slide settles, then fits once. An
        // overlay does not move the content.
        let hold = if moving && !self.auto_hide() {
            GridFit::Hold
        } else {
            GridFit::Follow
        };
        if hold != self.fit {
            self.fit = hold;
            for tab in &self.tabs {
                tab.terminal
                    .update(cx, |terminal, cx| terminal.set_grid_fit(hold, cx));
            }
        }
    }

    /// How open the sidebar is in the last frame: 0 closed, 1 open, between while it slides.
    #[must_use]
    pub fn sidebar_openness(&self) -> f32 {
        self.sidebar_open
    }

    /// Whether the terminals are holding their grid for the sidebar's slide.
    #[must_use]
    pub fn terminal_fit_held(&self) -> bool {
        self.fit == GridFit::Hold
    }

    /// The slot a docked sidebar slides in: as wide as it is open, cutting off
    /// the panel, so the content moves with its edge. An auto-hidden sidebar
    /// floats over the content and needs no slot.
    fn sidebar_slot(&self, panel: impl IntoElement) -> AnyElement {
        if self.auto_hide() {
            return panel.into_any_element();
        }
        div()
            .relative()
            .flex_none()
            .overflow_hidden()
            .h_full()
            .w(px(self.sidebar_px() * self.sidebar_open))
            .child(panel)
            .into_any_element()
    }

    /// Whether the sidebar takes room from the content: shown and not over it.
    fn sidebar_docked(&self, cx: &App) -> bool {
        self.sidebar_shown(cx) && !self.auto_hide()
    }

    /// Show or hide the auto-hidden sidebar. Showing starts the countdown that
    /// hides it again once nothing keeps it open.
    fn set_peek(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open == self.peek.shown {
            return;
        }
        self.peek.shown = open;
        if open {
            self.watch_peek(window, cx);
        } else {
            self.peek_close = None;
            if self
                .sidebar()
                .is_some_and(|sidebar| sidebar.read(cx).owns_focus(window, cx))
            {
                self.focus_active_terminal_unchecked(window, cx);
            }
        }
        cx.notify();
    }

    /// The pointer entered or left the sidebar: entering cancels the
    /// countdown, leaving starts it.
    fn sidebar_hover(&mut self, hovered: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.peek.hovered = hovered;
        if !self.auto_hide() || !self.peek.shown {
            return;
        }
        if hovered {
            self.peek_close = None;
        } else {
            self.watch_peek(window, cx);
        }
    }

    /// Check every [`PEEK_DELAY`] whether the shown sidebar may hide.
    fn watch_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.peek_close = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(PEEK_DELAY).await;
                let done = this
                    .update_in(cx, ShellView::hide_peek_if_idle)
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }

    /// Hide the auto-hidden sidebar unless the pointer, the keyboard, a menu,
    /// a dialog or a drag still has it; whether it is now hidden.
    fn hide_peek_if_idle(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.peek.shown {
            return true;
        }
        let keeps_open = self.peek.hovered
            || self
                .sidebar()
                .is_some_and(|sidebar| sidebar.read(cx).owns_focus(window, cx))
            || self.context_menu.read(cx).is_open()
            || self.app_menu.read(cx).is_open()
            || self.paste_modal.read(cx).is_open()
            || self.dialog.is_some()
            || cx.has_active_drag();
        if keeps_open {
            return false;
        }
        self.peek.shown = false;
        cx.notify();
        true
    }

    /// The window-edge strip and the Show sidebar button show the auto-hidden
    /// sidebar when the pointer reaches them.
    fn peek_on_hover(&mut self, hovered: bool, window: &mut Window, cx: &mut Context<Self>) {
        if hovered && self.auto_hide() && self.sessions.is_some() {
            self.set_peek(true, window, cx);
        }
    }

    /// The strip along the window's left edge, below the title area, that
    /// shows the auto-hidden sidebar; `None` while it is shown, off, or
    /// without a catalogue.
    fn hot_zone(&self, top: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.auto_hide() && !self.sidebar_shown(cx) && self.sessions.is_some()).then(|| {
            div()
                .id("sidebar-hot-zone")
                .absolute()
                .left_0()
                .top(px(top))
                .bottom_0()
                .w(px(HOT_ZONE))
                .on_hover(cx.listener(|this, hovered, window, cx| {
                    this.peek_on_hover(*hovered, window, cx);
                }))
                .into_any_element()
        })
    }

    /// Whether the sidebar is drawn: the window has a catalogue and the
    /// sidebar has not been collapsed. An empty catalogue shows the sidebar's
    /// empty state (`docs/06` §10).
    #[must_use]
    pub fn sidebar_shown(&self, _cx: &App) -> bool {
        let wanted = if self.auto_hide() {
            self.peek.shown
        } else if self.is_narrow() {
            self.sidebar_opened_narrow
        } else {
            self.sidebar_visible
        };
        wanted && self.sessions.is_some()
    }

    /// The catalogue as last loaded.
    #[must_use]
    pub fn catalog(&self) -> Option<&CatalogData> {
        self.sessions.as_ref().map(|sessions| &sessions.data)
    }

    fn session(&self, id: &str) -> Option<&nsn_core::SavedSession> {
        self.catalog()?
            .snapshot
            .sessions
            .iter()
            .find(|session| session.id == id)
    }

    fn profile(&self, id: &str) -> Option<&nsn_core::CredentialProfile> {
        self.catalog()?
            .profiles
            .iter()
            .find(|profile| profile.id == id)
    }

    /// Whether `target` opens a physical serial session, resolving a saved one.
    fn tab_is_serial(&self, target: &nsn_core::ConnectTarget) -> bool {
        match target {
            nsn_core::ConnectTarget::Serial { .. } => true,
            nsn_core::ConnectTarget::Saved { id, .. } => self
                .session(id)
                .is_some_and(|session| session.protocol == nsn_core::SessionProtocol::Serial),
            _ => false,
        }
    }

    fn folder(&self, id: &str) -> Option<&nsn_core::Folder> {
        self.catalog()?
            .snapshot
            .folders
            .iter()
            .find(|folder| folder.id == id)
    }

    /// The id of the selected sidebar row.
    fn selected_row(&self, cx: &App) -> Option<String> {
        self.sessions
            .as_ref()?
            .sidebar
            .read(cx)
            .selected()
            .map(ToString::to_string)
    }

    /// The colour theme a saved session names.
    fn saved_theme(&self, target: &ConnectTarget) -> Option<TerminalTheme> {
        let values = self.effective_for(target)?;
        (values.theme_id.origin != Origin::Application)
            .then(|| TerminalTheme::builtin(&values.theme_id.value))
            .flatten()
    }

    /// The credential profiles or snippets changed elsewhere (the settings
    /// window): read them again.
    pub fn catalog_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_sessions(window, cx);
        self.reload_highlights(window, cx);
        self.reload_mapped_keys(window, cx);
        self.reload_paste_presets(window, cx);
        if self.snippets.is_some() {
            self.snippets_changed(window, cx);
        }
    }

    /// Read the catalogue again on the runtime and apply it when it arrives.
    fn reload_sessions(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(sessions) = &self.sessions else {
            return;
        };
        let reply = sessions.source.load();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.apply_catalog(outcome, window, cx);
            });
        })
        .detach();
    }

    fn apply_catalog(
        &mut self,
        outcome: Result<
            Result<CatalogData, crate::sessions_source::SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sessions) = &mut self.sessions else {
            return;
        };
        match outcome {
            Ok(Ok(data)) => {
                // A folder seen for the first time starts open, so a new session is in view.
                for folder in &data.snapshot.folders {
                    if sessions.seen_folders.insert(folder.id.clone()) {
                        sessions.expanded.insert(folder_row(&folder.id));
                    }
                }
                sessions.data = data;
                self.preview = None;
                self.rebuild_sidebar(cx);
                self.refresh_tab_settings(cx);
            }
            Ok(Err(failure)) => self.note = Some(SharedString::from(failure.text)),
            Err(_) => {
                self.note = Some(SharedString::new_static("The catalogue did not answer"));
            }
        }
        self.refresh_actions(window, cx);
        cx.notify();
    }

    fn edit_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected_row(cx);
        match selected.as_deref().and_then(RowRef::parse) {
            Some(RowRef::Session(_) | RowRef::Favorite(_) | RowRef::Recent(_)) => {
                self.open_session_dialog(true, window, cx);
            }
            Some(RowRef::Folder(_)) => self.open_folder_dialog(true, window, cx),
            Some(RowRef::Profile(_)) => self.open_profile_dialog(true, window, cx),
            None => {}
        }
    }

    /// The drag handle on the sidebar's right edge: drag it, or use the arrow
    /// keys while it has the keyboard, to set the width.
    fn sidebar_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        resize_handle("sidebar-resize", "Resize sidebar", self.theme)
            .debug_selector(|| "sidebar-resize".to_owned())
            .absolute()
            .top_0()
            .right(px(-3.))
            .track_focus(&self.resize_focus)
            .aria_numeric_value(f64::from(self.sidebar_width))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                this.on_resize_key(event, cx);
            }))
            .on_drag(ResizeDrag, |_drag, _offset, _window, cx| {
                cx.new(|_| ResizeGhost)
            })
            .into_any_element()
    }

    /// The control that gets focus back when a modal opened now closes.
    fn dialog_opener(&self, window: &Window, cx: &App) -> FocusHandle {
        if let Some(sidebar) = self.sidebar()
            && sidebar.read(cx).owns_focus(window, cx)
        {
            return sidebar.read(cx).focus_handle();
        }
        self.active_pane_id(cx)
            .map_or_else(|| self.root_focus.clone(), |id| self.opener_for(id, cx))
    }

    fn can_open_dialog(&self, cx: &App) -> bool {
        self.dialog.is_none() && !self.paste_modal.read(cx).is_open() && self.sessions.is_some()
    }

    fn present(
        &mut self,
        kind: DialogKind,
        subscription: Subscription,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let from_sidebar = self
            .sidebar()
            .is_some_and(|sidebar| sidebar.read(cx).owns_focus(window, cx));
        self.dialog = Some(ActiveDialog {
            tab: None,
            kind,
            from_sidebar,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Open the command palette over the commands that work now and the saved
    /// sessions. The commands are the menus' (see [`Self::menu_state`]) as of
    /// this moment, with the keyboard where it is, so the palette never lists
    /// what a menu would show disabled.
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_on(None, window, cx);
    }

    /// Open the palette with `query` typed, over the commands, sessions,
    /// settings, trusted hosts and (once the backend has answered) the saved
    /// layouts.
    fn open_palette_on(
        &mut self,
        query: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.paste_modal.read(cx).is_open() {
            return;
        }
        let state = self.menu_state(window, cx);
        let mut items = palette::commands(&state, self.skin);
        let mut connections = Vec::new();
        if let Some(data) = self.catalog() {
            items.extend(palette::sessions(data));
            connections = data
                .snapshot
                .recents
                .iter()
                .filter_map(|recent| recent.saved_session_id.clone())
                .collect();
        }
        items.extend(palette::settings(
            &Registry::new(self.skin, &self.actions),
            self.served,
        ));
        if let Some(topologies) = &self.topologies {
            items.extend(palette::topologies(&topologies.listing));
        }
        if let Some(host_keys) = &self.host_keys {
            items.extend(palette::trusted_hosts(&host_keys.keys));
        }
        let Some(layouts) = self.workspace.as_ref().map(|source| source.layouts()) else {
            self.show_palette(items, connections, query, window, cx);
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let saved = layouts.await.ok().and_then(Result::ok).unwrap_or_default();
            items.extend(palette::layouts(&saved));
            let _ = this.update_in(cx, |shell, window, cx| {
                if shell.dialog.is_none() && !shell.paste_modal.read(cx).is_open() {
                    shell.show_palette(items, connections, query, window, cx);
                }
            });
        })
        .detach();
    }

    fn show_palette(
        &mut self,
        items: Vec<palette::Item>,
        connections: Vec<String>,
        query: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog =
            cx.new(|dialog_cx| PaletteDialog::new(items, connections, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        // Present first: it notes whether the sidebar has the keyboard, which
        // opening the modal takes away.
        self.present(
            DialogKind::Palette(dialog.clone()),
            subscription,
            window,
            cx,
        );
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
            if let Some(query) = query {
                dialog.set_query(query, dialog_cx);
            }
        });
    }

    /// Show the settings window on `section`, from a menu or the palette.
    fn open_settings_page(&self, section: crate::settings::Section, cx: &mut Context<Self>) {
        if let Some(spawner) = &self.spawner {
            spawner.open_settings_section(section, cx);
        }
    }

    fn open_quick_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let Some((profiles, recents)) = self.catalog().map(|data| {
            (
                data.profiles.clone(),
                data.snapshot
                    .recents
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        }) else {
            return;
        };
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let (serial_source, serial_ports): (
            Rc<dyn crate::serial_source::SerialPortSource>,
            Vec<_>,
        ) = match &self.serial_source {
            Some(source) => (Rc::clone(source), self.serial_ports.clone()),
            None => (
                Rc::new(crate::serial_source::FakeSerialPortSource::new(Vec::new())),
                Vec::new(),
            ),
        };
        let dialog = cx.new(|dialog_cx| {
            let mut dialog = QuickConnectDialog::new(&profiles, &recents, theme, window, dialog_cx);
            dialog.set_serial_source(serial_source, serial_ports, window, dialog_cx);
            dialog
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::QuickConnect(dialog), subscription, window, cx);
    }

    /// The folder a new session or folder starts in: the selected folder, or the
    /// folder of the selected session.
    fn context_folder(&self, cx: &App) -> Option<String> {
        let selected = self.selected_row(cx);
        match selected.as_deref().and_then(RowRef::parse)? {
            RowRef::Folder(id) => Some(id.to_owned()),
            RowRef::Session(id) | RowRef::Favorite(id) => self.session(id)?.folder_id.clone(),
            RowRef::Recent(_) | RowRef::Profile(_) => None,
        }
    }

    fn open_session_dialog(&mut self, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected_row(cx);
        let editing = if edit {
            match selected.as_deref().and_then(RowRef::parse) {
                Some(row @ (RowRef::Session(_) | RowRef::Favorite(_) | RowRef::Recent(_))) => self
                    .catalog()
                    .and_then(|data| row.saved_session(data))
                    .and_then(|id| self.session(id))
                    .cloned(),
                _ => return,
            }
        } else {
            None
        };
        let folder = self.context_folder(cx);
        self.open_session_form(editing.as_ref(), folder.as_deref(), window, cx);
    }

    /// Show the New or Edit session form: `editing` is the session to change, or
    /// none for a new one that starts in `folder`.
    fn open_session_form(
        &mut self,
        editing: Option<&nsn_core::SavedSession>,
        folder: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let (Some(data), Some(sessions)) = (self.catalog().cloned(), &self.sessions) else {
            return;
        };
        let settings = self.current.clone();
        let (source, theme) = (Rc::clone(&sessions.source), self.theme);
        let tunnels = self.tunnels.as_ref().map(|(s, _)| Rc::clone(s));
        let opener = self.dialog_opener(window, cx);
        let (serial_source, serial_ports): (
            Rc<dyn crate::serial_source::SerialPortSource>,
            Vec<_>,
        ) = match &self.serial_source {
            Some(source) => (Rc::clone(source), self.serial_ports.clone()),
            None => (
                Rc::new(crate::serial_source::FakeSerialPortSource::new(Vec::new())),
                Vec::new(),
            ),
        };
        let dialog = cx.new(|dialog_cx| {
            let mut dialog = SessionDialog::new(
                editing, folder, &data, &settings, source, theme, window, dialog_cx,
            );
            if let Some(tunnels) = tunnels {
                dialog.set_tunnels_source(tunnels, window, dialog_cx);
            }
            dialog.set_serial_source(serial_source, serial_ports, window, dialog_cx);
            dialog
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Session(dialog), subscription, window, cx);
    }

    /// Show the session form in **Open Console…** mode: it opens on its Console
    /// page and its confirm saves and opens the console.
    fn open_session_form_console(
        &mut self,
        editing: Option<&nsn_core::SavedSession>,
        folder: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let (Some(data), Some(sessions)) = (self.catalog().cloned(), &self.sessions) else {
            return;
        };
        let settings = self.current.clone();
        let (source, theme) = (Rc::clone(&sessions.source), self.theme);
        let opener = self.dialog_opener(window, cx);
        let (serial_source, serial_ports): (
            Rc<dyn crate::serial_source::SerialPortSource>,
            Vec<_>,
        ) = match &self.serial_source {
            Some(source) => (Rc::clone(source), self.serial_ports.clone()),
            None => (
                Rc::new(crate::serial_source::FakeSerialPortSource::new(Vec::new())),
                Vec::new(),
            ),
        };
        let dialog = cx.new(|dialog_cx| {
            let mut dialog = SessionDialog::for_open_console(
                editing, folder, &data, &settings, source, theme, window, dialog_cx,
            );
            dialog.set_serial_source(serial_source, serial_ports, window, dialog_cx);
            dialog
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Session(dialog), subscription, window, cx);
    }

    /// The saved session the active pane was opened from, whatever its protocol.
    fn active_session_any(&self, cx: &App) -> Option<nsn_core::SavedSession> {
        let pane = self.active_pane_id(cx)?;
        let tab = self.tabs.iter().find(|tab| tab.id == pane)?;
        let ConnectTarget::Saved { id, .. } = &tab.target else {
            return None;
        };
        self.session(id).cloned()
    }

    /// Open the saved session's out-of-band console. Without console access
    /// configured, the session form opens on its Console page instead.
    fn open_console_for_session(
        &mut self,
        session: &nsn_core::SavedSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = console_target_for(session) else {
            let editing =
                (session.protocol != nsn_core::SessionProtocol::Console).then_some(session.clone());
            self.open_session_form_console(editing.as_ref(), None, window, cx);
            return;
        };
        self.open_console_tab(target, &session.name, window, cx);
    }

    /// Open a console tab, reusing a disconnected console tab of the same
    /// terminal server and never the SSH tab (`docs/00` §16.5).
    fn open_console_tab(
        &mut self,
        target: ConnectTarget,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ends_same = |tab: &LocalTab| match (&tab.target, &target) {
            (
                ConnectTarget::Console {
                    host: a, port: pa, ..
                },
                ConnectTarget::Console {
                    host: b, port: pb, ..
                },
            ) => a == b && pa == pb,
            _ => false,
        };
        let ended = self
            .tabs
            .iter()
            .find(|tab| {
                ends_same(tab)
                    && matches!(
                        tab.state,
                        TabConnectionState::Closed | TabConnectionState::Failed
                    )
            })
            .map(|tab| tab.id);
        if let Some(pane) = ended
            && let Some(group) = self
                .group_index_of_pane(pane)
                .map(|index| self.groups[index].id)
        {
            self.tab_strip
                .update(cx, |strip, strip_cx| strip.select(group, strip_cx));
            self.reconnect(pane, window, cx);
        } else {
            self.open_target(target, format!("{name} — console"), window, cx);
        }
        self.focus_active_terminal_unchecked(window, cx);
    }

    /// The Open Console action: the active pane's saved session when it has
    /// one, else the sidebar's selected session.
    fn open_console_for_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session_any(cx) {
            self.open_console_for_session(&session, window, cx);
            return;
        }
        let selected = self.selected_row(cx);
        let Some(session) = selected
            .as_deref()
            .and_then(RowRef::parse)
            .and_then(|row| self.catalog().and_then(|data| row.saved_session(data)))
            .and_then(|id| self.session(id))
            .cloned()
        else {
            return;
        };
        self.open_console_for_session(&session, window, cx);
    }

    /// Send a break to the active pane's remote line, when its session can.
    /// The canonical break command: transports without a break line (SSH,
    /// the local shell) ignore it (`docs/11` M2-T7).
    fn send_break(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.active_pane_id(cx) else {
            return;
        };
        if !self.pane_can_break(pane) {
            return;
        }
        if let Some(tab) = self.tabs.iter().find(|tab| tab.id == pane) {
            let _ = tab.input.send(TabCommand::Break);
        }
    }

    /// Whether the pane's session can assert a break: a physical serial port,
    /// Telnet (IAC BRK), or a Telnet console (`docs/11` M2-T7). The SSH break
    /// request needs RFC 4335, which russh lacks (`docs/01` Targets), so SSH
    /// sessions do not offer it.
    fn pane_can_break(&self, pane: u64) -> bool {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == pane) else {
            return false;
        };
        match &tab.target {
            ConnectTarget::Serial { .. }
            | ConnectTarget::Telnet { .. }
            | ConnectTarget::Console {
                transport: ConsoleTransport::Telnet,
                ..
            } => true,
            ConnectTarget::Saved { id, .. } => self.session(id).is_some_and(|session| {
                matches!(
                    session.protocol,
                    nsn_core::SessionProtocol::Telnet | nsn_core::SessionProtocol::Serial
                )
            }),
            _ => false,
        }
    }

    fn open_folder_dialog(&mut self, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let selected = self.selected_row(cx);
        let editing = if edit {
            match selected.as_deref().and_then(RowRef::parse) {
                Some(RowRef::Folder(id)) => self.folder(id).cloned(),
                _ => return,
            }
        } else {
            None
        };
        let parent = self.context_folder(cx);
        let (Some(data), Some(sessions)) = (self.catalog().cloned(), &self.sessions) else {
            return;
        };
        let (source, theme) = (Rc::clone(&sessions.source), self.theme);
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            FolderDialog::new(
                editing.as_ref(),
                parent.as_deref(),
                &data,
                source,
                theme,
                window,
                dialog_cx,
            )
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Folder(dialog), subscription, window, cx);
    }

    fn open_profile_dialog(&mut self, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let selected = self.selected_row(cx);
        let editing = if edit {
            match selected.as_deref().and_then(RowRef::parse) {
                Some(RowRef::Profile(id)) => self.profile(id).cloned(),
                _ => return,
            }
        } else {
            None
        };
        let Some(sessions) = &self.sessions else {
            return;
        };
        let settings = self.current.clone();
        let catalog = sessions.data.clone();
        let (source, theme) = (Rc::clone(&sessions.source), self.theme);
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            ProfileDialog::new(
                editing.as_ref(),
                &catalog,
                &settings,
                source,
                theme,
                window,
                dialog_cx,
            )
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Profile(dialog), subscription, window, cx);
    }

    /// A form needs the vault: show the vault modal over it, and bring the form
    /// back when that modal ends.
    fn park_for_vault(
        &mut self,
        kind: VaultDialogKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.dialog.take() else {
            return;
        };
        self.parked = Some(active);
        self.open_vault_dialog(kind, window, cx);
        if self.dialog.is_none() {
            // The vault modal could not open; the form stays and shows its message.
            self.dialog = self.parked.take();
        }
    }

    /// The open Quick connect dialog, for tests and tools.
    #[must_use]
    pub fn quick_connect_dialog(&self) -> Option<Entity<QuickConnectDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::QuickConnect(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open command palette, for tests and tools.
    #[must_use]
    pub fn palette_dialog(&self) -> Option<Entity<PaletteDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Palette(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open New or Edit session dialog.
    #[must_use]
    pub fn session_dialog(&self) -> Option<Entity<SessionDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Session(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open New or Edit folder dialog.
    #[must_use]
    pub fn folder_dialog(&self) -> Option<Entity<FolderDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Folder(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open New or Edit credential profile dialog.
    #[must_use]
    pub fn profile_dialog(&self) -> Option<Entity<ProfileDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Profile(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open Save as session dialog, which asks for a session name.
    #[must_use]
    pub fn save_session_dialog(&self) -> Option<Entity<SaveSessionDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::SaveSession(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open Save Layout dialog, which asks for a layout name (`docs/11` M2-T14).
    #[must_use]
    pub fn layout_name_dialog(&self) -> Option<Entity<LayoutNameDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::LayoutName(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open Start Session Log dialog (`docs/11` M2-T11).
    #[must_use]
    pub fn session_log_dialog(&self) -> Option<Entity<SessionLogDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::SessionLog(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The keyboard focus of the sidebar's resize handle, for tests and tools.
    #[must_use]
    pub fn resize_focus(&self) -> FocusHandle {
        self.resize_focus.clone()
    }

    /// The open Delete confirmation.
    #[must_use]
    pub fn delete_dialog(&self) -> Option<Entity<DeleteDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Delete(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    fn terminal(&self, id: u64) -> Option<Entity<TerminalView>> {
        self.tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.terminal.clone())
    }

    fn on_tab_strip_event(
        &mut self,
        event: &TabStripEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            TabStripEvent::Selected(_) => {
                self.note = None;
                self.mapped_hint = None;
                self.focus_active_terminal(window, cx);
                self.refresh_actions(window, cx);
                cx.emit(ShellEvent::LayoutChanged);
                cx.notify();
            }
            TabStripEvent::Closed(id) if self.is_files_tab(id) => {
                self.close_files_tab(id, window, cx);
            }
            TabStripEvent::Closed(id) if self.is_topology_tab(id) => {
                self.close_topology_tab(id, window, cx);
            }
            TabStripEvent::Closed(id) => {
                let Some(position) = self.groups.iter().position(|group| group.id == id) else {
                    return;
                };
                let group = self.groups.remove(position);
                self.remember_closed(&group, cx);
                let mut had_focus = false;
                for pane in &group.panes {
                    self.drop_prompts_of(*pane, window, cx);
                    had_focus |= self.pane_owns_focus(*pane, window, cx);
                }
                self.tabs.retain(|tab| !group.panes.contains(&tab.id));
                self.sync_titles(cx);
                self.sync_sidebar_states(cx);
                if had_focus {
                    self.focus_active_terminal_unchecked(window, cx);
                }
                self.refresh_actions(window, cx);
                cx.emit(ShellEvent::LayoutChanged);
                cx.notify();
            }
            TabStripEvent::Moved { .. } => self.on_group_moved(cx),
            TabStripEvent::ContextMenu { position, .. } => {
                self.open_tab_menu(position, window, cx);
            }
            TabStripEvent::NewTab => self.perform(ChromeAction::NewTab, window, cx),
            TabStripEvent::LastTabClosed => {
                cx.emit(ShellEvent::WindowCloseRequested);
                window.remove_window();
            }
        }
    }

    fn on_terminal_event(
        &mut self,
        id: u64,
        event: &TerminalViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.input.clone())
        else {
            return;
        };
        let command = match event {
            TerminalViewEvent::Input(bytes) => {
                self.echo_locally(id, bytes, cx);
                self.on_typed(id, bytes, window, cx);
                None
            }
            TerminalViewEvent::MappedKey(key) => {
                self.fire_mapped_key(id, key, window, cx);
                None
            }
            TerminalViewEvent::Resized {
                columns,
                lines,
                cell_width,
                cell_height,
            } => {
                // The status line shows the grid's size.
                cx.notify();
                Some(TabCommand::Resize(WindowSize {
                    num_lines: u16::try_from(*lines).unwrap_or(u16::MAX),
                    num_cols: u16::try_from(*columns).unwrap_or(u16::MAX),
                    cell_width: *cell_width,
                    cell_height: *cell_height,
                }))
            }
            TerminalViewEvent::ContextMenu {
                position,
                link,
                token,
            } => {
                self.note_pane_focused(id, window, cx);
                self.open_terminal_menu(*position, link.clone(), token.as_ref(), id, window, cx);
                None
            }
            TerminalViewEvent::TokenHover(target) => {
                self.token_hover(id, target, window, cx);
                None
            }
            TerminalViewEvent::TokenLeft => {
                self.token_left(window, cx);
                None
            }
            TerminalViewEvent::TokenDismissed => {
                self.token_dismissed(window, cx);
                None
            }
            TerminalViewEvent::PasteRequested => {
                self.note_pane_focused(id, window, cx);
                Self::paste_clipboard(window, cx);
                None
            }
            TerminalViewEvent::Copied(text) => {
                self.record_clip(id, text.clone(), ClipOrigin::Selection, cx);
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                None
            }
            TerminalViewEvent::SelectionChanged => {
                self.refresh_actions(window, cx);
                None
            }
            TerminalViewEvent::Zoomed => {
                // The saved layout keeps each pane's zoom.
                self.refresh_actions(window, cx);
                cx.emit(ShellEvent::LayoutChanged);
                None
            }
        };
        if let Some(command) = command {
            let _ = input.send(command);
        }
    }

    /// Show what was typed in the pane's own terminal as well, when its session
    /// or profile turns local echo on. A program that has the whole screen
    /// (an editor) draws for itself, so nothing is echoed into it.
    fn echo_locally(&self, id: u64, typed: &[u8], cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        // A direct serial target echoes by default (a console has no local
        // terminal echo of its own); a saved session follows its own switch,
        // which covers SSH and serial alike.
        let echo_on = match &tab.target {
            ConnectTarget::Serial { .. } => true,
            ConnectTarget::Saved { id, .. } => {
                let Some(session) = self.session(id) else {
                    return;
                };
                let profile = session
                    .credential_profile_id
                    .as_deref()
                    .and_then(|profile| self.profile(profile));
                crate::session_settings::local_echo(session, profile)
            }
            _ => return,
        };
        if !echo_on {
            return;
        }
        let model = tab.terminal.read(cx).model();
        let echo = {
            let mut model = model.lock();
            if model.mode().contains(nsn_term::TermMode::ALT_SCREEN) {
                return;
            }
            let echo = local_echo_bytes(typed);
            model.feed(&echo);
            echo
        };
        if !echo.is_empty() {
            tab.terminal.update(cx, TerminalView::notify_damage);
        }
    }

    /// Run `update` on the active pane's terminal, then bring the menus in line
    /// with what the change allows (a zoom limit, an empty scrollback).
    fn update_terminal(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut TerminalView, &mut Context<TerminalView>),
    ) {
        if let Some(terminal) = self.active_terminal(cx) {
            terminal.update(cx, update);
            cx.notify();
        }
    }

    /// Open the terminal's context menu at `position`: Copy, Paste, Select All,
    /// Find, the link actions when the click was over a link, the scrollback
    /// commands and the splits, then, when the window has snippets, the Snippets
    /// submenu. Each item is the shared action, so it reads
    /// and works as it does in the menu bar.
    fn open_terminal_menu(
        &mut self,
        position: Point<Pixels>,
        link: Option<Link>,
        token: Option<&TokenTarget>,
        pane: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_link = link;
        window.prevent_default();
        let state = self.tab_menu_state(EditTarget::Terminal, window, cx);
        let links = [ChromeAction::CopyLink, ChromeAction::OpenLink];
        let sections: Vec<&[ChromeAction]> = if self.context_link.is_some() {
            vec![
                &TERMINAL_MENU[0],
                &links,
                &TERMINAL_MENU[1],
                &TERMINAL_MENU[2],
                &TERMINAL_MENU[3],
            ]
        } else {
            TERMINAL_MENU.to_vec()
        };
        let mut items = token.map_or_else(Vec::new, |target| {
            let mut items = self.token_context_items(pane, target, cx);
            items.push(ContextMenuItem::separator());
            items
        });
        items.extend(context_items(&sections, &state, self.skin));
        let snippets = self.snippet_context_items(cx);
        if !snippets.is_empty() {
            items.push(ContextMenuItem::separator());
            items.extend(snippets);
        }
        self.context_target = Some(EditTarget::Terminal);
        self.context_menu.update(cx, |menu, cx| {
            menu.open(
                "Terminal",
                items,
                MenuPlacement::Pointer(position),
                window,
                cx,
            );
        });
        self.refresh_actions(window, cx);
    }

    /// Forget the link a context menu was opened over, once its item has run.
    fn forget_context_link(&mut self, cx: &mut Context<Self>) {
        if self.context_link.take().is_some() {
            cx.notify();
        }
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_pane_id(cx) else {
            return;
        };
        let selection = self
            .terminal(active)
            .and_then(|terminal| terminal.read(cx).copy_selection());
        if let Some(selection) = selection.filter(|text| !text.is_empty()) {
            self.record_clip(active, selection.clone(), ClipOrigin::Selection, cx);
            cx.write_to_clipboard(ClipboardItem::new_string(selection));
        }
    }

    /// Hand text copied from tab `tab_id` to the clipboard history, if there is one.
    fn record_clip(&self, tab_id: u64, text: String, origin: ClipOrigin, cx: &App) {
        let Some(history) = &self.clip_history else {
            return;
        };
        if !self.current.flag(setting_keys::CLIPS_RECORD) {
            return;
        }
        let tab = self
            .tabs
            .iter()
            .find(|tab| tab.id == tab_id)
            .map_or_else(String::new, |tab| tab.title.to_string());
        history.read(cx).record(ClipCopy {
            content: text,
            origin,
            tab,
        });
    }

    /// Insert a history entry into the active tab through the paste path, so a
    /// multi-line entry still opens Paste review.
    pub(crate) fn insert_history_text(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste_text(text, window, cx);
        if !self.paste_modal.read(cx).is_open() {
            self.focus_active_terminal_unchecked(window, cx);
        }
    }

    fn paste_clipboard(window: &Window, cx: &mut Context<Self>) {
        let clipboard = cx.read_from_clipboard_async();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Some(item)) = clipboard.await
                && let Some(text) = item.text()
            {
                let _ = this.update_in(cx, |shell, window, cx| {
                    shell.paste_text(text, window, cx);
                });
            }
        })
        .detach();
    }

    /// Paste text into the active tab. A single line goes straight through the
    /// model's paste encoding. Text with a line break opens the paste review,
    /// on the Raw preset.
    fn paste_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_pane_id(cx) else {
            return;
        };
        if text.is_empty() || self.paste_modal.read(cx).is_open() || self.dialog.is_some() {
            return;
        }
        if !paste_needs_review(&text) {
            self.send_paste(active, &text, cx);
            return;
        }
        self.open_paste_review(active, text, window, cx);
    }

    /// Paste `text` into `tab_id`, and into the panes multi-send adds to it.
    fn send_paste(&self, tab_id: u64, text: &str, cx: &App) {
        self.write_paste(tab_id, text, cx);
        self.mirror_paste(tab_id, text, cx);
    }

    /// Paste `text` into `tab_id` alone, as its terminal encodes a paste.
    fn write_paste(&self, tab_id: u64, text: &str, cx: &App) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let model = tab.terminal.read(cx).model();
        let encoded = model.lock().encode_paste(text);
        let _ = tab.input.send(TabCommand::Write(encoded.into_bytes()));
    }

    fn on_paste_modal_event(
        &mut self,
        event: ModalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let review = self.paste_review.borrow_mut().take();
        if let (ModalEvent::Confirmed, Some(review)) = (event, review) {
            self.send_paste(review.tab, &review.cleaned(), cx);
        }
        self.pump_prompts(window, cx);
        cx.notify();
    }

    /// The paste the review modal is showing, if it is open.
    #[must_use]
    pub fn paste_review(&self) -> Option<PasteReview> {
        self.paste_review.borrow().clone()
    }

    /// The paste-review modal entity.
    #[must_use]
    pub fn paste_modal(&self) -> Entity<Modal> {
        self.paste_modal.clone()
    }

    /// The preset picker of the paste review.
    #[must_use]
    pub fn paste_picker(&self) -> Entity<Picker> {
        self.paste_picker.clone()
    }

    /// The find bar of the active tab, if a tab remains.
    #[must_use]
    pub fn active_find_bar(&self, cx: &App) -> Option<Entity<FindBar>> {
        let active = self.active_pane_id(cx);
        self.tabs
            .iter()
            .find(|tab| Some(tab.id) == active)
            .map(|tab| tab.find.clone())
    }

    /// One chrome action as a shared [`Button`].
    fn action_button(
        &self,
        action: ChromeAction,
        icon: IconName,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("chrome-action-{}", action.label()));
        let button = if look.label {
            Button::icon_label(id, icon, action.label(), self.theme)
        } else {
            Button::icon(id, icon, action.label(), self.theme)
        };
        let focus = self.action_focus.get(&action).cloned();
        let mut button = button
            .variant(look.variant)
            .on_chrome(look.on_chrome)
            .shortcut(
                self.menu_state
                    .chord(action, self.skin)
                    .map(|chord| chord.display),
            )
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.perform(action, window, cx);
            }));
        if let Some(height) = look.height {
            button = button.height(px(f32::from(height)));
        }
        if let Some(focus) = &focus {
            button = button.focus(focus);
        }
        button.into_any_element()
    }

    /// The Hide sidebar button, or the Show sidebar button while it is
    /// hidden: the same control in the same place on every skin. While the
    /// sidebar auto-hides, the pointer on the Show button shows it.
    fn sidebar_toggle(&self, shown: bool, on_chrome: bool, cx: &mut Context<Self>) -> AnyElement {
        let (id, label) = if shown {
            ("hide-sidebar", "Hide sidebar")
        } else {
            ("show-sidebar", "Show sidebar")
        };
        let button = Button::icon(id, IconName::Sidebar, label, self.theme)
            .variant(ButtonVariant::Quiet)
            .on_chrome(on_chrome)
            .height(px(f32::from(self.theme.size.button)))
            .shortcut(
                self.menu_state
                    .chord(ChromeAction::ToggleSidebar, self.skin)
                    .map(|chord| chord.display),
            )
            .on_click(cx.listener(|this, _event, window, cx| {
                this.perform(ChromeAction::ToggleSidebar, window, cx);
            }));
        // The GNOME header starts a window move on a press; the button is not
        // part of the drag area.
        let held = div()
            .id(if shown {
                "hide-sidebar-hold"
            } else {
                "show-sidebar-hover"
            })
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_event, _window, cx| {
                cx.stop_propagation();
            })
            .child(button);
        if shown {
            return held.into_any_element();
        }
        held.on_hover(cx.listener(|this, hovered, window, cx| {
            this.peek_on_hover(*hovered, window, cx);
        }))
        .into_any_element()
    }

    /// A caption button of the Windows title bar, for the system's own
    /// minimize, maximize and close behaviour.
    fn windows_control(
        &self,
        action: ChromeAction,
        area: WindowControlArea,
        icon: IconName,
    ) -> AnyElement {
        Button::icon(
            SharedString::from(format!("windows-caption-{}", action.label())),
            icon,
            action.label(),
            self.theme,
        )
        .variant(ButtonVariant::Quiet)
        .on_chrome(true)
        .height(px(f32::from(self.theme.size.header)))
        .hook(move |element| element.window_control_area(area))
        .into_any_element()
    }

    fn gnome_control(&self, button: WindowButton, cx: &mut Context<Self>) -> AnyElement {
        let (action, icon) = match button {
            WindowButton::Minimize => (ChromeAction::Minimize, IconName::Minimize),
            WindowButton::Maximize => (ChromeAction::Maximize, IconName::Maximize),
            WindowButton::Close => (ChromeAction::CloseWindow, IconName::Close),
        };
        self.action_button(
            action,
            icon,
            Look::icon(ButtonVariant::Capsule).height(self.theme.spacing.space_4 + 8),
            cx,
        )
    }

    /// The status line's text: what the active tab is doing, after any note about
    /// something the user just did (a vault unlocked, a vault locked).
    #[must_use]
    pub fn status_text(&self, cx: &App) -> SharedString {
        let connection = self.tab_strip.read(cx).active_tab().map_or_else(
            || SharedString::new_static("No tab"),
            |tab| {
                tab.detail.as_ref().map_or_else(
                    || SharedString::new_static(tab.state.label()),
                    |detail| SharedString::from(format!("{} · {}", tab.state.label(), detail)),
                )
            },
        );
        // A document has no connection to report.
        let shows_connection =
            self.status_shows_connection() && self.active_topology_view(cx).is_none();
        let mut tab = match (self.status_session_name(cx), shows_connection) {
            (Some(name), true) => SharedString::from(format!("{name} · {connection}")),
            (Some(name), false) => name,
            (None, true) => connection,
            (None, false) => SharedString::default(),
        };
        // A recording that is on shows in the status capsule, before the state.
        if self
            .active_pane_id(cx)
            .is_some_and(|pane| self.recording_in(pane).is_some())
        {
            tab = SharedString::from(format!("Recording · {tab}"));
        }
        let tab = match &self.mapped_hint {
            Some(hint) => SharedString::from(format!("{hint} · {tab}")),
            None => tab,
        };
        let status = match &self.note {
            Some(note) => SharedString::from(format!("{note} · {tab}")),
            None => tab,
        };
        // Just before the idle lock, the status line says so.
        let unlocked = self.vault_info().is_some_and(|info| info.state.unlocked);
        match crate::idle::countdown(cx).filter(|_| unlocked) {
            Some(seconds) => SharedString::from(format!(
                "Vault locks in {seconds} s unless you type or click · {status}"
            )),
            None => status,
        }
    }

    /// The buttons under the active tab when its session has ended: Reconnect, and
    /// Unlock Vault when the failure says the vault must be unlocked first.
    #[must_use]
    pub fn banner_actions(&self, cx: &App) -> Vec<ChromeAction> {
        let Some(tab) = self.tab_strip.read(cx).active_tab() else {
            return Vec::new();
        };
        // A Files tab shows its own banner, with its own Reconnect.
        if self.is_view_tab(tab.id) {
            return Vec::new();
        }
        if !matches!(
            tab.state,
            TabConnectionState::Closed
                | TabConnectionState::Failed
                | TabConnectionState::Reconnecting
        ) {
            return Vec::new();
        }
        let available = self.available_actions(cx);
        let wants_unlock = self
            .active_pane_id(cx)
            .and_then(|id| self.tabs.iter().find(|candidate| candidate.id == id))
            .and_then(|candidate| candidate.failure.as_ref())
            .is_some_and(|failure| failure.next == Some(NextAction::UnlockVault));
        let reconnecting = tab.state == TabConnectionState::Reconnecting;
        [
            Some(ChromeAction::Reconnect),
            reconnecting.then_some(ChromeAction::CancelReconnect),
            reconnecting.then_some(ChromeAction::DisableAutoReconnect),
            wants_unlock.then_some(ChromeAction::UnlockVault),
        ]
        .into_iter()
        .flatten()
        .filter(|action| available.contains(*action))
        .collect()
    }

    /// The message of the banner under the active tab, when it shows one: a
    /// session that ended, failed, or waits to reconnect.
    #[must_use]
    pub fn banner_text(&self, cx: &App) -> Option<SharedString> {
        let tab = self.tab_strip.read(cx).active_tab()?;
        if self.is_view_tab(tab.id)
            || !matches!(
                tab.state,
                TabConnectionState::Closed
                    | TabConnectionState::Failed
                    | TabConnectionState::Reconnecting
            )
        {
            return None;
        }
        Some(
            self.active_pane_id(cx)
                .and_then(|pane| self.reconnect_message(pane))
                .or_else(|| tab.detail.clone())
                .unwrap_or_else(|| SharedString::new_static(tab.state.label())),
        )
    }

    /// The message under a closed or failed tab, with the buttons its next action allows.
    fn tab_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.tab_strip.read(cx).active_tab()?.clone();
        if self.is_view_tab(tab.id) {
            return None;
        }
        if !matches!(
            tab.state,
            TabConnectionState::Closed
                | TabConnectionState::Failed
                | TabConnectionState::Reconnecting
        ) {
            return None;
        }
        let offered = self.banner_actions(cx);
        let message = self.banner_text(cx)?;
        let spacing = self.theme.spacing;
        let look = Look::labelled(ButtonVariant::Secondary);
        // The message keeps its natural width; the buttons wrap below it when
        // the bar is too narrow for both.
        let buttons = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(f32::from(spacing.space_2)))
            .ml_auto()
            .when(offered.contains(&ChromeAction::Reconnect), |row| {
                row.child(self.action_button(
                    ChromeAction::Reconnect,
                    IconName::Reconnect,
                    look,
                    cx,
                ))
            })
            .when(offered.contains(&ChromeAction::CancelReconnect), |row| {
                row.child(self.action_button(
                    ChromeAction::CancelReconnect,
                    IconName::Close,
                    look,
                    cx,
                ))
            })
            .when(
                offered.contains(&ChromeAction::DisableAutoReconnect),
                |row| {
                    row.child(self.action_button(
                        ChromeAction::DisableAutoReconnect,
                        IconName::Close,
                        look,
                        cx,
                    ))
                },
            )
            .when(offered.contains(&ChromeAction::UnlockVault), |row| {
                row.child(self.action_button(ChromeAction::UnlockVault, IconName::Unlock, look, cx))
            });
        let status = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(spacing.space_2)))
            .min_w_0()
            .max_w_full()
            .child(Icon::token(
                tab.state.icon(),
                icon_size(self.theme.typography.body),
                tab.state.color(&self.theme),
            ))
            .child(text(
                if tab.state == TabConnectionState::Failed {
                    TextRole::Danger
                } else {
                    TextRole::Body
                },
                self.theme,
                message,
            ));
        Some(
            surface(Surface::Banner, self.theme)
                .id("tab-banner")
                .role(Role::Group)
                .aria_label("Session ended")
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(f32::from(spacing.space_1)))
                .gap_x(px(f32::from(spacing.space_2)))
                .flex_none()
                .px(px(f32::from(spacing.space_3)))
                .py(px(f32::from(spacing.space_1)))
                .child(status)
                .child(buttons)
                .into_any_element(),
        )
    }

    /// The status line of Windows and GNOME: a bar along the bottom.
    fn status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.status_text(cx);
        let palette = self.status_palette_button(cx);
        let settings_button = self.status_settings_button(cx);
        let hints = self.status_hints();
        let fwd_dots = self.status_forward_dots(cx);
        let tunnels_button = self.status_tunnels_button(cx);
        let files_button = self.status_files_button(cx);
        let unlock_button = self.status_unlock_button(cx);
        let vault_button = self.status_vault_button(cx);
        let ai_chip = self.status_ai_chip(cx);
        let size = self
            .active_terminal(cx)
            .map(|terminal| terminal.read(cx).grid_size());
        surface(Surface::Bar { top: true }, self.theme)
            .id("status-line")
            .role(Role::Status)
            .aria_label(status.clone())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(self.theme.spacing.space_4)))
            .h(px(f32::from(self.theme.size.button.saturating_sub(4))))
            .flex_none()
            .px(px(f32::from(self.theme.spacing.space_3)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text(TextRole::Caption, self.theme, status)),
            )
            .children(hints)
            .children(fwd_dots)
            .children(tunnels_button)
            .children(files_button)
            .children(unlock_button)
            .children(ai_chip)
            .children(vault_button)
            .children(size.map(|size| {
                text(
                    TextRole::Caption,
                    self.theme,
                    format!("{} \u{d7} {}", size.columns, size.lines),
                )
            }))
            .children(settings_button)
            .children(palette)
            .into_any_element()
    }

    /// Active per-session forward dots (`fwd`) shown in the status line with tooltips.
    fn status_forward_dots(&self, cx: &App) -> Vec<AnyElement> {
        let Some(pane_id) = self.active_pane_id(cx) else {
            return Vec::new();
        };
        let Some(pane) = self.tabs.iter().find(|tab| tab.id == pane_id) else {
            return Vec::new();
        };
        let forwards = pane.stats.as_ref().map_or_default(|stats| stats.forwards());
        forwards
            .into_iter()
            .enumerate()
            .map(|(index, fwd)| {
                let tooltip = format!("Port forward {}: {}", fwd.name, fwd.spec);
                Badge::new(
                    SharedString::from(format!("status-fwd-{index}")),
                    IconName::Ok,
                    tooltip,
                    Tone::Success,
                    self.theme,
                )
                .label("fwd")
                .into_any_element()
            })
            .collect()
    }

    /// The status line's **Tunnels** popover button, shown only while at least
    /// one tunnel exists (`docs/11` M2-T9).
    fn status_tunnels_button(&self, cx: &App) -> Option<AnyElement> {
        let (_, view) = self.tunnels.as_ref()?;
        view.read(cx)
            .button_summary()
            .map(|_| view.clone().into_any_element())
    }

    /// The status line's button for the command palette, when the window has one.
    fn status_palette_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.actions.contains(ChromeAction::CommandPalette)
            && self.current.flag(setting_keys::PALETTE_BUTTON))
        .then(|| {
            Button::icon(
                "status-command-palette",
                IconName::Command,
                "Open command palette",
                self.theme,
            )
            .variant(ButtonVariant::Quiet)
            .height(px(f32::from(self.theme.size.button.saturating_sub(8))))
            .shortcut(
                self.menu_state
                    .chord(ChromeAction::CommandPalette, self.skin)
                    .map(|chord| chord.display),
            )
            .on_click(cx.listener(|this, _event, window, cx| {
                this.perform(ChromeAction::CommandPalette, window, cx);
            }))
            .into_any_element()
        })
    }

    /// The macOS status line: a capsule at the bottom right.
    fn status_capsule(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.status_text(cx);
        let palette = self.status_palette_button(cx);
        let settings_button = self.status_settings_button(cx);
        let hints = self.status_hints();
        let fwd_dots = self.status_forward_dots(cx);
        let tunnels_button = self.status_tunnels_button(cx);
        let files_button = self.status_files_button(cx);
        let unlock_button = self.status_unlock_button(cx);
        let vault_button = self.status_vault_button(cx);
        let ai_chip = self.status_ai_chip(cx);
        let size = self
            .active_terminal(cx)
            .map(|terminal| terminal.read(cx).grid_size());
        surface(Surface::Capsule, self.theme)
            .id("status-line")
            .role(Role::Status)
            .aria_label(status.clone())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_status_menu(event.position, window, cx);
                }),
            )
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(self.theme.spacing.space_3)))
            .h(px(f32::from(self.theme.size.button)))
            .max_w_full()
            .min_w_0()
            .px(px(f32::from(self.theme.spacing.space_3)))
            .children(hints)
            .children(fwd_dots)
            .children(tunnels_button)
            .children(files_button)
            .children(unlock_button)
            .children(ai_chip)
            .children(vault_button)
            .children(size.map(|size| {
                text(
                    TextRole::Caption,
                    self.theme,
                    format!("{} \u{d7} {}", size.columns, size.lines),
                )
            }))
            .child(text(TextRole::Caption, self.theme, status))
            .children(settings_button)
            .children(palette)
            .into_any_element()
    }

    fn terminal_content(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(view) = self.active_topology_view(cx) {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .size_full()
                .child(view)
                .into_any_element();
        }
        if let Some(view) = self.active_files_view(cx) {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .size_full()
                .child(view)
                .into_any_element();
        }
        let Some(group) = self
            .tab_strip
            .read(cx)
            .active_id()
            .and_then(|active| self.groups.iter().find(|group| group.id == active))
        else {
            return gpui::Empty.into_any_element();
        };
        let multi = group.panes.len() > 1;
        let rows = group
            .layout
            .rows()
            .iter()
            .map(|row| {
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .children(
                        row.iter()
                            .map(|slot| self.pane_cell(group, *slot, multi, cx))
                            .collect::<Vec<_>>(),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let zone = self.drop_indicator(group, cx);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .size_full()
            .children(rows)
            .children(zone)
            .into_any_element()
    }

    /// One pane: its find bar and terminal, and while the tab is split a frame
    /// around it. The strip under the tab (Reconnect and the rest) belongs to
    /// the focused pane.
    fn pane_cell(
        &self,
        group: &TabGroup,
        slot: usize,
        multi: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = group
            .panes
            .get(slot)
            .and_then(|pane| self.tabs.iter().find(|tab| tab.id == *pane))
        else {
            return gpui::Empty.into_any_element();
        };
        let cell = if multi {
            surface(Surface::PaneFrame, self.theme)
        } else {
            div()
        };
        let pane = tab.id;
        let header = multi.then(|| self.pane_header(group, slot, tab, cx));
        let playback = tab.playback.is_some();
        let cell = cell
            .id(("pane", pane))
            .debug_selector(move || format!("pane-{pane}"));
        Self::droppable_pane(cell, pane, cx)
            .when(multi, |cell| {
                cell.role(Role::Group).aria_label(format!(
                    "Pane {} of {}, {}",
                    slot + 1,
                    group.panes.len(),
                    tab.state.label()
                ))
            })
            .when(playback, |cell| {
                cell.on_key_down(cx.listener(move |this, event, window, cx| {
                    this.playback_key(pane, event, window, cx);
                }))
            })
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .children(header)
            .child(if playback {
                self.playback_bar(tab, cx)
            } else {
                tab.find.clone().into_any_element()
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(tab.terminal.clone())
                    .children(badge_row(self.theme, self.badges_of(pane))),
            )
            .into_any_element()
    }

    /// The Session details, Host key and Split controls that work now (a document
    /// tab has no Split), for the
    /// skin's chrome to place.
    fn pane_controls(&self, cx: &App) -> Vec<AnyElement> {
        let shown = &self.shown_actions;
        let mut controls = Vec::new();
        if shown.contains(ChromeAction::ShowSessionDetails) {
            controls.push(self.details.popover().into_any_element());
        }
        if shown.contains(ChromeAction::ShowHostKey) {
            controls.push(self.host_key_popover.popover().into_any_element());
        }
        if self.has_split_menu() && self.active_topology_view(cx).is_none() {
            controls.push(self.split_menu.clone().into_any_element());
        }
        controls
    }

    /// Whether any entry of the Split menu works.
    fn has_split_menu(&self) -> bool {
        SPLIT_MENU
            .iter()
            .any(|action| self.shown_actions.contains(*action))
    }

    /// The header's title and subtitle for the active tab (the macOS header, the
    /// Windows command row, the GNOME header bar): the tab's name over the
    /// protocol, the host and, for SSH, the user; and the state while the
    /// session is not connected.
    #[must_use]
    pub fn heading(&self, cx: &App) -> (SharedString, SharedString) {
        let title = self.tab_strip.read(cx).active_tab().map_or_else(
            || SharedString::new_static("NetStacks"),
            |tab| tab.title.clone(),
        );
        (title, self.active_subtitle(cx))
    }

    /// The whole text of the heading when it is cut short: a topology's file path.
    fn heading_tooltip(&self, cx: &App) -> Option<SharedString> {
        let view = self.active_topology_view(cx)?;
        let path = self.topology_path(view.read(cx).location()?)?;
        Some(SharedString::from(path.display().to_string()))
    }

    /// Below the breakpoint the window is narrow: the sidebar collapses by
    /// itself and actions overflow sooner (`docs/06` §8).
    fn is_narrow(&self) -> bool {
        self.viewport.width < px(f32::from(self.theme.layout.sidebar_breakpoint))
    }

    /// Put the macOS traffic lights in the sidebar's header, or at the left of
    /// the content header while the sidebar is hidden (`docs/06` §4.1).
    fn place_traffic_lights(&mut self, sidebar_shown: bool, window: &Window) {
        let spacing = self.theme.spacing;
        let wanted = if sidebar_shown {
            // The sidebar's inset and padding, then its 52 px header's middle.
            point(
                px(f32::from(spacing.space_2 * 3 + 2)),
                px(f32::from(spacing.space_2 + self.theme.size.header / 2 - 7)),
            )
        } else {
            point(
                px(f32::from(spacing.space_4)),
                px(f32::from(
                    spacing.space_3 + self.theme.size.button / 2 + 5 - 7,
                )),
            )
        };
        if self.traffic_lights != Some(wanted) {
            self.traffic_lights = Some(wanted);
            #[cfg(target_os = "macos")]
            window.set_traffic_light_position(wanted);
            // Only macOS has traffic lights to move.
            #[cfg(not(target_os = "macos"))]
            let _ = window;
        }
    }

    /// Which of `actions` fit in `available` pixels next to `reserved` pixels
    /// of controls that always stay; the rest go to the "…" menu.
    fn fitting(
        &self,
        actions: &[(ChromeAction, IconName)],
        look: Look,
        available: f32,
    ) -> (Vec<(ChromeAction, IconName)>, bool) {
        let theme = self.theme;
        let gap = f32::from(theme.spacing.space_2);
        let width = |action: ChromeAction| {
            if look.label {
                // An icon, a label at about half an em a character, and the padding.
                let characters =
                    f32::from(u16::try_from(action.label().chars().count()).unwrap_or(u16::MAX));
                f32::from(theme.typography.body) * (0.5 * characters + 1.2)
                    + f32::from(theme.spacing.space_3 * 2)
                    + gap
            } else {
                f32::from(look.height.unwrap_or(theme.size.icon_button)) + gap
            }
        };
        let total = actions
            .iter()
            .map(|(action, _)| width(*action))
            .sum::<f32>();
        if total <= available {
            return (actions.to_vec(), false);
        }
        let more = f32::from(theme.size.icon_button) + gap;
        let mut used = more;
        let shown = actions
            .iter()
            .take_while(|(action, _)| {
                used += width(*action);
                used <= available
            })
            .copied()
            .collect();
        (shown, true)
    }

    /// The catalogue tree, or while the catalogue is empty a short empty state
    /// with the actions that fill it.
    fn sidebar_tree(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sidebar = self.sidebar()?;
        let content = if self.sidebar_has_rows(cx) {
            sidebar.into_any_element()
        } else {
            let mut empty = EmptyState::new(
                "sidebar-empty",
                "No saved sessions",
                "Save a session to find it here, or connect to a host once.",
                self.theme,
            );
            for (action, icon) in [
                (ChromeAction::NewSession, IconName::NewSession),
                (ChromeAction::QuickConnect, IconName::QuickConnect),
            ] {
                if self.shown_actions.contains(action) {
                    empty = empty.action(
                        Button::icon_label(
                            SharedString::from(format!("sidebar-empty-{}", action.label())),
                            icon,
                            action.label(),
                            self.theme,
                        )
                        .variant(ButtonVariant::Secondary)
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.perform(action, window, cx);
                            },
                        )),
                    );
                }
            }
            // The topology library is there to use before the first session is saved.
            if self.topologies.is_some() {
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(empty)
                    .child(div().flex_1().min_h_0().child(sidebar))
                    .into_any_element()
            } else {
                empty.into_any_element()
            }
        };
        Some(div().flex_1().min_h_0().child(content).into_any_element())
    }

    #[allow(clippy::too_many_lines)]
    fn render_macos(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let spacing = theme.spacing;
        let open = self.sidebar_open;
        let docked = self.sidebar_docked(cx);
        self.place_traffic_lights(docked, window);
        let inset = f32::from(spacing.space_2);
        let sidebar_span = inset * 2. + self.sidebar_px();
        // Where the content ends up, for what fits in the header; the content
        // itself follows the sidebar as it slides.
        let settled_left = if docked { sidebar_span } else { 0. };
        let content_left = if self.auto_hide() {
            0.
        } else {
            sidebar_span * open
        };
        // While the sidebar is hidden the traffic lights sit in the header's
        // left end; the header's content starts after them.
        let header_left = if docked {
            f32::from(spacing.space_4)
        } else {
            f32::from(spacing.space_4 + spacing.space_6 * 2 + spacing.space_4)
        };
        let (title, subtitle) = self.heading(cx);
        let tooltip = self.heading_tooltip(cx);
        let anchors = self.clip_history.iter().count()
            + self.snippets.iter().count()
            + self.pane_controls(cx).len()
            + usize::from(self.shows_menu_button());
        let circle = Look::icon(ButtonVariant::Capsule);
        // The title gives way to the tabs in a narrow window.
        let title_width = f32::from(if self.is_narrow() {
            theme.size.tab_max - spacing.space_6
        } else {
            theme.size.tab_max + spacing.space_5
        });
        let available = f32::from(self.viewport.width)
            - settled_left
            - header_left
            - f32::from(spacing.space_4)
            - title_width
            - f32::from(theme.size.tab_min + spacing.space_4)
            - f32::from(
                u16::try_from(anchors).unwrap_or(0) * (theme.size.icon_button + spacing.space_2),
            );
        let document = self.active_topology_view(cx).is_some();
        let wanted: Vec<(ChromeAction, IconName)> = if document {
            vec![
                (ChromeAction::RevealTopologies, IconName::Folder),
                (ChromeAction::CommandPalette, IconName::Command),
            ]
        } else {
            vec![
                (ChromeAction::NewTab, IconName::Plus),
                (ChromeAction::Find, IconName::Search),
                (ChromeAction::CommandPalette, IconName::Command),
            ]
        }
        .into_iter()
        .filter(|(action, _)| self.actions.contains(*action))
        .collect();
        let (actions, overflowed) = self.fitting(&wanted, circle, available);
        self.overflowed = dropped(&wanted, &actions);
        let background = self
            .active_terminal(cx)
            .map(|terminal| terminal.read(cx).background());
        let show_sidebar =
            (!docked && self.sessions.is_some()).then(|| self.sidebar_toggle(false, false, cx));
        let header = div()
            .id("macos-header")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(f32::from(spacing.space_3)))
            .mt(px(f32::from(spacing.space_3)))
            .h(px(f32::from(theme.size.capsule + 4)))
            .pl(px(header_left))
            .pr(px(f32::from(spacing.space_4)))
            .children(show_sidebar)
            .child(
                div()
                    .flex_none()
                    .max_w(px(title_width))
                    .min_w_0()
                    .child(title_block(theme, title, Some(subtitle), tooltip.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(f32::from(theme.size.tab_min + spacing.space_4)))
                    .h(px(f32::from(theme.size.capsule)))
                    .child(self.tab_strip.clone()),
            )
            .children(
                actions
                    .iter()
                    .map(|(action, icon)| self.action_button(*action, *icon, circle, cx))
                    .collect::<Vec<_>>(),
            )
            .children(self.clip_history.clone().filter(|_| !document))
            .children(self.snippets.clone().filter(|_| !document))
            .children(self.pane_controls(cx))
            .when(overflowed || self.shows_menu_button(), |header| {
                header.child(self.app_menu_button(cx))
            });
        let footer = div()
            .flex()
            .flex_row()
            .flex_none()
            .justify_end()
            .min_w_0()
            .px(px(f32::from(spacing.space_4)))
            .pb(px(f32::from(spacing.space_3)))
            .children(self.status_line_shown().then(|| self.status_capsule(cx)));
        let banner = self.tab_banner(cx);
        let content = surface(
            background.map_or(Surface::Content, Surface::Terminal),
            theme,
        )
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .left(px(content_left))
        .flex()
        .flex_col()
        .child(header)
        .child(self.terminal_content(cx))
        .children(banner)
        .child(footer);
        let sidebar = (open > 0.).then(|| {
            surface(
                Surface::FloatingSidebar {
                    solid: self.auto_hide(),
                },
                theme,
            )
            .id("sidebar-panel")
            .occlude()
            .on_hover(cx.listener(|this, hovered, window, cx| {
                this.sidebar_hover(*hovered, window, cx);
            }))
            .absolute()
            .left(px(inset - sidebar_span * (1. - open)))
            .top(px(inset))
            .bottom(px(inset))
            .w(px(self.sidebar_px()))
            .when(open < 1., |panel| panel.opacity(fade(open)))
            .child(self.sidebar_handle(cx))
            .flex()
            .flex_col()
            .px(px(f32::from(spacing.space_2 + 2)))
            .pb(px(f32::from(spacing.space_2 + 2)))
            .child(
                // The traffic lights are drawn by the system in this header's left end.
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .h(px(f32::from(theme.size.header)))
                    .px(px(f32::from(spacing.space_2)))
                    .child(self.sidebar_toggle(true, false, cx)),
            )
            .children(self.sidebar_tree(cx))
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(content)
            .children(sidebar)
            .children(self.hot_zone(f32::from(theme.size.header) + inset * 2., cx))
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)]
    fn render_windows(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let spacing = theme.spacing;
        let sidebar_shown = self.sidebar_shown(cx);
        let docked = self.sidebar_docked(cx);
        let toggle = self
            .sessions
            .is_some()
            .then(|| self.sidebar_toggle(sidebar_shown, true, cx));
        let titlebar = surface(Surface::Chrome, theme)
            .id("windows-titlebar")
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_row()
            .items_center()
            .h(px(f32::from(theme.size.header)))
            .flex_none()
            .child(
                div()
                    .flex_none()
                    .px(px(f32::from(spacing.space_3)))
                    .child(text(TextRole::Caption, theme, "NetStacks")),
            )
            .children(toggle)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.tab_strip.clone()),
            )
            .child(self.action_button(
                ChromeAction::NewTab,
                IconName::Plus,
                Look::icon(ButtonVariant::Quiet).on_chrome(),
                cx,
            ))
            .child(div().flex_none().w(px(f32::from(spacing.space_6))))
            .child(self.windows_control(
                ChromeAction::Minimize,
                WindowControlArea::Min,
                IconName::Minimize,
            ))
            .child(self.windows_control(
                ChromeAction::Maximize,
                WindowControlArea::Max,
                IconName::Maximize,
            ))
            .child(self.windows_control(
                ChromeAction::CloseWindow,
                WindowControlArea::Close,
                IconName::Close,
            ));
        let (title, subtitle) = self.heading(cx);
        let tooltip = self.heading_tooltip(cx);
        let content_width =
            f32::from(self.viewport.width) - if docked { self.sidebar_px() } else { 0. };
        let document = self.active_topology_view(cx).is_some();
        let mut commands = vec![
            (ChromeAction::NewTab, IconName::Plus),
            (ChromeAction::QuickConnect, IconName::QuickConnect),
            (ChromeAction::NewSession, IconName::NewSession),
            (ChromeAction::Copy, IconName::Copy),
            (ChromeAction::Paste, IconName::Paste),
            (ChromeAction::Find, IconName::Search),
            (ChromeAction::CommandPalette, IconName::Command),
            (ChromeAction::FullScreen, IconName::FullScreen),
        ];
        if document {
            commands = vec![
                (ChromeAction::RevealTopologies, IconName::Folder),
                (ChromeAction::CommandPalette, IconName::Command),
            ];
        }
        commands.retain(|(action, _)| self.actions.contains(*action));
        let anchors = self.clip_history.iter().count()
            + self.snippets.iter().count()
            + self.pane_controls(cx).len();
        // The title, the popover anchors (an icon and a short label) and the "…" menu.
        let reserved = f32::from(theme.size.tab_max - spacing.space_6)
            + f32::from(u16::try_from(anchors).unwrap_or(0) * theme.size.tab_min)
            + f32::from(theme.size.icon_button);
        let available = content_width - reserved - f32::from(spacing.space_4 * 2);
        let labelled = Look::labelled(ButtonVariant::Quiet);
        let (shown, _) = self.fitting(&commands, labelled, available);
        let (shown, look) = if shown.len() == commands.len() {
            (shown, labelled)
        } else {
            let icons = Look::icon(ButtonVariant::Quiet);
            (self.fitting(&commands, icons, available).0, icons)
        };
        self.overflowed = dropped(&commands, &shown);
        let command_row = div()
            .id("windows-command-row")
            .role(Role::Toolbar)
            .aria_label("Terminal commands")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(spacing.space_1)))
            .h(px(f32::from(theme.size.header + spacing.space_3)))
            .flex_none()
            .px(px(f32::from(spacing.space_4)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(f32::from(theme.size.tab_min)))
                    .child(title_block(theme, title, Some(subtitle), tooltip.clone())),
            )
            .children(
                shown
                    .iter()
                    .map(|(action, icon)| self.action_button(*action, *icon, look, cx))
                    .collect::<Vec<_>>(),
            )
            .children(self.clip_history.clone().filter(|_| !document))
            .children(self.snippets.clone().filter(|_| !document))
            .children(self.pane_controls(cx))
            // The "…" menu holds the whole menu tree, so an action that does not
            // fit in the row is always there.
            .child(self.app_menu_button(cx));
        let banner = self.tab_banner(cx);
        let content = surface(Surface::ContentCard, theme)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(command_row)
            .child(self.terminal_content(cx))
            .children(banner)
            .children(self.status_line_shown().then(|| self.status_bar(cx)));
        let open = self.sidebar_open;
        let navigation = (open > 0.).then(|| {
            let panel = if self.auto_hide() {
                surface(Surface::DockedSidebar { solid: true }, theme).occlude()
            } else {
                div()
            };
            let panel = panel
                .id("sidebar-panel")
                .on_hover(cx.listener(|this, hovered, window, cx| {
                    this.sidebar_hover(*hovered, window, cx);
                }))
                .flex()
                .flex_col()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-self.sidebar_px() * (1. - open)))
                .w(px(self.sidebar_px()))
                .when(open < 1., |panel| panel.opacity(fade(open)))
                .child(self.sidebar_handle(cx))
                .p(px(f32::from(spacing.space_2)))
                .gap(px(f32::from(spacing.space_2)))
                .children(self.sidebar_tree(cx));
            self.sidebar_slot(panel)
        });
        let (navigation, navigation_over) = if self.auto_hide() {
            (None, navigation)
        } else {
            (navigation, None)
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(titlebar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .relative()
                    .flex_row()
                    .children(navigation)
                    .child(content)
                    .children(navigation_over)
                    .children(self.hot_zone(0., cx)),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)]
    fn render_gnome(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // The GNOME header keeps all its controls; the hamburger holds the menus.
        self.overflowed.clear();
        let document = self.active_topology_view(cx).is_some();
        let theme = self.theme;
        let spacing = theme.spacing;
        let sidebar_shown = self.sidebar_shown(cx);
        let show_sidebar = (!sidebar_shown && self.sessions.is_some())
            .then(|| self.sidebar_toggle(false, false, cx));
        let hide_sidebar = sidebar_shown.then(|| self.sidebar_toggle(true, false, cx));
        let controls = cx.button_layout().unwrap_or(WindowButtonLayout {
            left: [None; 3],
            right: [None, None, Some(WindowButton::Close)],
        });
        let supported = window.window_controls();
        let shown_control = |button: &WindowButton| match button {
            WindowButton::Minimize => supported.minimize,
            WindowButton::Maximize => supported.maximize,
            WindowButton::Close => true,
        };
        let left_controls = controls
            .left
            .into_iter()
            .flatten()
            .filter(shown_control)
            .collect::<Vec<_>>();
        let right_controls = controls
            .right
            .into_iter()
            .flatten()
            .filter(shown_control)
            .collect::<Vec<_>>();
        let move_window = |header: gpui::Stateful<gpui::Div>| {
            header.on_mouse_down(
                MouseButton::Left,
                |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                },
            )
        };
        let header = move_window(surface(Surface::HeaderBar, theme).id("gnome-header"))
            .debug_selector(|| "gnome-header".to_owned())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(spacing.space_1)))
            .h(px(f32::from(theme.size.header)))
            .flex_none()
            .px(px(f32::from(spacing.space_1)))
            .children(
                left_controls
                    .into_iter()
                    .map(|button| self.gnome_control(button, cx))
                    .collect::<Vec<_>>(),
            )
            .children(show_sidebar)
            // The tabs sit in the header bar itself (owner, 2026-12-12), so the
            // terminal gets the row a separate tab bar took; the active tab
            // names the window. Space the tabs leave still moves the window.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(self.tab_strip.clone()),
            )
            .children(
                (document && self.actions.contains(ChromeAction::RevealTopologies)).then(|| {
                    self.action_button(
                        ChromeAction::RevealTopologies,
                        IconName::Folder,
                        Look::icon(ButtonVariant::Quiet),
                        cx,
                    )
                }),
            )
            .children(
                self.actions
                    .contains(ChromeAction::CommandPalette)
                    .then(|| {
                        self.action_button(
                            ChromeAction::CommandPalette,
                            IconName::Command,
                            Look::icon(ButtonVariant::Quiet),
                            cx,
                        )
                    }),
            )
            .children(self.clip_history.clone().filter(|_| !document))
            .children(self.snippets.clone().filter(|_| !document))
            .children(self.pane_controls(cx))
            .child(self.app_menu_button(cx))
            .children(
                right_controls
                    .into_iter()
                    .map(|button| self.gnome_control(button, cx))
                    .collect::<Vec<_>>(),
            );
        let banner = self.tab_banner(cx);
        let content = surface(Surface::Content, theme)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(self.terminal_content(cx))
            .children(banner)
            .children(self.status_line_shown().then(|| self.status_bar(cx)));
        let open = self.sidebar_open;
        let panel = surface(
            Surface::DockedSidebar {
                solid: self.auto_hide(),
            },
            theme,
        )
        .id("sidebar-panel")
        .on_hover(cx.listener(|this, hovered, window, cx| {
            this.sidebar_hover(*hovered, window, cx);
        }))
        .flex()
        .flex_col()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(-self.sidebar_px() * (1. - open)))
        .w(px(self.sidebar_px()))
        .when(open < 1., |panel| panel.opacity(fade(open)))
        .when(self.auto_hide(), gpui::InteractiveElement::occlude);
        let sidebar = (open > 0.).then(|| {
            let panel = panel
                .child(self.sidebar_handle(cx))
                .child(
                    move_window(div().id("gnome-sidebar-header"))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(f32::from(spacing.space_1)))
                        .px(px(f32::from(spacing.space_1)))
                        .h(px(f32::from(theme.size.header)))
                        .children(hide_sidebar)
                        .child(div().flex_1().min_w_0().flex().justify_center().child(text(
                            TextRole::Strong,
                            theme,
                            "NetStacks",
                        )))
                        // As wide as the button, so the title stays centred.
                        .child(div().flex_none().w(px(f32::from(theme.size.button)))),
                )
                .children(self.sidebar_tree(cx));
            self.sidebar_slot(panel)
        });
        let (docked_sidebar, over_sidebar) = if self.auto_hide() {
            (None, sidebar)
        } else {
            (sidebar, None)
        };
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .children(docked_sidebar)
            .child(content)
            .children(over_sidebar)
            .children(self.hot_zone(f32::from(theme.size.header), cx))
            .into_any_element()
    }
}

impl EventEmitter<ShellEvent> for ShellView {}

impl Focusable for ShellView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.root_focus.clone()
    }
}

impl Render for ShellView {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.viewport = window.viewport_size();
        self.advance_sidebar(window, cx);
        if !self.is_narrow() {
            // Opening the sidebar in a narrow window lasts until the window is wide again.
            self.sidebar_opened_narrow = false;
        }
        let body = match self.skin {
            Skin::MacOs => self.render_macos(window, cx),
            Skin::Windows11 => self.render_windows(cx),
            Skin::Gnome => self.render_gnome(window, cx),
        };
        let font = self.resolved_ui_font.clone();
        // The window root is bg.app at the material alpha, so every gutter, such
        // as the one around the floating macOS sidebar, shows the window material
        // exactly as the rest of the root does (docs/06 §9).
        let mut root = surface(Surface::Window, self.theme)
            .id("netstacks-shell")
            .role(Role::Application)
            .aria_label("NetStacks")
            .track_focus(&self.root_focus)
            .capture_any_mouse_down(|_event, _window, cx| crate::idle::note_input(cx))
            // A click on bare chrome (a gutter, the header's background) leaves the
            // keyboard with the window; give it back to the terminal.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    this.focus_terminal_if_unclaimed(window, cx);
                }),
            )
            // A right-click that no surface took for a menu of its own gets the
            // global Edit menu (`docs/00` §16.8).
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_fallback_menu(event.position, window, cx);
                }),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ResizeDrag>, _window, cx| {
                    let left = if this.skin == Skin::MacOs {
                        f32::from(this.theme.spacing.space_2)
                    } else {
                        0.
                    };
                    this.set_sidebar_width(f32::from(event.event.position.x) - left, cx);
                }),
            )
            .on_drop(cx.listener(|this, _drag: &ResizeDrag, _window, cx| {
                this.save_sidebar_width(cx);
            }));
        // A handler exists only for an action that is enabled now, so a chord
        // of a disabled action does nothing and macOS greys its menu item (it
        // asks the focused element's handlers as a menu opens). Cut is never
        // the shell's: a text field handles it.
        let state = self.menu_state(window, cx);
        if state != self.menu_state {
            cx.defer_in(window, Self::refresh_actions);
        }
        let handled = state
            .enabled()
            .iter()
            .chain([ChromeAction::OpenMenu])
            .filter(|action| *action != ChromeAction::Cut)
            .filter_map(|action| {
                action
                    .gpui_action()
                    .map(|gpui_action| (action, gpui_action))
            })
            .collect::<Vec<_>>();
        for (action, gpui_action) in handled {
            let shell = cx.weak_entity();
            root = root.on_boxed_action(&*gpui_action, move |_action, window, cx| {
                let _ = shell.update(cx, |shell, cx| shell.perform(action, window, cx));
            });
        }
        let page = self
            .open_modal(cx)
            .read(cx)
            .inert_page("shell-page", "NetStacks", gpui::Empty)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(body);
        root.relative()
            .flex()
            .flex_col()
            .size_full()
            .text_size(px(f32::from(self.theme.typography.body)))
            .font_family(font)
            .child(page)
            .child(self.paste_modal.clone())
            .child(self.dialog_element())
            .child(self.context_menu.clone())
            .child(self.app_menu.clone())
            .children(self.enrich.clone())
    }
}

/// The entries of the Split menu, in order.
const SPLIT_MENU: [ChromeAction; 6] = [
    ChromeAction::SplitHorizontal,
    ChromeAction::SplitVertical,
    ChromeAction::SplitTwoPlusOne,
    ChromeAction::SplitOnePlusTwo,
    ChromeAction::ClosePane,
    ChromeAction::SaveLayout,
];

/// How a chrome popover's anchor looks in `skin` (`docs/06` §4): its visible
/// text, if any, beside the glyph, and its button variant. macOS shows glyph
/// capsules, Windows a glyph and the name on a quiet command-row button, and
/// GNOME a quiet glyph.
const fn chrome_anchor(skin: Skin, text: &'static str) -> (Option<&'static str>, ButtonVariant) {
    match skin {
        Skin::MacOs => (None, ButtonVariant::Capsule),
        Skin::Windows11 => (Some(text), ButtonVariant::Quiet),
        Skin::Gnome => (None, ButtonVariant::Quiet),
    }
}

/// The Session details and Host key popovers. Activating an anchor performs
/// its action, which fills the popover and opens or closes it.
fn build_info_popovers(
    skin: Skin,
    theme: Theme,
    shell: &WeakEntity<ShellView>,
    cx: &mut Context<ShellView>,
) -> (InfoPopover, InfoPopover) {
    let request = |action: ChromeAction| {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| shell.perform(action, window, cx));
        }
    };
    let (details_text, details_variant) = chrome_anchor(skin, "Session details");
    let details = InfoPopover::new(
        InfoSpec {
            id: "session-details",
            anchor_label: "Session details",
            anchor_text: details_text,
            anchor_icon: Some(IconName::Info),
            anchor_variant: details_variant,
            kind: PopoverKind::Details,
            panel_size: size(
                px(f32::from(theme.spacing.space_4 * 22)),
                px(f32::from(theme.spacing.space_6 * 8)),
            ),
        },
        theme,
        request(ChromeAction::ShowSessionDetails),
        cx,
    );
    let (host_key_text, host_key_variant) = chrome_anchor(skin, "Host key");
    let host_key = InfoPopover::new(
        InfoSpec {
            id: "host-key-popover",
            anchor_label: "Host key",
            anchor_text: host_key_text,
            anchor_icon: Some(IconName::Key),
            anchor_variant: host_key_variant,
            kind: PopoverKind::List,
            panel_size: size(
                px(f32::from(theme.spacing.space_4 * 26)),
                px(f32::from(theme.spacing.space_6 * 8)),
            ),
        },
        theme,
        request(ChromeAction::ShowHostKey),
        cx,
    );
    (details, host_key)
}

fn build_split_menu(skin: Skin, theme: Theme, cx: &mut Context<ShellView>) -> Entity<Popover> {
    let height = u16::try_from(SPLIT_MENU.len())
        .unwrap_or(1)
        .saturating_mul(theme.spacing.space_5)
        .saturating_add(theme.spacing.space_4);
    let (text, variant) = chrome_anchor(skin, "Split");
    cx.new(|popover_cx| {
        let popover = Popover::new(
            "split-menu",
            "Split",
            "Split panes",
            size(
                px(f32::from(theme.spacing.space_4 * 14)),
                px(f32::from(height)),
            ),
            theme,
            popover_cx,
        )
        .with_kind(PopoverKind::Menu)
        .with_anchor_icon(IconName::Split)
        .with_anchor_variant(variant);
        match text {
            Some(text) => popover.with_anchor_text(text),
            None => popover,
        }
    })
}

/// The Split menu's entries that work now, with their shortcuts.
fn split_items(
    available: &ActionSet,
    skin: Skin,
    shell: &WeakEntity<ShellView>,
    cx: &App,
) -> Vec<PopoverItem> {
    SPLIT_MENU
        .into_iter()
        .filter(|action| available.contains(*action))
        .map(|action| {
            let shell = shell.clone();
            let mut item = PopoverItem::new(action.label(), cx, move |window, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.perform(action, window, cx);
                    shell.focus_active_terminal(window, cx);
                });
            });
            if let Some(chord) = shortcut(action, skin) {
                item = item.with_accelerator(chord.display);
            }
            item
        })
        .collect()
}

/// The drawn application menu: one submenu row per menu group, each cascading
/// to the group's entries with their chords and enabled states, a separator
/// between its sections (`docs/06` §10).
fn menu_items(groups: Vec<MenuGroup>, shell: &WeakEntity<ShellView>) -> Vec<ContextMenuItem> {
    groups
        .into_iter()
        .map(|group| {
            let mut entries = Vec::new();
            for entry in group.items {
                if entry.separated {
                    entries.push(ContextMenuItem::separator());
                }
                let action = entry.action;
                let shell = shell.clone();
                let mut item = ContextMenuItem::entry(
                    format!("{action:?}"),
                    entry.label,
                    move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            shell.perform(action, window, cx);
                            shell.focus_active_terminal(window, cx);
                        });
                    },
                )
                .with_enabled(entry.enabled);
                if let Some(accelerator) = entry.accelerator {
                    item = item.with_accelerator(accelerator.display);
                }
                entries.push(item);
            }
            ContextMenuItem::submenu(group.name.clone(), group.name, entries)
        })
        .collect()
}

/// How a chrome action's button looks in one place of one skin.
#[derive(Clone, Copy)]
struct Look {
    label: bool,
    variant: ButtonVariant,
    on_chrome: bool,
    height: Option<u16>,
}

impl Look {
    /// An icon-only button.
    const fn icon(variant: ButtonVariant) -> Self {
        Self {
            label: false,
            variant,
            on_chrome: false,
            height: None,
        }
    }

    /// An icon and a label.
    const fn labelled(variant: ButtonVariant) -> Self {
        Self {
            label: true,
            variant,
            on_chrome: false,
            height: None,
        }
    }

    /// On a `bg.chrome` surface.
    const fn on_chrome(mut self) -> Self {
        self.on_chrome = true;
        self
    }

    /// At another height.
    const fn height(mut self, height: u16) -> Self {
        self.height = Some(height);
        self
    }
}

/// The actions of `wanted` that are not in `shown`.
/// How opaque a sliding sidebar is at `open`: a light fade that is mostly the slide.
fn fade(open: f32) -> f32 {
    0.4 + 0.6 * open
}

fn dropped(
    wanted: &[(ChromeAction, IconName)],
    shown: &[(ChromeAction, IconName)],
) -> Vec<ChromeAction> {
    wanted
        .iter()
        .map(|(action, _)| *action)
        .filter(|action| !shown.iter().any(|(kept, _)| kept == action))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ChromeAction, TERMINAL_MENU};

    #[test]
    fn the_terminal_menu_lists_each_action_once() {
        let mut seen = Vec::new();
        for action in TERMINAL_MENU.iter().flat_map(|section| section.iter()) {
            assert!(!seen.contains(action), "{action:?} is listed twice");
            seen.push(*action);
        }
        assert!(seen.contains(&ChromeAction::SendBreak));
    }
}
