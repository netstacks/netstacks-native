//! The Files tab (`docs/11` M2-T10): keys per skin, selection, sorting, hidden
//! files, drops, the transfers panel, editing with the system's app and the
//! shell's side (Open File Browser, a drop on an SSH terminal, conflicts).
//!
//! Everything runs on fakes: a files source held in memory, and a tab source
//! the test drives. Time is the test executor's, which only moves when the
//! test advances it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;

use gpui::{
    Entity, ExternalPaths, FileDropEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, Point,
    TestAppContext, VisualTestContext, point, px,
};
use nsn_backend::{
    ConflictAnswer, ConflictPolicy, ConflictPrompt, FileEvent, TransferDirection, TransferId,
    TransferOutcome, TransferRequest,
};
use nsn_core::{BackendIdentity, ConnectTarget, FileEntry, FileKind, TreeCount};
use nsn_ui::dialogs::{FilesDialog, FilesQuestion};
use nsn_ui::files_source::{FilesEvent, FilesSource};
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::{SourceFailure, SourceReply};
use nsn_ui::shell::{ShellView, TabCommand, TabEvent, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::{
    EDIT_POLL, FilesKey, FilesRequest, FilesView, FilesViewEvent, TransferStatus, files_chord,
    is_text_file,
};
use nsn_ui::widgets::{DropHover, Modal};
use tokio::sync::oneshot;

const HOME: &str = "/home/admin";
const REMOTE_TIME: i64 = 1_700_000_000;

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

fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("keystroke"),
    });
    flush(cx);
}

fn answered<T: Send + 'static>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

fn entry(path: &str, kind: FileKind, size: Option<u64>) -> FileEntry {
    FileEntry {
        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        path: path.to_owned(),
        kind,
        symlink: false,
        size_bytes: size,
        modified_at: Some(REMOTE_TIME),
        permissions: Some(if kind == FileKind::Directory {
            0o755
        } else {
            0o644
        }),
    }
}

// ----- fakes ---------------------------------------------------------------

/// A remote file system and a local clock held in memory.
#[derive(Default)]
struct FakeFiles {
    listings: RefCell<BTreeMap<String, Vec<FileEntry>>>,
    events: RefCell<Vec<EventSender<FilesEvent>>>,
    opened: RefCell<Vec<ConnectTarget>>,
    transfers: RefCell<Vec<TransferRequest>>,
    cancelled: RefCell<Vec<TransferId>>,
    renamed: RefCell<Vec<(String, String)>>,
    measured: RefCell<Vec<Vec<String>>>,
    closed: RefCell<Vec<String>>,
    local_times: RefCell<BTreeMap<PathBuf, i64>>,
    remote_times: RefCell<BTreeMap<String, i64>>,
    /// Report ready from inside `open`, before its reply: a backend may.
    ready_at_once: RefCell<Option<String>>,
}

impl FakeFiles {
    fn with_home() -> Rc<Self> {
        let files = Self::default();
        files.listings.borrow_mut().insert(
            HOME.to_owned(),
            vec![
                entry("/home/admin/r1.conf", FileKind::File, Some(300)),
                entry("/home/admin/configs", FileKind::Directory, None),
                entry("/home/admin/image.bin", FileKind::File, Some(5_000_000)),
                entry("/home/admin/.profile", FileKind::File, Some(10)),
                entry("/home/admin/logs", FileKind::Directory, None),
            ],
        );
        files.listings.borrow_mut().insert(
            "/home/admin/configs".to_owned(),
            vec![entry(
                "/home/admin/configs/old.cfg",
                FileKind::File,
                Some(20),
            )],
        );
        files
            .listings
            .borrow_mut()
            .insert("/home/admin/logs".to_owned(), Vec::new());
        Rc::new(files)
    }

    /// Deliver `event` to the browser opened last.
    fn send(&self, event: FilesEvent) {
        let events = self.events.borrow();
        assert!(events.last().expect("a browser").send(event));
    }

    fn file(&self, event: FileEvent) {
        self.send(FilesEvent::File(event));
    }

    fn requests(&self) -> Vec<(TransferDirection, PathBuf, String, ConflictPolicy)> {
        self.transfers
            .borrow()
            .iter()
            .map(|request| {
                (
                    request.direction,
                    request.local.clone(),
                    request.remote.clone(),
                    request.conflict,
                )
            })
            .collect()
    }
}

impl FilesSource for FakeFiles {
    fn open(&self, target: ConnectTarget, events: EventSender<FilesEvent>) -> SourceReply<String> {
        self.opened.borrow_mut().push(target);
        if let Some(start) = self.ready_at_once.borrow().clone() {
            events.send(FilesEvent::Ready { start });
        }
        self.events.borrow_mut().push(events);
        answered(Ok(format!("sftp-{}", self.opened.borrow().len())))
    }

    fn list(&self, _session: &str, path: &str) -> SourceReply<Vec<FileEntry>> {
        answered(Ok(self
            .listings
            .borrow()
            .get(path)
            .cloned()
            .unwrap_or_default()))
    }

    fn stat(&self, _session: &str, path: &str) -> SourceReply<FileEntry> {
        let found = self
            .listings
            .borrow()
            .values()
            .flatten()
            .find(|entry| entry.path == path)
            .cloned();
        answered(found.map_or_else(
            || Err(SourceFailure::other("No such file")),
            |mut entry| {
                if let Some(time) = self.remote_times.borrow().get(path) {
                    entry.modified_at = Some(*time);
                }
                Ok(entry)
            },
        ))
    }

    fn create_dir(&self, _session: &str, _path: &str) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn measure(&self, _session: &str, paths: Vec<String>) -> SourceReply<TreeCount> {
        let folders = paths
            .iter()
            .filter(|path| self.listings.borrow().contains_key(*path))
            .count() as u64;
        let files = paths.len() as u64 - folders;
        self.measured.borrow_mut().push(paths);
        answered(Ok(TreeCount { files, folders }))
    }

    fn remove(&self, _session: &str, _paths: Vec<String>) -> SourceReply<()> {
        answered(Ok(()))
    }

    fn rename(&self, _session: &str, from: &str, to: &str) -> SourceReply<()> {
        self.renamed
            .borrow_mut()
            .push((from.to_owned(), to.to_owned()));
        answered(Ok(()))
    }

    fn transfer(&self, _session: &str, request: TransferRequest) -> SourceReply<TransferId> {
        self.transfers.borrow_mut().push(request);
        answered(Ok(TransferId(self.transfers.borrow().len() as u64)))
    }

    fn cancel(&self, _session: &str, transfer: TransferId) -> SourceReply<()> {
        self.cancelled.borrow_mut().push(transfer);
        answered(Ok(()))
    }

    fn edit_path(&self, _session: &str, remote: &str) -> SourceReply<PathBuf> {
        answered(Ok(
            Path::new("/edits/sftp-1").join(remote.trim_start_matches('/'))
        ))
    }

    fn local_modified(&self, paths: Vec<PathBuf>) -> SourceReply<Vec<Option<i64>>> {
        let times = self.local_times.borrow();
        answered(Ok(paths
            .iter()
            .map(|path| times.get(path).copied())
            .collect()))
    }

    fn close(&self, session: &str) {
        self.closed.borrow_mut().push(session.to_owned());
    }
}

fn ssh_target() -> ConnectTarget {
    ConnectTarget::Ssh {
        backend: BackendIdentity::Local,
        host: "r1.example".to_owned(),
        port: 22,
        user: Some("admin".to_owned()),
        credential: None,
    }
}

/// What the browser said, as text the tests compare.
type Heard = Rc<RefCell<Vec<String>>>;

fn describe(event: &FilesViewEvent) -> String {
    match event {
        FilesViewEvent::Prompt(_) => "prompt".to_owned(),
        FilesViewEvent::Dialog(FilesRequest::Delete { paths, count }) => format!(
            "delete {} ({} files, {} folders)",
            paths.join(","),
            count.files,
            count.folders
        ),
        FilesViewEvent::Dialog(FilesRequest::NewFolder { parent }) => {
            format!("new folder {parent}")
        }
        FilesViewEvent::Dialog(FilesRequest::Conflict(prompt)) => {
            format!("conflict {}", prompt.destination)
        }
        FilesViewEvent::Dialog(FilesRequest::EditChanged { remote }) => {
            format!("edit changed {remote}")
        }
        FilesViewEvent::Announce(text) => format!("announce {text}"),
        FilesViewEvent::State(state) => format!("state {}", state.label()),
    }
}

struct Browser {
    files: Rc<FakeFiles>,
    view: Entity<FilesView>,
    heard: Heard,
    opened: Rc<RefCell<Vec<PathBuf>>>,
}

/// A browser of `r1.example` on `skin`, connected and showing the home folder.
fn browser(skin: Skin, cx: &mut TestAppContext) -> (Browser, &mut VisualTestContext) {
    let files = FakeFiles::with_home();
    let source = Rc::clone(&files) as Rc<dyn FilesSource>;
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&opened);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut view = FilesView::new(
            skin,
            tokens(skin, Theme::dark()),
            source,
            ssh_target(),
            "r1.example",
            window,
            cx,
        );
        view.set_opener(move |path, _cx| record.borrow_mut().push(path.to_owned()));
        view
    });
    let heard: Heard = Rc::default();
    let log = Rc::clone(&heard);
    cx.update(|_window, app| {
        app.subscribe(&view, move |_view, event: &FilesViewEvent, _app| {
            log.borrow_mut().push(describe(event));
        })
        .detach();
    });
    flush(cx);
    files.send(FilesEvent::Ready {
        start: HOME.to_owned(),
    });
    flush(cx);
    (
        Browser {
            files,
            view,
            heard,
            opened,
        },
        cx,
    )
}

impl Browser {
    fn cwd(&self, cx: &mut VisualTestContext) -> String {
        self.view.read_with(cx, |view, _cx| view.cwd().to_owned())
    }

    fn rows(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.view.read_with(cx, |view, cx| {
            view.table()
                .read(cx)
                .rows()
                .iter()
                .map(|row| row.key.to_string())
                .collect()
        })
    }

    fn selection(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.view.read_with(cx, FilesView::selection)
    }

    fn select(&self, path: &str, cx: &mut VisualTestContext) {
        self.view.update(cx, |view, cx| {
            view.table().update(cx, |table, cx| {
                table.select_only(&path.to_owned().into(), cx);
            });
        });
        flush(cx);
    }

    fn heard(&self) -> Vec<String> {
        self.heard.borrow().clone()
    }
}

fn chord(key: FilesKey, skin: Skin, cx: &mut VisualTestContext) {
    press(files_chord(key, skin).0, cx);
}

fn center(selector: &'static str, cx: &mut VisualTestContext) -> Point<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center()
}

fn drop_files(position: Point<Pixels>, paths: &[&str], cx: &mut VisualTestContext) {
    cx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.iter().map(PathBuf::from).collect()),
    });
    flush(cx);
    cx.simulate_event(FileDropEvent::Pending { position });
    flush(cx);
    cx.simulate_event(FileDropEvent::Submit { position });
    flush(cx);
}

// ----- keys ------------------------------------------------------------------

fn keys_follow(skin: Skin, cx: &mut TestAppContext) {
    let (b, cx) = browser(skin, cx);
    b.select("/home/admin/configs", cx);

    chord(FilesKey::Open, skin, cx);
    assert_eq!(
        b.cwd(cx),
        "/home/admin/configs",
        "{skin:?}: Open opens a folder"
    );

    chord(FilesKey::Parent, skin, cx);
    assert_eq!(b.cwd(cx), HOME, "{skin:?}: Parent goes up");
    assert_eq!(
        b.selection(cx),
        ["/home/admin/configs"],
        "{skin:?}: the folder it came from is selected"
    );

    chord(FilesKey::Rename, skin, cx);
    let renaming = b
        .view
        .read_with(cx, |view, _cx| view.renaming().map(|(path, _)| path));
    assert_eq!(
        renaming.as_deref(),
        Some("/home/admin/configs"),
        "{skin:?}: Rename edits the name in place"
    );
    press("escape", cx);
    assert!(
        b.view.read_with(cx, |view, _cx| view.renaming().is_none()),
        "{skin:?}: Escape cancels"
    );
    assert!(
        b.files.renamed.borrow().is_empty(),
        "{skin:?}: nothing renamed"
    );

    chord(FilesKey::Delete, skin, cx);
    assert!(
        b.heard()
            .contains(&"delete /home/admin/configs (0 files, 1 folders)".to_owned()),
        "{skin:?}: Delete asks first, with a count: {:?}",
        b.heard()
    );

    chord(FilesKey::ToggleHidden, skin, cx);
    assert!(
        b.view.read_with(cx, |view, _cx| view.shows_hidden()),
        "{skin:?}: the hidden-files chord shows them"
    );

    chord(FilesKey::SelectAll, skin, cx);
    assert_eq!(b.selection(cx).len(), 5, "{skin:?}: every row");

    chord(FilesKey::EnterPath, skin, cx);
    let bar = b.view.read_with(cx, |view, _cx| view.path_bar());
    assert!(
        bar.read_with(cx, |bar, _cx| bar.is_editing()),
        "{skin:?}: the path bar turns into a field"
    );
    press("escape", cx);
    assert!(
        !bar.read_with(cx, |bar, _cx| bar.is_editing()),
        "{skin:?}: Escape restores the breadcrumb"
    );
    assert_eq!(b.cwd(cx), HOME);
}

#[gpui::test]
fn macos_keys_are_finders(cx: &mut TestAppContext) {
    keys_follow(Skin::MacOs, cx);
}

#[gpui::test]
fn windows_keys_are_explorers(cx: &mut TestAppContext) {
    keys_follow(Skin::Windows11, cx);
}

#[gpui::test]
fn gnome_keys_are_nautiluses(cx: &mut TestAppContext) {
    keys_follow(Skin::Gnome, cx);
}

#[gpui::test]
fn chords_differ_where_the_platforms_do(cx: &mut TestAppContext) {
    let _ = cx;
    assert_eq!(files_chord(FilesKey::Open, Skin::MacOs).0, "cmd-down");
    assert_eq!(files_chord(FilesKey::Rename, Skin::MacOs).0, "enter");
    assert_eq!(files_chord(FilesKey::Open, Skin::Windows11).0, "enter");
    assert_eq!(files_chord(FilesKey::Rename, Skin::Gnome).0, "f2");
    assert_eq!(files_chord(FilesKey::Parent, Skin::MacOs).0, "cmd-up");
    assert_eq!(files_chord(FilesKey::Parent, Skin::Windows11).0, "alt-up");
    assert_eq!(files_chord(FilesKey::Parent, Skin::Gnome).0, "backspace");
    assert_eq!(
        files_chord(FilesKey::Delete, Skin::MacOs).0,
        "cmd-backspace"
    );
    assert_eq!(
        files_chord(FilesKey::ToggleHidden, Skin::MacOs).0,
        "cmd-shift-."
    );
    assert_eq!(files_chord(FilesKey::ToggleHidden, Skin::Gnome).0, "ctrl-h");
    assert_eq!(
        files_chord(FilesKey::EnterPath, Skin::Windows11).0,
        "ctrl-l"
    );
}

#[gpui::test]
fn typing_a_name_selects_it(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Gnome, cx);
    press("i", cx);
    press("m", cx);
    assert_eq!(b.selection(cx), ["/home/admin/image.bin"]);
    press("down", cx);
    assert_eq!(b.selection(cx), ["/home/admin/r1.conf"], "arrows move");
    press("shift-up", cx);
    assert_eq!(
        b.selection(cx),
        ["/home/admin/image.bin", "/home/admin/r1.conf"],
        "Shift extends"
    );
}

// ----- selection, sorting, hidden files ---------------------------------------

#[gpui::test]
fn clicks_select_one_a_range_or_one_more(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Gnome, cx);
    let configs = center("tree-row-/home/admin/configs", cx);
    let image = center("tree-row-/home/admin/image.bin", cx);
    let logs = center("tree-row-/home/admin/logs", cx);
    cx.simulate_click(configs, Modifiers::none());
    flush(cx);
    assert_eq!(b.selection(cx), ["/home/admin/configs"]);
    cx.simulate_click(image, Modifiers::shift());
    flush(cx);
    assert_eq!(
        b.selection(cx),
        [
            "/home/admin/configs",
            "/home/admin/logs",
            "/home/admin/image.bin"
        ],
        "Shift-click selects the range"
    );
    cx.simulate_click(logs, Modifiers::control());
    flush(cx);
    assert_eq!(
        b.selection(cx),
        ["/home/admin/configs", "/home/admin/image.bin"],
        "Ctrl-click takes one out"
    );
}

#[gpui::test]
fn sorting_keeps_folders_first(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::MacOs, cx);
    assert_eq!(
        b.rows(cx),
        [
            "/home/admin/configs",
            "/home/admin/logs",
            "/home/admin/image.bin",
            "/home/admin/r1.conf"
        ],
        "by name, folders first, hidden files hidden"
    );
    b.view.update(cx, |view, cx| view.sort_by(1, cx));
    flush(cx);
    assert_eq!(
        b.rows(cx),
        [
            "/home/admin/configs",
            "/home/admin/logs",
            "/home/admin/r1.conf",
            "/home/admin/image.bin"
        ],
        "by size"
    );
    b.view.update(cx, |view, cx| view.sort_by(1, cx));
    flush(cx);
    assert_eq!(
        b.rows(cx),
        [
            "/home/admin/logs",
            "/home/admin/configs",
            "/home/admin/image.bin",
            "/home/admin/r1.conf"
        ],
        "a second click flips it, and folders stay first"
    );
}

#[gpui::test]
fn hidden_files_show_dimmed_when_asked(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Windows11, cx);
    assert!(!b.rows(cx).contains(&"/home/admin/.profile".to_owned()));
    b.view.update(cx, FilesView::toggle_hidden);
    flush(cx);
    let muted = b.view.read_with(cx, |view, cx| {
        view.table()
            .read(cx)
            .rows()
            .iter()
            .find(|row| row.key.as_ref() == "/home/admin/.profile")
            .map(|row| row.muted)
    });
    assert_eq!(muted, Some(true));
}

#[gpui::test]
fn folders_load_when_opened(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Gnome, cx);
    b.view
        .update(cx, |view, cx| view.toggle("/home/admin/logs", cx));
    flush(cx);
    let notes = b.view.read_with(cx, |view, cx| {
        view.table()
            .read(cx)
            .rows()
            .iter()
            .filter(|row| !row.selectable)
            .map(|row| row.cells[0].to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(notes, ["Empty folder"]);
    b.view
        .update(cx, |view, cx| view.toggle("/home/admin/configs", cx));
    flush(cx);
    assert!(
        b.rows(cx)
            .contains(&"/home/admin/configs/old.cfg".to_owned())
    );
}

// ----- drops -------------------------------------------------------------------

#[gpui::test]
fn files_dropped_on_a_folder_upload_into_it(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Gnome, cx);
    let folder = center("tree-row-/home/admin/configs", cx);
    cx.simulate_event(FileDropEvent::Entered {
        position: folder,
        paths: ExternalPaths([PathBuf::from("/tmp/new.cfg")].into_iter().collect()),
    });
    cx.simulate_event(FileDropEvent::Pending { position: folder });
    flush(cx);
    let hover = b
        .view
        .read_with(cx, |view, cx| view.table().read(cx).drop_hover().cloned());
    assert_eq!(
        hover,
        Some(DropHover::Row("/home/admin/configs".into())),
        "the folder under the pointer is marked"
    );
    cx.simulate_event(FileDropEvent::Submit { position: folder });
    flush(cx);
    assert_eq!(
        b.files.requests(),
        [(
            TransferDirection::Upload,
            PathBuf::from("/tmp/new.cfg"),
            "/home/admin/configs/new.cfg".to_owned(),
            ConflictPolicy::Ask
        )]
    );

    // Anywhere else in the list is the folder shown.
    let body = cx
        .debug_bounds("tree-table-body")
        .expect("the list is drawn");
    let empty = point(body.left() + px(40.), body.bottom() - px(8.));
    drop_files(empty, &["/tmp/two.txt"], cx);
    assert_eq!(
        b.files.requests()[1].2,
        "/home/admin/two.txt",
        "a drop outside a folder goes to the folder shown"
    );
}

#[gpui::test]
fn rows_dragged_onto_a_folder_move_there(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Gnome, cx);
    b.view.update(cx, |view, cx| {
        view.move_into(
            vec!["/home/admin/r1.conf".to_owned()],
            "/home/admin/configs".to_owned(),
            cx,
        );
    });
    flush(cx);
    assert_eq!(
        *b.files.renamed.borrow(),
        [(
            "/home/admin/r1.conf".to_owned(),
            "/home/admin/configs/r1.conf".to_owned()
        )]
    );
}

// ----- transfers -----------------------------------------------------------------

#[gpui::test]
fn the_transfers_panel_follows_each_transfer(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Gnome, cx);
    b.files.file(FileEvent::Queued {
        transfer: TransferId(1),
        direction: TransferDirection::Upload,
        name: "a.bin".to_owned(),
        local: PathBuf::from("/tmp/a.bin"),
        remote: "/home/admin/a.bin".to_owned(),
    });
    b.files.file(FileEvent::Queued {
        transfer: TransferId(2),
        direction: TransferDirection::Download,
        name: "image.bin".to_owned(),
        local: PathBuf::from("/tmp/image.bin"),
        remote: "/home/admin/image.bin".to_owned(),
    });
    b.files.file(FileEvent::Started {
        transfer: TransferId(1),
        total_bytes: Some(1000),
    });
    flush(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    b.files.file(FileEvent::Progress {
        transfer: TransferId(1),
        bytes_transferred: 500,
    });
    flush(cx);
    let (status, fraction, speed, eta, second) = b.view.read_with(cx, |view, cx| {
        let now = cx.background_executor().now();
        let row = &view.transfers()[0];
        (
            row.status.clone(),
            row.fraction(),
            row.speed(now),
            row.eta_seconds(now),
            view.transfers()[1].status.clone(),
        )
    });
    assert_eq!(status, TransferStatus::Running);
    assert_eq!(fraction, Some(0.5));
    assert_eq!(speed, Some(500), "bytes per second");
    assert_eq!(eta, Some(1));
    assert_eq!(second, TransferStatus::Queued, "one at a time");

    b.view
        .update(cx, |view, _cx| view.cancel_transfer(TransferId(2)));
    flush(cx);
    assert_eq!(*b.files.cancelled.borrow(), [TransferId(2)]);

    b.files.file(FileEvent::Finished {
        transfer: TransferId(1),
        outcome: TransferOutcome::Completed,
    });
    b.files.file(FileEvent::Finished {
        transfer: TransferId(2),
        outcome: TransferOutcome::Cancelled,
    });
    flush(cx);
    assert!(
        b.heard()
            .contains(&"announce Uploaded a.bin to r1.example".to_owned()),
        "a finished transfer is announced: {:?}",
        b.heard()
    );
    let finished = b.view.read_with(cx, |view, _cx| {
        view.transfers()
            .iter()
            .map(|row| row.status.label())
            .collect::<Vec<_>>()
    });
    assert_eq!(finished, ["Done", "Cancelled"]);

    b.view.update(cx, FilesView::toggle_transfers);
    flush(cx);
    b.view.update(cx, FilesView::clear_completed);
    flush(cx);
    assert!(
        b.view
            .read_with(cx, |view, _cx| view.transfers().is_empty())
    );
}

#[gpui::test]
fn opening_a_file_that_is_not_text_downloads_it(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::Windows11, cx);
    b.select("/home/admin/image.bin", cx);
    chord(FilesKey::Open, Skin::Windows11, cx);
    assert!(cx.did_prompt_for_paths(), "Download… asks where");
    cx.simulate_path_prompt_response(|_options| Some(vec![PathBuf::from("/tmp/downloads")]));
    flush(cx);
    assert_eq!(
        b.files.requests(),
        [(
            TransferDirection::Download,
            PathBuf::from("/tmp/downloads/image.bin"),
            "/home/admin/image.bin".to_owned(),
            ConflictPolicy::Ask
        )]
    );
}

#[gpui::test]
fn text_files_are_the_old_apps(cx: &mut TestAppContext) {
    let _ = cx;
    assert!(is_text_file("running.conf", 1 << 30));
    assert!(is_text_file("startup.CFG", 10));
    assert!(is_text_file("README", 100));
    assert!(is_text_file(".bashrc", 100));
    assert!(
        !is_text_file("README", 1 << 20),
        "a large file without an extension"
    );
    assert!(!is_text_file("ios.bin", 10));
}

// ----- edit with the system's app -------------------------------------------------

#[gpui::test]
fn an_edited_copy_goes_back_up_on_save(cx: &mut TestAppContext) {
    let (b, cx) = browser(Skin::MacOs, cx);
    let local = PathBuf::from("/edits/sftp-1/home/admin/r1.conf");
    b.files.local_times.borrow_mut().insert(local.clone(), 100);
    b.select("/home/admin/r1.conf", cx);
    chord(FilesKey::Open, Skin::MacOs, cx);
    assert_eq!(
        b.files.requests(),
        [(
            TransferDirection::Download,
            local.clone(),
            "/home/admin/r1.conf".to_owned(),
            ConflictPolicy::Replace
        )],
        "a text file is fetched into the edit copies"
    );
    assert!(
        b.opened.borrow().is_empty(),
        "nothing opens before it arrives"
    );
    b.files.file(FileEvent::Queued {
        transfer: TransferId(1),
        direction: TransferDirection::Download,
        name: "r1.conf".to_owned(),
        local: local.clone(),
        remote: "/home/admin/r1.conf".to_owned(),
    });
    b.files.file(FileEvent::Finished {
        transfer: TransferId(1),
        outcome: TransferOutcome::Completed,
    });
    flush(cx);
    assert_eq!(
        *b.opened.borrow(),
        std::slice::from_ref(&local),
        "then the system's app opens it"
    );
    assert_eq!(
        b.view.read_with(cx, |view, _cx| view.edit_copies()),
        [("/home/admin/r1.conf".to_owned(), local.clone())]
    );

    // Nothing changed: the poll uploads nothing.
    cx.executor().advance_clock(EDIT_POLL);
    flush(cx);
    assert_eq!(b.files.requests().len(), 1);

    // A save: the next poll sends it up.
    b.files.local_times.borrow_mut().insert(local.clone(), 200);
    cx.executor().advance_clock(EDIT_POLL);
    flush(cx);
    assert_eq!(
        b.files.requests()[1],
        (
            TransferDirection::Upload,
            local.clone(),
            "/home/admin/r1.conf".to_owned(),
            ConflictPolicy::Replace
        )
    );
    b.files.file(FileEvent::Queued {
        transfer: TransferId(2),
        direction: TransferDirection::Upload,
        name: "r1.conf".to_owned(),
        local: local.clone(),
        remote: "/home/admin/r1.conf".to_owned(),
    });
    b.files.file(FileEvent::Finished {
        transfer: TransferId(2),
        outcome: TransferOutcome::Completed,
    });
    flush(cx);
    assert!(
        b.heard()
            .contains(&"announce Saved r1.conf to r1.example".to_owned()),
        "{:?}",
        b.heard()
    );

    // Someone else changed the remote file: the next save asks first.
    b.files
        .remote_times
        .borrow_mut()
        .insert("/home/admin/r1.conf".to_owned(), REMOTE_TIME + 500);
    b.files.local_times.borrow_mut().insert(local, 300);
    cx.executor().advance_clock(EDIT_POLL);
    flush(cx);
    assert!(
        b.heard()
            .contains(&"edit changed /home/admin/r1.conf".to_owned()),
        "{:?}",
        b.heard()
    );
    assert_eq!(b.files.requests().len(), 2, "no upload without an answer");
}

// ----- the shell --------------------------------------------------------------------

struct FakeTab {
    events: TabEventSender,
    _commands: mpsc::Receiver<TabCommand>,
}

#[derive(Default)]
struct FakeTabs {
    tabs: RefCell<Vec<FakeTab>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.tabs.borrow_mut().push(FakeTab {
            events,
            _commands: commands,
        });
        Ok(input)
    }
}

impl FakeTabs {
    fn send(&self, index: usize, event: TabEvent) {
        assert!(self.tabs.borrow()[index].events.send(event));
    }
}

struct Window {
    shell: Entity<ShellView>,
    tabs: Rc<FakeTabs>,
    files: Rc<FakeFiles>,
    /// The SSH tab's pane.
    pane: u64,
}

/// A window with a local shell and an SSH tab to r1.example, selected.
fn window(cx: &mut TestAppContext) -> (Window, &mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let files = FakeFiles::with_home();
    let (tab_source, file_source) = (Rc::clone(&tabs), Rc::clone(&files));
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let actions = ActionSet::local_shell(Skin::Gnome, false).with_files();
        let mut shell = ShellView::new(
            Skin::Gnome,
            tokens(Skin::Gnome, Theme::dark()),
            actions,
            tab_source,
            None,
            window,
            cx,
        );
        shell.set_files_source(file_source, cx);
        shell
    });
    flush(cx);
    let pane = shell.update_in(cx, |shell, window, cx| {
        shell.open_target(ssh_target(), "r1", window, cx)
    });
    flush(cx);
    tabs.send(1, TabEvent::Running);
    flush(cx);
    (
        Window {
            shell,
            tabs,
            files,
            pane,
        },
        cx,
    )
}

impl Window {
    fn perform(&self, action: ChromeAction, cx: &mut VisualTestContext) {
        self.shell
            .update_in(cx, |shell, window, cx| shell.perform(action, window, cx));
        flush(cx);
    }

    fn available(&self, action: ChromeAction, cx: &mut VisualTestContext) -> bool {
        self.shell
            .read_with(cx, |shell, cx| shell.available_actions(cx).contains(action))
    }

    fn titles(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.shell.read_with(cx, |shell, cx| {
            shell
                .tab_strip()
                .read(cx)
                .tabs()
                .iter()
                .map(|tab| tab.title.to_string())
                .collect()
        })
    }

    fn active_title(&self, cx: &mut VisualTestContext) -> String {
        self.shell.read_with(cx, |shell, cx| {
            shell
                .tab_strip()
                .read(cx)
                .active_tab()
                .map_or_default(|tab| tab.title.to_string())
        })
    }
}

#[gpui::test]
fn open_file_browser_opens_one_files_tab_per_session(cx: &mut TestAppContext) {
    let (w, cx) = window(cx);
    assert!(w.available(ChromeAction::OpenFileBrowser, cx));
    assert!(!w.available(ChromeAction::CloseFileBrowser, cx));
    w.perform(ChromeAction::OpenFileBrowser, cx);
    assert_eq!(w.active_title(cx), "r1 \u{2014} files");
    assert_eq!(*w.files.opened.borrow(), [ssh_target()]);

    // From the terminal again: the same tab, selected.
    w.perform(ChromeAction::PreviousTab, cx);
    assert_eq!(w.active_title(cx), "r1");
    assert!(w.available(ChromeAction::CloseFileBrowser, cx));
    w.perform(ChromeAction::OpenFileBrowser, cx);
    assert_eq!(w.active_title(cx), "r1 \u{2014} files");
    assert_eq!(w.files.opened.borrow().len(), 1, "one browser per session");
    assert!(
        !w.available(ChromeAction::DuplicateTab, cx),
        "a Files tab is not duplicated"
    );
    assert!(!w.available(ChromeAction::SplitHorizontal, cx));

    w.files.send(FilesEvent::Ready {
        start: HOME.to_owned(),
    });
    flush(cx);
    let subtitle = w.shell.read_with(cx, |shell, cx| shell.heading(cx).1);
    assert_eq!(
        subtitle.as_ref(),
        "SFTP \u{b7} r1.example \u{b7} /home/admin"
    );

    w.perform(ChromeAction::CloseFileBrowser, cx);
    assert_eq!(w.titles(cx), ["Local shell", "r1"]);
    assert_eq!(
        *w.files.closed.borrow(),
        ["sftp-1"],
        "closing the tab closes SFTP"
    );

    // A local shell has no files to browse.
    w.perform(ChromeAction::PreviousTab, cx);
    assert!(!w.available(ChromeAction::OpenFileBrowser, cx));
}

#[gpui::test]
fn files_dropped_on_an_ssh_terminal_upload_after_a_question(cx: &mut TestAppContext) {
    let (w, cx) = window(cx);
    w.tabs.send(
        1,
        TabEvent::WorkingDirectory("file://r1.example/var/tmp".to_owned()),
    );
    flush(cx);
    let selector: &'static str = Box::leak(format!("pane-{}", w.pane).into_boxed_str());
    let position = center(selector, cx);
    drop_files(position, &["/tmp/notes.txt", "/tmp/backup"], cx);

    let dialog = w
        .shell
        .read_with(cx, |shell, _cx| shell.files_dialog())
        .expect("the upload asks first");
    let question = dialog.read_with(cx, |dialog, _cx| dialog.question().clone());
    let FilesQuestion::UploadDrop {
        host,
        folder,
        paths,
    } = question
    else {
        panic!("not the upload question");
    };
    assert_eq!(host, "r1.example");
    assert_eq!(folder, "/var/tmp", "the folder the shell last reported");
    assert_eq!(paths.len(), 2);
    assert!(
        w.files.opened.borrow().is_empty(),
        "nothing connects before the answer"
    );

    dialog.update_in(cx, FilesDialog::confirm);
    flush(cx);
    assert_eq!(w.active_title(cx), "r1 \u{2014} files");
    assert!(
        w.files.requests().is_empty(),
        "the upload waits for the connection"
    );
    w.files.send(FilesEvent::Ready {
        start: HOME.to_owned(),
    });
    flush(cx);
    let remotes = w
        .files
        .requests()
        .into_iter()
        .map(|(direction, _, remote, _)| (direction, remote))
        .collect::<Vec<_>>();
    assert_eq!(
        remotes,
        [
            (TransferDirection::Upload, "/var/tmp/notes.txt".to_owned()),
            (TransferDirection::Upload, "/var/tmp/backup".to_owned())
        ]
    );
}

#[gpui::test]
fn a_drop_on_a_local_shell_asks_nothing(cx: &mut TestAppContext) {
    let (w, cx) = window(cx);
    w.perform(ChromeAction::PreviousTab, cx);
    let local = w.shell.read_with(cx, |shell, cx| {
        shell
            .tab_strip()
            .read(cx)
            .active_tab()
            .map(|tab| tab.id)
            .expect("a tab")
    });
    let selector: &'static str = Box::leak(format!("pane-{local}").into_boxed_str());
    let position = center(selector, cx);
    drop_files(position, &["/tmp/notes.txt"], cx);
    assert!(
        w.shell
            .read_with(cx, |shell, _cx| shell.files_dialog())
            .is_none()
    );
}

#[gpui::test]
fn conflicts_ask_replace_or_skip_and_apply_to_all(cx: &mut TestAppContext) {
    let (w, cx) = window(cx);
    w.perform(ChromeAction::OpenFileBrowser, cx);
    w.files.send(FilesEvent::Ready {
        start: HOME.to_owned(),
    });
    flush(cx);
    let conflict = |transfer: u64| {
        let (answer, receiver) = tokio::sync::mpsc::channel(1);
        (
            FileEvent::Conflict(ConflictPrompt {
                transfer: TransferId(transfer),
                direction: TransferDirection::Upload,
                destination: format!("/home/admin/file{transfer}.txt"),
                answer,
            }),
            receiver,
        )
    };
    let queued = |transfer: u64| FileEvent::Queued {
        transfer: TransferId(transfer),
        direction: TransferDirection::Upload,
        name: format!("file{transfer}.txt"),
        local: PathBuf::from(format!("/tmp/file{transfer}.txt")),
        remote: format!("/home/admin/file{transfer}.txt"),
    };
    let finished = |transfer: u64| FileEvent::Finished {
        transfer: TransferId(transfer),
        outcome: TransferOutcome::Completed,
    };
    w.files.file(queued(1));
    w.files.file(queued(2));
    let (first, mut first_answer) = conflict(1);
    let (second, mut second_answer) = conflict(2);
    w.files.file(first);
    flush(cx);
    let dialog = w
        .shell
        .read_with(cx, |shell, _cx| shell.files_dialog())
        .expect("the conflict asks");
    w.files.file(second);
    flush(cx);
    dialog.update(cx, |dialog, _cx| dialog.set_apply_to_all(true));
    dialog.update_in(cx, FilesDialog::confirm);
    flush(cx);
    assert_eq!(first_answer.try_recv().ok(), Some(ConflictAnswer::Replace));
    assert_eq!(
        second_answer.try_recv().ok(),
        Some(ConflictAnswer::Replace),
        "Apply to all answers the waiting one too"
    );
    assert!(
        w.shell
            .read_with(cx, |shell, _cx| shell.files_dialog())
            .is_none()
    );

    // Once the batch is done, the next conflict asks again; dismissing it is Skip.
    w.files.file(finished(1));
    w.files.file(finished(2));
    w.files.file(queued(3));
    let (third, mut third_answer) = conflict(3);
    flush(cx);
    w.files.file(third);
    flush(cx);
    let dialog = w
        .shell
        .read_with(cx, |shell, _cx| shell.files_dialog())
        .expect("a new batch asks again");
    let modal = dialog.read_with(cx, |dialog, _cx| dialog.modal());
    modal.update_in(cx, Modal::close);
    flush(cx);
    assert_eq!(third_answer.try_recv().ok(), Some(ConflictAnswer::Skip));
}

#[gpui::test]
fn a_browser_ready_before_its_reply_lists_its_folder(cx: &mut TestAppContext) {
    let files = FakeFiles::with_home();
    *files.ready_at_once.borrow_mut() = Some(HOME.to_owned());
    let source = Rc::clone(&files) as Rc<dyn FilesSource>;
    let (view, cx) = cx.add_window_view(move |window, cx| {
        FilesView::new(
            Skin::Gnome,
            tokens(Skin::Gnome, Theme::dark()),
            source,
            ssh_target(),
            "r1.example",
            window,
            cx,
        )
    });
    flush(cx);
    let rows = view.read_with(cx, |view, cx| view.table().read(cx).rows().len());
    assert_eq!(rows, 4, "the folder is listed");
}
