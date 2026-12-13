//! Form building blocks: the one way a dialog or popover body is laid out.
//!
//! Feature code declares a [`Form`] (text, notices, a label and field grid,
//! read-only and monospace values, checkboxes, code blocks, sections and
//! columns) and the shared [`Modal`](super::Modal) or [`Popover`](super::Popover)
//! renders it. Spacing, wrapping, ellipsis and the full text of long values
//! for assistive technology and tooltips are decided here, once (`docs/06` §10).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, ElementId, Entity, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, Role, ScrollHandle, SharedString, Window, div, prelude::*, px, relative,
};

use super::tooltip::Tooltip;
use super::{
    Button, ButtonVariant, Icon, IconName, Picker, Surface, TextArea, TextField, gpui_color,
    gpui_focus_ring, surface,
};
use crate::tokens::{Color, PageKeys, RowLayout, Theme};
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
    /// Information worth colouring anyway: an integration's neutral status.
    Info,
}

impl Tone {
    pub(crate) const fn color(self, theme: &Theme) -> Color {
        match self {
            Self::Normal => theme.colors.fg.text,
            Self::Muted => theme.colors.fg.muted,
            Self::Danger => theme.colors.danger,
            Self::Warning => theme.colors.warning,
            Self::Success => theme.colors.success,
            Self::Info => theme.colors.link,
        }
    }
}

/// What a field row holds.
pub enum Control {
    /// A text field, plain or masked.
    Text(Entity<TextField>),
    /// A multi-line text area.
    Area(Entity<TextArea>),
    /// A one-of-many picker.
    Picker(Entity<Picker>),
    /// A colour, or none: a swatch and a palette popover.
    Colour(Entity<super::ColourField>),
    /// Any other widget entity, such as a list view.
    View(AnyView),
    /// A read-only value that wraps.
    Value(SharedString),
    /// A read-only value on one line, ending in an ellipsis when it does not
    /// fit; the tooltip and the accessible name have the full text.
    Short(SharedString),
    /// A read-only monospace value (fingerprints, addresses) that wraps.
    Mono(SharedString),
    /// A read-only value drawn as a tinted status pill (an integration's
    /// Active or Deprecated).
    Pill(SharedString, Tone),
    /// On or off: a checkbox with the row's label in a dialog's grid and on
    /// macOS, a switch at the row's end in cards and boxed rows.
    Toggle(Checkbox),
}

impl From<Entity<TextField>> for Control {
    fn from(field: Entity<TextField>) -> Self {
        Self::Text(field)
    }
}

impl From<Entity<TextArea>> for Control {
    fn from(area: Entity<TextArea>) -> Self {
        Self::Area(area)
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
    control: Option<Control>,
    help: Option<SharedString>,
    error: Option<SharedString>,
    accessories: Vec<AnyElement>,
}

impl Field {
    /// A row labelled `label` holding `control`.
    pub fn new(label: impl Into<SharedString>, control: impl Into<Control>) -> Self {
        Self {
            label: label.into(),
            control: Some(control.into()),
            help: None,
            error: None,
            accessories: Vec::new(),
        }
    }

    /// A row with a title and no control, such as an item of a list whose
    /// actions are its accessories.
    pub fn row(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            control: None,
            help: None,
            error: None,
            accessories: Vec::new(),
        }
    }

    /// A widget after the control, such as a reset or remove button.
    #[must_use]
    pub fn accessory(mut self, accessory: impl IntoElement) -> Self {
        self.accessories.push(accessory.into_any_element());
        self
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
    disabled: bool,
    indent: u8,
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
            disabled: false,
            indent: 0,
        }
    }

    /// Indent the checkbox by `levels` steps, for a tree of them.
    #[must_use]
    pub const fn indent(mut self, levels: u8) -> Self {
        self.indent = levels;
        self
    }

    /// Grey the checkbox out: it shows its state and ignores clicks.
    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// One row of a [`ListBox`]: an icon, a label, a muted detail and an accelerator.
pub struct ListRow {
    group: Option<SharedString>,
    label: SharedString,
    detail: Option<SharedString>,
    accelerator: Option<SharedString>,
    icon: Option<IconName>,
    selected: bool,
    choose: ToggleHandler,
}

impl ListRow {
    /// The accessibility role of a row.
    pub const ROLE: Role = Role::ListBoxOption;

    /// A row named `label`; `choose` runs when it is clicked.
    pub fn new(
        label: impl Into<SharedString>,
        choose: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            group: None,
            label: label.into(),
            detail: None,
            accelerator: None,
            icon: None,
            selected: false,
            choose: Rc::new(choose),
        }
    }

    /// The group the row belongs to; a heading shows before the first row of each run of one group.
    #[must_use]
    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// A muted text after the label.
    #[must_use]
    pub fn detail(mut self, detail: Option<impl Into<SharedString>>) -> Self {
        self.detail = detail.map(Into::into);
        self
    }

    /// The row's shortcut, shown at its end and exposed to assistive technology.
    #[must_use]
    pub fn accelerator(mut self, accelerator: Option<impl Into<SharedString>>) -> Self {
        self.accelerator = accelerator.map(Into::into);
        self
    }

    /// An icon before the label.
    #[must_use]
    pub const fn icon(mut self, icon: Option<IconName>) -> Self {
        self.icon = icon;
        self
    }

    /// Mark the row as the one Enter would choose.
    #[must_use]
    pub const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

/// A list of rows under group headings, scrolling inside its own height. The
/// keyboard stays with the field above it: its owner moves [`ListRow::selected`].
pub struct ListBox {
    id: ElementId,
    label: SharedString,
    rows: Vec<ListRow>,
    empty: SharedString,
    scroll: ScrollHandle,
    reveal: Option<usize>,
}

impl ListBox {
    /// The accessibility role of the list.
    pub const ROLE: Role = Role::ListBox;

    /// A list named `label`, scrolled by `scroll`, that says `empty` when it has no rows.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        empty: impl Into<SharedString>,
        scroll: &ScrollHandle,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            rows: Vec::new(),
            empty: empty.into(),
            scroll: scroll.clone(),
            reveal: None,
        }
    }

    /// Add the rows, in display order.
    #[must_use]
    pub fn rows(mut self, rows: impl IntoIterator<Item = ListRow>) -> Self {
        self.rows.extend(rows);
        self
    }

    /// Scroll so that row `index` is in view.
    #[must_use]
    pub const fn reveal(mut self, index: Option<usize>) -> Self {
        self.reveal = index;
        self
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
    colors: Option<(Color, Color)>,
    lines: Vec<Vec<(SharedString, Color)>>,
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
            colors: None,
            lines: Vec::new(),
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

    /// Draw the block in its own `background` and `foreground`, as a sample
    /// of a terminal theme, instead of the panel's colours.
    #[must_use]
    pub const fn colors(mut self, background: Color, foreground: Color) -> Self {
        self.colors = Some((background, foreground));
        self
    }

    /// Show `lines` of coloured runs instead of the text, which stays the
    /// accessible name.
    #[must_use]
    pub fn lines(mut self, lines: Vec<Vec<(SharedString, Color)>>) -> Self {
        self.lines = lines;
        self
    }

    /// Scroll the block when it is taller than `height` logical pixels.
    #[must_use]
    pub const fn max_height(mut self, height: f32) -> Self {
        self.max_height = Some(height);
        self
    }
}

/// The pages of a paged dialog: which one shows, and the controls each page
/// puts in the keyboard's reach.
///
/// The dialog declares the labels once; its body shows [`Pages::current`]'s
/// fields under the switcher that [`Form::pages`] draws. The switcher is a
/// capsule of segments, as macOS tab views, the Windows pivot and the Adwaita
/// view switcher are. The page-change chords are the platform's
/// (`LayoutTokens::page_keys`) and are handled by the owning
/// [`Modal`](super::Modal), so a chord never reaches a control under it.
#[derive(Clone)]
pub struct Pages {
    shared: Rc<PagesState>,
}

struct PagesState {
    id: &'static str,
    labels: Vec<SharedString>,
    current: Cell<usize>,
    keys: PageKeys,
    focus: RefCell<Vec<Vec<FocusHandle>>>,
}

impl Pages {
    /// Pages named `labels`, the first showing, changed with `keys`'s chords.
    #[must_use]
    pub fn new(id: &'static str, labels: &[&'static str], keys: PageKeys) -> Self {
        Self {
            shared: Rc::new(PagesState {
                id,
                labels: labels
                    .iter()
                    .map(|label| SharedString::from(*label))
                    .collect(),
                current: Cell::new(0),
                keys,
                focus: RefCell::new(vec![Vec::new(); labels.len()]),
            }),
        }
    }

    /// How many pages there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shared.labels.len()
    }

    /// Whether there are no pages.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shared.labels.is_empty()
    }

    /// The index of the page that shows.
    #[must_use]
    pub fn current(&self) -> usize {
        self.shared.current.get()
    }

    /// The label of page `index`.
    #[must_use]
    pub fn label(&self, index: usize) -> Option<&str> {
        self.shared.labels.get(index).map(SharedString::as_ref)
    }

    /// Show page `index`. Returns whether the page changed.
    #[must_use]
    pub fn select(&self, index: usize) -> bool {
        let index = index.min(self.len().saturating_sub(1));
        self.shared.current.replace(index) != index
    }

    /// Show the page labelled `label`. Returns whether there is one.
    #[must_use]
    pub fn select_label(&self, label: &str) -> bool {
        let Some(index) = self
            .shared
            .labels
            .iter()
            .position(|page| page.as_ref() == label)
        else {
            return false;
        };
        self.shared.current.set(index);
        true
    }

    /// Show the next page, or the previous one, wrapping at either end.
    pub fn step(&self, forward: bool) {
        let count = self.len();
        if count == 0 {
            return;
        }
        let current = self.current();
        self.shared.current.set(if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        });
    }

    /// Declare the controls of page `index`, in Tab order. A page whose
    /// controls change while the dialog is open (a field shown for one choice)
    /// declares them again.
    pub fn set_focus(&self, index: usize, handles: impl IntoIterator<Item = FocusHandle>) {
        if let Some(page) = self.shared.focus.borrow_mut().get_mut(index) {
            *page = handles
                .into_iter()
                .map(|handle| handle.tab_stop(true))
                .collect();
        }
    }

    /// The controls of the page that shows, in Tab order.
    #[must_use]
    pub fn focus_chain(&self) -> Vec<FocusHandle> {
        self.shared
            .focus
            .borrow()
            .get(self.current())
            .cloned()
            .unwrap_or_default()
    }

    /// The direction `event` changes the page in (`true` is forward), or none
    /// when it is not this platform's page-change chord.
    #[must_use]
    pub fn chord(&self, event: &KeyDownEvent) -> Option<bool> {
        let stroke = &event.keystroke;
        let modifiers = stroke.modifiers;
        if !modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return None;
        }
        match (self.shared.keys, stroke.key.as_str()) {
            (PageKeys::ControlTab, "tab") => Some(!modifiers.shift),
            (PageKeys::ControlPageUpDown, "pagedown") if !modifiers.shift => Some(true),
            (PageKeys::ControlPageUpDown, "pageup") if !modifiers.shift => Some(false),
            _ => None,
        }
    }
}

enum Block {
    Pages(Pages),
    Text(SharedString, Tone),
    Status(ElementId, SharedString, Tone),
    Error(SharedString),
    Field(Field),
    Checkbox(Checkbox),
    Code(Option<SharedString>, Code),
    Section(Option<SharedString>, Form),
    Columns(Vec<Form>),
    Custom(AnyElement),
    List(ListBox),
}

/// A declared body: blocks rendered top to bottom by the shared widgets.
#[derive(Default)]
pub struct Form {
    blocks: Vec<Block>,
    rows: RowLayout,
}

impl Form {
    /// An empty form.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Lay the rows out as `rows`; a dialog keeps the default grid, a
    /// settings page uses its skin's `layout.settings_rows`.
    #[must_use]
    pub const fn rows(mut self, rows: RowLayout) -> Self {
        self.rows = rows;
        self
    }

    /// Whether the form has nothing to show.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// The switcher of a paged dialog, then (by the owner) the fields of the
    /// page it shows.
    #[must_use]
    pub fn pages(self, pages: &Pages) -> Self {
        self.push(Block::Pages(pages.clone()))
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

    /// A read-only value row on one line: a value too long for the row ends in
    /// an ellipsis, and its tooltip has the whole text.
    #[must_use]
    pub fn short_value(
        self,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> Self {
        self.field(Field::new(label, Control::Short(value.into())))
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

    /// A list of rows under group headings.
    #[must_use]
    pub fn list(self, list: ListBox) -> Self {
        self.push(Block::List(list))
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
        let painter = Painter {
            theme,
            mono,
            rows: self.rows,
        };
        painter.form(self).into_any_element()
    }
}

struct Painter {
    theme: Theme,
    mono: SharedString,
    rows: RowLayout,
}

impl Painter {
    fn px(value: u16) -> gpui::Pixels {
        px(f32::from(value))
    }

    fn form(&self, form: Form) -> gpui::Div {
        let spacing = self.theme.spacing;
        // Settings pages keep their groups further apart than a dialog's blocks.
        let gap = match self.rows {
            RowLayout::Grid => spacing.space_2,
            RowLayout::Aligned => spacing.space_3,
            RowLayout::Cards | RowLayout::Boxed => spacing.space_4,
        };
        let mut first_section = true;
        let mut children = Vec::new();
        for block in form.blocks {
            if let Block::Section(heading, inner) = block {
                children.push(self.section(heading, inner, first_section));
                first_section = false;
            } else {
                children.push(self.block(block));
            }
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(Self::px(gap))
            .children(children)
    }

    /// The switcher of a paged dialog: a capsule of segments, the shown page selected.
    fn pages(&self, pages: &Pages) -> AnyElement {
        let theme = self.theme;
        let current = pages.current();
        let segments = (0..pages.len()).filter_map(|index| {
            let label = pages.label(index)?.to_owned();
            let pages = pages.clone();
            Some(
                Button::new(
                    SharedString::from(format!("{}-page-{index}", pages.shared.id)),
                    label,
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .selected(index == current)
                .on_click(move |_event, window, _cx| {
                    if pages.select(index) {
                        window.refresh();
                    }
                }),
            )
        });
        div()
            .flex()
            .w_full()
            .justify_center()
            .child(
                surface(Surface::Capsule, theme)
                    .id(SharedString::from(format!("{}-pages", pages.shared.id)))
                    .role(Role::TabList)
                    .aria_label(SharedString::from("Pages"))
                    .flex()
                    .p(Self::px(theme.spacing.space_1 / 2))
                    .gap(Self::px(theme.spacing.space_1 / 2))
                    .children(segments),
            )
            .into_any_element()
    }

    fn heading(&self, heading: SharedString) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let element = div()
            .id(SharedString::from(format!("section-{heading}")))
            .role(Role::Heading)
            .aria_level(3)
            .aria_label(heading.clone());
        match self.rows {
            RowLayout::Grid | RowLayout::Aligned => element
                .text_size(Self::px(theme.typography.caption))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui_color(theme.colors.fg.muted)),
            // A settings group's title, in body type over its cards or box.
            RowLayout::Cards | RowLayout::Boxed => element
                .pt(Self::px(theme.spacing.space_1))
                .font_weight(if self.rows == RowLayout::Boxed {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(gpui_color(theme.colors.fg.text)),
        }
        .child(heading)
    }

    /// A group of blocks under its heading, laid out as the rows want.
    fn section(&self, heading: Option<SharedString>, form: Form, first: bool) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        match self.rows {
            RowLayout::Grid => div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(Self::px(theme.spacing.space_2))
                .children(heading.map(|heading| self.heading(heading)))
                .child(self.form(form))
                .into_any_element(),
            // No heading text: a divider sets the group apart, and the group's
            // name labels its first checkbox, as macOS settings do.
            RowLayout::Aligned => {
                let mut rows = Vec::new();
                for (index, block) in form.blocks.into_iter().enumerate() {
                    let group = heading.as_ref().filter(|_| index == 0);
                    rows.push(match block {
                        Block::Field(field) => self.aligned_field(field, group),
                        other => self.block(other),
                    });
                }
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(Self::px(theme.spacing.space_2))
                    .when(!first, |group| {
                        group
                            .pt(Self::px(theme.spacing.space_3))
                            .border_t_1()
                            .border_color(gpui_color(colors.border.normal))
                    })
                    .children(rows)
                    .into_any_element()
            }
            RowLayout::Cards => div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(Self::px(theme.spacing.space_1))
                .children(heading.map(|heading| self.heading(heading)))
                .children(form.blocks.into_iter().map(|block| match block {
                    Block::Field(field) => self.card(self.side_field(field)),
                    other => self.block(other),
                }))
                .into_any_element(),
            RowLayout::Boxed => {
                let rows = form
                    .blocks
                    .into_iter()
                    .enumerate()
                    .map(|(index, block)| {
                        let row = match block {
                            Block::Field(field) => self.side_field(field),
                            other => self.block(other),
                        };
                        div()
                            .w_full()
                            .min_w_0()
                            .px(Self::px(theme.spacing.space_3))
                            .py(Self::px(theme.spacing.space_2))
                            .when(index > 0, |row| {
                                row.border_t_1()
                                    .border_color(gpui_color(colors.border.normal))
                            })
                            .child(row)
                    })
                    .collect::<Vec<_>>();
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(Self::px(theme.spacing.space_2))
                    .children(heading.map(|heading| self.heading(heading)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(Self::px(theme.radius.panel))
                            .border_1()
                            .border_color(gpui_color(colors.border.normal))
                            .bg(gpui_color(colors.bg.panel))
                            .children(rows),
                    )
                    .into_any_element()
            }
        }
    }

    /// A Windows settings card around one row.
    fn card(&self, row: AnyElement) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .min_w_0()
            .min_h(Self::px(theme.size.control + theme.spacing.space_5))
            .flex()
            .items_center()
            .px(Self::px(theme.spacing.space_4))
            .py(Self::px(theme.spacing.space_3))
            .rounded(Self::px(theme.radius.panel))
            .border_1()
            .border_color(gpui_color(theme.colors.border.normal))
            .bg(gpui_color(theme.colors.bg.panel))
            .child(row)
            .into_any_element()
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
            Block::Pages(pages) => self.pages(&pages),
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
            Block::Field(field) => match self.rows {
                RowLayout::Grid => self.field(field),
                RowLayout::Aligned => self.aligned_field(field, None),
                RowLayout::Cards => self.card(self.side_field(field)),
                RowLayout::Boxed => self.side_field(field),
            },
            Block::Checkbox(checkbox) => self.toggle(checkbox, false),
            Block::Code(caption, code) => self.captioned(caption, self.code(code)),
            Block::Section(heading, form) => self.section(heading, form, true),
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
            Block::List(list) => self.list(list),
        }
    }

    fn list(&self, list: ListBox) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let ListBox {
            id,
            label,
            rows,
            empty,
            scroll,
            reveal,
        } = list;
        if rows.is_empty() {
            return div()
                .id((id, "empty"))
                .role(Role::Status)
                .aria_label(empty.clone())
                .w_full()
                .min_w_0()
                .p(Self::px(theme.spacing.space_2))
                .text_color(gpui_color(colors.fg.muted))
                .child(empty)
                .into_any_element();
        }
        let focus_color = gpui_color(theme.focus.color);
        let border_width = px(f32::from(theme.focus.width));
        let mut children: Vec<AnyElement> = Vec::new();
        let mut previous: Option<SharedString> = None;
        let mut scroll_to = None;
        for (index, row) in rows.into_iter().enumerate() {
            let first_child = children.len();
            if let Some(group) = row.group.clone()
                && previous.as_ref() != Some(&group)
            {
                children.push(
                    div()
                        .id((id.clone(), format!("group-{index}")))
                        .role(Role::Heading)
                        .aria_level(2)
                        .aria_label(group.clone())
                        .flex_none()
                        .px(Self::px(theme.spacing.space_2))
                        .pt(Self::px(theme.spacing.space_2))
                        .pb(Self::px(theme.spacing.space_1))
                        .text_color(gpui_color(colors.fg.muted))
                        .text_size(Self::px(theme.typography.caption))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(group.clone())
                        .into_any_element(),
                );
                previous = Some(group);
            }
            if reveal == Some(index) {
                scroll_to = Some(first_child);
            }
            children.push(self.list_row(&id, index, row, focus_color, border_width));
        }
        if let Some(child) = scroll_to {
            scroll.scroll_to_item(child);
        }
        div()
            .id(id)
            .role(ListBox::ROLE)
            .aria_label(label)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .max_h(Self::px(theme.spacing.space_6 * 12))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .children(children)
            .into_any_element()
    }

    fn list_row(
        &self,
        id: &ElementId,
        index: usize,
        row: ListRow,
        focus_color: gpui::Hsla,
        border_width: gpui::Pixels,
    ) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let choose = row.choose;
        let slot = super::icon::icon_size(theme.typography.body);
        let selector = row.label.clone();
        let mut element = div()
            .id((id.clone(), index.to_string()))
            .debug_selector(move || format!("list-row: {selector}"))
            .role(ListRow::ROLE)
            .aria_label(row.label.clone())
            .aria_selected(row.selected)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(Self::px(theme.spacing.space_2))
            .w_full()
            .min_h(Self::px(theme.size.control))
            .px(Self::px(theme.spacing.space_2))
            .rounded(Self::px(theme.radius.control))
            .border(border_width)
            .border_color(gpui::transparent_black())
            .text_color(gpui_color(colors.fg.text))
            .cursor_pointer()
            .hover(move |style| style.bg(gpui_color(colors.bg.hover)))
            .active(move |style| style.bg(gpui_color(colors.bg.active)))
            .when(row.selected, |element| {
                element
                    .aria_active_descendant()
                    .border_color(focus_color)
                    .bg(gpui_color(colors.bg.active))
            })
            .on_click(move |_event, window, cx| choose(window, cx));
        if let Some(accelerator) = &row.accelerator {
            element = element.aria_keyshortcuts(accelerator.clone());
        }
        element
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(slot)
                    .children(
                        row.icon
                            .map(|icon| Icon::new(icon, slot, gpui_color(colors.fg.muted))),
                    ),
            )
            .child(div().flex_none().min_w_0().truncate().child(row.label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(gpui_color(colors.fg.muted))
                    .text_size(Self::px(theme.typography.caption))
                    .children(row.detail),
            )
            .children(row.accelerator.map(|accelerator| {
                div()
                    .flex_none()
                    .text_color(gpui_color(colors.fg.muted))
                    .text_size(Self::px(theme.typography.caption))
                    .child(accelerator)
            }))
            .into_any_element()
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
        self.grid_field(field, false, None)
    }

    /// A macOS settings row: the label right-aligned against the control.
    /// A checkbox carries its own label; the label column then names the
    /// group on its first row.
    fn aligned_field(&self, field: Field, group: Option<&SharedString>) -> AnyElement {
        self.grid_field(field, true, group)
    }

    /// The help line and the inline error under a row's control or title.
    fn notes(
        &self,
        label: &SharedString,
        help: Option<SharedString>,
        error: Option<SharedString>,
    ) -> Vec<AnyElement> {
        let theme = self.theme;
        let mut notes = Vec::new();
        if let Some(help) = help {
            let selector = label.clone();
            notes.push(
                div()
                    .w_full()
                    .min_w_0()
                    .debug_selector(move || format!("form-help: {selector}"))
                    .text_size(Self::px(theme.typography.caption))
                    .text_color(gpui_color(theme.colors.fg.muted))
                    .child(help)
                    .into_any_element(),
            );
        }
        if let Some(error) = error {
            notes.push(
                div()
                    .id(SharedString::from(format!("field-error-{label}")))
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .text_size(Self::px(theme.typography.caption))
                    .text_color(gpui_color(theme.colors.danger))
                    .child(error)
                    .into_any_element(),
            );
        }
        notes
    }

    /// The control and its accessories on one line.
    fn control_line(
        &self,
        label: &SharedString,
        control: Option<Control>,
        accessories: Vec<AnyElement>,
        switch: bool,
    ) -> Option<AnyElement> {
        // A field fills the line before its buttons; a read-only value keeps
        // its width, so its buttons follow it (Vault: Unlocked [Lock Now]).
        let grows = !matches!(
            control,
            Some(Control::Value(_) | Control::Short(_) | Control::Mono(_) | Control::Pill(..))
        );
        let control = control.map(|control| self.control(label, control, switch));
        if accessories.is_empty() {
            return control;
        }
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .gap(Self::px(self.theme.spacing.space_2))
                .children(control.map(|control| {
                    div()
                        .when(grows, gpui::Styled::flex_1)
                        .min_w_0()
                        .child(control)
                }))
                .children(accessories)
                .into_any_element(),
        )
    }

    fn grid_field(&self, field: Field, aligned: bool, group: Option<&SharedString>) -> AnyElement {
        let theme = self.theme;
        let Field {
            label,
            control,
            help,
            error,
            accessories,
        } = field;
        let selector = label.clone();
        let toggle = matches!(control, Some(Control::Toggle(_)));
        // A checkbox shows its own label, so the label column does not repeat it.
        let column_text = if toggle {
            group.map(|group| SharedString::from(format!("{group}:")))
        } else if aligned {
            // "Settings…:" reads badly: an ellipsis gives way to the colon.
            Some(SharedString::from(format!(
                "{}:",
                label.trim_end_matches('\u{2026}')
            )))
        } else {
            Some(label.clone())
        };
        let line = self.control_line(&label, control, accessories, false);
        let under = div()
            .debug_selector({
                let label = label.clone();
                move || format!("form-field: {label}")
            })
            .flex()
            .flex_col()
            .flex_1()
            .min_w(Self::px(theme.size.label_column + theme.spacing.space_6))
            .when(aligned, |under| {
                under.max_w(Self::px(
                    theme.size.label_column * 2 + theme.spacing.space_6,
                ))
            })
            .gap(Self::px(theme.spacing.space_1))
            .children(line)
            .children(self.notes(&label, help, error));
        let column_width = if aligned {
            theme.size.label_column + theme.spacing.space_5
        } else {
            theme.size.label_column
        };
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
                    .w(Self::px(column_width))
                    .min_h(Self::px(theme.size.control))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .when(aligned, |column| {
                        column
                            .text_right()
                            .text_color(gpui_color(theme.colors.fg.text))
                    })
                    .when(!aligned, |column| {
                        column.text_color(gpui_color(theme.colors.fg.muted))
                    })
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .debug_selector(move || format!("form-label: {selector}"))
                            .children(column_text),
                    ),
            )
            .child(under)
            .into_any_element()
    }

    /// A Windows or GNOME settings row: the title and its description on the
    /// left, the control and its accessories on the right.
    fn side_field(&self, field: Field) -> AnyElement {
        let theme = self.theme;
        let Field {
            label,
            control,
            help,
            error,
            accessories,
        } = field;
        let selector = label.clone();
        // Text fields and pickers get a fixed width at the row's end; a
        // switch and buttons keep their own.
        let sized = matches!(control, Some(Control::Text(_) | Control::Picker(_)));
        // A text area takes the row's whole width, under the title.
        let wide = matches!(control, Some(Control::Area(_)));
        let line = self.control_line(&label, control, accessories, true);
        div()
            .debug_selector({
                let label = label.clone();
                move || format!("form-field: {label}")
            })
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .w_full()
            .min_w_0()
            .gap_x(Self::px(theme.spacing.space_3))
            .gap_y(Self::px(theme.spacing.space_1))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(Self::px(theme.size.label_column))
                    .gap(Self::px(theme.spacing.space_1 / 2))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_color(gpui_color(theme.colors.fg.text))
                            .debug_selector(move || format!("form-label: {selector}"))
                            .child(label.clone()),
                    )
                    .children(self.notes(&label, help, error)),
            )
            .children(line.map(|line| {
                div()
                    .flex_none()
                    .max_w_full()
                    .when(sized, |line| line.w(Self::px(theme.size.label_column * 2)))
                    .when(wide, gpui::Styled::w_full)
                    .child(line)
            }))
            .into_any_element()
    }

    fn control(&self, label: &SharedString, control: Control, switch: bool) -> AnyElement {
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
            Control::Area(area) => area.into_any_element(),
            Control::Picker(picker) => picker.into_any_element(),
            Control::Colour(colour) => colour.into_any_element(),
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
            Control::Pill(text, tone) => {
                // A tinted chip: the tone's colour at low alpha behind the
                // tone's colour as text, in a small corner radius.
                let tone_color = tone.color(&theme);
                value_row(text.clone())
                    .child(
                        div()
                            .debug_selector(move || "enrich-pill".to_owned())
                            .flex()
                            .flex_row()
                            .items_center()
                            .px(px(f32::from(theme.spacing.space_1)))
                            .py(px(f32::from(theme.spacing.space_1 / 2)))
                            .rounded(px(f32::from(theme.radius.control / 2)))
                            .bg(gpui_color(tone_color.with_alpha(theme.glass.chip_alpha)))
                            .text_color(gpui_color(tone_color))
                            .text_size(px(f32::from(theme.typography.caption)))
                            .child(text),
                    )
                    .into_any_element()
            }
            Control::Toggle(checkbox) => self.toggle(checkbox, switch),
        }
    }

    /// A checkbox with its label, or a switch named by its row (cards and
    /// boxed rows show the row's title beside it).
    fn toggle(&self, checkbox: Checkbox, switch: bool) -> AnyElement {
        if switch {
            return self.switch(checkbox);
        }
        let theme = self.theme;
        let colors = theme.colors;
        let toggle = checkbox.toggle;
        let disabled = checkbox.disabled;
        let indent = Self::px(theme.spacing.space_5 * u16::from(checkbox.indent));
        let box_side = Self::px(theme.spacing.space_4);
        let selector = checkbox.label.clone();
        div()
            .id(checkbox.id)
            .role(Role::CheckBox)
            .debug_selector(move || format!("toggle: {selector}"))
            .aria_label(checkbox.label.clone())
            .aria_toggled(gpui::accesskit::Toggled::from(checkbox.on))
            .track_focus(&checkbox.focus)
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .min_w_0()
            .min_h(Self::px(theme.size.control))
            .pl(indent)
            .gap(Self::px(theme.spacing.space_2))
            .rounded(Self::px(theme.radius.control))
            .focus_visible(move |style| style.shadow(gpui_focus_ring(theme)))
            .cursor_pointer()
            .when(disabled, |row| row.opacity(0.5))
            .hover(move |style| style.bg(gpui_color(colors.bg.hover)))
            .on_click(move |_event, window, cx| {
                if disabled {
                    return;
                }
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

    /// A switch: a track that fills with the brand colour when on, and a knob
    /// that moves to the end. Its label is the accessible name only.
    fn switch(&self, checkbox: Checkbox) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let toggle = checkbox.toggle;
        let disabled = checkbox.disabled;
        let height = theme.spacing.space_4 + 4;
        let width = height * 2 - height / 4;
        let knob = height - 6;
        let selector = checkbox.label.clone();
        div()
            .id(checkbox.id)
            .role(Role::Switch)
            .debug_selector(move || format!("toggle: {selector}"))
            .aria_label(checkbox.label)
            .aria_toggled(gpui::accesskit::Toggled::from(checkbox.on))
            .track_focus(&checkbox.focus)
            .flex()
            .flex_none()
            .items_center()
            .when(checkbox.on, gpui::Styled::justify_end)
            .w(Self::px(width))
            .h(Self::px(height))
            .px(px(2.))
            .rounded(Self::px(height))
            .border_1()
            .border_color(gpui_color(if checkbox.on {
                colors.brand
            } else {
                colors.border.control
            }))
            .bg(gpui_color(if checkbox.on {
                colors.brand
            } else {
                colors.bg.active
            }))
            .focus_visible(move |style| style.shadow(gpui_focus_ring(theme)))
            .cursor_pointer()
            .when(disabled, |row| row.opacity(0.5))
            .on_click(move |_event, window, cx| {
                if disabled {
                    return;
                }
                toggle(window, cx);
                window.refresh();
            })
            .child(
                div()
                    .flex_none()
                    .size(Self::px(knob))
                    .rounded(Self::px(knob))
                    .bg(gpui_color(if checkbox.on {
                        colors.fg.on_selected
                    } else {
                        colors.fg.muted
                    })),
            )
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
            .bg(gpui_color(
                code.colors
                    .map_or(theme.colors.bg.panel_tint, |(background, _)| background),
            ))
            .when_some(code.colors, |block, (_, foreground)| {
                block.text_color(gpui_color(foreground))
            })
            .font_family(self.mono.clone())
            .when(code.image, |block| block.line_height(relative(1.2)))
            .when(code.lines.is_empty(), |block| block.child(code.text))
            .children(code.lines.into_iter().map(|line| {
                div().flex().flex_row().flex_wrap().children(
                    line.into_iter()
                        .map(|(run, color)| div().text_color(gpui_color(color)).child(run)),
                )
            }))
            .into_any_element()
    }
}
