//! The topology library in the shell (`docs/12` M3-T10): the **Topologies**
//! sidebar section, its menus, its dialogs, the two-second poll of the folder,
//! File > Open…, Reveal and the topology tabs.
//!
//! Every menu item is the shared action ([`context_items`]); the rows are the
//! shared sidebar's. Changes go through the library source, off the UI thread,
//! and the listing is read again when they are done.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext, Context, Entity, Focusable, PathPromptOptions, Pixels, Point, SharedString,
    Task, Window,
};
use nsn_topology::{LibraryListing, TopologyLocation};

use super::{EditTarget, ShellView};
use crate::dialogs::{TopologyDelete, TopologyDialog, TopologyJob};
use crate::sessions_source::{SourceFailure, SourceReply};
use crate::skin::{
    ChromeAction, DropTarget, SidebarEvent, TabConnectionState, TabData, context_items,
};
use crate::topology_source::TopologySource;
use crate::topology_tree::{
    TOPOLOGIES, TopoRef, TopoSort, build_section, fingerprint, folder_row, name_of, parent,
};
use crate::views::{TopologyEvent, TopologyView};
use crate::widgets::{ContextMenuItem, MenuPlacement};
use nsn_topology::EXTENSION;
use nsn_topology::export::{Format, Scale};

/// How often the library folder is read again, to see what other programs did.
pub(crate) const POLL: Duration = Duration::from_secs(2);

/// What the window knows of the topology library.
pub(super) struct TopologiesUi {
    pub(super) source: Rc<dyn TopologySource>,
    /// The folders and topologies as last read.
    pub(super) listing: LibraryListing,
    /// Ids of the folder rows that are open.
    expanded: BTreeSet<String>,
    /// Every folder the sidebar has shown, so only a new folder starts open.
    seen_folders: BTreeSet<String>,
    sort: TopoSort,
    /// Tabs of unsaved topologies the user closed, while the Discard changes
    /// question is open: kept, so Keep can bring them back.
    pending: Vec<TopologyTab>,
    /// What the listing looked like when the sidebar was last drawn.
    shown: Vec<(String, Option<i64>, u64)>,
    _poll: Task<()>,
}

/// One topology tab: the strip's id for it, where it lives and its view.
pub(super) struct TopologyTab {
    pub(super) id: u64,
    /// `None` while the topology is unsaved.
    location: Option<TopologyLocation>,
    view: Entity<TopologyView>,
}

/// The library path of `location` as a tab title.
fn title_of(location: &TopologyLocation) -> String {
    match location {
        TopologyLocation::Library(path) => name_of(path).to_owned(),
        TopologyLocation::File(path) => path.file_stem().map_or_else(
            || path.display().to_string(),
            |stem| stem.to_string_lossy().into_owned(),
        ),
    }
}

impl ShellView {
    /// Give the window the topology library: the **Topologies** sidebar section,
    /// the tabs, Open Topology… and Reveal.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// serves topology files, and build the action set with
    /// [`ActionSet::with_topology`](crate::skin::ActionSet::with_topology).
    pub fn set_topology_source(&mut self, source: Rc<dyn TopologySource>, cx: &mut Context<Self>) {
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok(Some(reply)) = this.update(cx, |shell, _| {
                    shell.topologies.as_ref().map(|ui| ui.source.list())
                }) else {
                    return;
                };
                let outcome = reply.await;
                if this
                    .update(cx, |shell, cx| shell.apply_listing(outcome, false, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        self.topologies = Some(TopologiesUi {
            source,
            listing: LibraryListing::default(),
            expanded: BTreeSet::new(),
            seen_folders: BTreeSet::new(),
            sort: TopoSort::default(),
            pending: Vec::new(),
            shown: Vec::new(),
            _poll: poll,
        });
        self.reload_topologies(cx);
        cx.notify();
    }

    /// Every topology tab's view, in the order they opened, for tests and tools.
    #[must_use]
    pub fn topology_views(&self) -> Vec<Entity<TopologyView>> {
        self.topology_tabs
            .iter()
            .map(|tab| tab.view.clone())
            .collect()
    }

    /// The view of the selected tab, when it is a topology tab.
    #[must_use]
    pub fn active_topology_view(&self, cx: &App) -> Option<Entity<TopologyView>> {
        let active = self.tab_strip.read(cx).active_id()?;
        self.topology_tabs
            .iter()
            .find(|tab| tab.id == active)
            .map(|tab| tab.view.clone())
    }

    /// The open topology dialog, for tests and tools.
    #[must_use]
    pub fn topology_dialog(&self) -> Option<Entity<TopologyDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(super::DialogKind::Topology(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    pub(super) fn is_topology_tab(&self, id: u64) -> bool {
        self.topology_tabs.iter().any(|tab| tab.id == id)
    }

    /// The file a topology location names on disk, when the library is here.
    pub(super) fn topology_path(&self, location: &TopologyLocation) -> Option<PathBuf> {
        match location {
            TopologyLocation::File(path) => Some(path.clone()),
            TopologyLocation::Library(inside) => {
                let mut path = self.topologies.as_ref()?.source.folder();
                path.extend(inside.split('/'));
                Some(path)
            }
        }
    }

    /// Whether tab `id` shows a view of its own (a Files or topology tab)
    /// instead of terminals, and so has no connection banner.
    pub(super) fn is_view_tab(&self, id: u64) -> bool {
        self.is_files_tab(id) || self.is_topology_tab(id)
    }

    /// Follow a change of theme in the open topology tabs.
    pub(super) fn theme_topologies(&self, cx: &mut Context<Self>) {
        let theme = self.theme;
        for tab in &self.topology_tabs {
            tab.view
                .update(cx, |view, view_cx| view.set_theme(theme, view_cx));
        }
    }

    // ----- reading the library ------------------------------------------------------

    /// Read the library again and draw the sidebar.
    pub(super) fn reload_topologies(&mut self, cx: &mut Context<Self>) {
        let Some(ui) = &self.topologies else {
            return;
        };
        let reply = ui.source.list();
        cx.spawn(async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |shell, cx| shell.apply_listing(outcome, true, cx));
        })
        .detach();
    }

    /// Take what a read found. The poll (`user` is false) draws only when the
    /// folder changed, and says nothing when it cannot be read.
    fn apply_listing(
        &mut self,
        outcome: Result<
            Result<LibraryListing, SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        user: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ui) = &mut self.topologies else {
            return;
        };
        match outcome {
            Ok(Ok(listing)) => {
                let seen = fingerprint(&listing);
                if !user && seen == ui.shown {
                    return;
                }
                for folder in &listing.folders {
                    if ui.seen_folders.insert(folder.clone()) {
                        ui.expanded.insert(folder_row(folder));
                    }
                }
                ui.shown = seen;
                ui.listing = listing;
                self.rebuild_sidebar(cx);
                cx.notify();
            }
            Ok(Err(failure)) if user => self.note = Some(SharedString::from(failure.text)),
            Err(_) if user => {
                self.note = Some(SharedString::new_static(
                    "The topology library did not answer",
                ));
            }
            Ok(Err(_)) | Err(_) => {}
        }
    }

    /// The **Topologies** section for the sidebar, when the window has the library.
    pub(super) fn topologies_section(&self) -> Option<crate::skin::SidebarSection> {
        self.topologies
            .as_ref()
            .map(|ui| build_section(&ui.listing, &ui.expanded, ui.sort))
    }

    /// Open the section, so Show Topology lands on its rows.
    pub(super) fn reveal_topology_section(&mut self, cx: &mut Context<Self>) {
        if let Some(sidebar) = self.sidebar() {
            sidebar.update(cx, |sidebar, sidebar_cx| {
                if sidebar.section_collapsed(TOPOLOGIES) {
                    sidebar.toggle_section(TOPOLOGIES, sidebar_cx);
                }
            });
        }
    }

    // ----- what is selected ---------------------------------------------------------

    /// Whether the selection is topology rows only.
    pub(super) fn selection_is_topology(&self, cx: &App) -> bool {
        let ids = self.selected_ids(cx);
        !ids.is_empty() && ids.iter().all(|id| TopoRef::parse(id).is_some())
    }

    /// The folder a new item goes in: the selected folder, or the folder of the
    /// selected topology, else the top.
    fn topology_folder(&self, cx: &App) -> String {
        self.only_selected(cx)
            .and_then(|id| TopoRef::parse(&id).map(|row| row.folder().to_owned()))
            .unwrap_or_default()
    }

    /// Whether topology action `action` does something now, or `None` when it
    /// is not one the topology rows change the meaning of.
    pub(super) fn topology_action_works(&self, action: ChromeAction, cx: &App) -> Option<bool> {
        let on_rows = self.selection_is_topology(cx);
        let only = self.only_selected(cx).filter(|_| on_rows);
        let row = only.as_deref().and_then(TopoRef::parse);
        match action {
            ChromeAction::OpenTopology => Some(matches!(row, Some(TopoRef::Topology(_)))),
            ChromeAction::ExportTopologyDrawio
            | ChromeAction::ExportTopologySvg
            | ChromeAction::ExportTopologyPng
            | ChromeAction::ExportTopologyJson => Some(
                matches!(row, Some(TopoRef::Topology(_)))
                    || self
                        .active_topology_view(cx)
                        .is_some_and(|view| view.read(cx).name().is_some()),
            ),
            ChromeAction::NewSubfolder if on_rows => Some(matches!(row, Some(TopoRef::Folder(_)))),
            ChromeAction::RenameSelection if on_rows => Some(row.is_some()),
            ChromeAction::ExpandAll | ChromeAction::CollapseAll | ChromeAction::DeleteSelection
                if on_rows =>
            {
                Some(true)
            }
            ChromeAction::NewTopology
            | ChromeAction::NewTopologyFolder
            | ChromeAction::SortTopologies
            | ChromeAction::RefreshTopologies
            | ChromeAction::OpenTopologyFile
            | ChromeAction::RevealTopologies
            | ChromeAction::ShowTopology => Some(true),
            _ => None,
        }
    }

    // ----- the sidebar's events -----------------------------------------------------

    /// A sidebar event about topology rows. Returns whether it was one.
    pub(super) fn topology_event(
        &mut self,
        event: &SidebarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            SidebarEvent::Expanded { id, expanded } if TopoRef::parse(id).is_some() => {
                if let Some(ui) = &mut self.topologies {
                    if *expanded {
                        ui.expanded.insert(id.clone());
                    } else {
                        ui.expanded.remove(id);
                    }
                }
                true
            }
            SidebarEvent::Activated(id) => match TopoRef::parse(id) {
                Some(TopoRef::Topology(path)) => {
                    let location = TopologyLocation::Library(path.to_owned());
                    self.open_topology(location, window, cx);
                    true
                }
                Some(TopoRef::Folder(_)) => true,
                None => false,
            },
            SidebarEvent::Renamed { id, name } if TopoRef::parse(id).is_some() => {
                self.rename_topology_row(id, name, cx);
                true
            }
            SidebarEvent::Moved { ids, target }
                if ids.iter().any(|id| TopoRef::parse(id).is_some()) =>
            {
                self.move_topology_rows(ids, target, cx);
                true
            }
            _ => false,
        }
    }

    fn rename_topology_row(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let Some(ui) = &self.topologies else {
            return;
        };
        let (old, folder, reply) = match TopoRef::parse(id) {
            Some(TopoRef::Topology(path)) => (path, false, ui.source.rename(path, name)),
            Some(TopoRef::Folder(path)) => (path, true, ui.source.rename_folder(path, name)),
            None => return,
        };
        Self::apply_moves(vec![(old.to_owned(), folder, reply)], cx);
    }

    /// Rows were dropped: move the topologies and folders among them into the
    /// folder the drop names. A drop beside a row means that row's folder.
    fn move_topology_rows(&mut self, ids: &[String], target: &DropTarget, cx: &mut Context<Self>) {
        let into = match target {
            DropTarget::Root => String::new(),
            DropTarget::Into(row) => match TopoRef::parse(row) {
                Some(TopoRef::Folder(path)) => path.to_owned(),
                _ => return,
            },
            DropTarget::Before(row) | DropTarget::After(row) => match TopoRef::parse(row) {
                Some(row) => match row {
                    TopoRef::Folder(path) | TopoRef::Topology(path) => parent(path).to_owned(),
                },
                None => return,
            },
        };
        let Some(ui) = &mut self.topologies else {
            return;
        };
        if !into.is_empty() {
            ui.expanded.insert(folder_row(&into));
        }
        let mut jobs = Vec::new();
        for id in ids {
            match TopoRef::parse(id) {
                Some(TopoRef::Topology(path)) if parent(path) != into => {
                    jobs.push((path.to_owned(), false, ui.source.move_to(path, &into)));
                }
                Some(TopoRef::Folder(path)) if parent(path) != into => {
                    jobs.push((path.to_owned(), true, ui.source.move_folder(path, &into)));
                }
                _ => {}
            }
        }
        Self::apply_moves(jobs, cx);
    }

    /// Wait for renames and moves, follow them in the open tabs, say why when
    /// one failed, and read the library again.
    fn apply_moves(jobs: Vec<(String, bool, SourceReply<String>)>, cx: &mut Context<Self>) {
        if jobs.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            for (old, folder, reply) in jobs {
                let outcome = reply.await;
                let _ = this.update(cx, |shell, cx| match outcome {
                    Ok(Ok(new)) => shell.retarget_tabs(&old, &new, folder, cx),
                    Ok(Err(failure)) => shell.note = Some(SharedString::from(failure.text)),
                    Err(_) => {
                        shell.note = Some(SharedString::new_static(
                            "The topology library did not answer",
                        ));
                    }
                });
            }
            let _ = this.update(cx, ShellView::reload_topologies);
        })
        .detach();
    }

    /// The library path `old` is now `new` (a folder, with what it holds, when
    /// `folder`): the tabs that show it follow.
    fn retarget_tabs(&mut self, old: &str, new: &str, folder: bool, cx: &mut Context<Self>) {
        let mut renamed = Vec::new();
        for tab in &mut self.topology_tabs {
            let Some(TopologyLocation::Library(path)) = &tab.location else {
                continue;
            };
            let moved = if folder {
                path.strip_prefix(old)
                    .and_then(|rest| rest.strip_prefix('/'))
                    .map(|rest| format!("{new}/{rest}"))
            } else {
                (path == old).then(|| new.to_owned())
            };
            if let Some(moved) = moved {
                let location = TopologyLocation::Library(moved);
                tab.location = Some(location.clone());
                tab.view
                    .update(cx, |view, _| view.set_location(location.clone()));
                renamed.push((tab.id, title_of(&location)));
            }
        }
        for (id, title) in renamed {
            self.tab_strip.update(cx, |strip, strip_cx| {
                strip.set_title(id, title.into(), strip_cx);
            });
        }
    }

    // ----- actions ------------------------------------------------------------------

    /// Run topology action `action`.
    pub(super) fn perform_topology(
        &mut self,
        action: ChromeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ChromeAction::NewTopology => {
                let folder = self.topology_folder(cx);
                self.open_topology_dialog(TopologyJob::NewTopology { folder }, window, cx);
            }
            ChromeAction::NewTopologyFolder => {
                let parent = self.topology_folder(cx);
                self.open_topology_dialog(TopologyJob::NewFolder { parent }, window, cx);
            }
            ChromeAction::SortTopologies => self.cycle_topology_sort(cx),
            ChromeAction::RefreshTopologies => self.reload_topologies(cx),
            ChromeAction::OpenTopologyFile => Self::choose_topology_file(window, cx),
            ChromeAction::OpenTopology => {
                if let Some(id) = self.only_selected(cx)
                    && let Some(TopoRef::Topology(path)) = TopoRef::parse(&id)
                {
                    let location = TopologyLocation::Library(path.to_owned());
                    self.open_topology(location, window, cx);
                }
            }
            ChromeAction::RevealTopologies => self.reveal_topology(cx),
            ChromeAction::ExportTopologyDrawio => self.export_topology(Format::Drawio, window, cx),
            ChromeAction::ExportTopologySvg => self.export_topology(Format::Svg, window, cx),
            ChromeAction::ExportTopologyPng => {
                self.export_topology(Format::Png(Scale::X2), window, cx);
            }
            ChromeAction::ExportTopologyJson => self.export_topology(Format::Json, window, cx),
            _ => {}
        }
    }

    /// The shared tree actions, when the selection is topology rows. Returns
    /// whether `action` was one of them.
    pub(super) fn perform_topology_selection(
        &mut self,
        action: ChromeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.selection_is_topology(cx) {
            return false;
        }
        match action {
            ChromeAction::NewSubfolder => {
                self.perform_topology(ChromeAction::NewTopologyFolder, window, cx);
            }
            ChromeAction::RenameSelection => {
                if let (Some(sidebar), Some(id)) = (self.sidebar(), self.only_selected(cx)) {
                    sidebar.update(cx, |sidebar, sidebar_cx| {
                        sidebar.begin_rename(&id, window, sidebar_cx);
                    });
                }
            }
            ChromeAction::ExpandAll | ChromeAction::CollapseAll => {
                if let Some(sidebar) = self.sidebar() {
                    let open = action == ChromeAction::ExpandAll;
                    sidebar.update(cx, |sidebar, sidebar_cx| {
                        sidebar.set_all_expanded(open, sidebar_cx);
                    });
                }
            }
            ChromeAction::DeleteSelection => self.delete_topology_selection(window, cx),
            _ => return false,
        }
        true
    }

    fn cycle_topology_sort(&mut self, cx: &mut Context<Self>) {
        let Some(ui) = &mut self.topologies else {
            return;
        };
        ui.sort = ui.sort.next();
        self.note = Some(SharedString::from(format!(
            "Topologies sorted: {}",
            ui.sort.describe()
        )));
        self.rebuild_sidebar(cx);
        cx.notify();
    }

    /// File > Open…: choose a `.drawio` file and open it where it is.
    fn choose_topology_file(window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.open_topology(TopologyLocation::File(path), window, cx);
            });
        })
        .detach();
    }

    /// Show the selected topology or folder, or the library folder, in the
    /// system's file manager.
    fn reveal_topology(&self, cx: &mut Context<Self>) {
        let Some(ui) = &self.topologies else {
            return;
        };
        if !self.selection_is_topology(cx)
            && let Some(view) = self.active_topology_view(cx)
            && let Some(location) = view.read(cx).location()
            && let Some(path) = self.topology_path(location)
        {
            cx.reveal_path(&path);
            return;
        }
        let mut path: PathBuf = ui.source.folder();
        if self.selection_is_topology(cx)
            && let Some(id) = self.only_selected(cx)
            && let Some(row) = TopoRef::parse(&id)
        {
            let (TopoRef::Folder(inside) | TopoRef::Topology(inside)) = row;
            path.extend(inside.split('/'));
        }
        cx.reveal_path(&path);
    }

    // ----- dialogs ------------------------------------------------------------------

    fn open_topology_dialog(
        &mut self,
        job: TopologyJob,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let Some(source) = self.topologies.as_ref().map(|ui| Rc::clone(&ui.source)) else {
            return;
        };
        let theme = self.theme;
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| TopologyDialog::new(job, source, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(
            super::DialogKind::Topology(dialog),
            subscription,
            window,
            cx,
        );
    }

    /// Confirm deleting the selected topologies and folders. A folder's
    /// confirmation lists what it holds, read from the library now.
    fn delete_topology_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let Some(source) = self.topologies.as_ref().map(|ui| Rc::clone(&ui.source)) else {
            return;
        };
        let mut pending = Vec::new();
        for id in self.selected_ids(cx) {
            match TopoRef::parse(&id) {
                Some(TopoRef::Topology(path)) => pending.push((path.to_owned(), None)),
                Some(TopoRef::Folder(path)) => {
                    pending.push((path.to_owned(), Some(source.folder_contents(path))));
                }
                None => {}
            }
        }
        if pending.is_empty() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut items = Vec::new();
            for (path, contents) in pending {
                let name = if contents.is_some() {
                    path.rsplit('/').next().unwrap_or(&path).to_owned()
                } else {
                    name_of(&path).to_owned()
                };
                items.push(match contents {
                    None => TopologyDelete::Topology { path, name },
                    Some(reply) => {
                        let holds = reply.await.ok().and_then(Result::ok).unwrap_or_default();
                        TopologyDelete::Folder { path, name, holds }
                    }
                });
            }
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.open_topology_dialog(TopologyJob::Delete(items), window, cx);
            });
        })
        .detach();
    }

    /// A delete went through: close the tabs of what it removed.
    pub(super) fn topologies_deleted(&mut self, items: &[TopologyDelete], cx: &mut Context<Self>) {
        let gone: Vec<u64> = self
            .topology_tabs
            .iter()
            .filter(|tab| {
                let Some(TopologyLocation::Library(path)) = &tab.location else {
                    return false;
                };
                items.iter().any(|item| match item {
                    TopologyDelete::Topology { path: deleted, .. } => deleted == path,
                    TopologyDelete::Folder { path: deleted, .. } => path
                        .strip_prefix(deleted.as_str())
                        .is_some_and(|rest| rest.starts_with('/')),
                })
            })
            .map(|tab| tab.id)
            .collect();
        for id in gone {
            self.tab_strip
                .update(cx, |strip, strip_cx| strip.close(id, strip_cx));
        }
    }

    // ----- the context menu -----------------------------------------------------------

    /// The sections of the menu for the selected topology rows, or `None` when
    /// they are not topology rows.
    pub(super) fn topology_menu(rows: &[String]) -> Option<Vec<Vec<ChromeAction>>> {
        use ChromeAction as A;
        if rows.is_empty() || !rows.iter().all(|id| TopoRef::parse(id).is_some()) {
            return None;
        }
        Some(match rows {
            [only] => match TopoRef::parse(only) {
                Some(TopoRef::Folder(_)) => vec![
                    vec![A::NewTopology, A::NewSubfolder],
                    vec![A::RenameSelection, A::ExpandAll, A::CollapseAll],
                    vec![A::RevealTopologies],
                    vec![A::DeleteSelection],
                ],
                _ => vec![
                    vec![A::OpenTopology],
                    vec![
                        A::ExportTopologyDrawio,
                        A::ExportTopologySvg,
                        A::ExportTopologyPng,
                        A::ExportTopologyJson,
                    ],
                    vec![A::RenameSelection, A::RevealTopologies],
                    vec![A::DeleteSelection],
                ],
            },
            _ => vec![vec![A::DeleteSelection]],
        })
    }

    /// Open the menu of topology rows `rows` at `position`.
    pub(super) fn open_topology_menu(
        &mut self,
        rows: &[String],
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sections) = Self::topology_menu(rows) else {
            return false;
        };
        let state = self
            .action_state(EditTarget::Nothing, window, cx)
            .with_selection(rows.len());
        let mut items = Vec::new();
        for section in &sections {
            let section = context_items(&[section.as_slice()], &state, self.skin);
            if section.is_empty() {
                continue;
            }
            if !items.is_empty() {
                items.push(ContextMenuItem::separator());
            }
            items.extend(section);
        }
        self.context_target = Some(EditTarget::Nothing);
        self.context_menu.update(cx, |menu, menu_cx| {
            menu.open(
                "Topologies",
                items,
                MenuPlacement::Pointer(position),
                window,
                menu_cx,
            );
        });
        self.refresh_actions(window, cx);
        true
    }

    // ----- the tabs ---------------------------------------------------------------------

    /// Select the tab of `location`, opening it first when there is none.
    pub fn open_topology(
        &mut self,
        location: TopologyLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.topologies.as_ref().map(|ui| Rc::clone(&ui.source)) else {
            return;
        };
        if let Some(tab) = self
            .topology_tabs
            .iter()
            .find(|tab| tab.location.as_ref() == Some(&location))
        {
            let (id, view) = (tab.id, tab.view.clone());
            self.tab_strip
                .update(cx, |strip, strip_cx| strip.select(id, strip_cx));
            Self::focus_topology(&view, window, cx);
            return;
        }
        let theme = self.theme;
        let opened = location.clone();
        let view = cx.new(|view_cx| TopologyView::new(theme, opened, &source, window, view_cx));
        let id = self.fresh_id();
        let data = TabData::new(id, title_of(&location), TabConnectionState::Document);
        self.topology_tabs.push(TopologyTab {
            id,
            location: Some(location),
            view: view.clone(),
        });
        Self::watch_topology(&view, id, window, cx);
        self.tab_strip
            .update(cx, |strip, strip_cx| strip.add(data, strip_cx));
        Self::focus_topology(&view, window, cx);
        self.refresh_actions(window, cx);
        cx.notify();
    }

    fn focus_topology(view: &Entity<TopologyView>, window: &mut Window, cx: &mut App) {
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// A topology tab closed: drop its view.
    pub(super) fn close_topology_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(position) = self.topology_tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        if self.topology_tabs[position].view.read(cx).is_unsaved() {
            self.ask_to_discard(position, window, cx);
            return;
        }
        let had_focus = self.topology_tabs[position]
            .view
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        self.topology_tabs.remove(position);
        if had_focus {
            self.focus_active_terminal_unchecked(window, cx);
        }
        self.refresh_actions(window, cx);
        cx.notify();
    }
}

// ----- unsaved topologies, Save and Export ------------------------------------------------

/// The tab title of an unsaved topology.
fn unsaved_title(name: &str) -> String {
    format!("{name} \u{2022} Unsaved")
}

impl ShellView {
    /// Open a tab for a topology that has no file yet, such as what discovery
    /// (`docs/12` T15) or traceroute (T16) made. It is **unsaved**: it lives in
    /// this window only, and nothing is written until the user chooses **Save
    /// topology**. Closing its tab asks before discarding it.
    ///
    /// Returns the tab's view, or `None` when the window has no topology library.
    pub fn open_unsaved_topology(
        &mut self,
        topology: nsn_topology::Topology,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TopologyView>> {
        let source = self.topologies.as_ref().map(|ui| Rc::clone(&ui.source))?;
        let theme = self.theme;
        let title = unsaved_title(&topology.name);
        let view = cx.new(|view_cx| TopologyView::unsaved(theme, topology, &source, view_cx));
        let id = self.fresh_id();
        let data = TabData::new(id, title, TabConnectionState::Document);
        self.topology_tabs.push(TopologyTab {
            id,
            location: None,
            view: view.clone(),
        });
        Self::watch_topology(&view, id, window, cx);
        self.tab_strip
            .update(cx, |strip, strip_cx| strip.add(data, strip_cx));
        Self::focus_topology(&view, window, cx);
        self.refresh_actions(window, cx);
        cx.notify();
        Some(view)
    }

    /// Follow what a topology tab asks for: **Save topology** opens the name dialog.
    pub(super) fn watch_topology(
        view: &Entity<TopologyView>,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            view,
            window,
            move |shell, view, event: &TopologyEvent, window, cx| match event {
                TopologyEvent::SaveRequested => {
                    let Some(topology) = view.read(cx).topology_to_save() else {
                        return;
                    };
                    let folder = shell.topology_folder(cx);
                    shell.open_topology_dialog(
                        TopologyJob::Save {
                            tab: id,
                            folder,
                            topology: Box::new(topology),
                        },
                        window,
                        cx,
                    );
                }
            },
        )
        .detach();
    }

    /// The save went through: the tab now shows the file.
    pub(super) fn topology_saved(
        &mut self,
        tab: u64,
        folder: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let path = if folder.is_empty() {
            format!("{name}.{EXTENSION}")
        } else {
            format!("{folder}/{name}.{EXTENSION}")
        };
        let location = TopologyLocation::Library(path);
        let Some(entry) = self.topology_tabs.iter_mut().find(|entry| entry.id == tab) else {
            return;
        };
        entry.location = Some(location.clone());
        let title = title_of(&location);
        entry
            .view
            .update(cx, |view, view_cx| view.saved(location, view_cx));
        self.tab_strip.update(cx, |strip, strip_cx| {
            strip.set_title(tab, title.into(), strip_cx);
        });
    }

    /// The user closed the tab of an unsaved topology: keep its view aside and
    /// ask. **Keep** brings the tab back, **Discard** drops the topology.
    fn ask_to_discard(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.topology_tabs.remove(position);
        let (id, name) = (
            tab.id,
            tab.view.read(cx).name().unwrap_or_default().to_owned(),
        );
        if let Some(ui) = &mut self.topologies {
            ui.pending.push(tab);
        }
        self.open_topology_dialog(TopologyJob::Discard { tab: id, name }, window, cx);
        // Another dialog is open: do not lose the topology; keep the tab.
        if self.topology_dialog().is_none() {
            self.keep_topology_tab(id, window, cx);
        }
    }

    /// **Keep** was chosen (or no question could be asked): the tab is back.
    pub(super) fn keep_topology_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ui) = &mut self.topologies else {
            return;
        };
        let Some(position) = ui.pending.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = ui.pending.remove(position);
        let name = tab.view.read(cx).name().unwrap_or_default().to_owned();
        let view = tab.view.clone();
        let data = TabData::new(id, unsaved_title(&name), TabConnectionState::Document);
        self.topology_tabs.push(tab);
        self.tab_strip
            .update(cx, |strip, strip_cx| strip.add(data, strip_cx));
        Self::focus_topology(&view, window, cx);
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// **Discard** was chosen: the topology is gone, and was never on disk.
    pub(super) fn discard_topology_tab(&mut self, id: u64) {
        if let Some(ui) = &mut self.topologies {
            ui.pending.retain(|tab| tab.id != id);
        }
    }

    /// Ask where to write a topology in `format`, then write it: the selected
    /// row's file when the sidebar has one, else the topology in the active tab.
    fn export_topology(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.topologies.as_ref().map(|ui| Rc::clone(&ui.source)) else {
            return;
        };
        let row = self
            .only_selected(cx)
            .filter(|_| self.selection_is_topology(cx))
            .and_then(|id| match TopoRef::parse(&id) {
                Some(TopoRef::Topology(path)) => Some(path.to_owned()),
                _ => None,
            });
        let Some(path) = row else {
            if let Some(view) = self.active_topology_view(cx) {
                view.update(cx, |view, view_cx| view.export(format, window, view_cx));
            }
            return;
        };
        let name = name_of(&path).to_owned();
        let start = std::env::home_dir().unwrap_or_default();
        let picked =
            cx.prompt_for_new_path(&start, Some(&format!("{name}.{}", format.extension())));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut target))) = picked.await else {
                return;
            };
            if target.extension().is_none() {
                target.set_extension(format.extension());
            }
            let shown = target.display().to_string();
            let outcome = match source.read(TopologyLocation::Library(path)).await {
                Ok(Ok(loaded)) => source
                    .export(
                        loaded.topology,
                        format,
                        nsn_topology::Direction::default(),
                        target,
                    )
                    .await
                    .unwrap_or_else(|_| Err(SourceFailure::other("The export did not finish."))),
                Ok(Err(failure)) => Err(failure),
                Err(_) => Err(SourceFailure::other("The topology library did not answer.")),
            };
            let note = match outcome {
                Ok(()) => format!("Exported {name} to {shown}"),
                Err(failure) => failure.text,
            };
            let _ = this.update(cx, |shell, cx| {
                shell.note = Some(SharedString::from(note));
                cx.notify();
            });
        })
        .detach();
    }
}
