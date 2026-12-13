//! The shared widget set: buttons, icons, forms, modals, popovers, context
//! menus, surfaces, progress bars, path bars and tree tables.

pub mod badge;
pub mod bar;
pub mod button;
pub mod chip;
pub mod colour;
pub mod context_menu;
pub mod drop;
pub mod empty_state;
pub mod form;
pub mod icon;
pub mod icon_toggle;
pub mod info_popover;
pub mod key_values;
pub mod loading;
pub mod lookup_card;
pub mod modal;
pub mod path_bar;
pub mod picker;
pub mod popover;
pub mod progress;
pub mod raw_block;
pub mod resize;
pub mod result_rows;
pub mod slider;
pub mod surface;
pub mod text_area;
pub mod text_field;
pub mod tooltip;
pub mod tree_table;

use std::rc::Rc;

use gpui::{
    App, BoxShadow, Empty, EntityId, FocusHandle, Hsla, IntoElement, Pixels, Point, Render, Size,
    Window, point, px,
};

pub use badge::{Badge, badge_row};
pub use bar::Bar;
pub use button::{Button, ButtonVariant};
pub use chip::Chip;
pub use colour::{ColourEvent, ColourField, Swatch};
pub use context_menu::{
    ContextMenu, ContextMenuAccessibility, ContextMenuEvent, ContextMenuItem,
    MenuItemAccessibility, MenuPlacement,
};
pub use drop::{DragPreview, drop_line, drop_zone};
pub use empty_state::EmptyState;
pub use form::{Checkbox, Code, Control, Field, Form, ListBox, ListRow, Pages, Tone};
pub use icon::{Assets, Icon, IconName};
pub use icon_toggle::IconToggle;
pub use info_popover::{InfoContent, InfoPopover, InfoRow, InfoSpec};
pub use key_values::KeyValues;
pub use loading::LoadingDots;
pub use lookup_card::{CardNote, LookupSection};
pub use modal::{Modal, ModalAccessibility, ModalEvent, ModalLayout, ModalSize};
pub use path_bar::{PathBar, PathBarEvent};
pub use picker::{Picker, PickerEvent, PickerOption};
pub use popover::{CardChrome, Popover, PopoverAccessibility, PopoverItem, PopoverKind};
pub use progress::{ProgressBar, ProgressTone};
pub use raw_block::RawBlock;
pub use resize::{ResizeDrag, ResizeGhost, resize_handle};
pub use result_rows::{ResultRow, ResultRows};
pub use slider::{Slider, SliderEvent};
pub use surface::{Surface, TextRole, pane_header, surface, text, title_block};
pub use text_area::{TextArea, TextAreaEvent};
pub use text_field::{TextField, TextFieldEvent};
pub use tooltip::Tooltip;
pub use tree_table::{
    DropHover, RowDrag, SortDirection, TreeColumn, TreeRow, TreeTable, TreeTableEvent,
};

use crate::tokens::{Color, Shadow, Theme};

pub(crate) fn gpui_color(color: Color) -> Hsla {
    gpui::rgba(
        (u32::from(color.red) << 24)
            | (u32::from(color.green) << 16)
            | (u32::from(color.blue) << 8)
            | u32::from(color.alpha),
    )
    .into()
}

pub(crate) fn gpui_shadow(shadow: Shadow) -> BoxShadow {
    BoxShadow::new(
        px(f32::from(shadow.offset_x)),
        px(f32::from(shadow.offset_y)),
        gpui_color(shadow.color),
    )
    .blur_radius(px(f32::from(shadow.blur)))
}

pub(crate) fn focus_deferred(
    handle: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
    is_current: impl Fn(&App) -> bool + 'static,
) {
    // Focus immediately for non-deferred hosts, then repeat after the deferred
    // subtree has joined the dispatch tree. Zed's PopoverMenu uses the same two
    // next-frame callbacks at this pinned GPUI revision. The generation check
    // prevents a closed or superseded overlay from reclaiming focus.
    if !is_current(cx) {
        return;
    }
    window.focus(handle, cx);
    let handle = handle.clone();
    window.on_next_frame(move |window, _cx| {
        window.on_next_frame(move |window, cx| {
            if is_current(cx) && window.focused(cx).as_ref() == Some(&handle) {
                window.focus(&handle, cx);
            }
        });
    });
}

/// The focus ring: a solid ring of the focus colour just outside the control,
/// which carries the contrast, inside a soft translucent halo of the same
/// colour. The halo is painted first so the ring covers its inner edge.
pub(crate) fn gpui_focus_ring(theme: Theme) -> Vec<BoxShadow> {
    let focus = theme.focus;
    vec![
        BoxShadow::new(
            px(0.),
            px(0.),
            gpui_color(focus.color.with_alpha(focus.halo_alpha)),
        )
        .spread_radius(px(f32::from(focus.width + focus.halo))),
        BoxShadow::new(px(0.), px(0.), gpui_color(focus.color))
            .spread_radius(px(f32::from(focus.width))),
    ]
}

/// The focus ring drawn inside a control instead of around it, for a control
/// that sits in a clipping container (a scrolling list, where an outside ring
/// and its halo are cut off at the edges) or has no fill of its own (the
/// slider, where a spread shadow paints as a solid pill). Add it as a child of a
/// `relative()` element; `radius` matches that element's corners. It has no
/// halo: the solid ring carries the contrast.
pub(crate) fn inset_focus_ring(theme: Theme, radius: u16) -> gpui::Div {
    use gpui::Styled as _;
    gpui::div()
        .absolute()
        .inset_0()
        .rounded(px(f32::from(radius)))
        .border(px(f32::from(theme.focus.width)))
        .border_color(gpui_color(theme.focus.color))
}

/// The shadows of a glass surface: its drop shadow, then the one-pixel
/// highlight along the top edge, drawn inside the border.
pub(crate) fn gpui_glass_shadows(drop: Shadow, sheen: Color) -> Vec<BoxShadow> {
    vec![
        gpui_shadow(drop),
        BoxShadow::new(px(0.), px(1.), gpui_color(sheen)).inset(),
    ]
}

/// Builds a dialog's or popover's body each frame.
pub(crate) type FormFactory = Rc<dyn Fn(&mut Window, &mut App) -> Form>;

/// The value carried while a modal or popover is dragged by its header. It
/// renders nothing: the panel itself follows the pointer.
#[derive(Clone, Copy)]
pub(crate) struct DragGhost {
    /// The entity being dragged, so only it moves.
    pub(crate) owner: EntityId,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Keep a panel of `size` whose top-left corner is wanted at `origin` inside
/// a window of `viewport`, `margin` from every edge. A panel larger than the
/// window keeps its top-left corner at the margin.
pub(crate) fn clamp_origin(
    origin: Point<Pixels>,
    size: Size<Pixels>,
    viewport: Size<Pixels>,
    margin: Pixels,
) -> Point<Pixels> {
    let max_x = (viewport.width - size.width - margin).max(margin);
    let max_y = (viewport.height - size.height - margin).max(margin);
    point(origin.x.clamp(margin, max_x), origin.y.clamp(margin, max_y))
}
