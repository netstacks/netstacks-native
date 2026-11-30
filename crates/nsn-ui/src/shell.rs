//! Skinned application shell backed by real local-shell tabs.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll, Waker};
use std::thread;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, Render, Role, SharedString, Subscription,
    WeakEntity, Window, WindowButton, WindowButtonLayout, WindowControlArea, div, prelude::*, px,
    size,
};
use nsn_term::local_shell::LocalShell;
use nsn_term::{
    ChildEvent, ClipboardType, LocalShellOptions, Osc52Policy, Shell, TerminalEvent, TerminalModel,
    WindowSize,
};

use crate::skin::actions;
use crate::skin::{
    ActionSet, ChromeAction, MenuGroup, Sidebar, TabConnectionState, TabData, TabStrip,
    TabStripEvent, menu_tree, shortcut,
};
use crate::tokens::{Skin, Theme};
use crate::views::{TerminalView, TerminalViewEvent, resolve_font_family};
use crate::widgets::{Popover, PopoverItem, PopoverKind, gpui_color, gpui_shadow};

/// Events emitted by the application shell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellEvent {
    /// The last tab closed and the window was asked to close.
    WindowCloseRequested,
}

struct LocalTab {
    id: u64,
    terminal: Entity<TerminalView>,
    input: mpsc::Sender<LocalShellCommand>,
    _subscription: Subscription,
}

enum LocalShellCommand {
    Write(Vec<u8>),
    Resize(WindowSize),
}

enum LocalShellEvent {
    Running,
    Output,
    Failed(String),
    Closed(String),
    Title(String),
    ResetTitle,
    Clipboard(String),
}

struct LocalShellEventQueue {
    receiver: Receiver<LocalShellEvent>,
    waker: Arc<Mutex<Option<Waker>>>,
}

struct LocalShellEventSender {
    sender: mpsc::Sender<LocalShellEvent>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl LocalShellEventSender {
    fn send(&self, event: LocalShellEvent) -> bool {
        if self.sender.send(event).is_err() {
            return false;
        }
        if let Some(waker) = self
            .waker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            waker.wake();
        }
        true
    }
}

struct NextLocalShellEvent(Rc<LocalShellEventQueue>);

impl Future for NextLocalShellEvent {
    type Output = Result<LocalShellEvent, mpsc::RecvError>;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let queue = &self.0;
        match queue.receiver.try_recv() {
            Ok(event) => return Poll::Ready(Ok(event)),
            Err(TryRecvError::Disconnected) => {
                return Poll::Ready(Err(mpsc::RecvError));
            }
            Err(TryRecvError::Empty) => {}
        }
        *queue
            .waker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(cx.waker().clone());
        match queue.receiver.try_recv() {
            Ok(event) => Poll::Ready(Ok(event)),
            Err(TryRecvError::Disconnected) => Poll::Ready(Err(mpsc::RecvError)),
            Err(TryRecvError::Empty) => Poll::Pending,
        }
    }
}

fn local_shell_event_channel() -> (LocalShellEventSender, Rc<LocalShellEventQueue>) {
    let (sender, receiver) = mpsc::channel();
    let waker = Arc::new(Mutex::new(None));
    let queue = Rc::new(LocalShellEventQueue {
        receiver,
        waker: waker.clone(),
    });
    (LocalShellEventSender { sender, waker }, queue)
}

/// One GPUI window with skin chrome and a focused local terminal.
pub struct ShellView {
    skin: Skin,
    theme: Theme,
    actions: ActionSet,
    tabs: Vec<LocalTab>,
    next_tab_id: u64,
    tab_strip: Entity<TabStrip>,
    sidebar: Option<Entity<Sidebar>>,
    sidebar_visible: bool,
    menu_popover: Entity<Popover>,
    action_focus: BTreeMap<ChromeAction, FocusHandle>,
    root_focus: FocusHandle,
    resolved_ui_font: SharedString,
    _tab_strip_subscription: Subscription,
}

impl ShellView {
    /// Create a shell and immediately open one real local-shell tab.
    #[must_use]
    pub fn new(
        skin: Skin,
        theme: Theme,
        actions: ActionSet,
        initial_shell: Option<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tab_strip = cx.new(|tab_cx| TabStrip::new(skin, theme, tab_cx));
        let tab_strip_subscription =
            cx.subscribe_in(&tab_strip, window, |this, _strip, event, window, cx| {
                this.on_tab_strip_event(event, window, cx);
            });
        let weak_shell = cx.weak_entity();
        let menu_popover = build_menu_popover(skin, theme, &actions, &weak_shell, cx);
        let action_focus = actions
            .iter()
            .map(|action| (action, cx.focus_handle().tab_stop(true)))
            .collect();
        let resolved_ui_font = resolve_font_family(
            theme.typography.font_ui,
            "sans-serif",
            cx.text_system().as_ref(),
        );
        let mut shell = Self {
            skin,
            theme,
            actions,
            tabs: Vec::new(),
            next_tab_id: 1,
            tab_strip,
            sidebar: None,
            sidebar_visible: true,
            menu_popover,
            action_focus,
            root_focus: cx.focus_handle().tab_stop(true),
            resolved_ui_font,
            _tab_strip_subscription: tab_strip_subscription,
        };
        shell.new_local_tab(initial_shell, window, cx);
        shell
    }

    /// Open another real local shell, optionally with a specific program.
    pub fn new_local_tab(
        &mut self,
        program: Option<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.saturating_add(1);
        let model = Arc::new(Mutex::new(TerminalModel::new(80, 24, 10_000)));
        let terminal =
            cx.new(|terminal_cx| TerminalView::from_shared(model.clone(), self.theme, terminal_cx));
        let subscription = cx.subscribe(&terminal, move |this, terminal, event, cx| {
            this.on_terminal_event(id, &terminal, event, cx);
        });
        let (input, commands) = mpsc::channel();
        let (events, event_queue) = local_shell_event_channel();
        let title = format!("Local shell {id}");
        let options = LocalShell::options(program);
        let initial_size = WindowSize {
            num_lines: 24,
            num_cols: 80,
            cell_width: 8,
            cell_height: 16,
        };
        let window_id = window.window_handle().window_id().as_u64();
        let spawn = thread::Builder::new()
            .name(format!("nsn-local-shell-{id}"))
            .spawn(move || {
                run_local_shell(
                    &options,
                    initial_size,
                    window_id,
                    &model,
                    &commands,
                    &events,
                );
            });
        let spawned = spawn.is_ok();
        self.tabs.push(LocalTab {
            id,
            terminal: terminal.clone(),
            input,
            _subscription: subscription,
        });
        self.tab_strip.update(cx, |strip, cx| {
            strip.add(TabData::new(id, title, TabConnectionState::Connecting), cx);
        });
        if spawned {
            Self::spawn_event_bridge(id, event_queue, window, cx);
        } else {
            self.tab_strip.update(cx, |strip, cx| {
                strip.set_state(
                    id,
                    TabConnectionState::Failed,
                    Some(SharedString::new_static(
                        "Could not start the shell I/O thread",
                    )),
                    cx,
                );
            });
        }
        id
    }

    /// The data-driven tab list used by the current skin.
    #[must_use]
    pub fn tab_strip(&self) -> Entity<TabStrip> {
        self.tab_strip.clone()
    }

    /// The active terminal entity, if a tab remains.
    #[must_use]
    pub fn active_terminal(&self, cx: &App) -> Option<Entity<TerminalView>> {
        let active = self.tab_strip.read(cx).active_id();
        self.tabs
            .iter()
            .find(|tab| Some(tab.id) == active)
            .map(|tab| tab.terminal.clone())
    }

    fn focus_active_terminal(&self, window: &mut Window, cx: &mut App) {
        if self.terminal_focus_is_allowed(window, cx) {
            self.focus_active_terminal_unchecked(window, cx);
        }
    }

    fn focus_active_terminal_unchecked(&self, window: &mut Window, cx: &mut App) {
        if let Some(terminal) = self.active_terminal(cx) {
            let focus = terminal.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    fn terminal_focus_is_allowed(&self, window: &Window, cx: &App) -> bool {
        let Some(focused) = window.focused(cx) else {
            return true;
        };
        if focused == self.root_focus
            || self.action_focus.values().any(|focus| *focus == focused)
            || self.tab_strip.read(cx).owns_focus(window, cx)
        {
            return true;
        }
        let menu = self.menu_popover.read(cx);
        if menu.focused_item(window).is_some() || menu.anchor_focus_handle() == focused {
            return true;
        }
        self.tabs.iter().any(|tab| {
            let terminal_focus = tab.terminal.read(cx).focus_handle(cx);
            terminal_focus == focused || terminal_focus.contains(&focused, window)
        })
    }

    /// Whether the drawn Windows or GNOME application menu is open.
    #[must_use]
    pub fn is_menu_open(&self, cx: &App) -> bool {
        self.menu_popover.read(cx).is_open()
    }

    /// Focus handle for the drawn hamburger or overflow button.
    #[must_use]
    pub fn menu_anchor_focus_handle(&self, cx: &App) -> FocusHandle {
        self.menu_popover.read(cx).anchor_focus_handle()
    }

    /// Perform an available action from a button, shortcut, or menu.
    pub fn perform(&mut self, action: ChromeAction, window: &mut Window, cx: &mut Context<Self>) {
        if action != ChromeAction::OpenMenu && !self.actions.contains(action) {
            return;
        }
        match action {
            ChromeAction::NewTab => {
                self.new_local_tab(None, window, cx);
            }
            ChromeAction::CloseTab => {
                if let Some(active) = self.tab_strip.read(cx).active_id() {
                    self.tab_strip
                        .update(cx, |strip, cx| strip.close(active, cx));
                }
            }
            ChromeAction::NextTab => {
                self.tab_strip.update(cx, TabStrip::next);
            }
            ChromeAction::PreviousTab => {
                self.tab_strip.update(cx, TabStrip::previous);
            }
            ChromeAction::GoToTab(number) => {
                self.tab_strip
                    .update(cx, |strip, cx| strip.go_to(number, cx));
            }
            ChromeAction::Copy => self.copy_selection(cx),
            ChromeAction::Paste => Self::paste_clipboard(window, cx),
            ChromeAction::ToggleSidebar => {
                self.sidebar_visible = !self.sidebar_visible;
                cx.notify();
            }
            ChromeAction::FullScreen => window.toggle_fullscreen(),
            ChromeAction::Minimize => window.minimize_window(),
            ChromeAction::Maximize => window.zoom_window(),
            ChromeAction::CloseWindow => {
                cx.emit(ShellEvent::WindowCloseRequested);
                window.remove_window();
            }
            ChromeAction::Quit => cx.quit(),
            ChromeAction::OpenMenu => {
                self.menu_popover.update(cx, |popover, cx| {
                    popover.toggle(window, cx);
                });
            }
        }
    }

    fn spawn_event_bridge(
        id: u64,
        queue: Rc<LocalShellEventQueue>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let event = NextLocalShellEvent(queue.clone()).await;
                if let Ok(event) = event {
                    if this
                        .update(cx, |shell, cx| shell.on_local_shell_event(id, event, cx))
                        .is_err()
                    {
                        break;
                    }
                } else {
                    let _ = this.update(cx, |shell, cx| {
                        let state = shell
                            .tab_strip
                            .read(cx)
                            .tabs()
                            .iter()
                            .find(|tab| tab.id == id)
                            .map(|tab| tab.state);
                        if matches!(
                            state,
                            Some(TabConnectionState::Connecting | TabConnectionState::Connected)
                        ) {
                            shell.tab_strip.update(cx, |strip, cx| {
                                strip.set_state(
                                    id,
                                    TabConnectionState::Closed,
                                    Some(SharedString::new_static("Shell I/O thread stopped")),
                                    cx,
                                );
                            });
                        }
                    });
                    break;
                }
            }
        })
        .detach();
    }

    fn on_local_shell_event(&mut self, id: u64, event: LocalShellEvent, cx: &mut Context<Self>) {
        match event {
            LocalShellEvent::Running => {
                self.set_connection_state(id, TabConnectionState::Connected, None, cx);
            }
            LocalShellEvent::Output => {
                if let Some(terminal) = self.terminal(id) {
                    terminal.update(cx, TerminalView::notify_damage);
                }
            }
            LocalShellEvent::Failed(detail) => self.set_connection_state(
                id,
                TabConnectionState::Failed,
                Some(SharedString::from(detail)),
                cx,
            ),
            LocalShellEvent::Closed(detail) => self.set_connection_state(
                id,
                TabConnectionState::Closed,
                Some(SharedString::from(detail)),
                cx,
            ),
            LocalShellEvent::Title(title) => {
                self.tab_strip.update(cx, |strip, cx| {
                    strip.set_title(id, SharedString::from(title), cx);
                });
            }
            LocalShellEvent::ResetTitle => {
                self.tab_strip.update(cx, |strip, cx| {
                    strip.set_title(id, SharedString::from(format!("Local shell {id}")), cx);
                });
            }
            LocalShellEvent::Clipboard(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
        cx.notify();
    }

    fn set_connection_state(
        &mut self,
        id: u64,
        state: TabConnectionState,
        detail: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.tab_strip.update(cx, |strip, cx| {
            strip.set_state(id, state, detail, cx);
        });
    }

    fn terminal(&self, id: u64) -> Option<Entity<TerminalView>> {
        self.tabs
            .iter()
            .find(|tab| tab_terminal_id(tab) == id)
            .map(|tab| tab.terminal.clone())
    }

    fn on_tab_strip_event(
        &mut self,
        event: &TabStripEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            TabStripEvent::Selected(_) => {
                self.focus_active_terminal(window, cx);
                cx.notify();
            }
            TabStripEvent::Closed(id) => {
                let closed_terminal_had_focus = self.terminal(id).is_some_and(|terminal| {
                    let terminal_focus = terminal.read(cx).focus_handle(cx);
                    window.focused(cx).is_some_and(|focused| {
                        focused == terminal_focus || terminal_focus.contains(&focused, window)
                    })
                });
                self.tabs.retain(|tab| tab_terminal_id(tab) != id);
                if closed_terminal_had_focus {
                    self.focus_active_terminal_unchecked(window, cx);
                }
                cx.notify();
            }
            TabStripEvent::LastTabClosed => {
                cx.emit(ShellEvent::WindowCloseRequested);
                window.remove_window();
            }
        }
    }

    fn on_terminal_event(
        &mut self,
        id: u64,
        _terminal: &Entity<TerminalView>,
        event: &TerminalViewEvent,
        _cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab_terminal_id(tab) == id) else {
            return;
        };
        let command = match event {
            TerminalViewEvent::Input(bytes) => Some(LocalShellCommand::Write(bytes.clone())),
            TerminalViewEvent::Resized {
                columns,
                lines,
                cell_width,
                cell_height,
            } => Some(LocalShellCommand::Resize(WindowSize {
                num_lines: u16::try_from(*lines).unwrap_or(u16::MAX),
                num_cols: u16::try_from(*columns).unwrap_or(u16::MAX),
                cell_width: *cell_width,
                cell_height: *cell_height,
            })),
        };
        if let Some(command) = command {
            let _ = tab.input.send(command);
        }
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        let selection = self
            .terminal(active)
            .and_then(|terminal| terminal.read(cx).copy_selection());
        if let Some(selection) = selection {
            cx.write_to_clipboard(ClipboardItem::new_string(selection));
        }
    }

    fn paste_clipboard(window: &Window, cx: &mut Context<Self>) {
        let clipboard = cx.read_from_clipboard_async();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Some(item)) = clipboard.await
                && let Some(text) = item.text()
            {
                let _ = this.update(cx, |shell, cx| shell.paste_text(&text, cx));
            }
        })
        .detach();
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(active) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab_terminal_id(tab) == active) else {
            return;
        };
        let model = tab.terminal.read(cx).model();
        let encoded = model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .encode_paste(text);
        let _ = tab
            .input
            .send(LocalShellCommand::Write(encoded.into_bytes()));
    }

    fn action_button(
        &self,
        action: ChromeAction,
        icon: &'static str,
        show_label: bool,
        on_chrome: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.theme.colors;
        let background = if on_chrome {
            colors.bg.chrome
        } else {
            colors.bg.panel
        };
        let foreground = if on_chrome {
            colors.fg.on_chrome
        } else {
            colors.fg.text
        };
        let focus = self.action_focus.get(&action).cloned();
        let mut button = div()
            .id(format!("chrome-action-{}", action.label()))
            .role(Role::Button)
            .aria_label(action.label())
            .when_some(shortcut(action, self.skin), |button, chord| {
                button.aria_keyshortcuts(chord.display)
            })
            .when_some(focus, |button, focus| button.track_focus(&focus))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(f32::from(self.theme.spacing.space_1)))
            .min_w(px(f32::from(self.theme.spacing.space_6)))
            .h(px(f32::from(self.theme.spacing.space_6)))
            .px(px(f32::from(self.theme.spacing.space_2)))
            .rounded(px(f32::from(self.theme.radius.control)))
            .border(px(f32::from(self.theme.focus.width)))
            .border_color(gpui_color(background))
            .focus(|style| style.border_color(gpui_color(self.theme.focus.color)))
            .bg(gpui_color(background))
            .text_color(gpui_color(foreground))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.perform(action, window, cx);
            }))
            .child(icon);
        if show_label {
            button = button.child(action.label());
        }
        button.into_any_element()
    }

    fn windows_control(
        &self,
        action: ChromeAction,
        area: WindowControlArea,
        icon: &'static str,
    ) -> AnyElement {
        let colors = self.theme.colors;
        div()
            .id(format!("windows-caption-{}", action.label()))
            .role(Role::Button)
            .aria_label(action.label())
            .window_control_area(area)
            .flex()
            .items_center()
            .justify_center()
            .w(px(f32::from(
                self.theme.spacing.space_6 + self.theme.spacing.space_3,
            )))
            .h_full()
            .text_color(gpui_color(colors.fg.on_chrome))
            .child(icon)
            .into_any_element()
    }

    fn gnome_control(
        &self,
        button: WindowButton,
        on_chrome: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (action, icon) = match button {
            WindowButton::Minimize => (ChromeAction::Minimize, "−"),
            WindowButton::Maximize => (ChromeAction::Maximize, "□"),
            WindowButton::Close => (ChromeAction::CloseWindow, "✕"),
        };
        self.action_button(action, icon, false, on_chrome, cx)
    }

    fn status_text(&self, cx: &App) -> SharedString {
        self.tab_strip.read(cx).active_tab().map_or_else(
            || SharedString::new_static("No local shell tab"),
            |tab| {
                tab.detail.as_ref().map_or_else(
                    || SharedString::new_static(tab.state.label()),
                    |detail| SharedString::from(format!("{} · {}", tab.state.label(), detail)),
                )
            },
        )
    }

    fn status_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let status = self.status_text(cx);
        div()
            .id("status-line")
            .role(Role::Status)
            .aria_label(status.clone())
            .flex()
            .flex_row()
            .items_center()
            .h(px(f32::from(self.theme.spacing.space_5)))
            .flex_none()
            .px(px(f32::from(self.theme.spacing.space_2)))
            .border_t_1()
            .border_color(gpui_color(colors.border.normal))
            .bg(gpui_color(colors.bg.panel))
            .text_color(gpui_color(colors.fg.muted))
            .text_size(px(f32::from(self.theme.typography.caption)))
            .child(status)
            .into_any_element()
    }

    fn terminal_content(&self, cx: &App) -> AnyElement {
        self.tab_strip.read(cx).active_id().map_or_else(
            || gpui::Empty.into_any_element(),
            |id| {
                self.terminal(id).map_or_else(
                    || gpui::Empty.into_any_element(),
                    |terminal| {
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .size_full()
                            .child(terminal)
                            .into_any_element()
                    },
                )
            },
        )
    }

    fn sidebar_content(&self, floating: bool) -> AnyElement {
        self.sidebar.as_ref().map_or_else(
            || gpui::Empty.into_any_element(),
            |sidebar| {
                let colors = self.theme.colors;
                let mut panel = div()
                    .flex_none()
                    .w(px(f32::from(self.theme.spacing.space_6 * 8)))
                    .rounded(px(f32::from(self.theme.radius.panel)))
                    .border_1()
                    .border_color(gpui_color(colors.border.normal))
                    .bg(gpui_color(colors.bg.panel_tint))
                    .shadow(vec![gpui_shadow(self.theme.elevation.popover)])
                    .child(sidebar.clone());
                if floating {
                    panel = panel.absolute().left(px(8.)).top(px(8.)).bottom(px(8.));
                } else {
                    panel = panel.h_full();
                }
                panel.into_any_element()
            },
        )
    }

    fn render_macos(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let capsule = div()
            .absolute()
            .top(px(8.))
            .left_0()
            .right_0()
            .flex()
            .flex_row()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(f32::from(self.theme.spacing.space_1)))
                    .child(self.tab_strip.clone())
                    .child(self.action_button(ChromeAction::NewTab, "+", false, false, cx)),
            );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(self.terminal_content(cx))
            .child(capsule)
            .when(self.sidebar.is_some() && self.sidebar_visible, |root| {
                root.child(self.sidebar_content(true))
            })
            .into_any_element()
    }

    fn render_windows(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let titlebar = div()
            .id("windows-titlebar")
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_row()
            .items_center()
            .h(px(f32::from(
                self.theme.spacing.space_6 + self.theme.spacing.space_2,
            )))
            .flex_none()
            .bg(gpui_color(self.theme.colors.bg.chrome))
            .child(div().flex_1().min_w_0().child(self.tab_strip.clone()))
            .child(self.action_button(ChromeAction::NewTab, "+", false, true, cx))
            .child(self.windows_control(ChromeAction::Minimize, WindowControlArea::Min, "−"))
            .child(self.windows_control(ChromeAction::Maximize, WindowControlArea::Max, "□"))
            .child(self.windows_control(ChromeAction::CloseWindow, WindowControlArea::Close, "✕"));
        let command_row = div()
            .id("windows-command-row")
            .role(Role::Toolbar)
            .aria_label("Terminal commands")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(self.theme.spacing.space_1)))
            .h(px(f32::from(
                self.theme.spacing.space_6 + self.theme.spacing.space_2,
            )))
            .flex_none()
            .px(px(f32::from(self.theme.spacing.space_2)))
            .bg(gpui_color(self.theme.colors.bg.panel))
            .child(self.action_button(ChromeAction::NewTab, "+", true, false, cx))
            .child(self.action_button(ChromeAction::Copy, "⧉", true, false, cx))
            .child(self.action_button(ChromeAction::Paste, "▣", true, false, cx))
            .child(self.action_button(ChromeAction::FullScreen, "⛶", true, false, cx))
            .child(self.menu_popover.clone());
        let content = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(command_row)
            .child(self.terminal_content(cx));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(titlebar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .when(self.sidebar.is_some() && self.sidebar_visible, |root| {
                        root.child(self.sidebar_content(false))
                    })
                    .child(content),
            )
            .into_any_element()
    }

    fn render_gnome(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let dark = self.theme.colors.bg.app == Theme::dark().colors.bg.app;
        let on_chrome = dark;
        let header_bg = if dark {
            self.theme.colors.bg.chrome
        } else {
            self.theme.colors.bg.panel
        };
        let controls = cx.button_layout().unwrap_or(WindowButtonLayout {
            left: [None; 3],
            right: [None, None, Some(WindowButton::Close)],
        });
        let supported = window.window_controls();
        let left_controls = controls
            .left
            .into_iter()
            .flatten()
            .filter(|button| match button {
                WindowButton::Minimize => supported.minimize,
                WindowButton::Maximize => supported.maximize,
                WindowButton::Close => true,
            });
        let right_controls = controls
            .right
            .into_iter()
            .flatten()
            .filter(|button| match button {
                WindowButton::Minimize => supported.minimize,
                WindowButton::Maximize => supported.maximize,
                WindowButton::Close => true,
            });
        let header = div()
            .id("gnome-header")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                }),
            )
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(self.theme.spacing.space_1)))
            .h(px(46.))
            .flex_none()
            .px(px(f32::from(self.theme.spacing.space_1)))
            .bg(gpui_color(header_bg))
            .children(left_controls.map(|button| self.gnome_control(button, on_chrome, cx)))
            .child(self.action_button(ChromeAction::NewTab, "+", true, on_chrome, cx))
            .child(div().flex_1().min_w_0().child(self.tab_strip.clone()))
            .child(self.menu_popover.clone())
            .children(right_controls.map(|button| self.gnome_control(button, on_chrome, cx)));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .when(self.sidebar.is_some() && self.sidebar_visible, |root| {
                        root.child(self.sidebar_content(false))
                    })
                    .child(self.terminal_content(cx)),
            )
            .into_any_element()
    }
}

impl EventEmitter<ShellEvent> for ShellView {}

impl Focusable for ShellView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.root_focus.clone()
    }
}

impl Render for ShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.skin {
            Skin::MacOs => self.render_macos(cx),
            Skin::Windows11 => self.render_windows(cx),
            Skin::Gnome => self.render_gnome(window, cx),
        };
        let font = self.resolved_ui_font.clone();
        let mut root = div()
            .id("netstacks-shell")
            .role(Role::Application)
            .aria_label("NetStacks")
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.menu_popover.read(cx).is_open() {
                    this.menu_popover.update(cx, |popover, cx| {
                        popover.close(window, cx);
                    });
                }
            }));
        macro_rules! register {
            ($gpui_action:ident, $chrome_action:expr) => {
                root = root.on_action(cx.listener(
                    |this, _action: &actions::$gpui_action, window, cx| {
                        this.perform($chrome_action, window, cx);
                    },
                ));
            };
        }
        register!(NewTab, ChromeAction::NewTab);
        register!(CloseTab, ChromeAction::CloseTab);
        register!(NextTab, ChromeAction::NextTab);
        register!(PreviousTab, ChromeAction::PreviousTab);
        register!(GoToTab1, ChromeAction::GoToTab(1));
        register!(GoToTab2, ChromeAction::GoToTab(2));
        register!(GoToTab3, ChromeAction::GoToTab(3));
        register!(GoToTab4, ChromeAction::GoToTab(4));
        register!(GoToTab5, ChromeAction::GoToTab(5));
        register!(GoToTab6, ChromeAction::GoToTab(6));
        register!(GoToTab7, ChromeAction::GoToTab(7));
        register!(GoToTab8, ChromeAction::GoToTab(8));
        register!(GoToTab9, ChromeAction::GoToTab(9));
        register!(CopySelection, ChromeAction::Copy);
        register!(Paste, ChromeAction::Paste);
        register!(ToggleSidebar, ChromeAction::ToggleSidebar);
        register!(FullScreen, ChromeAction::FullScreen);
        register!(Minimize, ChromeAction::Minimize);
        register!(Maximize, ChromeAction::Maximize);
        register!(CloseWindow, ChromeAction::CloseWindow);
        register!(Quit, ChromeAction::Quit);
        register!(OpenMenu, ChromeAction::OpenMenu);
        root.flex()
            .flex_col()
            .size_full()
            .bg(gpui_color(self.theme.colors.bg.app))
            .text_color(gpui_color(self.theme.colors.fg.text))
            .text_size(px(f32::from(self.theme.typography.body)))
            .font_family(font)
            .child(body)
            .child(self.status_line(cx))
    }
}

fn tab_terminal_id(tab: &LocalTab) -> u64 {
    tab.id
}

fn build_menu_popover(
    skin: Skin,
    theme: Theme,
    actions: &ActionSet,
    shell: &WeakEntity<ShellView>,
    cx: &mut Context<ShellView>,
) -> Entity<Popover> {
    let shell = shell.clone();
    let tree = menu_tree(actions, skin);
    let item_count = tree
        .iter()
        .map(|group| group.items.len() + 1)
        .sum::<usize>();
    let height = u16::try_from(item_count)
        .unwrap_or(1)
        .saturating_mul(theme.spacing.space_5);
    cx.new(|popover_cx| {
        let items = menu_items(tree, &shell, popover_cx);
        Popover::new(
            "application-menu",
            "Application menu",
            "NetStacks application menu",
            size(
                px(f32::from(theme.spacing.space_4 * 18)),
                px(f32::from(height)),
            ),
            theme,
            popover_cx,
        )
        .with_kind(PopoverKind::Menu)
        .with_anchor_text("☰")
        .with_items(items)
    })
}

fn menu_items(groups: Vec<MenuGroup>, shell: &WeakEntity<ShellView>, cx: &App) -> Vec<PopoverItem> {
    let mut items = Vec::new();
    for group in groups {
        for entry in group.items {
            let action = entry.action;
            let mut item = PopoverItem::new(entry.label, cx, {
                let shell = shell.clone();
                move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.perform(action, window, cx);
                        shell.focus_active_terminal(window, cx);
                    });
                }
            })
            .with_group(group.name.clone());
            if let Some(accelerator) = entry.accelerator {
                item = item.with_accelerator(accelerator.display);
            }
            items.push(item);
        }
    }
    items
}

fn run_local_shell(
    options: &LocalShellOptions,
    initial_size: WindowSize,
    window_id: u64,
    model: &Arc<Mutex<TerminalModel>>,
    commands: &Receiver<LocalShellCommand>,
    events: &LocalShellEventSender,
) {
    let mut shell = match LocalShell::spawn(options, initial_size, window_id) {
        Ok(shell) => shell,
        Err(error) => {
            let _ = events.send(LocalShellEvent::Failed(error.to_string()));
            return;
        }
    };
    if !events.send(LocalShellEvent::Running) {
        return;
    }
    let mut size = initial_size;
    let mut pending = VecDeque::<Vec<u8>>::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        loop {
            match commands.try_recv() {
                Ok(command) => apply_shell_command(command, &mut pending, &mut shell, &mut size),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if let Some(bytes) = pending.front_mut() {
            match shell.write(bytes) {
                Ok(0) => {}
                Ok(written) => {
                    bytes.drain(..written);
                    if bytes.is_empty() {
                        pending.pop_front();
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    let _ = events.send(LocalShellEvent::Failed(error.to_string()));
                    return;
                }
            }
        }
        match shell.read(&mut buffer) {
            Ok(0) => {}
            Ok(count) => {
                let replies = {
                    let mut model = model
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    model.feed(&buffer[..count]);
                    model.drain_events()
                };
                if !forward_terminal_events(replies, model, size, events, &mut pending) {
                    return;
                }
                if !events.send(LocalShellEvent::Output) {
                    return;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                let _ = events.send(LocalShellEvent::Failed(error.to_string()));
                return;
            }
        }
        if let Some(event) = shell.next_child_event() {
            let detail = match event {
                ChildEvent::Exited(status) => format!("Process exited: {status:?}"),
            };
            let _ = events.send(LocalShellEvent::Closed(detail));
            return;
        }
        if pending.is_empty() {
            match commands.recv_timeout(Duration::from_millis(2)) {
                Ok(command) => apply_shell_command(command, &mut pending, &mut shell, &mut size),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            thread::yield_now();
        }
    }
}

fn apply_shell_command(
    command: LocalShellCommand,
    pending: &mut VecDeque<Vec<u8>>,
    shell: &mut LocalShell,
    size: &mut WindowSize,
) {
    match command {
        LocalShellCommand::Write(bytes) => pending.push_back(bytes),
        LocalShellCommand::Resize(new_size) => {
            *size = new_size;
            shell.resize(new_size);
        }
    }
}

fn forward_terminal_events(
    terminal_events: Vec<TerminalEvent>,
    model: &Arc<Mutex<TerminalModel>>,
    size: WindowSize,
    events: &LocalShellEventSender,
    pending: &mut VecDeque<Vec<u8>>,
) -> bool {
    for event in terminal_events {
        match event {
            TerminalEvent::PtyWrite(text) => pending.push_back(text.into_bytes()),
            TerminalEvent::TextAreaSizeRequest(format) => {
                pending.push_back(format(size).into_bytes());
            }
            TerminalEvent::ColorRequest(index, format) => {
                let color = model
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .query_color(index);
                if let Some(color) = color {
                    pending.push_back(format(color).into_bytes());
                }
            }
            TerminalEvent::Title(title) => {
                if !events.send(LocalShellEvent::Title(title)) {
                    return false;
                }
            }
            TerminalEvent::ResetTitle => {
                if !events.send(LocalShellEvent::ResetTitle) {
                    return false;
                }
            }
            TerminalEvent::ClipboardStore(ClipboardType::Clipboard, text) => {
                let permitted = model
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .osc52_policy()
                    == Osc52Policy::OnlyCopy;
                if permitted && !events.send(LocalShellEvent::Clipboard(text)) {
                    return false;
                }
            }
            TerminalEvent::ChildExit(status) => {
                let _ = events.send(LocalShellEvent::Closed(format!(
                    "Process exited: {status:?}"
                )));
                return false;
            }
            TerminalEvent::Exit => {
                let _ = events.send(LocalShellEvent::Closed(
                    "Terminal requested exit".to_owned(),
                ));
                return false;
            }
            TerminalEvent::ClipboardStore(_, _)
            | TerminalEvent::MouseCursorDirty
            | TerminalEvent::CursorBlinkingChange
            | TerminalEvent::Bell
            | TerminalEvent::Wakeup
            | TerminalEvent::ClipboardLoad(_, _) => {}
        }
    }
    true
}
