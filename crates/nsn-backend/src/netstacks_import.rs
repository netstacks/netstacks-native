//! Importing from `NetStacks Terminal`, the old application (`docs/11` M2-T17).
//!
//! The old app's database is found by its own rules, copied and read
//! read-only. Its encrypted values are decrypted with the old master password
//! and written straight into the new vault; no decrypted value comes back
//! through this interface. Every call runs on the runtime.

use std::path::PathBuf;

use async_trait::async_trait;
use nsn_core::{BackendError, Secret};

/// The `InvalidInput` field that names a wrong old master password.
pub const OLD_PASSWORD_FIELD: &str = "old master password";

/// The kinds of thing an import brings over, in the order the dialogs list them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportItem {
    /// Session folders, with their hierarchy.
    Folders,
    /// Credential profiles, and the secrets they hold.
    CredentialProfiles,
    /// Global jump hosts.
    JumpHosts,
    /// Saved sessions, with their port forwards.
    Sessions,
    /// Standalone tunnels.
    Tunnels,
    /// Snippets.
    Snippets,
    /// Highlight rules.
    HighlightRules,
    /// Mapped keys.
    MappedKeys,
    /// API keys.
    ApiKeys,
    /// Keyboard shortcuts the user changed.
    Shortcuts,
    /// Host keys the old app wrote to `~/.ssh/known_hosts`.
    HostKeys,
}

impl ImportItem {
    /// Every item, in listing order.
    pub const ALL: [Self; 11] = [
        Self::Folders,
        Self::CredentialProfiles,
        Self::JumpHosts,
        Self::Sessions,
        Self::Tunnels,
        Self::Snippets,
        Self::HighlightRules,
        Self::MappedKeys,
        Self::ApiKeys,
        Self::Shortcuts,
        Self::HostKeys,
    ];

    /// The plural name shown in the dialogs.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Folders => "Folders",
            Self::CredentialProfiles => "Credential profiles",
            Self::JumpHosts => "Jump hosts",
            Self::Sessions => "Sessions",
            Self::Tunnels => "Tunnels",
            Self::Snippets => "Snippets",
            Self::HighlightRules => "Highlight rules",
            Self::MappedKeys => "Mapped keys",
            Self::ApiKeys => "API keys",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::HostKeys => "Trusted host keys",
        }
    }
}

/// What an old database holds, found after the old master password opened it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetStacksPreview {
    /// The database that was read.
    pub path: PathBuf,
    /// How many of each item it holds, items it holds none of left out.
    pub found: Vec<(ImportItem, usize)>,
    /// How many of those rows are here already, by identifier. An import
    /// skips them.
    pub existing: usize,
    /// What an import leaves out, one line each.
    pub not_imported: Vec<String>,
}

impl NetStacksPreview {
    /// How many rows the database holds in all.
    #[must_use]
    pub fn total(&self) -> usize {
        self.found.iter().map(|(_, count)| count).sum()
    }
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetStacksReport {
    /// How many of each item were created, items with none left out.
    pub created: Vec<(ImportItem, usize)>,
    /// How many rows were skipped because their identifier exists here.
    pub skipped: usize,
    /// What was left out, one line each.
    pub not_imported: Vec<String>,
    /// Rows skipped and values changed, one line each.
    pub warnings: Vec<String>,
}

impl NetStacksReport {
    /// How many rows were created in all.
    #[must_use]
    pub fn total(&self) -> usize {
        self.created.iter().map(|(_, count)| count).sum()
    }
}

/// Import from `NetStacks Terminal`.
///
/// The database is only read, from a private copy that is removed afterwards;
/// the old files are never opened for writing. A password is taken as a
/// [`Secret`] and decryption runs off the UI thread.
#[async_trait]
pub trait NetStacksImport: Send + Sync {
    /// The old database, by the old app's order: `NETSTACKS_DB_PATH`,
    /// `db_path` in its `config.json`, then `netstacks.db` in its data folder.
    async fn find_database(&self) -> Option<PathBuf>;

    /// The database to offer at the first run: only when no vault exists, the
    /// catalogue is empty, an old database is found and the offer was not
    /// declined before.
    async fn first_run_offer(&self) -> Result<Option<PathBuf>, BackendError>;

    /// Remember that the first-run offer was declined, so it is not made again.
    async fn decline_offer(&self) -> Result<(), BackendError>;

    /// Open the database at `source` with the old master password and say what
    /// it holds. A wrong password is `InvalidInput` naming [`OLD_PASSWORD_FIELD`].
    async fn preview(
        &self,
        source: PathBuf,
        password: Secret<String>,
    ) -> Result<NetStacksPreview, BackendError>;

    /// Import the database at `source`. The vault must exist and be unlocked:
    /// `VaultLocked` when it is locked, `NotFound` of the `vault` when it does
    /// not exist, and nothing is changed in either case. A row whose
    /// identifier exists is skipped; running it again adds nothing.
    async fn import(
        &self,
        source: PathBuf,
        password: Secret<String>,
    ) -> Result<NetStacksReport, BackendError>;
}

/// The action each old keybinding id maps to, as the id of the action in the
/// shortcut settings (`keyboard.<skin>.<action>`). An old id missing here has no
/// counterpart (or cannot be rebound) and is reported, not imported.
pub const OLD_KEYBINDING_ACTIONS: [(&str, &str); 18] = [
    ("newTerminal", "NewTab"),
    ("newSession", "NewSession"),
    ("closeTab", "CloseTab"),
    ("closeAllTabs", "CloseAllTabs"),
    ("reopenClosedTab", "ReopenClosedTab"),
    ("quickConnect", "QuickConnect"),
    ("commandPalette", "ShowCommandPalette"),
    ("findInTerminal", "Find"),
    ("toggleSidebar", "ToggleSidebar"),
    ("nextTab", "NextTab"),
    ("previousTab", "PreviousTab"),
    ("toggleMultiSend", "ToggleMultiSend"),
    ("reconnect", "Reconnect"),
    ("settings", "OpenSettings"),
    ("zoomIn", "ZoomIn"),
    ("zoomOut", "ZoomOut"),
    ("zoomReset", "ActualSize"),
    ("clipboardHistory", "ShowClipboardHistory"),
];

/// The shortcut text (`ctrl-shift-1`, `cmd-,`) of an old binding such as
/// `Ctrl+Shift+1` or `Cmd+,`. `mac` says which of the old app's two spellings
/// it is: `Cmd` and `Meta` mean the Command key there and are refused
/// elsewhere. `None` when the binding names no key, or one this app has no name
/// for.
#[must_use]
pub fn chord_from_old(binding: &str, mac: bool) -> Option<String> {
    let (mut ctrl, mut alt, mut shift, mut command) = (false, false, false, false);
    let mut parts = binding.split('+').map(str::trim).collect::<Vec<_>>();
    let key = parts.pop().filter(|key| !key.is_empty())?;
    for modifier in parts {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "cmd" | "meta" if mac => command = true,
            _ => return None,
        }
    }
    let lower = key.to_ascii_lowercase();
    let key = match lower.as_str() {
        "return" | "enter" => "enter",
        "esc" | "escape" => "escape",
        "space" | " " => "space",
        "tab" | "backspace" | "delete" | "home" | "end" | "pageup" | "pagedown" | "insert" => {
            lower.as_str()
        }
        "arrowup" | "up" => "up",
        "arrowdown" | "down" => "down",
        "arrowleft" | "left" => "left",
        "arrowright" | "right" => "right",
        other if other.chars().count() == 1 => other,
        other
            if other.starts_with('f')
                && other[1..]
                    .parse::<u8>()
                    .is_ok_and(|n| (1..=24).contains(&n)) =>
        {
            other
        }
        _ => return None,
    };
    let mut text = String::new();
    for (on, name) in [
        (ctrl, "ctrl"),
        (alt, "alt"),
        (shift, "shift"),
        (command, "cmd"),
    ] {
        if on {
            text.push_str(name);
            text.push('-');
        }
    }
    text.push_str(key);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_bindings_become_shortcut_text() {
        assert_eq!(
            chord_from_old("Ctrl+Shift+1", false).as_deref(),
            Some("ctrl-shift-1")
        );
        assert_eq!(
            chord_from_old("Cmd+Shift+K", true).as_deref(),
            Some("shift-cmd-k")
        );
        assert_eq!(chord_from_old("Cmd+,", true).as_deref(), Some("cmd-,"));
        assert_eq!(
            chord_from_old("Ctrl+Alt+Enter", false).as_deref(),
            Some("ctrl-alt-enter")
        );
        assert_eq!(
            chord_from_old("Ctrl+ArrowUp", false).as_deref(),
            Some("ctrl-up")
        );
        assert_eq!(chord_from_old("Ctrl+F5", false).as_deref(), Some("ctrl-f5"));
    }

    #[test]
    fn a_binding_with_no_key_or_a_foreign_modifier_is_refused() {
        assert_eq!(chord_from_old("", false), None);
        assert_eq!(chord_from_old("Ctrl+", false), None);
        assert_eq!(chord_from_old("Cmd+K", false), None);
        assert_eq!(chord_from_old("Hyper+K", true), None);
        assert_eq!(chord_from_old("Ctrl+Nonsense", false), None);
    }

    #[test]
    fn the_keybinding_table_names_each_old_id_once() {
        let mut ids = OLD_KEYBINDING_ACTIONS.map(|(old, _)| old).to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), OLD_KEYBINDING_ACTIONS.len());
    }
}
