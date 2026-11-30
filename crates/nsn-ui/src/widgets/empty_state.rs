//! What a panel shows while it has nothing yet: a title, one line on what to
//! do, and the buttons that do it (`docs/06` §10, the sidebar's empty state).

use gpui::{
    AnyElement, App, ElementId, FontWeight, IntoElement, Role, SharedString, Window, div,
    prelude::*, px,
};

use super::{Button, gpui_color};
use crate::tokens::Theme;

/// An empty panel's message and its actions, stacked at the top of the panel.
#[derive(IntoElement)]
pub struct EmptyState {
    id: ElementId,
    title: SharedString,
    message: SharedString,
    theme: Theme,
    actions: Vec<AnyElement>,
}

impl EmptyState {
    /// An empty state named `title` that says `message`.
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        theme: Theme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            message: message.into(),
            theme,
            actions: Vec::new(),
        }
    }

    /// Add a button that does what the message suggests. It fills the panel's width.
    #[must_use]
    pub fn action(mut self, button: Button) -> Self {
        self.actions.push(
            div()
                .flex()
                .flex_row()
                .child(button.fill_width(true))
                .into_any_element(),
        );
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let space = |step: u16| px(f32::from(step));
        div()
            .id(self.id)
            .role(Role::Group)
            .aria_label(self.title.clone())
            .aria_description(self.message.clone())
            .flex()
            .flex_col()
            .w_full()
            .gap(space(theme.spacing.space_1))
            .px(space(theme.spacing.space_2))
            .py(space(theme.spacing.space_3))
            .child(
                div()
                    .text_color(gpui_color(colors.fg.text))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title),
            )
            .child(
                div()
                    .text_size(space(theme.typography.caption))
                    .text_color(gpui_color(colors.fg.muted))
                    .child(self.message),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space(theme.spacing.space_2))
                    .pt(space(theme.spacing.space_2))
                    .children(self.actions),
            )
    }
}
