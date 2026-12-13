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

use gpui::{AppContext, Context, Entity, FocusHandle, SharedString, Size};

use super::{ButtonVariant, Form, IconName, Popover, PopoverKind, Tone};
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
    /// The anchor's accessible name, also the panel's title.
    pub anchor_label: &'static str,
    /// The anchor's visible text, when it shows text.
    pub anchor_text: Option<&'static str>,
    /// The anchor's icon: alone, or before the text.
    pub anchor_icon: Option<IconName>,
    /// The anchor button's variant.
    pub anchor_variant: ButtonVariant,
    /// The popover's keyboard behaviour.
    pub kind: PopoverKind,
    /// The panel's largest size in logical pixels.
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
            let mut popover = Popover::new(
                spec.id,
                spec.anchor_label,
                spec.anchor_label,
                spec.panel_size,
                theme,
                popover_cx,
            )
            .with_kind(spec.kind)
            .with_anchor_variant(spec.anchor_variant)
            .with_open_request(request)
            .with_body(move |_window, _cx| body_form(&body.borrow()));
            if let Some(text) = spec.anchor_text {
                popover = popover.with_anchor_text(text);
            }
            if let Some(icon) = spec.anchor_icon {
                popover = popover.with_anchor_icon(icon);
            }
            popover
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

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&self, theme: Theme, cx: &mut gpui::App) {
        self.popover
            .update(cx, |popover, cx| popover.set_theme(theme, cx));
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

fn body_form(content: &InfoContent) -> Form {
    let rows = content.rows.iter().fold(Form::new(), |form, row| {
        form.short_value(row.label.clone(), row.value.clone())
    });
    let form = Form::new().section(content.heading.clone(), rows);
    match &content.notice {
        Some(notice) => form.status("info-notice", Tone::Muted, notice.clone()),
        None => form,
    }
}
