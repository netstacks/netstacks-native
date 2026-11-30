//! The standard popover for labelled facts above actions.
//!
//! This is the shared widget for any popover that shows a heading, rows of
//! label and value and an optional notice above the [`Popover`] item and action
//! list: Session details and Host key use it, and so should every later popover
//! of that shape. Do not lay such a body out by hand. The owner fills the
//! content when the popover opens, so what it shows is what was true then; the
//! widget itself does no work.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Context, Entity, FocusHandle, Role, SharedString, Size, div, prelude::*, px};

use super::{Popover, PopoverKind, gpui_color};
use crate::tokens::Theme;

/// One fact: a label and its value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InfoRow {
    /// What the value is.
    pub label: SharedString,
    /// The value.
    pub value: SharedString,
}

impl InfoRow {
    /// A row from text.
    #[must_use]
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// What the popover's body shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InfoContent {
    /// A line above the rows.
    pub heading: Option<SharedString>,
    /// The facts, in order.
    pub rows: Vec<InfoRow>,
    /// A line below the rows: an empty state or a failure.
    pub notice: Option<SharedString>,
}

/// What names and sizes an [`InfoPopover`].
#[derive(Clone, Copy, Debug)]
pub struct InfoSpec {
    /// A stable element id.
    pub id: &'static str,
    /// The anchor's accessible name, also the panel's.
    pub anchor_label: &'static str,
    /// What the anchor shows.
    pub anchor_text: &'static str,
    /// The popover's keyboard behaviour.
    pub kind: PopoverKind,
    /// The panel's size in logical pixels.
    pub panel_size: Size<gpui::Pixels>,
}

/// The popover and the content it shows.
pub struct InfoPopover {
    popover: Entity<Popover>,
    anchor_focus: FocusHandle,
    content: Rc<RefCell<InfoContent>>,
}

impl InfoPopover {
    /// A closed popover described by `spec`. Activating the anchor calls
    /// `request`, which fills the popover and opens or closes it.
    pub fn new<T: 'static>(
        spec: InfoSpec,
        theme: Theme,
        request: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
        cx: &mut Context<T>,
    ) -> Self {
        let content = Rc::new(RefCell::new(InfoContent::default()));
        let body = Rc::clone(&content);
        let popover = cx.new(|popover_cx| {
            Popover::new(
                spec.id,
                spec.anchor_label,
                spec.anchor_label,
                spec.panel_size,
                theme,
                popover_cx,
            )
            .with_kind(spec.kind)
            .with_anchor_text(spec.anchor_text)
            .with_open_request(request)
            .with_body(move |_window, _cx| render_body(&body.borrow(), theme))
        });
        let anchor_focus = popover.read(cx).anchor_focus_handle();
        Self {
            popover,
            anchor_focus,
            content,
        }
    }

    /// The anchor's focus handle: where focus goes when the popover closes.
    #[must_use]
    pub fn anchor_focus_handle(&self) -> FocusHandle {
        self.anchor_focus.clone()
    }

    /// The popover, for chrome to place and for focus and open-state checks.
    #[must_use]
    pub fn popover(&self) -> Entity<Popover> {
        self.popover.clone()
    }

    /// Replace what the body shows.
    pub fn set_content(&self, content: InfoContent) {
        *self.content.borrow_mut() = content;
    }

    /// What the body shows now.
    #[must_use]
    pub fn content(&self) -> InfoContent {
        self.content.borrow().clone()
    }
}

fn render_body(content: &InfoContent, theme: Theme) -> gpui::AnyElement {
    let colors = theme.colors;
    let gap = px(f32::from(theme.spacing.space_1));
    let caption = px(f32::from(theme.typography.caption));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(gap)
        .px(px(f32::from(theme.spacing.space_3)))
        .py(px(f32::from(theme.spacing.space_2)))
        .children(content.heading.clone().map(|heading| {
            div()
                .id("info-heading")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(heading.clone())
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(heading)
        }))
        .children(content.rows.iter().enumerate().map(|(index, row)| {
            div()
                .id(("info-row", index))
                .role(Role::Group)
                .aria_label(SharedString::from(format!("{}: {}", row.label, row.value)))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(f32::from(theme.spacing.space_4)))
                .child(
                    div()
                        .flex_none()
                        .text_size(caption)
                        .text_color(gpui_color(colors.fg.muted))
                        .child(row.label.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_color(gpui_color(colors.fg.text))
                        .child(row.value.clone()),
                )
        }))
        .children(content.notice.clone().map(|notice| {
            div()
                .id("info-notice")
                .role(Role::Status)
                .aria_label(notice.clone())
                .text_size(caption)
                .text_color(gpui_color(colors.fg.muted))
                .child(notice)
        }))
        .into_any_element()
}
