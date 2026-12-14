//! The action model: every command of the chrome, its label, its chord per
//! skin, whether it exists in a window and whether it works at the moment.
//!
//! One model feeds every surface (`docs/06` §10, `docs/10` "One action model"):
//! [`menu_entry`] is the single place an action becomes a menu item, and the
//! native menu bar ([`install_menus`]), the drawn Windows and GNOME menus
//! ([`menu_tree`]) and every context menu ([`context_items`]) are built from
//! it, so they cannot disagree on a label, a chord or an enabled state.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Mutex;

use gpui::{
    Action, App, Global, InvalidKeystrokeError, KeyBinding, KeyBindingContextPredicate, Keystroke,
    Menu, MenuItem, Modifiers, OperatingSystem, SharedString, actions,
};

use crate::tokens::Skin;
use crate::widgets::ContextMenuItem;

actions!(
    netstacks,
    [
        /// Open a new local-shell tab.
        NewTab,
        /// Close the focused tab.
        CloseTab,
        /// Select the next tab.
        NextTab,
        /// Select the previous tab.
        PreviousTab,
        /// Select tab 1.
        GoToTab1,
        /// Select tab 2.
        GoToTab2,
        /// Select tab 3.
        GoToTab3,
        /// Select tab 4.
        GoToTab4,
        /// Select tab 5.
        GoToTab5,
        /// Select tab 6.
        GoToTab6,
        /// Select tab 7.
        GoToTab7,
        /// Select tab 8.
        GoToTab8,
        /// Select the last tab.
        GoToLastTab,
        /// Cut the focused text field's selection.
        Cut,
        /// Copy the focused terminal's or text field's selection.
        CopySelection,
        /// Paste clipboard text into the focused terminal or text field.
        Paste,
        /// Paste clipboard text without the paste-hygiene presets.
        PasteRaw,
        /// Select everything in the focused terminal or text field.
        SelectAll,
        /// Open the clipboard history popover.
        ShowClipboardHistory,
        /// Open the focused terminal's find bar.
        Find,
        /// Toggle a sidebar that has rows.
        ToggleSidebar,
        /// Show the sidebar and give its tree the keyboard.
        ShowSessions,
        /// Toggle full-screen mode.
        FullScreen,
        /// Minimize the window.
        Minimize,
        /// Maximize or restore the window.
        Maximize,
        /// Close the window.
        CloseWindow,
        /// Open a new window with one local-shell tab.
        NewWindow,
        /// Close every tab of the window.
        CloseAllTabs,
        /// Close every tab but the selected one.
        CloseOtherTabs,
        /// Open another tab to the same target as the selected one.
        DuplicateTab,
        /// Close the tabs to the right of the selected one.
        CloseTabsToRight,
        /// Open the most recently closed tab again.
        ReopenClosedTab,
        /// Move the active tab one place to the left.
        MoveTabLeft,
        /// Move the active tab one place to the right.
        MoveTabRight,
        /// Quit the application.
        Quit,
        /// Open the drawn application menu.
        OpenMenu,
        /// Reconnect the closed or failed tab.
        Reconnect,
        /// Stop reconnecting the tab whose connection was lost.
        CancelReconnect,
        /// Stop reconnecting this tab by itself, for as long as it lives.
        DisableAutoReconnect,
        /// Create the vault.
        CreateVault,
        /// Unlock the vault.
        UnlockVault,
        /// Lock the vault.
        LockVault,
        /// Open the Quick connect modal.
        QuickConnect,
        /// Open the New session modal.
        NewSession,
        /// Open the New folder modal.
        NewFolder,
        /// Open the New credential profile modal.
        NewProfile,
        /// Edit the session, folder or profile selected in the sidebar.
        EditSelection,
        /// Delete the session, folder or profile selected in the sidebar.
        DeleteSelection,
        /// Split the tab's area into two panes side by side.
        SplitHorizontal,
        /// Split the tab's area into two stacked panes.
        SplitVertical,
        /// Split the tab's area into two panes above one.
        SplitTwoPlusOne,
        /// Split the tab's area into one pane above two.
        SplitOnePlusTwo,
        /// Close the focused pane.
        ClosePane,
        /// Move focus to the pane on the left.
        FocusPaneLeft,
        /// Move focus to the pane on the right.
        FocusPaneRight,
        /// Move focus to the pane above.
        FocusPaneUp,
        /// Move focus to the pane below.
        FocusPaneDown,
        /// Swap the focused pane with the one above it.
        MovePaneUp,
        /// Swap the focused pane with the one below it.
        MovePaneDown,
        /// Swap the focused pane with the one on its left.
        MovePaneLeft,
        /// Swap the focused pane with the one on its right.
        MovePaneRight,
        /// Take the focused pane out of the split, into a tab of its own.
        RemoveFromSplit,
        /// Turn every pane of the split into a tab of its own.
        ExitSplitView,
        /// Close the split tab with every pane in it.
        CloseAllAndExit,
        /// Move the active tab to a new window.
        PopOutTab,
        /// Open the Session details popover.
        ShowSessionDetails,
        /// Open the Host key popover.
        ShowHostKey,
        /// Edit the saved session the active tab was opened from.
        EditSession,
        /// Open the Files tab of the active SSH tab's session.
        OpenFileBrowser,
        /// Close the Files tab of the active tab's session.
        CloseFileBrowser,
        /// Open the Files tab of the saved session selected in the sidebar.
        OpenSessionFiles,
        /// Assert a break on the active session's remote line.
        SendBreak,
        /// Open the active saved session's out-of-band console, or the Console
        /// form when none is configured.
        OpenConsole,
        // Terminal area (M1.5-T3).
        /// Repaint the focused terminal.
        Redraw,
        /// Make the focused terminal's font larger.
        ZoomIn,
        /// Make the focused terminal's font smaller.
        ZoomOut,
        /// Give the focused terminal its normal font size.
        ActualSize,
        /// Forget the focused terminal's scrollback.
        ClearScrollback,
        /// Reset the focused terminal and clear it.
        ResetTerminal,
        /// Scroll the focused terminal to its oldest line.
        ScrollToTop,
        /// Scroll the focused terminal to the live screen.
        ScrollToBottom,
        /// Copy the address of the link that was right-clicked.
        CopyLink,
        /// Open the link that was right-clicked.
        OpenLink,
        /// Open the command palette.
        ShowCommandPalette,
        /// Open the snippets popover.
        ShowSnippets,
        /// Open the settings window.
        OpenSettings,
        // Sidebar and session tree (M1.5-T5).
        /// Connect every session selected in the sidebar, folders included.
        ConnectSelected,
        /// Connect the session selected in the sidebar, reusing its ended tab.
        ConnectSession,
        /// Connect the selected session in a new tab.
        ConnectInNewTab,
        /// Connect the selected session in a split of the open tab.
        ConnectInSplit,
        /// Close the tabs of the selected session.
        DisconnectSession,
        /// Connect every session of the selection, folders included.
        ConnectAll,
        /// Duplicate the selected session or credential profile.
        DuplicateSelection,
        /// Star the selected session.
        AddFavorite,
        /// Take the star off the selected session.
        RemoveFavorite,
        /// Copy the selected session's host.
        CopyHost,
        /// Open the New session modal in the selected folder.
        NewSessionInFolder,
        /// Open the New folder modal inside the selected folder.
        NewSubfolder,
        /// Rename the selected session or folder in place.
        RenameSelection,
        /// Open every folder of the sidebar.
        ExpandAll,
        /// Close every folder of the sidebar.
        CollapseAll,
        /// Save the selected recent connection as a session.
        SaveRecent,
        /// Remove the selected recent connection.
        RemoveRecent,
        /// Change how the sidebar orders its sessions.
        SortSessions,
        /// Read the saved sessions again.
        RefreshSessions,
        /// Open the New topology modal in the selected topology folder.
        NewTopology,
        /// Open the New folder modal for topologies.
        NewTopologyFolder,
        /// Change whether folders or topologies come first in the library.
        SortTopologies,
        /// Read the topology folder again.
        RefreshTopologies,
        /// Open a topology file from anywhere, in place.
        OpenTopologyFile,
        /// Open the selected topology in a tab.
        OpenTopology,
        /// Show the topology file or folder in the file manager.
        RevealTopologies,
        /// Export the selected topology as a draw.io file.
        ExportTopologyDrawio,
        /// Export the selected topology as SVG.
        ExportTopologySvg,
        /// Export the selected topology as PNG.
        ExportTopologyPng,
        /// Export the selected topology as JSON.
        ExportTopologyJson,
        /// Show the sidebar and give the topology library the keyboard.
        ShowTopology,
        /// Start recording the active terminal's session.
        StartRecording,
        /// Stop recording the active terminal's session.
        StopRecording,
        /// Start writing the active terminal's session to a log file.
        StartSessionLog,
        /// Stop writing the active terminal's session's log file.
        StopSessionLog,
        /// Open the settings window on its Session logs page.
        SessionLogsSettings,
        /// Open the settings window on its Keyboard page, at the Mapped Keys group.
        MappedKeysSettings,
        /// Open the settings window on its AI Providers page.
        AiSettings,
        /// Turn multi-send on or off for the active tab.
        ToggleMultiSend,
        /// Turn multi-send on or off for every pane of the active tab.
        ToggleMultiSendAll,
        /// Run one command on every session selected in the sidebar.
        BroadcastCommand,
        /// Open the settings window on its Trusted Hosts page.
        TrustedHostsSettings,
        /// Open the settings window on its Recordings page.
        RecordingsSettings,
        /// Open the settings window on its saved layouts.
        SavedLayoutsSettings,
        /// Save the window's tabs and splits as a named layout.
        SaveLayout,
        /// Open a saved layout in a new window.
        OpenLayout,
        /// Open the settings window on the status line's switches.
        CustomizeStatusBar,
        /// Write every saved session and folder to a JSON file.
        ExportSessionsJson,
        /// Write every saved session and folder to a CSV file.
        ExportSessionsCsv,
        /// Read sessions from a CSV or JSON file.
        ImportSessions,
        /// Import sessions from a SecureCRT XML export.
        ImportSecureCrt,
        /// Import sessions from a PuTTY .reg export.
        ImportPutty,
        /// Import sessions from PuTTY's sessions folder.
        ImportPuttyFolder,
        /// Import sessions from an OpenSSH client configuration.
        ImportOpenSshConfig,
        /// Import sessions, credentials and settings from NetStacks Terminal.
        ImportNetStacks,
        /// Write the example CSV.
        DownloadCsvTemplate,
        /// Write the selected session to a file.
        ExportSession,
        /// Write the selected folder to a file.
        ExportFolder,
    ]
);

/// The key context of [`TextField`](crate::widgets::TextField), for the
/// chords that only a text field takes.
pub const TEXT_FIELD_CONTEXT: &str = "TextField";

pub use crate::views::TERMINAL_CONTEXT;

/// The key context of the sidebar tree, for the chords only it takes.
pub const SIDEBAR_CONTEXT: &str = "Sidebar";

/// An executable chrome action. Unimplemented product features have no variant.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ChromeAction {
    /// Open a local-shell tab.
    NewTab,
    /// Close the active tab.
    CloseTab,
    /// Select the next tab.
    NextTab,
    /// Select the previous tab.
    PreviousTab,
    /// Select a one-based tab number from 1 through 8.
    GoToTab(u8),
    /// Select the last tab, however many there are.
    GoToLastTab,
    /// Cut the focused text field's selection.
    Cut,
    /// Copy the focused terminal's or text field's selection.
    Copy,
    /// Paste into the focused terminal or text field.
    Paste,
    /// Paste into the active terminal without the paste-hygiene presets.
    PasteRaw,
    /// Select everything in the focused terminal or text field.
    SelectAll,
    /// Open the clipboard history popover.
    ClipboardHistory,
    /// Open the active terminal's find bar.
    Find,
    /// Toggle the sidebar when it has content.
    ToggleSidebar,
    /// Show the sidebar and give the session tree the keyboard.
    ShowSessions,
    /// Toggle full-screen mode.
    FullScreen,
    /// Minimize the window.
    Minimize,
    /// Maximize or restore the window.
    Maximize,
    /// Close the window.
    CloseWindow,
    /// Open a new window with one local-shell tab.
    NewWindow,
    /// Close every tab of the window (menu only, no chord: owner, `docs/00` §16).
    CloseAllTabs,
    /// Close every tab but the active one.
    CloseOtherTabs,
    /// Open another tab to the same target as the active one.
    DuplicateTab,
    /// Close the tabs to the right of the active one.
    CloseTabsToRight,
    /// Open the most recently closed tab again.
    ReopenClosedTab,
    /// Move the active tab one place to the left in the strip.
    MoveTabLeft,
    /// Move the active tab one place to the right in the strip.
    MoveTabRight,
    /// Quit the application.
    Quit,
    /// Open the Windows overflow or GNOME primary menu.
    OpenMenu,
    /// Open the active closed or failed tab's session again.
    Reconnect,
    /// Stop reconnecting the tab whose connection was lost.
    CancelReconnect,
    /// Stop reconnecting this tab by itself, for as long as it lives.
    DisableAutoReconnect,
    /// Create the local vault.
    CreateVault,
    /// Unlock the local vault.
    UnlockVault,
    /// Lock the local vault.
    LockVault,
    /// Open the Quick connect modal.
    QuickConnect,
    /// Open the New session modal.
    NewSession,
    /// Open the New folder modal.
    NewFolder,
    /// Open the New credential profile modal.
    NewProfile,
    /// Edit the selected sidebar row.
    EditSelection,
    /// Delete the selected sidebar row, after a confirmation.
    DeleteSelection,
    /// Split the active tab into two panes side by side.
    SplitHorizontal,
    /// Split the active tab into two stacked panes.
    SplitVertical,
    /// Split the active tab into two panes above one.
    SplitTwoPlusOne,
    /// Split the active tab into one pane above two.
    SplitOnePlusTwo,
    /// Close the focused pane of the active tab.
    ClosePane,
    /// Move focus to the pane on the left.
    FocusPaneLeft,
    /// Move focus to the pane on the right.
    FocusPaneRight,
    /// Move focus to the pane above.
    FocusPaneUp,
    /// Move focus to the pane below.
    FocusPaneDown,
    /// Swap the focused pane with the one above it.
    MovePaneUp,
    /// Swap the focused pane with the one below it.
    MovePaneDown,
    /// Swap the focused pane with the one on its left.
    MovePaneLeft,
    /// Swap the focused pane with the one on its right.
    MovePaneRight,
    /// Take the focused pane out of the split, into a tab of its own.
    RemoveFromSplit,
    /// Turn every pane of the split into a tab of its own.
    ExitSplitView,
    /// Close the split tab with every pane in it.
    CloseAllAndExit,
    /// Move the active tab to a new window.
    PopOutTab,
    /// Show the active session's details.
    ShowSessionDetails,
    /// Show the trusted host keys of the active tab's endpoint.
    ShowHostKey,
    /// Edit the saved session the active tab was opened from.
    EditSession,
    /// Open the Files tab of the active SSH tab's session, or select it when
    /// it is open (`docs/11` M2-T10).
    OpenFileBrowser,
    /// Close the Files tab of the active tab's session.
    CloseFileBrowser,
    /// Open the Files tab of the saved SSH session selected in the sidebar.
    OpenSessionFiles,
    /// Assert a break on the active session's remote line.
    SendBreak,
    /// Open the active saved session's out-of-band console, or the Console
    /// form when none is configured.
    OpenConsole,
    /// Repaint the active terminal.
    Redraw,
    /// Make the active terminal's font larger.
    ZoomIn,
    /// Make the active terminal's font smaller.
    ZoomOut,
    /// Give the active terminal its normal font size.
    ActualSize,
    /// Forget the active terminal's scrollback.
    ClearScrollback,
    /// Reset the active terminal and clear it.
    ResetTerminal,
    /// Scroll the active terminal to its oldest line.
    ScrollToTop,
    /// Scroll the active terminal to the live screen.
    ScrollToBottom,
    /// Copy the address of the link under the last right-click. It is in the
    /// terminal's context menu only, never in a menu bar.
    CopyLink,
    /// Open the link under the last right-click. Context menu only.
    OpenLink,
    /// Open the command palette.
    CommandPalette,
    /// Open the snippets popover.
    Snippets,
    /// Open the settings window.
    Settings,
    /// Connect every session selected in the sidebar (folders count as their sessions).
    ConnectSelected,
    /// Connect the selected session, reusing its ended tab.
    ConnectSession,
    /// Connect the selected session in a new tab.
    ConnectInNewTab,
    /// Connect the selected session in a split of the open tab.
    ConnectInSplit,
    /// Close the tabs of the selected session.
    DisconnectSession,
    /// Connect every session of the selection, folders included.
    ConnectAll,
    /// Duplicate the selected session or credential profile.
    DuplicateSelection,
    /// Star the selected session.
    AddFavorite,
    /// Take the star off the selected session.
    RemoveFavorite,
    /// Copy the selected session's host.
    CopyHost,
    /// New session in the selected folder.
    NewSessionInFolder,
    /// New folder inside the selected folder.
    NewSubfolder,
    /// Rename the selected session or folder in place.
    RenameSelection,
    /// Open every folder of the sidebar.
    ExpandAll,
    /// Close every folder of the sidebar.
    CollapseAll,
    /// Save the selected recent connection as a session.
    SaveRecent,
    /// Remove the selected recent connection.
    RemoveRecent,
    /// Change how the sidebar orders its sessions.
    SortSessions,
    /// Read the saved sessions again.
    RefreshSessions,
    /// Open the New topology modal.
    NewTopology,
    /// Open the New folder modal for topologies.
    NewTopologyFolder,
    /// Change how the topology library orders its rows.
    SortTopologies,
    /// Read the topology folder again.
    RefreshTopologies,
    /// Open a topology file from anywhere, in place.
    OpenTopologyFile,
    /// Open the selected topology in a tab.
    OpenTopology,
    /// Show the topology file or folder in the file manager.
    RevealTopologies,
    /// Export the selected topology as a draw.io file.
    ExportTopologyDrawio,
    /// Export the selected topology as SVG.
    ExportTopologySvg,
    /// Export the selected topology as PNG.
    ExportTopologyPng,
    /// Export the selected topology as JSON.
    ExportTopologyJson,
    /// Show the sidebar and give the topology library the keyboard.
    ShowTopology,
    /// Start recording the active terminal's session.
    StartRecording,
    /// Stop recording the active terminal's session.
    StopRecording,
    /// Start writing the active terminal's session to a log file.
    StartSessionLog,
    /// Stop writing the active terminal's session's log file.
    StopSessionLog,
    /// Open the settings window on its Session logs page.
    SessionLogsSettings,
    /// Open the settings window on its Keyboard page, at the Mapped Keys group.
    MappedKeysSettings,
    /// Open the settings window on its AI Providers page.
    AiSettings,
    /// Turn multi-send on or off for the active tab.
    ToggleMultiSend,
    /// Turn multi-send on or off for every pane of the active tab.
    ToggleMultiSendAll,
    /// Run one command on every session selected in the sidebar.
    BroadcastCommand,
    /// Open the settings window on its Trusted Hosts page.
    TrustedHostsSettings,
    /// Open the settings window on its Recordings page.
    RecordingsSettings,
    /// Open the settings window on the Layouts group of its General page.
    SavedLayoutsSettings,
    /// Save the window's tabs and splits as a named layout.
    SaveLayout,
    /// Open a saved layout in a new window and connect its tabs.
    OpenLayout,
    /// Open the settings window on the status line's switches. It is in the
    /// status line's context menu only, never in a menu bar.
    CustomizeStatusBar,
    /// Write every saved session and folder to a JSON file.
    ExportSessionsJson,
    /// Write every saved session and folder to a CSV file.
    ExportSessionsCsv,
    /// Read sessions from a CSV or JSON file, into the selected folder or the root.
    ImportSessions,
    /// Import sessions from a `SecureCRT` XML export, through the Import dialog.
    ImportSecureCrt,
    /// Import sessions from a `PuTTY` `.reg` export, through the Import dialog.
    ImportPutty,
    /// Import sessions from `PuTTY`'s sessions folder, through the Import dialog.
    ImportPuttyFolder,
    /// Import sessions from an OpenSSH client configuration.
    ImportOpenSshConfig,
    /// Import sessions, credentials and settings from `NetStacks Terminal`, the old application.
    ImportNetStacks,
    /// Write the example CSV that shows the columns an import reads.
    DownloadCsvTemplate,
    /// Write the selected session to a file.
    ExportSession,
    /// Write the selected folder and everything in it to a file.
    ExportFolder,
}

/// The highest tab number with a chord of its own; the last tab has [`ChromeAction::GoToLastTab`].
pub const GO_TO_TAB_COUNT: u8 = 8;

impl ChromeAction {
    /// The user-visible action label.
    #[must_use]
    #[allow(clippy::too_many_lines)] // The exhaustive label table: every action on its own line.
    pub const fn label(self) -> &'static str {
        match self {
            Self::NewTab => "New Tab",
            Self::CloseTab => "Close Tab",
            Self::NextTab => "Next Tab",
            Self::PreviousTab => "Previous Tab",
            Self::GoToTab(_) => "Go to Tab",
            Self::GoToLastTab => "Go to Last Tab",
            Self::Cut => "Cut",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::PasteRaw => "Paste Raw",
            Self::SelectAll => "Select All",
            Self::ClipboardHistory => "Clipboard History",
            Self::Find => "Find",
            Self::ToggleSidebar => "Toggle Sidebar",
            Self::ShowSessions => "Show Sessions",
            Self::FullScreen => "Full Screen",
            Self::Minimize => "Minimize",
            Self::Maximize => "Maximize",
            Self::CloseWindow => "Close Window",
            Self::NewWindow => "New Window",
            Self::CloseAllTabs => "Close All Tabs",
            Self::CloseOtherTabs => "Close Other Tabs",
            Self::DuplicateTab => "Duplicate Tab",
            Self::CloseTabsToRight => "Close Tabs to the Right",
            Self::ReopenClosedTab => "Reopen Closed Tab",
            Self::MoveTabLeft => "Move Tab Left",
            Self::MoveTabRight => "Move Tab Right",
            Self::Quit => "Quit NetStacks",
            Self::OpenMenu => "Application Menu",
            Self::Reconnect => "Reconnect",
            Self::CancelReconnect => "Cancel Reconnecting",
            Self::DisableAutoReconnect => "Don't Auto-Reconnect This Session",
            Self::CreateVault => "Create Vault…",
            Self::UnlockVault => "Unlock Vault…",
            Self::LockVault => "Lock Vault",
            Self::QuickConnect => "Quick Connect…",
            Self::NewSession => "New Session…",
            Self::NewFolder => "New Folder…",
            Self::NewProfile => "New Credential Profile…",
            Self::EditSelection => "Edit…",
            Self::DeleteSelection => "Delete…",
            Self::SplitHorizontal => "Split Right",
            Self::SplitVertical => "Split Down",
            Self::SplitTwoPlusOne => "Split 2 + 1",
            Self::SplitOnePlusTwo => "Split 1 + 2",
            Self::ClosePane => "Close Pane",
            Self::FocusPaneLeft => "Focus Pane Left",
            Self::FocusPaneRight => "Focus Pane Right",
            Self::FocusPaneUp => "Focus Pane Up",
            Self::FocusPaneDown => "Focus Pane Down",
            Self::MovePaneUp => "Move Pane Up",
            Self::MovePaneDown => "Move Pane Down",
            Self::MovePaneLeft => "Move Pane Left",
            Self::MovePaneRight => "Move Pane Right",
            Self::RemoveFromSplit => "Remove from Split",
            Self::ExitSplitView => "Exit Split View",
            Self::CloseAllAndExit => "Close All and Exit",
            Self::PopOutTab => "Move Tab to New Window",
            Self::ShowSessionDetails => "Session Details",
            Self::ShowHostKey => "Host Key",
            Self::EditSession => "Edit Session…",
            Self::OpenFileBrowser | Self::OpenSessionFiles => "Open File Browser",
            Self::CloseFileBrowser => "Close File Browser",
            Self::SendBreak => "Send Break",
            Self::OpenConsole => "Open Console",
            Self::Redraw => "Redraw Terminal",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
            Self::ActualSize => "Actual Size",
            Self::ClearScrollback => "Clear Scrollback",
            Self::ResetTerminal => "Reset Terminal",
            Self::ScrollToTop => "Scroll to Top",
            Self::ScrollToBottom => "Scroll to Bottom",
            Self::CopyLink => "Copy Link",
            Self::OpenLink => "Open Link",
            Self::CommandPalette => "Command Palette",
            Self::Snippets => "Snippets…",
            Self::Settings => "Settings…",
            Self::ConnectSelected => "Connect Selected",
            Self::ConnectSession => "Connect",
            Self::ConnectInNewTab => "Connect in New Tab",
            Self::ConnectInSplit => "Connect in Split",
            Self::DisconnectSession => "Disconnect",
            Self::ConnectAll => "Connect All",
            Self::DuplicateSelection => "Duplicate",
            Self::AddFavorite => "Add to Favorites",
            Self::RemoveFavorite => "Remove from Favorites",
            Self::CopyHost => "Copy Host",
            Self::NewSessionInFolder => "New Session in Folder…",
            Self::NewSubfolder => "New Subfolder…",
            Self::RenameSelection => "Rename",
            Self::ExpandAll => "Expand All Folders",
            Self::CollapseAll => "Collapse All Folders",
            Self::SaveRecent => "Save as Session…",
            Self::RemoveRecent => "Remove from Recent",
            Self::SortSessions => "Sort Sessions",
            Self::RefreshSessions => "Refresh",
            Self::NewTopology => "New Topology…",
            Self::NewTopologyFolder => "New Topology Folder…",
            Self::SortTopologies => "Sort Topologies",
            Self::RefreshTopologies => "Refresh Topologies",
            Self::OpenTopologyFile => "Open Topology…",
            Self::OpenTopology => "Open",
            Self::RevealTopologies => {
                if cfg!(target_os = "macos") {
                    "Reveal in Finder"
                } else if cfg!(target_os = "windows") {
                    "Reveal in Explorer"
                } else {
                    "Reveal in Files"
                }
            }
            Self::ExportTopologyDrawio => "Export as draw.io…",
            Self::ExportTopologySvg => "Export as SVG…",
            Self::ExportTopologyPng => "Export as PNG…",
            Self::ExportTopologyJson => "Export as JSON…",
            Self::ShowTopology => "Show Topology",
            Self::StartRecording => "Start Recording",
            Self::StopRecording => "Stop Recording",
            Self::StartSessionLog => "Start Session Log…",
            Self::StopSessionLog => "Stop Session Log",
            Self::SessionLogsSettings => "Session Logs…",
            Self::MappedKeysSettings => "Mapped Keys…",
            Self::AiSettings => "AI Settings…",
            Self::ToggleMultiSend => "Toggle Multi-Send",
            Self::ToggleMultiSendAll => "Toggle Multi-Send on All",
            Self::BroadcastCommand => "Broadcast Command…",
            Self::TrustedHostsSettings => "Trusted Host Keys…",
            Self::RecordingsSettings => "Recordings…",
            Self::SavedLayoutsSettings => "Saved Layouts…",
            Self::SaveLayout => "Save Layout…",
            Self::OpenLayout => "Open Layout…",
            Self::CustomizeStatusBar => "Customize Status Bar…",
            Self::ExportSessionsJson => "Export Sessions as JSON…",
            Self::ExportSessionsCsv => "Export Sessions as CSV…",
            Self::ImportSessions => "Import Sessions…",
            Self::ImportSecureCrt => "Import from SecureCRT…",
            Self::ImportPutty => "Import from PuTTY .reg File…",
            Self::ImportPuttyFolder => "Import from PuTTY Sessions Folder…",
            Self::ImportOpenSshConfig => "Import from OpenSSH Config…",
            Self::ImportNetStacks => "Import from NetStacks Terminal…",
            Self::DownloadCsvTemplate => "Download Example CSV Template…",
            Self::ExportSession => "Export Session…",
            Self::ExportFolder => "Export Folder…",
        }
    }

    /// The actions [`Self::every`] lists after the numbered Go to Tab ones: every
    /// action that carries no data.
    const AFTER_GO_TO_TAB: &'static [Self] = &[
        Self::GoToLastTab,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::PasteRaw,
        Self::SelectAll,
        Self::ClipboardHistory,
        Self::Find,
        Self::ToggleSidebar,
        Self::ShowSessions,
        Self::FullScreen,
        Self::Minimize,
        Self::Maximize,
        Self::CloseWindow,
        Self::NewWindow,
        Self::CloseAllTabs,
        Self::CloseOtherTabs,
        Self::DuplicateTab,
        Self::CloseTabsToRight,
        Self::ReopenClosedTab,
        Self::MoveTabLeft,
        Self::MoveTabRight,
        Self::Quit,
        Self::OpenMenu,
        Self::Reconnect,
        Self::CancelReconnect,
        Self::DisableAutoReconnect,
        Self::CreateVault,
        Self::UnlockVault,
        Self::LockVault,
        Self::QuickConnect,
        Self::NewSession,
        Self::NewFolder,
        Self::NewProfile,
        Self::EditSelection,
        Self::DeleteSelection,
        Self::SplitHorizontal,
        Self::SplitVertical,
        Self::SplitTwoPlusOne,
        Self::SplitOnePlusTwo,
        Self::ClosePane,
        Self::FocusPaneLeft,
        Self::FocusPaneRight,
        Self::FocusPaneUp,
        Self::FocusPaneDown,
        Self::MovePaneUp,
        Self::MovePaneDown,
        Self::MovePaneLeft,
        Self::MovePaneRight,
        Self::RemoveFromSplit,
        Self::ExitSplitView,
        Self::CloseAllAndExit,
        Self::PopOutTab,
        Self::ShowSessionDetails,
        Self::ShowHostKey,
        Self::EditSession,
        Self::OpenFileBrowser,
        Self::CloseFileBrowser,
        Self::OpenSessionFiles,
        Self::SendBreak,
        Self::OpenConsole,
        Self::Redraw,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ActualSize,
        Self::ClearScrollback,
        Self::ResetTerminal,
        Self::ScrollToTop,
        Self::ScrollToBottom,
        Self::CopyLink,
        Self::OpenLink,
        Self::CommandPalette,
        Self::Snippets,
        Self::Settings,
        Self::ConnectSelected,
        Self::ConnectSession,
        Self::ConnectInNewTab,
        Self::ConnectInSplit,
        Self::DisconnectSession,
        Self::ConnectAll,
        Self::DuplicateSelection,
        Self::AddFavorite,
        Self::RemoveFavorite,
        Self::CopyHost,
        Self::NewSessionInFolder,
        Self::NewSubfolder,
        Self::RenameSelection,
        Self::ExpandAll,
        Self::CollapseAll,
        Self::SaveRecent,
        Self::RemoveRecent,
        Self::SortSessions,
        Self::RefreshSessions,
        Self::NewTopology,
        Self::NewTopologyFolder,
        Self::SortTopologies,
        Self::RefreshTopologies,
        Self::OpenTopologyFile,
        Self::OpenTopology,
        Self::RevealTopologies,
        Self::ExportTopologyDrawio,
        Self::ExportTopologySvg,
        Self::ExportTopologyPng,
        Self::ExportTopologyJson,
        Self::ShowTopology,
        Self::StartRecording,
        Self::StopRecording,
        Self::StartSessionLog,
        Self::StopSessionLog,
        Self::SessionLogsSettings,
        Self::MappedKeysSettings,
        Self::AiSettings,
        Self::ToggleMultiSend,
        Self::ToggleMultiSendAll,
        Self::BroadcastCommand,
        Self::TrustedHostsSettings,
        Self::RecordingsSettings,
        Self::SavedLayoutsSettings,
        Self::SaveLayout,
        Self::OpenLayout,
        Self::CustomizeStatusBar,
        Self::ExportSessionsJson,
        Self::ExportSessionsCsv,
        Self::ImportSessions,
        Self::ImportSecureCrt,
        Self::ImportPutty,
        Self::ImportPuttyFolder,
        Self::ImportOpenSshConfig,
        Self::ImportNetStacks,
        Self::DownloadCsvTemplate,
        Self::ExportSession,
        Self::ExportFolder,
    ];

    /// Every action, with each tab number from 1 through [`GO_TO_TAB_COUNT`].
    #[must_use]
    pub fn every() -> Vec<Self> {
        let mut every = vec![
            Self::NewTab,
            Self::CloseTab,
            Self::NextTab,
            Self::PreviousTab,
        ];
        every.extend((1..=GO_TO_TAB_COUNT).map(Self::GoToTab));
        every.extend_from_slice(Self::AFTER_GO_TO_TAB);
        every
    }

    /// The label a menu shows: the tab number is part of a Go to Tab label.
    #[must_use]
    pub fn menu_label(self) -> SharedString {
        match self {
            Self::GoToTab(number) => SharedString::from(format!("Go to Tab {number}")),
            _ => SharedString::new_static(self.label()),
        }
    }

    /// The action's stable name, as settings keys store it: its GPUI action's
    /// name without the namespace (`NewTab`, `GoToTab3`).
    #[must_use]
    pub fn id(self) -> Option<&'static str> {
        let name = self.gpui_action()?.name();
        Some(name.rsplit("::").next().unwrap_or(name))
    }

    /// Whether the user may give the action another chord in Settings >
    /// Keyboard. The clipboard actions, Go to Tab 1 to 8 and Quit keep their
    /// chords, as in the old app; they still count when a new chord is checked
    /// for conflicts. The application menu's key belongs to the platform.
    #[must_use]
    pub const fn rebindable(self) -> bool {
        !matches!(
            self,
            Self::Cut
                | Self::Copy
                | Self::Paste
                | Self::SelectAll
                | Self::GoToTab(_)
                | Self::Quit
                | Self::OpenMenu
                | Self::CopyLink
                | Self::CancelReconnect
                | Self::DisableAutoReconnect
                | Self::OpenLink
        )
    }

    /// The menu label when `rows` sidebar rows are selected: the actions that act
    /// on the whole selection say how many ("Connect All (3)", "Delete Selected
    /// (3)") once it holds more than one.
    #[must_use]
    pub fn counted_label(self, rows: usize) -> SharedString {
        match self {
            Self::ConnectAll if rows > 1 => SharedString::from(format!("Connect All ({rows})")),
            Self::DeleteSelection if rows > 1 => {
                SharedString::from(format!("Delete Selected ({rows})"))
            }
            _ => self.menu_label(),
        }
    }

    fn valid(self) -> bool {
        !matches!(self, Self::GoToTab(0 | 9..=u8::MAX))
    }

    /// The edit actions that act on whatever has the keyboard: a text field
    /// takes them itself, the terminal through the shell.
    #[must_use]
    pub const fn follows_focus(self) -> bool {
        matches!(
            self,
            Self::Cut | Self::Copy | Self::Paste | Self::PasteRaw | Self::SelectAll
        )
    }

    /// The GPUI action that key bindings and menus dispatch for this action.
    #[must_use]
    // One arm per action: it grows with the table, not with branching.
    #[allow(clippy::too_many_lines)]
    pub fn gpui_action(self) -> Option<Box<dyn Action>> {
        let action: Box<dyn Action> = match self {
            Self::NewTab => Box::new(NewTab),
            Self::CloseTab => Box::new(CloseTab),
            Self::NextTab => Box::new(NextTab),
            Self::PreviousTab => Box::new(PreviousTab),
            Self::GoToTab(1) => Box::new(GoToTab1),
            Self::GoToTab(2) => Box::new(GoToTab2),
            Self::GoToTab(3) => Box::new(GoToTab3),
            Self::GoToTab(4) => Box::new(GoToTab4),
            Self::GoToTab(5) => Box::new(GoToTab5),
            Self::GoToTab(6) => Box::new(GoToTab6),
            Self::GoToTab(7) => Box::new(GoToTab7),
            Self::GoToTab(8) => Box::new(GoToTab8),
            Self::GoToTab(_) => return None,
            Self::GoToLastTab => Box::new(GoToLastTab),
            Self::Cut => Box::new(Cut),
            Self::Copy => Box::new(CopySelection),
            Self::Paste => Box::new(Paste),
            Self::PasteRaw => Box::new(PasteRaw),
            Self::SelectAll => Box::new(SelectAll),
            Self::ClipboardHistory => Box::new(ShowClipboardHistory),
            Self::Find => Box::new(Find),
            Self::ToggleSidebar => Box::new(ToggleSidebar),
            Self::ShowSessions => Box::new(ShowSessions),
            Self::FullScreen => Box::new(FullScreen),
            Self::Minimize => Box::new(Minimize),
            Self::Maximize => Box::new(Maximize),
            Self::CloseWindow => Box::new(CloseWindow),
            Self::NewWindow => Box::new(NewWindow),
            Self::CloseAllTabs => Box::new(CloseAllTabs),
            Self::CloseOtherTabs => Box::new(CloseOtherTabs),
            Self::DuplicateTab => Box::new(DuplicateTab),
            Self::CloseTabsToRight => Box::new(CloseTabsToRight),
            Self::ReopenClosedTab => Box::new(ReopenClosedTab),
            Self::MoveTabLeft => Box::new(MoveTabLeft),
            Self::MoveTabRight => Box::new(MoveTabRight),
            Self::Quit => Box::new(Quit),
            Self::OpenMenu => Box::new(OpenMenu),
            Self::Reconnect => Box::new(Reconnect),
            Self::CancelReconnect => Box::new(CancelReconnect),
            Self::DisableAutoReconnect => Box::new(DisableAutoReconnect),
            Self::CreateVault => Box::new(CreateVault),
            Self::UnlockVault => Box::new(UnlockVault),
            Self::LockVault => Box::new(LockVault),
            Self::QuickConnect => Box::new(QuickConnect),
            Self::NewSession => Box::new(NewSession),
            Self::NewFolder => Box::new(NewFolder),
            Self::NewProfile => Box::new(NewProfile),
            Self::EditSelection => Box::new(EditSelection),
            Self::DeleteSelection => Box::new(DeleteSelection),
            Self::SplitHorizontal => Box::new(SplitHorizontal),
            Self::SplitVertical => Box::new(SplitVertical),
            Self::SplitTwoPlusOne => Box::new(SplitTwoPlusOne),
            Self::SplitOnePlusTwo => Box::new(SplitOnePlusTwo),
            Self::ClosePane => Box::new(ClosePane),
            Self::FocusPaneLeft => Box::new(FocusPaneLeft),
            Self::FocusPaneRight => Box::new(FocusPaneRight),
            Self::FocusPaneUp => Box::new(FocusPaneUp),
            Self::FocusPaneDown => Box::new(FocusPaneDown),
            Self::MovePaneUp => Box::new(MovePaneUp),
            Self::MovePaneDown => Box::new(MovePaneDown),
            Self::MovePaneLeft => Box::new(MovePaneLeft),
            Self::MovePaneRight => Box::new(MovePaneRight),
            Self::RemoveFromSplit => Box::new(RemoveFromSplit),
            Self::ExitSplitView => Box::new(ExitSplitView),
            Self::CloseAllAndExit => Box::new(CloseAllAndExit),
            Self::PopOutTab => Box::new(PopOutTab),
            Self::ShowSessionDetails => Box::new(ShowSessionDetails),
            Self::ShowHostKey => Box::new(ShowHostKey),
            Self::EditSession => Box::new(EditSession),
            Self::OpenFileBrowser => Box::new(OpenFileBrowser),
            Self::CloseFileBrowser => Box::new(CloseFileBrowser),
            Self::OpenSessionFiles => Box::new(OpenSessionFiles),
            Self::SendBreak => Box::new(SendBreak),
            Self::OpenConsole => Box::new(OpenConsole),
            Self::Redraw => Box::new(Redraw),
            Self::ZoomIn => Box::new(ZoomIn),
            Self::ZoomOut => Box::new(ZoomOut),
            Self::ActualSize => Box::new(ActualSize),
            Self::ClearScrollback => Box::new(ClearScrollback),
            Self::ResetTerminal => Box::new(ResetTerminal),
            Self::ScrollToTop => Box::new(ScrollToTop),
            Self::ScrollToBottom => Box::new(ScrollToBottom),
            Self::CopyLink => Box::new(CopyLink),
            Self::OpenLink => Box::new(OpenLink),
            Self::CommandPalette => Box::new(ShowCommandPalette),
            Self::Snippets => Box::new(ShowSnippets),
            Self::Settings => Box::new(OpenSettings),
            Self::ConnectSelected => Box::new(ConnectSelected),
            Self::ConnectSession => Box::new(ConnectSession),
            Self::ConnectInNewTab => Box::new(ConnectInNewTab),
            Self::ConnectInSplit => Box::new(ConnectInSplit),
            Self::DisconnectSession => Box::new(DisconnectSession),
            Self::ConnectAll => Box::new(ConnectAll),
            Self::DuplicateSelection => Box::new(DuplicateSelection),
            Self::AddFavorite => Box::new(AddFavorite),
            Self::RemoveFavorite => Box::new(RemoveFavorite),
            Self::CopyHost => Box::new(CopyHost),
            Self::NewSessionInFolder => Box::new(NewSessionInFolder),
            Self::NewSubfolder => Box::new(NewSubfolder),
            Self::RenameSelection => Box::new(RenameSelection),
            Self::ExpandAll => Box::new(ExpandAll),
            Self::CollapseAll => Box::new(CollapseAll),
            Self::SaveRecent => Box::new(SaveRecent),
            Self::RemoveRecent => Box::new(RemoveRecent),
            Self::SortSessions => Box::new(SortSessions),
            Self::RefreshSessions => Box::new(RefreshSessions),
            Self::NewTopology => Box::new(NewTopology),
            Self::NewTopologyFolder => Box::new(NewTopologyFolder),
            Self::SortTopologies => Box::new(SortTopologies),
            Self::RefreshTopologies => Box::new(RefreshTopologies),
            Self::OpenTopologyFile => Box::new(OpenTopologyFile),
            Self::OpenTopology => Box::new(OpenTopology),
            Self::RevealTopologies => Box::new(RevealTopologies),
            Self::ExportTopologyDrawio => Box::new(ExportTopologyDrawio),
            Self::ExportTopologySvg => Box::new(ExportTopologySvg),
            Self::ExportTopologyPng => Box::new(ExportTopologyPng),
            Self::ExportTopologyJson => Box::new(ExportTopologyJson),
            Self::ShowTopology => Box::new(ShowTopology),
            Self::StartRecording => Box::new(StartRecording),
            Self::StopRecording => Box::new(StopRecording),
            Self::StartSessionLog => Box::new(StartSessionLog),
            Self::StopSessionLog => Box::new(StopSessionLog),
            Self::SessionLogsSettings => Box::new(SessionLogsSettings),
            Self::MappedKeysSettings => Box::new(MappedKeysSettings),
            Self::AiSettings => Box::new(AiSettings),
            Self::ToggleMultiSend => Box::new(ToggleMultiSend),
            Self::ToggleMultiSendAll => Box::new(ToggleMultiSendAll),
            Self::BroadcastCommand => Box::new(BroadcastCommand),
            Self::TrustedHostsSettings => Box::new(TrustedHostsSettings),
            Self::RecordingsSettings => Box::new(RecordingsSettings),
            Self::SavedLayoutsSettings => Box::new(SavedLayoutsSettings),
            Self::SaveLayout => Box::new(SaveLayout),
            Self::OpenLayout => Box::new(OpenLayout),
            Self::CustomizeStatusBar => Box::new(CustomizeStatusBar),
            Self::ExportSessionsJson => Box::new(ExportSessionsJson),
            Self::ExportSessionsCsv => Box::new(ExportSessionsCsv),
            Self::ImportSessions => Box::new(ImportSessions),
            Self::ImportSecureCrt => Box::new(ImportSecureCrt),
            Self::ImportPutty => Box::new(ImportPutty),
            Self::ImportPuttyFolder => Box::new(ImportPuttyFolder),
            Self::ImportOpenSshConfig => Box::new(ImportOpenSshConfig),
            Self::ImportNetStacks => Box::new(ImportNetStacks),
            Self::DownloadCsvTemplate => Box::new(DownloadCsvTemplate),
            Self::ExportSession => Box::new(ExportSession),
            Self::ExportFolder => Box::new(ExportFolder),
        };
        Some(action)
    }
}

/// The actions that exist in one window: its capabilities.
///
/// An action that is not in the set has no working invocation path in this
/// window, so no menu, button or key binding shows it (`docs/06` §10). Whether
/// an action that exists works at a moment is [`ActionState`]'s business.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ActionSet {
    actions: BTreeSet<ChromeAction>,
}

impl ActionSet {
    /// Build the action set supported by real local-shell tabs today.
    #[must_use]
    pub fn local_shell(_skin: Skin, sidebar_has_rows: bool) -> Self {
        let mut actions = BTreeSet::from([
            ChromeAction::NewTab,
            ChromeAction::CloseTab,
            ChromeAction::NextTab,
            ChromeAction::PreviousTab,
            ChromeAction::GoToLastTab,
            ChromeAction::Cut,
            ChromeAction::Copy,
            ChromeAction::Paste,
            ChromeAction::PasteRaw,
            ChromeAction::SelectAll,
            ChromeAction::Find,
            ChromeAction::FullScreen,
            ChromeAction::Minimize,
            ChromeAction::Maximize,
            ChromeAction::CloseWindow,
            ChromeAction::CloseAllTabs,
            ChromeAction::CloseOtherTabs,
            ChromeAction::DuplicateTab,
            ChromeAction::CloseTabsToRight,
            ChromeAction::ReopenClosedTab,
            ChromeAction::MoveTabLeft,
            ChromeAction::MoveTabRight,
            ChromeAction::Quit,
            ChromeAction::Reconnect,
            ChromeAction::CancelReconnect,
            ChromeAction::DisableAutoReconnect,
            ChromeAction::SplitHorizontal,
            ChromeAction::SplitVertical,
            ChromeAction::SplitTwoPlusOne,
            ChromeAction::SplitOnePlusTwo,
            ChromeAction::ClosePane,
            ChromeAction::FocusPaneLeft,
            ChromeAction::FocusPaneRight,
            ChromeAction::FocusPaneUp,
            ChromeAction::FocusPaneDown,
            ChromeAction::MovePaneUp,
            ChromeAction::MovePaneDown,
            ChromeAction::MovePaneLeft,
            ChromeAction::MovePaneRight,
            ChromeAction::RemoveFromSplit,
            ChromeAction::ExitSplitView,
            ChromeAction::CloseAllAndExit,
            ChromeAction::ShowSessionDetails,
            ChromeAction::Redraw,
            ChromeAction::ZoomIn,
            ChromeAction::ZoomOut,
            ChromeAction::ActualSize,
            ChromeAction::ClearScrollback,
            ChromeAction::ResetTerminal,
            ChromeAction::ScrollToTop,
            ChromeAction::ScrollToBottom,
            ChromeAction::CommandPalette,
        ]);
        actions.extend((1..=GO_TO_TAB_COUNT).map(ChromeAction::GoToTab));
        if sidebar_has_rows {
            actions.insert(ChromeAction::ToggleSidebar);
        }
        Self { actions }
    }

    /// Add the clipboard history action. Call it only when a history exists, so
    /// the action never appears without a working invocation path.
    #[must_use]
    pub fn with_clipboard_history(mut self) -> Self {
        self.actions.insert(ChromeAction::ClipboardHistory);
        self
    }

    /// Add the saved-session actions, for a backend that keeps a catalogue.
    ///
    /// Quick connect, New session, New folder and New credential profile work
    /// whenever the catalogue does. Edit, Delete and Toggle Sidebar depend on
    /// the sidebar's content and selection; the shell filters them as that
    /// changes.
    #[must_use]
    pub fn with_sessions(mut self) -> Self {
        self.actions.extend([
            ChromeAction::QuickConnect,
            ChromeAction::NewSession,
            ChromeAction::NewFolder,
            ChromeAction::NewProfile,
            ChromeAction::EditSelection,
            ChromeAction::DeleteSelection,
            ChromeAction::ToggleSidebar,
            ChromeAction::ShowSessions,
            ChromeAction::EditSession,
            ChromeAction::SendBreak,
            ChromeAction::OpenConsole,
            ChromeAction::ConnectSelected,
            ChromeAction::ConnectSession,
            ChromeAction::ConnectInNewTab,
            ChromeAction::ConnectInSplit,
            ChromeAction::DisconnectSession,
            ChromeAction::ConnectAll,
            ChromeAction::DuplicateSelection,
            ChromeAction::AddFavorite,
            ChromeAction::RemoveFavorite,
            ChromeAction::CopyHost,
            ChromeAction::NewSessionInFolder,
            ChromeAction::NewSubfolder,
            ChromeAction::RenameSelection,
            ChromeAction::ExpandAll,
            ChromeAction::CollapseAll,
            ChromeAction::SaveRecent,
            ChromeAction::RemoveRecent,
            ChromeAction::SortSessions,
            ChromeAction::RefreshSessions,
        ]);
        self
    }

    /// Add the link actions, which exist only while a context menu is open
    /// over a link. They are in no menu bar.
    #[must_use]
    pub fn with_link_actions(mut self) -> Self {
        self.actions
            .extend([ChromeAction::CopyLink, ChromeAction::OpenLink]);
        self
    }

    /// Add the serial Send Break action. Call it only while a serial tab is the
    /// active tab, so the action never appears without a working invocation path.
    #[must_use]
    pub fn with_serial(mut self) -> Self {
        self.actions.insert(ChromeAction::SendBreak);
        self
    }

    /// Add the snippets action. Call it only when snippets are kept, so the
    /// action never appears without a working invocation path.
    #[must_use]
    pub fn with_snippets(mut self) -> Self {
        self.actions.insert(ChromeAction::Snippets);
        self
    }

    /// Add the Settings action, for an application that keeps settings.
    #[must_use]
    pub fn with_settings(mut self) -> Self {
        self.actions
            .extend([ChromeAction::Settings, ChromeAction::CustomizeStatusBar]);
        self
    }

    /// Add the Host key action, for a backend that serves host-key pinning.
    #[must_use]
    pub fn with_host_keys(mut self) -> Self {
        self.actions.extend([
            ChromeAction::ShowHostKey,
            ChromeAction::TrustedHostsSettings,
        ]);
        self
    }

    /// Add the actions that open windows (New Window, Move Tab to New Window),
    /// for a host that can open one.
    #[must_use]
    pub fn with_windows(mut self) -> Self {
        self.actions
            .extend([ChromeAction::NewWindow, ChromeAction::PopOutTab]);
        self
    }

    /// Add the file browser actions, for a backend that serves SFTP.
    #[must_use]
    pub fn with_files(mut self) -> Self {
        self.actions.extend([
            ChromeAction::OpenFileBrowser,
            ChromeAction::CloseFileBrowser,
            ChromeAction::OpenSessionFiles,
        ]);
        self
    }

    /// Add the recording actions, for a backend that keeps recordings.
    #[must_use]
    pub fn with_recordings(mut self) -> Self {
        self.actions.extend([
            ChromeAction::StartRecording,
            ChromeAction::StopRecording,
            ChromeAction::RecordingsSettings,
        ]);
        self
    }

    /// The session log actions, when the backend keeps session logs.
    #[must_use]
    pub fn with_session_logs(mut self) -> Self {
        self.actions.extend([
            ChromeAction::StartSessionLog,
            ChromeAction::StopSessionLog,
            ChromeAction::SessionLogsSettings,
        ]);
        self
    }

    /// The Mapped Keys… action, for a backend that keeps mapped keys.
    #[must_use]
    pub fn with_mapped_keys(mut self) -> Self {
        self.actions.insert(ChromeAction::MappedKeysSettings);
        self
    }

    /// The AI Settings… action, for a backend that serves provider settings.
    #[must_use]
    pub fn with_ai(mut self) -> Self {
        self.actions.insert(ChromeAction::AiSettings);
        self
    }

    /// Import from `NetStacks` Terminal…, for a backend that can read the old
    /// application's database.
    #[must_use]
    pub fn with_netstacks_import(mut self) -> Self {
        self.actions.insert(ChromeAction::ImportNetStacks);
        self
    }

    /// The topology library actions, for a backend that serves the topology
    /// folder (`TOPOLOGY_EDIT`). Call it only then.
    #[must_use]
    pub fn with_topology(mut self) -> Self {
        self.actions.extend([
            ChromeAction::NewTopology,
            ChromeAction::NewTopologyFolder,
            ChromeAction::SortTopologies,
            ChromeAction::RefreshTopologies,
            ChromeAction::OpenTopologyFile,
            ChromeAction::OpenTopology,
            ChromeAction::RevealTopologies,
            ChromeAction::ExportTopologyDrawio,
            ChromeAction::ExportTopologySvg,
            ChromeAction::ExportTopologyPng,
            ChromeAction::ExportTopologyJson,
            ChromeAction::ShowTopology,
        ]);
        self
    }

    /// The session file actions, for a backend that serves them: Import
    /// Sessions…, the exports and the example CSV.
    #[must_use]
    pub fn with_data_files(mut self) -> Self {
        self.actions.extend([
            ChromeAction::ExportSessionsJson,
            ChromeAction::ExportSessionsCsv,
            ChromeAction::ImportSessions,
            ChromeAction::ImportSecureCrt,
            ChromeAction::ImportPutty,
            ChromeAction::ImportPuttyFolder,
            ChromeAction::ImportOpenSshConfig,
            ChromeAction::DownloadCsvTemplate,
            ChromeAction::ExportSession,
            ChromeAction::ExportFolder,
        ]);
        self
    }

    /// The saved layout actions, for a backend that keeps workspace state:
    /// Save Layout…, Open Layout… and Saved Layouts….
    #[must_use]
    pub fn with_workspace(mut self) -> Self {
        self.actions.extend([
            ChromeAction::SaveLayout,
            ChromeAction::OpenLayout,
            ChromeAction::SavedLayoutsSettings,
        ]);
        self
    }

    /// The multi-send actions, for a backend that serves `BULK`. Call it only
    /// then, so the actions never appear where nothing can be sent to a tab.
    #[must_use]
    pub fn with_multi_send(mut self) -> Self {
        self.actions.extend([
            ChromeAction::ToggleMultiSend,
            ChromeAction::ToggleMultiSendAll,
        ]);
        self
    }

    /// The Broadcast Command action, for a backend that serves it. Call it
    /// only then, so the action never appears where no command can be run.
    #[must_use]
    pub fn with_broadcast(mut self) -> Self {
        self.actions.insert(ChromeAction::BroadcastCommand);
        self
    }

    /// The actions of this set for which `keep` holds.
    #[must_use]
    pub fn filtered(&self, keep: impl Fn(ChromeAction) -> bool) -> Self {
        Self {
            actions: self
                .actions
                .iter()
                .copied()
                .filter(|action| keep(*action))
                .collect(),
        }
    }

    /// Add the vault actions, for a backend that keeps a vault.
    ///
    /// Which of them a window offers at a moment depends on the vault's state;
    /// the shell filters this set as that state changes.
    #[must_use]
    pub fn with_vault(mut self) -> Self {
        self.actions.extend([
            ChromeAction::CreateVault,
            ChromeAction::UnlockVault,
            ChromeAction::LockVault,
        ]);
        self
    }

    /// Build an explicit set for a data-driven chrome host or test.
    #[must_use]
    pub fn from_actions(actions: impl IntoIterator<Item = ChromeAction>) -> Self {
        Self {
            actions: actions
                .into_iter()
                .filter(|action| action.valid() && *action != ChromeAction::OpenMenu)
                .collect(),
        }
    }

    /// Whether an action is available and may be rendered.
    #[must_use]
    pub fn contains(&self, action: ChromeAction) -> bool {
        self.actions.contains(&action)
    }

    /// Iterate over available actions in stable order.
    pub fn iter(&self) -> impl Iterator<Item = ChromeAction> + '_ {
        self.actions.iter().copied()
    }
}

/// Which actions a window shows in its menus at a moment and which of them work.
///
/// The visibility rule (`docs/10` ground rules): an action of a feature the
/// window does not have is not shown; an action that exists but does not apply
/// right now (Close Tabs to the Right on the last tab, Copy with the keyboard in
/// the sidebar) is shown disabled, so a menu does not jump around.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ActionState {
    shown: ActionSet,
    enabled: BTreeSet<ChromeAction>,
    /// The toggle actions that are on now, whose labels say how to turn them off.
    on: BTreeSet<ChromeAction>,
    /// The chords the user chose in Settings > Keyboard, over the table's.
    chords: UserShortcuts,
    selection: usize,
}

impl ActionState {
    /// The actions of `shown`, each enabled when `enabled` holds for it.
    #[must_use]
    pub fn new(shown: ActionSet, enabled: impl Fn(ChromeAction) -> bool) -> Self {
        let enabled = shown.iter().filter(|action| enabled(*action)).collect();
        Self {
            shown,
            enabled,
            on: BTreeSet::new(),
            chords: UserShortcuts::default(),
            selection: 0,
        }
    }

    /// The same state with the user's chords, which menus show instead of the
    /// table's.
    #[must_use]
    pub fn with_shortcuts(mut self, chords: &UserShortcuts) -> Self {
        self.chords = chords.clone();
        self
    }

    /// The same state with the toggle actions of `on` marked as on, which
    /// their menu labels show ("Disable Multi-Send").
    #[must_use]
    pub fn with_on(mut self, on: impl IntoIterator<Item = ChromeAction>) -> Self {
        self.on = on.into_iter().collect();
        self
    }

    /// The label a menu shows for `action` in this state: a toggle names what
    /// choosing it does now, any other action as [`ChromeAction::counted_label`].
    #[must_use]
    pub fn label_of(&self, action: ChromeAction) -> SharedString {
        let on = self.on.contains(&action);
        match action {
            ChromeAction::ToggleMultiSend => SharedString::new_static(if on {
                "Disable Multi-Send"
            } else {
                "Enable Multi-Send"
            }),
            ChromeAction::ToggleMultiSendAll => SharedString::new_static(if on {
                "Disable Multi-Send on All"
            } else {
                "Enable Multi-Send on All"
            }),
            _ => action.counted_label(self.selection),
        }
    }

    /// The chord `action` has on `skin`: the user's, else the table's.
    #[must_use]
    pub fn chord(&self, action: ChromeAction, skin: Skin) -> Option<KeyChord> {
        self.chords.chord(action, skin)
    }

    /// How many sidebar rows are selected, for the labels that count them
    /// ("Delete Selected (3)").
    #[must_use]
    pub const fn with_selection(mut self, rows: usize) -> Self {
        self.selection = rows;
        self
    }

    /// How many sidebar rows are selected.
    #[must_use]
    pub const fn selection(&self) -> usize {
        self.selection
    }

    /// The actions that are shown.
    #[must_use]
    pub const fn shown(&self) -> &ActionSet {
        &self.shown
    }

    /// The shown actions that work now.
    #[must_use]
    pub fn enabled(&self) -> ActionSet {
        ActionSet {
            actions: self.enabled.clone(),
        }
    }

    /// The user's chords this state carries.
    #[must_use]
    pub const fn shortcuts(&self) -> &UserShortcuts {
        &self.chords
    }

    /// Whether `action` is shown.
    #[must_use]
    pub fn is_shown(&self, action: ChromeAction) -> bool {
        self.shown.contains(action)
    }

    /// Whether `action` is shown and works now.
    #[must_use]
    pub fn is_enabled(&self, action: ChromeAction) -> bool {
        self.enabled.contains(&action)
    }

    /// The same state without `action`, for a menu where it never applies to
    /// what was right-clicked (Edit Session… over a local shell), so the menu
    /// leaves it out rather than showing it disabled.
    #[must_use]
    pub fn hiding(mut self, action: ChromeAction) -> Self {
        self.shown = self.shown.filtered(|shown| shown != action);
        self.enabled.remove(&action);
        self
    }
}

impl From<&ActionSet> for ActionState {
    /// Every action of the set, all enabled.
    fn from(actions: &ActionSet) -> Self {
        Self::new(actions.clone(), |_| true)
    }
}

impl From<ActionSet> for ActionState {
    fn from(actions: ActionSet) -> Self {
        Self::from(&actions)
    }
}

impl From<&Self> for ActionState {
    fn from(state: &Self) -> Self {
        state.clone()
    }
}

/// A GPUI key binding and its user-visible accelerator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyChord {
    /// GPUI's key-binding syntax.
    pub gpui: &'static str,
    /// Native-looking text shown in drawn menus.
    pub display: &'static str,
    /// The key context the chord is bound in; `None` binds it everywhere.
    /// Cut is a text-field chord on Windows and GNOME, so `Ctrl+X` still
    /// reaches the terminal.
    pub context: Option<&'static str>,
}

const MAC_GO_TO: [KeyChord; GO_TO_TAB_COUNT as usize] = [
    chord("cmd-1", "⌘1"),
    chord("cmd-2", "⌘2"),
    chord("cmd-3", "⌘3"),
    chord("cmd-4", "⌘4"),
    chord("cmd-5", "⌘5"),
    chord("cmd-6", "⌘6"),
    chord("cmd-7", "⌘7"),
    chord("cmd-8", "⌘8"),
];
const CTRL_GO_TO: [KeyChord; GO_TO_TAB_COUNT as usize] = [
    chord("ctrl-1", "Ctrl+1"),
    chord("ctrl-2", "Ctrl+2"),
    chord("ctrl-3", "Ctrl+3"),
    chord("ctrl-4", "Ctrl+4"),
    chord("ctrl-5", "Ctrl+5"),
    chord("ctrl-6", "Ctrl+6"),
    chord("ctrl-7", "Ctrl+7"),
    chord("ctrl-8", "Ctrl+8"),
];

const fn chord(gpui: &'static str, display: &'static str) -> KeyChord {
    KeyChord {
        gpui,
        display,
        context: None,
    }
}

/// A chord bound only while a text field has the keyboard.
const fn field_chord(gpui: &'static str, display: &'static str) -> KeyChord {
    KeyChord {
        gpui,
        display,
        context: Some(TEXT_FIELD_CONTEXT),
    }
}

/// A chord bound only while a terminal has the keyboard, so a text field keeps
/// the key.
const fn terminal_chord(gpui: &'static str, display: &'static str) -> KeyChord {
    KeyChord {
        gpui,
        display,
        context: Some(TERMINAL_CONTEXT),
    }
}

/// A chord bound only while the sidebar's tree has the keyboard, so the
/// terminal and the text fields keep the key.
const fn sidebar_chord(gpui: &'static str, display: &'static str) -> KeyChord {
    KeyChord {
        gpui,
        display,
        context: Some(SIDEBAR_CONTEXT),
    }
}

/// Resolve one action and skin to its fixed shortcut, the one menus show.
///
/// The user can choose another for a rebindable action in Settings >
/// Keyboard ([`UserShortcuts`]); menus and key bindings use
/// [`ActionState::chord`] and [`UserShortcuts::chord`], which fall back to this.
#[must_use]
pub fn shortcut(action: ChromeAction, skin: Skin) -> Option<KeyChord> {
    match (action, skin) {
        (ChromeAction::NewTab, Skin::MacOs) => Some(chord("cmd-t", "⌘T")),
        (ChromeAction::NewTab, Skin::Windows11) => Some(chord("ctrl-t", "Ctrl+T")),
        (ChromeAction::NewTab, Skin::Gnome) => Some(chord("ctrl-shift-t", "Ctrl+Shift+T")),
        (ChromeAction::CloseTab, Skin::MacOs) => Some(chord("cmd-w", "⌘W")),
        (ChromeAction::CloseTab, Skin::Windows11) => Some(chord("ctrl-w", "Ctrl+W")),
        (ChromeAction::CloseTab, Skin::Gnome) => Some(chord("ctrl-shift-w", "Ctrl+Shift+W")),
        (ChromeAction::NextTab, Skin::MacOs) => Some(chord("cmd-shift-]", "⇧⌘]")),
        (ChromeAction::PreviousTab, Skin::MacOs) => Some(chord("cmd-shift-[", "⇧⌘[")),
        (ChromeAction::NextTab, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-tab", "Ctrl+Tab"))
        }
        (ChromeAction::PreviousTab, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-tab", "Ctrl+Shift+Tab"))
        }
        (ChromeAction::GoToTab(number @ 1..=GO_TO_TAB_COUNT), Skin::MacOs) => {
            Some(MAC_GO_TO[usize::from(number - 1)])
        }
        (ChromeAction::GoToTab(number @ 1..=GO_TO_TAB_COUNT), Skin::Windows11 | Skin::Gnome) => {
            Some(CTRL_GO_TO[usize::from(number - 1)])
        }
        (ChromeAction::GoToLastTab, Skin::MacOs) => Some(chord("cmd-9", "⌘9")),
        (ChromeAction::GoToLastTab, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-9", "Ctrl+9"))
        }
        (ChromeAction::ClipboardHistory, Skin::MacOs) => Some(chord("cmd-shift-h", "⇧⌘H")),
        (ChromeAction::ClipboardHistory, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-h", "Ctrl+Shift+H"))
        }
        (ChromeAction::Snippets, Skin::MacOs) => Some(chord("cmd-shift-s", "⇧⌘S")),
        (ChromeAction::Snippets, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-s", "Ctrl+Shift+S"))
        }
        (ChromeAction::Find, Skin::MacOs) => Some(chord("cmd-f", "⌘F")),
        (ChromeAction::Find, Skin::Windows11) => Some(chord("ctrl-f", "Ctrl+F")),
        (ChromeAction::Find, Skin::Gnome) => Some(chord("ctrl-shift-f", "Ctrl+Shift+F")),
        (ChromeAction::ToggleSidebar, Skin::MacOs) => Some(chord("cmd-b", "⌘B")),
        (ChromeAction::ToggleSidebar, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-b", "Ctrl+B"))
        }
        (ChromeAction::QuickConnect, Skin::MacOs) => Some(chord("cmd-shift-k", "⇧⌘K")),
        (ChromeAction::QuickConnect, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-k", "Ctrl+Shift+K"))
        }
        (ChromeAction::NewSession, Skin::MacOs) => Some(chord("cmd-n", "⌘N")),
        (ChromeAction::NewSession, Skin::Windows11) => Some(chord("ctrl-n", "Ctrl+N")),
        (ChromeAction::NewSession, Skin::Gnome) => Some(chord("ctrl-shift-n", "Ctrl+Shift+N")),
        (ChromeAction::FullScreen, Skin::MacOs) => Some(chord("ctrl-cmd-f", "⌃⌘F")),
        (ChromeAction::FullScreen, Skin::Windows11 | Skin::Gnome) => Some(chord("f11", "F11")),
        (ChromeAction::Minimize, Skin::MacOs) => Some(chord("cmd-m", "⌘M")),
        (ChromeAction::CloseWindow, Skin::MacOs) => Some(chord("cmd-shift-w", "⇧⌘W")),
        (ChromeAction::CloseWindow, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("alt-f4", "Alt+F4"))
        }
        (ChromeAction::Quit, Skin::MacOs) => Some(chord("cmd-q", "⌘Q")),
        (ChromeAction::Quit, Skin::Windows11 | Skin::Gnome) => Some(chord("ctrl-q", "Ctrl+Q")),
        (ChromeAction::CommandPalette, Skin::MacOs) => Some(chord("cmd-shift-p", "⇧⌘P")),
        (ChromeAction::CommandPalette, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-p", "Ctrl+Shift+P"))
        }
        (ChromeAction::Settings, Skin::MacOs) => Some(chord("cmd-,", "⌘,")),
        (ChromeAction::Settings, Skin::Windows11 | Skin::Gnome) => Some(chord("ctrl-,", "Ctrl+,")),
        (ChromeAction::ConnectSelected, Skin::MacOs) => {
            Some(sidebar_chord("cmd-shift-enter", "⇧⌘↩"))
        }
        (ChromeAction::ConnectSelected, Skin::Windows11 | Skin::Gnome) => {
            Some(sidebar_chord("ctrl-shift-enter", "Ctrl+Shift+Enter"))
        }
        (ChromeAction::RenameSelection, _) => Some(sidebar_chord("f2", "F2")),
        (ChromeAction::OpenMenu, Skin::Windows11) => Some(chord("alt", "Alt")),
        (ChromeAction::OpenMenu, Skin::Gnome) => Some(chord("f10", "F10")),
        _ => edit_shortcut(action, skin)
            .or_else(|| window_shortcut(action, skin))
            .or_else(|| pane_shortcut(action, skin))
            .or_else(|| terminal_shortcut(action, skin)),
    }
}

/// What a key does in the browser, by the skin's convention.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FilesKey {
    /// Open the selection: a folder opens, a file opens with the system's app.
    Open,
    /// Rename the selected row in place.
    Rename,
    /// Go to the folder that holds this one.
    Parent,
    /// Delete the selection, after the confirmation.
    Delete,
    /// Select every row.
    SelectAll,
    /// Show or hide the files whose names start with a dot.
    ToggleHidden,
    /// Type a path into the path bar.
    EnterPath,
}

/// The chord of `key` on `skin`, as the platform's file manager has it, in
/// GPUI's notation and as the menus print it (`docs/06` §4, `docs/11` M2-T10).
#[must_use]
pub const fn files_chord(key: FilesKey, skin: Skin) -> (&'static str, &'static str) {
    match (key, skin) {
        (FilesKey::Open, Skin::MacOs) => ("cmd-down", "⌘↓"),
        (FilesKey::Open, _) => ("enter", "Enter"),
        (FilesKey::Rename, Skin::MacOs) => ("enter", "↩"),
        (FilesKey::Rename, _) => ("f2", "F2"),
        (FilesKey::Parent, Skin::MacOs) => ("cmd-up", "⌘↑"),
        (FilesKey::Parent, Skin::Windows11) => ("alt-up", "Alt+↑"),
        (FilesKey::Parent, Skin::Gnome) => ("backspace", "Backspace"),
        (FilesKey::Delete, Skin::MacOs) => ("cmd-backspace", "⌘⌫"),
        (FilesKey::Delete, _) => ("delete", "Delete"),
        (FilesKey::SelectAll, Skin::MacOs) => ("cmd-a", "⌘A"),
        (FilesKey::SelectAll, _) => ("ctrl-a", "Ctrl+A"),
        (FilesKey::ToggleHidden, Skin::MacOs) => ("cmd-shift-.", "⇧⌘."),
        (FilesKey::ToggleHidden, _) => ("ctrl-h", "Ctrl+H"),
        (FilesKey::EnterPath, Skin::MacOs) => ("cmd-l", "⌘L"),
        (FilesKey::EnterPath, _) => ("ctrl-l", "Ctrl+L"),
    }
}

/// What `keystroke` does in the browser on `skin`, if anything.
#[must_use]
pub fn files_key(keystroke: &Keystroke, skin: Skin) -> Option<FilesKey> {
    const KEYS: [FilesKey; 7] = [
        FilesKey::Open,
        FilesKey::Rename,
        FilesKey::Parent,
        FilesKey::Delete,
        FilesKey::SelectAll,
        FilesKey::ToggleHidden,
        FilesKey::EnterPath,
    ];
    KEYS.into_iter().find(|key| {
        let Ok(chord) = Keystroke::parse(files_chord(*key, skin).0) else {
            return false;
        };
        // Shift+. arrives as `>` on some keyboards.
        let same_key = chord.key == keystroke.key
            || (chord.key == "." && chord.modifiers.shift && keystroke.key == ">");
        same_key && chord.modifiers == keystroke.modifiers
    })
}

/// The chords of the Edit menu's clipboard actions.
///
/// Windows and GNOME follow their terminals (`Ctrl+Shift+C`, `V`, `A`), so the
/// plain `Ctrl` chords stay with the device; a text field also takes the plain
/// chords ([`text_field_shortcuts`]). Cut exists only in text fields.
fn edit_shortcut(action: ChromeAction, skin: Skin) -> Option<KeyChord> {
    match (action, skin) {
        (ChromeAction::Cut, Skin::MacOs) => Some(chord("cmd-x", "⌘X")),
        (ChromeAction::Cut, Skin::Windows11 | Skin::Gnome) => Some(field_chord("ctrl-x", "Ctrl+X")),
        (ChromeAction::Copy, Skin::MacOs) => Some(chord("cmd-c", "⌘C")),
        (ChromeAction::Copy, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-c", "Ctrl+Shift+C"))
        }
        (ChromeAction::Paste, Skin::MacOs) => Some(chord("cmd-v", "⌘V")),
        (ChromeAction::Paste, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-v", "Ctrl+Shift+V"))
        }
        (ChromeAction::PasteRaw, Skin::MacOs) => Some(chord("cmd-shift-v", "⇧⌘V")),
        (ChromeAction::PasteRaw, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-alt-shift-v", "Ctrl+Alt+Shift+V"))
        }
        (ChromeAction::SelectAll, Skin::MacOs) => Some(chord("cmd-a", "⌘A")),
        (ChromeAction::SelectAll, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-a", "Ctrl+Shift+A"))
        }
        _ => None,
    }
}

/// The chords of the Window menu's window and tab actions. Close All Tabs and
/// Close Tabs to the Right are menu-only (owner, `docs/00` §16). GNOME's
/// `Ctrl+Shift+T` is New Tab, so Reopen Closed Tab adds `Alt` there. Move Tab
/// Left and Right follow iTerm2 on macOS and GNOME Terminal elsewhere.
fn window_shortcut(action: ChromeAction, skin: Skin) -> Option<KeyChord> {
    match (action, skin) {
        (ChromeAction::NewWindow, Skin::MacOs) => Some(chord("cmd-alt-n", "⌥⌘N")),
        (ChromeAction::NewWindow, Skin::Windows11) => Some(chord("ctrl-shift-n", "Ctrl+Shift+N")),
        (ChromeAction::NewWindow, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-n", "Ctrl+Shift+Alt+N"))
        }
        (ChromeAction::ReopenClosedTab, Skin::MacOs) => Some(chord("cmd-shift-t", "⇧⌘T")),
        (ChromeAction::ReopenClosedTab, Skin::Windows11) => {
            Some(chord("ctrl-shift-t", "Ctrl+Shift+T"))
        }
        (ChromeAction::ReopenClosedTab, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-t", "Ctrl+Shift+Alt+T"))
        }
        (ChromeAction::ToggleMultiSend, Skin::MacOs) => Some(chord("cmd-shift-m", "⇧⌘M")),
        (ChromeAction::ToggleMultiSend, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-m", "Ctrl+Shift+M"))
        }
        // iTerm2's chords on macOS, in the terminal only: a text field
        // selects to the line's ends with them. GNOME Terminal's elsewhere.
        (ChromeAction::MoveTabLeft, Skin::MacOs) => Some(terminal_chord("cmd-shift-left", "⇧⌘←")),
        (ChromeAction::MoveTabRight, Skin::MacOs) => Some(terminal_chord("cmd-shift-right", "⇧⌘→")),
        (ChromeAction::MoveTabLeft, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-pageup", "Ctrl+Shift+PgUp"))
        }
        (ChromeAction::MoveTabRight, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-pagedown", "Ctrl+Shift+PgDn"))
        }
        _ => None,
    }
}

/// The chords of the split-pane actions.
fn pane_shortcut(action: ChromeAction, skin: Skin) -> Option<KeyChord> {
    match (action, skin) {
        (ChromeAction::SplitHorizontal, Skin::MacOs) => Some(chord("cmd-d", "⌘D")),
        (ChromeAction::SplitVertical, Skin::MacOs) => Some(chord("cmd-shift-d", "⇧⌘D")),
        (ChromeAction::SplitHorizontal, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-d", "Ctrl+Shift+D"))
        }
        (ChromeAction::SplitVertical, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-e", "Ctrl+Shift+E"))
        }
        (ChromeAction::ClosePane, Skin::MacOs) => Some(chord("cmd-alt-w", "⌥⌘W")),
        (ChromeAction::ClosePane, Skin::Windows11) => Some(chord("ctrl-alt-w", "Ctrl+Alt+W")),
        (ChromeAction::ClosePane, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-w", "Ctrl+Shift+Alt+W"))
        }
        (ChromeAction::FocusPaneLeft, Skin::MacOs) => Some(chord("cmd-alt-left", "⌥⌘←")),
        (ChromeAction::FocusPaneRight, Skin::MacOs) => Some(chord("cmd-alt-right", "⌥⌘→")),
        (ChromeAction::FocusPaneUp, Skin::MacOs) => Some(chord("cmd-alt-up", "⌥⌘↑")),
        (ChromeAction::FocusPaneDown, Skin::MacOs) => Some(chord("cmd-alt-down", "⌥⌘↓")),
        (ChromeAction::FocusPaneLeft, Skin::Windows11) => {
            Some(chord("ctrl-alt-left", "Ctrl+Alt+←"))
        }
        (ChromeAction::FocusPaneRight, Skin::Windows11) => {
            Some(chord("ctrl-alt-right", "Ctrl+Alt+→"))
        }
        (ChromeAction::FocusPaneUp, Skin::Windows11) => Some(chord("ctrl-alt-up", "Ctrl+Alt+↑")),
        (ChromeAction::FocusPaneDown, Skin::Windows11) => {
            Some(chord("ctrl-alt-down", "Ctrl+Alt+↓"))
        }
        (ChromeAction::FocusPaneLeft, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-left", "Ctrl+Shift+Alt+←"))
        }
        (ChromeAction::FocusPaneRight, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-right", "Ctrl+Shift+Alt+→"))
        }
        (ChromeAction::FocusPaneUp, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-up", "Ctrl+Shift+Alt+↑"))
        }
        (ChromeAction::FocusPaneDown, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-down", "Ctrl+Shift+Alt+↓"))
        }
        _ => None,
    }
}

/// The chords of the terminal-area actions. Zoom follows the terminals of each
/// platform (`⌘=`, `⌘-`, `⌘0`; Ctrl elsewhere). Clear Scrollback is `⌘K` on
/// macOS only: `Ctrl+Shift+K` is Quick connect elsewhere, so it has the menu
/// and the palette there. Scroll to Top and Bottom are Shift+Home and
/// Shift+End, in the terminal only so a text field keeps them.
fn terminal_shortcut(action: ChromeAction, skin: Skin) -> Option<KeyChord> {
    match (action, skin) {
        (ChromeAction::ZoomIn, Skin::MacOs) => Some(chord("cmd-=", "⌘=")),
        (ChromeAction::ZoomOut, Skin::MacOs) => Some(chord("cmd--", "⌘-")),
        (ChromeAction::ActualSize, Skin::MacOs) => Some(chord("cmd-0", "⌘0")),
        (ChromeAction::ZoomIn, Skin::Windows11 | Skin::Gnome) => Some(chord("ctrl-=", "Ctrl+=")),
        (ChromeAction::ZoomOut, Skin::Windows11 | Skin::Gnome) => Some(chord("ctrl--", "Ctrl+-")),
        (ChromeAction::ActualSize, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-0", "Ctrl+0"))
        }
        (ChromeAction::ClearScrollback, Skin::MacOs) => Some(chord("cmd-k", "⌘K")),
        (ChromeAction::ScrollToTop, Skin::MacOs) => Some(terminal_chord("shift-home", "⇧Home")),
        (ChromeAction::ScrollToBottom, Skin::MacOs) => Some(terminal_chord("shift-end", "⇧End")),
        (ChromeAction::ScrollToTop, Skin::Windows11 | Skin::Gnome) => {
            Some(terminal_chord("shift-home", "Shift+Home"))
        }
        (ChromeAction::ScrollToBottom, Skin::Windows11 | Skin::Gnome) => {
            Some(terminal_chord("shift-end", "Shift+End"))
        }
        _ => None,
    }
}

/// Whether the host shows the menu of the macOS skin natively, in its own menu
/// bar: only macOS does. Elsewhere the skin draws the application menu in its
/// header and also binds `Ctrl+,` for Settings (`docs/06` §4).
#[must_use]
pub const fn native_menu_bar() -> bool {
    cfg!(target_os = "macos")
}

/// Second chords for an action whose first needs Shift on most keyboards:
/// `⌘+` zooms in as `⌘=` does. The macOS skin without a native menu bar
/// (`native_menu_bar`) also takes `Ctrl+,` for Settings, as the desktop may
/// keep `Super+,` for itself. Menus show only the first.
#[must_use]
pub fn alias_shortcuts(skin: Skin, native_menu_bar: bool) -> &'static [(ChromeAction, KeyChord)] {
    const MAC: [(ChromeAction, KeyChord); 1] = [(ChromeAction::ZoomIn, chord("cmd-+", "⌘+"))];
    const MAC_DRAWN: [(ChromeAction, KeyChord); 2] = [
        (ChromeAction::ZoomIn, chord("cmd-+", "⌘+")),
        (ChromeAction::Settings, chord("ctrl-,", "Ctrl+,")),
    ];
    const CTRL: [(ChromeAction, KeyChord); 1] = [(ChromeAction::ZoomIn, chord("ctrl-+", "Ctrl++"))];
    match (skin, native_menu_bar) {
        (Skin::MacOs, true) => &MAC,
        (Skin::MacOs, false) => &MAC_DRAWN,
        (Skin::Windows11 | Skin::Gnome, _) => &CTRL,
    }
}

/// The plain clipboard chords a text field also takes on Windows and GNOME,
/// where the menus show the terminal's `Ctrl+Shift` chords (`docs/06` §4).
/// macOS needs none: `⌘C`, `⌘V` and `⌘A` serve both.
#[must_use]
pub fn text_field_shortcuts(skin: Skin) -> &'static [(ChromeAction, KeyChord)] {
    const CTRL: [(ChromeAction, KeyChord); 3] = [
        (ChromeAction::Copy, field_chord("ctrl-c", "Ctrl+C")),
        (ChromeAction::Paste, field_chord("ctrl-v", "Ctrl+V")),
        (ChromeAction::SelectAll, field_chord("ctrl-a", "Ctrl+A")),
    ];
    match skin {
        Skin::MacOs => &[],
        Skin::Windows11 | Skin::Gnome => &CTRL,
    }
}

/// One item of a menu: an action as every menu shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuEntry {
    /// The action the item runs.
    pub action: ChromeAction,
    /// User-visible label.
    pub label: SharedString,
    /// Accelerator from the same table used for key bindings.
    pub accelerator: Option<KeyChord>,
    /// Whether the action works now; a disabled item is shown but cannot run.
    pub enabled: bool,
    /// Whether a separator comes before this item.
    pub separated: bool,
}

/// A named group in the full application menu tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuGroup {
    /// Top-level menu name.
    pub name: SharedString,
    /// Shown actions in display order.
    pub items: Vec<MenuEntry>,
}

/// The one place an action becomes a menu item: its label, its chord on
/// `skin` and whether it works in `state`. Every menu is built through it.
#[must_use]
pub fn menu_entry(action: ChromeAction, state: &ActionState, skin: Skin) -> MenuEntry {
    MenuEntry {
        action,
        label: state.label_of(action),
        accelerator: state.chord(action, skin),
        enabled: state.is_enabled(action),
        separated: false,
    }
}

/// The menus and their sections, in display order. A section is a run of
/// items between separators.
// One table of every menu: it grows with each action, not with branching.
#[allow(clippy::too_many_lines)]
pub(crate) fn menu_plan() -> Vec<(&'static str, Vec<Vec<ChromeAction>>)> {
    let mut tabs = vec![ChromeAction::NextTab, ChromeAction::PreviousTab];
    tabs.extend((1..=GO_TO_TAB_COUNT).map(ChromeAction::GoToTab));
    tabs.push(ChromeAction::GoToLastTab);
    vec![
        (
            "NetStacks",
            vec![vec![ChromeAction::Settings], vec![ChromeAction::Quit]],
        ),
        (
            "File",
            vec![
                vec![
                    ChromeAction::NewTab,
                    ChromeAction::QuickConnect,
                    ChromeAction::NewSession,
                ],
                vec![
                    ChromeAction::Reconnect,
                    ChromeAction::CancelReconnect,
                    ChromeAction::DisableAutoReconnect,
                    ChromeAction::DuplicateTab,
                    ChromeAction::OpenFileBrowser,
                ],
                vec![
                    ChromeAction::ImportSessions,
                    ChromeAction::ExportSessionsJson,
                    ChromeAction::ExportSessionsCsv,
                    ChromeAction::DownloadCsvTemplate,
                ],
                vec![ChromeAction::OpenTopologyFile],
                vec![ChromeAction::CloseTab],
            ],
        ),
        (
            "Edit",
            vec![
                vec![
                    ChromeAction::Cut,
                    ChromeAction::Copy,
                    ChromeAction::Paste,
                    ChromeAction::PasteRaw,
                    ChromeAction::SelectAll,
                ],
                vec![ChromeAction::ClipboardHistory, ChromeAction::Find],
            ],
        ),
        (
            "View",
            vec![
                vec![
                    ChromeAction::ToggleSidebar,
                    ChromeAction::ShowSessions,
                    ChromeAction::ShowTopology,
                    ChromeAction::FullScreen,
                ],
                vec![
                    ChromeAction::ActualSize,
                    ChromeAction::ZoomIn,
                    ChromeAction::ZoomOut,
                ],
                vec![ChromeAction::ScrollToTop, ChromeAction::ScrollToBottom],
                vec![
                    ChromeAction::ClearScrollback,
                    ChromeAction::ResetTerminal,
                    ChromeAction::Redraw,
                ],
                vec![ChromeAction::CommandPalette],
            ],
        ),
        (
            "Session",
            vec![
                vec![
                    ChromeAction::ShowSessionDetails,
                    ChromeAction::ShowHostKey,
                    ChromeAction::EditSession,
                    ChromeAction::SendBreak,
                    ChromeAction::OpenConsole,
                ],
                vec![ChromeAction::Snippets],
                vec![ChromeAction::StartRecording, ChromeAction::StopRecording],
                vec![ChromeAction::StartSessionLog, ChromeAction::StopSessionLog],
                vec![ChromeAction::ToggleMultiSend],
            ],
        ),
        (
            "Panes",
            vec![
                vec![
                    ChromeAction::SplitHorizontal,
                    ChromeAction::SplitVertical,
                    ChromeAction::SplitTwoPlusOne,
                    ChromeAction::SplitOnePlusTwo,
                ],
                vec![ChromeAction::ClosePane, ChromeAction::RemoveFromSplit],
                vec![
                    ChromeAction::FocusPaneLeft,
                    ChromeAction::FocusPaneRight,
                    ChromeAction::FocusPaneUp,
                    ChromeAction::FocusPaneDown,
                ],
                vec![
                    ChromeAction::MovePaneUp,
                    ChromeAction::MovePaneDown,
                    ChromeAction::MovePaneLeft,
                    ChromeAction::MovePaneRight,
                ],
                vec![ChromeAction::ToggleMultiSendAll],
                vec![ChromeAction::ExitSplitView, ChromeAction::CloseAllAndExit],
            ],
        ),
        (
            "Sessions",
            vec![
                vec![
                    ChromeAction::ConnectSession,
                    ChromeAction::ConnectInNewTab,
                    ChromeAction::ConnectInSplit,
                    ChromeAction::ConnectSelected,
                    ChromeAction::ConnectAll,
                    ChromeAction::DisconnectSession,
                    ChromeAction::BroadcastCommand,
                ],
                vec![
                    ChromeAction::NewFolder,
                    ChromeAction::NewSessionInFolder,
                    ChromeAction::NewSubfolder,
                    ChromeAction::NewProfile,
                ],
                vec![
                    ChromeAction::EditSelection,
                    ChromeAction::RenameSelection,
                    ChromeAction::DuplicateSelection,
                    ChromeAction::AddFavorite,
                    ChromeAction::RemoveFavorite,
                    ChromeAction::CopyHost,
                    ChromeAction::SaveRecent,
                    ChromeAction::RemoveRecent,
                    ChromeAction::DeleteSelection,
                ],
                vec![ChromeAction::ExportSession, ChromeAction::ExportFolder],
                vec![
                    ChromeAction::ExpandAll,
                    ChromeAction::CollapseAll,
                    ChromeAction::SortSessions,
                    ChromeAction::RefreshSessions,
                ],
                vec![
                    ChromeAction::NewTopology,
                    ChromeAction::NewTopologyFolder,
                    ChromeAction::RevealTopologies,
                    ChromeAction::SortTopologies,
                    ChromeAction::RefreshTopologies,
                ],
            ],
        ),
        (
            "Vault",
            vec![vec![
                ChromeAction::CreateVault,
                ChromeAction::UnlockVault,
                ChromeAction::LockVault,
            ]],
        ),
        ("AI", vec![vec![ChromeAction::AiSettings]]),
        (
            "Tools",
            vec![
                vec![
                    ChromeAction::MappedKeysSettings,
                    ChromeAction::TrustedHostsSettings,
                    ChromeAction::RecordingsSettings,
                    ChromeAction::SessionLogsSettings,
                    ChromeAction::SavedLayoutsSettings,
                ],
                vec![
                    ChromeAction::ImportSecureCrt,
                    ChromeAction::ImportPutty,
                    ChromeAction::ImportPuttyFolder,
                    ChromeAction::ImportOpenSshConfig,
                    ChromeAction::ImportNetStacks,
                ],
            ],
        ),
        (
            "Window",
            vec![
                vec![ChromeAction::NewWindow],
                vec![ChromeAction::SaveLayout, ChromeAction::OpenLayout],
                tabs,
                vec![
                    ChromeAction::CloseOtherTabs,
                    ChromeAction::CloseTabsToRight,
                    ChromeAction::CloseAllTabs,
                    ChromeAction::ReopenClosedTab,
                ],
                vec![
                    ChromeAction::MoveTabLeft,
                    ChromeAction::MoveTabRight,
                    ChromeAction::PopOutTab,
                ],
                vec![
                    ChromeAction::Minimize,
                    ChromeAction::Maximize,
                    ChromeAction::CloseWindow,
                ],
            ],
        ),
    ]
}

/// Build the complete menu tree of the shown actions, each with its enabled state.
///
/// A plain [`ActionSet`] counts as a state where every action works.
#[must_use]
pub fn menu_tree(state: impl Into<ActionState>, skin: Skin) -> Vec<MenuGroup> {
    let state = state.into();
    menu_plan()
        .into_iter()
        .filter_map(|(name, sections)| {
            let items = entries(&sections, &state, skin);
            (!items.is_empty()).then(|| MenuGroup {
                name: SharedString::new_static(name),
                items,
            })
        })
        .collect()
}

/// The shown actions of `sections` as entries, with a separator before the
/// first entry of each section that follows a section with entries.
fn entries(sections: &[Vec<ChromeAction>], state: &ActionState, skin: Skin) -> Vec<MenuEntry> {
    let mut items: Vec<MenuEntry> = Vec::new();
    for section in sections {
        let mut separated = !items.is_empty();
        for action in section
            .iter()
            .copied()
            .filter(|action| state.is_shown(*action))
        {
            items.push(MenuEntry {
                separated,
                ..menu_entry(action, state, skin)
            });
            separated = false;
        }
    }
    items
}

/// The context-menu item for a menu entry: the same label, chord and enabled
/// state as the menu bar. Choosing it sends the action to the element that
/// had the keyboard when the menu opened, as the menu bar does, so Copy in a
/// text field copies the field's selection and Copy over the terminal copies
/// the terminal's.
///
/// The item's id is the GPUI action's name. `None` for an action number
/// outside the table (`GoToTab(9)`), which no set contains.
#[must_use]
pub fn context_item(entry: &MenuEntry) -> Option<ContextMenuItem> {
    let action: Rc<dyn Action> = Rc::from(entry.action.gpui_action()?);
    let id = SharedString::new_static(action.name());
    let mut item = ContextMenuItem::entry(id, entry.label.clone(), move |window, cx| {
        window.dispatch_action(action.boxed_clone(), cx);
    })
    .with_enabled(entry.enabled);
    if entry.action == ChromeAction::DeleteSelection {
        item = item.with_danger();
    }
    if let Some(chord) = entry.accelerator {
        item = item.with_accelerator(chord.display);
    }
    Some(item)
}

/// A context menu of the shown actions of `sections`, separated as given, each
/// enabled by `state`. Actions the window does not have are left out.
#[must_use]
pub fn context_items(
    sections: &[&[ChromeAction]],
    state: &ActionState,
    skin: Skin,
) -> Vec<ContextMenuItem> {
    let sections = sections
        .iter()
        .map(|section| section.to_vec())
        .collect::<Vec<_>>();
    let mut items = Vec::new();
    for entry in entries(&sections, state, skin) {
        if let Some(item) = context_item(&entry) {
            if entry.separated {
                items.push(ContextMenuItem::separator());
            }
            items.push(item);
        }
    }
    items
}

/// Bind available shortcuts and install the full native menu description.
///
/// GPUI shows this tree natively on macOS and stores it for drawn menus on
/// Windows and Linux. Invalid static chords are returned rather than panicking.
///
/// # Errors
/// Returns GPUI's parse error if a static shortcut cannot be loaded.
pub fn install_chrome(
    cx: &mut App,
    skin: Skin,
    actions: &ActionSet,
) -> Result<(), InvalidKeystrokeError> {
    let mut bindings = Vec::new();
    let menu_control = (skin != Skin::MacOs).then_some(ChromeAction::OpenMenu);
    let user = cx
        .try_global::<UserShortcuts>()
        .cloned()
        .unwrap_or_default();
    let chords = actions
        .iter()
        .chain(menu_control)
        .filter_map(|action| user.chord(action, skin).map(|chord| (action, chord)))
        .chain(
            text_field_shortcuts(skin)
                .iter()
                .chain(alias_shortcuts(skin, native_menu_bar()))
                .copied()
                .filter(|(action, _)| actions.contains(*action)),
        );
    for (action, chord) in chords {
        if let Some(gpui_action) = action.gpui_action() {
            let context = chord.context.map(|context| {
                Rc::new(KeyBindingContextPredicate::Identifier(
                    SharedString::new_static(context),
                ))
            });
            bindings.push(KeyBinding::load(
                chord.gpui,
                gpui_action,
                context,
                false,
                None,
                cx,
            )?);
        }
    }
    cx.bind_keys(bindings);
    install_menus(cx, skin, ActionState::from(actions).with_shortcuts(&user));
    Ok(())
}

/// Use `shortcuts` from now on: replace every key binding with the table's
/// chords and the user's, and the menu bar with one that shows them. The
/// windows rebuild their own menus as they next work out their state.
///
/// # Errors
/// Returns GPUI's parse error if a chord cannot be loaded; the earlier
/// bindings are gone then, as GPUI has no way to swap them atomically.
pub fn rebind_chrome(
    cx: &mut App,
    skin: Skin,
    actions: &ActionSet,
    shortcuts: UserShortcuts,
) -> Result<(), InvalidKeystrokeError> {
    cx.set_global(shortcuts);
    cx.clear_key_bindings();
    install_chrome(cx, skin, actions)
}

/// The chords the user chose in Settings > Keyboard, for the running skin.
///
/// An entry replaces the table's chord of its action; `None` takes the
/// action's chord away. Actions without an entry keep the table's
/// ([`shortcut`]). It is a GPUI [`Global`], read by [`install_chrome`] and by
/// each window when it works out its menus.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UserShortcuts {
    overrides: BTreeMap<ChromeAction, Option<KeyChord>>,
}

impl Global for UserShortcuts {}

impl UserShortcuts {
    /// Chords for `overrides`.
    #[must_use]
    pub const fn new(overrides: BTreeMap<ChromeAction, Option<KeyChord>>) -> Self {
        Self { overrides }
    }

    /// The chord `action` has on `skin`: the user's, else the table's.
    #[must_use]
    pub fn chord(&self, action: ChromeAction, skin: Skin) -> Option<KeyChord> {
        match self.overrides.get(&action) {
            Some(chosen) => *chosen,
            None => shortcut(action, skin),
        }
    }

    /// Whether the user changed `action`'s chord.
    #[must_use]
    pub fn is_changed(&self, action: ChromeAction) -> bool {
        self.overrides.contains_key(&action)
    }

    /// The action other than `action` that `chord` already runs on `skin`
    /// among `actions`, counting the fixed chords too (a text field's
    /// clipboard chords and the second Zoom In chord), when there is one.
    #[must_use]
    pub fn conflict(
        &self,
        action: ChromeAction,
        chord: &KeyChord,
        skin: Skin,
        actions: &ActionSet,
    ) -> Option<ChromeAction> {
        self.holder(Some(action), chord, skin, actions)
    }

    /// The action that `chord` already runs on `skin` among `actions`, as
    /// [`UserShortcuts::conflict`] counts them, when there is one: what a
    /// mapped key's chord must not take (`docs/11` M2-T13).
    #[must_use]
    pub fn holder(
        &self,
        except: Option<ChromeAction>,
        chord: &KeyChord,
        skin: Skin,
        actions: &ActionSet,
    ) -> Option<ChromeAction> {
        let wanted = chord_keys(chord.gpui)?;
        let bound = actions
            .iter()
            .filter(|other| Some(*other) != except)
            .filter_map(|other| self.chord(other, skin).map(|bound| (other, bound)))
            .chain(
                text_field_shortcuts(skin)
                    .iter()
                    .chain(alias_shortcuts(skin, native_menu_bar()))
                    .copied(),
            );
        for (other, bound) in bound {
            if Some(other) != except && chord_keys(bound.gpui).as_ref() == Some(&wanted) {
                return Some(other);
            }
        }
        None
    }
}

/// A chord's modifiers and key, so two spellings of one chord compare equal.
fn chord_keys(text: &str) -> Option<(Modifiers, String)> {
    let keystroke = Keystroke::parse_with_os(text, OperatingSystem::Mac).ok()?;
    Some((keystroke.modifiers, keystroke.key))
}

/// A chord the user chose: `text` in GPUI's syntax (`cmd-shift-k`), shown
/// as `skin` prints chords and bound where `action`'s table chord is bound.
/// `None` when `text` is not a chord, or is a key with no modifier other than
/// Shift, which would take a key from the terminal.
#[must_use]
pub fn user_chord(action: ChromeAction, text: &str, skin: Skin) -> Option<KeyChord> {
    let keystroke = Keystroke::parse_with_os(text.trim(), OperatingSystem::Mac).ok()?;
    chord_for(
        context_of(action, skin),
        keystroke.modifiers,
        &keystroke.key,
        skin,
    )
}

/// The chord a key press records, or `None` for a modifier on its own, or a
/// key with no modifier other than Shift (except the function keys).
#[must_use]
pub fn recorded_chord(action: ChromeAction, keystroke: &Keystroke, skin: Skin) -> Option<KeyChord> {
    if keystroke.is_modifier_key() {
        return None;
    }
    chord_for(
        context_of(action, skin),
        keystroke.modifiers,
        &keystroke.key,
        skin,
    )
}

/// The chord text (GPUI's syntax) for a key and the modifiers held, or `None`
/// for a key with no modifier other than Shift (except the function keys),
/// which would take a key from the terminal.
fn chord_gpui(modifiers: Modifiers, key: &str) -> Option<String> {
    let function_key = key.len() > 1
        && key.starts_with('f')
        && key[1..].chars().all(|digit| digit.is_ascii_digit());
    let modified = modifiers.control || modifiers.alt || modifiers.platform;
    if key.is_empty() || !(modified || function_key) {
        return None;
    }
    let mut gpui = String::new();
    for (held, name) in [
        (modifiers.control, "ctrl-"),
        (modifiers.alt, "alt-"),
        (modifiers.shift, "shift-"),
        (modifiers.platform, "cmd-"),
    ] {
        if held {
            gpui.push_str(name);
        }
    }
    gpui.push_str(key);
    Some(gpui)
}

/// The chord a key press is, as the text a mapped key is stored under, or
/// `None` for a modifier on its own or a key [`recorded_chord`] refuses.
#[must_use]
pub fn chord_text(keystroke: &Keystroke) -> Option<String> {
    if keystroke.is_modifier_key() {
        return None;
    }
    chord_gpui(keystroke.modifiers, &keystroke.key)
}

/// The chord a key press records for a mapped key, or `None` as for
/// [`recorded_chord`]. It is bound to no key context.
#[must_use]
pub fn mapped_chord(keystroke: &Keystroke, skin: Skin) -> Option<KeyChord> {
    if keystroke.is_modifier_key() {
        return None;
    }
    chord_for(None, keystroke.modifiers, &keystroke.key, skin)
}

/// A stored mapped-key chord as `skin` shows it, or `None` when `text` is not
/// a chord.
#[must_use]
pub fn mapped_chord_from_text(text: &str, skin: Skin) -> Option<KeyChord> {
    let keystroke = Keystroke::parse_with_os(text.trim(), OperatingSystem::Mac).ok()?;
    chord_for(None, keystroke.modifiers, &keystroke.key, skin)
}

fn context_of(action: ChromeAction, skin: Skin) -> Option<&'static str> {
    shortcut(action, skin).and_then(|chord| chord.context)
}

fn chord_for(
    context: Option<&'static str>,
    modifiers: Modifiers,
    key: &str,
    skin: Skin,
) -> Option<KeyChord> {
    let gpui = chord_gpui(modifiers, key)?;
    let mut display = String::new();
    for (held, mac, other) in [
        (modifiers.control, "\u{2303}", "Ctrl+"),
        (modifiers.alt, "\u{2325}", "Alt+"),
        (modifiers.shift, "\u{21e7}", "Shift+"),
        (modifiers.platform, "\u{2318}", "Win+"),
    ] {
        if held {
            display.push_str(if skin == Skin::MacOs { mac } else { other });
        }
    }
    display.push_str(&key_label(key, skin));
    Some(KeyChord {
        gpui: intern(gpui),
        display: intern(display),
        context,
    })
}

/// How a key reads in a chord on `skin`.
fn key_label(key: &str, skin: Skin) -> String {
    let mac = skin == Skin::MacOs;
    let named = match key {
        "left" => Some("\u{2190}"),
        "right" => Some("\u{2192}"),
        "up" => Some("\u{2191}"),
        "down" => Some("\u{2193}"),
        "enter" => Some(if mac { "\u{21a9}" } else { "Enter" }),
        "tab" => Some(if mac { "\u{21e5}" } else { "Tab" }),
        "backspace" => Some(if mac { "\u{232b}" } else { "Backspace" }),
        "delete" => Some(if mac { "\u{2326}" } else { "Delete" }),
        "escape" => Some("Esc"),
        "space" => Some("Space"),
        "home" => Some("Home"),
        "end" => Some("End"),
        "pageup" => Some("PgUp"),
        "pagedown" => Some("PgDn"),
        _ => None,
    };
    named.map_or_else(|| key.to_uppercase(), str::to_owned)
}

/// Keep `text` for the rest of the run and return it as `'static`, so a user's
/// chord is a [`KeyChord`] like the table's. Each distinct text is kept once:
/// a run interns no more texts than the user records chords.
fn intern(text: String) -> &'static str {
    static INTERNED: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut interned = INTERNED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(found) = interned.get(text.as_str()) {
        return found;
    }
    let kept: &'static str = Box::leak(text.into_boxed_str());
    interned.insert(kept);
    kept
}

/// Install the full menu description for `state`, replacing the earlier one.
///
/// The shell calls this whenever which actions exist or work changes, so the
/// native menu bar shows the same items, chords and enabled states as the drawn
/// menus. On macOS the platform also asks, as a menu opens, whether the focused
/// element handles each action; the shell registers a handler only for an
/// action that is enabled, so both answers agree.
pub fn install_menus(cx: &mut App, skin: Skin, state: impl Into<ActionState>) {
    cx.set_menus(menu_tree(state, skin).into_iter().map(native_menu));
}

fn native_menu(group: MenuGroup) -> Menu {
    let mut items = Vec::new();
    for entry in group.items {
        if entry.separated {
            items.push(MenuItem::separator());
        }
        if let Some(action) = entry.action.gpui_action() {
            items.push(MenuItem::Action {
                name: entry.label,
                action,
                os_action: None,
                checked: false,
                disabled: !entry.enabled,
            });
        }
    }
    Menu::new(group.name).items(items)
}
