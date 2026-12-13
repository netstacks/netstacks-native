//! The sidebar rows of the saved-session catalogue.
//!
//! The tree is data: [`build_sections`] turns a [`CatalogData`] into the rows
//! [`Sidebar`](crate::skin::Sidebar) draws, and [`RowRef`] names what a row id
//! stands for.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use gpui::SharedString;
use nsn_backend::RecentConnection;
use nsn_core::{CredentialKind, Folder, Placement, SavedSession, SessionProtocol, TreeNode};

use crate::sessions_source::CatalogData;
use crate::skin::{ChromeAction, RowMark, SectionTool, SidebarRow, SidebarSection};
use crate::widgets::IconName;

/// What a sidebar row stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowRef<'a> {
    /// A folder row.
    Folder(&'a str),
    /// A saved session in the tree.
    Session(&'a str),
    /// A saved session in the Favorites section.
    Favorite(&'a str),
    /// A connection in the Recent section, by its key.
    Recent(&'a str),
    /// A credential profile.
    Profile(&'a str),
}

impl<'a> RowRef<'a> {
    /// Parse a row id made by [`row_id`].
    pub(crate) fn parse(id: &'a str) -> Option<Self> {
        let (prefix, rest) = id.split_once(':')?;
        match prefix {
            "folder" => Some(Self::Folder(rest)),
            "session" => Some(Self::Session(rest)),
            "favorite" => Some(Self::Favorite(rest)),
            "recent" => Some(Self::Recent(rest)),
            "profile" => Some(Self::Profile(rest)),
            _ => None,
        }
    }

    /// The saved session the row opens, when it is one: a session, a favourite,
    /// or a recent connection that was a saved session.
    pub(crate) fn saved_session(self, data: &'a CatalogData) -> Option<&'a str> {
        match self {
            Self::Session(id) | Self::Favorite(id) => Some(id),
            Self::Recent(key) => recent(data, key)?.saved_session_id.as_deref(),
            Self::Folder(_) | Self::Profile(_) => None,
        }
    }
}

/// The recent connection with `key`.
pub(crate) fn recent<'a>(data: &'a CatalogData, key: &str) -> Option<&'a RecentConnection> {
    data.snapshot
        .recents
        .iter()
        .find(|recent| recent.key == key)
}

/// How the sidebar orders its folders and sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SortOrder {
    /// The order the user dragged them into.
    #[default]
    Manual,
    /// By name.
    Name,
    /// The sessions opened lately first, then the rest by name.
    Recent,
}

impl SortOrder {
    /// The order after this one.
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Manual => Self::Name,
            Self::Name => Self::Recent,
            Self::Recent => Self::Manual,
        }
    }

    /// The stored spelling.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Name => "name",
            Self::Recent => "recent",
        }
    }

    /// The order stored as `text`, or the default for anything else.
    pub(crate) fn parse(text: &str) -> Self {
        match text {
            "name" => Self::Name,
            "recent" => Self::Recent,
            _ => Self::Manual,
        }
    }

    /// What the order is called in a sentence.
    pub(crate) const fn describe(self) -> &'static str {
        match self {
            Self::Manual => "your order",
            Self::Name => "name",
            Self::Recent => "recently used",
        }
    }
}

/// The row id of a folder.
pub(crate) fn folder_row(id: &str) -> String {
    format!("folder:{id}")
}

/// How many recent connections the sidebar lists.
const RECENT_SHOWN: usize = 5;

const FAVORITES: &str = "favorites";
pub(crate) const SESSIONS: &str = "sessions";
const RECENT: &str = "recent";
const PROFILES: &str = "profiles";

/// The sections of the catalogue. `expanded` holds the ids of the open folders.
pub(crate) fn build_sections(
    data: &CatalogData,
    expanded: &BTreeSet<String>,
    sort: SortOrder,
) -> Vec<SidebarSection> {
    let folders = &data.snapshot.folders;
    let sessions = &data.snapshot.sessions;
    let known = |id: &Option<String>| {
        id.as_ref()
            .is_some_and(|id| folders.iter().any(|folder| folder.id == *id))
    };
    let order = Order::new(data, sort);
    let mut root_rows = folder_rows(folders, sessions, None, expanded, folders.len(), &order);
    // A session whose folder is gone is shown at the top level.
    root_rows.extend(
        order
            .sessions(sessions, |session| !known(&session.folder_id))
            .into_iter()
            .map(session_row),
    );
    let mut starred = sessions
        .iter()
        .filter(|session| session.favorite)
        .collect::<Vec<_>>();
    starred.sort_by(|a, b| by_name(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
    let favorite_rows = starred.into_iter().map(favorite_row).collect();
    let recent_rows = data
        .snapshot
        .recents
        .iter()
        .take(RECENT_SHOWN)
        .map(|recent| recent_row(recent, sessions))
        .collect();
    let profile_rows = data
        .profiles
        .iter()
        .map(|profile| {
            let kind = match profile.kind {
                CredentialKind::Password => "password",
                CredentialKind::Key => "key",
                CredentialKind::Agent => "agent",
                CredentialKind::Certificate => "certificate",
            };
            SidebarRow::new(
                format!("profile:{}", profile.id),
                format!("{} ({kind})", profile.name),
            )
            .with_mark(RowMark::Icon(IconName::Key))
        })
        .collect();
    let tools = vec![
        SectionTool {
            action: ChromeAction::SortSessions,
            icon: IconName::Sort,
            on: sort != SortOrder::Manual,
        },
        SectionTool {
            action: ChromeAction::RefreshSessions,
            icon: IconName::Refresh,
            on: false,
        },
    ];
    vec![
        SidebarSection::new(FAVORITES, "Favorites", favorite_rows).collapsible(),
        SidebarSection::new(RECENT, "Recent", recent_rows).collapsible(),
        SidebarSection::new(SESSIONS, "Sessions", root_rows)
            .searchable()
            .with_tools(tools),
        SidebarSection::new(PROFILES, "Credentials", profile_rows).collapsible(),
    ]
}

/// A case-insensitive comparison of two names.
fn by_name(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// The host and port a session opens, as the row shows them on hover.
fn endpoint(session: &SavedSession) -> Option<SharedString> {
    if session.protocol != SessionProtocol::Ssh {
        return None;
    }
    let host = session.host.as_deref().filter(|host| !host.is_empty())?;
    Some(SharedString::from(format!(
        "{host}:{}",
        session.port.unwrap_or(22)
    )))
}

/// Whether the session has an out-of-band console configured: a host and port
/// that go together (`docs/11` M2-T6).
fn has_console(session: &SavedSession) -> bool {
    session
        .console_host
        .as_deref()
        .is_some_and(|host| !host.trim().is_empty())
        && session.console_port.is_some_and(|port| port > 0)
}

/// The console's "host:port", as the row shows it on hover.
fn console_endpoint(session: &SavedSession) -> Option<SharedString> {
    let host = session.console_host.as_deref()?.trim();
    (!host.is_empty()).then(|| {
        SharedString::from(format!(
            "console {host}:{}",
            session.console_port.unwrap_or(0)
        ))
    })
}

fn session_row(session: &SavedSession) -> SidebarRow {
    let row = SidebarRow::new(format!("session:{}", session.id), session.name.clone())
        .session(
            endpoint(session).or_else(|| console_endpoint(session)),
            session.favorite,
        )
        .draggable();
    if has_console(session) {
        row.with_mark(RowMark::Console(session.id.clone().into()))
    } else {
        row.with_mark(RowMark::Session(session.id.clone().into()))
    }
}

fn favorite_row(session: &SavedSession) -> SidebarRow {
    let row = SidebarRow::new(format!("favorite:{}", session.id), session.name.clone()).session(
        endpoint(session).or_else(|| console_endpoint(session)),
        true,
    );
    if has_console(session) {
        row.with_mark(RowMark::Console(session.id.clone().into()))
    } else {
        row.with_mark(RowMark::Session(session.id.clone().into()))
    }
}

/// The label of a connection that was typed into Quick connect.
pub(crate) fn direct_label(recent: &RecentConnection) -> String {
    match &recent.user {
        Some(user) => format!("{user}@{}:{}", recent.host, recent.port),
        None => format!("{}:{}", recent.host, recent.port),
    }
}

fn recent_row(recent: &RecentConnection, sessions: &[SavedSession]) -> SidebarRow {
    let saved = recent
        .saved_session_id
        .as_ref()
        .and_then(|id| sessions.iter().find(|session| session.id == *id));
    let (label, mark) = match saved {
        Some(session) => (
            session.name.clone(),
            RowMark::Session(session.id.clone().into()),
        ),
        None => (direct_label(recent), RowMark::Icon(IconName::History)),
    };
    SidebarRow::new(format!("recent:{}", recent.key), label)
        .with_mark(mark)
        .removable()
        .connected_at(recent.connected_at)
}

/// The order the sessions and folders of a level are listed in.
struct Order {
    sort: SortOrder,
    /// Saved session ids, most recently opened first.
    recent: Vec<String>,
}

impl Order {
    fn new(data: &CatalogData, sort: SortOrder) -> Self {
        Self {
            sort,
            recent: data
                .snapshot
                .recents
                .iter()
                .filter_map(|recent| recent.saved_session_id.clone())
                .collect(),
        }
    }

    fn sessions<'a>(
        &self,
        sessions: &'a [SavedSession],
        keep: impl Fn(&SavedSession) -> bool,
    ) -> Vec<&'a SavedSession> {
        let mut kept = sessions
            .iter()
            .filter(|session| keep(session))
            .collect::<Vec<_>>();
        let rank = |session: &SavedSession| {
            self.recent
                .iter()
                .position(|id| *id == session.id)
                .unwrap_or(usize::MAX)
        };
        kept.sort_by(|a, b| match self.sort {
            SortOrder::Manual => (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)),
            SortOrder::Name => by_name(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)),
            SortOrder::Recent => rank(a)
                .cmp(&rank(b))
                .then_with(|| by_name(&a.name, &b.name))
                .then_with(|| a.id.cmp(&b.id)),
        });
        kept
    }

    fn folders(&self, folders: &mut [&Folder]) {
        folders.sort_by(|a, b| match self.sort {
            SortOrder::Manual => (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)),
            SortOrder::Name | SortOrder::Recent => {
                by_name(&a.name, &b.name).then_with(|| a.id.cmp(&b.id))
            }
        });
    }
}

/// The folders under `parent` (those with no known parent when it is none),
/// each with its subfolders and sessions. `depth` bounds a parent loop in bad data.
fn folder_rows(
    folders: &[Folder],
    sessions: &[SavedSession],
    parent: Option<&str>,
    expanded: &BTreeSet<String>,
    depth: usize,
    order: &Order,
) -> Vec<SidebarRow> {
    let mut children = folders
        .iter()
        .filter(|folder| match parent {
            Some(parent) => folder.parent_id.as_deref() == Some(parent),
            None => !folder
                .parent_id
                .as_ref()
                .is_some_and(|id| folders.iter().any(|other| other.id == *id)),
        })
        .collect::<Vec<_>>();
    order.folders(&mut children);
    if depth == 0 {
        return Vec::new();
    }
    children
        .into_iter()
        .map(|folder| {
            let mut rows = folder_rows(
                folders,
                sessions,
                Some(&folder.id),
                expanded,
                depth - 1,
                order,
            );
            rows.extend(
                order
                    .sessions(sessions, |session| {
                        session.folder_id.as_deref() == Some(folder.id.as_str())
                    })
                    .into_iter()
                    .map(session_row),
            );
            let id = folder_row(&folder.id);
            let open = expanded.contains(&id);
            SidebarRow::new(id, folder.name.clone())
                .folder()
                .with_children(rows)
                .expanded(open)
        })
        .collect()
}

/// Where a drop puts the dragged nodes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MoveTo {
    /// At the end of a folder, or of the top level when none.
    End(Option<String>),
    /// Just before this node, among its siblings.
    Before(TreeNode),
    /// Just after this node, among its siblings.
    After(TreeNode),
}

/// The parent of a node: its folder, as far as the tree shows it.
fn parent_of(data: &CatalogData, node: &TreeNode) -> Option<String> {
    let folders = &data.snapshot.folders;
    let known = |id: &Option<String>| {
        id.clone()
            .filter(|id| folders.iter().any(|folder| folder.id == *id))
    };
    match node {
        TreeNode::Session(id) => data
            .snapshot
            .sessions
            .iter()
            .find(|session| session.id == *id)
            .and_then(|session| known(&session.folder_id)),
        TreeNode::Folder(id) => folders
            .iter()
            .find(|folder| folder.id == *id)
            .and_then(|folder| known(&folder.parent_id)),
    }
}

/// The nodes of one kind under `parent`, in the order the manual sort shows them.
fn siblings<'a>(data: &'a CatalogData, parent: Option<&str>, sessions: bool) -> Vec<TreeNode> {
    let folders = &data.snapshot.folders;
    let known = |id: &'a Option<String>| -> Option<&'a str> {
        id.as_deref()
            .filter(|id| folders.iter().any(|folder| folder.id == *id))
    };
    if sessions {
        let mut found = data
            .snapshot
            .sessions
            .iter()
            .filter(|session| known(&session.folder_id) == parent)
            .collect::<Vec<_>>();
        found.sort_by(|a, b| (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)));
        found
            .into_iter()
            .map(|session| TreeNode::Session(session.id.clone()))
            .collect()
    } else {
        let mut found = folders
            .iter()
            .filter(|folder| known(&folder.parent_id) == parent)
            .collect::<Vec<_>>();
        found.sort_by(|a, b| (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)));
        found
            .into_iter()
            .map(|folder| TreeNode::Folder(folder.id.clone()))
            .collect()
    }
}

/// Whether folder `inner` is `outer` or lies inside it.
fn folder_inside(data: &CatalogData, inner: &str, outer: &str) -> bool {
    let mut current = Some(inner.to_owned());
    for _ in 0..=data.snapshot.folders.len() {
        match current {
            Some(id) if id == outer => return true,
            Some(id) => {
                current = data
                    .snapshot
                    .folders
                    .iter()
                    .find(|folder| folder.id == id)
                    .and_then(|folder| folder.parent_id.clone());
            }
            None => return false,
        }
    }
    false
}

/// The placements that move `nodes`, in the order given, to `to`, with the
/// positions of the siblings they land among renumbered from zero.
///
/// Sessions and folders are ordered apart (the tree lists folders first), so a
/// drop beside a node of the other kind goes to the start of the sessions or
/// the end of the folders. A folder never goes into itself or below itself;
/// such nodes are left out, and so are nodes that do not exist.
pub(crate) fn plan_move(data: &CatalogData, nodes: &[TreeNode], to: &MoveTo) -> Vec<Placement> {
    if let MoveTo::Before(node) | MoveTo::After(node) = to
        && nodes.contains(node)
    {
        return Vec::new();
    }
    let destination = match to {
        MoveTo::End(parent) => parent.clone(),
        MoveTo::Before(node) | MoveTo::After(node) => parent_of(data, node),
    };
    let movable = nodes
        .iter()
        .filter(|node| match node {
            TreeNode::Session(id) => data
                .snapshot
                .sessions
                .iter()
                .any(|session| session.id == *id),
            TreeNode::Folder(id) => {
                data.snapshot.folders.iter().any(|folder| folder.id == *id)
                    && destination
                        .as_deref()
                        .is_none_or(|parent| !folder_inside(data, parent, id))
            }
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut placements = Vec::new();
    for sessions in [false, true] {
        let moving = movable
            .iter()
            .filter(|node| matches!(node, TreeNode::Session(_)) == sessions)
            .cloned()
            .collect::<Vec<_>>();
        if moving.is_empty() {
            continue;
        }
        let mut order = siblings(data, destination.as_deref(), sessions);
        order.retain(|node| !moving.contains(node));
        let at = match to {
            MoveTo::End(_) => order.len(),
            MoveTo::Before(node) | MoveTo::After(node) => {
                match order.iter().position(|other| other == node) {
                    Some(index) => index + usize::from(matches!(to, MoveTo::After(_))),
                    // Beside a node of the other kind: sessions follow the
                    // folders, folders come before the sessions.
                    None if sessions => 0,
                    None => order.len(),
                }
            }
        };
        let at = at.min(order.len());
        order.splice(at..at, moving);
        for (position, node) in order.into_iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            let same = match &node {
                TreeNode::Session(id) => data
                    .snapshot
                    .sessions
                    .iter()
                    .find(|session| session.id == *id)
                    .is_some_and(|session| {
                        session.position == position && parent_of(data, &node) == destination
                    }),
                TreeNode::Folder(id) => data
                    .snapshot
                    .folders
                    .iter()
                    .find(|folder| folder.id == *id)
                    .is_some_and(|folder| {
                        folder.position == position && parent_of(data, &node) == destination
                    }),
            };
            if !same {
                placements.push(Placement {
                    node,
                    parent_id: destination.clone(),
                    position,
                });
            }
        }
    }
    placements
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsn_core::{CredentialProfile, Osc52Policy};

    fn folder(id: &str, name: &str, parent: Option<&str>, position: i64) -> Folder {
        Folder {
            id: id.into(),
            name: name.into(),
            parent_id: parent.map(Into::into),
            position,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn session(id: &str, name: &str, folder: Option<&str>, position: i64) -> SavedSession {
        SavedSession {
            id: id.into(),
            name: name.into(),
            folder_id: folder.map(Into::into),
            position,
            protocol: SessionProtocol::Ssh,
            host: Some("h".into()),
            port: Some(22),
            credential_profile_id: None,
            credential_override_id: None,
            jump_host_id: None,
            jump_session_id: None,
            jump_direct: false,
            cli_flavour: None,
            sftp_start_path: None,
            terminal_theme_id: None,
            font_family: None,
            font_size: None,
            scrollback_lines: Some(1000),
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
            keepalive_seconds: None,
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

    fn saved_recent(id: &str) -> RecentConnection {
        RecentConnection {
            key: id.into(),
            saved_session_id: Some(id.into()),
            host: "h".into(),
            port: 22,
            user: None,
            credential_profile_id: None,
            connected_at: 5,
        }
    }

    fn labels(rows: &[SidebarRow]) -> Vec<String> {
        rows.iter().map(|row| row.label.to_string()).collect()
    }

    fn tree(data: &CatalogData, sort: SortOrder) -> Vec<SidebarSection> {
        build_sections(data, &BTreeSet::from(["folder:a".to_owned()]), sort)
    }

    fn section<'a>(sections: &'a [SidebarSection], id: &str) -> &'a SidebarSection {
        sections
            .iter()
            .find(|section| section.id.as_str() == id)
            .expect("a section")
    }

    fn catalogue() -> CatalogData {
        let mut data = CatalogData::default();
        data.snapshot.folders = vec![
            folder("b", "Lab", None, 1),
            folder("a", "Prod", None, 0),
            folder("c", "Edge", Some("a"), 0),
        ];
        data.snapshot.sessions = vec![
            session("s2", "zeta", None, 1),
            session("s1", "alpha", None, 0),
            session("s3", "core", Some("a"), 0),
            session("s4", "orphan", Some("gone"), 0),
        ];
        data
    }

    #[test]
    fn folders_come_first_then_sessions_each_in_position_order() {
        let sections = tree(&catalogue(), SortOrder::Manual);
        let rows = &section(&sections, "sessions").rows;
        assert_eq!(labels(rows), ["Prod", "Lab", "alpha", "orphan", "zeta"]);
        assert!(rows[0].is_disclosure());
        assert_eq!(labels(&rows[0].children), ["Edge", "core"]);
        assert!(!rows[1].is_disclosure(), "an empty folder is a leaf row");
        assert_eq!(rows[0].id.as_str(), "folder:a");
        assert_eq!(rows[2].id.as_str(), "session:s1");
        assert_eq!(rows[0].kind, crate::skin::RowKind::Folder);
        assert_eq!(rows[2].kind, crate::skin::RowKind::Session);
        assert!(rows[2].draggable && rows[0].draggable);
        assert_eq!(rows[2].detail.as_deref(), Some("h:22"));
    }

    #[test]
    fn the_sections_are_favorites_recent_sessions_and_credentials() {
        let sections = tree(&catalogue(), SortOrder::Manual);
        let ids = sections
            .iter()
            .map(|section| section.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["favorites", "recent", "sessions", "profiles"]);
        let sessions = section(&sections, "sessions");
        assert!(sessions.searchable);
        assert_eq!(sessions.tools.len(), 2);
        assert!(!section(&sections, "recent").searchable);
    }

    #[test]
    fn favorites_list_the_starred_sessions_by_name_without_dragging() {
        let mut data = catalogue();
        data.snapshot.sessions[0].favorite = true;
        data.snapshot.sessions[2].favorite = true;
        let sections = tree(&data, SortOrder::Manual);
        let favorites = &section(&sections, "favorites").rows;
        assert_eq!(labels(favorites), ["core", "zeta"]);
        assert_eq!(favorites[0].id.as_str(), "favorite:s3");
        assert!(favorites.iter().all(|row| !row.draggable));
        assert_eq!(favorites[0].favorite, Some(true));
        // The same session in the tree is starred too.
        let rows = &section(&sections, "sessions").rows;
        assert_eq!(rows.last().and_then(|row| row.favorite), Some(true));
    }

    #[test]
    fn recents_show_saved_names_and_typed_connections_and_stop_at_five() {
        let mut data = catalogue();
        data.snapshot.recents = vec![
            saved_recent("s1"),
            RecentConnection {
                key: "ssh:ops@lab:2222".into(),
                saved_session_id: None,
                host: "lab".into(),
                port: 2222,
                user: Some("ops".into()),
                credential_profile_id: None,
                connected_at: 0,
            },
        ];
        let sections = tree(&data, SortOrder::Manual);
        let rows = &section(&sections, "recent").rows;
        assert_eq!(labels(rows), ["alpha", "ops@lab:2222"]);
        assert_eq!(rows[0].id.as_str(), "recent:s1");
        assert_eq!(rows[1].id.as_str(), "recent:ssh:ops@lab:2222");
        assert!(rows.iter().all(|row| row.removable));
        // A recent row says how long ago it was made; an unknown time says nothing.
        assert_eq!(rows[0].connected_at, Some(5));
        assert!(
            rows[0]
                .description()
                .is_some_and(|text| text.starts_with("connected ") && text.ends_with(" ago"))
        );
        assert_eq!((rows[1].connected_at, rows[1].description()), (None, None));

        data.snapshot.recents = ["s1", "s2", "s3", "s4", "s1", "s2"]
            .into_iter()
            .map(saved_recent)
            .collect();
        let sections = tree(&data, SortOrder::Manual);
        assert_eq!(section(&sections, "recent").rows.len(), RECENT_SHOWN);
    }

    #[test]
    fn name_and_recent_sorts_replace_the_manual_order() {
        let mut data = catalogue();
        data.snapshot.recents = vec![saved_recent("s2"), saved_recent("s3")];
        let by_name = tree(&data, SortOrder::Name);
        assert_eq!(
            labels(&section(&by_name, "sessions").rows),
            ["Lab", "Prod", "alpha", "orphan", "zeta"]
        );
        let by_use = tree(&data, SortOrder::Recent);
        assert_eq!(
            labels(&section(&by_use, "sessions").rows),
            ["Lab", "Prod", "zeta", "alpha", "orphan"]
        );
        assert!(section(&by_use, "sessions").tools[0].on);
        assert!(!section(&tree(&data, SortOrder::Manual), "sessions").tools[0].on);
    }

    #[test]
    fn the_sort_order_cycles_and_is_stored_as_text() {
        let mut order = SortOrder::Manual;
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.push(order.as_str());
            order = order.next();
        }
        assert_eq!(seen, ["manual", "name", "recent"]);
        assert_eq!(order, SortOrder::Manual);
        for stored in ["manual", "name", "recent"] {
            assert_eq!(SortOrder::parse(stored).as_str(), stored);
        }
        assert_eq!(SortOrder::parse("junk"), SortOrder::Manual);
    }

    #[test]
    fn profiles_have_their_own_section() {
        let data = CatalogData {
            profiles: vec![CredentialProfile {
                id: "p".into(),
                name: "Lab".into(),
                kind: CredentialKind::Key,
                username: None,
                vault_record_id: None,
                snmp_version: None,
                snmp_community_record_id: None,
                auto_commands: None,
                jump_host_id: None,
                jump_session_id: None,
                certificate_public_key: None,
                settings: nsn_core::ProfileSettings::default(),
                created_at: 0,
                updated_at: 0,
            }],
            ..CatalogData::default()
        };
        let sections = tree(&data, SortOrder::Manual);
        assert_eq!(labels(&section(&sections, "profiles").rows), ["Lab (key)"]);
        assert_eq!(section(&sections, "profiles").title.as_str(), "Credentials");
    }

    #[test]
    fn an_empty_catalogue_has_no_rows() {
        let sections = build_sections(&CatalogData::default(), &BTreeSet::new(), SortOrder::Manual);
        assert!(sections.iter().all(|section| section.rows.is_empty()));
    }

    #[test]
    fn row_ids_parse_back_and_saved_rows_name_their_session() {
        assert_eq!(RowRef::parse("folder:x:y"), Some(RowRef::Folder("x:y")));
        assert_eq!(RowRef::parse("session:1"), Some(RowRef::Session("1")));
        assert_eq!(RowRef::parse("favorite:1"), Some(RowRef::Favorite("1")));
        assert_eq!(RowRef::parse("recent:1"), Some(RowRef::Recent("1")));
        assert_eq!(RowRef::parse("profile:1"), Some(RowRef::Profile("1")));
        assert_eq!(RowRef::parse("other:1"), None);
        assert_eq!(RowRef::parse("nocolon"), None);
        assert_eq!(folder_row("a"), "folder:a");
        let mut data = catalogue();
        data.snapshot.recents = vec![saved_recent("s1")];
        assert_eq!(RowRef::Recent("s1").saved_session(&data), Some("s1"));
        assert_eq!(RowRef::Favorite("s2").saved_session(&data), Some("s2"));
        assert_eq!(RowRef::Recent("ssh:@x:22").saved_session(&data), None);
        assert_eq!(RowRef::Folder("a").saved_session(&data), None);
    }

    // ----- plan_move ---------------------------------------------------------------

    fn moves(placements: &[Placement]) -> Vec<(String, Option<String>, i64)> {
        placements
            .iter()
            .map(|placement| {
                let id = match &placement.node {
                    TreeNode::Session(id) | TreeNode::Folder(id) => id.clone(),
                };
                (id, placement.parent_id.clone(), placement.position)
            })
            .collect()
    }

    fn flat() -> CatalogData {
        let mut data = CatalogData::default();
        data.snapshot.folders = vec![folder("a", "A", None, 0), folder("b", "B", None, 1)];
        data.snapshot.sessions = vec![
            session("s1", "one", None, 0),
            session("s2", "two", None, 1),
            session("s3", "three", None, 2),
            session("s4", "four", Some("a"), 0),
        ];
        data
    }

    #[test]
    fn dropping_before_a_session_renumbers_its_siblings() {
        let placements = plan_move(
            &flat(),
            &[TreeNode::Session("s3".into())],
            &MoveTo::Before(TreeNode::Session("s1".into())),
        );
        assert_eq!(
            moves(&placements),
            [
                ("s3".to_owned(), None, 0),
                ("s1".to_owned(), None, 1),
                ("s2".to_owned(), None, 2)
            ]
        );
    }

    #[test]
    fn dropping_after_the_last_session_changes_only_what_moved() {
        let placements = plan_move(
            &flat(),
            &[TreeNode::Session("s1".into())],
            &MoveTo::After(TreeNode::Session("s3".into())),
        );
        assert_eq!(
            moves(&placements),
            [
                ("s2".to_owned(), None, 0),
                ("s3".to_owned(), None, 1),
                ("s1".to_owned(), None, 2)
            ]
        );
        let none = plan_move(
            &flat(),
            &[TreeNode::Session("s3".into())],
            &MoveTo::After(TreeNode::Session("s3".into())),
        );
        assert!(none.is_empty(), "nothing moves when it lands where it was");
    }

    #[test]
    fn dropping_into_a_folder_appends_in_the_order_dragged() {
        let placements = plan_move(
            &flat(),
            &[
                TreeNode::Session("s2".into()),
                TreeNode::Session("s1".into()),
            ],
            &MoveTo::End(Some("a".into())),
        );
        let found = moves(&placements);
        assert!(found.contains(&("s2".to_owned(), Some("a".to_owned()), 1)));
        assert!(found.contains(&("s1".to_owned(), Some("a".to_owned()), 2)));
        assert!(!found.iter().any(|(id, _, _)| id == "s4"), "s4 stays at 0");
    }

    #[test]
    fn dropping_on_the_top_level_takes_a_session_out_of_its_folder() {
        let placements = plan_move(
            &flat(),
            &[TreeNode::Session("s4".into())],
            &MoveTo::End(None),
        );
        assert_eq!(moves(&placements), [("s4".to_owned(), None, 3)]);
    }

    #[test]
    fn folders_and_sessions_order_apart_and_a_folder_never_enters_itself() {
        let data = flat();
        // A session dropped beside a folder goes first among the sessions.
        let placements = plan_move(
            &data,
            &[TreeNode::Session("s3".into())],
            &MoveTo::Before(TreeNode::Folder("b".into())),
        );
        assert_eq!(moves(&placements)[0], ("s3".to_owned(), None, 0));
        // A folder dropped after a folder.
        let placements = plan_move(
            &data,
            &[TreeNode::Folder("a".into())],
            &MoveTo::After(TreeNode::Folder("b".into())),
        );
        assert_eq!(
            moves(&placements),
            [("b".to_owned(), None, 0), ("a".to_owned(), None, 1)]
        );
        // A folder into itself or into a folder below it moves nothing.
        let mut nested = data;
        nested.snapshot.folders.push(folder("c", "C", Some("a"), 0));
        for into in ["a", "c"] {
            let placements = plan_move(
                &nested,
                &[TreeNode::Folder("a".into())],
                &MoveTo::End(Some(into.into())),
            );
            assert!(placements.is_empty(), "{into}");
        }
        // Rows that do not exist are left out.
        let gone = plan_move(
            &nested,
            &[TreeNode::Session("gone".into())],
            &MoveTo::End(None),
        );
        assert_eq!(gone, []);
    }
}
