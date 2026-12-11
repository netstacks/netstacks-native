//! The badge: a small pill over a terminal that says something about the
//! session right now, such as that the line being typed would be warned about.
//!
//! The badges of one terminal sit together in a row in its top-right corner
//! ([`badge_row`]). Later badges (a log or recording that is on, a jump hop, a
//! console) join the same row, so every one looks and behaves the same in every
//! skin (`docs/06` §10).

use gpui::{AnyView, Div, IntoElement, Role, SharedString, Window, div, prelude::*, px};

use super::form::Tone;
use super::icon::{Icon, IconName, icon_size};
use super::{Tooltip, gpui_color};
use crate::tokens::{Color, Theme};

/// One pill: an icon, an optional short label, and a name for the tooltip and
/// for assistive technology.
#[derive(IntoElement)]
pub struct Badge {
    id: SharedString,
    icon: IconName,
    label: Option<SharedString>,
    name: SharedString,
    tone: Tone,
    solid: Option<(Color, Color)>,
    theme: Theme,
}

impl Badge {
    /// A badge with `icon`, whose `name` says what it means in full.
    pub fn new(
        id: impl Into<SharedString>,
        icon: IconName,
        name: impl Into<SharedString>,
        tone: Tone,
        theme: Theme,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: None,
            name: name.into(),
            tone,
            solid: None,
            theme,
        }
    }

    /// A short visible label after the icon.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Render as a filled chip of `bg` with `ink` over it, for chips whose hue
    /// carries meaning of its own — enrichment source badges, status pills.
    #[must_use]
    pub fn solid(mut self, bg: Color, ink: Color) -> Self {
        self.solid = Some((bg, ink));
        self
    }

    /// The accessible name and tooltip.
    #[must_use]
    pub fn name(&self) -> &SharedString {
        &self.name
    }
}

impl RenderOnce for Badge {
    fn render(self, _window: &mut Window, _cx: &mut gpui::App) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let tone = match self.tone {
            Tone::Normal => colors.fg.text,
            Tone::Muted => colors.fg.muted,
            Tone::Danger => colors.danger,
            Tone::Warning => colors.warning,
            Tone::Success => colors.success,
        };
        let name = self.name.clone();
        let selector = format!("badge-{}", self.id);
        let (border, fill, text) = match self.solid {
            Some((bg, ink)) => (bg, bg, ink),
            None => (tone, colors.bg.panel, tone),
        };
        div()
            .id(self.id.clone())
            .debug_selector(move || selector.clone())
            .role(Role::Group)
            .aria_label(self.name.clone())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_1)))
            .px(px(f32::from(theme.spacing.space_2)))
            .h(px(f32::from(theme.spacing.space_5)))
            .rounded(px(f32::from(theme.radius.capsule)))
            .border_1()
            .border_color(gpui_color(border))
            .bg(gpui_color(fill))
            .text_color(gpui_color(text))
            .text_size(px(f32::from(theme.typography.caption)))
            .child(Icon::new(
                self.icon,
                icon_size(theme.typography.caption),
                gpui_color(text),
            ))
            .children(self.label.clone())
            .tooltip(move |_window, cx| -> AnyView { Tooltip::view(name.clone(), theme, cx) })
    }
}

/// The row that holds a terminal's badges in its top-right corner, or nothing
/// when there are none. Place it inside a `relative` container.
#[must_use]
pub fn badge_row(theme: Theme, badges: Vec<Badge>) -> Option<Div> {
    if badges.is_empty() {
        return None;
    }
    let inset = px(f32::from(theme.spacing.space_2));
    Some(
        div()
            .absolute()
            .top(inset)
            .right(inset)
            .flex()
            .flex_row()
            .gap(px(f32::from(theme.spacing.space_1)))
            .children(badges),
    )
}
