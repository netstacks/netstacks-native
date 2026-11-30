//! A single-line text field with platform text input and IME composition.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, KeyDownEvent, Pixels, Render, Role, SharedString,
    UTF16Selection, Window, canvas, div, prelude::*, px,
};
use zeroize::Zeroize;

use super::gpui_color;
use crate::skin::actions::{Paste, PasteRaw};
use crate::tokens::Theme;

/// Events emitted by a [`TextField`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextFieldEvent {
    /// The text changed through typing, composition, deletion or paste.
    Changed,
    /// Enter was pressed.
    Submit,
    /// Shift+Enter was pressed.
    SubmitBackward,
    /// Escape was pressed.
    Cancelled,
}

/// A single-line text field.
///
/// Typed and composed text arrives through GPUI's platform input handler, so IME
/// composition shows in place and the preedit is never reported as final text.
/// Pointer cursor placement and range selection are not offered; the cursor moves
/// with Left, Right, Home and End.
pub struct TextField {
    id: ElementId,
    label: SharedString,
    placeholder: SharedString,
    text: String,
    cursor: usize,
    marked: Option<Range<usize>>,
    invalid: bool,
    masked: bool,
    theme: Theme,
    focus: FocusHandle,
}

impl TextField {
    /// Create an empty field with an accessible name and placeholder text.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            placeholder: placeholder.into(),
            text: String::new(),
            cursor: 0,
            marked: None,
            invalid: false,
            masked: false,
            theme,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Show bullets instead of the text, and keep the text out of the accessibility tree.
    ///
    /// A masked field holds a secret the user is typing: its buffer is overwritten
    /// when cleared or dropped. Use it for passwords and keyboard-interactive
    /// answers that the server asked not to echo.
    #[must_use]
    pub fn with_masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    /// Change whether the field shows bullets instead of the text.
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked != masked {
            self.masked = masked;
            cx.notify();
        }
    }

    /// Whether the field shows bullets instead of the text.
    #[must_use]
    pub const fn is_masked(&self) -> bool {
        self.masked
    }

    /// Empty the field, overwriting the old text in memory, and emit [`TextFieldEvent::Changed`].
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.text.zeroize();
        self.cursor = 0;
        self.marked = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    /// The current text, including any uncommitted composition.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replace the text, put the cursor at its end and emit [`TextFieldEvent::Changed`].
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = single_line(text);
        self.cursor = self.text.len();
        self.marked = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    /// Mark the content as rejected: the border turns to the danger colour.
    pub fn set_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        if self.invalid != invalid {
            self.invalid = invalid;
            cx.notify();
        }
    }

    fn utf16_to_byte(&self, offset: usize) -> usize {
        let mut units = 0;
        for (index, character) in self.text.char_indices() {
            if units >= offset {
                return index;
            }
            units += character.len_utf16();
        }
        self.text.len()
    }

    fn byte_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())]
            .chars()
            .map(char::len_utf16)
            .sum()
    }

    fn utf16_range_to_byte(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_byte(range.start)..self.utf16_to_byte(range.end)
    }

    fn byte_range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.byte_to_utf16(range.start)..self.byte_to_utf16(range.end)
    }

    fn previous_boundary(&self, from: usize) -> usize {
        self.text[..from]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, from: usize) -> usize {
        self.text[from..]
            .chars()
            .next()
            .map_or(self.text.len(), |character| from + character.len_utf8())
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let text = single_line(text);
        self.text.replace_range(range.clone(), &text);
        self.cursor = range.start + text.len();
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt || modifiers.function {
            return;
        }
        let handled = match event.keystroke.key.as_str() {
            "left" => {
                self.cursor = self.previous_boundary(self.cursor);
                true
            }
            "right" => {
                self.cursor = self.next_boundary(self.cursor);
                true
            }
            "home" => {
                self.cursor = 0;
                true
            }
            "end" => {
                self.cursor = self.text.len();
                true
            }
            "backspace" => {
                if self.cursor > 0 {
                    let start = self.previous_boundary(self.cursor);
                    self.replace(start..self.cursor, "", cx);
                }
                true
            }
            "delete" => {
                if self.cursor < self.text.len() {
                    let end = self.next_boundary(self.cursor);
                    self.replace(self.cursor..end, "", cx);
                }
                true
            }
            "enter" => {
                cx.emit(if modifiers.shift {
                    TextFieldEvent::SubmitBackward
                } else {
                    TextFieldEvent::Submit
                });
                true
            }
            "escape" => {
                cx.emit(TextFieldEvent::Cancelled);
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item: ClipboardItem| item.text())
        {
            let range = self.marked.take().unwrap_or(self.cursor..self.cursor);
            self.replace(range, &text, cx);
        }
    }
}

fn bullets(text: &str) -> String {
    text.chars().map(|_| '\u{2022}').collect()
}

fn single_line(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character == '\n' || character == '\r' {
                ' '
            } else {
                character
            }
        })
        .collect()
}

impl Drop for TextField {
    fn drop(&mut self) {
        if self.masked {
            self.text.zeroize();
        }
    }
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.utf16_range_to_byte(&range);
        *adjusted_range = Some(self.byte_range_to_utf16(&bytes));
        Some(self.text[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let cursor = self.byte_to_utf16(self.cursor);
        Some(UTF16Selection {
            range: cursor..cursor,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|range| self.byte_range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.utf16_range_to_byte(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or(self.cursor..self.cursor);
        self.marked = None;
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.utf16_range_to_byte(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or(self.cursor..self.cursor);
        let start = range.start;
        self.replace(range, new_text, cx);
        let end = self.cursor;
        self.marked = (start != end).then_some(start..end);
        if let Some(selected) = new_selected_range {
            // The platform's range is relative to the start of the new text.
            let marked_text = &self.text[start..end];
            let offset: usize = marked_text
                .chars()
                .scan(0, |units, character| {
                    let at = *units;
                    *units += character.len_utf16();
                    Some((at, character.len_utf8()))
                })
                .take_while(|(units, _)| *units < selected.end)
                .map(|(_, bytes)| bytes)
                .sum();
            self.cursor = start + offset;
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let focused = self.focus.is_focused(window);
        let border = if self.invalid {
            colors.danger
        } else if focused {
            self.theme.focus.color
        } else {
            colors.border.control
        };
        let entity = cx.entity();
        let focus = self.focus.clone();
        let (before, after) = self.text.split_at(self.cursor);
        let (before, after) = if self.masked {
            (bullets(before), bullets(after))
        } else {
            (before.to_owned(), after.to_owned())
        };
        let empty = self.text.is_empty();
        let caret = div()
            .flex_none()
            .w(px(1.))
            .h(px(f32::from(self.theme.typography.body)) * 1.3)
            .when(focused, |caret| caret.bg(gpui_color(colors.fg.text)));
        div()
            .id(self.id.clone())
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .when(!self.masked, |field| {
                field.aria_value(SharedString::from(self.text.clone()))
            })
            .track_focus(&self.focus)
            .key_context("TextField")
            .on_key_down(cx.listener(|this, event, _window, cx| this.on_key_down(event, cx)))
            .on_action(cx.listener(|this, _: &Paste, _window, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &PasteRaw, _window, cx| this.paste(cx)))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .min_w(px(120.))
            .h(px(f32::from(self.theme.spacing.space_6)))
            .px(px(f32::from(self.theme.spacing.space_2)))
            .rounded(px(f32::from(self.theme.radius.control)))
            .border(px(f32::from(self.theme.focus.width)))
            .border_color(gpui_color(border))
            .bg(gpui_color(colors.bg.panel))
            .text_color(gpui_color(colors.fg.text))
            .cursor_text()
            .child(
                canvas(
                    |_bounds, _window, _cx| (),
                    move |bounds, (), window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(before)
            .child(caret)
            .child(after)
            .when(empty, |field| {
                field.child(
                    div()
                        .text_color(gpui_color(colors.fg.muted))
                        .child(self.placeholder.clone()),
                )
            })
    }
}
