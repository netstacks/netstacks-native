//! The command palette's data: what it lists, how it ranks and what it remembers.
//!
//! The commands come from the action model ([`menu_plan`] and
//! [`menu_entry`]), so the palette lists exactly the enabled items of the
//! menus, with their labels and their chords, and cannot disagree with them
//! (`docs/06` §10). Saved sessions come from the catalogue. Nothing here
//! touches the window: the [`PaletteDialog`](crate::dialogs::PaletteDialog)
//! draws it.
//!
//! # Ranking
//!
//! Every word of the query must match the label, the start of a session's host
//! or the name of its group.
//! A word scores by how it matches, best first: the whole label, the label's
//! start, the start of a word of the label, any substring, then letters in
//! order (`ntb` finds New Tab). A used item gains a bonus that is smaller than
//! the gap between two kinds of match, so use orders items that match alike
//! and never lifts a weaker kind of match over a stronger one.

use std::collections::VecDeque;

use gpui::{App, Global, SharedString};

use crate::sessions_source::CatalogData;
use crate::settings::{Kind, Registry, Section, Served};
use crate::skin::actions::menu_plan;
use crate::skin::{ActionState, ChromeAction, menu_entry};
use crate::tokens::Skin;
use crate::widgets::IconName;
use nsn_backend::SavedLayoutInfo;
use nsn_core::HostKeyRecord;

/// How many used items the palette remembers, and keeps between runs.
const HISTORY_LIMIT: usize = 50;

/// How many recent items the empty palette shows.
const RECENT_LIMIT: usize = 8;

/// The bonus of the most recently used item; each older one gets
/// [`HISTORY_STEP`] less, down to [`HISTORY_FLOOR`].
const HISTORY_TOP: i32 = 120;
const HISTORY_STEP: i32 = 10;
const HISTORY_FLOOR: i32 = 30;

// The bonus stays below the 150 between two kinds of match.
const _: () = assert!(HISTORY_TOP < 150);

/// The fewest letters of a word that may match as letters in order; shorter
/// words match only as a whole, a start or a substring, or every command
/// would match two letters.
const MIN_IN_ORDER: usize = 3;

/// The weakest match of a session's endpoint that counts: its start, so that
/// `net` does not find every host of a domain.
const DETAIL_FLOOR: i32 = 750;

/// The bonus of a connection the catalogue lists as recent.
const CONNECTION_BONUS: i32 = 60;

/// The commands the empty palette offers after the recent items.
const COMMON: [ChromeAction; 10] = [
    ChromeAction::NewTab,
    ChromeAction::QuickConnect,
    ChromeAction::NewSession,
    ChromeAction::Find,
    ChromeAction::SplitHorizontal,
    ChromeAction::SplitVertical,
    ChromeAction::ClipboardHistory,
    ChromeAction::ToggleSidebar,
    ChromeAction::Reconnect,
    ChromeAction::FullScreen,
];

/// The heading a row of the palette sits under.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Group {
    /// Items used lately and connections the catalogue lists as recent.
    Recent,
    /// The File menu's commands, and what creates sessions and folders.
    File,
    /// The Edit menu's commands.
    Edit,
    /// The View menu's commands.
    View,
    /// The Session menu's commands, and the vault.
    Session,
    /// Windows, panes and tab management.
    Window,
    /// Moving between tabs and panes.
    Navigation,
    /// Saved sessions.
    Sessions,
    /// The Tools menu's commands.
    Tools,
    /// Settings pages and the rows of a page.
    Settings,
    /// The hosts whose keys are trusted.
    TrustedHosts,
    /// Saved layouts.
    Layouts,
    /// Topologies of the library.
    Topologies,
}

impl Group {
    /// The heading's text.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::File => "File",
            Self::Edit => "Edit",
            Self::View => "View",
            Self::Session => "Session",
            Self::Window => "Window",
            Self::Navigation => "Navigation",
            Self::Sessions => "Sessions",
            Self::Tools => "Tools",
            Self::Settings => "Settings",
            Self::TrustedHosts => "Trusted hosts",
            Self::Layouts => "Layouts",
            Self::Topologies => "Topologies",
        }
    }
}

/// What a row stands for, and what the palette remembers of it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ItemKey {
    /// A command of the action model.
    Action(ChromeAction),
    /// A saved session, by id.
    Session(String),
    /// A page of the settings window.
    SettingsPage(Section),
    /// One row of the settings window, by its key.
    Setting(String),
    /// A trusted host, as `host:port`.
    TrustedHost(String),
    /// A saved layout, by id.
    Layout(String),
    /// A topology of the library, by its library path.
    Topology(String),
}

/// What a persisted history entry starts with for a command.
const ACTION_PREFIX: &str = "action:";
/// What a persisted history entry starts with for a saved session.
const SESSION_PREFIX: &str = "session:";

impl ItemKey {
    /// What the history keeps of this row: a command's id or a session's id,
    /// never typed text. The other rows are not remembered.
    #[must_use]
    pub fn persisted(&self) -> Option<String> {
        match self {
            Self::Action(action) => action.id().map(|id| format!("{ACTION_PREFIX}{id}")),
            Self::Session(id) => Some(format!("{SESSION_PREFIX}{id}")),
            Self::SettingsPage(_)
            | Self::Setting(_)
            | Self::TrustedHost(_)
            | Self::Layout(_)
            | Self::Topology(_) => None,
        }
    }

    /// The row a persisted history entry names, or none for an entry that
    /// means nothing now (a command a newer or older build lacks).
    #[must_use]
    pub fn from_persisted(entry: &str) -> Option<Self> {
        if let Some(id) = entry.strip_prefix(ACTION_PREFIX) {
            return ChromeAction::every()
                .into_iter()
                .find(|action| action.id() == Some(id))
                .map(Self::Action);
        }
        entry
            .strip_prefix(SESSION_PREFIX)
            .filter(|id| !id.is_empty())
            .map(|id| Self::Session(id.to_owned()))
    }
}

/// One thing the palette can list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    /// What choosing the row does.
    pub key: ItemKey,
    /// The row's name: the menu label, or the session's name.
    pub label: SharedString,
    /// For a session, its endpoint; searched at half weight.
    pub detail: Option<SharedString>,
    /// The command's chord on this skin, as menus show it.
    pub chord: Option<&'static str>,
    /// The icon the command has, if it has one.
    pub icon: Option<IconName>,
    /// The heading the row sits under.
    pub group: Group,
}

/// A row to show: an item and the heading it sits under now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hit {
    /// Index into the palette's items.
    pub item: usize,
    /// The heading: [`Group::Recent`] for a recent item, else the item's own.
    pub group: Group,
}

/// The commands that exist and work now, as the menus list them.
///
/// `state` is the menus' state ([`crate::shell::ShellView::menu_state`]); an
/// action that is not shown, or is shown disabled, is not here. The palette's
/// own command is left out: it is open.
#[must_use]
pub fn commands(state: &ActionState, skin: Skin) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for (menu, sections) in menu_plan() {
        for action in sections.into_iter().flatten() {
            let key = ItemKey::Action(action);
            if matches!(
                action,
                ChromeAction::CommandPalette | ChromeAction::OpenLayout
            ) || !state.is_enabled(action)
                || items.iter().any(|item| item.key == key)
            {
                continue;
            }
            let entry = menu_entry(action, state, skin);
            items.push(Item {
                key,
                label: entry.label,
                detail: None,
                chord: entry.accelerator.map(|chord| chord.display),
                icon: icon_of(action),
                group: group_of(menu, action),
            });
        }
    }
    items
}

/// The saved sessions of the catalogue, in the catalogue's order.
#[must_use]
pub fn sessions(data: &CatalogData) -> Vec<Item> {
    data.snapshot
        .sessions
        .iter()
        .map(|session| Item {
            key: ItemKey::Session(session.id.clone()),
            label: SharedString::from(session.name.clone()),
            detail: session.host.as_ref().map(|host| {
                SharedString::from(match session.port {
                    Some(port) => format!("{host}:{port}"),
                    None => host.clone(),
                })
            }),
            chord: None,
            icon: Some(IconName::Idle),
            group: Group::Sessions,
        })
        .collect()
}

/// The pages and rows of the settings window that `served` leaves in it. A
/// shortcut is a command of its own, so it is not listed twice.
#[must_use]
pub fn settings(registry: &Registry, served: Served) -> Vec<Item> {
    let pages = Section::ALL
        .into_iter()
        .filter(|section| served.serves(*section))
        .map(|section| Item {
            key: ItemKey::SettingsPage(section),
            label: SharedString::new_static(section.label()),
            detail: Some(SharedString::new_static("Settings page")),
            chord: None,
            icon: Some(section.icon()),
            group: Group::Settings,
        });
    let rows = registry
        .all()
        .iter()
        .filter(|setting| served.serves(setting.section) && !matches!(setting.kind, Kind::Chord(_)))
        .map(|setting| Item {
            key: ItemKey::Setting(setting.key.to_string()),
            label: setting.label.clone(),
            detail: Some(SharedString::from(format!(
                "{} · {}",
                setting.section.label(),
                setting.group
            ))),
            chord: None,
            icon: Some(setting.section.icon()),
            group: Group::Settings,
        });
    pages.chain(rows).collect()
}

/// The trusted hosts, one row for each host and port whatever its keys.
#[must_use]
pub fn trusted_hosts(keys: &[HostKeyRecord]) -> Vec<Item> {
    let mut seen: Vec<String> = Vec::new();
    let mut items = Vec::new();
    for key in keys {
        let endpoint = format!("{}:{}", key.endpoint_host, key.endpoint_port);
        if seen.contains(&endpoint) {
            continue;
        }
        seen.push(endpoint.clone());
        items.push(Item {
            key: ItemKey::TrustedHost(endpoint),
            label: SharedString::from(key.endpoint_host.clone()),
            detail: Some(SharedString::from(format!(
                "Trusted host key · port {}",
                key.endpoint_port
            ))),
            chord: None,
            icon: Some(IconName::Shield),
            group: Group::TrustedHosts,
        });
    }
    items
}

/// What the label of a layout's row starts with, and what Open Layout… searches
/// for, so that the palette shows exactly the layouts.
pub const LAYOUT_LABEL: &str = "Open Layout: ";

/// The saved layouts, each a row that opens it in a new window.
#[must_use]
pub fn layouts(saved: &[SavedLayoutInfo]) -> Vec<Item> {
    saved
        .iter()
        .map(|layout| Item {
            key: ItemKey::Layout(layout.id.clone()),
            label: SharedString::from(format!("{LAYOUT_LABEL}{}", layout.name)),
            detail: Some(SharedString::new_static("Saved layout")),
            chord: None,
            icon: Some(IconName::Split),
            group: Group::Layouts,
        })
        .collect()
}

/// The topologies of the library, each a row that opens it in a tab.
#[must_use]
pub fn topologies(listing: &nsn_topology::LibraryListing) -> Vec<Item> {
    listing
        .topologies
        .iter()
        .map(|entry| Item {
            key: ItemKey::Topology(entry.path.clone()),
            label: SharedString::from(entry.name.clone()),
            detail: Some(SharedString::from(if entry.folder.is_empty() {
                "Topology".to_owned()
            } else {
                format!("Topology in {}", entry.folder)
            })),
            chord: None,
            icon: Some(IconName::File),
            group: Group::Topologies,
        })
        .collect()
}

/// The group of `action`, which the menu named `menu` lists.
fn group_of(menu: &str, action: ChromeAction) -> Group {
    match (menu, action) {
        (
            _,
            ChromeAction::NextTab
            | ChromeAction::PreviousTab
            | ChromeAction::GoToTab(_)
            | ChromeAction::GoToLastTab
            | ChromeAction::FocusPaneLeft
            | ChromeAction::FocusPaneRight
            | ChromeAction::FocusPaneUp
            | ChromeAction::FocusPaneDown,
        ) => Group::Navigation,
        ("Edit", _) => Group::Edit,
        ("View", _) => Group::View,
        ("Session" | "Vault", _) => Group::Session,
        ("Window" | "Panes", _) => Group::Window,
        ("Tools", _) => Group::Tools,
        _ => Group::File,
    }
}

/// The icon a command has on the chrome's buttons, if it has one.
const fn icon_of(action: ChromeAction) -> Option<IconName> {
    match action {
        ChromeAction::NewTab => Some(IconName::Plus),
        ChromeAction::Find => Some(IconName::Search),
        ChromeAction::Copy => Some(IconName::Copy),
        ChromeAction::Paste | ChromeAction::PasteRaw => Some(IconName::Paste),
        ChromeAction::ClipboardHistory => Some(IconName::History),
        ChromeAction::ToggleSidebar => Some(IconName::Sidebar),
        ChromeAction::FullScreen => Some(IconName::FullScreen),
        ChromeAction::Minimize => Some(IconName::Minimize),
        ChromeAction::Maximize => Some(IconName::Maximize),
        ChromeAction::Reconnect | ChromeAction::SendBreak => Some(IconName::Reconnect),
        ChromeAction::OpenConsole => Some(IconName::Terminal),
        ChromeAction::QuickConnect => Some(IconName::QuickConnect),
        ChromeAction::NewSession => Some(IconName::NewSession),
        ChromeAction::ShowSessionDetails => Some(IconName::Info),
        ChromeAction::ShowHostKey => Some(IconName::Key),
        ChromeAction::LockVault | ChromeAction::CreateVault => Some(IconName::Lock),
        ChromeAction::UnlockVault => Some(IconName::Unlock),
        ChromeAction::SplitHorizontal
        | ChromeAction::SplitVertical
        | ChromeAction::SplitTwoPlusOne
        | ChromeAction::SplitOnePlusTwo => Some(IconName::Split),
        ChromeAction::CommandPalette => Some(IconName::Command),
        _ => None,
    }
}

/// The items the user chose lately, newest first, for every window of the
/// application. It is kept in memory only.
#[derive(Default)]
pub struct History {
    used: VecDeque<ItemKey>,
}

impl Global for History {}

impl History {
    /// Remember that `key` was just chosen. Only a command or a session is
    /// remembered ([`ItemKey::persisted`]).
    pub fn record(cx: &mut App, key: ItemKey) {
        if key.persisted().is_none() {
            return;
        }
        let history = cx.default_global::<Self>();
        history.used.retain(|used| *used != key);
        history.used.push_front(key);
        history.used.truncate(HISTORY_LIMIT);
    }

    /// The remembered items, newest first.
    #[must_use]
    pub fn used(cx: &App) -> Vec<ItemKey> {
        cx.try_global::<Self>()
            .map_or_default(|history| history.used.iter().cloned().collect())
    }

    /// What is kept between runs: the ids of the remembered commands and
    /// sessions as a JSON list, newest first, and nothing that was typed.
    #[must_use]
    pub fn encoded(cx: &App) -> String {
        let entries: Vec<String> = Self::used(cx)
            .iter()
            .filter_map(ItemKey::persisted)
            .collect();
        serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Replace the remembered items with those of `stored`, as
    /// [`History::encoded`] wrote them. Damaged text and entries that name
    /// nothing now are dropped.
    pub fn restore(cx: &mut App, stored: &str) {
        let entries: Vec<String> = serde_json::from_str(stored).unwrap_or_default();
        let mut used: VecDeque<ItemKey> = VecDeque::new();
        for key in entries
            .iter()
            .filter_map(|entry| ItemKey::from_persisted(entry))
        {
            if !used.contains(&key) {
                used.push_back(key);
            }
        }
        used.truncate(HISTORY_LIMIT);
        cx.default_global::<Self>().used = used;
    }
}

/// The bonus of an item for how lately it was used.
fn recency_bonus(key: &ItemKey, used: &[ItemKey]) -> i32 {
    used.iter()
        .position(|candidate| candidate == key)
        .map_or(0, |position| {
            let steps = i32::try_from(position).unwrap_or(i32::MAX);
            (HISTORY_TOP - HISTORY_STEP.saturating_mul(steps)).max(HISTORY_FLOOR)
        })
}

/// What the palette shows for `query`, in display order.
///
/// `used` is the history, newest first ([`History::used`]); `connections` are
/// the ids of the sessions the catalogue lists as recent, newest first.
#[must_use]
pub fn search(items: &[Item], query: &str, used: &[ItemKey], connections: &[String]) -> Vec<Hit> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return suggestions(items, used, connections);
    }
    let mut scored: Vec<(usize, i32)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let score = score_item(item, &words)?;
            let connection = match &item.key {
                ItemKey::Session(id) if connections.contains(id) => CONNECTION_BONUS,
                _ => 0,
            };
            let bonus = recency_bonus(&item.key, used).max(connection);
            Some((index, score + bonus))
        })
        .collect();
    // Best first; equal scores go alphabetically.
    scored.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| {
                items[a.0]
                    .label
                    .to_lowercase()
                    .cmp(&items[b.0].label.to_lowercase())
            })
            .then(a.0.cmp(&b.0))
    });
    // A group sits where its best row would, so the first row is the best match.
    let mut groups: Vec<(Group, i32)> = Vec::new();
    for (index, score) in &scored {
        let group = items[*index].group;
        if !groups.iter().any(|(seen, _)| *seen == group) {
            groups.push((group, *score));
        }
    }
    groups.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    groups
        .into_iter()
        .flat_map(|(group, _)| {
            scored
                .iter()
                .filter(move |(index, _)| items[*index].group == group)
                .map(move |(index, _)| Hit {
                    item: *index,
                    group,
                })
        })
        .collect()
}

/// The empty palette: what was used lately and the connections the catalogue
/// lists as recent, then the common commands under their own headings.
fn suggestions(items: &[Item], used: &[ItemKey], connections: &[String]) -> Vec<Hit> {
    let position = |key: &ItemKey| items.iter().position(|item| item.key == *key);
    let mut recent: Vec<usize> = used.iter().filter_map(position).collect();
    for id in connections {
        if let Some(index) = position(&ItemKey::Session(id.clone()))
            && !recent.contains(&index)
        {
            recent.push(index);
        }
    }
    recent.truncate(RECENT_LIMIT);
    let mut common: Vec<usize> = COMMON
        .iter()
        .filter_map(|action| position(&ItemKey::Action(*action)))
        .filter(|index| !recent.contains(index))
        .collect();
    common.sort_by_key(|index| (items[*index].group, *index));
    recent
        .into_iter()
        .map(|item| Hit {
            item,
            group: Group::Recent,
        })
        .chain(common.into_iter().map(|item| Hit {
            item,
            group: items[item].group,
        }))
        .collect()
}

/// The score of `item` for `words`, or none when a word does not match.
fn score_item(item: &Item, words: &[String]) -> Option<i32> {
    let label = item.label.to_lowercase();
    let group = item.group.label().to_lowercase();
    let detail = item.detail.as_ref().map(|detail| detail.to_lowercase());
    words
        .iter()
        .map(|word| {
            let by_label = word_score(word, &label);
            let by_detail = detail
                .as_deref()
                .and_then(|detail| word_score(word, detail))
                .filter(|score| *score >= DETAIL_FLOOR)
                .map(|score| score / 2);
            let by_group = word_score(word, &group).map(|score| score / 4);
            by_label.max(by_detail).max(by_group)
        })
        .sum::<Option<i32>>()
}

/// How well `word` matches `text` (both lower case), or none.
fn word_score(word: &str, text: &str) -> Option<i32> {
    let length = |text: &str| i32::try_from(text.chars().count()).unwrap_or(i32::MAX);
    if text == word {
        return Some(1000);
    }
    if text.starts_with(word) {
        return Some(800 - (length(text) - length(word)).min(50));
    }
    let chars: Vec<char> = text.chars().collect();
    let wanted: Vec<char> = word.chars().collect();
    let starts_word = |index: usize| index == 0 || !chars[index - 1].is_alphanumeric();
    if let Some(index) = (0..chars.len())
        .filter(|index| starts_word(*index))
        .find(|index| chars[*index..].starts_with(&wanted))
    {
        return Some(600 - i32::try_from(index).unwrap_or(50).min(50));
    }
    if let Some(index) = (0..chars.len()).find(|index| chars[*index..].starts_with(&wanted)) {
        return Some(400 - i32::try_from(index).unwrap_or(50).min(50));
    }
    if wanted.len() < MIN_IN_ORDER {
        return None;
    }
    in_order(&wanted, &chars, starts_word)
}

/// The score of the letters of `wanted` found in order in `chars`: more for
/// letters that start a word or follow the one before, less for gaps. Always
/// below the weakest substring match.
fn in_order(wanted: &[char], chars: &[char], starts_word: impl Fn(usize) -> bool) -> Option<i32> {
    let mut score = 100;
    let mut next = 0;
    let mut previous: Option<usize> = None;
    for letter in wanted {
        let found = (next..chars.len()).find(|index| chars[*index] == *letter)?;
        if starts_word(found) {
            score += 15;
        }
        match previous {
            Some(before) if found == before + 1 => score += 10,
            Some(before) => {
                score -= i32::try_from(found - before - 1).unwrap_or(50).min(10);
            }
            None => {}
        }
        previous = Some(found);
        next = found + 1;
    }
    Some(score.clamp(1, 200))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(label: &'static str, action: ChromeAction, group: Group) -> Item {
        Item {
            key: ItemKey::Action(action),
            label: SharedString::new_static(label),
            detail: None,
            chord: None,
            icon: None,
            group,
        }
    }

    fn session(id: &str, name: &str, host: &str) -> Item {
        Item {
            key: ItemKey::Session(id.to_owned()),
            label: SharedString::from(name.to_owned()),
            detail: Some(SharedString::from(host.to_owned())),
            chord: None,
            icon: None,
            group: Group::Sessions,
        }
    }

    fn items() -> Vec<Item> {
        vec![
            action(
                "Reopen Closed Tab",
                ChromeAction::ReopenClosedTab,
                Group::Window,
            ),
            action("New Tab", ChromeAction::NewTab, Group::File),
            action("Next Tab", ChromeAction::NextTab, Group::Navigation),
            action("Close Tab", ChromeAction::CloseTab, Group::File),
            action("Find", ChromeAction::Find, Group::Edit),
            session("s1", "core-rtr-01", "core.example.net:22"),
            session("s2", "edge-fw", "fw.example.net:22"),
        ]
    }

    fn labels(items: &[Item], hits: &[Hit]) -> Vec<String> {
        hits.iter()
            .map(|hit| items[hit.item].label.to_string())
            .collect()
    }

    #[test]
    fn a_prefix_beats_a_word_start_and_a_word_start_beats_a_substring() {
        let items = items();
        let hits = search(&items, "tab", &[], &[]);
        // "Tab" starts a word in each of them; the earlier the word, the better,
        // and a group sits where its best row would (File holds two of them).
        assert_eq!(
            labels(&items, &hits),
            ["New Tab", "Close Tab", "Next Tab", "Reopen Closed Tab"]
        );
        let hits = search(&items, "ne", &[], &[]);
        // The prefix matches come first, the shorter label first; a session whose
        // host holds "net" follows at half weight.
        assert_eq!(labels(&items, &hits)[..2], ["New Tab", "Next Tab"]);
        let hits = search(&items, "ose", &[], &[]);
        assert_eq!(labels(&items, &hits), ["Close Tab", "Reopen Closed Tab"]);
        assert!(word_score("ne", "new tab") > word_score("tab", "new tab"));
        assert!(word_score("tab", "new tab") > word_score("ew", "new tab"));
        assert!(word_score("ew", "new tab") > word_score("ntb", "new tab"));
    }

    #[test]
    fn letters_in_order_find_a_command_and_a_missing_letter_does_not() {
        let items = items();
        let hits = search(&items, "ntb", &[], &[]);
        assert_eq!(
            labels(&items, &hits),
            ["New Tab", "Next Tab", "Reopen Closed Tab"]
        );
        assert_eq!(search(&items, "zzz", &[], &[]).len(), 0);
        assert_eq!(search(&items, "tabs", &[], &[]).len(), 0);
    }

    #[test]
    fn every_word_must_match_and_a_session_is_found_by_its_host() {
        let items = items();
        let hits = search(&items, "new tab", &[], &[]);
        assert_eq!(labels(&items, &hits), ["New Tab"]);
        let hits = search(&items, "fw.example", &[], &[]);
        assert_eq!(labels(&items, &hits), ["edge-fw"]);
    }

    #[test]
    fn a_group_name_matches_and_equal_scores_go_alphabetically() {
        let items = items();
        let hits = search(&items, "navigation", &[], &[]);
        assert_eq!(labels(&items, &hits), ["Next Tab"]);
        let items = vec![
            action("Beta", ChromeAction::NewTab, Group::File),
            action("Alpha", ChromeAction::CloseTab, Group::File),
        ];
        let hits = search(&items, "file", &[], &[]);
        assert_eq!(labels(&items, &hits), ["Alpha", "Beta"]);
    }

    #[test]
    fn a_recently_used_item_wins_among_equal_matches() {
        let items = items();
        let plain = search(&items, "tab", &[], &[]);
        assert_eq!(items[plain[0].item].label, "New Tab");
        let used = [ItemKey::Action(ChromeAction::CloseTab)];
        let hits = search(&items, "tab", &used, &[]);
        assert_eq!(items[hits[0].item].label, "Close Tab");
        // The newest of two used items first.
        let used = [
            ItemKey::Action(ChromeAction::NextTab),
            ItemKey::Action(ChromeAction::CloseTab),
        ];
        let hits = search(&items, "tab", &used, &[]);
        assert_eq!(items[hits[0].item].label, "Next Tab");
    }

    #[test]
    fn use_never_lifts_a_weaker_kind_of_match_over_a_stronger_one() {
        let items = items();
        // "Find" is only an in-order match for "fd"; "edge-fw" is a prefix of "e".
        let used = [ItemKey::Action(ChromeAction::Find)];
        let hits = search(&items, "ne", &used, &[]);
        assert_eq!(labels(&items, &hits)[0], "New Tab");
    }

    #[test]
    fn groups_follow_their_best_row_and_keep_a_fixed_order_on_a_tie() {
        let items = items();
        let hits = search(&items, "e", &[], &[]);
        let groups: Vec<Group> = hits.iter().map(|hit| hit.group).collect();
        assert_eq!(groups[0], items[hits[0].item].group);
        let mut seen: Vec<Group> = Vec::new();
        for group in groups {
            if seen.last() != Some(&group) {
                assert!(!seen.contains(&group), "a group is one run");
                seen.push(group);
            }
        }
    }

    #[test]
    fn the_empty_query_shows_recent_items_then_common_commands() {
        let mut items = items();
        items.push(action(
            "Find in Scrollback",
            ChromeAction::FullScreen,
            Group::View,
        ));
        let used = [ItemKey::Action(ChromeAction::CloseTab)];
        let connections = ["s2".to_owned(), "gone".to_owned()];
        let hits = search(&items, "  ", &used, &connections);
        assert_eq!(
            hits.iter()
                .take(2)
                .map(|hit| (items[hit.item].label.to_string(), hit.group))
                .collect::<Vec<_>>(),
            [
                ("Close Tab".to_owned(), Group::Recent),
                ("edge-fw".to_owned(), Group::Recent)
            ]
        );
        let rest: Vec<String> = hits
            .iter()
            .skip(2)
            .map(|hit| items[hit.item].label.to_string())
            .collect();
        assert_eq!(rest, ["New Tab", "Find", "Find in Scrollback"]);
        assert!(hits.iter().skip(2).all(|hit| hit.group != Group::Recent));
    }

    #[test]
    fn the_recency_bonus_falls_to_a_floor() {
        let used: Vec<ItemKey> = (0..20).map(|i| ItemKey::Session(i.to_string())).collect();
        assert_eq!(recency_bonus(&used[0], &used), HISTORY_TOP);
        assert_eq!(recency_bonus(&used[19], &used), HISTORY_FLOOR);
        assert_eq!(recency_bonus(&ItemKey::Session("x".into()), &used), 0);
    }

    #[test]
    fn groups_are_named_for_their_headings() {
        assert_eq!(group_of("File", ChromeAction::NewTab), Group::File);
        assert_eq!(group_of("Window", ChromeAction::NextTab), Group::Navigation);
        assert_eq!(
            group_of("Panes", ChromeAction::FocusPaneLeft),
            Group::Navigation
        );
        assert_eq!(group_of("Panes", ChromeAction::ClosePane), Group::Window);
        assert_eq!(group_of("Vault", ChromeAction::LockVault), Group::Session);
        assert_eq!(group_of("NetStacks", ChromeAction::Quit), Group::File);
        assert_eq!(group_of("Sessions", ChromeAction::NewFolder), Group::File);
    }
}
