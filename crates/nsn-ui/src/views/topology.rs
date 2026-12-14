//! The topology tab (`docs/12` M3-T10, T11): the topology's name and what it
//! holds, with the toolbar of layout direction, Save and Export.
//!
//! The map itself is T12; until then the tab says "No preview yet" with the
//! count of devices and links. The view reads the file when it opens and holds
//! the version it read, which a later write presents so a file changed on disk
//! is never overwritten. A topology that discovery made is **unsaved**: it lives
//! in this view only, and is never written to disk, the database or a temporary
//! file until the user saves it.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Role, ScrollHandle,
    SharedString, Window, div, prelude::*,
};
use nsn_topology::export::{Format, Scale};
use nsn_topology::{Direction, FileVersion, Topology, TopologyLocation, place};

use crate::tokens::Theme;
use crate::topology_source::TopologySource;
use crate::widgets::{
    Bar, Button, ButtonVariant, ContextMenu, ContextMenuItem, EmptyState, IconName, MenuPlacement,
    TextRole, text,
};

/// What the tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopologyState {
    /// The file is being read.
    Loading,
    /// The file was read.
    Ready {
        /// The diagram's name.
        name: String,
        /// How many devices it holds.
        devices: usize,
        /// How many links it holds.
        links: usize,
    },
    /// The file could not be read; the text says why.
    Failed(String),
}

/// What the tab asks the shell for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopologyEvent {
    /// **Save topology** was chosen on an unsaved topology: ask for its name.
    SaveRequested,
}

/// The topology tab's content.
pub struct TopologyView {
    theme: Theme,
    location: Option<TopologyLocation>,
    state: TopologyState,
    version: Option<FileVersion>,
    topology: Option<Topology>,
    unsaved: bool,
    direction: Direction,
    source: Rc<dyn TopologySource>,
    export_menu: Entity<ContextMenu>,
    layout_menu: Entity<ContextMenu>,
    export_bounds: ScrollHandle,
    layout_bounds: ScrollHandle,
    notice: Option<String>,
    focus: FocusHandle,
}

/// The PNG scales the Export menu offers.
const SCALES: [(Scale, &str); 2] = [
    (Scale::X1, "Export as PNG (1\u{d7})\u{2026}"),
    (Scale::X2, "Export as PNG (2\u{d7})\u{2026}"),
];

impl TopologyView {
    /// Open the tab over `location` and read it through `source`.
    pub fn new(
        theme: Theme,
        location: TopologyLocation,
        source: &Rc<dyn TopologySource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reply = source.read(location.clone());
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |view, cx| view.loaded(outcome, cx));
        })
        .detach();
        Self::build(
            theme,
            Some(location),
            TopologyState::Loading,
            None,
            source,
            cx,
        )
    }

    /// Open the tab over a topology that has no file yet: what discovery made.
    /// It stays in memory, marked **Unsaved**, until [`TopologyView::saved`].
    pub fn unsaved(
        theme: Theme,
        topology: Topology,
        source: &Rc<dyn TopologySource>,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = Self::ready(&topology);
        let mut view = Self::build(theme, None, state, Some(topology), source, cx);
        view.unsaved = true;
        view
    }

    fn build(
        theme: Theme,
        location: Option<TopologyLocation>,
        state: TopologyState,
        topology: Option<Topology>,
        source: &Rc<dyn TopologySource>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            theme,
            location,
            state,
            version: None,
            topology,
            unsaved: false,
            direction: Direction::default(),
            source: Rc::clone(source),
            export_menu: cx.new(|menu_cx| ContextMenu::new("topology-export-menu", theme, menu_cx)),
            layout_menu: cx.new(|menu_cx| ContextMenu::new("topology-layout-menu", theme, menu_cx)),
            export_bounds: ScrollHandle::new(),
            layout_bounds: ScrollHandle::new(),
            notice: None,
            focus: cx.focus_handle(),
        }
    }

    fn ready(topology: &Topology) -> TopologyState {
        TopologyState::Ready {
            name: topology.name.clone(),
            devices: topology.devices.len(),
            links: topology.links.len(),
        }
    }

    fn loaded(
        &mut self,
        outcome: Result<
            Result<nsn_topology::LoadedTopology, crate::sessions_source::SourceFailure>,
            tokio::sync::oneshot::error::RecvError,
        >,
        cx: &mut Context<Self>,
    ) {
        self.state = match outcome {
            Ok(Ok(loaded)) => {
                self.version = Some(loaded.version);
                let state = Self::ready(&loaded.topology);
                self.topology = Some(loaded.topology);
                state
            }
            Ok(Err(failure)) => TopologyState::Failed(failure.text),
            Err(_) => TopologyState::Failed("The topology library did not answer".to_owned()),
        };
        cx.notify();
    }

    /// What the tab shows now.
    #[must_use]
    pub const fn state(&self) -> &TopologyState {
        &self.state
    }

    /// The topology moved in the library: follow it.
    pub fn set_location(&mut self, location: TopologyLocation) {
        self.location = Some(location);
    }

    /// Where the topology lives, or `None` while it is unsaved.
    #[must_use]
    pub const fn location(&self) -> Option<&TopologyLocation> {
        self.location.as_ref()
    }

    /// What the file held when the tab read it.
    #[must_use]
    pub const fn version(&self) -> Option<FileVersion> {
        self.version
    }

    /// Whether the topology is in memory only.
    #[must_use]
    pub const fn is_unsaved(&self) -> bool {
        self.unsaved
    }

    /// The direction devices without a position are laid out in.
    #[must_use]
    pub const fn direction(&self) -> Direction {
        self.direction
    }

    /// The name of the topology, once read.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.topology
            .as_ref()
            .map(|topology| topology.name.as_str())
    }

    /// The topology as it would be saved: devices without a position placed in
    /// the chosen direction. `None` until it is read.
    #[must_use]
    pub fn topology_to_save(&self) -> Option<Topology> {
        let mut topology = self.topology.clone()?;
        place(&mut topology, self.direction);
        Some(topology)
    }

    /// The topology was written at `location`: it is no longer unsaved. The file
    /// is read again, so the tab shows what is on disk and holds its version.
    pub fn saved(&mut self, location: TopologyLocation, cx: &mut Context<Self>) {
        let reply = self.source.read(location.clone());
        self.location = Some(location);
        self.unsaved = false;
        cx.spawn(async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |view, cx| view.loaded(outcome, cx));
        })
        .detach();
        cx.notify();
    }

    /// Lay devices that have no position out in `direction`.
    pub fn set_direction(&mut self, direction: Direction, cx: &mut Context<Self>) {
        self.direction = direction;
        cx.notify();
    }

    /// Change the theme.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.export_menu
            .update(cx, |menu, menu_cx| menu.set_theme(theme, menu_cx));
        self.layout_menu
            .update(cx, |menu, menu_cx| menu.set_theme(theme, menu_cx));
        cx.notify();
    }

    /// The Export menu, for tests and the gallery.
    #[must_use]
    pub fn export_menu(&self) -> Entity<ContextMenu> {
        self.export_menu.clone()
    }

    /// The layout direction menu, for tests and the gallery.
    #[must_use]
    pub fn layout_menu(&self) -> Entity<ContextMenu> {
        self.layout_menu.clone()
    }

    /// What the last export said, if it has run.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    // ----- the menus ----------------------------------------------------------------

    /// Open the Export menu under its button.
    pub fn open_export_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let mut items = vec![
            Self::export_entry(
                "topology-export-drawio",
                "Export as draw.io\u{2026}",
                Format::Drawio,
                &view,
            ),
            Self::export_entry(
                "topology-export-svg",
                "Export as SVG\u{2026}",
                Format::Svg,
                &view,
            ),
        ];
        for (scale, label) in SCALES {
            let id = format!("topology-export-png-{}", scale.times());
            items.push(Self::export_entry(id, label, Format::Png(scale), &view));
        }
        items.push(Self::export_entry(
            "topology-export-json",
            "Export as JSON\u{2026}",
            Format::Json,
            &view,
        ));
        let anchor = self.export_bounds.bounds();
        self.export_menu.update(cx, |menu, menu_cx| {
            menu.open(
                "Export",
                items,
                MenuPlacement::Below(anchor),
                window,
                menu_cx,
            );
        });
    }

    fn export_entry(
        id: impl Into<SharedString>,
        label: &'static str,
        format: Format,
        view: &gpui::WeakEntity<Self>,
    ) -> ContextMenuItem {
        let view = view.clone();
        ContextMenuItem::entry(id, label, move |window, cx| {
            let _ = view.update(cx, |view, cx| view.export(format, window, cx));
        })
    }

    /// Open the layout direction menu under its button.
    pub fn open_layout_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let entry = |id: &'static str, label: &'static str, direction: Direction| {
            let view = view.clone();
            ContextMenuItem::entry(id, label, move |_window, cx| {
                let _ = view.update(cx, |view, cx| view.set_direction(direction, cx));
            })
            .with_checked(self.direction == direction)
        };
        let items = vec![
            entry(
                "topology-layout-down",
                "Top to bottom",
                Direction::TopToBottom,
            ),
            entry(
                "topology-layout-right",
                "Left to right",
                Direction::LeftToRight,
            ),
        ];
        let anchor = self.layout_bounds.bounds();
        self.layout_menu.update(cx, |menu, menu_cx| {
            menu.open(
                "Layout direction",
                items,
                MenuPlacement::Below(anchor),
                window,
                menu_cx,
            );
        });
    }

    // ----- export and save ----------------------------------------------------------

    /// Ask where to write the topology in `format`, then write it.
    pub fn export(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.name().map(str::to_owned) else {
            return;
        };
        let start = std::env::home_dir().unwrap_or_default();
        let suggested = format!("{name}.{}", format.extension());
        let picked = cx.prompt_for_new_path(&start, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| view.export_to(format, path, cx));
        })
        .detach();
    }

    /// Write the topology to `path` in `format`, off the UI thread, and say how
    /// it went. A name with no extension gets the format's.
    pub fn export_to(&mut self, format: Format, mut path: PathBuf, cx: &mut Context<Self>) {
        let Some(topology) = self.topology.clone() else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(format.extension());
        }
        let shown = path.display().to_string();
        let reply = self.source.export(topology, format, self.direction, path);
        cx.spawn(async move |this, cx| {
            let notice = match reply.await {
                Ok(Ok(())) => format!("Exported to {shown}"),
                Ok(Err(failure)) => failure.text,
                Err(_) => "The export did not finish.".to_owned(),
            };
            let _ = this.update(cx, |view, cx| {
                view.notice = Some(notice);
                cx.notify();
            });
        })
        .detach();
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let ready = matches!(self.state, TopologyState::Ready { .. });
        let direction = match self.direction {
            Direction::TopToBottom => "Top to bottom",
            Direction::LeftToRight => "Left to right",
        };
        let layout_bounds = self.layout_bounds.clone();
        let export_bounds = self.export_bounds.clone();
        let mut bar = Bar::new("topology-toolbar", Role::Toolbar, "Topology", theme);
        if self.unsaved {
            bar = bar
                .child(
                    Button::icon_label("topology-save", IconName::Download, "Save topology", theme)
                        .variant(ButtonVariant::Primary)
                        .on_click(cx.listener(|_this, _event, _window, cx| {
                            cx.emit(TopologyEvent::SaveRequested);
                        })),
                )
                .child(text(TextRole::Caption, theme, "Unsaved"));
        }
        bar.spacer()
            .child(
                Button::icon_label(
                    "topology-layout",
                    IconName::Split,
                    format!("Layout: {direction}"),
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .trailing_icon(IconName::ChevronDown)
                .enabled(ready)
                .hook(move |element| element.track_scroll(&layout_bounds))
                .on_click(
                    cx.listener(|this, _event, window, cx| this.open_layout_menu(window, cx)),
                ),
            )
            .child(
                Button::icon_label("topology-export", IconName::Upload, "Export", theme)
                    .variant(ButtonVariant::Quiet)
                    .trailing_icon(IconName::ChevronDown)
                    .enabled(ready)
                    .hook(move |element| element.track_scroll(&export_bounds))
                    .on_click(
                        cx.listener(|this, _event, window, cx| this.open_export_menu(window, cx)),
                    ),
            )
    }
}

impl EventEmitter<TopologyEvent> for TopologyView {}

impl Focusable for TopologyView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl Render for TopologyView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let panel = match &self.state {
            TopologyState::Loading => EmptyState::new(
                "topology-loading",
                "Reading the topology",
                "Reading the file.",
                theme,
            ),
            TopologyState::Ready {
                name,
                devices,
                links,
            } => {
                let holds = format!(
                    "{name} holds {} and {}.",
                    plural(*devices, "device", "devices"),
                    plural(*links, "link", "links")
                );
                let message = if self.unsaved {
                    format!(
                        "{holds} It is unsaved: it exists in this window only until you save it."
                    )
                } else {
                    holds
                };
                EmptyState::new("topology-nopreview", "No preview yet", message, theme)
            }
            TopologyState::Failed(text) => EmptyState::new(
                "topology-failed",
                "The topology did not open",
                text.clone(),
                theme,
            ),
        };
        div()
            .id("topology-tab")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .child(self.toolbar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_w(gpui::px(520.))
                    .p(gpui::px(f32::from(theme.spacing.space_4)))
                    .child(panel)
                    .children(
                        self.notice
                            .clone()
                            .map(|notice| text(TextRole::Caption, theme, notice)),
                    ),
            )
            .child(self.export_menu.clone())
            .child(self.layout_menu.clone())
    }
}
