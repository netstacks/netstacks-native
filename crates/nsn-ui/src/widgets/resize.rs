//! The drag handle on the edge of a resizable panel (`docs/06` §10).

use gpui::{
    Context, Div, ElementId, Empty, IntoElement, Render, Role, SharedString, Stateful, Window, div,
    prelude::*, px,
};

use super::gpui_color;
use crate::tokens::Theme;

/// How wide the handle's hit area is.
const HIT_WIDTH: f32 = 6.;

/// What dragging a resize handle carries. The panel's owner listens for it
/// and sets the width from the pointer.
#[derive(Clone, Copy, Debug)]
pub struct ResizeDrag;

/// What follows the pointer while a handle is dragged: nothing, the panel
/// itself shows the new size.
pub struct ResizeGhost;

impl Render for ResizeGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A vertical splitter, `HIT_WIDTH` wide, for the right edge of a panel. The
/// caller places it (absolute, straddling the edge) and gives it the drag and
/// the keyboard: it is a `Splitter` named `label`, and shows the brand colour
/// while hovered.
#[must_use]
pub fn resize_handle(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    let brand = gpui_color(theme.colors.brand);
    div()
        .id(id)
        .role(Role::Splitter)
        .aria_label(label)
        .w(px(HIT_WIDTH))
        .h_full()
        .cursor_col_resize()
        .hover(move |style| style.bg(brand.opacity(0.35)))
}
