//! The terminal find bar: query, case and regex toggles, navigation and count.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Render, Role, SharedString,
    Subscription, Window, prelude::*,
};
use nsn_term::SearchOptions;

use super::TerminalView;
use crate::tokens::Theme;
use crate::widgets::bar::status_text;
use crate::widgets::{
    Bar, Button, ButtonVariant, IconName, TextField, TextFieldEvent, focus_deferred,
};

/// Events emitted by a [`FindBar`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FindBarEvent {
    /// The bar closed; focus belongs back in the terminal.
    Closed,
}

/// What the bar reports about the current query.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FindState {
    /// Whether a query is typed.
    pub has_query: bool,
    /// Whether the query is a regex that does not compile.
    pub invalid: bool,
    /// Number of matches in the screen and scrollback.
    pub match_count: usize,
    /// Zero-based current match, once the user has navigated or typed.
    pub current: Option<usize>,
}

impl FindState {
    /// The count text shown beside the buttons and exposed as a status.
    #[must_use]
    pub fn label(&self) -> String {
        if !self.has_query {
            String::new()
        } else if self.invalid {
            "Invalid regular expression".to_owned()
        } else if self.match_count == 0 {
            "No matches".to_owned()
        } else if let Some(current) = self.current {
            format!("{} of {}", current + 1, self.match_count)
        } else if self.match_count == 1 {
            "1 match".to_owned()
        } else {
            format!("{} matches", self.match_count)
        }
    }
}

/// A find bar bound to one terminal view.
pub struct FindBar {
    terminal: Entity<TerminalView>,
    field: Entity<TextField>,
    options: SearchOptions,
    state: FindState,
    open: bool,
    theme: Theme,
    case_focus: FocusHandle,
    regex_focus: FocusHandle,
    previous_focus: FocusHandle,
    next_focus: FocusHandle,
    close_focus: FocusHandle,
    _field_subscription: Subscription,
}

impl FindBar {
    /// Create a closed find bar for `terminal`.
    pub fn new(terminal: Entity<TerminalView>, theme: Theme, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|field_cx| {
            TextField::new("find-query", "Find in terminal", "Find", theme, field_cx)
        });
        let subscription = cx.subscribe(&field, |this, field, event, cx| match event {
            TextFieldEvent::Changed => this.query_changed(&field, cx),
            TextFieldEvent::Submit => this.step(true, cx),
            TextFieldEvent::SubmitBackward => this.step(false, cx),
            TextFieldEvent::Cancelled => this.close_requested(cx),
        });
        Self {
            terminal,
            field,
            options: SearchOptions::default(),
            state: FindState::default(),
            open: false,
            theme,
            case_focus: cx.focus_handle().tab_stop(true),
            regex_focus: cx.focus_handle().tab_stop(true),
            previous_focus: cx.focus_handle().tab_stop(true),
            next_focus: cx.focus_handle().tab_stop(true),
            close_focus: cx.focus_handle().tab_stop(true),
            _field_subscription: subscription,
        }
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.field
            .update(cx, |field, cx| field.set_theme(theme, cx));
        cx.notify();
    }

    /// Whether the bar is shown.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// The current query, options-independent text.
    #[must_use]
    pub fn query<'a>(&self, cx: &'a App) -> &'a str {
        self.field.read(cx).text()
    }

    /// Match count and position for the current query.
    #[must_use]
    pub const fn state(&self) -> FindState {
        self.state
    }

    /// The case and regex toggles.
    #[must_use]
    pub const fn options(&self) -> SearchOptions {
        self.options
    }

    /// Focus handle of the query field.
    #[must_use]
    pub fn field_focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.read(cx).focus_handle(cx)
    }

    /// Whether keyboard focus is on any control of the bar.
    #[must_use]
    pub fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.field_focus_handle(cx).is_focused(window)
                || self.case_focus.is_focused(window)
                || self.regex_focus.is_focused(window)
                || self.previous_focus.is_focused(window)
                || self.next_focus.is_focused(window)
                || self.close_focus.is_focused(window))
    }

    /// Show the bar and focus the query. An existing query is searched again.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        let field = self.field.clone();
        self.apply_query(&field, cx);
        let handle = self.field_focus_handle(cx);
        focus_deferred(&handle, window, cx, |_| true);
        cx.notify();
    }

    /// Hide the bar, drop the highlights and ask for focus to return to the terminal.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.state = FindState::default();
        self.terminal.update(cx, TerminalView::clear_search);
        cx.emit(FindBarEvent::Closed);
        cx.notify();
    }

    /// Replace the query text.
    pub fn set_query(&mut self, text: &str, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.set_text(text, cx));
    }

    /// Switch case-sensitive matching and search again.
    pub fn toggle_case(&mut self, cx: &mut Context<Self>) {
        self.options.case_sensitive = !self.options.case_sensitive;
        let field = self.field.clone();
        self.apply_query(&field, cx);
        cx.notify();
    }

    /// Switch between literal and regular-expression queries and search again.
    pub fn toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.options.regex = !self.options.regex;
        let field = self.field.clone();
        self.apply_query(&field, cx);
        cx.notify();
    }

    /// Move to the next (`forward`) or previous match.
    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.state.has_query || self.state.invalid {
            return;
        }
        let status = self
            .terminal
            .update(cx, |terminal, cx| terminal.search_step(forward, cx));
        self.state.match_count = status.match_count;
        self.state.current = status.current;
        cx.notify();
    }

    fn close_requested(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
    }

    fn query_changed(&mut self, field: &Entity<TextField>, cx: &mut Context<Self>) {
        self.apply_query(field, cx);
        if self.state.has_query && !self.state.invalid && self.state.match_count > 0 {
            self.step(true, cx);
        }
    }

    fn apply_query(&mut self, field: &Entity<TextField>, cx: &mut Context<Self>) {
        let query = field.read(cx).text().to_owned();
        let options = self.options;
        let result = self
            .terminal
            .update(cx, |terminal, cx| terminal.set_search(&query, options, cx));
        self.state = match result {
            Ok(status) => FindState {
                has_query: !query.is_empty(),
                invalid: false,
                match_count: status.match_count,
                current: status.current,
            },
            Err(_) => FindState {
                has_query: true,
                invalid: true,
                match_count: 0,
                current: None,
            },
        };
        let invalid = self.state.invalid;
        field.update(cx, |field, cx| field.set_invalid(invalid, cx));
        cx.notify();
    }

    fn refreshed_state(&self, cx: &App) -> FindState {
        if !self.state.has_query || self.state.invalid {
            return self.state;
        }
        let status = self.terminal.read(cx).search_status();
        FindState {
            match_count: status.match_count,
            current: status.current,
            ..self.state
        }
    }

    /// An icon button of the bar.
    fn control(
        &self,
        id: &'static str,
        label: &'static str,
        icon: IconName,
        focus: &FocusHandle,
    ) -> Button {
        Button::icon(id, icon, label, self.theme)
            .variant(ButtonVariant::Quiet)
            .focus(focus)
    }
}

impl EventEmitter<FindBarEvent> for FindBar {}

impl Focusable for FindBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field_focus_handle(cx)
    }
}

impl Render for FindBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        let label = SharedString::from(self.refreshed_state(cx).label());
        Bar::new("find-bar", Role::Search, "Find in terminal", self.theme)
            .field(self.field.clone())
            .child(
                self.control(
                    "find-case",
                    "Match case",
                    IconName::MatchCase,
                    &self.case_focus,
                )
                .toggled(self.options.case_sensitive)
                .on_click(cx.listener(|this, _event, _window, cx| this.toggle_case(cx))),
            )
            .child(
                self.control(
                    "find-regex",
                    "Regular expression",
                    IconName::Regex,
                    &self.regex_focus,
                )
                .toggled(self.options.regex)
                .on_click(cx.listener(|this, _event, _window, cx| this.toggle_regex(cx))),
            )
            .child(
                self.control(
                    "find-previous",
                    "Previous match",
                    IconName::ChevronUp,
                    &self.previous_focus,
                )
                .on_click(cx.listener(|this, _event, _window, cx| this.step(false, cx))),
            )
            .child(
                self.control(
                    "find-next",
                    "Next match",
                    IconName::ChevronDown,
                    &self.next_focus,
                )
                .on_click(cx.listener(|this, _event, _window, cx| this.step(true, cx))),
            )
            .child(status_text("find-count", label, self.theme))
            .spacer()
            .child(
                self.control(
                    "find-close",
                    "Close find bar",
                    IconName::Close,
                    &self.close_focus,
                )
                .on_click(cx.listener(|this, _event, _window, cx| this.close(cx))),
            )
            .into_any_element()
    }
}
