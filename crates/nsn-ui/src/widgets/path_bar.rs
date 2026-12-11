//! A path bar: where a browser is, as a breadcrumb that turns into an editable
//! path (`docs/06` §10, M2-T10).
//!
//! It follows the platforms' file managers: the breadcrumb is a row of quiet
//! buttons, one per folder from the root, and the path-entry chord (`⌘L` on
//! macOS, `Ctrl+L` elsewhere) swaps it for a text field holding the whole path.
//! Enter in the field asks to go there; Escape, or the field losing the
//! keyboard, puts the breadcrumb back as it was.

use gpui::{
    AppContext, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    Render, Role, SharedString, Subscription, Window, div, prelude::*, px,
};
use nsn_core::remote_crumbs;

use super::{Button, ButtonVariant, Icon, IconName, TextField, TextFieldEvent, gpui_color};
use crate::tokens::Theme;

/// What a [`PathBar`] asks of its owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PathBarEvent {
    /// Go to this path: a breadcrumb was clicked or a typed path was entered.
    Navigate(String),
    /// The typed path was abandoned; the keyboard should go back to the content.
    EditEnded,
}

/// A breadcrumb over a path, with an editable mode.
pub struct PathBar {
    id: ElementId,
    label: SharedString,
    path: String,
    editing: bool,
    field: Entity<TextField>,
    theme: Theme,
    _field_subscription: Subscription,
    blur_subscription: Option<Subscription>,
}

impl PathBar {
    /// A bar named `label` (for example "Location") showing `path`.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        path: impl Into<String>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = id.into();
        let label = label.into();
        let field_id: SharedString = format!("{id}-field").into();
        let field = cx.new(|field_cx| {
            TextField::new(field_id, label.clone(), "Enter a path", theme, field_cx)
        });
        let field_subscription = cx.subscribe_in(
            &field,
            window,
            |this, field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Submit => {
                    let typed = field.read(cx).text().trim().to_owned();
                    this.editing = false;
                    this.blur_subscription = None;
                    cx.notify();
                    if typed.is_empty() {
                        cx.emit(PathBarEvent::EditEnded);
                    } else {
                        cx.emit(PathBarEvent::Navigate(typed));
                    }
                }
                TextFieldEvent::Cancelled => this.end_edit(cx),
                TextFieldEvent::Changed | TextFieldEvent::SubmitBackward => {}
            },
        );
        Self {
            id,
            label,
            path: path.into(),
            editing: false,
            field,
            theme,
            _field_subscription: field_subscription,
            blur_subscription: None,
        }
    }

    /// Show `path`. A typed path being edited is left alone.
    pub fn set_path(&mut self, path: impl Into<String>, cx: &mut Context<Self>) {
        self.path = path.into();
        cx.notify();
    }

    /// The path shown.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether the editable path is showing.
    #[must_use]
    pub const fn is_editing(&self) -> bool {
        self.editing
    }

    /// The editable path's field, for tests and for typing into it.
    #[must_use]
    pub fn field(&self) -> Entity<TextField> {
        self.field.clone()
    }

    /// Restyle with `theme`.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.field
            .update(cx, |field, field_cx| field.set_theme(theme, field_cx));
        cx.notify();
    }

    /// Swap the breadcrumb for the editable path, selected, with the keyboard in it.
    pub fn begin_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.path.clone();
        self.field.update(cx, |field, field_cx| {
            field.set_text(&path, field_cx);
            field.select_all(field_cx);
        });
        self.editing = true;
        let handle = self.field.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.blur_subscription = Some(cx.on_blur(&handle, window, |this, _window, cx| {
            if this.editing {
                this.end_edit(cx);
            }
        }));
        cx.notify();
    }

    /// Put the breadcrumb back, unchanged.
    pub fn end_edit(&mut self, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        self.editing = false;
        self.blur_subscription = None;
        cx.emit(PathBarEvent::EditEnded);
        cx.notify();
    }

    /// The breadcrumb's labels and paths, root first.
    #[must_use]
    pub fn crumbs(&self) -> Vec<(String, String)> {
        remote_crumbs(&self.path)
    }
}

impl EventEmitter<PathBarEvent> for PathBar {}

impl Focusable for PathBar {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.field.read(cx).focus_handle(cx)
    }
}

impl Render for PathBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let row = div()
            .id(self.id.clone())
            .role(Role::Navigation)
            .aria_label(self.label.clone())
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(px(f32::from(theme.size.control)))
            .gap(px(f32::from(theme.spacing.space_1)));
        if self.editing {
            return row.child(div().flex_1().min_w_0().child(self.field.clone()));
        }
        let crumbs = self.crumbs();
        let last = crumbs.len().saturating_sub(1);
        let muted = gpui_color(theme.colors.fg.muted);
        let mut children = Vec::with_capacity(crumbs.len() * 2);
        for (index, (name, path)) in crumbs.into_iter().enumerate() {
            if index > 0 {
                children.push(
                    div()
                        .flex_none()
                        .text_color(muted)
                        .child(Icon::new(IconName::ChevronRight, px(12.), muted))
                        .into_any_element(),
                );
            }
            let target = path.clone();
            children.push(
                Button::labelled(
                    SharedString::from(format!("{}-crumb-{index}", self.id)),
                    name.clone(),
                    format!("Go to {path}"),
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .selected(index == last)
                .on_click(cx.listener(move |_this, _event, _window, cx| {
                    cx.emit(PathBarEvent::Navigate(target.clone()));
                }))
                .into_any_element(),
            );
        }
        row.overflow_hidden().children(children)
    }
}
