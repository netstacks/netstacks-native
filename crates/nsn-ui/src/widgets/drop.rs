//! Drag and drop feedback (`docs/06` §10).
//!
//! Every drag in the chrome shows the same two things: a preview that follows
//! the pointer ([`DragPreview`]) and an indicator at the place the drop will
//! land ([`drop_line`] between items, [`drop_zone`] over an area). Features pick
//! one; none draws a marker of its own.

use gpui::{Context, Div, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use super::gpui_color;
use crate::tokens::{Color, Theme};

/// How opaque the drop zone's fill is: enough to see the area, not to hide it.
const ZONE_ALPHA: u8 = 0x33;

/// How thick the drop line is.
const LINE_WIDTH: f32 = 2.;

/// The marker between two items: a line in the brand colour, as long as
/// its parent allows. The caller places it on the gap or on the
/// edge of the item it sits next to (absolute, in a `relative` parent).
#[must_use]
pub fn drop_line(theme: Theme, vertical: bool) -> Div {
    let line = div()
        .absolute()
        .bg(gpui_color(theme.colors.brand))
        .rounded(px(LINE_WIDTH / 2.));
    if vertical {
        line.top_0().bottom_0().w(px(LINE_WIDTH))
    } else {
        line.left_0().right_0().h(px(LINE_WIDTH))
    }
}

/// The marker over the area a drop would fill: a translucent brand fill with a
/// brand outline. The caller sizes and places it (absolute, in a `relative`
/// parent); it takes no pointer events, so the drop still reaches what is under it.
#[must_use]
pub fn drop_zone(theme: Theme) -> Div {
    let brand = theme.colors.brand;
    let fill = Color::rgba(brand.red, brand.green, brand.blue, ZONE_ALPHA);
    div()
        .absolute()
        .bg(gpui_color(fill))
        .border_2()
        .border_color(gpui_color(brand))
        .rounded(px(f32::from(theme.radius.control)))
}

/// What follows the pointer during a drag: the dragged item's name on a chip.
pub struct DragPreview {
    label: SharedString,
    theme: Theme,
}

impl DragPreview {
    /// A preview that shows `label`.
    #[must_use]
    pub fn new(label: impl Into<SharedString>, theme: Theme) -> Self {
        Self {
            label: label.into(),
            theme,
        }
    }
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        div()
            .px(px(f32::from(theme.spacing.space_3)))
            .py(px(f32::from(theme.spacing.space_1)))
            .max_w(px(f32::from(theme.size.tab_max)))
            .truncate()
            .rounded(px(f32::from(theme.radius.control)))
            .border_1()
            .border_color(gpui_color(colors.border.normal))
            .bg(gpui_color(colors.bg.panel))
            .text_color(gpui_color(colors.fg.text))
            .text_size(px(f32::from(theme.typography.body)))
            .child(self.label.clone())
    }
}
