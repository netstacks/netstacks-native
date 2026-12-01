//! A multi-line text area with platform text input and IME composition.

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Pixels, Render, Role,
    ScrollHandle, SharedString, UTF16Selection, Window, canvas, div, prelude::*, px, relative,
};

use super::{gpui_color, gpui_focus_ring};
use crate::skin::actions::{CopySelection, Cut, Paste, PasteRaw, SelectAll, TEXT_FIELD_CONTEXT};
use crate::tokens::Theme;
use crate::views::resolve_font_family;

/// Events emitted by a [`TextArea`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextAreaEvent {
    /// The text changed through typing, composition, deletion or paste.
    Changed,
    /// Escape was pressed.
    Cancelled,
}

/// A multi-line text area: a snippet's text, a theme's JSON.
///
/// It is the [`TextField`](super::TextField) with lines: typed and composed
/// text arrives through GPUI's platform input handler, so IME composition
/// shows in place. Enter starts a new line and Tab moves the focus on, as in
/// a form. The cursor moves with Left, Right, Up, Down, Home and End (Home and
/// End go to the line's ends); with Shift they select. Cut, Copy, Paste and
/// Select All work from their chords, the Edit menu and the context menu, each
/// handled only while it applies. The area scrolls inside its height and keeps
/// the cursor's line in view. It never holds a secret.
pub struct TextArea {
    id: ElementId,
    label: SharedString,
    placeholder: SharedString,
    text: String,
    cursor: usize,
    /// The other end of the selection, when there is one.
    anchor: Option<usize>,
    marked: Option<Range<usize>>,
    /// The column Up and Down aim for, kept across short lines.
    goal_column: Option<usize>,
    invalid: bool,
    monospace: bool,
    rows: u16,
    theme: Theme,
    focus: FocusHandle,
    scroll: ScrollHandle,
    reveal_cursor: bool,
}

impl TextArea {
    /// An empty area named `label` that shows `placeholder` while empty.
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
            goal_column: None,
            invalid: false,
            monospace: false,
            rows: 5,
            theme,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            reveal_cursor: false,
        }
    }

    /// Draw the text in the skin's monospace font.
    #[must_use]
    pub const fn with_monospace(mut self, monospace: bool) -> Self {
        self.monospace = monospace;
        self
    }

    /// Show `rows` lines before scrolling (at least two).
    #[must_use]
    pub fn with_rows(mut self, rows: u16) -> Self {
        self.rows = rows.max(2);
        self
    }

    /// The current text, including any uncommitted composition.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replace the text, put the cursor at its end and emit [`TextAreaEvent::Changed`].
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = normalize(text);
        self.cursor = self.text.len();
        self.anchor = None;
        self.marked = None;
        self.goal_column = None;
        self.reveal_cursor = true;
        cx.emit(TextAreaEvent::Changed);
        cx.notify();
    }

    /// Mark the content as rejected: the border turns to the danger colour.
    pub fn set_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        if self.invalid != invalid {
            self.invalid = invalid;
            cx.notify();
        }
    }

    /// The cursor's byte offset.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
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

    /// The byte offset where the line holding `offset` starts.
    fn line_start(&self, offset: usize) -> usize {
        self.text[..offset].rfind('\n').map_or(0, |index| index + 1)
    }

    /// The byte offset where the line holding `offset` ends (before its break).
    fn line_end(&self, offset: usize) -> usize {
        self.text[offset..]
            .find('\n')
            .map_or(self.text.len(), |index| offset + index)
    }

    /// The column of `offset` in characters from its line's start.
    fn column(&self, offset: usize) -> usize {
        self.text[self.line_start(offset)..offset].chars().count()
    }

    /// The offset `column` characters into the line starting at `start`, or
    /// that line's end when it is shorter.
    fn at_column(&self, start: usize, column: usize) -> usize {
        let end = self.line_end(start);
        self.text[start..end]
            .char_indices()
            .nth(column)
            .map_or(end, |(index, _)| start + index)
    }

    /// The offset one line above (`up`) or below the cursor, at the goal column.
    fn vertical(&mut self, up: bool) -> usize {
        let column = *self.goal_column.get_or_insert(self.column(self.cursor));
        let start = self.line_start(self.cursor);
        if up {
            if start == 0 {
                return 0;
            }
            let previous = self.line_start(start - 1);
            self.at_column(previous, column)
        } else {
            let end = self.line_end(self.cursor);
            if end == self.text.len() {
                return self.text.len();
            }
            self.at_column(end + 1, column)
        }
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let text = normalize(text);
        self.text.replace_range(range.clone(), &text);
        self.cursor = range.start + text.len();
        self.anchor = None;
        self.goal_column = None;
        self.reveal_cursor = true;
        cx.emit(TextAreaEvent::Changed);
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

    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to;
        self.reveal_cursor = true;
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt || modifiers.function {
            return;
        }
        let extend = modifiers.shift;
        let selection = self.selection();
        let vertical = matches!(event.keystroke.key.as_str(), "up" | "down");
        if !vertical {
            self.goal_column = None;
        }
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
            "up" | "down" => {
                let to = self.vertical(event.keystroke.key == "up");
                self.move_to(to, extend);
                true
            }
            "home" => {
                self.move_to(self.line_start(self.cursor), extend);
                true
            }
            "end" => {
                self.move_to(self.line_end(self.cursor), extend);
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
                let range = self.input_range();
                self.marked = None;
                self.replace(range, "\n", cx);
                true
            }
            "escape" => {
                cx.emit(TextAreaEvent::Cancelled);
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

    fn copy(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some(range) = self.selection() {
            self.copy(cx);
            self.replace(range, "", cx);
        }
    }
}

/// Line breaks as `\n`, so a pasted `\r\n` is one break.
fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

impl EventEmitter<TextAreaEvent> for TextArea {}

impl Focusable for TextArea {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for TextArea {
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

impl TextArea {
    /// One line as drawn: the text before the selection, the selection
    /// (highlighted) and the caret in the order the cursor puts them, then
    /// the rest. `range` is the line's bytes, without its break.
    fn line(&self, index: usize, range: Range<usize>, focused: bool) -> AnyElement {
        let colors = self.theme.colors;
        let line_height = f32::from(self.theme.typography.body) * 1.4;
        let selection = self.selection().unwrap_or(self.cursor..self.cursor);
        let start = selection.start.clamp(range.start, range.end);
        let end = selection.end.clamp(range.start, range.end);
        let has_caret = (range.start..=range.end).contains(&self.cursor);
        let caret = div()
            .flex_none()
            .w(px(1.))
            .h(px(line_height))
            .when(focused, |caret| caret.bg(gpui_color(colors.fg.text)))
            .into_any_element();
        let highlight = div()
            .flex_none()
            .bg(gpui_color(colors.bg.selected))
            .text_color(gpui_color(colors.fg.on_selected))
            .child(self.text[start..end].to_owned())
            .into_any_element();
        let mut runs = vec![self.text[range.start..start].to_owned().into_any_element()];
        match (has_caret, self.cursor == selection.start) {
            (true, true) => runs.extend([caret, highlight]),
            (true, false) => runs.extend([highlight, caret]),
            (false, _) => runs.push(highlight),
        }
        runs.push(self.text[end..range.end].to_owned().into_any_element());
        div()
            .id(index)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .whitespace_nowrap()
            .min_h(px(line_height))
            .children(runs)
            .into_any_element()
    }

    /// Paste always, and each other edit action only while it applies, so
    /// the menus show it enabled exactly then (`docs/06` §10).
    fn edit_actions(
        area: gpui::Stateful<gpui::Div>,
        copyable: bool,
        empty: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        area.on_action(cx.listener(|this, _: &Paste, _window, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &PasteRaw, _window, cx| this.paste(cx)))
            .when(copyable, |area| {
                area.on_action(cx.listener(|this, _: &CopySelection, _window, cx| this.copy(cx)))
                    .on_action(cx.listener(|this, _: &Cut, _window, cx| this.cut(cx)))
            })
            .when(!empty, |area| {
                area.on_action(cx.listener(|this, _: &SelectAll, _window, cx| this.select_all(cx)))
            })
    }

    /// Every line's byte range, without its break.
    fn line_ranges(&self) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        let mut start = 0;
        for (index, _) in self.text.match_indices('\n') {
            ranges.push(start..index);
            start = index + 1;
        }
        ranges.push(start..self.text.len());
        ranges
    }
}

impl Render for TextArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let focused = self.focus.is_focused(window);
        let border = if self.invalid {
            colors.danger
        } else if focused {
            theme.focus.color
        } else {
            colors.border.control
        };
        let ranges = self.line_ranges();
        let cursor_line = ranges
            .iter()
            .position(|range| (range.start..=range.end).contains(&self.cursor))
            .unwrap_or(0);
        if std::mem::take(&mut self.reveal_cursor) {
            self.scroll.scroll_to_item(cursor_line);
        }
        let lines = ranges
            .into_iter()
            .enumerate()
            .map(|(index, range)| self.line(index, range, focused))
            .collect::<Vec<_>>();
        let entity = cx.entity();
        let focus = self.focus.clone();
        let empty = self.text.is_empty();
        let copyable = self.selection().is_some();
        let line_height = f32::from(theme.typography.body) * 1.4;
        let padding = f32::from(theme.spacing.space_2);
        let height = line_height * f32::from(self.rows) + padding * 2.;
        let mono = self.monospace.then(|| {
            resolve_font_family(
                theme.typography.font_mono,
                "monospace",
                window.text_system().as_ref(),
            )
        });
        div()
            .id(self.id.clone())
            .role(Role::MultilineTextInput)
            .aria_label(self.label.clone())
            .aria_value(SharedString::from(self.text.clone()))
            .debug_selector({
                let label = self.label.clone();
                move || format!("text-area: {label}")
            })
            .track_focus(&self.focus)
            .key_context(TEXT_FIELD_CONTEXT)
            .on_key_down(cx.listener(|this, event, _window, cx| this.on_key_down(event, cx)))
            .map(|area| Self::edit_actions(area, copyable, empty, cx))
            .relative()
            .w_full()
            .min_w(px(120.))
            .h(px(height))
            .rounded(px(f32::from(theme.radius.control)))
            // The text field's hairline and focus ring.
            .border_1()
            .border_color(gpui_color(border))
            .when(focused, |area| area.shadow(vec![gpui_focus_ring(theme)]))
            .bg(gpui_color(colors.bg.panel))
            .text_color(gpui_color(colors.fg.text))
            .line_height(relative(1.4))
            .when_some(mono, gpui::Styled::font_family)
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
            .child(
                div()
                    .id((self.id.clone(), "lines"))
                    .size_full()
                    .p(px(padding))
                    .flex()
                    .flex_col()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .children(lines)
                    .when(empty, |lines| {
                        lines.child(
                            div()
                                .absolute()
                                .top(px(padding))
                                .left(px(padding + 1.))
                                .text_color(gpui_color(colors.fg.muted))
                                .child(self.placeholder.clone()),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn breaks_become_one_kind() {
        assert_eq!(normalize("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }
}
