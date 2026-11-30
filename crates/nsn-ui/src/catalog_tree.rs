//! The sidebar rows of the saved-session catalogue.
//!
//! The tree is data: [`build_sections`] turns a [`CatalogData`] into the rows
//! [`Sidebar`](crate::skin::Sidebar) draws, and [`RowRef`] names what a row id
//! stands for.

use std::collections::BTreeSet;

use nsn_core::{CredentialKind, Folder, SavedSession};

use crate::sessions_source::CatalogData;
use crate::skin::{RowMark, SidebarRow, SidebarSection};
use crate::widgets::IconName;

/// What a sidebar row stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowRef<'a> {
    /// A folder row.
    Folder(&'a str),
    /// A saved session in the tree.
    Session(&'a str),
    /// A saved session in the Recent section.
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
            "recent" => Some(Self::Recent(rest)),
            "profile" => Some(Self::Profile(rest)),
            _ => None,
        }
    }
}

/// The row id of a folder.
pub(crate) fn folder_row(id: &str) -> String {
    format!("folder:{id}")
}

const SESSIONS: &str = "sessions";
const RECENT: &str = "recent";
const PROFILES: &str = "profiles";

/// The sections of the catalogue. `expanded` holds the ids of the open folders.
pub(crate) fn build_sections(
    data: &CatalogData,
    expanded: &BTreeSet<String>,
) -> Vec<SidebarSection> {
    let folders = &data.snapshot.folders;
    let sessions = &data.snapshot.sessions;
    let known = |id: &Option<String>| {
        id.as_ref()
            .is_some_and(|id| folders.iter().any(|folder| folder.id == *id))
    };
    let mut root_rows = folder_rows(folders, sessions, None, expanded, folders.len());
    // A session whose folder is gone is shown at the top level.
    root_rows.extend(
        ordered_sessions(sessions, |session| !known(&session.folder_id))
            .into_iter()
            .map(session_row),
    );
    let recent_rows = data
        .snapshot
        .recents
        .iter()
        .filter_map(|id| sessions.iter().find(|session| session.id == *id))
        .map(|session| {
            SidebarRow::new(format!("recent:{}", session.id), session.name.clone())
                .with_mark(RowMark::Session(session.id.clone().into()))
        })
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
    vec![
        SidebarSection::new(SESSIONS, "Sessions", root_rows),
        SidebarSection::new(RECENT, "Recent", recent_rows),
        SidebarSection::new(PROFILES, "Credentials", profile_rows),
    ]
}

fn session_row(session: &SavedSession) -> SidebarRow {
    SidebarRow::new(format!("session:{}", session.id), session.name.clone())
        .with_mark(RowMark::Session(session.id.clone().into()))
}

fn ordered_sessions(
    sessions: &[SavedSession],
    keep: impl Fn(&SavedSession) -> bool,
) -> Vec<&SavedSession> {
    let mut kept = sessions
        .iter()
        .filter(|session| keep(session))
        .collect::<Vec<_>>();
    kept.sort_by(|a, b| (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)));
    kept
}

/// The folders under `parent` (those with no known parent when it is none),
/// each with its subfolders and sessions. `depth` bounds a parent loop in bad data.
fn folder_rows(
    folders: &[Folder],
    sessions: &[SavedSession],
    parent: Option<&str>,
    expanded: &BTreeSet<String>,
    depth: usize,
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
    children.sort_by(|a, b| (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)));
    if depth == 0 {
        return Vec::new();
    }
    children
        .into_iter()
        .map(|folder| {
            let mut rows = folder_rows(folders, sessions, Some(&folder.id), expanded, depth - 1);
            rows.extend(
                ordered_sessions(sessions, |session| {
                    session.folder_id.as_deref() == Some(folder.id.as_str())
                })
                .into_iter()
                .map(session_row),
            );
            let id = folder_row(&folder.id);
            let open = expanded.contains(&id);
            SidebarRow::new(id, folder.name.clone())
                .with_children(rows)
                .expanded(open)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsn_core::{CredentialProfile, Osc52Policy, SessionProtocol};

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
            cli_flavour: None,
            terminal_theme_id: None,
            font_family: None,
            font_size: None,
            scrollback_lines: 1000,
            auto_reconnect: false,
            console_host: None,
            console_port: None,
            console_wake_delay_ms: None,
            serial_device: None,
            serial_baud_rate: None,
            serial_parity: None,
            serial_flow_control: None,
            legacy_algorithms: false,
            keepalive_seconds: None,
            auto_commands: None,
            osc52_policy: Osc52Policy::Disabled,
            log_to_file: false,
            record: false,
            agent_forwarding: false,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn labels(rows: &[SidebarRow]) -> Vec<String> {
        rows.iter().map(|row| row.label.to_string()).collect()
    }

    #[test]
    fn folders_come_first_then_sessions_each_in_position_order() {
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
        let sections = build_sections(&data, &BTreeSet::from(["folder:a".to_owned()]));
        let rows = &sections[0].rows;
        assert_eq!(labels(rows), ["Prod", "Lab", "alpha", "orphan", "zeta"]);
        assert!(rows[0].is_disclosure());
        assert_eq!(labels(&rows[0].children), ["Edge", "core"]);
        assert!(!rows[1].is_disclosure(), "an empty folder is a leaf row");
        assert_eq!(rows[0].id.as_str(), "folder:a");
        assert_eq!(rows[2].id.as_str(), "session:s1");
    }

    #[test]
    fn recents_and_profiles_have_their_own_sections() {
        let mut data = CatalogData::default();
        data.snapshot.sessions = vec![session("s1", "alpha", None, 0)];
        data.snapshot.recents = vec!["gone".into(), "s1".into()];
        data.profiles = vec![CredentialProfile {
            id: "p".into(),
            name: "Lab".into(),
            kind: CredentialKind::Key,
            username: None,
            vault_record_id: None,
            snmp_version: None,
            snmp_community_record_id: None,
            auto_commands: None,
            jump_host_id: None,
            created_at: 0,
            updated_at: 0,
        }];
        let sections = build_sections(&data, &BTreeSet::new());
        assert_eq!(labels(&sections[1].rows), ["alpha"]);
        assert_eq!(sections[1].rows[0].id.as_str(), "recent:s1");
        assert_eq!(labels(&sections[2].rows), ["Lab (key)"]);
        assert_eq!(sections[2].title.as_str(), "Credentials");
    }

    #[test]
    fn an_empty_catalogue_has_no_rows() {
        let sections = build_sections(&CatalogData::default(), &BTreeSet::new());
        assert!(sections.iter().all(|section| section.rows.is_empty()));
    }

    #[test]
    fn row_ids_parse_back() {
        assert_eq!(RowRef::parse("folder:x:y"), Some(RowRef::Folder("x:y")));
        assert_eq!(RowRef::parse("session:1"), Some(RowRef::Session("1")));
        assert_eq!(RowRef::parse("recent:1"), Some(RowRef::Recent("1")));
        assert_eq!(RowRef::parse("profile:1"), Some(RowRef::Profile("1")));
        assert_eq!(RowRef::parse("other:1"), None);
        assert_eq!(RowRef::parse("nocolon"), None);
        assert_eq!(folder_row("a"), "folder:a");
    }
}
