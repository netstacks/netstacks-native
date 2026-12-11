//! A one-of-many field: an anchor button that opens a list popover.

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, SharedString,
    Window, px, size,
};

use super::{ButtonVariant, Popover, PopoverItem, PopoverKind};
use crate::tokens::Theme;

/// One choice of a [`Picker`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerOption {
    /// The value the owner reads back. An empty value means "none".
    pub value: String,
    /// The visible and accessible name.
    pub label: String,
}

impl PickerOption {
    /// A choice with `value` and `label`.
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

/// Events emitted by a [`Picker`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PickerEvent {
    /// The user chose another option.
    Changed,
}

/// An anchor button showing the current choice, and the popover list of choices.
///
/// The anchor reports its expanded state to assistive technology, Arrow keys,
/// Home and End move among the options, Enter or a click chooses, and Escape
/// closes the list and returns focus to the anchor (`docs/06` §7).
pub struct Picker {
    popover: Entity<Popover>,
    options: Vec<PickerOption>,
    selected: String,
}

impl Picker {
    /// A picker named `name` (its caption), choosing among `options`, with the
    /// option whose value is `selected` chosen. An unknown `selected` chooses
    /// the first option.
    pub fn new(
        id: impl Into<gpui::ElementId>,
        name: impl Into<SharedString>,
        options: Vec<PickerOption>,
        selected: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = name.into();
        let items = Self::items(&options, cx);
        let rows = options.len().clamp(1, 8);
        let height =
            u16::try_from(rows).unwrap_or(8) * theme.spacing.space_6 + theme.spacing.space_3;
        let popover = cx.new(|popover_cx| {
            Popover::new(
                id,
                name.clone(),
                name.clone(),
                size(
                    px(f32::from(theme.spacing.space_4 * 20)),
                    px(f32::from(height)),
                ),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::List)
            .with_dropdown()
            .with_anchor_variant(ButtonVariant::Field)
            .with_items(items)
        });
        let mut picker = Self {
            popover,
            options,
            selected: String::new(),
        };
        picker.selected = picker.valid(selected);
        picker.refresh(cx);
        picker
    }

    /// One popover item per option.
    fn items(options: &[PickerOption], cx: &mut Context<Self>) -> Vec<PopoverItem> {
        let this = cx.weak_entity();
        options
            .iter()
            .map(|option| {
                let this = this.clone();
                let value = option.value.clone();
                PopoverItem::new(option.label.clone(), cx, move |_window, cx| {
                    let _ = this.update(cx, |picker, picker_cx| picker.choose(&value, picker_cx));
                })
            })
            .collect()
    }

    /// Rename the first option, the one that stands for "no value of its own",
    /// as when the value it falls back to changes.
    pub fn set_default_label(
        &mut self,
        label: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = self.options.first_mut() else {
            return;
        };
        first.label = label.into();
        let items = Self::items(&self.options, cx);
        self.popover.update(cx, |popover, popover_cx| {
            popover.set_items(items, window, popover_cx);
        });
        self.refresh(cx);
    }

    fn valid(&self, value: &str) -> String {
        self.options
            .iter()
            .find(|option| option.value == value)
            .or_else(|| self.options.first())
            .map_or_else(String::new, |option| option.value.clone())
    }

    /// The value of the chosen option.
    #[must_use]
    pub fn selected(&self) -> &str {
        &self.selected
    }

    /// The label of the chosen option.
    #[must_use]
    pub fn selected_label(&self) -> &str {
        self.options
            .iter()
            .find(|option| option.value == self.selected)
            .map_or("", |option| option.label.as_str())
    }

    /// The options, in display order.
    #[must_use]
    pub fn options(&self) -> &[PickerOption] {
        &self.options
    }

    /// Choose the option with `value` as the user would, and emit [`PickerEvent::Changed`].
    pub fn choose(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.options.iter().any(|option| option.value == value) && self.selected != value {
            value.clone_into(&mut self.selected);
            self.refresh(cx);
            cx.emit(PickerEvent::Changed);
        }
    }

    /// Show the option with `value` as chosen without emitting an event, as
    /// when the value changed elsewhere. An unknown value is ignored.
    pub fn set_selected(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.options.iter().any(|option| option.value == value) && self.selected != value {
            value.clone_into(&mut self.selected);
            self.refresh(cx);
        }
    }

    /// The popover entity, for focus and open-state checks.
    #[must_use]
    pub fn popover(&self) -> Entity<Popover> {
        self.popover.clone()
    }

    /// Replace the whole option list, as a serial port picker refreshing does.
    /// The selection is kept when the value survives, else it resets to the
    /// first option.
    pub fn set_options(
        &mut self,
        options: Vec<PickerOption>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.options = options;
        let items = Self::items(&self.options, cx);
        self.popover.update(cx, |popover, popover_cx| {
            popover.set_items(items, window, popover_cx);
        });
        if !self
            .options
            .iter()
            .any(|option| option.value == self.selected)
        {
            if let Some(first) = self.options.first() {
                first.value.clone_into(&mut self.selected);
            } else {
                self.selected.clear();
            }
        }
        self.refresh(cx);
    }

    /// The anchor's focus handle, for the owner's tab order.
    #[must_use]
    pub fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.popover.read(cx).anchor_focus_handle()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let text = self.selected_label().to_owned();
        self.popover.update(cx, |popover, popover_cx| {
            popover.set_anchor_text(text, popover_cx);
        });
        cx.notify();
    }
}

impl EventEmitter<PickerEvent> for Picker {}

impl Render for Picker {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.popover.clone()
    }
}
