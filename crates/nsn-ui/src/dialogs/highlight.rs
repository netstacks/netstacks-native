//! The New rule, Edit rule and Delete rule modals of Settings > Highlighting.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Subscription, Window,
};
use nsn_backend::{HighlightCategory, HighlightRule, HighlightRuleDraft, parse_colour};
use nsn_term::{TerminalTheme, matches_in_text};

use super::DialogEvent;
use super::form::{CheckRow, FormState, Saving, SharedForm, await_save, field};
use crate::highlights_source::HighlightsSource;
use crate::tokens::{Color, Theme};
use crate::widgets::{
    Code, ColourEvent, ColourField, Control, Field, Form, Modal, ModalEvent, ModalSize, Picker,
    PickerEvent, PickerOption, TextArea, TextAreaEvent, TextField, TextFieldEvent, Tone,
};

/// The labels of the fields, which a refusal names.
const NAME: &str = "Name";
const PATTERN: &str = "Pattern";
const PRIORITY: &str = "Priority";

/// The sample a new rule's preview starts with.
const SAMPLE: &str = "GigabitEthernet0/1 is up, line protocol is up\nGigabitEthernet0/2 is administratively down\nInternet address is 192.0.2.11/30\n%LINK-3-UPDOWN: Interface Gi0/3, changed state to down";

/// The rule's fields.
#[derive(Clone)]
struct Fields {
    name: Entity<TextField>,
    pattern: Entity<TextField>,
    regex: CheckRow,
    case_sensitive: CheckRow,
    whole_word: CheckRow,
    foreground: Entity<ColourField>,
    background: Entity<ColourField>,
    bold: CheckRow,
    italic: CheckRow,
    underline: CheckRow,
    category: Entity<Picker>,
    priority: Entity<TextField>,
    scope: Entity<Picker>,
    enabled: CheckRow,
    sample: Entity<TextArea>,
}

/// What the dialog does.
enum Mode {
    /// Create (`rule` is none) or change a rule.
    Edit {
        rule: Option<HighlightRule>,
        fields: Box<Fields>,
    },
    /// Confirm deleting a rule.
    Delete(HighlightRule),
}

/// The preview last computed, and what it was computed from.
#[derive(Default)]
struct PreviewCache {
    key: Option<String>,
    lines: Vec<Vec<(SharedString, Color)>>,
    status: Option<(Tone, String)>,
}

/// The modal that creates, edits or deletes a highlight rule.
///
/// The form is the shared [`Form`] with the shared colour field, with a live
/// preview under it: the pattern is run over sample text the way the terminal
/// runs it. Delete is an alert modal that opens on **Cancel** (`docs/06` §6).
pub struct HighlightDialog {
    modal: Entity<Modal>,
    mode: Mode,
    form: SharedForm,
    source: Rc<dyn HighlightsSource>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

fn category_options() -> Vec<PickerOption> {
    HighlightCategory::ALL
        .into_iter()
        .map(|category| PickerOption::new(category.label(), category.label()))
        .collect()
}

fn scope_options(sessions: &[(String, String)]) -> Vec<PickerOption> {
    std::iter::once(PickerOption::new("", "Global (every tab)"))
        .chain(
            sessions
                .iter()
                .map(|(id, name)| PickerOption::new(id.clone(), format!("Only {name}"))),
        )
        .collect()
}

fn color(rgb: nsn_term::Rgb) -> Color {
    Color::rgb(rgb.r, rgb.g, rgb.b)
}

impl Fields {
    // One field per control of the form reads best as one constructor.
    #[allow(clippy::too_many_lines)]
    fn new<T: 'static>(
        rule: Option<&HighlightRule>,
        sessions: &[(String, String)],
        terminal: &TerminalTheme,
        theme: Theme,
        cx: &mut Context<T>,
    ) -> Self {
        let draft = rule.map(|rule| &rule.draft);
        let name = field("highlight-name", NAME, "Interface down", theme, cx);
        let pattern = field(
            "highlight-pattern",
            PATTERN,
            "line protocol is down",
            theme,
            cx,
        );
        let priority = field("highlight-priority", PRIORITY, "100", theme, cx);
        let colour = |id: &'static str, label: &'static str, cx: &mut Context<T>| {
            let terminal = terminal.clone();
            cx.new(|colour_cx| ColourField::new(id, label, &terminal, true, theme, colour_cx))
        };
        let fields = Self {
            name,
            pattern,
            regex: CheckRow::new(
                "highlight-regex",
                "Regular expression",
                draft.is_some_and(|d| d.is_regex),
                cx,
            ),
            case_sensitive: CheckRow::new(
                "highlight-case",
                "Case sensitive",
                draft.is_some_and(|d| d.case_sensitive),
                cx,
            ),
            whole_word: CheckRow::new(
                "highlight-word",
                "Whole word",
                draft.is_some_and(|d| d.whole_word),
                cx,
            ),
            foreground: colour("highlight-foreground", "Text colour", cx),
            background: colour("highlight-background", "Background colour", cx),
            bold: CheckRow::new("highlight-bold", "Bold", draft.is_some_and(|d| d.bold), cx),
            italic: CheckRow::new(
                "highlight-italic",
                "Italic",
                draft.is_some_and(|d| d.italic),
                cx,
            ),
            underline: CheckRow::new(
                "highlight-underline",
                "Underline",
                draft.is_some_and(|d| d.underline),
                cx,
            ),
            category: cx.new(|picker_cx| {
                Picker::new(
                    "highlight-category",
                    "Category",
                    category_options(),
                    draft.map_or("Custom", |d| d.category.label()),
                    theme,
                    picker_cx,
                )
            }),
            priority,
            scope: cx.new(|picker_cx| {
                Picker::new(
                    "highlight-scope",
                    "Scope",
                    scope_options(sessions),
                    draft
                        .and_then(|d| d.session_id.as_deref())
                        .unwrap_or_default(),
                    theme,
                    picker_cx,
                )
            }),
            enabled: CheckRow::new(
                "highlight-enabled",
                "Enabled",
                draft.is_none_or(|d| d.enabled),
                cx,
            ),
            sample: cx.new(|area_cx| {
                TextArea::new(
                    "highlight-sample",
                    "Sample text",
                    "Paste output to test the pattern on",
                    theme,
                    area_cx,
                )
                .with_monospace(true)
                .with_rows(3)
            }),
        };
        let text = |field: &Entity<TextField>, value: &str, cx: &mut Context<T>| {
            field.update(cx, |field, field_cx| field.set_text(value, field_cx));
        };
        if let Some(draft) = draft {
            text(&fields.name, &draft.name, cx);
            text(&fields.pattern, &draft.pattern, cx);
            text(&fields.priority, &draft.priority.to_string(), cx);
            fields.foreground.update(cx, |field, field_cx| {
                field.set_value(draft.foreground.as_deref(), field_cx);
            });
            fields.background.update(cx, |field, field_cx| {
                field.set_value(draft.background.as_deref(), field_cx);
            });
        } else {
            text(
                &fields.priority,
                &nsn_backend::DEFAULT_PRIORITY.to_string(),
                cx,
            );
        }
        fields
            .sample
            .update(cx, |area, area_cx| area.set_text(SAMPLE, area_cx));
        fields
    }

    /// The rule as the form stands, or what is wrong with a field.
    fn draft(&self, cx: &gpui::App) -> Result<HighlightRuleDraft, (&'static str, String)> {
        let priority_text = self.priority.read(cx).text().trim().to_owned();
        let priority = priority_text.parse::<i64>().map_err(|_| {
            (
                PRIORITY,
                "Priority is a whole number, such as 100.".to_owned(),
            )
        })?;
        let scope = self.scope.read(cx).selected().to_owned();
        Ok(HighlightRuleDraft {
            name: self.name.read(cx).text().trim().to_owned(),
            pattern: self.pattern.read(cx).text().to_owned(),
            is_regex: self.regex.is_on(),
            case_sensitive: self.case_sensitive.is_on(),
            whole_word: self.whole_word.is_on(),
            foreground: self.foreground.read(cx).value().map(str::to_owned),
            background: self.background.read(cx).value().map(str::to_owned),
            bold: self.bold.is_on(),
            italic: self.italic.is_on(),
            underline: self.underline.is_on(),
            category: HighlightCategory::from_label(self.category.read(cx).selected()),
            priority,
            enabled: self.enabled.is_on(),
            session_id: (!scope.is_empty()).then_some(scope),
        })
    }

    /// Everything the preview depends on, as one string.
    fn preview_key(&self, cx: &gpui::App) -> String {
        format!(
            "{:?}|{}|{}|{}|{}|{:?}|{}",
            self.pattern.read(cx).text(),
            self.regex.is_on(),
            self.case_sensitive.is_on(),
            self.whole_word.is_on(),
            self.sample.read(cx).text(),
            self.foreground.read(cx).value(),
            self.name.read(cx).text(),
        )
    }

    fn focus_handles(&self, cx: &gpui::App) -> Vec<FocusHandle> {
        vec![
            self.name.read(cx).focus_handle(cx),
            self.pattern.read(cx).focus_handle(cx),
            self.regex.focus(),
            self.case_sensitive.focus(),
            self.whole_word.focus(),
            self.foreground.read(cx).focus_handle(cx),
            self.background.read(cx).focus_handle(cx),
            self.bold.focus(),
            self.italic.focus(),
            self.underline.focus(),
            self.category.read(cx).focus_handle(cx),
            self.priority.read(cx).focus_handle(cx),
            self.scope.read(cx).focus_handle(cx),
            self.enabled.focus(),
            self.sample.read(cx).focus_handle(cx),
        ]
    }
}

/// The preview of `fields` on its sample, from the cache when nothing changed.
fn preview(
    fields: &Fields,
    terminal: &TerminalTheme,
    theme: Theme,
    cx: &gpui::App,
    cache: &mut PreviewCache,
) {
    let key = fields.preview_key(cx);
    if cache.key.as_deref() == Some(key.as_str()) {
        return;
    }
    cache.key = Some(key);
    let sample = fields.sample.read(cx).text().to_owned();
    let plain = color(terminal.foreground);
    let plain_lines = |sample: &str| -> Vec<Vec<(SharedString, Color)>> {
        sample
            .lines()
            .map(|line| vec![(SharedString::from(line.to_owned()), plain)])
            .collect()
    };
    let pattern = fields.pattern.read(cx).text().to_owned();
    if pattern.is_empty() {
        cache.lines = plain_lines(&sample);
        cache.status = Some((
            Tone::Muted,
            "Type a pattern to see what it matches.".to_owned(),
        ));
        return;
    }
    let draft = HighlightRuleDraft {
        pattern,
        is_regex: fields.regex.is_on(),
        case_sensitive: fields.case_sensitive.is_on(),
        whole_word: fields.whole_word.is_on(),
        ..HighlightRuleDraft::new("preview", "")
    };
    let rule = match draft.compile("") {
        Ok(rule) => rule,
        Err(error) => {
            cache.lines = plain_lines(&sample);
            cache.status = Some((
                Tone::Danger,
                format!("This is not a valid pattern: {error}"),
            ));
            return;
        }
    };
    let matched = fields
        .foreground
        .read(cx)
        .value()
        .and_then(parse_colour)
        .map_or(theme.colors.brand, |(rgb, _)| color(rgb));
    let found = matches_in_text(rule, &sample);
    cache.lines = sample
        .lines()
        .enumerate()
        .map(|(index, line)| {
            let characters = line.chars().collect::<Vec<_>>();
            let mut runs = Vec::new();
            let mut from = 0;
            for found in found.iter().filter(|found| found.line == index) {
                let start = found.start.min(characters.len());
                let end = (found.end + 1).min(characters.len());
                if start < from || start >= end {
                    continue;
                }
                if start > from {
                    runs.push((
                        characters[from..start].iter().collect::<String>().into(),
                        plain,
                    ));
                }
                runs.push((
                    characters[start..end].iter().collect::<String>().into(),
                    matched,
                ));
                from = end;
            }
            if from < characters.len() || runs.is_empty() {
                runs.push((characters[from..].iter().collect::<String>().into(), plain));
            }
            runs
        })
        .collect();
    cache.status = Some(match found.len() {
        0 => (Tone::Muted, "No match in the sample.".to_owned()),
        1 => (Tone::Success, "1 match in the sample.".to_owned()),
        count => (Tone::Success, format!("{count} matches in the sample.")),
    });
}

impl HighlightDialog {
    /// The form for a new rule (`edit` is none) or for changing `edit`.
    /// `sessions` are the saved sessions a rule can be limited to, as `(id,
    /// name)`; `terminal` colours the preview and the palette.
    // The body, the focus order and the subscriptions are one build.
    #[allow(clippy::too_many_lines)]
    pub fn edit(
        edit: Option<HighlightRule>,
        sessions: &[(String, String)],
        terminal: &TerminalTheme,
        source: Rc<dyn HighlightsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let fields = Fields::new(edit.as_ref(), sessions, terminal, theme, cx);
        let cache = Rc::new(RefCell::new(PreviewCache::default()));
        let (body_form, body_fields, body_terminal) =
            (Rc::clone(&form), fields.clone(), terminal.clone());
        let modal = cx.new(|modal_cx| {
            let mut modal = Modal::form(
                "highlight",
                if edit.is_some() {
                    "Edit highlight rule"
                } else {
                    "New highlight rule"
                },
                "Cancel",
                "Save",
                move |_window, cx| {
                    let form = body_form.borrow();
                    let fields = &body_fields;
                    preview(fields, &body_terminal, theme, cx, &mut cache.borrow_mut());
                    let cache = cache.borrow();
                    let sample_text = fields.sample.read(cx).text().to_owned();
                    let mut test = Form::new().field(
                        Field::new("Sample", fields.sample.clone())
                            .help("The pattern is tried on this text as the terminal would."),
                    );
                    test = test.code(
                        None::<SharedString>,
                        Code::new("highlight-preview", "Preview", sample_text)
                            .colors(
                                color(body_terminal.background),
                                color(body_terminal.foreground),
                            )
                            .lines(cache.lines.clone()),
                    );
                    if let Some((tone, text)) = &cache.status {
                        test = test.status("highlight-preview-status", *tone, text.clone());
                    }
                    Form::new()
                        .error(form.form_error())
                        .field(Field::new(NAME, fields.name.clone()).error(form.field_error(NAME)))
                        .field(
                            Field::new(PATTERN, fields.pattern.clone())
                                .help("Text to find, or a regular expression when that is on.")
                                .error(form.field_error(PATTERN)),
                        )
                        .section(
                            Some("Matching"),
                            Form::new()
                                .checkbox(fields.regex.checkbox())
                                .checkbox(fields.case_sensitive.checkbox())
                                .checkbox(fields.whole_word.checkbox()),
                        )
                        .section(
                            Some("Colours"),
                            Form::new()
                                .field(Field::new(
                                    "Text colour",
                                    Control::Colour(fields.foreground.clone()),
                                ))
                                .field(Field::new(
                                    "Background",
                                    Control::Colour(fields.background.clone()),
                                )),
                        )
                        .section(
                            Some("Text style"),
                            Form::new()
                                .checkbox(fields.bold.checkbox())
                                .checkbox(fields.italic.checkbox())
                                .checkbox(fields.underline.checkbox()),
                        )
                        .section(
                            Some("Where"),
                            Form::new()
                                .field(Field::new("Category", fields.category.clone()))
                                .field(
                                    Field::new(PRIORITY, fields.priority.clone())
                                        .help("A lower number wins where rules overlap.")
                                        .error(form.field_error(PRIORITY)),
                                )
                                .field(
                                    Field::new("Scope", fields.scope.clone())
                                        .help("Global rules apply to every tab."),
                                )
                                .checkbox(fields.enabled.checkbox()),
                        )
                        .section(Some("Test pattern"), test)
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_confirm_keeps_open();
            for handle in fields.focus_handles(modal_cx) {
                modal = modal.with_focusable(handle);
            }
            modal
        });
        let mut subscriptions = vec![Self::subscribe_modal(&modal, window, cx)];
        subscriptions.push(cx.subscribe_in(
            &fields.sample,
            window,
            |this, _area, event: &TextAreaEvent, _window, cx| {
                if *event == TextAreaEvent::Changed {
                    this.redraw(cx);
                }
            },
        ));
        for text in [&fields.name, &fields.pattern, &fields.priority] {
            subscriptions.push(cx.subscribe_in(
                text,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Submit => this.submit(window, cx),
                    TextFieldEvent::Changed => this.edited(cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        for colour in [&fields.foreground, &fields.background] {
            subscriptions.push(cx.subscribe_in(
                colour,
                window,
                |this, _field, _event: &ColourEvent, _window, cx| this.edited(cx),
            ));
        }
        for picker in [&fields.category, &fields.scope] {
            subscriptions.push(cx.subscribe_in(
                picker,
                window,
                |this, _picker, _event: &PickerEvent, _window, cx| this.edited(cx),
            ));
        }
        Self {
            modal,
            mode: Mode::Edit {
                rule: edit,
                fields: Box::new(fields),
            },
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    /// The alert that confirms deleting `rule`.
    pub fn delete(
        rule: HighlightRule,
        source: Rc<dyn HighlightsSource>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let form: SharedForm = Rc::new(RefCell::new(FormState::default()));
        let body_form = Rc::clone(&form);
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "highlight-delete",
                format!("Delete highlight rule {}?", rule.draft.name),
                "Cancel",
                "Delete",
                move |_window, _cx| {
                    Form::new()
                        .text("The rule is removed. Output already on screen is coloured again without it.")
                        .error(body_form.borrow().form_error())
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Small)
            .with_danger()
            .with_confirm_keeps_open()
        });
        let subscriptions = vec![Self::subscribe_modal(&modal, window, cx)];
        Self {
            modal,
            mode: Mode::Delete(rule),
            form,
            source,
            outcome: None,
            _subscriptions: subscriptions,
        }
    }

    fn subscribe_modal(
        modal: &Entity<Modal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            modal,
            window,
            |this, _modal, event: &ModalEvent, window, cx| this.on_modal_event(*event, window, cx),
        )
    }

    /// Show the dialog: the form on its name, the alert on **Cancel**. `opener`
    /// gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the settings window's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The rule this dialog changes or deletes, if it has one.
    #[must_use]
    pub fn rule(&self) -> Option<&HighlightRule> {
        match &self.mode {
            Mode::Edit { rule, .. } => rule.as_ref(),
            Mode::Delete(rule) => Some(rule),
        }
    }

    /// The name field of the form.
    #[must_use]
    pub fn name_field(&self) -> Option<Entity<TextField>> {
        self.fields().map(|fields| fields.name.clone())
    }

    /// The pattern field of the form.
    #[must_use]
    pub fn pattern_field(&self) -> Option<Entity<TextField>> {
        self.fields().map(|fields| fields.pattern.clone())
    }

    /// The priority field of the form.
    #[must_use]
    pub fn priority_field(&self) -> Option<Entity<TextField>> {
        self.fields().map(|fields| fields.priority.clone())
    }

    /// The text colour field of the form.
    #[must_use]
    pub fn foreground_field(&self) -> Option<Entity<ColourField>> {
        self.fields().map(|fields| fields.foreground.clone())
    }

    /// The category picker of the form.
    #[must_use]
    pub fn category_picker(&self) -> Option<Entity<Picker>> {
        self.fields().map(|fields| fields.category.clone())
    }

    /// The scope picker of the form.
    #[must_use]
    pub fn scope_picker(&self) -> Option<Entity<Picker>> {
        self.fields().map(|fields| fields.scope.clone())
    }

    /// The sample text area of the test.
    #[must_use]
    pub fn sample_field(&self) -> Option<Entity<TextArea>> {
        self.fields().map(|fields| fields.sample.clone())
    }

    /// The preview's status line as the test shows it now.
    #[must_use]
    pub fn preview_status(
        &self,
        terminal: &TerminalTheme,
        theme: Theme,
        cx: &gpui::App,
    ) -> Option<String> {
        let fields = self.fields()?;
        let mut cache = PreviewCache::default();
        preview(fields, terminal, theme, cx, &mut cache);
        cache.status.map(|(_, text)| text)
    }

    fn fields(&self) -> Option<&Fields> {
        match &self.mode {
            Mode::Edit { fields, .. } => Some(fields.as_ref()),
            Mode::Delete(_) => None,
        }
    }

    /// The refusal or failure text the body shows, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.form.borrow().error.clone()
    }

    /// Check the form and save, or delete.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.borrow().busy {
            return;
        }
        match &self.mode {
            Mode::Delete(rule) => {
                let (reply, note) = (
                    self.source.delete(&rule.id),
                    format!("Deleted highlight rule {}", rule.draft.name),
                );
                await_save(self, reply, note, window, cx);
            }
            Mode::Edit { rule, fields } => {
                let draft = match fields.draft(cx) {
                    Ok(draft) => draft,
                    Err((label, text)) => {
                        self.form.borrow_mut().refuse_field(label, text);
                        self.redraw(cx);
                        return;
                    }
                };
                if draft.name.is_empty() {
                    fields
                        .name
                        .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                    self.form
                        .borrow_mut()
                        .refuse_field(NAME, "Give the rule a name.");
                    self.redraw(cx);
                    return;
                }
                if draft.pattern.is_empty() {
                    fields
                        .pattern
                        .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                    self.form
                        .borrow_mut()
                        .refuse_field(PATTERN, "Give the rule a pattern.");
                    self.redraw(cx);
                    return;
                }
                if let Err(error) = draft.compile("") {
                    fields
                        .pattern
                        .update(cx, |field, field_cx| field.set_invalid(true, field_cx));
                    self.form
                        .borrow_mut()
                        .refuse_field(PATTERN, format!("This is not a valid pattern: {error}"));
                    self.redraw(cx);
                    return;
                }
                let note = format!("Saved highlight rule {}", draft.name);
                let id = rule.as_ref().map(|rule| rule.id.clone());
                let reply = self.source.save(id.as_deref(), draft);
                await_save(self, reply, note, window, cx);
            }
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        if self.form.borrow_mut().clear_error()
            && let Mode::Edit { fields, .. } = &self.mode
        {
            for text in [&fields.name, &fields.pattern, &fields.priority] {
                text.update(cx, |field, field_cx| field.set_invalid(false, field_cx));
            }
        }
        self.redraw(cx);
    }

    fn on_modal_event(&mut self, event: ModalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Confirmed => self.submit(window, cx),
            ModalEvent::Dismissed | ModalEvent::Closed => {
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

impl Saving for HighlightDialog {
    fn form(&self) -> &SharedForm {
        &self.form
    }

    fn modal_entity(&self) -> &Entity<Modal> {
        &self.modal
    }

    fn set_outcome(&mut self, outcome: DialogEvent) {
        self.outcome = Some(outcome);
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.modal.update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

impl EventEmitter<DialogEvent> for HighlightDialog {}

impl Render for HighlightDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
