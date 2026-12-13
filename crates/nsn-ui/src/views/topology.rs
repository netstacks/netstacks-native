//! The topology tab (`docs/12` M3-T10): the topology's name and what it holds.
//!
//! The map itself is T12; until then the tab says "No preview yet" with the
//! count of devices and links. The view reads the file when it opens and holds
//! the version it read, which a later write presents so a file changed on disk
//! is never overwritten.

use std::rc::Rc;

use gpui::{Context, FocusHandle, Focusable, IntoElement, Render, Window, div, prelude::*};
use nsn_topology::{FileVersion, TopologyLocation};

use crate::tokens::Theme;
use crate::topology_source::TopologySource;
use crate::widgets::EmptyState;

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

/// The topology tab's content.
pub struct TopologyView {
    theme: Theme,
    location: TopologyLocation,
    state: TopologyState,
    version: Option<FileVersion>,
    focus: FocusHandle,
}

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
        Self {
            theme,
            location,
            state: TopologyState::Loading,
            version: None,
            focus: cx.focus_handle(),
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
                TopologyState::Ready {
                    name: loaded.topology.name.clone(),
                    devices: loaded.topology.devices.len(),
                    links: loaded.topology.links.len(),
                }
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
        self.location = location;
    }

    /// Where the topology lives.
    #[must_use]
    pub const fn location(&self) -> &TopologyLocation {
        &self.location
    }

    /// What the file held when the tab read it.
    #[must_use]
    pub const fn version(&self) -> Option<FileVersion> {
        self.version
    }

    /// Change the theme.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }
}

impl Focusable for TopologyView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl Render for TopologyView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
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
            } => EmptyState::new(
                "topology-nopreview",
                "No preview yet",
                format!(
                    "{name} holds {} and {}.",
                    plural(*devices, "device", "devices"),
                    plural(*links, "link", "links")
                ),
                theme,
            ),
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
            .max_w(gpui::px(520.))
            .p(gpui::px(f32::from(theme.spacing.space_4)))
            .child(panel)
    }
}
