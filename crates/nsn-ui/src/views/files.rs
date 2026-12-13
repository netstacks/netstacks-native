//! The Files tab: one remote file browser per session (`docs/11` M2-T10).
//!
//! It follows the Finder's list view, the Explorer's details view and
//! Nautilus's list view: a toolbar (Up, Refresh, Upload…, New Folder…, Show
//! Hidden Files) beside a path bar, a tree table of Name, Size, Modified and
//! Permissions with folders first and lazy disclosure triangles, and a
//! transfers panel at the bottom. The keys are each platform's own
//! ([`files_key`]). Everything remote goes through the [`FilesSource`], and
//! the modals it needs (new folder, delete, conflicts, a changed remote copy)
//! are requested from the shell as [`FilesViewEvent::Dialog`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, PathPromptOptions, Pixels, Point, Render, Role, SharedString, Subscription, Task,
    WeakEntity, Window, div, prelude::*, px,
};
use nsn_backend::{
    ConflictAnswer, ConflictPolicy, ConflictPrompt, FileEvent, TransferDirection, TransferId,
    TransferOutcome, TransferRequest,
};
use nsn_core::{
    ConnectTarget, FileEntry, FileKind, TreeCount, join_remote, parent_remote, permission_string,
    remote_name, remote_within,
};

use crate::files_source::{FilesEvent, FilesPrompt, FilesSource};
use crate::inbox::event_channel;
use crate::shell::{TabFailure, format_bytes, format_date};
use crate::skin::TabConnectionState;
use crate::skin::actions::SelectAll;
use crate::tokens::{Skin, Theme};
use crate::widgets::{
    Bar, Button, ButtonVariant, ContextMenu, ContextMenuItem, IconName, MenuPlacement, PathBar,
    PathBarEvent, ProgressBar, ProgressTone, SortDirection, Surface, TextField, TextFieldEvent,
    TextRole, TreeColumn, TreeRow, TreeTable, TreeTableEvent, surface, text,
};

/// How often an edited copy's modification time is read.
pub const EDIT_POLL: Duration = Duration::from_secs(2);

/// The columns, in order.
const COLUMNS: [&str; 4] = ["Name", "Size", "Modified", "Permissions"];

pub use crate::skin::actions::{FilesKey, files_chord, files_key};

/// What the browser asks the shell for.
#[derive(Clone, Debug)]
pub enum FilesViewEvent {
    /// The connection needs the user: a host key or a secret.
    Prompt(FilesPrompt),
    /// Show this modal over the window.
    Dialog(FilesRequest),
    /// Say this in the status line (a finished transfer, a saved edit).
    Announce(String),
    /// The tab's dot changed.
    State(TabConnectionState),
}

/// A modal the browser needs.
#[derive(Clone, Debug)]
pub enum FilesRequest {
    /// Name a new folder inside `parent`.
    NewFolder {
        /// Where it goes.
        parent: String,
    },
    /// Confirm deleting `paths`, which hold `count`.
    Delete {
        /// The selected paths.
        paths: Vec<String>,
        /// What goes with them.
        count: TreeCount,
    },
    /// A transfer's destination exists: Replace or Skip.
    Conflict(ConflictPrompt),
    /// An edited copy was saved but the remote file changed since it was fetched.
    EditChanged {
        /// The remote file.
        remote: String,
    },
}

/// Where a transfer is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransferStatus {
    /// Waiting for the one before it.
    Queued,
    /// Moving bytes.
    Running,
    /// Waiting for Replace or Skip.
    Waiting,
    /// Ended.
    Finished(TransferOutcome),
}

impl TransferStatus {
    /// Whether it still runs or waits.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self, Self::Finished(_))
    }

    /// The word the panel shows.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Queued => "Queued".to_owned(),
            Self::Running => "Transferring".to_owned(),
            Self::Waiting => "Waiting for an answer".to_owned(),
            Self::Finished(TransferOutcome::Completed) => "Done".to_owned(),
            Self::Finished(TransferOutcome::Skipped) => "Skipped".to_owned(),
            Self::Finished(TransferOutcome::Cancelled) => "Cancelled".to_owned(),
            Self::Finished(TransferOutcome::Failed { title, .. }) => format!("Failed: {title}"),
        }
    }
}

/// One row of the transfers panel.
#[derive(Clone, Debug)]
pub struct TransferRow {
    /// The backend's id.
    pub id: TransferId,
    /// Download or upload.
    pub direction: TransferDirection,
    /// The file or folder name.
    pub name: String,
    /// The local side.
    pub local: PathBuf,
    /// The remote side.
    pub remote: String,
    /// Bytes to move, when known.
    pub total: Option<u64>,
    /// Bytes moved.
    pub done: u64,
    /// Where it is.
    pub status: TransferStatus,
    started: Option<Instant>,
    ended: Option<Instant>,
}

impl TransferRow {
    /// Bytes per second since it started, at `now`.
    #[must_use]
    pub fn speed(&self, now: Instant) -> Option<u64> {
        let end = self.ended.unwrap_or(now);
        let elapsed = end.checked_duration_since(self.started?)?.as_millis();
        if elapsed == 0 {
            return None;
        }
        u64::try_from(u128::from(self.done) * 1000 / elapsed).ok()
    }

    /// Seconds left at the current speed, while running.
    #[must_use]
    pub fn eta_seconds(&self, now: Instant) -> Option<u64> {
        if self.status != TransferStatus::Running {
            return None;
        }
        let speed = self.speed(now).filter(|speed| *speed > 0)?;
        Some(self.total?.saturating_sub(self.done).div_ceil(speed))
    }

    /// The fraction done, when the total is known.
    #[must_use]
    pub fn fraction(&self) -> Option<f32> {
        match (&self.status, self.total) {
            (TransferStatus::Finished(TransferOutcome::Completed), _) => Some(1.),
            (_, Some(0)) => Some(0.),
            #[allow(clippy::cast_precision_loss)]
            (_, Some(total)) => Some(self.done as f32 / total as f32),
            (_, None) => None,
        }
    }
}

/// What a folder's listing is.
#[derive(Clone, Debug)]
enum Listing {
    Loading,
    Loaded(Vec<FileEntry>),
    Failed(String),
}

/// A file opened with the system's app, watched for saves.
#[derive(Clone, Debug)]
struct EditCopy {
    remote: String,
    local: PathBuf,
    /// Whether saves go back up; a plain Open only shows the file.
    watch: bool,
    /// The fetch that brings it down, until it is down.
    fetching: Option<TransferId>,
    /// The local file's time when last fetched or sent.
    local_modified: Option<i64>,
    /// The remote file's time when last fetched or sent.
    remote_modified: Option<i64>,
    /// The upload of a save, while it runs.
    uploading: Option<TransferId>,
}

/// The connection state of the browser.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FilesState {
    /// Opening SFTP.
    Connecting,
    /// Browsing.
    Ready,
    /// It could not open, or the connection broke.
    Failed(TabFailure),
}

/// Opens a local file with an app: the system's by default, a recorder in
/// tests (the test platform cannot open files).
pub type Opener = Rc<dyn Fn(&std::path::Path, &mut gpui::App)>;

/// The remote file browser of one session.
pub struct FilesView {
    skin: Skin,
    theme: Theme,
    source: Rc<dyn FilesSource>,
    target: ConnectTarget,
    host: String,
    session: Option<String>,
    state: FilesState,
    cwd: String,
    listings: BTreeMap<String, Listing>,
    expanded: BTreeSet<String>,
    show_hidden: bool,
    table: Entity<TreeTable>,
    path_bar: Entity<PathBar>,
    context_menu: Entity<ContextMenu>,
    rename: Option<(String, Entity<TextField>, Subscription, Subscription)>,
    transfers: Vec<TransferRow>,
    transfers_minimized: bool,
    conflicts: VecDeque<ConflictPrompt>,
    conflict_open: bool,
    apply_to_all: Option<ConflictAnswer>,
    edits: Vec<EditCopy>,
    banner: Option<TabFailure>,
    /// Where the connection opened, for uploads that name no folder.
    start: Option<String>,
    /// Uploads asked for before the connection was ready: the files and
    /// the folder, or the start folder.
    pending_uploads: Vec<(Vec<PathBuf>, Option<String>)>,
    /// Opens a fetched copy with the system's app.
    opener: Opener,
    focus: FocusHandle,
    this: WeakEntity<Self>,
    events_task: Option<Task<()>>,
    edit_poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl FilesView {
    /// A browser for `target` (named `host` in its messages), opening at once.
    pub fn new(
        skin: Skin,
        theme: Theme,
        source: Rc<dyn FilesSource>,
        target: ConnectTarget,
        host: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table = cx.new(|table_cx| {
            TreeTable::new(
                "files-table",
                "Files",
                vec![
                    TreeColumn::flexible(COLUMNS[0]),
                    TreeColumn::fixed(COLUMNS[1], px(96.)),
                    TreeColumn::fixed(COLUMNS[2], px(150.)),
                    TreeColumn::fixed(COLUMNS[3], px(110.)),
                ],
                theme,
                table_cx,
            )
        });
        let path_bar =
            cx.new(|bar_cx| PathBar::new("files-path", "Location", "", theme, window, bar_cx));
        let context_menu = cx.new(|menu_cx| ContextMenu::new("files-menu", theme, menu_cx));
        let subscriptions = vec![
            // A window that closes takes its Files tabs' connections with it.
            cx.on_release(|this, _cx| this.close()),
            cx.subscribe_in(&table, window, |this, _table, event, window, cx| {
                this.on_table_event(event, window, cx);
            }),
            cx.subscribe_in(
                &path_bar,
                window,
                |this, _bar, event, window, cx| match event {
                    PathBarEvent::Navigate(path) => this.go_to(path.clone(), window, cx),
                    PathBarEvent::EditEnded => this.focus_table(window, cx),
                },
            ),
        ];
        let mut view = Self {
            skin,
            theme,
            source,
            target,
            host: host.into(),
            session: None,
            state: FilesState::Connecting,
            cwd: String::new(),
            listings: BTreeMap::new(),
            expanded: BTreeSet::new(),
            show_hidden: false,
            table,
            path_bar,
            context_menu,
            rename: None,
            transfers: Vec::new(),
            transfers_minimized: false,
            conflicts: VecDeque::new(),
            conflict_open: false,
            apply_to_all: None,
            edits: Vec::new(),
            banner: None,
            start: None,
            pending_uploads: Vec::new(),
            opener: Rc::new(|path, cx| cx.open_with_system(path)),
            focus: cx.focus_handle(),
            this: cx.weak_entity(),
            events_task: None,
            edit_poll: None,
            _subscriptions: subscriptions,
        };
        view.connect(window, cx);
        view
    }

    /// Open (again) the SFTP connection.
    pub fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.session.take() {
            self.source.close(&session);
        }
        self.state = FilesState::Connecting;
        self.banner = None;
        cx.emit(FilesViewEvent::State(TabConnectionState::Connecting));
        let (sender, queue) = event_channel::<FilesEvent>();
        let reply = self.source.open(self.target.clone(), sender);
        self.events_task = Some(cx.spawn_in(window, async move |this, cx| {
            match reply.await {
                Ok(Ok(session)) => {
                    if this
                        .update(cx, |this, _cx| this.session = Some(session))
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(Err(failure)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fail(
                            TabFailure::message("Files could not open", failure.text),
                            cx,
                        );
                    });
                    return;
                }
                Err(_) => return,
            }
            while let Ok(event) = queue.next().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        this.on_files_event(event, window, cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// Release the connection, its transfers and its edit copies.
    pub fn close(&mut self) {
        self.events_task = None;
        self.edit_poll = None;
        if let Some(session) = self.session.take() {
            self.source.close(&session);
        }
    }

    /// The connection state.
    #[must_use]
    pub const fn state(&self) -> &FilesState {
        &self.state
    }

    /// The folder shown.
    #[must_use]
    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// The host the browser is on, for messages.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The table, for tests and the gallery.
    #[must_use]
    pub fn table(&self) -> Entity<TreeTable> {
        self.table.clone()
    }

    /// The path bar, for tests and the gallery.
    #[must_use]
    pub fn path_bar(&self) -> Entity<PathBar> {
        self.path_bar.clone()
    }

    /// The browser's context menu.
    #[must_use]
    pub fn context_menu(&self) -> Entity<ContextMenu> {
        self.context_menu.clone()
    }

    /// The transfers, oldest first.
    #[must_use]
    pub fn transfers(&self) -> &[TransferRow] {
        &self.transfers
    }

    /// Whether hidden files show.
    #[must_use]
    pub const fn shows_hidden(&self) -> bool {
        self.show_hidden
    }

    /// The selected paths, in row order.
    #[must_use]
    pub fn selection(&self, cx: &gpui::App) -> Vec<String> {
        self.table
            .read(cx)
            .selection()
            .into_iter()
            .map(|key| key.to_string())
            .collect()
    }

    /// The edited copies being watched, as (remote, local) pairs.
    #[must_use]
    pub fn edit_copies(&self) -> Vec<(String, PathBuf)> {
        self.edits
            .iter()
            .filter(|edit| edit.watch)
            .map(|edit| (edit.remote.clone(), edit.local.clone()))
            .collect()
    }

    /// The error the banner shows, if any.
    #[must_use]
    pub const fn banner(&self) -> Option<&TabFailure> {
        self.banner.as_ref()
    }

    /// Restyle with `theme`.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.table
            .update(cx, |table, cx| table.set_theme(theme, cx));
        self.path_bar.update(cx, |bar, cx| bar.set_theme(theme, cx));
        self.context_menu
            .update(cx, |menu, cx| menu.set_theme(theme, cx));
        cx.notify();
    }

    /// Open fetched copies with `opener` instead of the system's app, for
    /// tests and tools that must not launch one.
    pub fn set_opener(&mut self, opener: impl Fn(&std::path::Path, &mut gpui::App) + 'static) {
        self.opener = Rc::new(opener);
    }

    /// Whether the keyboard is anywhere in the browser.
    #[must_use]
    pub fn owns_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// Give the table the keyboard.
    pub fn focus_table(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.table.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    fn fail(&mut self, failure: TabFailure, cx: &mut Context<Self>) {
        self.state = FilesState::Failed(failure.clone());
        self.banner = Some(failure);
        cx.emit(FilesViewEvent::State(TabConnectionState::Failed));
        cx.notify();
    }

    fn on_files_event(&mut self, event: FilesEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FilesEvent::Prompt(prompt) => {
                cx.emit(FilesViewEvent::State(TabConnectionState::Prompting));
                cx.emit(FilesViewEvent::Prompt(prompt));
            }
            FilesEvent::Ready { start } => {
                self.state = FilesState::Ready;
                self.start = Some(start.clone());
                cx.emit(FilesViewEvent::State(TabConnectionState::Connected));
                self.start_poll(window, cx);
                let start = if self.cwd.is_empty() {
                    start
                } else {
                    self.cwd.clone()
                };
                self.go_to(start, window, cx);
                for (paths, folder) in std::mem::take(&mut self.pending_uploads) {
                    self.upload_when_ready(paths, folder, cx);
                }
            }
            FilesEvent::Failed(failure) => self.fail(failure, cx),
            FilesEvent::File(event) => self.on_file_event(event, cx),
        }
    }

    fn start_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_poll = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(EDIT_POLL).await;
                if this.update(cx, Self::poll_edits).is_err() {
                    return;
                }
            }
        }));
    }

    // Navigation and listings.

    /// Show `path`, listing it again.
    pub fn go_to(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_rename(cx);
        self.cwd = path;
        let path = self.cwd.clone();
        self.expanded.clear();
        self.path_bar
            .update(cx, |bar, cx| bar.set_path(path.clone(), cx));
        self.load(&path, cx);
        self.rebuild(cx);
        self.focus_table(window, cx);
    }

    /// Go to the folder that holds the one shown.
    pub fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = parent_remote(&self.cwd) {
            let from = self.cwd.clone();
            self.go_to(parent, window, cx);
            self.table
                .update(cx, |table, cx| table.select_only(&from.into(), cx));
        }
    }

    /// List the shown folder and every open one again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let mut folders = vec![self.cwd.clone()];
        folders.extend(self.expanded.iter().cloned());
        for folder in folders {
            self.load(&folder, cx);
        }
    }

    fn load(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if !self.listings.contains_key(path) {
            self.listings.insert(path.to_owned(), Listing::Loading);
        }
        let reply = self.source.list(&session, path);
        let path = path.to_owned();
        cx.spawn(async move |this, cx| {
            let listing = match reply.await {
                Ok(Ok(entries)) => Listing::Loaded(entries),
                Ok(Err(failure)) => Listing::Failed(failure.text),
                Err(_) => return,
            };
            let _ = this.update(cx, |this, cx| {
                if let Listing::Failed(text) = &listing
                    && path == this.cwd
                {
                    this.banner = Some(TabFailure::message("Could not list the folder", text));
                }
                this.listings.insert(path, listing);
                this.rebuild(cx);
            });
        })
        .detach();
    }

    /// Open or close the folder row `path`.
    pub fn toggle(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
            self.load(path, cx);
        }
        self.rebuild(cx);
    }

    /// Show or hide the files whose names start with a dot.
    pub fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.show_hidden = !self.show_hidden;
        self.rebuild(cx);
    }

    /// Sort by `column`; the sorted column flips its direction.
    pub fn sort_by(&mut self, column: usize, cx: &mut Context<Self>) {
        let (current, direction) = self.table.read(cx).sort();
        let direction = if current == column {
            direction.flipped()
        } else {
            SortDirection::Ascending
        };
        self.table
            .update(cx, |table, cx| table.set_sort(column, direction, cx));
        self.rebuild(cx);
    }

    fn entry(&self, path: &str) -> Option<&FileEntry> {
        self.listings.values().find_map(|listing| match listing {
            Listing::Loaded(entries) => entries.iter().find(|entry| entry.path == path),
            Listing::Loading | Listing::Failed(_) => None,
        })
    }

    fn sorted(&self, entries: &[FileEntry], cx: &gpui::App) -> Vec<FileEntry> {
        let (column, direction) = self.table.read(cx).sort();
        let mut entries: Vec<FileEntry> = entries
            .iter()
            .filter(|entry| self.show_hidden || !entry.is_hidden())
            .cloned()
            .collect();
        entries.sort_by(|left, right| {
            let order = match column {
                1 => left.size_bytes.cmp(&right.size_bytes),
                2 => left.modified_at.cmp(&right.modified_at),
                3 => left.permissions.cmp(&right.permissions),
                _ => std::cmp::Ordering::Equal,
            }
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()));
            let order = match direction {
                SortDirection::Ascending => order,
                SortDirection::Descending => order.reverse(),
            };
            // Folders first, whichever way the column sorts (`docs/11` M2-T10).
            right.is_dir().cmp(&left.is_dir()).then(order)
        });
        entries
    }

    fn rows(&self, path: &str, depth: usize, rows: &mut Vec<TreeRow>, cx: &gpui::App) {
        let entries = match self.listings.get(path) {
            Some(Listing::Loaded(entries)) => self.sorted(entries, cx),
            Some(Listing::Failed(text)) => {
                rows.push(TreeRow::note(
                    format!("{path}\u{0}failed"),
                    depth,
                    format!("Could not load: {text}"),
                ));
                return;
            }
            Some(Listing::Loading) | None => {
                rows.push(TreeRow::note(
                    format!("{path}\u{0}loading"),
                    depth,
                    "Loading…",
                ));
                return;
            }
        };
        if entries.is_empty() {
            rows.push(TreeRow::note(
                format!("{path}\u{0}empty"),
                depth,
                "Empty folder",
            ));
        }
        for entry in entries {
            let icon = if entry.is_dir() {
                IconName::Folder
            } else {
                IconName::File
            };
            let cells = vec![
                SharedString::from(entry.name.clone()),
                SharedString::from(if entry.is_dir() {
                    "\u{2014}".to_owned()
                } else {
                    entry.size_bytes.map_or_default(format_bytes)
                }),
                SharedString::from(entry.modified_at.map_or_default(format_modified)),
                SharedString::from(mode_string(&entry)),
            ];
            let row =
                TreeRow::item(entry.path.clone(), depth, icon, cells).muted(entry.is_hidden());
            if entry.is_dir() {
                let open = self.expanded.contains(&entry.path);
                rows.push(row.folder(open));
                if open {
                    self.rows(&entry.path, depth + 1, rows, cx);
                }
            } else {
                rows.push(row);
            }
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let mut rows = Vec::new();
        if !self.cwd.is_empty() {
            let cwd = self.cwd.clone();
            self.rows(&cwd, 0, &mut rows, cx);
        }
        self.table.update(cx, |table, cx| table.set_rows(rows, cx));
        cx.notify();
    }

    // The table's events and keys.

    fn on_table_event(
        &mut self,
        event: &TreeTableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TreeTableEvent::Sort(column) => self.sort_by(*column, cx),
            TreeTableEvent::Toggle(key) => self.toggle(key, cx),
            TreeTableEvent::Activate(key) => self.open_paths(vec![key.to_string()], window, cx),
            TreeTableEvent::SelectionChanged => cx.notify(),
            TreeTableEvent::ContextMenu { key, position } => {
                self.open_menu(
                    key.as_ref().map(SharedString::as_ref),
                    *position,
                    window,
                    cx,
                );
            }
            TreeTableEvent::MoveRows { keys, onto } => {
                let keys = keys.iter().map(ToString::to_string).collect();
                self.move_into(keys, onto.to_string(), cx);
            }
            TreeTableEvent::DropPaths { paths, onto } => {
                let folder = onto
                    .as_ref()
                    .map_or_else(|| self.cwd.clone(), ToString::to_string);
                self.upload_paths(paths.clone(), &folder, cx);
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.rename.is_some() || self.path_bar.read(cx).is_editing() {
            return;
        }
        let Some(key) = files_key(&event.keystroke, self.skin) else {
            return;
        };
        cx.stop_propagation();
        self.run_key(key, window, cx);
    }

    /// Do what `key` does.
    pub fn run_key(&mut self, key: FilesKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            FilesKey::Open => {
                let selection = self.selection(cx);
                self.open_paths(selection, window, cx);
            }
            FilesKey::Rename => {
                if let [only] = self.selection(cx).as_slice() {
                    self.begin_rename(only.clone(), window, cx);
                }
            }
            FilesKey::Parent => self.go_up(window, cx),
            FilesKey::Delete => {
                let selection = self.selection(cx);
                self.ask_delete(selection, cx);
            }
            FilesKey::SelectAll => self.table.update(cx, TreeTable::select_all),
            FilesKey::ToggleHidden => self.toggle_hidden(cx),
            FilesKey::EnterPath => self
                .path_bar
                .update(cx, |bar, cx| bar.begin_edit(window, cx)),
        }
    }

    // Opening, editing and the system's app.

    fn open_paths(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let [only] = paths.as_slice()
            && self.entry(only).is_some_and(FileEntry::is_dir)
        {
            self.go_to(only.clone(), window, cx);
            return;
        }
        // A text file opens in the system's editor and goes back up on save;
        // any other file downloads, as the old double-click did.
        let (text, other): (Vec<String>, Vec<String>) = paths
            .into_iter()
            .filter(|path| self.entry(path).is_some_and(|entry| !entry.is_dir()))
            .partition(|path| {
                self.entry(path).is_some_and(|entry| {
                    is_text_file(&entry.name, entry.size_bytes.unwrap_or(u64::MAX))
                })
            });
        for path in text {
            self.edit(path, true, cx);
        }
        if !other.is_empty() {
            self.pick_download(other, cx);
        }
    }

    /// Fetch `remote` into the edit copies and open it with the system's app;
    /// with `watch`, every save goes back up (`docs/11` M2-T10).
    pub fn edit(&mut self, remote: String, watch: bool, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if let Some(existing) = self.edits.iter_mut().find(|edit| edit.remote == remote) {
            existing.watch |= watch;
            if existing.fetching.is_none() {
                (self.opener)(&existing.local.clone(), cx);
            }
            return;
        }
        let remote_modified = self.entry(&remote).and_then(|entry| entry.modified_at);
        let reply = self.source.edit_path(&session, &remote);
        let source = Rc::clone(&self.source);
        cx.spawn(async move |this, cx| {
            let local = match reply.await {
                Ok(Ok(local)) => local,
                Ok(Err(failure)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.show_error("Could not open the file", failure.text, cx);
                    });
                    return;
                }
                Err(_) => return,
            };
            let request = TransferRequest {
                direction: TransferDirection::Download,
                local: local.clone(),
                remote: remote.clone(),
                conflict: ConflictPolicy::Replace,
            };
            let fetch = source.transfer(&session, request);
            let Ok(Ok(transfer)) = fetch.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.edits.push(EditCopy {
                    remote,
                    local,
                    watch,
                    fetching: Some(transfer),
                    local_modified: None,
                    remote_modified,
                    uploading: None,
                });
                if let Some(outcome) = this.finished_outcome(transfer) {
                    this.settle_edit(transfer, &outcome, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Read the edited copies' times; a changed one goes back up, or asks
    /// first when the remote file changed since it was fetched.
    pub fn poll_edits(&mut self, cx: &mut Context<Self>) {
        let watched: Vec<PathBuf> = self
            .edits
            .iter()
            .filter(|edit| edit.watch && edit.fetching.is_none() && edit.uploading.is_none())
            .map(|edit| edit.local.clone())
            .collect();
        if watched.is_empty() {
            return;
        }
        let reply = self.source.local_modified(watched.clone());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(times)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for (local, time) in watched.into_iter().zip(times) {
                    let Some(time) = time else { continue };
                    let Some(edit) = this.edits.iter_mut().find(|edit| edit.local == local) else {
                        continue;
                    };
                    if edit.local_modified == Some(time) {
                        continue;
                    }
                    edit.local_modified = Some(time);
                    let remote = edit.remote.clone();
                    this.check_remote_then_upload(remote, cx);
                }
            });
        })
        .detach();
    }

    fn check_remote_then_upload(&mut self, remote: String, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let reply = self.source.stat(&session, &remote);
        cx.spawn(async move |this, cx| {
            let now = match reply.await {
                Ok(Ok(entry)) => entry.modified_at,
                Ok(Err(_)) => None,
                Err(_) => return,
            };
            let _ = this.update(cx, |this, cx| {
                let Some(edit) = this.edits.iter().find(|edit| edit.remote == remote) else {
                    return;
                };
                if now.is_some() && now != edit.remote_modified {
                    cx.emit(FilesViewEvent::Dialog(FilesRequest::EditChanged { remote }));
                } else {
                    this.upload_edit(&remote, cx);
                }
            });
        })
        .detach();
    }

    /// Send the edited copy of `remote` up, replacing the remote file.
    pub fn upload_edit(&mut self, remote: &str, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(edit) = self.edits.iter().find(|edit| edit.remote == remote) else {
            return;
        };
        let request = TransferRequest {
            direction: TransferDirection::Upload,
            local: edit.local.clone(),
            remote: remote.to_owned(),
            conflict: ConflictPolicy::Replace,
        };
        let reply = self.source.transfer(&session, request);
        let remote = remote.to_owned();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(transfer)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(edit) = this.edits.iter_mut().find(|edit| edit.remote == remote) {
                    edit.uploading = Some(transfer);
                }
                if let Some(outcome) = this.finished_outcome(transfer) {
                    this.settle_edit(transfer, &outcome, cx);
                }
            });
        })
        .detach();
    }

    // Transfers.

    /// Upload `paths` (files or folders) into the remote `folder`.
    pub fn upload_paths(&mut self, paths: Vec<PathBuf>, folder: &str, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        for local in paths {
            let Some(name) = local
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
            else {
                continue;
            };
            let request = TransferRequest {
                direction: TransferDirection::Upload,
                local,
                remote: join_remote(folder, &name),
                conflict: ConflictPolicy::Ask,
            };
            self.queue(&session, request, cx);
        }
    }

    /// Upload `paths` into `folder`, or the start folder, once the connection
    /// is ready: at once when it is.
    pub fn upload_when_ready(
        &mut self,
        paths: Vec<PathBuf>,
        folder: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match (&self.state, self.start.clone()) {
            (FilesState::Ready, Some(start)) => {
                let folder = folder.unwrap_or(start);
                self.upload_paths(paths, &folder, cx);
            }
            _ => self.pending_uploads.push((paths, folder)),
        }
    }

    /// Download the remote files `paths` into the local `folder`.
    pub fn download_paths(
        &mut self,
        paths: Vec<String>,
        folder: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        for remote in paths {
            let local = folder.join(remote_name(&remote));
            let request = TransferRequest {
                direction: TransferDirection::Download,
                local,
                remote,
                conflict: ConflictPolicy::Ask,
            };
            self.queue(&session, request, cx);
        }
    }

    fn queue(&self, session: &str, request: TransferRequest, cx: &mut Context<Self>) {
        let reply = self.source.transfer(session, request);
        cx.spawn(async move |this, cx| {
            if let Ok(Err(failure)) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.show_error("The transfer could not start", failure.text, cx);
                });
            }
        })
        .detach();
    }

    /// Cancel a queued or running transfer.
    pub fn cancel_transfer(&self, transfer: TransferId) {
        if let Some(session) = &self.session {
            // A finished transfer has nothing left to cancel; its row says so.
            drop(self.source.cancel(session, transfer));
        }
    }

    /// Take a finished transfer off the list.
    pub fn remove_transfer(&mut self, transfer: TransferId, cx: &mut Context<Self>) {
        self.transfers
            .retain(|row| row.id != transfer || row.status.is_active());
        cx.notify();
    }

    /// Take every finished transfer off the list.
    pub fn clear_completed(&mut self, cx: &mut Context<Self>) {
        self.transfers.retain(|row| row.status.is_active());
        cx.notify();
    }

    /// Fold the transfers panel to one line, or open it.
    pub fn toggle_transfers(&mut self, cx: &mut Context<Self>) {
        self.transfers_minimized = !self.transfers_minimized;
        cx.notify();
    }

    fn active_transfers(&self) -> usize {
        self.transfers
            .iter()
            .filter(|row| row.status.is_active())
            .count()
    }

    fn on_file_event(&mut self, event: FileEvent, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        match event {
            FileEvent::Queued {
                transfer,
                direction,
                name,
                local,
                remote,
            } => self.transfers.push(TransferRow {
                id: transfer,
                direction,
                name,
                local,
                remote,
                total: None,
                done: 0,
                status: TransferStatus::Queued,
                started: None,
                ended: None,
            }),
            FileEvent::Started {
                transfer,
                total_bytes,
            } => {
                if let Some(row) = self.transfer_mut(transfer) {
                    row.total = total_bytes;
                    row.status = TransferStatus::Running;
                    row.started = Some(now);
                }
            }
            FileEvent::Progress {
                transfer,
                bytes_transferred,
            } => {
                if let Some(row) = self.transfer_mut(transfer) {
                    row.done = bytes_transferred;
                    if row.status == TransferStatus::Waiting {
                        row.status = TransferStatus::Running;
                    }
                }
            }
            FileEvent::Conflict(prompt) => {
                if let Some(row) = self.transfer_mut(prompt.transfer) {
                    row.status = TransferStatus::Waiting;
                }
                if let Some(answer) = self.apply_to_all {
                    let _ = prompt.answer.try_send(answer);
                } else {
                    self.conflicts.push_back(prompt);
                    self.next_conflict(cx);
                }
            }
            FileEvent::Finished { transfer, outcome } => {
                self.finish_transfer(transfer, &outcome, now, cx);
            }
            FileEvent::Closed(_reason) => {
                self.fail(
                    TabFailure::message(
                        "Connection lost",
                        format!("The SFTP connection to {} closed", self.host),
                    ),
                    cx,
                );
                self.edit_poll = None;
            }
        }
        cx.notify();
    }

    fn transfer_mut(&mut self, transfer: TransferId) -> Option<&mut TransferRow> {
        self.transfers.iter_mut().find(|row| row.id == transfer)
    }

    fn finish_transfer(
        &mut self,
        transfer: TransferId,
        outcome: &TransferOutcome,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.transfer_mut(transfer) else {
            return;
        };
        row.status = TransferStatus::Finished(outcome.clone());
        row.ended = Some(now);
        if *outcome == TransferOutcome::Completed {
            row.done = row.total.unwrap_or(row.done);
        }
        let row = row.clone();
        if self.active_transfers() == 0 {
            self.apply_to_all = None;
        }
        if !self.settle_edit(transfer, outcome, cx) {
            cx.emit(FilesViewEvent::Announce(announcement(&row, &self.host)));
        }
        if row.direction == TransferDirection::Upload
            && *outcome == TransferOutcome::Completed
            && let Some(parent) = parent_remote(&row.remote)
            && (parent == self.cwd || self.expanded.contains(&parent))
        {
            self.load(&parent, cx);
        }
    }

    /// An edited copy's fetch or upload `transfer` ended: open the fetched
    /// copy with the system's app, or report the save. Whether `transfer`
    /// was an edit's.
    fn settle_edit(
        &mut self,
        transfer: TransferId,
        outcome: &TransferOutcome,
        cx: &mut Context<Self>,
    ) -> bool {
        let completed = *outcome == TransferOutcome::Completed;
        if let Some(index) = self
            .edits
            .iter()
            .position(|edit| edit.fetching == Some(transfer))
        {
            if completed {
                self.edits[index].fetching = None;
                let local = self.edits[index].local.clone();
                (self.opener)(&local, cx);
                self.record_local_time(index, cx);
            } else {
                self.edits.remove(index);
            }
            return true;
        }
        let Some(index) = self
            .edits
            .iter()
            .position(|edit| edit.uploading == Some(transfer))
        else {
            return false;
        };
        self.edits[index].uploading = None;
        if completed {
            let remote = self.edits[index].remote.clone();
            cx.emit(FilesViewEvent::Announce(format!(
                "Saved {} to {}",
                remote_name(&remote),
                self.host
            )));
            self.record_remote_time(remote, cx);
        }
        true
    }

    /// The outcome of `transfer` when it has already ended: its events and
    /// the reply that names it travel apart.
    fn finished_outcome(&self, transfer: TransferId) -> Option<TransferOutcome> {
        self.transfers
            .iter()
            .find(|row| row.id == transfer)
            .and_then(|row| match &row.status {
                TransferStatus::Finished(outcome) => Some(outcome.clone()),
                TransferStatus::Queued | TransferStatus::Running | TransferStatus::Waiting => None,
            })
    }

    fn record_local_time(&mut self, index: usize, cx: &mut Context<Self>) {
        let local = self.edits[index].local.clone();
        let reply = self.source.local_modified(vec![local.clone()]);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(times)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |this, _cx| {
                if let Some(edit) = this.edits.iter_mut().find(|edit| edit.local == local) {
                    edit.local_modified = times.first().copied().flatten();
                }
            });
        })
        .detach();
    }

    fn record_remote_time(&mut self, remote: String, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let reply = self.source.stat(&session, &remote);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(entry)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |this, _cx| {
                if let Some(edit) = this.edits.iter_mut().find(|edit| edit.remote == remote) {
                    edit.remote_modified = entry.modified_at;
                }
            });
        })
        .detach();
    }

    fn next_conflict(&mut self, cx: &mut Context<Self>) {
        if self.conflict_open {
            return;
        }
        if let Some(prompt) = self.conflicts.pop_front() {
            self.conflict_open = true;
            cx.emit(FilesViewEvent::Dialog(FilesRequest::Conflict(prompt)));
        }
    }

    /// The answer to the open conflict; with `all`, it answers the rest of
    /// this batch too.
    pub fn answer_conflict(
        &mut self,
        prompt: &ConflictPrompt,
        answer: ConflictAnswer,
        all: bool,
        cx: &mut Context<Self>,
    ) {
        let _ = prompt.answer.try_send(answer);
        self.conflict_open = false;
        if all {
            self.apply_to_all = Some(answer);
            for waiting in self.conflicts.drain(..) {
                let _ = waiting.answer.try_send(answer);
            }
        }
        self.next_conflict(cx);
        cx.notify();
    }

    /// The edit-conflict answer: upload anyway, or keep the remote file.
    pub fn answer_edit_changed(&mut self, remote: &str, upload: bool, cx: &mut Context<Self>) {
        if upload {
            self.upload_edit(remote, cx);
        }
    }

    // Changing files.

    /// Ask to delete `paths`: count them, then request the confirmation.
    pub fn ask_delete(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if paths.is_empty() {
            return;
        }
        let reply = self.source.measure(&session, paths.clone());
        cx.spawn(async move |this, cx| {
            let result = reply.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(count)) => cx.emit(FilesViewEvent::Dialog(FilesRequest::Delete {
                    paths,
                    count,
                })),
                Ok(Err(failure)) => this.show_error("Could not count the files", failure.text, cx),
                Err(_) => {}
            });
        })
        .detach();
    }

    /// Delete `paths`; the reply comes when they are gone and the folders are
    /// listed again.
    pub fn delete(
        &mut self,
        paths: Vec<String>,
        cx: &mut Context<Self>,
    ) -> crate::sessions_source::SourceReply<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let Some(session) = self.session.clone() else {
            let _ = tx.send(Err(crate::sessions_source::SourceFailure::other(
                "Not connected",
            )));
            return rx;
        };
        let reply = self.source.remove(&session, paths.clone());
        cx.spawn(async move |this, cx| {
            let result = reply.await.unwrap_or_else(|_| {
                Err(crate::sessions_source::SourceFailure::other(
                    "The delete stopped",
                ))
            });
            let _ = this.update(cx, |this, cx| {
                for path in &paths {
                    this.expanded.retain(|open| !remote_within(open, path));
                    this.listings
                        .retain(|listed, _| !remote_within(listed, path));
                    if let Some(parent) = parent_remote(path) {
                        this.load(&parent, cx);
                    }
                }
                this.rebuild(cx);
            });
            let _ = tx.send(result);
        })
        .detach();
        rx
    }

    /// Make the folder `name` inside `parent`.
    pub fn create_folder(
        &mut self,
        parent: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> crate::sessions_source::SourceReply<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let Some(session) = self.session.clone() else {
            let _ = tx.send(Err(crate::sessions_source::SourceFailure::other(
                "Not connected",
            )));
            return rx;
        };
        let path = join_remote(parent, name);
        let reply = self.source.create_dir(&session, &path);
        let parent = parent.to_owned();
        cx.spawn(async move |this, cx| {
            let result = reply.await.unwrap_or_else(|_| {
                Err(crate::sessions_source::SourceFailure::other(
                    "New folder stopped",
                ))
            });
            let ok = result.is_ok();
            let _ = this.update(cx, |this, cx| {
                if ok {
                    this.load(&parent, cx);
                }
            });
            let _ = tx.send(result);
        })
        .detach();
        rx
    }

    /// Ask for a new folder's name inside `parent`.
    pub fn ask_new_folder(&self, parent: String, cx: &mut Context<Self>) {
        cx.emit(FilesViewEvent::Dialog(FilesRequest::NewFolder { parent }));
    }

    /// Put a name field in place of `path`'s name.
    pub fn begin_rename(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_rename(cx);
        let name = remote_name(&path).to_owned();
        let theme = self.theme;
        let field = cx.new(|field_cx| {
            let mut field = TextField::new("files-rename", "Name", "", theme, field_cx);
            field.set_text(&name, field_cx);
            field.select_all(field_cx);
            field
        });
        let submit = cx.subscribe_in(
            &field,
            window,
            |this, _field, event, window, cx| match event {
                TextFieldEvent::Submit => this.commit_rename(window, cx),
                TextFieldEvent::Cancelled => {
                    this.cancel_rename(cx);
                    this.focus_table(window, cx);
                }
                TextFieldEvent::Changed | TextFieldEvent::SubmitBackward => {}
            },
        );
        let handle = field.read(cx).focus_handle(cx);
        let blur = cx.on_blur(&handle, window, |this, window, cx| {
            this.commit_rename(window, cx);
        });
        self.table.update(cx, |table, cx| {
            table.begin_edit(path.clone().into(), field.clone(), cx);
        });
        window.focus(&handle, cx);
        self.rename = Some((path, field, submit, blur));
        cx.notify();
    }

    /// The path being renamed and its field, while a rename is open.
    #[must_use]
    pub fn renaming(&self) -> Option<(String, Entity<TextField>)> {
        self.rename
            .as_ref()
            .map(|(path, field, _, _)| (path.clone(), field.clone()))
    }

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.rename.take().is_some() {
            self.table.update(cx, TreeTable::end_edit);
        }
    }

    /// Rename to what the field says; an empty or unchanged name does nothing.
    pub fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, field, _, _)) = self.rename.take() else {
            return;
        };
        self.table.update(cx, TreeTable::end_edit);
        self.focus_table(window, cx);
        let name = field.read(cx).text().trim().to_owned();
        if name.is_empty() || name == remote_name(&path) || name.contains('/') {
            return;
        }
        let parent = parent_remote(&path).unwrap_or_else(|| self.cwd.clone());
        let to = join_remote(&parent, &name);
        self.rename_paths(vec![(path, to.clone())], vec![parent], Some(to), cx);
    }

    /// Move `paths` into the folder `onto` (a drag of rows onto a folder).
    pub fn move_into(&mut self, paths: Vec<String>, onto: String, cx: &mut Context<Self>) {
        let moves: Vec<(String, String)> = paths
            .into_iter()
            .filter(|path| !remote_within(&onto, path))
            .filter(|path| parent_remote(path).as_deref() != Some(onto.as_str()))
            .map(|path| {
                let to = join_remote(&onto, remote_name(&path));
                (path, to)
            })
            .collect();
        if moves.is_empty() {
            return;
        }
        let mut folders: Vec<String> = moves
            .iter()
            .filter_map(|(from, _)| parent_remote(from))
            .collect();
        folders.push(onto);
        self.rename_paths(moves, folders, None, cx);
    }

    fn rename_paths(
        &mut self,
        moves: Vec<(String, String)>,
        folders: Vec<String>,
        select: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let source = Rc::clone(&self.source);
        cx.spawn(async move |this, cx| {
            let mut failure = None;
            for (from, to) in moves {
                match source.rename(&session, &from, &to).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        failure = Some(error.text);
                        break;
                    }
                    Err(_) => return,
                }
            }
            let _ = this.update(cx, |this, cx| {
                for folder in &folders {
                    if *folder == this.cwd || this.expanded.contains(folder) {
                        this.load(folder, cx);
                    }
                }
                if let Some(text) = failure {
                    this.show_error("Could not rename", text, cx);
                } else if let Some(select) = select {
                    this.table
                        .update(cx, |table, cx| table.select_keys(&[select.into()], cx));
                }
            });
        })
        .detach();
    }

    fn show_error(&mut self, title: &str, detail: impl Into<String>, cx: &mut Context<Self>) {
        self.banner = Some(TabFailure::message(title, detail));
        cx.notify();
    }

    /// Hide the banner.
    pub fn dismiss_banner(&mut self, cx: &mut Context<Self>) {
        self.banner = None;
        cx.notify();
    }

    // The system's file dialogs.

    /// Pick local files, or with `folders` local folders, and upload them into
    /// `folder`. Never both at once: the Linux portal chooser then accepts
    /// folders only.
    pub fn pick_upload(&self, folder: String, folders: bool, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(upload_prompt(folders));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.upload_paths(paths, &folder, cx));
            }
        })
        .detach();
    }

    /// Pick a local folder and download the remote files `paths` into it.
    pub fn pick_download(&self, paths: Vec<String>, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Download Here".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(folders))) = picked.await
                && let Some(folder) = folders.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.download_paths(paths, &folder, cx));
            }
        })
        .detach();
    }

    // The context menu.

    fn chord(&self, key: FilesKey) -> SharedString {
        SharedString::new_static(files_chord(key, self.skin).1)
    }

    /// Open the menu for `key` (a row, now selected) or the empty area.
    pub fn open_menu(
        &mut self,
        key: Option<&str>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.menu_items(key, cx);
        self.context_menu.update(cx, |menu, cx| {
            menu.open("Files", items, MenuPlacement::Pointer(position), window, cx);
        });
    }

    /// The menu of a file, a folder or (with `None`) the empty area.
    #[must_use]
    #[allow(clippy::too_many_lines)] // One declarative list per menu, as the spec orders them.
    pub fn menu_items(&self, key: Option<&str>, cx: &gpui::App) -> Vec<ContextMenuItem> {
        let this = self.this.clone();
        let act = move |action: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            move |window: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |view, cx| action(view, window, cx));
            }
        };
        let selection = self.selection(cx);
        let Some(key) = key else {
            return vec![
                ContextMenuItem::entry(
                    "files-upload",
                    "Upload Files…",
                    act(|view, _window, cx| {
                        view.pick_upload(view.cwd.clone(), false, cx);
                    }),
                ),
                ContextMenuItem::entry(
                    "files-upload-folder",
                    "Upload Folder…",
                    act(|view, _window, cx| {
                        view.pick_upload(view.cwd.clone(), true, cx);
                    }),
                ),
                ContextMenuItem::entry(
                    "files-new-folder",
                    "New Folder…",
                    act(|view, _window, cx| {
                        view.ask_new_folder(view.cwd.clone(), cx);
                    }),
                ),
                ContextMenuItem::separator(),
                ContextMenuItem::entry(
                    "files-refresh",
                    "Refresh",
                    act(|view, _window, cx| {
                        view.refresh(cx);
                    }),
                ),
                ContextMenuItem::entry(
                    "files-hidden",
                    "Show Hidden Files",
                    act(|view, _window, cx| {
                        view.toggle_hidden(cx);
                    }),
                )
                .with_checked(self.show_hidden)
                .with_accelerator(self.chord(FilesKey::ToggleHidden)),
            ];
        };
        let folder = self.entry(key).is_some_and(FileEntry::is_dir);
        let single = selection.len() <= 1;
        let path = key.to_owned();
        let open = ContextMenuItem::entry(
            "files-open",
            "Open",
            act(|view, window, cx| {
                let selection = view.selection(cx);
                view.open_paths(selection, window, cx);
            }),
        )
        .with_accelerator(self.chord(FilesKey::Open));
        let rename = ContextMenuItem::entry("files-rename", "Rename", {
            let this = self.this.clone();
            let path = path.clone();
            move |window: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |view, cx| view.begin_rename(path.clone(), window, cx));
            }
        })
        .with_enabled(single)
        .with_accelerator(self.chord(FilesKey::Rename));
        let copy_path = ContextMenuItem::entry("files-copy-path", "Copy Path", {
            let paths = selection.join("\n");
            move |_window: &mut Window, cx: &mut gpui::App| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(paths.clone()));
            }
        });
        let delete = ContextMenuItem::entry(
            "files-delete",
            "Delete…",
            act(|view, _window, cx| {
                let selection = view.selection(cx);
                view.ask_delete(selection, cx);
            }),
        )
        .with_danger()
        .with_accelerator(self.chord(FilesKey::Delete));
        if folder {
            let (upload_here, new_folder) = (path.clone(), path);
            vec![
                open,
                ContextMenuItem::separator(),
                ContextMenuItem::entry("files-new-folder", "New Folder…", {
                    let this = self.this.clone();
                    move |_window: &mut Window, cx: &mut gpui::App| {
                        let _ =
                            this.update(cx, |view, cx| view.ask_new_folder(new_folder.clone(), cx));
                    }
                }),
                ContextMenuItem::entry("files-upload-here", "Upload Files Here…", {
                    let this = self.this.clone();
                    let upload_here = upload_here.clone();
                    move |_window: &mut Window, cx: &mut gpui::App| {
                        let _ = this.update(cx, |view, cx| {
                            view.pick_upload(upload_here.clone(), false, cx);
                        });
                    }
                }),
                ContextMenuItem::entry("files-upload-folder-here", "Upload Folder Here…", {
                    let this = self.this.clone();
                    move |_window: &mut Window, cx: &mut gpui::App| {
                        let _ = this.update(cx, |view, cx| {
                            view.pick_upload(upload_here.clone(), true, cx);
                        });
                    }
                }),
                ContextMenuItem::separator(),
                rename,
                copy_path,
                ContextMenuItem::separator(),
                delete,
            ]
        } else {
            let edit_path = path;
            vec![
                open,
                ContextMenuItem::entry("files-edit", "Edit in Default App", {
                    let this = self.this.clone();
                    move |_window: &mut Window, cx: &mut gpui::App| {
                        let _ = this.update(cx, |view, cx| view.edit(edit_path.clone(), true, cx));
                    }
                })
                .with_enabled(single),
                ContextMenuItem::entry(
                    "files-download",
                    "Download…",
                    act(|view, _window, cx| {
                        let files: Vec<String> = view
                            .selection(cx)
                            .into_iter()
                            .filter(|path| view.entry(path).is_some_and(|entry| !entry.is_dir()))
                            .collect();
                        view.pick_download(files, cx);
                    }),
                ),
                ContextMenuItem::separator(),
                rename,
                copy_path,
                ContextMenuItem::separator(),
                delete,
            ]
        }
    }

    // Rendering.

    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let ready = self.state == FilesState::Ready;
        let active = self.active_transfers();
        let mut bar = Bar::new("files-toolbar", Role::Toolbar, "Files", theme)
            .child(
                Button::icon("files-up", IconName::ParentFolder, "Up", theme)
                    .variant(ButtonVariant::Quiet)
                    .enabled(ready && parent_remote(&self.cwd).is_some())
                    .shortcut(Some(self.chord(FilesKey::Parent)))
                    .on_click(cx.listener(|this, _event, window, cx| this.go_up(window, cx))),
            )
            .child(
                Button::icon("files-refresh", IconName::Refresh, "Refresh", theme)
                    .variant(ButtonVariant::Quiet)
                    .enabled(ready)
                    .on_click(cx.listener(|this, _event, _window, cx| this.refresh(cx))),
            )
            .child(self.path_bar.clone())
            .child(
                Button::icon_label("files-upload", IconName::Upload, "Upload Files…", theme)
                    .variant(ButtonVariant::Quiet)
                    .enabled(ready)
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.pick_upload(this.cwd.clone(), false, cx);
                    })),
            )
            .child(
                Button::icon_label(
                    "files-upload-folder",
                    IconName::Upload,
                    "Upload Folder…",
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .enabled(ready)
                .on_click(cx.listener(|this, _event, _window, cx| {
                    this.pick_upload(this.cwd.clone(), true, cx);
                })),
            )
            .child(
                Button::icon_label(
                    "files-new-folder",
                    IconName::FolderPlus,
                    "New Folder…",
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .enabled(ready)
                .on_click(cx.listener(|this, _event, _window, cx| {
                    this.ask_new_folder(this.cwd.clone(), cx);
                })),
            )
            .child(
                Button::icon("files-hidden", IconName::Eye, "Show Hidden Files", theme)
                    .variant(ButtonVariant::Quiet)
                    .toggled(self.show_hidden)
                    .shortcut(Some(self.chord(FilesKey::ToggleHidden)))
                    .on_click(cx.listener(|this, _event, _window, cx| this.toggle_hidden(cx))),
            );
        if active > 0 {
            let label = if active == 1 {
                "1 transfer".to_owned()
            } else {
                format!("{active} transfers")
            };
            bar = bar.child(
                Button::icon_label("files-transfers-chip", IconName::Busy, label, theme)
                    .variant(ButtonVariant::Capsule)
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.transfers_minimized = false;
                        cx.notify();
                    })),
            );
        }
        bar.into_any_element()
    }

    fn banner_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let failure = self.banner.as_ref()?;
        let theme = self.theme;
        let lost = matches!(self.state, FilesState::Failed(_));
        let reconnect = lost.then(|| {
            Button::new("files-reconnect", "Reconnect", theme)
                .variant(ButtonVariant::Primary)
                .on_click(cx.listener(|this, _event, window, cx| this.connect(window, cx)))
        });
        Some(
            surface(Surface::Banner, theme)
                .id("files-banner")
                .role(Role::Alert)
                .aria_label(failure.text())
                .flex()
                .flex_row()
                .items_center()
                .gap(px(f32::from(theme.spacing.space_2)))
                .px(px(f32::from(theme.spacing.space_3)))
                .py(px(f32::from(theme.spacing.space_1)))
                .child(div().flex_1().min_w_0().child(text(
                    TextRole::Danger,
                    theme,
                    failure.text(),
                )))
                .children(reconnect)
                .child(
                    Button::new("files-dismiss", "Dismiss", theme)
                        .variant(ButtonVariant::Quiet)
                        .on_click(cx.listener(|this, _event, _window, cx| this.dismiss_banner(cx))),
                )
                .into_any_element(),
        )
    }

    fn transfers_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.transfers.is_empty() {
            return None;
        }
        let theme = self.theme;
        let now = cx.background_executor().now();
        let active = self.active_transfers();
        let finished = self.transfers.len() - active;
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_2)))
            .child(div().flex_1().min_w_0().child(text(
                TextRole::Strong,
                theme,
                if self.transfers_minimized {
                    match active {
                        0 => "Transfers complete".to_owned(),
                        1 => "1 transfer in progress".to_owned(),
                        n => format!("{n} transfers in progress"),
                    }
                } else {
                    "Transfers".to_owned()
                },
            )))
            .child(
                Button::new("files-clear-completed", "Clear Completed", theme)
                    .variant(ButtonVariant::Quiet)
                    .enabled(finished > 0)
                    .on_click(cx.listener(|this, _event, _window, cx| this.clear_completed(cx))),
            )
            .child(
                Button::new(
                    "files-minimize-transfers",
                    if self.transfers_minimized {
                        "Show"
                    } else {
                        "Minimize"
                    },
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .on_click(cx.listener(|this, _event, _window, cx| this.toggle_transfers(cx))),
            );
        let mut panel = surface(Surface::Banner, theme)
            .id("files-transfers")
            .role(Role::Region)
            .aria_label("Transfers")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(f32::from(theme.spacing.space_1)))
            .px(px(f32::from(theme.spacing.space_3)))
            .py(px(f32::from(theme.spacing.space_2)))
            .child(header);
        if self.transfers_minimized {
            return Some(panel.into_any_element());
        }
        let rows = self
            .transfers
            .iter()
            .rev()
            .take(6)
            .map(|row| self.transfer_row(row, now, cx))
            .collect::<Vec<_>>();
        let (done, total) = self
            .transfers
            .iter()
            .fold((0u64, 0u64), |(done, total), row| {
                (done + row.done, total + row.total.unwrap_or(row.done))
            });
        let summary = format!(
            "{finished} of {} done \u{b7} {} of {}",
            self.transfers.len(),
            format_bytes(done),
            format_bytes(total)
        );
        #[allow(clippy::cast_precision_loss)]
        let overall = (active > 0 && total > 0).then(|| {
            ProgressBar::new(
                "files-transfers-overall",
                "All transfers",
                Some(done as f32 / total as f32),
                theme,
            )
        });
        panel =
            panel
                .children(rows)
                .children(overall)
                .child(text(TextRole::Caption, theme, summary));
        Some(panel.into_any_element())
    }

    fn transfer_row(&self, row: &TransferRow, now: Instant, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let id = row.id;
        let arrow = match row.direction {
            TransferDirection::Download => "Download",
            TransferDirection::Upload => "Upload",
        };
        let size = match row.total {
            Some(total) => format!("{} of {}", format_bytes(row.done), format_bytes(total)),
            None => format_bytes(row.done),
        };
        let speed = row
            .speed(now)
            .filter(|_| row.status == TransferStatus::Running)
            .map(|speed| format!("{}/s", format_bytes(speed)));
        let eta = row
            .eta_seconds(now)
            .map(|seconds| format!("{seconds} s left"));
        let detail = [Some(size), speed, eta, Some(row.status.label())]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        let tone = match &row.status {
            TransferStatus::Finished(TransferOutcome::Completed) => ProgressTone::Done,
            TransferStatus::Finished(
                TransferOutcome::Failed { .. } | TransferOutcome::Cancelled,
            ) => ProgressTone::Stopped,
            _ => ProgressTone::Active,
        };
        let action = if row.status.is_active() {
            Button::new(
                SharedString::from(format!("files-cancel-{}", id.0)),
                "Cancel",
                theme,
            )
            .variant(ButtonVariant::Quiet)
            .on_click(cx.listener(move |this, _event, _window, _cx| this.cancel_transfer(id)))
        } else {
            Button::new(
                SharedString::from(format!("files-remove-{}", id.0)),
                "Remove",
                theme,
            )
            .variant(ButtonVariant::Quiet)
            .on_click(cx.listener(move |this, _event, _window, cx| this.remove_transfer(id, cx)))
        };
        div()
            .id(SharedString::from(format!("files-transfer-{}", id.0)))
            .role(Role::Row)
            .aria_label(format!("{arrow} {}: {detail}", row.name))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_2)))
            .child(div().flex_none().w(px(220.)).min_w_0().child(text(
                TextRole::Body,
                theme,
                format!("{arrow}: {}", row.name),
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        ProgressBar::new(
                            SharedString::from(format!("files-progress-{}", id.0)),
                            format!("{} progress", row.name),
                            row.fraction(),
                            theme,
                        )
                        .tone(tone),
                    )
                    .child(text(TextRole::Caption, theme, detail)),
            )
            .child(action)
            .into_any_element()
    }

    fn body(&self) -> AnyElement {
        match &self.state {
            FilesState::Connecting => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(text(
                    TextRole::Caption,
                    self.theme,
                    format!("Opening files on {}…", self.host),
                ))
                .into_any_element(),
            FilesState::Ready | FilesState::Failed(_) => div()
                .flex_1()
                .min_h_0()
                .child(self.table.clone())
                .into_any_element(),
        }
    }
}

/// `2026-12-10 14:03` for seconds since the Unix epoch, in UTC.
fn format_modified(seconds: i64) -> String {
    let minutes = seconds.rem_euclid(86_400) / 60;
    format!(
        "{} {:02}:{:02}",
        format_date(seconds),
        minutes / 60,
        minutes % 60
    )
}

/// Whether a file is likely text, so it opens in the system's editor: a
/// known text extension, or a small file with none (the old
/// `sftpStartPaths.ts` `isTextFile`).
#[must_use]
pub fn is_text_file(name: &str, size: u64) -> bool {
    const TEXT: [&str; 30] = [
        "conf", "cfg", "txt", "log", "xml", "json", "yaml", "yml", "sh", "py", "rb", "pl", "js",
        "ts", "css", "html", "htm", "ini", "toml", "env", "csv", "md", "rst", "bat", "ps1",
        "rules", "service", "timer", "socket", "network",
    ];
    const EXTENSIONLESS_LIMIT: u64 = 64 * 1024;
    match name.rfind('.') {
        None | Some(0) => size <= EXTENSIONLESS_LIMIT,
        Some(dot) => {
            let extension = name[dot + 1..].to_lowercase();
            TEXT.contains(&extension.as_str()) || extension == "netdev"
        }
    }
}

/// `drwxr-xr-x` for an entry.
fn mode_string(entry: &FileEntry) -> String {
    let Some(mode) = entry.permissions else {
        return String::new();
    };
    let kind = if entry.symlink {
        'l'
    } else {
        match entry.kind {
            FileKind::Directory => 'd',
            FileKind::Symlink => 'l',
            FileKind::File | FileKind::Other => '-',
        }
    };
    format!("{kind}{}", permission_string(mode))
}

/// What the status line says when `row` ends.
fn announcement(row: &TransferRow, host: &str) -> String {
    let (done, to) = match row.direction {
        TransferDirection::Download => ("Downloaded", format!("from {host}")),
        TransferDirection::Upload => ("Uploaded", format!("to {host}")),
    };
    match &row.status {
        TransferStatus::Finished(TransferOutcome::Completed) => format!("{done} {} {to}", row.name),
        TransferStatus::Finished(TransferOutcome::Skipped) => format!("Skipped {}", row.name),
        TransferStatus::Finished(TransferOutcome::Cancelled) => {
            format!("Cancelled the transfer of {}", row.name)
        }
        TransferStatus::Finished(TransferOutcome::Failed { title, detail }) => {
            format!("{} failed: {title}: {detail}", row.name)
        }
        _ => String::new(),
    }
}

impl EventEmitter<FilesViewEvent> for FilesView {}

impl Focusable for FilesView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        if self.state == FilesState::Ready {
            self.table.read(cx).focus_handle(cx)
        } else {
            self.focus.clone()
        }
    }
}

impl Render for FilesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toolbar = self.toolbar(cx);
        let banner = self.banner_element(cx);
        let transfers = self.transfers_panel(cx);
        div()
            .id("files")
            .key_context("Files")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                if this.rename.is_some() || this.path_bar.read(cx).is_editing() {
                    cx.propagate();
                    return;
                }
                this.run_key(FilesKey::SelectAll, window, cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(toolbar)
            .children(banner)
            .child(self.body())
            .children(transfers)
            .child(self.context_menu.clone())
    }
}

/// The system chooser for an upload: local files, or local folders when
/// `folders`. Never both (the Linux portal chooser then takes folders only).
fn upload_prompt(folders: bool) -> PathPromptOptions {
    PathPromptOptions {
        files: !folders,
        directories: folders,
        multiple: true,
        prompt: Some("Upload".into()),
    }
}

#[cfg(test)]
mod upload_prompt_tests {
    use super::upload_prompt;

    #[test]
    fn an_upload_chooser_asks_for_files_or_folders_never_both() {
        let files = upload_prompt(false);
        assert!(files.files && !files.directories && files.multiple);
        let folders = upload_prompt(true);
        assert!(!folders.files && folders.directories && folders.multiple);
    }
}
