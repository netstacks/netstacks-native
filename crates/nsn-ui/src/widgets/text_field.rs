//! A single-line text field with platform text input and IME composition.

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Pixels, Render, Role,
    SharedString, UTF16Selection, Window, canvas, div, prelude::*, px,
};
use zeroize::Zeroize;

use super::icon::icon_size;
use super::{Icon, IconName, gpui_color, gpui_focus_ring};
use crate::skin::actions::{CopySelection, Cut, Paste, PasteRaw, SelectAll, TEXT_FIELD_CONTEXT};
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
/// The cursor moves with Left, Right, Home and End; with Shift they select.
/// Cut, Copy, Paste and Select All work from their chords, the Edit menu and
/// the context menu: the field handles their actions only while they apply, so
/// a menu shows each one enabled exactly when it would do something. A masked
/// field never puts its text on the clipboard. Pointer cursor placement and
/// pointer selection are not offered.
pub struct TextField {
    id: ElementId,
    label: SharedString,
    placeholder: SharedString,
    text: String,
    cursor: usize,
    /// The other end of the selection, when there is one; the cursor is its moving end.
    anchor: Option<usize>,
    marked: Option<Range<usize>>,
    invalid: bool,
    masked: bool,
    /// A search field shows a magnifier at its start.
    search: bool,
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
            anchor: None,
            marked: None,
            invalid: false,
            masked: false,
            search: false,
            theme,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Replace the placeholder, as when the value an empty field falls back to changes.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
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

    /// Make the field a search field: it shows a magnifier at its start, as
    /// the platforms' search fields and the concepts do.
    #[must_use]
    pub const fn with_search(mut self) -> Self {
        self.search = true;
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
        self.anchor = None;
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
        self.anchor = None;
        self.marked = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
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
        self.anchor = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    /// The selected byte range, when the selection is not empty.
    #[must_use]
    pub fn selection(&self) -> Option<Range<usize>> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| anchor.min(self.cursor)..anchor.max(self.cursor))
    }

    /// The selected text, when the selection is not empty.
    #[must_use]
    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|range| &self.text[range])
    }

    /// Select the whole text.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
        cx.notify();
    }

    /// What typing replaces: the composition, else the selection, else nothing
    /// at the cursor.
    fn input_range(&self) -> Range<usize> {
        self.marked
            .clone()
            .or_else(|| self.selection())
            .unwrap_or(self.cursor..self.cursor)
    }

    /// Move the cursor to `to`; with `extend` the selection grows from where
    /// the cursor was, otherwise it ends.
    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to;
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt || modifiers.function {
            return;
        }
        let extend = modifiers.shift;
        let selection = self.selection();
        let handled = match event.keystroke.key.as_str() {
            "left" => {
                let to = match (&selection, extend) {
                    (Some(range), false) => range.start,
                    _ => self.previous_boundary(self.cursor),
                };
                self.move_to(to, extend);
                true
            }
            "right" => {
                let to = match (&selection, extend) {
                    (Some(range), false) => range.end,
                    _ => self.next_boundary(self.cursor),
                };
                self.move_to(to, extend);
                true
            }
            "home" => {
                self.move_to(0, extend);
                true
            }
            "end" => {
                self.move_to(self.text.len(), extend);
                true
            }
            "backspace" => {
                if let Some(range) = selection {
                    self.replace(range, "", cx);
                } else if self.cursor > 0 {
                    let start = self.previous_boundary(self.cursor);
                    self.replace(start..self.cursor, "", cx);
                }
                true
            }
            "delete" => {
                if let Some(range) = selection {
                    self.replace(range, "", cx);
                } else if self.cursor < self.text.len() {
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
            let range = self.input_range();
            self.marked = None;
            self.replace(range, &text, cx);
        }
    }

    /// Put the selection on the clipboard. A masked field never does.
    fn copy(&self, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        if let Some(range) = self.selection() {
            self.copy(cx);
            self.replace(range, "", cx);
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
        let anchor = self.byte_to_utf16(self.anchor.unwrap_or(self.cursor));
        Some(UTF16Selection {
            range: anchor.min(cursor)..anchor.max(cursor),
            reversed: cursor < anchor,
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
        let range = range.map_or_else(
            || self.input_range(),
            |range| self.utf16_range_to_byte(&range),
        );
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
        let range = range.map_or_else(
            || self.input_range(),
            |range| self.utf16_range_to_byte(&range),
        );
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

impl TextField {
    /// The text as drawn: before the selection, the selection (highlighted)
    /// and the caret in the order the cursor puts them, then the rest. A
    /// masked field draws bullets.
    fn runs(&self, focused: bool) -> [AnyElement; 4] {
        let colors = self.theme.colors;
        let shown = |text: &str| {
            if self.masked {
                bullets(text)
            } else {
                text.to_owned()
            }
        };
        let selection = self.selection().unwrap_or(self.cursor..self.cursor);
        let caret = div()
            .flex_none()
            .w(px(1.))
            .h(px(f32::from(self.theme.typography.body)) * 1.3)
            .when(focused, |caret| caret.bg(gpui_color(colors.fg.text)))
            .into_any_element();
        let highlight = div()
            .flex_none()
            .bg(gpui_color(colors.bg.selected))
            .text_color(gpui_color(colors.fg.on_selected))
            .child(shown(&self.text[selection.clone()]))
            .into_any_element();
        let (first, second) = if self.cursor == selection.start {
            (caret, highlight)
        } else {
            (highlight, caret)
        };
        [
            shown(&self.text[..selection.start]).into_any_element(),
            first,
            second,
            shown(&self.text[selection.end..]).into_any_element(),
        ]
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
        let empty = self.text.is_empty();
        let copyable = self.selection().is_some() && !self.masked;
        let magnifier = self.search.then(|| {
            div().flex_none().flex().items_center().child(Icon::new(
                IconName::Search,
                icon_size(self.theme.typography.body),
                gpui_color(colors.fg.muted),
            ))
        });
        div()
            .id(self.id.clone())
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .debug_selector({
                let label = self.label.clone();
                move || format!("text-field: {label}")
            })
            .when(!self.masked, |field| {
                field.aria_value(SharedString::from(self.text.clone()))
            })
            .track_focus(&self.focus)
            .key_context(TEXT_FIELD_CONTEXT)
            .on_key_down(cx.listener(|this, event, _window, cx| this.on_key_down(event, cx)))
            .on_action(cx.listener(|this, _: &Paste, _window, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &PasteRaw, _window, cx| this.paste(cx)))
            // Each edit action is handled only while it applies, so the menus
            // show it enabled exactly then (`docs/06` §10).
            .when(copyable, |field| {
                field
                    .on_action(cx.listener(|this, _: &CopySelection, _window, cx| this.copy(cx)))
                    .on_action(cx.listener(|this, _: &Cut, _window, cx| this.cut(cx)))
            })
            .when(!empty, |field| {
                field.on_action(cx.listener(|this, _: &SelectAll, _window, cx| this.select_all(cx)))
            })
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
            // A hairline like the pickers', and the focus ring outside it
            // while the field has the keyboard, as a button shows it.
            .border_1()
            .border_color(gpui_color(border))
            .when(focused, |field| {
                field.shadow(vec![gpui_focus_ring(self.theme)])
            })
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
            .gap(px(f32::from(self.theme.spacing.space_1) + 2.))
            .children(magnifier)
            .child(
                // The text and the caret, or the placeholder.
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .children(self.runs(focused))
                    .when(empty, |line| {
                        line.child(
                            div()
                                .text_color(gpui_color(colors.fg.muted))
                                .child(self.placeholder.clone()),
                        )
                    }),
            )
    }
}
