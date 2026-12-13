//! Tabs as groups of panes: splitting, closing, focus between panes, moving a
//! tab to its own window, and saving and restoring the window's tabs.

use std::collections::BTreeMap;

use gpui::{App, Context, Focusable, Pixels, SharedString, Window, WindowBounds};
use nsn_core::ConnectTarget;

use super::{LocalTab, ShellEvent, ShellView, TabGroup};
use crate::layout::{SavedBounds, SavedPane, SavedTab, SavedTarget, SavedWindow};
use crate::panes::{Direction, Edge, PaneLayout};
use crate::skin::{TabConnectionState, TabData};
use crate::titles;

/// Which way a new window's top-left corner moves from the window it came from.
const CASCADE: f32 = 32.0;

/// A tab taken out of one window to be shown in another, with its sessions
/// still running.
pub struct MovedTab {
    layout: PaneLayout,
    focused: usize,
    panes: Vec<LocalTab>,
}

impl MovedTab {
    /// The layout the tab had.
    #[must_use]
    pub const fn layout(&self) -> PaneLayout {
        self.layout
    }

    /// How many panes the tab has.
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }
}

/// What a new window starts with.
pub enum WindowSeed {
    /// One new local-shell tab.
    Fresh,
    /// A tab moved from another window, and where the new window goes.
    Moved {
        /// The tab and its sessions.
        tab: MovedTab,
        /// The bounds for the new window.
        bounds: Option<SavedBounds>,
    },
    /// Tabs restored from the last run.
    Restored(SavedWindow),
    /// Tabs of a saved layout: opened like the last run's, then every pane
    /// connects as Connect All does.
    Layout(SavedWindow),
}

impl WindowSeed {
    /// The bounds the new window should open with, when the seed knows them.
    #[must_use]
    pub const fn bounds(&self) -> Option<SavedBounds> {
        match self {
            Self::Fresh => None,
            Self::Moved { bounds, .. } => *bounds,
            Self::Restored(window) | Self::Layout(window) => window.bounds,
        }
    }
}

/// Opens windows for the shell: a tab moved out of a window needs a new
/// one, and Settings opens the settings window.
pub trait WindowSpawner {
    /// Open a window and fill it from `seed`.
    ///
    /// # Errors
    ///
    /// Returns the seed when no window could be opened, so a moved tab goes
    /// back to the window it came from instead of being lost.
    fn open_window(&self, seed: WindowSeed, cx: &mut App) -> Result<(), WindowSeed>;

    /// Show the settings window: bring it to the front when it is open,
    /// else open it.
    fn open_settings(&self, cx: &mut App);

    /// Show the settings window on `section`.
    fn open_settings_section(&self, _section: crate::settings::Section, cx: &mut App) {
        self.open_settings(cx);
    }

    /// Show the settings window on `target`.
    fn open_settings_target(&self, _target: &crate::settings::SettingsTarget, cx: &mut App) {
        self.open_settings(cx);
    }

    /// Open the saved layout `id` in a new window and connect its tabs.
    fn open_saved_layout(&self, id: &str, cx: &mut App);
}

impl ShellView {
    /// Let the window move tabs into windows of their own.
    ///
    /// Call it once, right after [`ShellView::new`], only when the host can open
    /// windows, and build the action set with [`ActionSet::with_windows`].
    ///
    /// [`ActionSet::with_windows`]: crate::skin::ActionSet::with_windows
    pub fn set_window_spawner(&mut self, spawner: std::rc::Rc<dyn WindowSpawner>) {
        self.spawner = Some(spawner);
    }

    // ----- lookups ------------------------------------------------------------

    /// The group of the selected tab.
    pub(super) fn active_group(&self, cx: &App) -> Option<&TabGroup> {
        let active = self.tab_strip.read(cx).active_id()?;
        self.groups.iter().find(|group| group.id == active)
    }

    /// The id of the focused pane of the selected tab.
    pub(super) fn active_pane_id(&self, cx: &App) -> Option<u64> {
        let group = self.active_group(cx)?;
        group.panes.get(group.focused).copied()
    }

    /// The layout of the selected tab.
    #[must_use]
    pub fn active_layout(&self, cx: &App) -> Option<PaneLayout> {
        self.active_group(cx).map(|group| group.layout)
    }

    /// How many panes the selected tab has.
    #[must_use]
    pub fn active_pane_count(&self, cx: &App) -> usize {
        self.active_group(cx).map_or(0, |group| group.panes.len())
    }

    /// The slot of the focused pane of the selected tab.
    #[must_use]
    pub fn focused_slot(&self, cx: &App) -> Option<usize> {
        self.active_group(cx).map(|group| group.focused)
    }

    /// The terminal of every pane of the selected tab, in slot order.
    #[must_use]
    pub fn active_pane_terminals(&self, cx: &App) -> Vec<gpui::Entity<crate::views::TerminalView>> {
        self.active_group(cx).map_or_else(Vec::new, |group| {
            group
                .panes
                .iter()
                .filter_map(|pane| self.terminal(*pane))
                .collect()
        })
    }

    /// The connection state of every pane of the selected tab, in slot order.
    #[must_use]
    pub fn active_pane_states(&self, cx: &App) -> Vec<TabConnectionState> {
        self.active_group(cx).map_or_else(Vec::new, |group| {
            group
                .panes
                .iter()
                .filter_map(|pane| self.tab_state(*pane))
                .collect()
        })
    }

    /// The number of tabs in the window.
    #[must_use]
    pub fn tab_count(&self) -> usize {
        self.groups.len()
    }

    pub(super) fn group_index_of_pane(&self, pane: u64) -> Option<usize> {
        self.groups
            .iter()
            .position(|group| group.panes.contains(&pane))
    }

    /// Whether the keyboard is in the pane's terminal or its find bar.
    pub(super) fn pane_owns_focus(&self, pane: u64, window: &Window, cx: &App) -> bool {
        self.tabs.iter().any(|tab| {
            let terminal_focus = tab.terminal.read(cx).focus_handle(cx);
            tab.id == pane
                && (window.focused(cx).is_some_and(|focused| {
                    focused == terminal_focus || terminal_focus.contains(&focused, window)
                }) || tab.find.read(cx).owns_focus(window, cx))
        })
    }

    // ----- the strip mirrors the focused pane ----------------------------------

    /// Show the focused pane's title and state on the tab that holds `pane`.
    pub(super) fn sync_strip_for_pane(&mut self, pane: u64, cx: &mut Context<Self>) {
        if let Some(index) = self.group_index_of_pane(pane) {
            self.sync_strip(index, cx);
        }
    }

    fn sync_strip(&mut self, group_index: usize, cx: &mut Context<Self>) {
        let Some(group) = self.groups.get(group_index) else {
            return;
        };
        let id = group.id;
        let Some(tab) = group
            .panes
            .get(group.focused)
            .and_then(|pane| self.tabs.iter().find(|tab| tab.id == *pane))
        else {
            return;
        };
        let (state, detail) = (tab.state, tab.detail.clone());
        let multi_send = group.panes.iter().any(|pane| self.is_multi_send(*pane));
        self.tab_strip.update(cx, |strip, cx| {
            strip.set_state(id, state, detail, cx);
            strip.set_multi_send(id, multi_send, cx);
        });
        self.sync_titles(cx);
        self.sync_sidebar_states(cx);
    }

    /// Give every tab its focused pane's name, with a number after any name an
    /// earlier tab already shows, so no two tabs read the same (`docs/06` §10).
    pub(super) fn sync_titles(&mut self, cx: &mut Context<Self>) {
        let named = self
            .tab_strip
            .read(cx)
            .tabs()
            .iter()
            .filter_map(|data| {
                let group = self.groups.iter().find(|group| group.id == data.id)?;
                let pane = group.panes.get(group.focused)?;
                let tab = self.tabs.iter().find(|tab| tab.id == *pane)?;
                Some((data.id, tab.title.to_string()))
            })
            .collect::<Vec<_>>();
        let titles = named
            .iter()
            .map(|(_, title)| title.clone())
            .collect::<Vec<_>>();
        let shown = titles::distinct(&titles);
        self.tab_strip.update(cx, |strip, cx| {
            for ((id, _), title) in named.iter().zip(shown) {
                if strip
                    .tabs()
                    .iter()
                    .any(|tab| tab.id == *id && tab.title.as_ref() != title)
                {
                    strip.set_title(*id, title.into(), cx);
                }
            }
        });
    }

    /// Show on each saved session's sidebar row the state of the pane that has
    /// it open; the most advanced state wins when several do.
    pub(super) fn sync_sidebar_states(&mut self, cx: &mut Context<Self>) {
        let Some(sidebar) = self.sidebar() else {
            return;
        };
        let mut states = BTreeMap::new();
        for tab in &self.tabs {
            if let ConnectTarget::Saved { id, .. } = &tab.target {
                let key = SharedString::from(id.clone());
                let current = states.get(&key).copied();
                if current.is_none_or(|current| state_rank(tab.state) > state_rank(current)) {
                    states.insert(key, tab.state);
                }
            }
        }
        sidebar.update(cx, |sidebar, cx| sidebar.set_states(states, cx));
    }

    /// What the strip shows for a tab of `panes`: the focused pane's title and state.
    fn tab_data_of(&self, id: u64, panes: &[u64], focused: usize) -> Option<TabData> {
        let tab = panes
            .get(focused)
            .and_then(|pane| self.tabs.iter().find(|tab| tab.id == *pane))?;
        Some(TabData {
            detail: tab.detail.clone(),
            multi_send: panes.iter().any(|pane| self.is_multi_send(*pane)),
            ..TabData::new(id, tab.title.clone(), tab.state)
        })
    }

    /// A tab id that no tab or pane of this window has.
    pub(super) fn fresh_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.saturating_add(1);
        id
    }

    /// Add a one-pane tab for `pane` at `index`, leaving the selection alone.
    fn insert_group(&mut self, index: usize, id: u64, pane: u64, cx: &mut Context<Self>) {
        let Some(data) = self.tab_data_of(id, &[pane], 0) else {
            return;
        };
        let index = index.min(self.groups.len());
        let strip_index = self.strip_index_after(index, cx);
        self.groups.insert(
            index,
            TabGroup {
                id,
                layout: PaneLayout::Single,
                panes: vec![pane],
                focused: 0,
            },
        );
        self.tab_strip
            .update(cx, |strip, cx| strip.insert(data, strip_index, cx));
    }

    /// Add a tab for already-made panes and select it.
    pub(super) fn add_group(
        &mut self,
        id: u64,
        layout: PaneLayout,
        panes: Vec<u64>,
        focused: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.tab_data_of(id, &panes, focused) else {
            return;
        };
        self.groups.push(TabGroup {
            id,
            layout,
            panes,
            focused,
        });
        self.tab_strip.update(cx, |strip, cx| strip.add(data, cx));
        self.sync_titles(cx);
        self.sync_sidebar_states(cx);
    }

    // ----- focus between panes -------------------------------------------------

    /// A pane's terminal took the keyboard: it is the tab's focused pane now.
    pub(super) fn note_pane_focused(
        &mut self,
        pane: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.group_index_of_pane(pane) else {
            return;
        };
        let Some(slot) = self.groups[index].panes.iter().position(|id| *id == pane) else {
            return;
        };
        if self.groups[index].focused != slot {
            self.groups[index].focused = slot;
            self.sync_strip(index, cx);
            self.refresh_actions(window, cx);
            cx.emit(ShellEvent::LayoutChanged);
            cx.notify();
        }
    }

    /// Give the keyboard to the pane in `slot` of the selected tab.
    pub fn focus_slot(&mut self, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        let Some(index) = self.groups.iter().position(|group| group.id == active) else {
            return;
        };
        if slot >= self.groups[index].panes.len() {
            return;
        }
        self.groups[index].focused = slot;
        self.sync_strip(index, cx);
        self.focus_active_terminal_unchecked(window, cx);
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    pub(super) fn focus_neighbor(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(slot) = self.neighbor_slot(direction, cx) {
            self.focus_slot(slot, window, cx);
        }
    }

    /// The slot next to the focused pane in `direction`.
    pub(super) fn neighbor_slot(&self, direction: Direction, cx: &App) -> Option<usize> {
        let group = self.active_group(cx)?;
        group.layout.neighbor(group.focused, direction)
    }

    // ----- splitting and closing ----------------------------------------------

    /// Whether the selected tab can become `layout` without closing a pane.
    pub(super) fn can_split(&self, layout: PaneLayout, cx: &App) -> bool {
        // A playback tab is read-only: it does not split.
        if self
            .active_pane_id(cx)
            .is_some_and(|pane| self.is_playback(pane))
        {
            return false;
        }
        self.active_group(cx)
            .is_some_and(|group| group.layout.can_become(group.panes.len(), layout))
    }

    /// Rearrange the selected tab into `layout`, opening a pane for each new
    /// slot. A new pane opens the same target as the focused one, in a fresh
    /// session, and takes the keyboard.
    pub(super) fn split(
        &mut self,
        layout: PaneLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_split(layout, cx) {
            return;
        }
        let Some(active) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        let Some(index) = self.groups.iter().position(|group| group.id == active) else {
            return;
        };
        let Some(source) = self
            .active_pane_id(cx)
            .and_then(|id| self.tabs.iter().find(|tab| tab.id == id))
        else {
            return;
        };
        let (target, title, program) = (
            source.target.clone(),
            source.default_title.clone(),
            source.program.clone(),
        );
        let wanted = layout
            .slots()
            .saturating_sub(self.groups[index].panes.len());
        let mut created = Vec::new();
        for _ in 0..wanted {
            let (id, model) =
                self.create_pane(target.clone(), title.clone(), program.clone(), window, cx);
            created.push((id, model));
        }
        let newest = created.last().map(|(id, _)| *id);
        self.groups[index]
            .panes
            .extend(created.iter().map(|(id, _)| *id));
        self.groups[index].layout = layout;
        if let Some(slot) =
            newest.and_then(|id| self.groups[index].panes.iter().position(|pane| *pane == id))
        {
            self.groups[index].focused = slot;
        }
        for (id, model) in created {
            self.start_session(id, model, window, cx);
        }
        self.sync_strip(index, cx);
        self.focus_active_terminal_unchecked(window, cx);
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    /// Close the focused pane of the selected tab, which has at least two.
    pub(super) fn close_focused_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        let Some(index) = self.groups.iter().position(|group| group.id == active) else {
            return;
        };
        if self.groups[index].panes.len() < 2 {
            return;
        }
        let slot = self.groups[index].focused;
        let pane = self.groups[index].panes.remove(slot);
        self.groups[index].layout = self.groups[index].layout.after_close(slot);
        self.groups[index].focused = slot.min(self.groups[index].panes.len() - 1);
        self.drop_prompts_of(pane, window, cx);
        self.tabs.retain(|tab| tab.id != pane);
        self.sync_strip(index, cx);
        self.focus_active_terminal_unchecked(window, cx);
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    // ----- arranging tabs and panes ---------------------------------------------

    /// The index in [`Self::groups`] of the selected tab.
    fn active_index(&self, cx: &App) -> Option<usize> {
        let active = self.tab_strip.read(cx).active_id()?;
        self.groups.iter().position(|group| group.id == active)
    }

    /// Show the arrangement's result: the strip, the keyboard, the menus and
    /// the saved layout.
    fn arranged(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_strip(index, cx);
        self.sync_titles(cx);
        self.sync_sidebar_states(cx);
        self.focus_active_terminal_unchecked(window, cx);
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    /// The strip moved a tab: put its panes in the same place.
    pub(super) fn on_group_moved(&mut self, cx: &mut Context<Self>) {
        self.follow_strip_order(cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    /// Open another tab to the same targets as the selected one, next to it,
    /// each pane on a fresh session.
    pub(super) fn duplicate_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index(cx) else {
            return;
        };
        let Some(recipe) = self.recipe_of(&self.groups[index]) else {
            return;
        };
        let next = self.strip_index_after(index + 1, cx);
        if let Some(id) = self.open_recipe(recipe, window, cx) {
            self.tab_strip
                .update(cx, |strip, cx| strip.move_to(id, next, cx));
        }
    }

    /// Move the selected tab one place left (`step` -1) or right (1) in the
    /// strip, as a drag would; it stays selected.
    pub(super) fn move_active_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        let strip = self.tab_strip.read(cx);
        let Some(active) = strip.active_id() else {
            return;
        };
        let Some(to) = strip
            .tabs()
            .iter()
            .position(|tab| tab.id == active)
            .and_then(|from| from.checked_add_signed(step))
        else {
            return;
        };
        self.tab_strip
            .update(cx, |strip, cx| strip.move_to(active, to, cx));
    }

    /// Close every tab but the selected one.
    pub(super) fn close_other_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        let others = self
            .tab_strip
            .read(cx)
            .tabs()
            .iter()
            .map(|tab| tab.id)
            .filter(|id| *id != active)
            .collect::<Vec<_>>();
        for id in others.into_iter().rev() {
            self.tab_strip.update(cx, |strip, cx| strip.close(id, cx));
        }
    }

    /// Swap the focused pane with its neighbour in `direction`; the keyboard
    /// stays with the pane that moved.
    pub(super) fn move_pane(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(index), Some(other)) = (self.active_index(cx), self.neighbor_slot(direction, cx))
        else {
            return;
        };
        let group = &mut self.groups[index];
        group.panes.swap(group.focused, other);
        group.focused = other;
        self.arranged(index, window, cx);
    }

    /// Swap two panes of the selected tab; the focused pane stays focused.
    pub(super) fn swap_panes(
        &mut self,
        first: u64,
        second: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.active_index(cx) else {
            return;
        };
        let group = &mut self.groups[index];
        let (Some(a), Some(b)) = (
            group.panes.iter().position(|pane| *pane == first),
            group.panes.iter().position(|pane| *pane == second),
        ) else {
            return;
        };
        let focused = group.panes[group.focused];
        group.panes.swap(a, b);
        group.focused = group
            .panes
            .iter()
            .position(|pane| *pane == focused)
            .unwrap_or(0);
        self.arranged(index, window, cx);
    }

    /// Take the focused pane out of the split into a tab of its own, which
    /// opens next to the split and leaves the selection where it is.
    pub(super) fn remove_from_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index(cx) else {
            return;
        };
        if self.groups[index].panes.len() < 2 {
            return;
        }
        let slot = self.groups[index].focused;
        let pane = self.groups[index].panes.remove(slot);
        self.groups[index].layout = self.groups[index].layout.after_close(slot);
        self.groups[index].focused = slot.min(self.groups[index].panes.len() - 1);
        let id = self.fresh_id();
        self.insert_group(index + 1, id, pane, cx);
        self.arranged(index, window, cx);
    }

    /// Turn every pane of the selected split into a tab of its own. The
    /// focused pane keeps the selected tab; the others follow it in order.
    pub(super) fn exit_split_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index(cx) else {
            return;
        };
        if self.groups[index].panes.len() < 2 {
            return;
        }
        let group = &mut self.groups[index];
        let kept = group.panes.remove(group.focused);
        let others = std::mem::replace(&mut group.panes, vec![kept]);
        group.layout = PaneLayout::Single;
        group.focused = 0;
        for (offset, pane) in others.into_iter().enumerate() {
            let id = self.fresh_id();
            self.insert_group(index + 1 + offset, id, pane, cx);
        }
        self.arranged(index, window, cx);
    }

    /// Whether tab `source` can join the selected tab's split as one more
    /// pane: it is another tab with one pane, and the split has room.
    pub(super) fn can_add_to_split(&self, source: u64, cx: &App) -> bool {
        let Some(active) = self.active_group(cx) else {
            return false;
        };
        active.id != source
            && active.layout.slots() < 3
            && self
                .groups
                .iter()
                .any(|group| group.id == source && group.panes.len() == 1)
    }

    /// Add tab `source` to the selected split, after its last pane.
    pub(super) fn add_tab_to_split(
        &mut self,
        source: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(placement) = self
            .active_group(cx)
            .and_then(|group| group.layout.append())
        else {
            return;
        };
        self.join_tab(source, placement, window, cx);
    }

    /// Add tab `source` to the selected tab on `edge` of the pane in `slot`.
    pub(super) fn drop_tab(
        &mut self,
        source: u64,
        slot: usize,
        edge: Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(placement) = self
            .active_group(cx)
            .and_then(|group| group.layout.insert(slot, edge))
        else {
            return;
        };
        self.join_tab(source, placement, window, cx);
    }

    /// Move the one pane of tab `source` into the selected tab, which takes
    /// `placement`'s layout with the pane at its position. The new pane takes
    /// the keyboard; its session keeps running.
    fn join_tab(
        &mut self,
        source: u64,
        placement: (PaneLayout, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_add_to_split(source, cx) {
            return;
        }
        let Some(active) = self.tab_strip.read(cx).active_id() else {
            return;
        };
        let Some(from) = self.groups.iter().position(|group| group.id == source) else {
            return;
        };
        let moved = self.groups.remove(from);
        self.tab_strip.update(cx, |strip, cx| {
            strip.detach(source, cx);
            strip.select(active, cx);
        });
        let Some(index) = self.groups.iter().position(|group| group.id == active) else {
            return;
        };
        let (layout, position) = placement;
        let group = &mut self.groups[index];
        let position = position.min(group.panes.len());
        group.panes.splice(position..position, moved.panes);
        group.layout = layout;
        group.focused = position;
        self.arranged(index, window, cx);
    }

    // ----- moving a tab to a window of its own ---------------------------------

    /// Whether the selected tab can move to a new window: the host can open one,
    /// another tab stays behind, and nothing waits for an answer from the tab.
    pub(super) fn can_pop_out(&self, cx: &App) -> bool {
        self.spawner.is_some()
            && self.groups.len() > 1
            && self.dialog.is_none()
            && !self.paste_modal.read(cx).is_open()
            && self.active_group(cx).is_some_and(|group| {
                group
                    .panes
                    .iter()
                    .all(|pane| self.tab_state(*pane) != Some(TabConnectionState::Prompting))
            })
            && !self
                .active_pane_id(cx)
                .is_some_and(|pane| self.is_playback(pane))
    }

    /// Move the selected tab, with its panes and their running sessions, to a
    /// new window.
    pub(super) fn pop_out_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_pop_out(cx) {
            return;
        }
        let (Some(spawner), Some(active)) =
            (self.spawner.clone(), self.tab_strip.read(cx).active_id())
        else {
            return;
        };
        let bounds = Some(Self::cascaded_bounds(window));
        let Some(moved) = self.detach_group(active, window, cx) else {
            return;
        };
        let seed = WindowSeed::Moved { tab: moved, bounds };
        if let Err(seed) = spawner.open_window(seed, cx)
            && let WindowSeed::Moved { tab, .. } = seed
        {
            self.adopt(tab, window, cx);
            // Selecting the tab again clears the note, so it is set after that.
            cx.defer_in(window, |shell, _window, cx| {
                shell.note = Some(SharedString::new_static(
                    "The new window could not be opened",
                ));
                cx.notify();
            });
        }
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    /// Take a tab out of this window without ending its sessions.
    fn detach_group(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<MovedTab> {
        let position = self.groups.iter().position(|group| group.id == id)?;
        let group = self.groups.remove(position);
        let had_focus = group
            .panes
            .iter()
            .any(|pane| self.pane_owns_focus(*pane, window, cx));
        let mut panes = Vec::new();
        for id in &group.panes {
            if let Some(index) = self.tabs.iter().position(|tab| tab.id == *id) {
                let mut pane = self.tabs.remove(index);
                // The new window listens for this pane; this window stops.
                pane.subscriptions.clear();
                pane.multi_send = false;
                *pane.route.borrow_mut() = None;
                panes.push(pane);
            }
        }
        self.tab_strip.update(cx, |strip, cx| strip.detach(id, cx));
        self.sync_titles(cx);
        self.sync_sidebar_states(cx);
        if had_focus {
            self.focus_active_terminal_unchecked(window, cx);
        }
        Some(MovedTab {
            layout: group.layout,
            focused: group.focused,
            panes,
        })
    }

    /// Show a tab taken from another window, or put one back, and select it.
    ///
    /// The tab's panes get ids of this window, and their sessions report here
    /// from now on.
    pub fn adopt(&mut self, moved: MovedTab, window: &mut Window, cx: &mut Context<Self>) {
        let MovedTab {
            layout,
            focused,
            panes,
        } = moved;
        let mut ids = Vec::new();
        for mut pane in panes {
            let id = self.next_tab_id;
            self.next_tab_id = self.next_tab_id.saturating_add(1);
            pane.id = id;
            pane.subscriptions = Self::wire_pane(id, &pane.terminal, &pane.find, window, cx);
            *pane.route.borrow_mut() = window
                .window_handle()
                .downcast::<Self>()
                .map(|handle| (handle, id));
            ids.push(id);
            self.tabs.push(pane);
        }
        let group_id = ids.first().copied().unwrap_or(self.next_tab_id);
        let focused = focused.min(ids.len().saturating_sub(1));
        self.add_group(group_id, layout, ids, focused, cx);
        self.focus_active_terminal_unchecked(window, cx);
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    fn cascaded_bounds(window: &Window) -> SavedBounds {
        let bounds = window_bounds(window);
        SavedBounds {
            x: bounds.x + CASCADE,
            y: bounds.y + CASCADE,
            maximized: false,
            ..bounds
        }
    }

    // ----- saving and restoring ------------------------------------------------

    /// The window's tabs and bounds as they are now, for the layout kept
    /// between runs. A tab whose panes cannot all be reopened is left out.
    #[must_use]
    pub fn layout_snapshot(&self, window: &Window, cx: &App) -> SavedWindow {
        let active = self.tab_strip.read(cx).active_id();
        let mut tabs = Vec::new();
        let mut selected = 0;
        for group in &self.groups {
            let panes = group
                .panes
                .iter()
                .filter_map(|id| self.tabs.iter().find(|tab| tab.id == *id))
                .map(|tab| {
                    SavedTarget::from_target(&tab.target).map(|target| SavedPane {
                        title: tab.title.to_string(),
                        target,
                        zoom: tab.terminal.read(cx).zoom(),
                    })
                })
                .collect::<Option<Vec<_>>>();
            let Some(panes) = panes.filter(|panes| panes.len() == group.panes.len()) else {
                continue;
            };
            if Some(group.id) == active {
                selected = tabs.len();
            }
            tabs.push(SavedTab {
                layout: group.layout.name().to_owned(),
                focused: group.focused,
                panes,
            });
        }
        SavedWindow {
            bounds: Some(window_bounds(window)),
            active: selected,
            tabs,
        }
    }

    /// Open the saved tabs, every pane disconnected.
    ///
    /// Nothing connects until the user chooses **Reconnect** on a pane, and a
    /// local shell comes back as a closed tab like the others.
    pub fn restore(&mut self, saved: &SavedWindow, window: &mut Window, cx: &mut Context<Self>) {
        let mut selected = None;
        for (position, tab) in saved.tabs.iter().enumerate() {
            let Some(layout) = tab.pane_layout() else {
                continue;
            };
            let mut ids = Vec::new();
            for pane in &tab.panes {
                let (id, _model) = self.create_pane(
                    pane.target.to_target(),
                    pane.title.clone(),
                    None,
                    window,
                    cx,
                );
                if let Some(restored) = self.tabs.iter_mut().find(|candidate| candidate.id == id) {
                    restored.state = TabConnectionState::Closed;
                    restored.detail = Some(RESTORED_DETAIL.into());
                }
                if pane.zoom != 0
                    && let Some(terminal) = self.terminal(id)
                {
                    terminal.update(cx, |terminal, cx| terminal.set_zoom(pane.zoom, cx));
                }
                ids.push(id);
            }
            let group_id = ids.first().copied().unwrap_or(self.next_tab_id);
            self.add_group(group_id, layout, ids, tab.focused, cx);
            if position == saved.active {
                selected = Some(group_id);
            }
        }
        if let Some(id) = selected {
            self.tab_strip.update(cx, |strip, cx| strip.select(id, cx));
        }
        self.refresh_actions(window, cx);
        cx.emit(ShellEvent::LayoutChanged);
        cx.notify();
    }

    /// Open a saved layout's tabs, then connect every pane as Connect All
    /// does: each reconnects like a tab the user chose Reconnect on.
    fn open_layout(&mut self, saved: &SavedWindow, window: &mut Window, cx: &mut Context<Self>) {
        self.restore(saved, window, cx);
        let panes: Vec<u64> = self.tabs.iter().map(|tab| tab.id).collect();
        for pane in panes {
            self.reconnect(pane, window, cx);
        }
    }

    /// Fill an empty window from `seed`.
    pub fn populate(&mut self, seed: WindowSeed, window: &mut Window, cx: &mut Context<Self>) {
        match seed {
            WindowSeed::Fresh => {
                self.new_local_tab(None, window, cx);
            }
            WindowSeed::Moved { tab, .. } => self.adopt(tab, window, cx),
            WindowSeed::Restored(saved) => self.restore(&saved, window, cx),
            WindowSeed::Layout(saved) => self.open_layout(&saved, window, cx),
        }
        self.refresh_actions(window, cx);
        // Typing works right after launch, with no click.
        self.focus_terminal_if_unclaimed(window, cx);
    }
}

/// What a pane's banner says before the user reconnects it.
const RESTORED_DETAIL: &str = "Not connected. Restored from your last session";

/// The window's bounds as the layout saves them, in logical pixels.
fn window_bounds(window: &Window) -> SavedBounds {
    let (bounds, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, false),
        WindowBounds::Maximized(bounds) => (bounds, true),
    };
    SavedBounds {
        x: pixels(bounds.origin.x),
        y: pixels(bounds.origin.y),
        width: pixels(bounds.size.width),
        height: pixels(bounds.size.height),
        maximized,
    }
}

fn pixels(value: Pixels) -> f32 {
    f32::from(value)
}

/// How far along a session is, so a sidebar row shows its best pane.
const fn state_rank(state: TabConnectionState) -> u8 {
    match state {
        TabConnectionState::Closed => 0,
        TabConnectionState::Failed => 1,
        // Waiting to try again is better news than a dead session, and less
        // far along than one already opening.
        TabConnectionState::Reconnecting => 2,
        TabConnectionState::Connecting => 3,
        TabConnectionState::Prompting => 4,
        TabConnectionState::Connected => 5,
        // A document has no session; it never outranks one.
        TabConnectionState::Document => 6,
    }
}
