//! The Files tabs of a window (`docs/11` M2-T10): one SFTP browser per SSH
//! session, in the strip beside the terminal tabs, and the drop of local
//! files on an SSH terminal.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Subscription,
    WeakEntity, Window, prelude::*, px,
};
use nsn_core::{BackendIdentity, ConnectTarget};
use nsn_term::CliFlavour;

use super::details::Endpoint;
use super::{ActiveDialog, DialogKind, PendingPrompt, PromptKind, ShellView};
use crate::dialogs::{FilesDialog, FilesQuestion};
use crate::files_source::{FilesPrompt, FilesSource};
use crate::skin::{ChromeAction, TabConnectionState, TabData};
use crate::views::{FilesState, FilesView, FilesViewEvent};
use crate::widgets::{Button, ButtonVariant, IconName};

/// One Files tab: the strip's id for it, the session it browses and its view.
pub(super) struct FilesTab {
    pub(super) id: u64,
    /// Which session it browses ([`ShellView::files_key`]).
    key: String,
    pub(super) view: Entity<FilesView>,
    _subscription: Subscription,
}

/// Local files dropped on an SSH terminal, waiting for the confirmation.
pub(super) struct FilesDrop {
    target: ConnectTarget,
    name: String,
    /// The remote folder, or `None` for where the connection opens.
    folder: Option<String>,
    paths: Vec<PathBuf>,
}

impl ShellView {
    /// Give the window SFTP: the Files tabs, Open File Browser and the
    /// status line's SFTP button.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// serves SFTP, and build the action set with
    /// [`ActionSet::with_files`](crate::skin::ActionSet::with_files).
    pub fn set_files_source(&mut self, source: Rc<dyn FilesSource>, cx: &mut Context<Self>) {
        self.files = Some(source);
        cx.notify();
    }

    /// The browser of the selected tab, when it is a Files tab.
    #[must_use]
    pub fn active_files_view(&self, cx: &App) -> Option<Entity<FilesView>> {
        self.active_files_tab(cx).map(|tab| tab.view.clone())
    }

    /// Every Files tab's browser, in the order they opened.
    #[must_use]
    pub fn files_views(&self) -> Vec<Entity<FilesView>> {
        self.files_tabs.iter().map(|tab| tab.view.clone()).collect()
    }

    /// The open Files dialog, for tests and tools.
    #[must_use]
    pub fn files_dialog(&self) -> Option<Entity<FilesDialog>> {
        match self.dialog.as_ref().map(|active| &active.kind) {
            Some(DialogKind::Files(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    pub(super) fn active_files_tab(&self, cx: &App) -> Option<&FilesTab> {
        let active = self.tab_strip.read(cx).active_id()?;
        self.files_tabs.iter().find(|tab| tab.id == active)
    }

    pub(super) fn is_files_tab(&self, id: u64) -> bool {
        self.files_tabs.iter().any(|tab| tab.id == id)
    }

    /// Which session a target browses, when it is an SSH one: one Files tab
    /// per saved session, or per user, host and port of an ad-hoc target.
    fn files_key(&self, target: &ConnectTarget) -> Option<String> {
        match (target, self.endpoint_of(target)) {
            (ConnectTarget::Saved { id, .. }, Endpoint::Ssh { .. }) => Some(format!("saved:{id}")),
            (
                ConnectTarget::Ssh {
                    host, port, user, ..
                },
                _,
            ) => Some(format!(
                "ssh:{}@{host}:{port}",
                user.as_deref().unwrap_or_default()
            )),
            _ => None,
        }
    }

    /// The SSH target of the selected tab's focused pane and the tab's name.
    fn active_files_target(&self, cx: &App) -> Option<(ConnectTarget, String)> {
        let pane = self.active_pane_id(cx)?;
        let tab = self.tabs.iter().find(|tab| tab.id == pane)?;
        self.files_key(&tab.target)?;
        Some((tab.target.clone(), tab.default_title.clone()))
    }

    /// The Files tab of the selected terminal tab's session.
    fn files_tab_of_active(&self, cx: &App) -> Option<&FilesTab> {
        let (target, _) = self.active_files_target(cx)?;
        let key = self.files_key(&target)?;
        self.files_tabs.iter().find(|tab| tab.key == key)
    }

    /// Whether Open File Browser works: the selected tab is an SSH terminal.
    pub(super) fn can_open_files(&self, cx: &App) -> bool {
        self.files.is_some() && self.active_files_target(cx).is_some()
    }

    /// Whether Close File Browser works: the selected tab is a Files tab, or
    /// its session has one.
    pub(super) fn can_close_files(&self, cx: &App) -> bool {
        self.active_files_tab(cx).is_some() || self.files_tab_of_active(cx).is_some()
    }

    /// The tab menu shows Open File Browser or Close File Browser, as the old
    /// app's did, and neither over a Files tab, which Close Tab closes.
    pub(super) fn files_menu_hides(&self, cx: &App) -> Vec<ChromeAction> {
        if self.active_files_tab(cx).is_some() {
            vec![
                ChromeAction::OpenFileBrowser,
                ChromeAction::CloseFileBrowser,
            ]
        } else if self.files_tab_of_active(cx).is_some() {
            vec![ChromeAction::OpenFileBrowser]
        } else {
            vec![ChromeAction::CloseFileBrowser]
        }
    }

    /// Open File Browser on the selected terminal tab.
    pub(super) fn open_active_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((target, name)) = self.active_files_target(cx) {
            self.open_files(target, &name, window, cx);
        }
    }

    /// Open File Browser on saved session `id`, from the sidebar.
    pub(super) fn open_session_files(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.session(id).map(|session| session.name.clone()) else {
            return;
        };
        let target = ConnectTarget::Saved {
            backend: BackendIdentity::Local,
            id: id.to_owned(),
        };
        self.open_files(target, &name, window, cx);
    }

    /// Whether saved session `id` can have a Files tab: it is an SSH one.
    pub(super) fn session_has_files(&self, id: &str) -> bool {
        self.files.is_some()
            && self
                .files_key(&ConnectTarget::Saved {
                    backend: BackendIdentity::Local,
                    id: id.to_owned(),
                })
                .is_some()
    }

    /// Close the Files tab of the selected tab's session.
    pub(super) fn close_active_files(&mut self, cx: &mut Context<Self>) {
        let id = self
            .active_files_tab(cx)
            .or_else(|| self.files_tab_of_active(cx))
            .map(|tab| tab.id);
        if let Some(id) = id {
            self.tab_strip.update(cx, |strip, cx| strip.close(id, cx));
        }
    }

    /// Select the Files tab of `target`, opening it first when there is none.
    pub(super) fn open_files(
        &mut self,
        target: ConnectTarget,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FilesView>> {
        let source = self.files.clone()?;
        let key = self.files_key(&target)?;
        if let Some(tab) = self.files_tabs.iter().find(|tab| tab.key == key) {
            let (id, view) = (tab.id, tab.view.clone());
            self.tab_strip.update(cx, |strip, cx| strip.select(id, cx));
            Self::focus_files(&view, window, cx);
            return Some(view);
        }
        let host = match self.endpoint_of(&target) {
            Endpoint::Ssh { host, .. } => host,
            Endpoint::Local | Endpoint::Unknown => name.to_owned(),
        };
        let (skin, theme) = (self.skin, self.theme);
        let view =
            cx.new(|view_cx| FilesView::new(skin, theme, source, target, host, window, view_cx));
        let id = self.fresh_id();
        let subscription = cx.subscribe_in(&view, window, move |this, _view, event, window, cx| {
            this.on_files_view_event(id, event, window, cx);
        });
        self.files_tabs.push(FilesTab {
            id,
            key,
            view: view.clone(),
            _subscription: subscription,
        });
        let data = TabData::new(
            id,
            format!("{name} \u{2014} files"),
            TabConnectionState::Connecting,
        );
        self.tab_strip.update(cx, |strip, cx| strip.add(data, cx));
        Self::focus_files(&view, window, cx);
        self.refresh_actions(window, cx);
        cx.notify();
        Some(view)
    }

    fn focus_files(view: &Entity<FilesView>, window: &mut Window, cx: &mut App) {
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Give the keyboard to the selected Files tab, when it is one.
    pub(super) fn focus_active_files(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(view) = self.active_files_tab(cx).map(|tab| tab.view.clone()) else {
            return false;
        };
        Self::focus_files(&view, window, cx);
        true
    }

    /// Whether the keyboard is in one of the window's Files tabs.
    pub(super) fn files_own_focus(&self, window: &Window, cx: &App) -> bool {
        self.files_tabs
            .iter()
            .any(|tab| tab.view.read(cx).owns_focus(window, cx))
    }

    /// The focus a prompt of Files tab `id` gives back when it closes.
    pub(super) fn files_opener(&self, id: u64, cx: &App) -> Option<FocusHandle> {
        self.files_tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.view.read(cx).focus_handle(cx))
    }

    fn on_files_view_event(
        &mut self,
        id: u64,
        event: &FilesViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FilesViewEvent::State(state) => {
                let detail = self
                    .files_tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .and_then(|tab| match tab.view.read(cx).state() {
                        FilesState::Failed(failure) => Some(SharedString::from(failure.text())),
                        FilesState::Connecting | FilesState::Ready => None,
                    });
                let state = *state;
                self.tab_strip
                    .update(cx, |strip, cx| strip.set_state(id, state, detail, cx));
                self.refresh_actions(window, cx);
            }
            FilesViewEvent::Prompt(FilesPrompt(prompt)) => {
                self.on_prompt(id, 0, prompt.clone(), window, cx);
            }
            FilesViewEvent::Dialog(request) => {
                self.prompts.push_back(PendingPrompt {
                    tab: id,
                    generation: 0,
                    prompt: PromptKind::Files(FilesQuestion::View(request.clone())),
                });
                self.pump_prompts(window, cx);
            }
            FilesViewEvent::Announce(text) => {
                self.note = Some(SharedString::from(text.clone()));
            }
        }
        cx.notify();
    }

    /// Show a Files tab's question as a modal.
    pub(super) fn show_files_question(
        &mut self,
        tab: u64,
        question: FilesQuestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(DialogKind, Subscription)> {
        let view = self
            .files_tabs
            .iter()
            .find(|candidate| candidate.id == tab)?;
        let view = view.view.downgrade();
        let opener = self.opener_for(tab, cx);
        let theme = self.theme;
        let dialog = cx.new(|dialog_cx| FilesDialog::new(question, view, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        Some((DialogKind::Files(dialog), subscription))
    }

    /// A Files tab closed: drop its browser, its connection and its questions.
    pub(super) fn close_files_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(position) = self.files_tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let had_focus = self.files_tabs[position]
            .view
            .read(cx)
            .owns_focus(window, cx);
        self.drop_prompts_of(id, window, cx);
        let tab = self.files_tabs.remove(position);
        tab.view.update(cx, |view, _cx| view.close());
        if had_focus {
            self.focus_active_terminal_unchecked(window, cx);
        }
        self.refresh_actions(window, cx);
        cx.notify();
    }

    /// Open the Files tab of the selected tab's terminal again, or go from a
    /// Files tab back to its session's terminal: the SFTP button's toggle.
    fn toggle_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.active_files_tab(cx).map(|tab| tab.key.clone()) else {
            self.perform(ChromeAction::OpenFileBrowser, window, cx);
            return;
        };
        let terminal = self.groups.iter().find_map(|group| {
            let pane = group.panes.get(group.focused)?;
            let tab = self.tabs.iter().find(|tab| tab.id == *pane)?;
            (self.files_key(&tab.target).as_ref() == Some(&key)).then_some(group.id)
        });
        if let Some(group) = terminal {
            self.tab_strip
                .update(cx, |strip, cx| strip.select(group, cx));
        }
    }

    /// The status line's SFTP button, with the number of open Files tabs, while
    /// the selected tab is an SSH terminal or a Files tab (`docs/00` §16.7).
    pub(super) fn status_files_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.files.is_none()
            || (self.active_files_tab(cx).is_none() && self.active_files_target(cx).is_none())
        {
            return None;
        }
        let label = match self.files_tabs.len() {
            0 => "SFTP".to_owned(),
            count => format!("SFTP ({count})"),
        };
        let toggled = self.active_files_tab(cx).is_some();
        Some(
            Button::icon_label("status-sftp", IconName::Folder, label, self.theme)
                .variant(ButtonVariant::Quiet)
                .height(px(f32::from(self.theme.size.button.saturating_sub(8))))
                .toggled(toggled)
                .on_click(cx.listener(|this, _event, window, cx| this.toggle_files(window, cx)))
                .into_any_element(),
        )
    }

    /// Local files were dropped on pane `pane`: when it is an SSH session,
    /// ask "Upload N items to host:folder?" first. The folder is the one the
    /// shell last reported (OSC 7), else where the browser would open.
    pub(super) fn drop_paths_on_pane(
        &mut self,
        pane: u64,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty()
            || self.files.is_none()
            || self.dialog.is_some()
            || self.paste_modal.read(cx).is_open()
        {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == pane) else {
            return;
        };
        if self.files_key(&tab.target).is_none() {
            return;
        }
        let Endpoint::Ssh { host, .. } = self.endpoint_of(&tab.target) else {
            return;
        };
        let folder = tab
            .remote_dir
            .clone()
            .or_else(|| self.configured_start(&tab.target));
        let question = FilesQuestion::UploadDrop {
            host,
            folder: folder.clone().unwrap_or_else(|| "~".to_owned()),
            paths: paths.clone(),
        };
        self.files_drop = Some(FilesDrop {
            target: tab.target.clone(),
            name: tab.default_title.clone(),
            folder,
            paths,
        });
        let opener = self.opener_for(pane, cx);
        let theme = self.theme;
        let dialog = cx.new(|dialog_cx| {
            FilesDialog::new(
                question,
                WeakEntity::new_invalid(),
                theme,
                window,
                dialog_cx,
            )
        });
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: Some(pane),
            kind: DialogKind::Files(dialog),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The upload-drop question was answered: open the session's Files tab
    /// and upload there once it is connected.
    pub(super) fn finish_files_drop(
        &mut self,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dropped) = self.files_drop.take() else {
            return;
        };
        if !confirmed {
            return;
        }
        if let Some(view) = self.open_files(dropped.target, &dropped.name, window, cx) {
            view.update(cx, |view, cx| {
                view.upload_when_ready(dropped.paths, dropped.folder, cx);
            });
        }
    }

    /// The folder a session's browser opens in when the session names one or
    /// its CLI flavour has one; `None` is the login's home folder.
    fn configured_start(&self, target: &ConnectTarget) -> Option<String> {
        let ConnectTarget::Saved { id, .. } = target else {
            return None;
        };
        let session = self.session(id)?;
        session
            .sftp_start_path
            .clone()
            .filter(|path| !path.trim().is_empty())
            .or_else(|| {
                CliFlavour::from_id(session.cli_flavour.as_deref())
                    .sftp_start_path()
                    .map(str::to_owned)
            })
    }

    /// Reconnect the selected Files tab.
    pub(super) fn reconnect_active_files(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.active_files_view(cx) else {
            return false;
        };
        view.update(cx, |view, cx| view.connect(window, cx));
        true
    }

    /// Give every Files tab the window's theme.
    pub(super) fn theme_files(&self, cx: &mut Context<Self>) {
        let theme = self.theme;
        for tab in &self.files_tabs {
            tab.view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
    }

    /// Keep [`Self::groups`] in the strip's order, which a Files tab between
    /// two terminal tabs does not change.
    pub(super) fn follow_strip_order(&mut self, cx: &App) {
        let order = self
            .tab_strip
            .read(cx)
            .tabs()
            .iter()
            .map(|tab| tab.id)
            .collect::<Vec<_>>();
        self.groups.sort_by_key(|group| {
            order
                .iter()
                .position(|id| *id == group.id)
                .unwrap_or(usize::MAX)
        });
    }

    /// Where in the strip a tab placed after group `index` goes.
    pub(super) fn strip_index_after(&self, index: usize, cx: &App) -> usize {
        let strip = self.tab_strip.read(cx);
        index
            .checked_sub(1)
            .and_then(|before| self.groups.get(before))
            .and_then(|group| strip.tabs().iter().position(|tab| tab.id == group.id))
            .map_or(0, |position| position + 1)
    }
}
