//! Shared modal and popover widgets.

pub mod info_popover;
pub mod modal;
pub mod picker;
pub mod popover;
pub mod text_field;

use std::rc::Rc;

use gpui::{AnyElement, App, BoxShadow, FocusHandle, Hsla, Window, px};

pub use info_popover::{InfoContent, InfoPopover, InfoRow, InfoSpec};
pub use modal::{Modal, ModalAccessibility, ModalEvent, ModalSize};
pub use picker::{Picker, PickerEvent, PickerOption};
pub use popover::{Popover, PopoverAccessibility, PopoverItem, PopoverKind};
pub use text_field::{TextField, TextFieldEvent};

use crate::tokens::{Color, Shadow};

pub(crate) type ContentFactory = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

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
