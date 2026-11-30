//! Capability-filtered chrome actions, native menus, and shortcuts.

use std::collections::BTreeSet;

use gpui::{Action, App, InvalidKeystrokeError, KeyBinding, Menu, MenuItem, SharedString, actions};

use crate::tokens::Skin;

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
        /// Select tab 9.
        GoToTab9,
        /// Copy the focused terminal's selection.
        CopySelection,
        /// Paste clipboard text into the focused terminal.
        Paste,
        /// Paste clipboard text without the paste-hygiene presets.
        PasteRaw,
        /// Open the clipboard history popover.
        ShowClipboardHistory,
        /// Open the focused terminal's find bar.
        Find,
        /// Toggle a sidebar that has rows.
        ToggleSidebar,
        /// Toggle full-screen mode.
        FullScreen,
        /// Minimize the window.
        Minimize,
        /// Maximize or restore the window.
        Maximize,
        /// Close the window.
        CloseWindow,
        /// Quit the application.
        Quit,
        /// Open the drawn application menu.
        OpenMenu,
        /// Reconnect the closed or failed tab.
        Reconnect,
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
        /// Move the active tab to a new window.
        PopOutTab,
        /// Open the Session details popover.
        ShowSessionDetails,
        /// Open the Host key popover.
        ShowHostKey,
        /// Edit the saved session the active tab was opened from.
        EditSession,
    ]
);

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
    /// Select a one-based tab number from 1 through 9.
    GoToTab(u8),
    /// Copy the active terminal selection.
    Copy,
    /// Paste into the active terminal.
    Paste,
    /// Paste into the active terminal without the paste-hygiene presets.
    PasteRaw,
    /// Open the clipboard history popover.
    ClipboardHistory,
    /// Open the active terminal's find bar.
    Find,
    /// Toggle the sidebar when it has content.
    ToggleSidebar,
    /// Toggle full-screen mode.
    FullScreen,
    /// Minimize the window.
    Minimize,
    /// Maximize or restore the window.
    Maximize,
    /// Close the window.
    CloseWindow,
    /// Quit the application.
    Quit,
    /// Open the Windows overflow or GNOME primary menu.
    OpenMenu,
    /// Open the active closed or failed tab's session again.
    Reconnect,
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
    /// Move the active tab to a new window.
    PopOutTab,
    /// Show the active session's details.
    ShowSessionDetails,
    /// Show the trusted host keys of the active tab's endpoint.
    ShowHostKey,
    /// Edit the saved session the active tab was opened from.
    EditSession,
}

impl ChromeAction {
    /// The user-visible action label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NewTab => "New Tab",
            Self::CloseTab => "Close Tab",
            Self::NextTab => "Next Tab",
            Self::PreviousTab => "Previous Tab",
            Self::GoToTab(_) => "Go to Tab",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::PasteRaw => "Paste Raw",
            Self::ClipboardHistory => "Clipboard History",
            Self::Find => "Find",
            Self::ToggleSidebar => "Toggle Sidebar",
            Self::FullScreen => "Full Screen",
            Self::Minimize => "Minimize",
            Self::Maximize => "Maximize",
            Self::CloseWindow => "Close Window",
            Self::Quit => "Quit NetStacks",
            Self::OpenMenu => "Application Menu",
            Self::Reconnect => "Reconnect",
            Self::CreateVault => "Create Vault…",
            Self::UnlockVault => "Unlock Vault…",
            Self::LockVault => "Lock Vault",
            Self::QuickConnect => "Quick Connect…",
            Self::NewSession => "New Session…",
            Self::NewFolder => "New Folder…",
            Self::NewProfile => "New Credential Profile…",
            Self::EditSelection => "Edit…",
            Self::DeleteSelection => "Delete…",
            Self::SplitHorizontal => "Split Horizontally",
            Self::SplitVertical => "Split Vertically",
            Self::SplitTwoPlusOne => "Split 2 + 1",
            Self::SplitOnePlusTwo => "Split 1 + 2",
            Self::ClosePane => "Close Pane",
            Self::FocusPaneLeft => "Focus Pane Left",
            Self::FocusPaneRight => "Focus Pane Right",
            Self::FocusPaneUp => "Focus Pane Up",
            Self::FocusPaneDown => "Focus Pane Down",
            Self::PopOutTab => "Move Tab to New Window",
            Self::ShowSessionDetails => "Session Details",
            Self::ShowHostKey => "Host Key",
            Self::EditSession => "Edit Session…",
        }
    }

    /// Every action, with each tab number from 1 through 9.
    #[must_use]
    pub fn every() -> Vec<Self> {
        let mut every = vec![
            Self::NewTab,
            Self::CloseTab,
            Self::NextTab,
            Self::PreviousTab,
        ];
        every.extend((1..=9).map(Self::GoToTab));
        every.extend([
            Self::Copy,
            Self::Paste,
            Self::PasteRaw,
            Self::ClipboardHistory,
            Self::Find,
            Self::ToggleSidebar,
            Self::FullScreen,
            Self::Minimize,
            Self::Maximize,
            Self::CloseWindow,
            Self::Quit,
            Self::OpenMenu,
            Self::Reconnect,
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
            Self::PopOutTab,
            Self::ShowSessionDetails,
            Self::ShowHostKey,
            Self::EditSession,
        ]);
        every
    }

    fn menu_label(self) -> SharedString {
        match self {
            Self::GoToTab(number) => SharedString::from(format!("Go to Tab {number}")),
            _ => SharedString::new_static(self.label()),
        }
    }

    fn valid(self) -> bool {
        !matches!(self, Self::GoToTab(0 | 10..=u8::MAX))
    }

    fn gpui_action(self) -> Option<Box<dyn Action>> {
        match self {
            Self::NewTab => Some(Box::new(NewTab)),
            Self::CloseTab => Some(Box::new(CloseTab)),
            Self::NextTab => Some(Box::new(NextTab)),
            Self::PreviousTab => Some(Box::new(PreviousTab)),
            Self::GoToTab(1) => Some(Box::new(GoToTab1)),
            Self::GoToTab(2) => Some(Box::new(GoToTab2)),
            Self::GoToTab(3) => Some(Box::new(GoToTab3)),
            Self::GoToTab(4) => Some(Box::new(GoToTab4)),
            Self::GoToTab(5) => Some(Box::new(GoToTab5)),
            Self::GoToTab(6) => Some(Box::new(GoToTab6)),
            Self::GoToTab(7) => Some(Box::new(GoToTab7)),
            Self::GoToTab(8) => Some(Box::new(GoToTab8)),
            Self::GoToTab(9) => Some(Box::new(GoToTab9)),
            Self::Copy => Some(Box::new(CopySelection)),
            Self::Paste => Some(Box::new(Paste)),
            Self::PasteRaw => Some(Box::new(PasteRaw)),
            Self::ClipboardHistory => Some(Box::new(ShowClipboardHistory)),
            Self::Find => Some(Box::new(Find)),
            Self::ToggleSidebar => Some(Box::new(ToggleSidebar)),
            Self::FullScreen => Some(Box::new(FullScreen)),
            Self::Minimize => Some(Box::new(Minimize)),
            Self::Maximize => Some(Box::new(Maximize)),
            Self::CloseWindow => Some(Box::new(CloseWindow)),
            Self::Quit => Some(Box::new(Quit)),
            Self::OpenMenu => Some(Box::new(OpenMenu)),
            Self::Reconnect => Some(Box::new(Reconnect)),
            Self::CreateVault => Some(Box::new(CreateVault)),
            Self::UnlockVault => Some(Box::new(UnlockVault)),
            Self::LockVault => Some(Box::new(LockVault)),
            Self::QuickConnect => Some(Box::new(QuickConnect)),
            Self::NewSession => Some(Box::new(NewSession)),
            Self::NewFolder => Some(Box::new(NewFolder)),
            Self::NewProfile => Some(Box::new(NewProfile)),
            Self::EditSelection => Some(Box::new(EditSelection)),
            Self::DeleteSelection => Some(Box::new(DeleteSelection)),
            Self::SplitHorizontal => Some(Box::new(SplitHorizontal)),
            Self::SplitVertical => Some(Box::new(SplitVertical)),
            Self::SplitTwoPlusOne => Some(Box::new(SplitTwoPlusOne)),
            Self::SplitOnePlusTwo => Some(Box::new(SplitOnePlusTwo)),
            Self::ClosePane => Some(Box::new(ClosePane)),
            Self::FocusPaneLeft => Some(Box::new(FocusPaneLeft)),
            Self::FocusPaneRight => Some(Box::new(FocusPaneRight)),
            Self::FocusPaneUp => Some(Box::new(FocusPaneUp)),
            Self::FocusPaneDown => Some(Box::new(FocusPaneDown)),
            Self::PopOutTab => Some(Box::new(PopOutTab)),
            Self::ShowSessionDetails => Some(Box::new(ShowSessionDetails)),
            Self::ShowHostKey => Some(Box::new(ShowHostKey)),
            Self::EditSession => Some(Box::new(EditSession)),
            Self::GoToTab(_) => None,
        }
    }
}

/// The actions available to one window, already filtered by capability.
#[derive(Clone, Debug, Eq, PartialEq)]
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
            ChromeAction::Copy,
            ChromeAction::Paste,
            ChromeAction::PasteRaw,
            ChromeAction::Find,
            ChromeAction::FullScreen,
            ChromeAction::Minimize,
            ChromeAction::Maximize,
            ChromeAction::CloseWindow,
            ChromeAction::Quit,
            ChromeAction::Reconnect,
            ChromeAction::SplitHorizontal,
            ChromeAction::SplitVertical,
            ChromeAction::SplitTwoPlusOne,
            ChromeAction::SplitOnePlusTwo,
            ChromeAction::ClosePane,
            ChromeAction::FocusPaneLeft,
            ChromeAction::FocusPaneRight,
            ChromeAction::FocusPaneUp,
            ChromeAction::FocusPaneDown,
            ChromeAction::ShowSessionDetails,
        ]);
        actions.extend((1..=9).map(ChromeAction::GoToTab));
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
            ChromeAction::EditSession,
        ]);
        self
    }

    /// Add the Host key action, for a backend that serves host-key pinning.
    #[must_use]
    pub fn with_host_keys(mut self) -> Self {
        self.actions.insert(ChromeAction::ShowHostKey);
        self
    }

    /// Add the action that moves a tab to a new window, for a host that can
    /// open one.
    #[must_use]
    pub fn with_windows(mut self) -> Self {
        self.actions.insert(ChromeAction::PopOutTab);
        self
    }

    /// The actions of this set for which `keep` holds.
    ///
    /// The shell uses it to drop the actions whose precondition does not hold at
    /// the moment, so menus never list one that would do nothing.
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

/// A GPUI key binding and its user-visible accelerator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyChord {
    /// GPUI's key-binding syntax.
    pub gpui: &'static str,
    /// Native-looking text shown in drawn menus.
    pub display: &'static str,
}

const MAC_GO_TO: [KeyChord; 9] = [
    chord("cmd-1", "⌘1"),
    chord("cmd-2", "⌘2"),
    chord("cmd-3", "⌘3"),
    chord("cmd-4", "⌘4"),
    chord("cmd-5", "⌘5"),
    chord("cmd-6", "⌘6"),
    chord("cmd-7", "⌘7"),
    chord("cmd-8", "⌘8"),
    chord("cmd-9", "⌘9"),
];
const CTRL_GO_TO: [KeyChord; 9] = [
    chord("ctrl-1", "Ctrl+1"),
    chord("ctrl-2", "Ctrl+2"),
    chord("ctrl-3", "Ctrl+3"),
    chord("ctrl-4", "Ctrl+4"),
    chord("ctrl-5", "Ctrl+5"),
    chord("ctrl-6", "Ctrl+6"),
    chord("ctrl-7", "Ctrl+7"),
    chord("ctrl-8", "Ctrl+8"),
    chord("ctrl-9", "Ctrl+9"),
];

const fn chord(gpui: &'static str, display: &'static str) -> KeyChord {
    KeyChord { gpui, display }
}

/// Resolve one action and skin to its fixed T8 shortcut.
///
/// Persistence and user rebinding intentionally do not exist in this packet.
#[must_use]
pub fn shortcut(action: ChromeAction, skin: Skin) -> Option<KeyChord> {
    match (action, skin) {
        (ChromeAction::NewTab, Skin::MacOs) => Some(chord("cmd-t", "⌘T")),
        (ChromeAction::NewTab, Skin::Windows11) => Some(chord("ctrl-t", "Ctrl+T")),
        (ChromeAction::NewTab, Skin::Gnome) => Some(chord("ctrl-shift-t", "Ctrl+Shift+T")),
        (ChromeAction::CloseTab, Skin::MacOs) => Some(chord("cmd-w", "⌘W")),
        (ChromeAction::CloseTab, Skin::Windows11) => Some(chord("ctrl-w", "Ctrl+W")),
        (ChromeAction::CloseTab, Skin::Gnome) => Some(chord("ctrl-shift-w", "Ctrl+Shift+W")),
        (ChromeAction::NextTab, Skin::MacOs) => Some(chord("cmd-shift-]", "⌘⇧]")),
        (ChromeAction::PreviousTab, Skin::MacOs) => Some(chord("cmd-shift-[", "⌘⇧[")),
        (ChromeAction::NextTab, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-tab", "Ctrl+Tab"))
        }
        (ChromeAction::PreviousTab, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-tab", "Ctrl+Shift+Tab"))
        }
        (ChromeAction::GoToTab(number @ 1..=9), Skin::MacOs) => {
            Some(MAC_GO_TO[usize::from(number - 1)])
        }
        (ChromeAction::GoToTab(number @ 1..=9), Skin::Windows11 | Skin::Gnome) => {
            Some(CTRL_GO_TO[usize::from(number - 1)])
        }
        (ChromeAction::Copy, Skin::MacOs) => Some(chord("cmd-c", "⌘C")),
        (ChromeAction::Copy, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-c", "Ctrl+Shift+C"))
        }
        (ChromeAction::Paste, Skin::MacOs) => Some(chord("cmd-v", "⌘V")),
        (ChromeAction::Paste, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-v", "Ctrl+Shift+V"))
        }
        (ChromeAction::PasteRaw, Skin::MacOs) => Some(chord("cmd-shift-v", "⌘⇧V")),
        (ChromeAction::PasteRaw, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-alt-shift-v", "Ctrl+Alt+Shift+V"))
        }
        (ChromeAction::ClipboardHistory, Skin::MacOs) => Some(chord("cmd-shift-h", "⌘⇧H")),
        (ChromeAction::ClipboardHistory, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-h", "Ctrl+Shift+H"))
        }
        (ChromeAction::Find, Skin::MacOs) => Some(chord("cmd-f", "⌘F")),
        (ChromeAction::Find, Skin::Windows11) => Some(chord("ctrl-f", "Ctrl+F")),
        (ChromeAction::Find, Skin::Gnome) => Some(chord("ctrl-shift-f", "Ctrl+Shift+F")),
        (ChromeAction::ToggleSidebar, Skin::MacOs) => Some(chord("cmd-b", "⌘B")),
        (ChromeAction::ToggleSidebar, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-b", "Ctrl+B"))
        }
        (ChromeAction::QuickConnect, Skin::MacOs) => Some(chord("cmd-shift-k", "⌘⇧K")),
        (ChromeAction::QuickConnect, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-k", "Ctrl+Shift+K"))
        }
        (ChromeAction::NewSession, Skin::MacOs) => Some(chord("cmd-n", "⌘N")),
        (ChromeAction::NewSession, Skin::Windows11) => Some(chord("ctrl-n", "Ctrl+N")),
        (ChromeAction::NewSession, Skin::Gnome) => Some(chord("ctrl-shift-n", "Ctrl+Shift+N")),
        (ChromeAction::FullScreen, Skin::MacOs) => Some(chord("ctrl-cmd-f", "⌃⌘F")),
        (ChromeAction::FullScreen, Skin::Windows11 | Skin::Gnome) => Some(chord("f11", "F11")),
        (ChromeAction::Minimize, Skin::MacOs) => Some(chord("cmd-m", "⌘M")),
        (ChromeAction::CloseWindow, Skin::MacOs) => Some(chord("cmd-shift-w", "⌘⇧W")),
        (ChromeAction::CloseWindow, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("alt-f4", "Alt+F4"))
        }
        (ChromeAction::Quit, Skin::MacOs) => Some(chord("cmd-q", "⌘Q")),
        (ChromeAction::Quit, Skin::Windows11 | Skin::Gnome) => Some(chord("ctrl-q", "Ctrl+Q")),
        (ChromeAction::OpenMenu, Skin::Windows11) => Some(chord("alt", "Alt")),
        (ChromeAction::OpenMenu, Skin::Gnome) => Some(chord("f10", "F10")),
        _ => pane_shortcut(action, skin),
    }
}

/// The chords of the split-pane actions.
fn pane_shortcut(action: ChromeAction, skin: Skin) -> Option<KeyChord> {
    match (action, skin) {
        (ChromeAction::SplitHorizontal, Skin::MacOs) => Some(chord("cmd-d", "⌘D")),
        (ChromeAction::SplitVertical, Skin::MacOs) => Some(chord("cmd-shift-d", "⌘⇧D")),
        (ChromeAction::SplitHorizontal, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-d", "Ctrl+Shift+D"))
        }
        (ChromeAction::SplitVertical, Skin::Windows11 | Skin::Gnome) => {
            Some(chord("ctrl-shift-e", "Ctrl+Shift+E"))
        }
        (ChromeAction::ClosePane, Skin::MacOs) => Some(chord("cmd-alt-w", "⌘⌥W")),
        (ChromeAction::ClosePane, Skin::Windows11) => Some(chord("ctrl-alt-w", "Ctrl+Alt+W")),
        (ChromeAction::ClosePane, Skin::Gnome) => {
            Some(chord("ctrl-shift-alt-w", "Ctrl+Shift+Alt+W"))
        }
        (ChromeAction::FocusPaneLeft, Skin::MacOs) => Some(chord("cmd-alt-left", "⌘⌥←")),
        (ChromeAction::FocusPaneRight, Skin::MacOs) => Some(chord("cmd-alt-right", "⌘⌥→")),
        (ChromeAction::FocusPaneUp, Skin::MacOs) => Some(chord("cmd-alt-up", "⌘⌥↑")),
        (ChromeAction::FocusPaneDown, Skin::MacOs) => Some(chord("cmd-alt-down", "⌘⌥↓")),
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

/// One executable item in a menu group.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuEntry {
    /// Available action invoked by this item.
    pub action: ChromeAction,
    /// User-visible label.
    pub label: SharedString,
    /// Accelerator from the same table used for key bindings.
    pub accelerator: Option<KeyChord>,
}

/// A named group in the full application menu tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuGroup {
    /// Top-level menu name.
    pub name: SharedString,
    /// Available actions in display order.
    pub items: Vec<MenuEntry>,
}

/// Build the complete menu tree after filtering unavailable actions.
#[must_use]
pub fn menu_tree(actions: &ActionSet, skin: Skin) -> Vec<MenuGroup> {
    let go_to = (1..=9).map(ChromeAction::GoToTab).collect::<Vec<_>>();
    let mut window = vec![ChromeAction::NextTab, ChromeAction::PreviousTab];
    window.extend(go_to);
    window.extend([
        ChromeAction::PopOutTab,
        ChromeAction::Minimize,
        ChromeAction::Maximize,
        ChromeAction::CloseWindow,
    ]);
    [
        menu_group("NetStacks", actions, skin, &[ChromeAction::Quit]),
        menu_group(
            "File",
            actions,
            skin,
            &[
                ChromeAction::NewTab,
                ChromeAction::QuickConnect,
                ChromeAction::NewSession,
                ChromeAction::Reconnect,
                ChromeAction::CloseTab,
            ],
        ),
        menu_group(
            "Session",
            actions,
            skin,
            &[
                ChromeAction::ShowSessionDetails,
                ChromeAction::ShowHostKey,
                ChromeAction::EditSession,
            ],
        ),
        menu_group(
            "Panes",
            actions,
            skin,
            &[
                ChromeAction::SplitHorizontal,
                ChromeAction::SplitVertical,
                ChromeAction::SplitTwoPlusOne,
                ChromeAction::SplitOnePlusTwo,
                ChromeAction::ClosePane,
                ChromeAction::FocusPaneLeft,
                ChromeAction::FocusPaneRight,
                ChromeAction::FocusPaneUp,
                ChromeAction::FocusPaneDown,
            ],
        ),
        menu_group(
            "Sessions",
            actions,
            skin,
            &[
                ChromeAction::NewFolder,
                ChromeAction::NewProfile,
                ChromeAction::EditSelection,
                ChromeAction::DeleteSelection,
            ],
        ),
        menu_group(
            "Vault",
            actions,
            skin,
            &[
                ChromeAction::CreateVault,
                ChromeAction::UnlockVault,
                ChromeAction::LockVault,
            ],
        ),
        menu_group(
            "Edit",
            actions,
            skin,
            &[
                ChromeAction::Copy,
                ChromeAction::Paste,
                ChromeAction::PasteRaw,
                ChromeAction::ClipboardHistory,
                ChromeAction::Find,
            ],
        ),
        menu_group(
            "View",
            actions,
            skin,
            &[ChromeAction::ToggleSidebar, ChromeAction::FullScreen],
        ),
        menu_group("Window", actions, skin, &window),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn menu_group(
    name: &'static str,
    actions: &ActionSet,
    skin: Skin,
    planned: &[ChromeAction],
) -> Option<MenuGroup> {
    let items = planned
        .iter()
        .copied()
        .filter(|action| actions.contains(*action))
        .map(|action| MenuEntry {
            action,
            label: action.menu_label(),
            accelerator: shortcut(action, skin),
        })
        .collect::<Vec<_>>();
    (!items.is_empty()).then(|| MenuGroup {
        name: SharedString::new_static(name),
        items,
    })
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
    for action in actions.iter().chain(menu_control) {
        if let (Some(chord), Some(gpui_action)) = (shortcut(action, skin), action.gpui_action()) {
            bindings.push(KeyBinding::load(
                chord.gpui,
                gpui_action,
                None,
                false,
                None,
                cx,
            )?);
        }
    }
    cx.bind_keys(bindings);
    install_menus(cx, skin, actions);
    Ok(())
}

/// Install the full menu description for `actions`, replacing the earlier one.
///
/// The shell calls this when the vault or a tab changes which actions work, so
/// a native menu never lists an action that would do nothing.
pub fn install_menus(cx: &mut App, skin: Skin, actions: &ActionSet) {
    cx.set_menus(menu_tree(actions, skin).into_iter().map(native_menu));
}

fn native_menu(group: MenuGroup) -> Menu {
    Menu::new(group.name).items(group.items.into_iter().filter_map(|entry| {
        entry.action.gpui_action().map(|action| MenuItem::Action {
            name: entry.label,
            action,
            os_action: None,
            checked: false,
            disabled: false,
        })
    }))
}
