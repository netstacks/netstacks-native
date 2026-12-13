//! The sidebar rows of the topology library (`docs/12` M3-T10).
//!
//! The tree is data: [`build_section`] turns a library listing into the
//! **Topologies** section [`Sidebar`](crate::skin::Sidebar) draws, and
//! [`TopoRef`] names what a row id stands for. Row ids carry the library path:
//! `tfolder:Sites` and `topology:Sites/dc1.drawio`.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use nsn_topology::{EXTENSION, LibraryListing};

use crate::skin::{ChromeAction, RowMark, SectionTool, SidebarRow, SidebarSection};
use crate::widgets::IconName;

/// The id of the section.
pub(crate) const TOPOLOGIES: &str = "topologies";

/// What a topology row stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopoRef<'a> {
    /// A folder, by its library path.
    Folder(&'a str),
    /// A topology file, by its library path with the extension.
    Topology(&'a str),
}

impl<'a> TopoRef<'a> {
    /// Parse a row id made by [`folder_row`] or [`topology_row`].
    pub(crate) fn parse(id: &'a str) -> Option<Self> {
        let (prefix, rest) = id.split_once(':')?;
        match prefix {
            "tfolder" => Some(Self::Folder(rest)),
            "topology" => Some(Self::Topology(rest)),
            _ => None,
        }
    }

    /// The folder this row is in, or that it is: where a new item goes.
    pub(crate) fn folder(self) -> &'a str {
        match self {
            Self::Folder(path) => path,
            Self::Topology(path) => parent(path),
        }
    }
}

/// The row id of a folder.
pub(crate) fn folder_row(path: &str) -> String {
    format!("tfolder:{path}")
}

/// The row id of a topology.
pub(crate) fn topology_row(path: &str) -> String {
    format!("topology:{path}")
}

/// The folder part of a library path; empty at the top.
pub(crate) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The last part of a library path.
pub(crate) fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A topology's name: its file name without the extension.
pub(crate) fn name_of(path: &str) -> &str {
    let leaf = leaf(path);
    leaf.strip_suffix(&format!(".{EXTENSION}")).unwrap_or(leaf)
}

/// Which kind of row comes first in a folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TopoSort {
    /// Folders, then topologies.
    #[default]
    FoldersFirst,
    /// Topologies, then folders.
    TopologiesFirst,
}

impl TopoSort {
    /// The order after this one.
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::FoldersFirst => Self::TopologiesFirst,
            Self::TopologiesFirst => Self::FoldersFirst,
        }
    }

    /// What the order is called in a sentence.
    pub(crate) const fn describe(self) -> &'static str {
        match self {
            Self::FoldersFirst => "folders first",
            Self::TopologiesFirst => "topologies first",
        }
    }
}

fn by_name(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn rows_of(
    listing: &LibraryListing,
    folder: &str,
    expanded: &BTreeSet<String>,
    sort: TopoSort,
) -> Vec<SidebarRow> {
    let mut folders: Vec<&String> = listing
        .folders
        .iter()
        .filter(|path| parent(path) == folder)
        .collect();
    folders.sort_by(|a, b| by_name(leaf(a), leaf(b)));
    let mut topologies: Vec<_> = listing
        .topologies
        .iter()
        .filter(|entry| entry.folder == folder)
        .collect();
    topologies.sort_by(|a, b| by_name(&a.name, &b.name));
    let folder_rows = folders.into_iter().map(|path| {
        let id = folder_row(path);
        SidebarRow::new(id.clone(), leaf(path).to_owned())
            .folder()
            .with_children(rows_of(listing, path, expanded, sort))
            .expanded(expanded.contains(&id))
    });
    let topology_rows = topologies.into_iter().map(|entry| {
        SidebarRow::new(topology_row(&entry.path), entry.name.clone())
            .document()
            .with_mark(RowMark::Icon(IconName::File))
    });
    match sort {
        TopoSort::FoldersFirst => folder_rows.chain(topology_rows).collect(),
        TopoSort::TopologiesFirst => topology_rows.chain(folder_rows).collect(),
    }
}

/// The **Topologies** section for `listing`. `expanded` holds the ids of the
/// open folders.
pub(crate) fn build_section(
    listing: &LibraryListing,
    expanded: &BTreeSet<String>,
    sort: TopoSort,
) -> SidebarSection {
    let tools = vec![
        SectionTool {
            action: ChromeAction::NewTopology,
            icon: IconName::Plus,
            on: false,
        },
        SectionTool {
            action: ChromeAction::NewTopologyFolder,
            icon: IconName::FolderPlus,
            on: false,
        },
        SectionTool {
            action: ChromeAction::SortTopologies,
            icon: IconName::Sort,
            on: sort != TopoSort::default(),
        },
        SectionTool {
            action: ChromeAction::RefreshTopologies,
            icon: IconName::Refresh,
            on: false,
        },
    ];
    SidebarSection::new(
        TOPOLOGIES,
        "Topologies",
        rows_of(listing, "", expanded, sort),
    )
    .searchable()
    .collapsible()
    .keep_empty()
    .with_tools(tools)
}

/// What the listing shows of the library, to tell whether a poll found a change.
pub(crate) fn fingerprint(listing: &LibraryListing) -> Vec<(String, Option<i64>, u64)> {
    let mut seen: Vec<_> = listing
        .folders
        .iter()
        .map(|path| (format!("{path}/"), None, 0))
        .chain(
            listing
                .topologies
                .iter()
                .map(|entry| (entry.path.clone(), entry.modified, entry.size)),
        )
        .collect();
    seen.sort();
    seen
}
