//! Form building blocks: the one way a dialog or popover body is laid out.
//!
//! Feature code declares a [`Form`] (text, notices, a label and field grid,
//! read-only and monospace values, checkboxes, code blocks, sections and
//! columns) and the shared [`Modal`](super::Modal) or [`Popover`](super::Popover)
//! renders it. Spacing, wrapping, ellipsis and the full text of long values
//! for assistive technology and tooltips are decided here, once (`docs/06` §10).

use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, ElementId, Entity, FocusHandle, FontWeight, IntoElement, Role,
    SharedString, Window, div, prelude::*, px, relative,
};

use super::tooltip::Tooltip;
use super::{Icon, IconName, Picker, TextField, gpui_color, gpui_focus_ring};
use crate::tokens::{Color, Theme};
use crate::views::resolve_font_family;

type ToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The colour role of a line of text or a code block.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tone {
    /// Body text.
    #[default]
    Normal,
    /// Secondary text.
    Muted,
    /// Something is wrong or dangerous.
    Danger,
    /// Needs attention.
    Warning,
    /// Done or trusted.
    Success,
}

impl Tone {
    const fn color(self, theme: &Theme) -> Color {
        match self {
            Self::Normal => theme.colors.fg.text,
            Self::Muted => theme.colors.fg.muted,
            Self::Danger => theme.colors.danger,
            Self::Warning => theme.colors.warning,
            Self::Success => theme.colors.success,
        }
    }
}

/// What a field row holds.
pub enum Control {
    /// A text field, plain or masked.
    Text(Entity<TextField>),
    /// A one-of-many picker.
    Picker(Entity<Picker>),
    /// Any other widget entity, such as a list view.
    View(AnyView),
    /// A read-only value that wraps.
    Value(SharedString),
    /// A read-only value on one line, ending in an ellipsis when it does not
    /// fit; the tooltip and the accessible name have the full text.
    Short(SharedString),
    /// A read-only monospace value (fingerprints, addresses) that wraps.
    Mono(SharedString),
}

impl From<Entity<TextField>> for Control {
    fn from(field: Entity<TextField>) -> Self {
        Self::Text(field)
    }
}

impl From<Entity<Picker>> for Control {
    fn from(picker: Entity<Picker>) -> Self {
        Self::Picker(picker)
    }
}

/// One row of the label and field grid: a label, its control, and an
/// optional help line and inline error under the control.
pub struct Field {
    label: SharedString,
    control: Control,
    help: Option<SharedString>,
    error: Option<SharedString>,
}

impl Field {
    /// A row labelled `label` holding `control`.
    pub fn new(label: impl Into<SharedString>, control: impl Into<Control>) -> Self {
        Self {
            label: label.into(),
            control: control.into(),
            help: None,
            error: None,
        }
    }

    /// A muted line under the control.
    #[must_use]
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// An inline error under the control, or none.
    #[must_use]
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }
}

/// A checkbox row. Its state lives with the owner; `toggle` flips it.
pub struct Checkbox {
    id: ElementId,
    label: SharedString,
    on: bool,
    focus: FocusHandle,
    toggle: ToggleHandler,
}

impl Checkbox {
    /// A checkbox named `label`, checked when `on`, focused through `focus`.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on: bool,
        focus: &FocusHandle,
        toggle: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on,
            focus: focus.clone(),
            toggle: Rc::new(toggle),
        }
    }
}

/// A block of monospace text: a fingerprint, a randomart picture, text to paste.
pub struct Code {
    id: ElementId,
    label: SharedString,
    text: SharedString,
    tone: Tone,
    image: bool,
    max_height: Option<f32>,
}

impl Code {
    /// A block whose accessible name is `label` followed by the text.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            text: text.into(),
            tone: Tone::Normal,
            image: false,
            max_height: None,
        }
    }

    /// Colour the block's border, as for a changed key.
    #[must_use]
    pub const fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// The block is a picture (randomart): its accessible name is the label only.
    #[must_use]
    pub const fn image(mut self) -> Self {
        self.image = true;
        self
    }

    /// Scroll the block when it is taller than `height` logical pixels.
    #[must_use]
    pub const fn max_height(mut self, height: f32) -> Self {
        self.max_height = Some(height);
        self
    }
}

enum Block {
    Text(SharedString, Tone),
    Status(ElementId, SharedString, Tone),
    Error(SharedString),
    Field(Field),
    Checkbox(Checkbox),
    Code(Option<SharedString>, Code),
    Section(Option<SharedString>, Form),
    Columns(Vec<Form>),
    Custom(AnyElement),
}

/// A declared body: blocks rendered top to bottom by the shared widgets.
#[derive(Default)]
pub struct Form {
    blocks: Vec<Block>,
}

impl Form {
    /// An empty form.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the form has nothing to show.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// A paragraph of body text that wraps.
    #[must_use]
    pub fn text(self, text: impl Into<SharedString>) -> Self {
        self.push(Block::Text(text.into(), Tone::Normal))
    }

    /// A paragraph in another tone.
    #[must_use]
    pub fn toned(self, tone: Tone, text: impl Into<SharedString>) -> Self {
        self.push(Block::Text(text.into(), tone))
    }

    /// A muted help line.
    #[must_use]
    pub fn help(self, text: impl Into<SharedString>) -> Self {
        self.push(Block::Text(text.into(), Tone::Muted))
    }

    /// A line announced as a status (progress, a warning, a count).
    #[must_use]
    pub fn status(
        self,
        id: impl Into<ElementId>,
        tone: Tone,
        text: impl Into<SharedString>,
    ) -> Self {
        self.push(Block::Status(id.into(), text.into(), tone))
    }

    /// The form's error, announced as an alert, when there is one.
    #[must_use]
    pub fn error(self, error: Option<impl Into<SharedString>>) -> Self {
        match error {
            Some(error) => self.push(Block::Error(error.into())),
            None => self,
        }
    }

    /// A row of the label and field grid.
    #[must_use]
    pub fn field(self, field: Field) -> Self {
        self.push(Block::Field(field))
    }

    /// A read-only value row that wraps.
    #[must_use]
    pub fn value(self, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        self.field(Field::new(label, Control::Value(value.into())))
    }

    /// A read-only monospace value row that wraps.
    #[must_use]
    pub fn mono_value(
        self,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> Self {
        self.field(Field::new(label, Control::Mono(value.into())))
    }

    /// A checkbox row.
    #[must_use]
    pub fn checkbox(self, checkbox: Checkbox) -> Self {
        self.push(Block::Checkbox(checkbox))
    }

    /// A monospace block under an optional caption.
    #[must_use]
    pub fn code(self, caption: Option<impl Into<SharedString>>, code: Code) -> Self {
        self.push(Block::Code(caption.map(Into::into), code))
    }

    /// A group of blocks under an optional heading.
    #[must_use]
    pub fn section(self, heading: Option<impl Into<SharedString>>, form: Self) -> Self {
        self.push(Block::Section(heading.map(Into::into), form))
    }

    /// Forms side by side; they stack when the body is too narrow for them.
    #[must_use]
    pub fn columns(self, columns: impl IntoIterator<Item = Self>) -> Self {
        self.push(Block::Columns(columns.into_iter().collect()))
    }

    /// A widget the form has no row for, such as a list view entity. Never a
    /// hand-styled container: add a block here instead.
    #[must_use]
    pub fn custom(self, element: impl IntoElement) -> Self {
        self.push(Block::Custom(element.into_any_element()))
    }

    fn push(mut self, block: Block) -> Self {
        self.blocks.push(block);
        self
    }

    /// Lay the form out with `theme`.
    #[must_use]
    pub fn render(self, theme: Theme, window: &Window) -> AnyElement {
        let mono = resolve_font_family(
            theme.typography.font_mono,
            "monospace",
            window.text_system().as_ref(),
        );
        let painter = Painter { theme, mono };
        painter.form(self).into_any_element()
    }
}

struct Painter {
    theme: Theme,
    mono: SharedString,
}

impl Painter {
    fn px(value: u16) -> gpui::Pixels {
        px(f32::from(value))
    }

    fn form(&self, form: Form) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(Self::px(self.theme.spacing.space_2))
            .children(form.blocks.into_iter().map(|block| self.block(block)))
    }

    fn block(&self, block: Block) -> AnyElement {
        let theme = self.theme;
        match block {
            Block::Text(text, tone) => div()
                .w_full()
                .min_w_0()
                .text_color(gpui_color(tone.color(&theme)))
                .when(tone == Tone::Muted, |line| {
                    line.text_size(Self::px(theme.typography.caption))
                })
                .child(text)
                .into_any_element(),
            Block::Status(id, text, tone) => div()
                .id(id)
                .role(Role::Status)
                .aria_label(text.clone())
                .w_full()
                .min_w_0()
                .text_color(gpui_color(tone.color(&theme)))
                .child(text)
                .into_any_element(),
            Block::Error(text) => div()
                .id("form-error")
                .role(Role::Alert)
                .aria_label(text.clone())
                .w_full()
                .min_w_0()
                .text_color(gpui_color(theme.colors.danger))
                .child(text)
                .into_any_element(),
            Block::Field(field) => self.field(field),
            Block::Checkbox(checkbox) => self.checkbox(checkbox),
            Block::Code(caption, code) => self.captioned(caption, self.code(code)),
            Block::Section(heading, form) => div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(Self::px(theme.spacing.space_2))
                .children(heading.map(|heading| {
                    div()
                        .id(SharedString::from(format!("section-{heading}")))
                        .role(Role::Heading)
                        .aria_level(3)
                        .aria_label(heading.clone())
                        .text_size(Self::px(theme.typography.caption))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui_color(theme.colors.fg.muted))
                        .child(heading)
                }))
                .child(self.form(form))
                .into_any_element(),
            Block::Columns(columns) => div()
                .flex()
                .flex_row()
                .flex_wrap()
                .w_full()
                .min_w_0()
                .gap(Self::px(theme.spacing.space_3))
                .children(columns.into_iter().map(|column| {
                    // Each column is at least wide enough for a field; narrower,
                    // the columns wrap into a stack.
                    div()
                        .flex_1()
                        .min_w(Self::px(theme.size.label_column * 2))
                        .child(self.form(column))
                }))
                .into_any_element(),
            Block::Custom(element) => element,
        }
    }

    fn captioned(&self, caption: Option<SharedString>, content: AnyElement) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(Self::px(theme.spacing.space_1))
            .children(caption.map(|caption| {
                div()
                    .text_size(Self::px(theme.typography.caption))
                    .text_color(gpui_color(theme.colors.fg.muted))
                    .child(caption)
            }))
            .child(content)
            .into_any_element()
    }

    fn field(&self, field: Field) -> AnyElement {
        let theme = self.theme;
        let label = field.label.clone();
        let selector = label.clone();
        let control = self.control(&label, field.control);
        let under = div()
            .debug_selector({
                let label = label.clone();
                move || format!("form-field: {label}")
            })
            .flex()
            .flex_col()
            .flex_1()
            .min_w(Self::px(theme.size.label_column + theme.spacing.space_6))
            .gap(Self::px(theme.spacing.space_1))
            .child(control)
            .children(field.help.map(|help| {
                let selector = label.clone();
                div()
                    .w_full()
                    .min_w_0()
                    .debug_selector(move || format!("form-help: {selector}"))
                    .text_size(Self::px(theme.typography.caption))
                    .text_color(gpui_color(theme.colors.fg.muted))
                    .child(help)
            }))
            .children(field.error.map(|error| {
                div()
                    .id(SharedString::from(format!("field-error-{label}")))
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .text_size(Self::px(theme.typography.caption))
                    .text_color(gpui_color(theme.colors.danger))
                    .child(error)
            }));
        // The label column and the field share a row; when the row is too
        // narrow for both, the field wraps under its label.
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .w_full()
            .min_w_0()
            .items_start()
            .gap_x(Self::px(theme.spacing.space_3))
            .gap_y(Self::px(theme.spacing.space_1))
            .child(
                // A column, so the label wraps inside its width instead of
                // running under the field.
                div()
                    .flex_none()
                    .w(Self::px(theme.size.label_column))
                    .min_h(Self::px(theme.size.control))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .text_color(gpui_color(theme.colors.fg.muted))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .debug_selector(move || format!("form-label: {selector}"))
                            .child(label),
                    ),
            )
            .child(under)
            .into_any_element()
    }

    fn control(&self, label: &SharedString, control: Control) -> AnyElement {
        let theme = self.theme;
        let value_row = |text: SharedString| {
            div()
                .id(SharedString::from(format!("value-{label}")))
                .role(Role::Label)
                .aria_label(SharedString::from(format!("{label}: {text}")))
                .min_h(Self::px(theme.size.control))
                .flex()
                .items_center()
                .w_full()
                .min_w_0()
                .text_color(gpui_color(theme.colors.fg.text))
        };
        match control {
            Control::Text(field) => field.into_any_element(),
            Control::Picker(picker) => picker.into_any_element(),
            Control::View(view) => view.into_any_element(),
            Control::Value(text) => value_row(text.clone()).child(text).into_any_element(),
            Control::Short(text) => {
                let tooltip = text.clone();
                value_row(text.clone())
                    .tooltip(move |_window, cx| Tooltip::view(tooltip.clone(), theme, cx))
                    .child(div().w_full().min_w_0().truncate().child(text))
                    .into_any_element()
            }
            Control::Mono(text) => value_row(text.clone())
                .font_family(self.mono.clone())
                .child(text)
                .into_any_element(),
        }
    }

    fn checkbox(&self, checkbox: Checkbox) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let toggle = checkbox.toggle;
        let box_side = Self::px(theme.spacing.space_4);
        div()
            .id(checkbox.id)
            .role(Role::CheckBox)
            .aria_label(checkbox.label.clone())
            .aria_toggled(gpui::accesskit::Toggled::from(checkbox.on))
            .track_focus(&checkbox.focus)
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .min_w_0()
            .min_h(Self::px(theme.size.control))
            .gap(Self::px(theme.spacing.space_2))
            .rounded(Self::px(theme.radius.control))
            .focus_visible(move |style| style.shadow(vec![gpui_focus_ring(theme)]))
            .cursor_pointer()
            .hover(move |style| style.bg(gpui_color(colors.bg.hover)))
            .on_click(move |_event, window, cx| {
                toggle(window, cx);
                window.refresh();
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(box_side)
                    .rounded(Self::px(theme.radius.control.min(4)))
                    .border_1()
                    .border_color(gpui_color(if checkbox.on {
                        colors.brand
                    } else {
                        colors.border.control
                    }))
                    .when(checkbox.on, |mark| {
                        mark.bg(gpui_color(colors.brand)).child(Icon::new(
                            IconName::Check,
                            Self::px(theme.typography.caption),
                            gpui_color(colors.fg.on_selected),
                        ))
                    }),
            )
            .child(div().flex_1().min_w_0().child(checkbox.label))
            .into_any_element()
    }

    fn code(&self, code: Code) -> AnyElement {
        let theme = self.theme;
        let border = match code.tone {
            Tone::Normal | Tone::Muted => theme.colors.border.normal,
            tone => tone.color(&theme),
        };
        let name = if code.image {
            code.label.clone()
        } else {
            SharedString::from(format!("{}: {}", code.label, code.text))
        };
        div()
            .id(code.id)
            .role(if code.image {
                Role::Image
            } else {
                Role::Document
            })
            .aria_label(name)
            .w_full()
            .min_w_0()
            .when_some(code.max_height, |block, height| {
                block.max_h(px(height)).overflow_y_scroll()
            })
            .p(Self::px(theme.spacing.space_2))
            .rounded(Self::px(theme.radius.control))
            .border_1()
            .border_color(gpui_color(border))
            .bg(gpui_color(theme.colors.bg.panel_tint))
            .font_family(self.mono.clone())
            .when(code.image, |block| block.line_height(relative(1.2)))
            .child(code.text)
            .into_any_element()
    }
}
