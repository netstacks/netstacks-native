//! The saved-session tree in the shell: what the sidebar's selection means,
//! its context menus, connecting from it, favourites, rename, drag and drop,
//! and the width of the sidebar (`docs/06` §10, `docs/00` §16.9).
//!
//! Every menu item is the shared action ([`context_items`]); nothing here
//! builds a menu entry of its own. Changes go through the catalogue source, off
//! the UI thread, and the tree is read again when they are done.

use gpui::{
    App, AppContext, ClipboardItem, Context, DragMoveEvent, KeyDownEvent, Pixels, Point,
    SharedString, Window,
};
use nsn_backend::ExportScope;
use nsn_core::{BackendIdentity, ConnectTarget, CredentialRef, TreeNode};

use super::{DialogKind, EditTarget, PaneDrop, ShellView, console_target_for};
use crate::catalog_tree::{MoveTo, RowRef, SortOrder, direct_label, folder_row, plan_move, recent};
use crate::dialogs::{DeleteDialog, DeleteTarget, ProfileDialog, SaveSessionDialog};
use crate::panes::Edge;
use crate::sessions_source::{SessionDraft, SourceReply};
use crate::settings::{Settings, Value, keys as setting_keys};
use crate::skin::{
    ChromeAction, DropTarget, SidebarDrag, SidebarEvent, TabConnectionState, context_items,
};
use crate::widgets::{ContextMenuItem, MenuPlacement};

/// The narrowest and widest the sidebar can be dragged.
const MIN_WIDTH: f32 = 200.;
const MAX_WIDTH: f32 = 520.;
/// How far an arrow key moves the resize handle.
const KEY_STEP: f32 = 16.;
/// How much of a pane's width or height, from each side, a dragged session
/// opens a split instead of a tab.
const EDGE_BAND: f32 = 0.25;

impl ShellView {
    // ----- what is selected ------------------------------------------------------

    /// The ids of the selected rows, in the order the tree shows them.
    pub(super) fn selected_ids(&self, cx: &App) -> Vec<String> {
        self.sessions.as_ref().map_or_else(Vec::new, |sessions| {
            sessions
                .sidebar
                .read(cx)
                .selection()
                .iter()
                .map(ToString::to_string)
                .collect()
        })
    }

    /// The folder an import goes into: the folder that is the only selection,
    /// else none, which is the root.
    pub(super) fn import_folder(&self, cx: &App) -> Option<String> {
        self.only_selected(cx)
            .and_then(|id| match RowRef::parse(&id) {
                Some(RowRef::Folder(folder)) => Some(folder.to_owned()),
                _ => None,
            })
    }

    /// The selected row, when it is the only one.
    pub(super) fn only_selected(&self, cx: &App) -> Option<String> {
        let mut ids = self.selected_ids(cx);
        (ids.len() == 1).then(|| ids.remove(0))
    }

    /// The saved session of the only selected row, when it is a session, a
    /// favourite or a recent connection that was saved.
    fn only_session(&self, cx: &App) -> Option<String> {
        let id = self.only_selected(cx)?;
        let data = self.catalog()?;
        RowRef::parse(&id)?.saved_session(data).map(str::to_owned)
    }

    /// Every saved session under `folder`, in tree order.
    fn sessions_under(&self, folder: &str) -> Vec<String> {
        let Some(data) = self.catalog() else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut open = vec![folder.to_owned()];
        // Bad data may loop folders into each other; each is read once.
        while let Some(current) = open.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            let mut sessions = data
                .snapshot
                .sessions
                .iter()
                .filter(|session| session.folder_id.as_deref() == Some(current.as_str()))
                .collect::<Vec<_>>();
            sessions
                .sort_by(|a, b| (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)));
            found.extend(sessions.into_iter().map(|session| session.id.clone()));
            let mut folders = data
                .snapshot
                .folders
                .iter()
                .filter(|child| child.parent_id.as_deref() == Some(current.as_str()))
                .collect::<Vec<_>>();
            folders.sort_by(|a, b| (b.position, &b.name).cmp(&(a.position, &a.name)));
            open.extend(folders.into_iter().map(|child| child.id.clone()));
        }
        found
    }

    /// The saved sessions the selection stands for: its sessions, favourites and
    /// saved recents, and the sessions inside its folders, each once.
    pub(super) fn selected_sessions(&self, cx: &App) -> Vec<String> {
        let Some(data) = self.catalog() else {
            return Vec::new();
        };
        let mut found: Vec<String> = Vec::new();
        for id in self.selected_ids(cx) {
            let sessions = match RowRef::parse(&id) {
                Some(RowRef::Folder(folder)) => self.sessions_under(folder),
                Some(row) => row
                    .saved_session(data)
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
                None => Vec::new(),
            };
            for session in sessions {
                if !found.contains(&session) {
                    found.push(session);
                }
            }
        }
        found
    }

    /// Whether a tab of saved session `id` is open and not ended.
    fn session_is_open(&self, id: &str) -> bool {
        self.tabs.iter().any(|tab| {
            matches!(&tab.target, ConnectTarget::Saved { id: open, .. } if open == id)
                && !matches!(
                    tab.state,
                    TabConnectionState::Closed | TabConnectionState::Failed
                )
        })
    }

    /// Whether the sidebar shows any folder.
    fn has_folders(&self) -> bool {
        self.catalog()
            .is_some_and(|data| !data.snapshot.folders.is_empty())
    }

    /// Whether the tree action `action` does something for the selection now,
    /// or `None` when it is not one of the tree's.
    pub(super) fn tree_action_works(&self, action: ChromeAction, cx: &App) -> Option<bool> {
        if let Some(works) = self.topology_action_works(action, cx) {
            return Some(works);
        }
        let single = self.only_selected(cx);
        let row = single.as_deref().and_then(RowRef::parse);
        let session = self.only_session(cx);
        // Open Console acts on a sidebar selection when one is named, and on
        // the active pane's session otherwise (the main `action_works` decides).
        if action == ChromeAction::OpenConsole {
            return session
                .as_deref()
                .and_then(|id| self.session(id))
                .map(|session| session.protocol != nsn_core::SessionProtocol::Console);
        }
        let works = match action {
            ChromeAction::ConnectSelected | ChromeAction::ConnectAll => {
                !self.selected_sessions(cx).is_empty()
            }
            ChromeAction::ConnectSession | ChromeAction::ConnectInNewTab => {
                session.is_some() || matches!(row, Some(RowRef::Recent(_)))
            }
            ChromeAction::ConnectInSplit => {
                (session.is_some() || matches!(row, Some(RowRef::Recent(_))))
                    && self
                        .active_group(cx)
                        .is_some_and(|group| group.layout.slots() < 3)
            }
            ChromeAction::DisconnectSession => session
                .as_deref()
                .is_some_and(|id| self.session_is_open(id)),
            ChromeAction::DuplicateSelection => {
                matches!(row, Some(RowRef::Session(_) | RowRef::Favorite(_)))
                    || matches!(row, Some(RowRef::Profile(id)) if self
                        .profile(id)
                        .is_some_and(|profile| profile.kind != nsn_core::CredentialKind::Certificate))
            }
            ChromeAction::AddFavorite => session
                .as_deref()
                .and_then(|id| self.session(id))
                .is_some_and(|session| !session.favorite),
            ChromeAction::RemoveFavorite => session
                .as_deref()
                .and_then(|id| self.session(id))
                .is_some_and(|session| session.favorite),
            ChromeAction::CopyHost => session
                .as_deref()
                .and_then(|id| self.session(id))
                .is_some_and(|session| {
                    session.host.as_deref().is_some_and(|host| !host.is_empty())
                }),
            ChromeAction::NewSessionInFolder | ChromeAction::NewSubfolder => {
                matches!(row, Some(RowRef::Folder(_)))
            }
            ChromeAction::RenameSelection => matches!(
                row,
                Some(RowRef::Session(_) | RowRef::Favorite(_) | RowRef::Folder(_))
            ),
            ChromeAction::ExpandAll | ChromeAction::CollapseAll => self.has_folders(),
            ChromeAction::SaveRecent => matches!(row, Some(RowRef::Recent(key)) if self
                .catalog()
                .and_then(|data| recent(data, key))
                .is_some_and(|found| found.saved_session_id.is_none())),
            ChromeAction::RemoveRecent => matches!(row, Some(RowRef::Recent(_))),
            ChromeAction::ExportSession => {
                matches!(row, Some(RowRef::Session(_) | RowRef::Favorite(_)))
            }
            ChromeAction::ExportFolder => matches!(row, Some(RowRef::Folder(_))),
            ChromeAction::ExportSessionsJson
            | ChromeAction::ExportSessionsCsv
            | ChromeAction::ImportSessions
            | ChromeAction::ImportSecureCrt
            | ChromeAction::ImportPutty
            | ChromeAction::ImportPuttyFolder
            | ChromeAction::ImportOpenSshConfig
            | ChromeAction::DownloadCsvTemplate
            | ChromeAction::SortSessions
            | ChromeAction::RefreshSessions => true,
            ChromeAction::OpenSessionFiles => session
                .as_deref()
                .is_some_and(|id| self.session_has_files(id)),
            ChromeAction::EditSelection => self.selection_is_editable(cx),
            ChromeAction::DeleteSelection => self.selected_ids(cx).iter().any(|id| {
                matches!(
                    RowRef::parse(id),
                    Some(
                        RowRef::Session(_)
                            | RowRef::Favorite(_)
                            | RowRef::Folder(_)
                            | RowRef::Profile(_)
                    )
                )
            }),
            _ => return None,
        };
        Some(works)
    }

    // ----- the sidebar's events --------------------------------------------------

    pub(super) fn on_sidebar_event(
        &mut self,
        event: &SidebarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.topology_event(event, window, cx) {
            return;
        }
        match event {
            SidebarEvent::SelectionChanged => {
                self.refresh_actions(window, cx);
                cx.notify();
            }
            SidebarEvent::Expanded { id, expanded } => {
                if let Some(sessions) = &mut self.sessions {
                    if *expanded {
                        sessions.expanded.insert(id.clone());
                    } else {
                        sessions.expanded.remove(id);
                    }
                }
            }
            SidebarEvent::Activated(id) => self.activate_row(id, window, cx),
            SidebarEvent::DeleteRequested(_) => self.delete_selection(window, cx),
            SidebarEvent::ContextMenu { id, position } => {
                self.open_sidebar_menu(id.as_deref(), *position, window, cx);
            }
            SidebarEvent::Chrome(action) => self.perform(*action, window, cx),
            SidebarEvent::RowButton { id, button } => self.row_button(id, *button, window, cx),
            SidebarEvent::Renamed { id, name } => self.rename_row(id, name, window, cx),
            SidebarEvent::Moved { ids, target } => self.move_rows(ids, target, window, cx),
        }
    }

    /// Enter or a double-click on a row that has no children.
    fn activate_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match RowRef::parse(id) {
            Some(RowRef::Profile(_)) => self.open_profile_dialog(true, window, cx),
            Some(RowRef::Folder(_)) | None => {}
            Some(row) => self.connect_row(row, true, window, cx),
        }
    }

    /// A hover button of a row: it acts on that row, not on the selection.
    fn row_button(
        &mut self,
        id: &str,
        button: crate::skin::RowButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = RowRef::parse(id) else {
            return;
        };
        match button {
            crate::skin::RowButton::Connect => self.connect_row(row, false, window, cx),
            crate::skin::RowButton::Favorite => {
                let Some(session) = self
                    .catalog()
                    .and_then(|data| row.saved_session(data))
                    .map(str::to_owned)
                else {
                    return;
                };
                let starred = self.session(&session).is_some_and(|found| found.favorite);
                self.set_favorite(&session, !starred, window, cx);
            }
            crate::skin::RowButton::Remove => {
                if let RowRef::Recent(key) = row {
                    self.remove_recent(key, window, cx);
                }
            }
        }
    }

    // ----- connecting -------------------------------------------------------------

    /// Open the connection a row stands for. `reuse` takes over an ended tab of
    /// the same session instead of opening another.
    fn connect_row(
        &mut self,
        row: RowRef<'_>,
        reuse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self
            .catalog()
            .and_then(|data| row.saved_session(data))
            .map(str::to_owned);
        if let Some(id) = saved {
            self.connect_saved(&id, reuse, window, cx);
        } else if let RowRef::Recent(key) = row
            && let Some(found) = self.catalog().and_then(|data| recent(data, key)).cloned()
        {
            let target = ConnectTarget::Ssh {
                backend: BackendIdentity::Local,
                host: found.host.clone(),
                port: found.port,
                user: found.user.clone(),
                credential: found.credential_profile_id.clone().map(CredentialRef::from),
            };
            self.open_target(target, found.host, window, cx);
            self.focus_active_terminal_unchecked(window, cx);
        }
    }

    /// Open saved session `id`. With `reuse`, a tab of it that has ended opens
    /// again instead. A console session opens as a console tab.
    fn connect_saved(
        &mut self,
        id: &str,
        reuse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session(id).cloned() else {
            return;
        };
        if session.protocol == nsn_core::SessionProtocol::Console
            && let Some(target) = console_target_for(&session)
        {
            self.open_console_tab(target, &session.name, window, cx);
            return;
        }
        let ended = self
            .tabs
            .iter()
            .find(|tab| {
                matches!(&tab.target, ConnectTarget::Saved { id: open, .. } if open == id)
                    && matches!(
                        tab.state,
                        TabConnectionState::Closed | TabConnectionState::Failed
                    )
            })
            .map(|tab| tab.id)
            .filter(|_| reuse);
        if let Some(pane) = ended
            && let Some(group) = self
                .group_index_of_pane(pane)
                .map(|index| self.groups[index].id)
        {
            self.tab_strip
                .update(cx, |strip, strip_cx| strip.select(group, strip_cx));
            self.reconnect(pane, window, cx);
        } else {
            let target = ConnectTarget::Saved {
                backend: BackendIdentity::Local,
                id: id.to_owned(),
            };
            self.open_target(target, session.name.clone(), window, cx);
        }
        self.focus_active_terminal_unchecked(window, cx);
    }

    /// Open every session of the selection in a tab of its own, then clear the
    /// selection.
    fn connect_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sessions = self.selected_sessions(cx);
        if sessions.is_empty() {
            return;
        }
        for id in &sessions {
            self.connect_saved(id, false, window, cx);
        }
        if let Some(sidebar) = self.sidebar() {
            sidebar.update(cx, |sidebar, sidebar_cx| {
                sidebar.clear_selection(sidebar_cx);
            });
        }
        self.refresh_actions(window, cx);
    }

    /// Open the selected session in a split of the open tab, or in a tab when
    /// the split has no room.
    fn connect_in_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.tab_strip.read(cx).active_id();
        let Some(row) = self.only_selected(cx) else {
            return;
        };
        let Some(row) = RowRef::parse(&row) else {
            return;
        };
        self.connect_row(row, false, window, cx);
        let Some(opened) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        if let Some(previous) = previous.filter(|previous| *previous != opened) {
            self.tab_strip
                .update(cx, |strip, strip_cx| strip.select(previous, strip_cx));
            if self.can_add_to_split(opened, cx) {
                self.add_tab_to_split(opened, window, cx);
            } else {
                self.tab_strip
                    .update(cx, |strip, strip_cx| strip.select(opened, strip_cx));
            }
        }
        self.focus_active_terminal_unchecked(window, cx);
    }

    /// Close the tabs of the selected session.
    fn disconnect_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.only_session(cx) else {
            return;
        };
        let mut groups = self
            .tabs
            .iter()
            .filter(
                |tab| matches!(&tab.target, ConnectTarget::Saved { id: open, .. } if *open == id),
            )
            .filter_map(|tab| self.group_index_of_pane(tab.id))
            .map(|index| self.groups[index].id)
            .collect::<Vec<_>>();
        groups.dedup();
        for group in groups {
            self.tab_strip
                .update(cx, |strip, strip_cx| strip.close(group, strip_cx));
        }
    }

    // ----- changing the catalogue -------------------------------------------------

    /// Wait for `reply`, say why when it failed, and read the catalogue again.
    fn then_reload(reply: SourceReply<()>, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                match outcome {
                    Ok(Ok(())) => {}
                    Ok(Err(failure)) => shell.note = Some(SharedString::from(failure.text)),
                    Err(_) => {
                        shell.note = Some(SharedString::new_static("The catalogue did not answer"));
                    }
                }
                shell.reload_sessions(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_favorite(
        &mut self,
        id: &str,
        favorite: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sessions) = &self.sessions {
            let reply = sessions.source.set_favorite(id, favorite);
            Self::then_reload(reply, window, cx);
        }
    }

    fn remove_recent(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sessions) = &self.sessions {
            let reply = sessions.source.remove_recent(key);
            Self::then_reload(reply, window, cx);
        }
    }

    fn duplicate_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.only_selected(cx) else {
            return;
        };
        match RowRef::parse(&id) {
            Some(RowRef::Session(session) | RowRef::Favorite(session)) => {
                if let Some(sessions) = &self.sessions {
                    let reply = sessions.source.duplicate_session(session);
                    Self::then_reload(reply, window, cx);
                }
            }
            Some(RowRef::Profile(profile)) => self.open_profile_copy(profile, window, cx),
            _ => {}
        }
    }

    fn open_profile_copy(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let (Some(profile), Some(sessions)) = (self.profile(id).cloned(), &self.sessions) else {
            return;
        };
        let settings = self.current.clone();
        let catalog = sessions.data.clone();
        let (source, theme) = (std::rc::Rc::clone(&sessions.source), self.theme);
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            ProfileDialog::duplicate(
                &profile, &catalog, &settings, source, theme, window, dialog_cx,
            )
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Profile(dialog), subscription, window, cx);
    }

    fn copy_host(&mut self, cx: &mut Context<Self>) {
        let host = self
            .only_session(cx)
            .and_then(|id| self.session(&id).and_then(|session| session.host.clone()));
        if let Some(host) = host {
            cx.write_to_clipboard(ClipboardItem::new_string(host));
        }
    }

    fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(sidebar), Some(id)) = (self.sidebar(), self.only_selected(cx)) else {
            return;
        };
        sidebar.update(cx, |sidebar, sidebar_cx| {
            sidebar.begin_rename(&id, window, sidebar_cx);
        });
    }

    fn rename_row(&mut self, id: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let node = match RowRef::parse(id) {
            Some(RowRef::Session(session) | RowRef::Favorite(session)) => {
                TreeNode::Session(session.to_owned())
            }
            Some(RowRef::Folder(folder)) => TreeNode::Folder(folder.to_owned()),
            _ => return,
        };
        if let Some(sessions) = &self.sessions {
            let reply = sessions.source.rename(node, name);
            Self::then_reload(reply, window, cx);
        }
    }

    fn save_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_dialog(cx) {
            return;
        }
        let Some(id) = self.only_selected(cx) else {
            return;
        };
        let Some(RowRef::Recent(key)) = RowRef::parse(&id) else {
            return;
        };
        let (Some(found), Some(sessions)) = (
            self.catalog().and_then(|data| recent(data, key)).cloned(),
            &self.sessions,
        ) else {
            return;
        };
        let draft = SessionDraft::inheriting(
            found.host.clone(),
            Some(found.port),
            found.credential_profile_id.clone(),
        );
        let (source, theme) = (std::rc::Rc::clone(&sessions.source), self.theme);
        let suggested = direct_label(&found);
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            SaveSessionDialog::new(draft, &suggested, None, source, theme, window, dialog_cx)
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::SaveSession(dialog), subscription, window, cx);
    }

    /// Ask for a name for a connection typed into Quick connect, save it as a
    /// session, then open it.
    pub(super) fn save_and_connect(
        &mut self,
        target: &ConnectTarget,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ConnectTarget::Ssh {
            host,
            port,
            user,
            credential,
            ..
        } = target
        else {
            return;
        };
        let Some(sessions) = &self.sessions else {
            return;
        };
        let draft = SessionDraft::inheriting(
            host.clone(),
            Some(*port),
            credential
                .as_ref()
                .map(|credential| credential.as_str().to_owned()),
        );
        let suggested = user
            .as_ref()
            .map_or_else(|| host.clone(), |user| format!("{user}@{host}"));
        let (source, theme) = (std::rc::Rc::clone(&sessions.source), self.theme);
        let then = Some((target.clone(), title.to_owned()));
        let opener = self.dialog_opener(window, cx);
        let dialog = cx.new(|dialog_cx| {
            SaveSessionDialog::new(draft, &suggested, then, source, theme, window, dialog_cx)
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::SaveSession(dialog), subscription, window, cx);
    }

    // ----- delete -----------------------------------------------------------------

    /// Confirm deleting everything the selection stands for.
    pub(super) fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.perform_topology_selection(ChromeAction::DeleteSelection, window, cx) {
            return;
        }
        if !self.can_open_dialog(cx) {
            return;
        }
        let mut targets: Vec<DeleteTarget> = Vec::new();
        for id in self.selected_ids(cx) {
            let target = match RowRef::parse(&id) {
                Some(RowRef::Session(session) | RowRef::Favorite(session)) => {
                    self.session(session).map(|found| DeleteTarget::Session {
                        id: found.id.clone(),
                        name: found.name.clone(),
                    })
                }
                Some(RowRef::Folder(folder)) => {
                    self.folder(folder).map(|found| DeleteTarget::Folder {
                        id: found.id.clone(),
                        name: found.name.clone(),
                    })
                }
                Some(RowRef::Profile(profile)) => {
                    self.profile(profile).map(|found| DeleteTarget::Profile {
                        id: found.id.clone(),
                        name: found.name.clone(),
                    })
                }
                Some(RowRef::Recent(_)) | None => None,
            };
            if let Some(target) = target
                && !targets.contains(&target)
            {
                targets.push(target);
            }
        }
        let Some(sessions) = &self.sessions else {
            return;
        };
        if targets.is_empty() {
            return;
        }
        let (source, theme) = (std::rc::Rc::clone(&sessions.source), self.theme);
        let opener = self.dialog_opener(window, cx);
        let dialog =
            cx.new(|dialog_cx| DeleteDialog::new(targets, source, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(DialogKind::Delete(dialog), subscription, window, cx);
    }

    // ----- expand, sort, refresh -----------------------------------------------------

    fn expand_all(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if let Some(sidebar) = self.sidebar() {
            sidebar.update(cx, |sidebar, sidebar_cx| {
                sidebar.set_all_expanded(expanded, sidebar_cx);
            });
        }
    }

    /// Change how the sessions are ordered, and remember it.
    fn cycle_sort(&mut self, cx: &mut Context<Self>) {
        self.sidebar_sort = self.sidebar_sort.next();
        self.rebuild_sidebar(cx);
        // The order holds for this window whether or not it can be stored.
        self.store_setting(
            setting_keys::SIDEBAR_SORT,
            &Value::Text(self.sidebar_sort.as_str().to_owned()),
            cx,
        );
        self.note = Some(SharedString::from(format!(
            "Sessions sorted by {}",
            self.sidebar_sort.describe()
        )));
        cx.notify();
    }

    /// Follow the sidebar's settings: its width and how it sorts.
    pub(super) fn apply_sidebar_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        let stored = settings.number(setting_keys::SIDEBAR_WIDTH);
        self.sidebar_width = if stored == 0 {
            f32::from(self.theme.size.sidebar)
        } else {
            #[allow(clippy::cast_precision_loss)]
            let width = stored as f32;
            width.clamp(MIN_WIDTH, MAX_WIDTH)
        };
        let sort = SortOrder::parse(&settings.text(setting_keys::SIDEBAR_SORT));
        if sort != self.sidebar_sort {
            self.sidebar_sort = sort;
            self.rebuild_sidebar(cx);
        }
    }

    /// Store the setting `key`, off the UI thread, through the settings model.
    fn store_setting(&self, key: &str, value: &Value, cx: &mut Context<Self>) {
        if let Some((model, _)) = &self.settings {
            model.update(cx, |model, model_cx| {
                // A value the declaration refuses is a bug of ours; the window
                // keeps what it shows.
                let _ = model.set(key, value, model_cx);
            });
        }
    }

    /// Draw the sidebar's rows again from the catalogue as loaded.
    pub(super) fn rebuild_sidebar(&mut self, cx: &mut Context<Self>) {
        let sort = self.sidebar_sort;
        let Some(sessions) = &self.sessions else {
            return;
        };
        let mut rows =
            crate::catalog_tree::build_sections(&sessions.data, &sessions.expanded, sort);
        // The local shell opens from the sessions heading, where the sessions are.
        if self.actions.contains(ChromeAction::NewTab)
            && let Some(section) = rows
                .iter_mut()
                .find(|section| section.id == crate::catalog_tree::SESSIONS)
        {
            section.tools.insert(
                0,
                crate::skin::SectionTool {
                    action: ChromeAction::NewTab,
                    icon: crate::widgets::IconName::Terminal,
                    on: false,
                },
            );
        }
        rows.extend(self.topologies_section());
        sessions.sidebar.update(cx, |sidebar, sidebar_cx| {
            sidebar.set_reorder(sort == SortOrder::Manual, sidebar_cx);
            sidebar.set_sections(rows, sidebar_cx);
        });
    }

    // ----- the context menu --------------------------------------------------------

    /// The sections of the menu for the selected rows.
    fn tree_menu(&self, rows: &[String]) -> Vec<Vec<ChromeAction>> {
        use ChromeAction as A;
        match rows {
            [] => vec![
                vec![A::NewSession, A::NewFolder, A::QuickConnect],
                vec![A::ImportSessions],
                vec![A::ExpandAll, A::CollapseAll],
            ],
            [only] => match RowRef::parse(only) {
                Some(RowRef::Session(id)) => {
                    let starred = self.session(id).is_some_and(|session| session.favorite);
                    let mut open = vec![
                        A::ConnectSession,
                        A::ConnectInNewTab,
                        A::ConnectInSplit,
                        A::OpenConsole,
                    ];
                    if self.session_is_open(id) {
                        open.push(A::DisconnectSession);
                    }
                    open.push(A::OpenSessionFiles);
                    vec![
                        open,
                        vec![
                            A::EditSelection,
                            A::DuplicateSelection,
                            if starred {
                                A::RemoveFavorite
                            } else {
                                A::AddFavorite
                            },
                            A::CopyHost,
                        ],
                        vec![A::ExportSession],
                        vec![A::DeleteSelection],
                    ]
                }
                Some(RowRef::Favorite(_)) => vec![vec![A::ConnectSession], vec![A::RemoveFavorite]],
                Some(RowRef::Recent(key)) => {
                    let saved = self
                        .catalog()
                        .and_then(|data| recent(data, key))
                        .is_some_and(|found| found.saved_session_id.is_some());
                    let mut first = vec![A::ConnectSession];
                    if !saved {
                        first.push(A::SaveRecent);
                    }
                    vec![first, vec![A::RemoveRecent]]
                }
                Some(RowRef::Folder(_)) => vec![
                    vec![
                        A::ConnectAll,
                        A::BroadcastCommand,
                        A::NewSessionInFolder,
                        A::NewSubfolder,
                    ],
                    vec![A::RenameSelection, A::ExpandAll, A::CollapseAll],
                    vec![A::ExportFolder, A::ImportSessions],
                    vec![A::DeleteSelection],
                ],
                Some(RowRef::Profile(_)) => vec![
                    vec![A::EditSelection, A::DuplicateSelection],
                    vec![A::DeleteSelection],
                ],
                None => Vec::new(),
            },
            _ => vec![
                vec![A::ConnectAll, A::BroadcastCommand],
                vec![A::DeleteSelection],
            ],
        }
    }

    /// Open the menu of the row `id`, or of the empty area. A right-click on a
    /// row outside the selection selects that row first.
    fn open_sidebar_menu(
        &mut self,
        id: Option<&str>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sidebar) = self.sidebar() else {
            return;
        };
        sidebar.update(cx, |sidebar, sidebar_cx| match id {
            Some(id) if sidebar.selection().iter().any(|row| row.as_str() == id) => {}
            Some(id) => sidebar.select(id, sidebar_cx),
            None => sidebar.clear_selection(sidebar_cx),
        });
        let rows = self.selected_ids(cx);
        if self.open_topology_menu(&rows, position, window, cx) {
            return;
        }
        let sections = self.tree_menu(&rows);
        let count = if rows.len() > 1 {
            self.selected_sessions(cx).len().max(rows.len())
        } else {
            rows.len()
        };
        let state = self
            .action_state(EditTarget::Nothing, window, cx)
            .with_selection(count);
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
        if items.is_empty() {
            return;
        }
        self.context_target = Some(EditTarget::Nothing);
        self.context_menu.update(cx, |menu, menu_cx| {
            menu.open(
                "Sessions",
                items,
                MenuPlacement::Pointer(position),
                window,
                menu_cx,
            );
        });
        self.refresh_actions(window, cx);
    }

    /// Run the tree action `action`.
    pub(super) fn perform_tree(
        &mut self,
        action: ChromeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ChromeAction::ConnectSelected | ChromeAction::ConnectAll => {
                self.connect_selected(window, cx);
            }
            ChromeAction::ConnectSession | ChromeAction::ConnectInNewTab => {
                if let Some(row) = self.only_selected(cx)
                    && let Some(row) = RowRef::parse(&row)
                {
                    self.connect_row(row, action == ChromeAction::ConnectSession, window, cx);
                }
            }
            ChromeAction::ConnectInSplit => self.connect_in_split(window, cx),
            ChromeAction::OpenConsole => {
                if let Some(id) = self.only_session(cx)
                    && let Some(session) = self.session(&id).cloned()
                {
                    self.open_console_for_session(&session, window, cx);
                }
            }
            ChromeAction::DisconnectSession => self.disconnect_selected(cx),
            ChromeAction::DuplicateSelection => self.duplicate_selected(window, cx),
            ChromeAction::AddFavorite | ChromeAction::RemoveFavorite => {
                if let Some(id) = self.only_session(cx) {
                    self.set_favorite(&id, action == ChromeAction::AddFavorite, window, cx);
                }
            }
            ChromeAction::CopyHost => self.copy_host(cx),
            ChromeAction::NewSessionInFolder => self.open_session_dialog(false, window, cx),
            ChromeAction::NewSubfolder => self.open_folder_dialog(false, window, cx),
            ChromeAction::RenameSelection => self.rename_selected(window, cx),
            ChromeAction::ExpandAll => self.expand_all(true, cx),
            ChromeAction::CollapseAll => self.expand_all(false, cx),
            ChromeAction::SaveRecent => self.save_recent(window, cx),
            ChromeAction::RemoveRecent => {
                if let Some(id) = self.only_selected(cx)
                    && let Some(RowRef::Recent(key)) = RowRef::parse(&id)
                {
                    let key = key.to_owned();
                    self.remove_recent(&key, window, cx);
                }
            }
            ChromeAction::SortSessions => self.cycle_sort(cx),
            ChromeAction::RefreshSessions => self.reload_sessions(window, cx),
            ChromeAction::OpenSessionFiles => {
                if let Some(id) = self.only_session(cx) {
                    self.open_session_files(&id, window, cx);
                }
            }
            ChromeAction::ExportSessionsJson => {
                self.choose_export(
                    ExportScope::All,
                    super::session_files::JSON_NAME,
                    window,
                    cx,
                );
            }
            ChromeAction::ExportSessionsCsv => {
                self.choose_export(ExportScope::All, super::session_files::CSV_NAME, window, cx);
            }
            ChromeAction::ImportSecureCrt
            | ChromeAction::ImportPutty
            | ChromeAction::ImportPuttyFolder
            | ChromeAction::ImportOpenSshConfig => self.perform_foreign_import(action, window, cx),
            ChromeAction::DownloadCsvTemplate => self.choose_template(window, cx),
            ChromeAction::ImportSessions => {
                let into = self.import_folder(cx);
                self.choose_import(into, window, cx);
            }
            ChromeAction::ExportSession => {
                if let Some(id) = self.only_session(cx) {
                    let name = self.session(&id).map_or_else(
                        || super::session_files::JSON_NAME.to_owned(),
                        |session| format!("{}.json", file_stem(&session.name)),
                    );
                    self.choose_export(ExportScope::Session(id), &name, window, cx);
                }
            }
            ChromeAction::ExportFolder => {
                if let Some(id) = self.only_selected(cx)
                    && let Some(RowRef::Folder(folder)) = RowRef::parse(&id)
                {
                    let folder = folder.to_owned();
                    let name = self
                        .catalog()
                        .and_then(|data| {
                            data.snapshot
                                .folders
                                .iter()
                                .find(|known| known.id == folder)
                        })
                        .map_or_else(
                            || super::session_files::JSON_NAME.to_owned(),
                            |known| format!("{}.json", file_stem(&known.name)),
                        );
                    self.choose_export(ExportScope::Folder(folder), &name, window, cx);
                }
            }
            _ => {}
        }
    }

    // ----- moving rows --------------------------------------------------------------

    /// Rows were dropped on `target`: place them, and open the folder they went into.
    fn move_rows(
        &mut self,
        ids: &[String],
        target: &DropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let node_of = |id: &str| match RowRef::parse(id) {
            Some(RowRef::Session(session)) => Some(TreeNode::Session(session.to_owned())),
            Some(RowRef::Folder(folder)) => Some(TreeNode::Folder(folder.to_owned())),
            _ => None,
        };
        let nodes = ids.iter().filter_map(|id| node_of(id)).collect::<Vec<_>>();
        let to = match target {
            DropTarget::Root => Some(MoveTo::End(None)),
            DropTarget::Into(folder) => match RowRef::parse(folder) {
                Some(RowRef::Folder(folder)) => Some(MoveTo::End(Some(folder.to_owned()))),
                _ => None,
            },
            DropTarget::Before(row) => node_of(row).map(MoveTo::Before),
            DropTarget::After(row) => node_of(row).map(MoveTo::After),
        };
        let (Some(to), Some(sessions)) = (to, &mut self.sessions) else {
            return;
        };
        if let MoveTo::End(Some(folder)) = &to {
            sessions.expanded.insert(folder_row(folder));
        }
        let placements = plan_move(&sessions.data, &nodes, &to);
        if placements.is_empty() {
            return;
        }
        let reply = sessions.source.arrange(placements);
        Self::then_reload(reply, window, cx);
    }

    // ----- dragging sessions onto the terminal area ------------------------------------

    /// The saved sessions a drag from the sidebar carries.
    fn dragged_sessions(&self, drag: &SidebarDrag) -> Vec<String> {
        let Some(data) = self.catalog() else {
            return Vec::new();
        };
        drag.ids
            .iter()
            .filter_map(|id| RowRef::parse(id))
            .filter(|row| !matches!(row, RowRef::Folder(_)))
            .filter_map(|row| row.saved_session(data).map(str::to_owned))
            .collect()
    }

    /// What dropping the sidebar drag over the pane `pane` at `position` does:
    /// near an edge, open the one session in a split there; elsewhere open each
    /// session in a tab.
    pub(super) fn session_drop_at(
        &self,
        drag: &SidebarDrag,
        pane: u64,
        bounds: gpui::Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &App,
    ) -> Option<PaneDrop> {
        if !bounds.contains(&position) || self.dragged_sessions(drag).is_empty() {
            return None;
        }
        let group = self.active_group(cx)?;
        let slot = group.panes.iter().position(|id| *id == pane)?;
        let across = (position.x - bounds.left()) / bounds.size.width;
        let down = (position.y - bounds.top()) / bounds.size.height;
        let sides = [
            (across, Edge::Left),
            (1. - across, Edge::Right),
            (down, Edge::Top),
            (1. - down, Edge::Bottom),
        ];
        let single = self.dragged_sessions(drag).len() == 1;
        let edge = sides
            .into_iter()
            .filter(|(distance, _)| *distance < EDGE_BAND)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, edge)| edge)
            .filter(|edge| single && group.layout.insert(slot, *edge).is_some());
        Some(
            edge.map_or(PaneDrop::Open { slot }, |edge| PaneDrop::Split {
                slot,
                edge,
            }),
        )
    }

    /// Open the dragged sessions where the drop indicator showed.
    pub(super) fn drop_sessions(
        &mut self,
        drag: &SidebarDrag,
        drop: PaneDrop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sessions = self.dragged_sessions(drag);
        let previous = self.tab_strip.read(cx).active_id();
        for id in &sessions {
            self.connect_saved(id, false, window, cx);
        }
        let Some(opened) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        if let (PaneDrop::Split { slot, edge }, Some(previous)) = (drop, previous)
            && previous != opened
        {
            self.tab_strip
                .update(cx, |strip, strip_cx| strip.select(previous, strip_cx));
            if self.can_add_to_split(opened, cx) {
                self.drop_tab(opened, slot, edge, window, cx);
            } else {
                self.tab_strip
                    .update(cx, |strip, strip_cx| strip.select(opened, strip_cx));
            }
        }
        self.focus_active_terminal_unchecked(window, cx);
    }

    /// The drag of a session over a pane: show the drop indicator.
    pub(super) fn on_session_drag_over(
        &mut self,
        pane: u64,
        event: &DragMoveEvent<SidebarDrag>,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx).clone();
        let drop = self.session_drop_at(&drag, pane, event.bounds, event.event.position, cx);
        self.set_pane_drop(pane, drop, cx);
    }

    // ----- the sidebar's width -------------------------------------------------------------

    /// How wide the sidebar is.
    pub(super) fn sidebar_px(&self) -> f32 {
        self.sidebar_width
    }

    /// Make the sidebar `width` wide, within its limits.
    pub(super) fn set_sidebar_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let width = width
            .clamp(MIN_WIDTH, MAX_WIDTH)
            .min(f32::from(self.viewport.width) / 2.);
        if (width - self.sidebar_width).abs() > f32::EPSILON {
            self.sidebar_width = width;
            cx.notify();
        }
    }

    /// Remember the width, off the UI thread.
    pub(super) fn save_sidebar_width(&self, cx: &mut Context<Self>) {
        #[allow(clippy::cast_possible_truncation)]
        let width = self.sidebar_width.round() as i64;
        self.store_setting(setting_keys::SIDEBAR_WIDTH, &Value::Int(width), cx);
    }

    /// An arrow key on the resize handle moves the edge a step.
    pub(super) fn on_resize_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let step = match event.keystroke.key.as_str() {
            "left" => -KEY_STEP,
            "right" => KEY_STEP,
            _ => return,
        };
        cx.stop_propagation();
        self.set_sidebar_width(self.sidebar_width + step, cx);
        self.save_sidebar_width(cx);
    }
}

/// `name` as a file name stem: path separators and the characters Windows
/// refuses become `-`, and a blank name becomes `session`.
fn file_stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            other if other.is_control() => '-',
            other => other,
        })
        .collect();
    if stem.is_empty() {
        "session".to_owned()
    } else {
        stem
    }
}
