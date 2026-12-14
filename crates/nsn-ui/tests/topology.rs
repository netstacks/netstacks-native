//! The topology library in the UI (`docs/12` M3-T10): the **Topologies**
//! sidebar section over a real library folder, its dialogs, the two-second
//! poll, File > Open…, the topology tab and the palette.
//!
//! The source is the real `nsn_topology::Library` over a temporary folder,
//! answered at once. No threads, PTYs or sockets (`docs/09` ground rules).

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};
use nsn_topology::export::Format;
use nsn_topology::{
    DeviceDraft, DeviceKind, Endpoint, Library, Protocol, Topology, TopologyLocation,
};
use nsn_ui::dialogs::{PaletteDialog, TopologyDelete, TopologyJob};
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceFailure,
    SourceReply,
};
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, DropTarget, SidebarEvent, TabConnectionState};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::topology_source::FolderTopologySource;
use nsn_ui::views::{TopologyState, TopologyView};
use nsn_ui::widgets::Modal;
use tempfile::TempDir;
use tokio::sync::oneshot;

const SKIN: Skin = Skin::Gnome;

fn theme() -> Theme {
    tokens(SKIN, Theme::dark())
}

fn flush(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, app| {
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        });
    }
    cx.run_until_parked();
}

// ----- fakes ---------------------------------------------------------------

fn answered<T: Send + 'static>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (sender, receiver) = oneshot::channel();
    assert!(sender.send(value).is_ok());
    receiver
}

/// A catalogue with nothing saved: the sidebar then shows its empty state and
/// the topology library under it.
struct EmptyCatalogue;

impl SessionsSource for EmptyCatalogue {
    fn load(&self) -> SourceReply<CatalogData> {
        answered(Ok(CatalogData::default()))
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        answered(Ok("saved".to_owned()))
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn remove_recent(&self, _key: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_session(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_folder(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn delete_profile(&self, _id: &str) -> SourceReply<()> {
        answered(Ok(()))
    }
}

struct OpenedTab {
    _commands: Receiver<TabCommand>,
    _events: TabEventSender,
}

#[derive(Default)]
struct FakeTabs {
    opened: RefCell<Vec<OpenedTab>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.opened.borrow_mut().push(OpenedTab {
            _commands: commands,
            _events: events,
        });
        Ok(input)
    }
}

// ----- harness -------------------------------------------------------------

struct Harness {
    shell: Entity<ShellView>,
    library: Library,
    root: PathBuf,
    dir: TempDir,
}

/// A library folder with a `Sites` folder holding `dc1` and `dc2`, and `lab`
/// at the top.
fn seed(library: &Library) {
    library.create_folder("", "Sites").expect("folder");
    library.create("Sites", "dc1").expect("dc1");
    library.create("Sites", "dc2").expect("dc2");
    library.create("", "lab").expect("lab");
}

fn harness(with_topology: bool, cx: &mut TestAppContext) -> (Harness, &mut VisualTestContext) {
    let dir = tempfile::tempdir().expect("temporary folder");
    let root = dir.path().join("topologies");
    let library = Library::open(root.clone()).expect("library");
    seed(&library);
    let source = Rc::new(FolderTopologySource::open(root.clone()).expect("source"));
    let actions = if with_topology {
        ActionSet::local_shell(SKIN, false)
            .with_sessions()
            .with_topology()
    } else {
        ActionSet::local_shell(SKIN, false).with_sessions()
    };
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            SKIN,
            theme(),
            actions,
            Rc::new(FakeTabs::default()),
            None,
            window,
            cx,
        );
        shell.set_sessions_source(Rc::new(EmptyCatalogue), window, cx);
        if with_topology {
            shell.set_topology_source(source, cx);
        }
        shell
    });
    flush(cx);
    (
        Harness {
            shell,
            library,
            root,
            dir,
        },
        cx,
    )
}

impl Harness {
    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn sidebar(&self, cx: &mut VisualTestContext) -> Entity<nsn_ui::skin::Sidebar> {
        self.shell
            .read_with(cx, |shell, _| shell.sidebar())
            .expect("the window has a sidebar")
    }

    /// The rows the tree shows: label and level.
    fn rows(&self, cx: &mut VisualTestContext) -> Vec<(String, usize)> {
        self.sidebar(cx).read_with(cx, |sidebar, _| {
            sidebar
                .accessibility()
                .rows
                .iter()
                .map(|row| (row.label.to_string(), row.level))
                .collect()
        })
    }

    fn select(&self, id: &str, cx: &mut VisualTestContext) {
        self.sidebar(cx)
            .update(cx, |sidebar, cx| sidebar.select(id, cx));
        flush(cx);
    }

    fn emit(&self, event: SidebarEvent, cx: &mut VisualTestContext) {
        self.sidebar(cx).update(cx, |_sidebar, cx| cx.emit(event));
        flush(cx);
    }

    fn titles(&self, cx: &mut VisualTestContext) -> Vec<String> {
        let strip = self.shell.read_with(cx, |shell, _| shell.tab_strip());
        strip.read_with(cx, |strip, _| {
            strip
                .tabs()
                .iter()
                .map(|tab| tab.title.to_string())
                .collect()
        })
    }

    fn dialog_modal(&self, cx: &mut VisualTestContext) -> Entity<Modal> {
        self.shell
            .read_with(cx, |shell, _| shell.topology_dialog())
            .expect("a topology dialog is open")
            .read_with(cx, |dialog, _| dialog.modal())
    }

    fn on_disk(&self, path: &str) -> bool {
        self.root.join(path).exists()
    }
}

fn labels(rows: &[(String, usize)]) -> Vec<&str> {
    rows.iter().map(|(label, _)| label.as_str()).collect()
}

fn confirm(modal: &Entity<Modal>, cx: &mut VisualTestContext) {
    modal.update_in(cx, Modal::confirm);
    flush(cx);
}

// ----- the section ---------------------------------------------------------

#[gpui::test]
fn the_section_lists_folders_first_and_sorting_puts_topologies_first(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    let rows = h.rows(cx);
    // The empty catalogue's sessions are not rows; the library is, with its
    // folder open so a new topology is in view.
    assert_eq!(labels(&rows), ["Sites", "dc1", "dc2", "lab"]);
    assert_eq!(
        rows.iter().map(|(_, level)| *level).collect::<Vec<_>>(),
        [1, 2, 2, 1]
    );
    h.perform(ChromeAction::SortTopologies, cx);
    assert_eq!(labels(&h.rows(cx)), ["lab", "Sites", "dc1", "dc2"]);
    h.perform(ChromeAction::SortTopologies, cx);
    assert_eq!(labels(&h.rows(cx)), ["Sites", "dc1", "dc2", "lab"]);
}

#[gpui::test]
fn a_backend_without_a_library_has_no_section_and_no_actions(cx: &mut TestAppContext) {
    let (h, cx) = harness(false, cx);
    assert_eq!(h.rows(cx).len(), 0);
    let available = h.shell.read_with(cx, ShellView::available_actions);
    for action in [
        ChromeAction::NewTopology,
        ChromeAction::NewTopologyFolder,
        ChromeAction::SortTopologies,
        ChromeAction::RefreshTopologies,
        ChromeAction::OpenTopologyFile,
        ChromeAction::RevealTopologies,
        ChromeAction::ShowTopology,
    ] {
        assert!(!available.contains(action), "{action:?}");
    }
}

#[gpui::test]
fn the_actions_are_offered_when_the_library_is(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    let available = h.shell.read_with(cx, ShellView::available_actions);
    for action in [
        ChromeAction::NewTopology,
        ChromeAction::NewTopologyFolder,
        ChromeAction::SortTopologies,
        ChromeAction::RefreshTopologies,
        ChromeAction::OpenTopologyFile,
        ChromeAction::RevealTopologies,
        ChromeAction::ShowTopology,
    ] {
        assert!(available.contains(action), "{action:?}");
    }
}

// ----- new, rename, move, delete -------------------------------------------

#[gpui::test]
fn new_topology_makes_a_file_in_the_selected_folder_and_refuses_a_taken_name(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(true, cx);
    h.select("tfolder:Sites", cx);
    h.perform(ChromeAction::NewTopology, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.topology_dialog())
        .expect("the dialog opened");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.job().clone()),
        TopologyJob::NewTopology {
            folder: "Sites".to_owned()
        }
    );
    let name = dialog
        .read_with(cx, |dialog, _| dialog.name_field())
        .expect("a name field");
    // An empty name is refused and nothing is made.
    confirm(&h.dialog_modal(cx), cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.error()).is_some());
    // A name that is taken (ignoring case) is refused by the library.
    name.update(cx, |field, cx| field.set_text("DC1", cx));
    confirm(&h.dialog_modal(cx), cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.error()).is_some());
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.topology_dialog().is_some())
    );
    name.update(cx, |field, cx| field.set_text("dc3", cx));
    confirm(&h.dialog_modal(cx), cx);
    assert!(h.on_disk("Sites/dc3.drawio"));
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.topology_dialog().is_none())
    );
    assert_eq!(labels(&h.rows(cx)), ["Sites", "dc1", "dc2", "dc3", "lab"]);
}

#[gpui::test]
fn new_folder_makes_a_subfolder_of_the_selected_folder(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.select("tfolder:Sites", cx);
    // The folder menu's New Subfolder is the topology folder dialog here.
    h.perform(ChromeAction::NewSubfolder, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.topology_dialog())
        .expect("the dialog opened");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.job().clone()),
        TopologyJob::NewFolder {
            parent: "Sites".to_owned()
        }
    );
    let name = dialog
        .read_with(cx, |dialog, _| dialog.name_field())
        .expect("a name field");
    name.update(cx, |field, cx| field.set_text("East", cx));
    confirm(&h.dialog_modal(cx), cx);
    assert!(h.on_disk("Sites/East"));
    assert!(
        h.rows(cx)
            .iter()
            .any(|(label, level)| label == "East" && *level == 2)
    );
}

#[gpui::test]
fn rename_in_place_renames_the_file(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.select("topology:lab.drawio", cx);
    h.perform(ChromeAction::RenameSelection, cx);
    let sidebar = h.sidebar(cx);
    assert_eq!(
        sidebar.read_with(cx, |sidebar, _| sidebar.renaming().map(ToString::to_string)),
        Some("topology:lab.drawio".to_owned())
    );
    h.emit(
        SidebarEvent::Renamed {
            id: "topology:lab.drawio".to_owned(),
            name: "core".to_owned(),
        },
        cx,
    );
    assert!(h.on_disk("core.drawio"));
    assert!(!h.on_disk("lab.drawio"));
    assert!(h.rows(cx).iter().any(|(label, _)| label == "core"));
}

#[gpui::test]
fn dragging_a_topology_onto_a_folder_moves_the_file(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.emit(
        SidebarEvent::Moved {
            ids: vec!["topology:lab.drawio".into()],
            target: DropTarget::Into("tfolder:Sites".to_owned()),
        },
        cx,
    );
    assert!(h.on_disk("Sites/lab.drawio"));
    assert!(!h.on_disk("lab.drawio"));
    // A drop on the top moves it back.
    h.emit(
        SidebarEvent::Moved {
            ids: vec!["topology:Sites/lab.drawio".into()],
            target: DropTarget::Root,
        },
        cx,
    );
    assert!(h.on_disk("lab.drawio"));
}

#[gpui::test]
fn deleting_a_folder_lists_what_it_holds_and_removes_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.select("tfolder:Sites", cx);
    h.perform(ChromeAction::DeleteSelection, cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.topology_dialog())
        .expect("the confirmation opened");
    let job = dialog.read_with(cx, |dialog, _| dialog.job().clone());
    let TopologyJob::Delete(items) = job else {
        panic!("a delete confirmation, not {job:?}");
    };
    let [TopologyDelete::Folder { path, holds, .. }] = items.as_slice() else {
        panic!("one folder, not {items:?}");
    };
    assert_eq!(path, "Sites");
    let held: Vec<&str> = holds
        .topologies
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(held, ["Sites/dc1.drawio", "Sites/dc2.drawio"]);
    // Nothing is deleted until it is confirmed.
    assert!(h.on_disk("Sites/dc1.drawio"));
    confirm(&h.dialog_modal(cx), cx);
    assert!(!h.on_disk("Sites"));
    assert_eq!(labels(&h.rows(cx)), ["lab"]);
}

#[gpui::test]
fn deleting_an_open_topology_closes_its_tab(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.emit(
        SidebarEvent::Activated("topology:lab.drawio".to_owned()),
        cx,
    );
    assert_eq!(h.titles(cx).last().map(String::as_str), Some("lab"));
    h.select("topology:lab.drawio", cx);
    h.perform(ChromeAction::DeleteSelection, cx);
    confirm(&h.dialog_modal(cx), cx);
    assert!(!h.titles(cx).iter().any(|title| title == "lab"));
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.topology_views().is_empty())
    );
}

// ----- the poll ------------------------------------------------------------

#[gpui::test]
fn the_poll_shows_what_other_programs_did_to_the_folder(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.library.create("", "outside").expect("another program");
    // Nothing yet: the folder is read every two seconds, not on every frame.
    cx.executor().advance_clock(Duration::from_millis(1500));
    flush(cx);
    assert!(!labels(&h.rows(cx)).contains(&"outside"));
    cx.executor().advance_clock(Duration::from_millis(600));
    flush(cx);
    assert!(labels(&h.rows(cx)).contains(&"outside"));
    // And what was removed outside goes too.
    h.library.delete("outside.drawio").expect("removed");
    cx.executor().advance_clock(Duration::from_secs(2));
    flush(cx);
    assert!(!labels(&h.rows(cx)).contains(&"outside"));
}

// ----- tabs and Open… ------------------------------------------------------

#[gpui::test]
fn activating_a_topology_opens_a_tab_that_says_no_preview_yet(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    let tabs = h.titles(cx).len();
    h.emit(
        SidebarEvent::Activated("topology:Sites/dc1.drawio".to_owned()),
        cx,
    );
    h.emit(
        SidebarEvent::Activated("topology:Sites/dc1.drawio".to_owned()),
        cx,
    );
    assert_eq!(h.titles(cx).len(), tabs + 1, "one tab per topology");
    let views = h.shell.read_with(cx, |shell, _| shell.topology_views());
    let [view] = views.as_slice() else {
        panic!("one topology view");
    };
    assert_eq!(
        view.read_with(cx, |view, _| view.state().clone()),
        TopologyState::Ready {
            name: "dc1".to_owned(),
            devices: 0,
            links: 0
        }
    );
    let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
    let state = strip.read_with(cx, |strip, _| strip.tabs().last().map(|tab| tab.state));
    assert_eq!(state, Some(TabConnectionState::Document));
    assert!(
        h.shell
            .read_with(cx, ShellView::active_topology_view)
            .is_some()
    );
    // The header names the file; the status line has no connection or size.
    let (title, subtitle) = h.shell.read_with(cx, ShellView::heading);
    assert_eq!(title.as_ref(), "dc1");
    assert!(subtitle.ends_with("dc1.drawio"), "{subtitle}");
    let status = h.shell.read_with(cx, ShellView::status_text);
    assert!(!status.contains("Connect"), "{status}");
    assert!(!status.contains("Document"), "{status}");
    // Closing the tab drops the view.
    let id = strip
        .read_with(cx, |strip, _| strip.active_id())
        .expect("active");
    strip.update(cx, |strip, cx| strip.close(id, cx));
    flush(cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.topology_views().is_empty())
    );
}

#[gpui::test]
fn a_renamed_topology_keeps_its_tab_under_the_new_name(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.emit(
        SidebarEvent::Activated("topology:lab.drawio".to_owned()),
        cx,
    );
    h.emit(
        SidebarEvent::Renamed {
            id: "topology:lab.drawio".to_owned(),
            name: "core".to_owned(),
        },
        cx,
    );
    assert_eq!(h.titles(cx).last().map(String::as_str), Some("core"));
    let views = h.shell.read_with(cx, |shell, _| shell.topology_views());
    assert_eq!(
        views[0].read_with(cx, |view, _| view.location().cloned()),
        Some(TopologyLocation::Library("core.drawio".to_owned()))
    );
}

#[gpui::test]
fn file_open_opens_a_drawio_file_in_place_without_copying_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    let elsewhere = h.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).expect("folder");
    let other = Library::open(elsewhere.clone()).expect("another library");
    other.create("", "branch").expect("file");
    let file: PathBuf = elsewhere.join("branch.drawio");
    h.perform(ChromeAction::OpenTopologyFile, cx);
    assert!(cx.did_prompt_for_paths(), "the system chooser opened");
    let chosen = file.clone();
    cx.simulate_path_prompt_response(move |_options| Some(vec![chosen]));
    flush(cx);
    let views = h.shell.read_with(cx, |shell, _| shell.topology_views());
    let [view] = views.as_slice() else {
        panic!("the file opened in a tab");
    };
    assert_eq!(
        view.read_with(cx, |view, _| view.location().cloned()),
        Some(TopologyLocation::File(file))
    );
    assert!(matches!(
        view.read_with(cx, |view, _| view.state().clone()),
        TopologyState::Ready { .. }
    ));
    // Opened in place: the library did not gain a copy.
    assert!(!h.on_disk("branch.drawio"));
    assert_eq!(h.titles(cx).last().map(String::as_str), Some("branch"));
}

#[gpui::test]
fn a_file_that_is_not_a_diagram_fails_the_tab_and_says_why(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    let broken: &Path = &h.dir.path().join("broken.drawio");
    std::fs::write(broken, "not xml at all <<<").expect("file");
    h.shell.update_in(cx, |shell, window, cx| {
        shell.open_topology(TopologyLocation::File(broken.to_path_buf()), window, cx);
    });
    flush(cx);
    let views = h.shell.read_with(cx, |shell, _| shell.topology_views());
    assert!(matches!(
        views[0].read_with(cx, |view, _| view.state().clone()),
        TopologyState::Failed(_)
    ));
    let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
    let state = strip.read_with(cx, |strip, _| strip.tabs().last().map(|tab| tab.state));
    assert_eq!(state, Some(TabConnectionState::Document));
    // The banner of a failed terminal (with Reconnect) is not shown for it.
    assert_eq!(h.shell.read_with(cx, ShellView::banner_actions).len(), 0);
}

// ----- the palette ---------------------------------------------------------

fn palette_names(palette: &Entity<PaletteDialog>, cx: &mut VisualTestContext) -> Vec<String> {
    palette.read_with(cx, |palette, cx| {
        palette
            .accessibility(cx)
            .rows
            .iter()
            .map(|row| row.name.to_string())
            .collect()
    })
}

#[gpui::test]
fn the_palette_finds_topologies_and_show_topology_and_opens_a_hit(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.perform(ChromeAction::CommandPalette, cx);
    let palette = h
        .shell
        .read_with(cx, |shell, _| shell.palette_dialog())
        .expect("the palette opened");
    palette.update(cx, |palette, cx| palette.set_query("Show Topology", cx));
    flush(cx);
    assert!(
        palette_names(&palette, cx)
            .iter()
            .any(|name| name.starts_with("Show Topology")),
        "{:?}",
        palette_names(&palette, cx)
    );
    palette.update(cx, |palette, cx| palette.set_query("dc2", cx));
    flush(cx);
    let names = palette_names(&palette, cx);
    assert!(
        names.iter().any(|name| name.starts_with("dc2")),
        "{names:?}"
    );
    palette.update_in(cx, |palette, window, cx| palette.run(0, window, cx));
    flush(cx);
    let views = h.shell.read_with(cx, |shell, _| shell.topology_views());
    assert_eq!(
        views[0].read_with(cx, |view, _| view.location().cloned()),
        Some(TopologyLocation::Library("Sites/dc2.drawio".to_owned()))
    );
}

#[gpui::test]
fn show_topology_shows_the_sidebar(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.perform(ChromeAction::ToggleSidebar, cx);
    assert!(!h.shell.read_with(cx, ShellView::sidebar_shown));
    h.perform(ChromeAction::ShowTopology, cx);
    assert!(h.shell.read_with(cx, ShellView::sidebar_shown));
}

// ----- layout, export and save (M3-T11) -------------------------------------

/// What discovery would hand over: two switches and a link, never on disk.
fn discovered() -> Topology {
    let mut topology = Topology::new("Discovery 2026-12-13");
    let draft = |name: &str| DeviceDraft {
        name: name.to_owned(),
        kind: DeviceKind::Switch,
        ..DeviceDraft::default()
    };
    let a = topology.add_device(draft("sw-marker-a"), 1);
    let b = topology.add_device(draft("sw-marker-b"), 1);
    topology
        .add_link(
            Endpoint::new(&a, "Gi0/1"),
            Endpoint::new(&b, "Gi0/2"),
            Protocol::Lldp,
            1,
        )
        .expect("a link");
    topology
}

fn open_unsaved(h: &Harness, cx: &mut VisualTestContext) -> Entity<TopologyView> {
    let view = h
        .shell
        .update_in(cx, |shell, window, cx| {
            shell.open_unsaved_topology(discovered(), window, cx)
        })
        .expect("the window has a library");
    flush(cx);
    view
}

/// Every file under `root`, relative, so a test can see what was written.
fn files_under(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.push(
                    path.strip_prefix(root)
                        .expect("inside")
                        .display()
                        .to_string(),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[gpui::test]
fn the_export_menu_lists_the_formats_and_the_layout_menu_checks_the_direction(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(true, cx);
    h.select("topology:Sites/dc1.drawio", cx);
    h.perform(ChromeAction::OpenTopology, cx);
    let view = h.shell.read_with(cx, |shell, _| shell.topology_views())[0].clone();
    view.update_in(cx, TopologyView::open_export_menu);
    flush(cx);
    let menu = view.read_with(cx, |view, _| view.export_menu());
    let names: Vec<String> = menu.read_with(cx, |menu, _| {
        menu.accessibility().levels[0]
            .iter()
            .map(|item| item.name.to_string())
            .collect()
    });
    assert_eq!(
        names,
        [
            "Export as draw.io\u{2026}",
            "Export as SVG\u{2026}",
            "Export as PNG (1\u{d7})\u{2026}",
            "Export as PNG (2\u{d7})\u{2026}",
            "Export as JSON\u{2026}",
        ]
    );
    let layout = view.read_with(cx, |view, _| view.layout_menu());
    view.update_in(cx, |view, window, cx| {
        view.set_direction(nsn_topology::Direction::LeftToRight, cx);
        view.open_layout_menu(window, cx);
    });
    flush(cx);
    let checked: Vec<(String, Option<bool>)> = layout.read_with(cx, |menu, _| {
        menu.accessibility().levels[0]
            .iter()
            .map(|item| (item.name.to_string(), item.checked))
            .collect()
    });
    assert_eq!(
        checked,
        [
            ("Top to bottom".to_owned(), Some(false)),
            ("Left to right".to_owned(), Some(true))
        ]
    );
}

#[gpui::test]
fn an_export_from_the_tab_writes_each_format_and_says_so(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    h.select("topology:Sites/dc1.drawio", cx);
    h.perform(ChromeAction::OpenTopology, cx);
    let view = h.shell.read_with(cx, |shell, _| shell.topology_views())[0].clone();
    let out = h.dir.path().join("out");
    std::fs::create_dir(&out).expect("folder");
    for (format, name, marker) in [
        (Format::Drawio, "a.drawio", "<mxfile"),
        (Format::Svg, "a.svg", "<svg"),
        (Format::Json, "a.json", "netstacks-topology"),
    ] {
        let target = out.join(name);
        view.update(cx, |view, cx| view.export_to(format, target.clone(), cx));
        flush(cx);
        let text = std::fs::read_to_string(&target).expect("written");
        assert!(text.contains(marker), "{name}");
    }
    // A name with no extension gets the format's.
    view.update(cx, |view, cx| {
        view.export_to(
            Format::Png(nsn_topology::export::Scale::X1),
            out.join("b"),
            cx,
        );
    });
    flush(cx);
    let png = std::fs::read(out.join("b.png")).expect("a png");
    assert_eq!(&png[..4], b"\x89PNG");
    assert!(
        view.read_with(cx, |view, _| view.notice().map(str::to_owned))
            .is_some_and(|notice| notice.starts_with("Exported to "))
    );
    // A folder that is not there is a failure the tab says, not a panic.
    view.update(cx, |view, cx| {
        view.export_to(Format::Svg, out.join("nope").join("c.svg"), cx);
    });
    flush(cx);
    assert!(
        view.read_with(cx, |view, _| view.notice().map(str::to_owned))
            .is_some_and(|notice| notice.contains("could not be written"))
    );
}

#[gpui::test]
fn the_library_menu_offers_the_exports_and_an_export_chosen_there_writes_the_file(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(true, cx);
    h.select("topology:Sites/dc1.drawio", cx);
    h.emit(
        SidebarEvent::ContextMenu {
            id: Some("topology:Sites/dc1.drawio".to_owned()),
            position: gpui::point(gpui::px(110.), gpui::px(300.)),
        },
        cx,
    );
    let menu = h.shell.read_with(cx, |shell, _| shell.context_menu());
    let names: Vec<String> = menu.read_with(cx, |menu, _| {
        menu.accessibility().levels[0]
            .iter()
            .map(|item| item.name.to_string())
            .collect()
    });
    for wanted in [
        "Export as draw.io\u{2026}",
        "Export as SVG\u{2026}",
        "Export as PNG\u{2026}",
        "Export as JSON\u{2026}",
    ] {
        assert!(
            names.iter().any(|name| name.starts_with(wanted)),
            "{wanted}: {names:?}"
        );
    }
    h.perform(ChromeAction::ExportTopologySvg, cx);
    assert!(cx.did_prompt_for_new_path(), "the system chooser opened");
    let target = h.dir.path().join("dc1.svg");
    let chosen = target.clone();
    cx.simulate_new_path_selection(move |_directory| Some(chosen));
    flush(cx);
    assert!(
        std::fs::read_to_string(&target)
            .expect("written")
            .contains("<svg")
    );
    // The folder still holds only the library's own files.
    assert!(
        !files_under(&h.root)
            .iter()
            .any(|name| name.contains(".svg"))
    );
}

#[gpui::test]
fn an_unsaved_topology_is_in_memory_until_saved_and_a_taken_name_is_refused(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(true, cx);
    let before = files_under(&h.root);
    let view = open_unsaved(&h, cx);
    assert!(view.read_with(cx, |view, _| view.is_unsaved()));
    assert_eq!(view.read_with(cx, |view, _| view.location().cloned()), None);
    assert!(
        h.titles(cx)
            .last()
            .is_some_and(|title| title.contains("Unsaved")),
        "{:?}",
        h.titles(cx)
    );
    // Nothing was written anywhere under the data folder.
    assert_eq!(files_under(h.dir.path()).len(), before.len());
    assert_eq!(files_under(&h.root), before);

    // Save topology asks for a name; a name in use is refused.
    view.update(cx, |_view, cx| {
        cx.emit(nsn_ui::views::TopologyEvent::SaveRequested);
    });
    flush(cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.topology_dialog())
        .expect("the save dialog opened");
    assert!(matches!(
        dialog.read_with(cx, |dialog, _| dialog.job().clone()),
        TopologyJob::Save { .. }
    ));
    let name = dialog
        .read_with(cx, |dialog, _| dialog.name_field())
        .expect("a name field");
    name.update(cx, |field, cx| field.set_text("LAB", cx));
    confirm(&h.dialog_modal(cx), cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.error()).is_some());
    assert_eq!(
        files_under(&h.root),
        before,
        "a refused save writes nothing"
    );
    assert!(view.read_with(cx, |view, _| view.is_unsaved()));

    name.update(cx, |field, cx| field.set_text("Discovered", cx));
    confirm(&h.dialog_modal(cx), cx);
    assert!(h.on_disk("Discovered.drawio"));
    assert!(!view.read_with(cx, |view, _| view.is_unsaved()));
    assert_eq!(
        view.read_with(cx, |view, _| view.location().cloned()),
        Some(TopologyLocation::Library("Discovered.drawio".to_owned()))
    );
    assert_eq!(h.titles(cx).last().map(String::as_str), Some("Discovered"));
    let text = std::fs::read_to_string(h.root.join("Discovered.drawio")).expect("file");
    assert!(text.contains("sw-marker-a") && text.contains("<mxGeometry x="));
}

#[gpui::test]
fn closing_an_unsaved_tab_asks_and_discard_leaves_nothing_on_disk(cx: &mut TestAppContext) {
    let (h, cx) = harness(true, cx);
    let before = files_under(h.dir.path());
    let view = open_unsaved(&h, cx);
    let strip = h.shell.read_with(cx, |shell, _| shell.tab_strip());
    let tabs = strip.read_with(cx, |strip, _| strip.tabs().len());
    let id = strip.read_with(cx, |strip, _| strip.tabs().last().expect("tab").id);
    strip.update(cx, |strip, cx| strip.close(id, cx));
    flush(cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.topology_dialog())
        .expect("asked before discarding");
    assert!(matches!(
        dialog.read_with(cx, |dialog, _| dialog.job().clone()),
        TopologyJob::Discard { .. }
    ));
    // Keep: the tab comes back, still unsaved.
    h.dialog_modal(cx).update_in(cx, Modal::dismiss);
    flush(cx);
    assert_eq!(strip.read_with(cx, |strip, _| strip.tabs().len()), tabs);
    assert!(view.read_with(cx, |view, _| view.is_unsaved()));
    // Discard: the tab goes and no file was ever made.
    let id = strip.read_with(cx, |strip, _| strip.tabs().last().expect("tab").id);
    strip.update(cx, |strip, cx| strip.close(id, cx));
    flush(cx);
    confirm(&h.dialog_modal(cx), cx);
    assert_eq!(strip.read_with(cx, |strip, _| strip.tabs().len()), tabs - 1);
    assert_eq!(
        h.shell
            .read_with(cx, |shell, _| shell.topology_views().len()),
        0
    );
    assert_eq!(files_under(h.dir.path()), before);
}
