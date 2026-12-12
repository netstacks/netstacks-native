//! The menus and drags that arrange tabs and panes: the tab context menu, the
//! pane header and its menu, and the drops that split the terminal area or
//! reorder panes (`docs/06` §10, `docs/00` §16.5 and §16.6).
//!
//! Every menu item is the shared action ([`context_items`]); the only items of
//! their own are the tabs listed by **Add Tab to Split**. Dragging a tab out of
//! the window is not offered (`docs/02` §7): **Move Tab to New Window** is the
//! way.

use gpui::{
    AnyElement, App, Bounds, Context, DragMoveEvent, MouseButton, MouseDownEvent, Pixels, Point,
    Role, SharedString, Window, prelude::*, relative,
};

use super::{EditTarget, LocalTab, PANE_MENU, PaneDrag, PaneDrop, ShellView, TAB_MENU, TabGroup};
use crate::panes::{Direction, Edge};
use crate::skin::{ChromeAction, SidebarDrag, TabDrag, context_items};
use crate::widgets::{ContextMenuItem, DragPreview, MenuPlacement, drop_zone, pane_header};

/// What assistive technology reads for one pane header of a split tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaneHeaderAccessibility {
    /// The pane's id in the window.
    pub pane: u64,
    /// Always [`Role::Group`].
    pub role: Role,
    /// The pane's title, its place in the split and its state.
    pub label: SharedString,
    /// The name of the header as a drag handle.
    pub drag_label: SharedString,
    /// Whether this pane has the keyboard.
    pub focused: bool,
}

impl PaneHeaderAccessibility {
    fn of(tab: &LocalTab, slot: usize, count: usize, focused: bool) -> Self {
        Self {
            pane: tab.id,
            role: Role::Group,
            label: SharedString::from(format!(
                "{}, pane {} of {count}, {}",
                tab.title,
                slot + 1,
                tab.state.label()
            )),
            drag_label: SharedString::from(format!("Drag {} to reorder the panes", tab.title)),
            focused,
        }
    }
}

impl ShellView {
    /// The headers of the selected tab's panes in slot order: empty unless the
    /// tab is split.
    #[must_use]
    pub fn pane_headers(&self, cx: &App) -> Vec<PaneHeaderAccessibility> {
        let Some(group) = self.active_group(cx).filter(|group| group.panes.len() > 1) else {
            return Vec::new();
        };
        group
            .panes
            .iter()
            .enumerate()
            .filter_map(|(slot, pane)| {
                let tab = self.tabs.iter().find(|tab| tab.id == *pane)?;
                Some(PaneHeaderAccessibility::of(
                    tab,
                    slot,
                    group.panes.len(),
                    group.focused == slot,
                ))
            })
            .collect()
    }

    // ----- menus ----------------------------------------------------------------

    /// Open the tab menu at `position`, for the selected tab (a right-click
    /// selects the tab first).
    pub(super) fn open_tab_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.prevent_default();
        let state = self.tab_menu_state(EditTarget::Nothing, window, cx);
        let items = context_items(&TAB_MENU, &state, self.skin);
        self.context_target = Some(EditTarget::Nothing);
        self.context_menu.update(cx, |menu, cx| {
            menu.open("Tab", items, MenuPlacement::Pointer(position), window, cx);
        });
        self.refresh_actions(window, cx);
    }

    /// Open the menu of the pane with id `pane` (see [`Self::pane_headers`]) at
    /// `position`. The pane takes the keyboard first, so the menu acts on it and
    /// gives it the keyboard back.
    pub fn open_pane_menu(
        &mut self,
        pane: u64,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self
            .active_group(cx)
            .and_then(|group| group.panes.iter().position(|id| *id == pane))
        else {
            return;
        };
        self.focus_slot(slot, window, cx);
        window.prevent_default();
        let state = self.action_state(EditTarget::Nothing, window, cx);
        let moves = [
            (Direction::Up, ChromeAction::MovePaneUp),
            (Direction::Down, ChromeAction::MovePaneDown),
            (Direction::Left, ChromeAction::MovePaneLeft),
            (Direction::Right, ChromeAction::MovePaneRight),
        ]
        .into_iter()
        .filter(|(direction, _)| self.neighbor_slot(*direction, cx).is_some())
        .map(|(_, action)| action)
        .collect::<Vec<_>>();
        let skin = self.skin;
        let mut sections = vec![context_items(&[moves.as_slice()], &state, skin)];
        let mut own = context_items(&[PANE_MENU[0]], &state, skin);
        own.push(self.add_to_split_submenu(cx));
        own.extend(context_items(&[PANE_MENU[1]], &state, skin));
        sections.push(own);
        sections.push(context_items(&[PANE_MENU[2]], &state, skin));
        sections.push(context_items(&[PANE_MENU[3]], &state, skin));
        let items = join_sections(sections);
        self.context_target = Some(EditTarget::Nothing);
        self.context_menu.update(cx, |menu, cx| {
            menu.open("Pane", items, MenuPlacement::Pointer(position), window, cx);
        });
        self.refresh_actions(window, cx);
    }

    /// The **Add Tab to Split** submenu: the other tabs that can join the
    /// selected split, disabled when none can.
    fn add_to_split_submenu(&self, cx: &App) -> ContextMenuItem {
        let shell = self.weak_self.clone();
        let entries = self
            .tab_strip
            .read(cx)
            .tabs()
            .iter()
            .filter(|tab| self.can_add_to_split(tab.id, cx))
            .map(|tab| {
                let (id, shell) = (tab.id, shell.clone());
                ContextMenuItem::entry(
                    format!("add-tab-to-split-{id}"),
                    tab.title.clone(),
                    move |window, cx| {
                        let _ =
                            shell.update(cx, |shell, cx| shell.add_tab_to_split(id, window, cx));
                    },
                )
            })
            .collect::<Vec<_>>();
        let enabled = !entries.is_empty();
        ContextMenuItem::submenu("add-tab-to-split", "Add Tab to Split", entries)
            .with_enabled(enabled)
    }

    // ----- the pane header --------------------------------------------------------

    /// The thin header over one pane of a split tab: its state and title. It
    /// is the pane's drag handle, and a right-click opens the pane menu.
    pub(super) fn pane_header(
        &self,
        group: &TabGroup,
        slot: usize,
        tab: &LocalTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let pane = tab.id;
        let focused = group.focused == slot;
        let labels = PaneHeaderAccessibility::of(tab, slot, group.panes.len(), focused);
        let drag = PaneDrag { pane };
        let preview = tab.title.clone();
        pane_header(
            theme,
            focused,
            tab.state.icon(),
            tab.state.color(&theme),
            tab.title.clone(),
        )
        .id(("pane-header", pane))
        .debug_selector(move || format!("pane-header-{pane}"))
        .role(labels.role)
        .aria_label(labels.label)
        .aria_description(labels.drag_label)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _event, window, cx| {
            this.focus_pane(pane, window, cx);
        }))
        .on_drag(drag, move |_drag, _offset, _window, cx| {
            cx.new(|_| DragPreview::new(preview.clone(), theme))
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_pane_menu(pane, event.position, window, cx);
            }),
        )
        .into_any_element()
    }

    /// Give the keyboard to the pane with id `pane` of the selected tab.
    pub(super) fn focus_pane(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slot) = self
            .active_group(cx)
            .and_then(|group| group.panes.iter().position(|id| *id == pane))
        {
            self.focus_slot(slot, window, cx);
        }
    }

    // ----- drops on the panes ------------------------------------------------------

    /// Make the pane cell `pane` listen for dragged tabs and panes.
    pub(super) fn droppable_pane(
        cell: gpui::Stateful<gpui::Div>,
        pane: u64,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        cell.on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<TabDrag>, _window, cx| {
                let dragged = event.drag(cx).id;
                let drop = this.tab_drop_at(dragged, pane, event.bounds, event.event.position, cx);
                this.set_pane_drop(pane, drop, cx);
            }),
        )
        .on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<PaneDrag>, _window, cx| {
                let dragged = event.drag(cx).pane;
                let over = event.bounds.contains(&event.event.position);
                let slot = this
                    .active_group(cx)
                    .and_then(|group| group.panes.iter().position(|id| *id == pane));
                let drop = slot
                    .filter(|_| over && dragged != pane)
                    .map(|slot| PaneDrop::Swap { slot });
                this.set_pane_drop(pane, drop, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |this, event: &DragMoveEvent<SidebarDrag>, _window, cx| {
                this.on_session_drag_over(pane, event, cx);
            },
        ))
        .on_drop(cx.listener(move |this, dragged: &SidebarDrag, window, cx| {
            if let Some((target, drop @ (PaneDrop::Open { .. } | PaneDrop::Split { .. }))) =
                this.pane_drop.take()
                && target == pane
            {
                this.drop_sessions(dragged, drop, window, cx);
            }
        }))
        .on_drop(cx.listener(move |this, dragged: &TabDrag, window, cx| {
            if let Some((target, PaneDrop::Split { slot, edge })) = this.pane_drop.take()
                && target == pane
            {
                this.drop_tab(dragged.id, slot, edge, window, cx);
            }
        }))
        .on_drop(cx.listener(move |this, dragged: &PaneDrag, window, cx| {
            if let Some((target, PaneDrop::Swap { .. })) = this.pane_drop.take()
                && target == pane
            {
                this.swap_panes(dragged.pane, pane, window, cx);
            }
        }))
        // Local files dropped on an SSH terminal upload, after a question.
        .on_drop(
            cx.listener(move |this, paths: &gpui::ExternalPaths, window, cx| {
                this.drop_paths_on_pane(pane, paths.paths().to_vec(), window, cx);
            }),
        )
    }

    /// What dropping tab `dragged` at `position` over the pane `pane` (whose
    /// cell is `bounds`) would do: join the split on the side of the pane the
    /// pointer is nearest, or on the nearest side that a layout exists for.
    fn tab_drop_at(
        &self,
        dragged: u64,
        pane: u64,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &App,
    ) -> Option<PaneDrop> {
        if !bounds.contains(&position) || !self.can_add_to_split(dragged, cx) {
            return None;
        }
        let group = self.active_group(cx)?;
        let slot = group.panes.iter().position(|id| *id == pane)?;
        let across = (position.x - bounds.left()) / bounds.size.width;
        let down = (position.y - bounds.top()) / bounds.size.height;
        let mut sides = [
            (across, Edge::Left),
            (1. - across, Edge::Right),
            (down, Edge::Top),
            (1. - down, Edge::Bottom),
        ];
        sides.sort_by(|a, b| a.0.total_cmp(&b.0));
        sides
            .into_iter()
            .find(|(_, edge)| group.layout.insert(slot, *edge).is_some())
            .map(|(_, edge)| PaneDrop::Split { slot, edge })
    }

    /// Remember what a drop over `pane` would do, or forget it when the
    /// pointer left that pane.
    pub(super) fn set_pane_drop(
        &mut self,
        pane: u64,
        drop: Option<PaneDrop>,
        cx: &mut Context<Self>,
    ) {
        let now = drop.map(|drop| (pane, drop));
        if now.is_some() {
            if now != self.pane_drop {
                self.pane_drop = now;
                cx.notify();
            }
        } else if self.pane_drop.is_some_and(|(over, _)| over == pane) {
            self.pane_drop = None;
            cx.notify();
        }
    }

    /// The drop indicator over the area the drop in progress would fill: the
    /// half the new pane takes, or the pane that would change places.
    pub(super) fn drop_indicator(&self, group: &TabGroup, cx: &App) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            return None;
        }
        let (_, drop) = self.pane_drop?;
        let rect = match drop {
            PaneDrop::Split { slot, edge } => {
                let (layout, index) = group.layout.insert(slot, edge)?;
                layout.rect(index)?
            }
            PaneDrop::Swap { slot } | PaneDrop::Open { slot } => group.layout.rect(slot)?,
        };
        Some(
            drop_zone(self.theme)
                .debug_selector(|| "pane-drop-zone".to_owned())
                .left(relative(rect.x))
                .top(relative(rect.y))
                .w(relative(rect.width))
                .h(relative(rect.height))
                .into_any_element(),
        )
    }
}

/// Join the sections of a menu, a separator between the ones that have items.
fn join_sections(sections: Vec<Vec<ContextMenuItem>>) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();
    for section in sections.into_iter().filter(|section| !section.is_empty()) {
        if !items.is_empty() {
            items.push(ContextMenuItem::separator());
        }
        items.extend(section);
    }
    items
}
