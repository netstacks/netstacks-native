//! A bar: one row of controls along the top edge of a view, such as the
//! terminal's find bar (`docs/06` §10).
//!
//! Feature code declares the bar's semantics and its items in order; the fill,
//! the hairline, the padding, the spacing and the width of its text field are
//! decided here from the theme's tokens.

use gpui::{
    AnyElement, App, ElementId, Entity, IntoElement, Role, SharedString, Window, div, prelude::*,
    px,
};

use super::{TextField, gpui_color};
use crate::tokens::Theme;

/// A row of controls on the panel fill with a hairline under it.
#[derive(IntoElement)]
pub struct Bar {
    id: ElementId,
    role: Role,
    label: SharedString,
    theme: Theme,
    items: Vec<AnyElement>,
}

impl Bar {
    /// An empty bar with `role` (such as [`Role::Search`]) named `label`.
    pub fn new(
        id: impl Into<ElementId>,
        role: Role,
        label: impl Into<SharedString>,
        theme: Theme,
    ) -> Self {
        Self {
            id: id.into(),
            role,
            label: label.into(),
            theme,
            items: Vec::new(),
        }
    }

    /// A text field at the bar's field width.
    #[must_use]
    pub fn field(self, field: Entity<TextField>) -> Self {
        let theme = self.theme;
        let width = theme.size.tab_max + theme.spacing.space_5;
        self.child(div().w(px(f32::from(width))).child(field))
    }

    /// A control, such as a [`Button`](super::Button) or a [`status_text`].
    #[must_use]
    pub fn child(mut self, item: impl IntoElement) -> Self {
        self.items.push(item.into_any_element());
        self
    }

    /// Push the items after it to the far end of the bar.
    #[must_use]
    pub fn spacer(self) -> Self {
        self.child(div().flex_1())
    }
}

impl RenderOnce for Bar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        div()
            .id(self.id)
            .role(self.role)
            .aria_label(self.label)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(f32::from(theme.spacing.space_1)))
            .px(px(f32::from(theme.spacing.space_2)))
            .py(px(f32::from(theme.spacing.space_1)))
            .border_b_1()
            .border_color(gpui_color(colors.border.normal))
            .bg(gpui_color(colors.bg.panel))
            .text_color(gpui_color(colors.fg.text))
            .children(self.items)
    }
}

/// A muted line inside a [`Bar`] that is announced as a status when it
/// changes, such as a match count. It keeps a minimum width so the controls
/// after it do not move as it changes.
pub fn status_text(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    theme: Theme,
) -> AnyElement {
    let text = text.into();
    div()
        .id(id.into())
        .role(Role::Status)
        .aria_label(text.clone())
        .min_w(px(f32::from(theme.spacing.space_6) * 3.))
        .text_size(px(f32::from(theme.typography.caption)))
        .text_color(gpui_color(theme.colors.fg.muted))
        .child(text)
        .into_any_element()
}
