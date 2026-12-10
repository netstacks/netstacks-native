//! The **Tunnels** popover (`docs/11` M2-T9).
//!
//! Opens from the status line's **Tunnels** button (shown only while at least
//! one tunnel exists). Lists standalone tunnels and active per-session forwards
//! grouped by host, with search, Start/Stop toggles, a right-click context menu
//! (Pause, Reconnect, Copy Local Address, Edit), and **Manage Tunnels…**.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext, ClipboardItem, Context, Entity, Focusable, IntoElement, Render, SharedString,
    Subscription, WeakEntity, Window, px, size,
};
use nsn_backend::{TunnelSnapshot, TunnelStatus};

use crate::shell::{ShellView, format_uptime};
use crate::tokens::Theme;
use crate::tunnels_source::TunnelsSource;
use crate::widgets::{
    Button, ButtonVariant, ContextMenuItem, Field, Form, IconName, MenuPlacement, Popover,
    PopoverItem, PopoverKind, TextField, TextFieldEvent, Tone,
};

/// The Tunnels popover and its live snapshots.
pub struct TunnelsView {
    popover: Entity<Popover>,
    search: Entity<TextField>,
    theme: Rc<Cell<Theme>>,
    source: Rc<dyn TunnelsSource>,
    shell: WeakEntity<ShellView>,
    this: WeakEntity<Self>,
    notice: Rc<RefCell<SharedString>>,
    snapshots: Vec<TunnelSnapshot>,
    _search_subscription: Subscription,
}

impl TunnelsView {
    /// A closed Tunnels popover over `source`, hosted by `shell`.
    pub fn new(
        theme: Theme,
        source: Rc<dyn TunnelsSource>,
        shell: WeakEntity<ShellView>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let notice = Rc::new(RefCell::new(SharedString::default()));
        let search = cx.new(|field_cx| {
            TextField::new(
                "tunnels-search",
                "Search tunnels",
                "Search tunnels",
                theme,
                field_cx,
            )
            .with_search()
        });
        let shared_theme = Rc::new(Cell::new(theme));
        let (body_notice, body_search, body_shell, body_theme) = (
            Rc::clone(&notice),
            search.clone(),
            shell.clone(),
            Rc::clone(&shared_theme),
        );
        let initial_focus = search.read(cx).focus_handle(cx);
        let popover = cx.new(|popover_cx| {
            Popover::new(
                "tunnels",
                "Tunnels",
                "Tunnels",
                size(
                    px(f32::from(theme.spacing.space_4 * 30)),
                    px(f32::from(theme.spacing.space_6 * 14)),
                ),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::List)
            .with_anchor_icon(IconName::Connect)
            .with_anchor_text("Tunnels")
            .with_anchor_variant(ButtonVariant::Quiet)
            .with_initial_focus(initial_focus)
            .with_body(move |_window, _cx| {
                let notice = body_notice.borrow().clone();
                let theme = body_theme.get();
                let shell_manage = body_shell.clone();
                let form = Form::new().field(Field::new("Search", body_search.clone()).accessory(
                    Button::new("tunnels-manage", "Manage Tunnels…", theme).on_click(
                        move |_event, window, cx| {
                            let _ = shell_manage.update(cx, |shell, shell_cx| {
                                shell.open_tunnels_settings(window, shell_cx);
                            });
                        },
                    ),
                ));
                if notice.is_empty() {
                    form
                } else {
                    form.status("tunnels-notice", Tone::Muted, notice)
                }
            })
        });
        let search_subscription = cx.subscribe_in(
            &search,
            window,
            |this, _field, event: &TextFieldEvent, window, cx| {
                if *event == TextFieldEvent::Changed {
                    this.rebuild_items(window, cx);
                }
            },
        );
        Self {
            popover,
            search,
            theme: shared_theme,
            source,
            shell,
            this: cx.weak_entity(),
            notice,
            snapshots: Vec::new(),
            _search_subscription: search_subscription,
        }
    }

    /// Restyle with `theme`.
    pub fn set_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.theme.set(theme);
        self.popover
            .update(cx, |popover, cx| popover.set_theme(theme, cx));
    }

    /// The underlying shared popover entity.
    #[must_use]
    pub fn popover(&self) -> Entity<Popover> {
        self.popover.clone()
    }

    /// The search field, for tests.
    #[must_use]
    pub fn search_field(&self) -> Entity<TextField> {
        self.search.clone()
    }

    /// Current snapshots last loaded.
    #[must_use]
    pub fn snapshots(&self) -> &[TunnelSnapshot] {
        &self.snapshots
    }

    /// Replace the cached snapshots and refresh the popover if open.
    pub fn set_snapshots(
        &mut self,
        snapshots: Vec<TunnelSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snapshots = snapshots;
        if let Some((label, failed)) = self.button_summary() {
            let variant = if failed {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Quiet
            };
            self.popover.update(cx, |popover, cx| {
                popover.set_anchor_text(label, cx);
                popover.set_anchor_variant(variant, cx);
            });
        }
        self.rebuild_items(window, cx);
        cx.notify();
    }

    /// Summary label for the status-line **Tunnels** button, or `None` when no
    /// tunnels exist (hiding the button per `docs/11` M2-T9).
    #[must_use]
    pub fn button_summary(&self) -> Option<(String, bool)> {
        if self.snapshots.is_empty() {
            return None;
        }
        let failed = self
            .snapshots
            .iter()
            .filter(|s| s.status == TunnelStatus::Failed)
            .count();
        if failed > 0 {
            return Some((format!("Tunnels: {failed} failed"), true));
        }
        let active = self
            .snapshots
            .iter()
            .filter(|s| s.status.is_active())
            .count();
        Some((format!("Tunnels ({active})"), false))
    }

    /// Toggle the popover open or closed.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover.read(cx).is_open() {
            self.popover
                .update(cx, |popover, cx| popover.close(window, cx));
            return;
        }
        self.reload(window, cx);
        self.popover
            .update(cx, |popover, cx| popover.open(window, cx));
    }

    /// Load the latest snapshots from the backend.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reply = self.source.list();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |view, window, cx| match outcome {
                Ok(Ok(snapshots)) => {
                    *view.notice.borrow_mut() = SharedString::default();
                    view.set_snapshots(snapshots, window, cx);
                }
                Ok(Err(failure)) => {
                    *view.notice.borrow_mut() = SharedString::from(failure.text);
                    view.rebuild_items(window, cx);
                }
                Err(_) => {}
            });
        })
        .detach();
    }

    /// Build context menu items for a standalone tunnel snapshot.
    pub fn context_menu_items(
        &self,
        snap: &TunnelSnapshot,
        cx: &gpui::App,
    ) -> Vec<ContextMenuItem> {
        let _ = cx;
        let mut items = Vec::new();
        let id = snap.tunnel.id.clone();
        if snap.status == TunnelStatus::Connected {
            let (this, id) = (self.this.clone(), id.clone());
            items.push(ContextMenuItem::entry(
                "tunnel-pause",
                "Pause",
                move |window, cx| {
                    let _ = this.update(cx, |view, view_cx| {
                        Self::run_action(view.source.stop(&id), window, view_cx);
                    });
                },
            ));
        }
        if matches!(
            snap.status,
            TunnelStatus::Failed | TunnelStatus::Disconnected
        ) {
            let (this, id) = (self.this.clone(), id.clone());
            items.push(ContextMenuItem::entry(
                "tunnel-reconnect",
                "Reconnect",
                move |window, cx| {
                    let _ = this.update(cx, |view, view_cx| {
                        Self::run_action(view.source.reconnect(&id), window, view_cx);
                    });
                },
            ));
        }
        let local_address = format!("{}:{}", snap.tunnel.listen_host, snap.tunnel.listen_port);
        let shell_copy = self.shell.clone();
        items.push(ContextMenuItem::entry(
            "tunnel-copy-address",
            "Copy Local Address",
            move |_window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(local_address.clone()));
                let _ = shell_copy.update(cx, |shell, shell_cx| {
                    shell.set_status_note(format!("Copied {local_address}"), shell_cx);
                });
            },
        ));
        items.push(ContextMenuItem::separator());
        let shell_edit = self.shell.clone();
        items.push(ContextMenuItem::entry(
            "tunnel-edit",
            "Edit",
            move |window, cx| {
                let _ = shell_edit.update(cx, |shell, shell_cx| {
                    shell.open_tunnels_settings(window, shell_cx);
                });
            },
        ));
        items
    }

    fn run_action(
        reply: crate::sessions_source::SourceReply<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |view, window, cx| {
                if let Ok(Err(failure)) = outcome {
                    *view.notice.borrow_mut() = SharedString::from(failure.text);
                }
                view.reload(window, cx);
            });
        })
        .detach();
    }

    fn rebuild_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let matches = |snap: &TunnelSnapshot| {
            query.is_empty()
                || snap.tunnel.name.to_lowercase().contains(&query)
                || snap.tunnel.spec().to_lowercase().contains(&query)
                || snap.via_host.to_lowercase().contains(&query)
        };
        let mut standalone = Vec::new();
        let mut by_host: BTreeMap<String, Vec<TunnelSnapshot>> = BTreeMap::new();
        for snap in &self.snapshots {
            if !matches(snap) {
                continue;
            }
            if snap.tunnel.is_standalone() {
                standalone.push(snap.clone());
            } else {
                by_host
                    .entry(snap.via_host.clone())
                    .or_default()
                    .push(snap.clone());
            }
        }

        let mut items = Vec::new();
        for snap in &standalone {
            items.push(self.standalone_item(snap, cx));
        }
        for (host, group) in &by_host {
            for snap in group {
                items.push(self.session_item(host, snap, cx));
            }
        }
        if items.is_empty() {
            *self.notice.borrow_mut() = SharedString::from(if self.snapshots.is_empty() {
                "No tunnels configured."
            } else {
                "No tunnels match your search."
            });
        } else {
            *self.notice.borrow_mut() = SharedString::default();
        }
        self.popover
            .update(cx, |popover, cx| popover.set_items(items, window, cx));
    }

    fn standalone_item(&self, snap: &TunnelSnapshot, cx: &gpui::App) -> PopoverItem {
        let label = format!("{} \u{b7} {}", snap.tunnel.name, snap.status.label());
        let detail = format_detail(snap);
        let active = snap.status.is_active();
        let toggle_label = if active { "Stop" } else { "Start" };
        let (this_toggle, id_toggle) = (self.this.clone(), snap.tunnel.id.clone());
        let (this_menu, snap_menu, shell_menu) =
            (self.this.clone(), snap.clone(), self.shell.clone());
        PopoverItem::new(label, cx, move |window, cx| {
            let _ = this_toggle.update(cx, |view, view_cx| {
                let reply = if active {
                    view.source.stop(&id_toggle)
                } else {
                    view.source.start(&id_toggle)
                };
                Self::run_action(reply, window, view_cx);
            });
        })
        .with_detail(detail)
        .with_action(toggle_label, &["space"], move |window, cx| {
            let _ = this_menu.update(cx, |view, view_cx| {
                let items = view.context_menu_items(&snap_menu, view_cx);
                let viewport = window.viewport_size();
                let at = gpui::point(viewport.width * 0.5, viewport.height * 0.6);
                let _ = shell_menu.update(view_cx, |shell, shell_cx| {
                    shell.context_menu().update(shell_cx, |menu, menu_cx| {
                        menu.open(
                            snap_menu.tunnel.name.clone(),
                            items,
                            MenuPlacement::Pointer(at),
                            window,
                            menu_cx,
                        );
                    });
                });
            });
        })
    }

    fn session_item(&self, host: &str, snap: &TunnelSnapshot, cx: &gpui::App) -> PopoverItem {
        let local_address = format!("{}:{}", snap.tunnel.listen_host, snap.tunnel.listen_port);
        let shell_copy = self.shell.clone();
        PopoverItem::new(
            format!("Session {host}: {}", snap.tunnel.name),
            cx,
            move |_window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(local_address.clone()));
                let _ = shell_copy.update(cx, |shell, shell_cx| {
                    shell.set_status_note(format!("Copied {local_address}"), shell_cx);
                });
            },
        )
        .with_detail(format_detail(snap))
    }
}

fn format_detail(snap: &TunnelSnapshot) -> String {
    let mut detail = format!("{} via {}", snap.tunnel.spec(), snap.via_host);
    if let Some(secs) = snap.uptime_secs {
        detail.push_str(" \u{b7} up ");
        detail.push_str(&format_uptime(Duration::from_secs(secs)));
    }
    if snap.status == TunnelStatus::Reconnecting && snap.retry_count > 0 {
        let _ = write!(detail, " \u{b7} retry {}", snap.retry_count);
    }
    detail
}

impl Render for TunnelsView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.popover.clone()
    }
}
