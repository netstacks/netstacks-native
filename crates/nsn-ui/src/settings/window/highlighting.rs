//! The Highlighting section: the rule list, its dialogs and the imports and
//! the export (`docs/11` M2-T3).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{AppContext, Context, Entity, PathPromptOptions, SharedString, Window};
use nsn_backend::{
    HighlightCategory, HighlightRule, export_json, is_duplicate, iso8601_utc, parse_json,
    parse_words_ini, presets,
};
use nsn_term::TerminalTheme;

use super::{Hosted, SettingsWindow};
use crate::dialogs::{HighlightDialog, HighlightImportDialog, ImportGroup};
use crate::widgets::{
    Button, ButtonVariant, Checkbox, Control, Field, Form, Picker, PickerOption, TextField, Tone,
};

/// The name the export file is offered under.
pub const EXPORT_NAME: &str = "netstacks-highlight-rules.json";

/// What an import reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportFormat {
    /// A `SecureCRT` `words.ini`.
    WordsIni,
    /// An export file or a bare list of rules.
    Json,
}

impl ImportFormat {
    const fn title(self) -> &'static str {
        match self {
            Self::WordsIni => "Import from SecureCRT",
            Self::Json => "Import from JSON",
        }
    }

    const fn prompt(self) -> &'static str {
        match self {
            Self::WordsIni => "Choose words.ini",
            Self::Json => "Choose a rules file",
        }
    }
}

/// The category filter's options: every category, then each one.
pub(super) fn category_filter_options() -> Vec<PickerOption> {
    std::iter::once(PickerOption::new("", "All Categories"))
        .chain(
            HighlightCategory::ALL
                .into_iter()
                .map(|category| PickerOption::new(category.label(), category.label())),
        )
        .collect()
}

fn seconds_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

impl SettingsWindow {
    /// Read the rules again.
    pub(super) fn reload_highlights(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(highlights) = &self.services.highlights else {
            return;
        };
        let reply = highlights.list();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Ok(rules)) => this.highlights = rules,
                    Ok(Err(failure)) => this.list_error = Some(failure.text),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The rules as last read.
    #[must_use]
    pub fn highlight_rules(&self) -> &[HighlightRule] {
        &self.highlights
    }

    /// The field that narrows the rule list.
    #[must_use]
    pub fn highlight_filter(&self) -> Entity<TextField> {
        self.highlight_filter.clone()
    }

    /// The picker that narrows the rule list to one category.
    #[must_use]
    pub fn highlight_category(&self) -> Entity<Picker> {
        self.highlight_category.clone()
    }

    /// The open New, Edit or Delete rule dialog, for tests.
    #[must_use]
    pub fn highlight_dialog(&self) -> Option<Entity<HighlightDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::Highlight(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The open import dialog, for tests.
    #[must_use]
    pub fn highlight_import_dialog(&self) -> Option<Entity<HighlightImportDialog>> {
        match self.dialog.as_ref().map(|hosted| &hosted.kind) {
            Some(Hosted::HighlightImport(dialog)) => Some(dialog.clone()),
            _ => None,
        }
    }

    fn terminal_theme(&self, cx: &gpui::App) -> TerminalTheme {
        self.model
            .read(cx)
            .settings()
            .terminal_theme()
            .unwrap_or_default()
    }

    /// Open the form for a new rule (`edit` is none) or for changing `edit`,
    /// or the confirmation for deleting it.
    pub fn open_highlight(
        &mut self,
        edit: Option<HighlightRule>,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.highlights.clone() else {
            return;
        };
        if self.dialog.is_some() {
            return;
        }
        let theme = self.theme;
        let terminal = self.terminal_theme(cx);
        let sessions = self.saved_sessions.clone();
        let dialog = cx.new(|dialog_cx| match (edit, delete) {
            (Some(rule), true) => HighlightDialog::delete(rule, source, theme, window, dialog_cx),
            (edit, _) => {
                HighlightDialog::edit(edit, &sessions, &terminal, source, theme, window, dialog_cx)
            }
        });
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::Highlight(dialog.clone()), window, cx);
    }

    /// Open the import dialog over `groups`.
    fn open_import(
        &mut self,
        title: &str,
        groups: Vec<ImportGroup>,
        warnings: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.highlights.clone() else {
            return;
        };
        if self.dialog.is_some() {
            return;
        }
        let theme = self.theme;
        let title = title.to_owned();
        let dialog = cx.new(|dialog_cx| {
            HighlightImportDialog::new(title, groups, warnings, source, theme, window, dialog_cx)
        });
        let opener = self.root_focus.clone();
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.present(&dialog, Hosted::HighlightImport(dialog.clone()), window, cx);
    }

    /// Open **Import Preset…**: the four built-in presets, each rule with an
    /// Already exists mark when a rule with its pattern is already kept.
    pub fn open_import_presets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let groups = presets()
            .iter()
            .map(|preset| ImportGroup {
                title: preset.name.to_owned(),
                description: Some(preset.description.to_owned()),
                rules: preset
                    .rules
                    .iter()
                    .map(|draft| (draft.clone(), is_duplicate(&self.highlights, draft)))
                    .collect(),
            })
            .collect();
        self.open_import("Import Preset", groups, Vec::new(), window, cx);
    }

    /// Open an import dialog over the text of a file read as `format`.
    pub fn open_import_text(
        &mut self,
        format: ImportFormat,
        name: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (drafts, warnings) = match format {
            ImportFormat::WordsIni => {
                let parsed = parse_words_ini(text);
                (parsed.rules, parsed.warnings)
            }
            ImportFormat::Json => match parse_json(text) {
                Ok(rules) if rules.is_empty() => {
                    (rules, vec!["The file holds no rules.".to_owned()])
                }
                Ok(rules) => (rules, Vec::new()),
                Err(reason) => {
                    self.note = Some(SharedString::from(format!("{name}: {reason}")));
                    cx.notify();
                    return;
                }
            },
        };
        if drafts.is_empty() {
            self.note = Some(SharedString::from(warnings.into_iter().next().map_or_else(
                || format!("{name} holds no rules."),
                |warning| format!("{name}: {warning}"),
            )));
            cx.notify();
            return;
        }
        let groups = vec![ImportGroup {
            title: name.to_owned(),
            description: None,
            rules: drafts
                .into_iter()
                .map(|draft| {
                    let exists = is_duplicate(&self.highlights, &draft);
                    (draft, exists)
                })
                .collect(),
        }];
        self.open_import(format.title(), groups, warnings, window, cx);
    }

    /// Ask for a file and open the import over it.
    fn import_from_file(
        &mut self,
        format: ImportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.services.highlights.is_none() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format.prompt().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let name = path.file_name().map_or_else(
                || "the file".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
            let read = cx
                .background_spawn(async move { std::fs::read_to_string(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(text) => this.open_import_text(format, &name, &text, window, cx),
                Err(error) => {
                    this.note = Some(SharedString::from(format!(
                        "Could not read {name}: {error}"
                    )));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The rules as an export file, with every rule kept, as of `seconds`
    /// since the Unix epoch.
    #[must_use]
    pub fn export_text(&self, seconds: i64) -> String {
        export_json(&self.highlights, &iso8601_utc(seconds))
    }

    /// Ask where to save the rules and write them there.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.highlights.is_empty() {
            return;
        }
        let text = self.export_text(seconds_now());
        let count = self.highlights.len();
        let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let picked = cx.prompt_for_new_path(&directory, Some(EXPORT_NAME));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = cx
                .background_spawn({
                    let path = path.clone();
                    async move { std::fs::write(&path, text) }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.note = Some(SharedString::from(match written {
                    Ok(()) => format!(
                        "Exported {count} highlight {} to {}",
                        if count == 1 { "rule" } else { "rules" },
                        path.display()
                    ),
                    Err(error) => format!("Could not write {}: {error}", path.display()),
                }));
                cx.notify();
            });
        })
        .detach();
    }

    /// Turn a rule on or off from the list.
    pub fn set_rule_enabled(
        &mut self,
        id: &str,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(source), Some(rule)) = (
            self.services.highlights.clone(),
            self.highlights.iter().find(|rule| rule.id == id).cloned(),
        ) else {
            return;
        };
        let mut draft = rule.draft;
        draft.enabled = enabled;
        let reply = source.save(Some(id), draft);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Err(failure)) = outcome {
                    this.note = Some(SharedString::from(failure.text));
                }
                this.reload_highlights(window, cx);
                cx.emit(super::SettingsWindowEvent::CatalogChanged);
            });
        })
        .detach();
    }

    /// The rules that match the search and the category filter, as last read.
    #[must_use]
    pub fn visible_highlights(&self, cx: &gpui::App) -> Vec<HighlightRule> {
        let query = self.highlight_filter.read(cx).text().trim().to_lowercase();
        let category = self.highlight_category.read(cx).selected().to_owned();
        self.highlights
            .iter()
            .filter(|rule| category.is_empty() || rule.draft.category.label() == category)
            .filter(|rule| {
                query.is_empty()
                    || rule.draft.name.to_lowercase().contains(&query)
                    || rule.draft.pattern.to_lowercase().contains(&query)
            })
            .cloned()
            .collect()
    }

    /// The badges of a rule's row: Global or Session, Regex, and Off when it is
    /// disabled.
    fn rule_detail(&self, rule: &HighlightRule) -> String {
        let draft = &rule.draft;
        let mut badges = vec![match &draft.session_id {
            None => "Global".to_owned(),
            Some(id) => self
                .saved_sessions
                .iter()
                .find(|(session, _)| session == id)
                .map_or_else(
                    || "Session".to_owned(),
                    |(_, name)| format!("Session: {name}"),
                ),
        }];
        if draft.is_regex {
            badges.push("Regex".to_owned());
        }
        if !draft.enabled {
            badges.push("Off".to_owned());
        }
        let mut pattern = draft.pattern.chars().take(48).collect::<String>();
        if draft.pattern.chars().count() > 48 {
            pattern.push('\u{2026}');
        }
        badges.push(pattern);
        badges.join(" \u{b7} ")
    }

    pub(super) fn highlighting_form(&mut self, cx: &mut Context<Self>) -> Form {
        let theme = self.theme;
        let mut form = self.registry_groups(super::Section::Highlighting, Form::new(), cx);
        let toolbar = Form::new()
            .field(
                Field::row("Add a rule")
                    .help("Colour the text that matches a word or a regular expression.")
                    .accessory(
                        Button::new("highlight-new", "Add Rule\u{2026}", theme).on_click(
                            cx.listener(|this, _event, window, cx| {
                                this.open_highlight(None, false, window, cx);
                            }),
                        ),
                    ),
            )
            .field(
                Field::row("Import")
                    .help("Rules that are already kept are marked and start unchecked.")
                    .accessory(
                        Button::new("highlight-import-preset", "Import Preset\u{2026}", theme)
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.open_import_presets(window, cx);
                            })),
                    )
                    .accessory(
                        Button::new("highlight-import-words", "From SecureCRT\u{2026}", theme)
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.import_from_file(ImportFormat::WordsIni, window, cx);
                            })),
                    )
                    .accessory(
                        Button::new("highlight-import-json", "From JSON\u{2026}", theme).on_click(
                            cx.listener(|this, _event, window, cx| {
                                this.import_from_file(ImportFormat::Json, window, cx);
                            }),
                        ),
                    ),
            )
            .field(
                Field::row("Export")
                    .help("Write every rule to a JSON file.")
                    .accessory(
                        Button::new("highlight-export", "Export\u{2026}", theme)
                            .enabled(!self.highlights.is_empty())
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.export(window, cx);
                            })),
                    ),
            );
        form = form.section(Some("Rules"), toolbar);

        let mut list = Form::new();
        if self.highlights.is_empty() {
            list = list.status(
                "settings-no-highlights",
                Tone::Muted,
                "No rules yet. Add one, or import a preset.",
            );
        } else {
            list = list
                .field(Field::new("Search", self.highlight_filter.clone()))
                .field(Field::new("Category", self.highlight_category.clone()));
        }
        let shown = self.visible_highlights(cx);
        if shown.is_empty() && !self.highlights.is_empty() {
            list = list.status(
                "settings-no-highlight-match",
                Tone::Muted,
                "No rule matches the search.",
            );
        }
        form = form.section(Some("Your rules"), list);
        for category in HighlightCategory::ALL {
            let members = shown
                .iter()
                .filter(|rule| rule.draft.category == category)
                .cloned()
                .collect::<Vec<_>>();
            if members.is_empty() {
                continue;
            }
            let mut rows = Form::new();
            for rule in members {
                rows = rows.field(self.rule_row(&rule, cx));
            }
            form = form.section(Some(category.label()), rows);
        }
        form
    }

    fn rule_row(&mut self, rule: &HighlightRule, cx: &mut Context<Self>) -> Field {
        let theme = self.theme;
        let focus = self
            .rule_focus
            .entry(rule.id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let enabled = rule.draft.enabled;
        let weak = cx.weak_entity();
        let toggle_id = rule.id.clone();
        let switch = Checkbox::new(
            SharedString::from(format!("highlight-enabled-{}", rule.id)),
            rule.draft.name.clone(),
            enabled,
            &focus,
            move |window, cx| {
                let id = toggle_id.clone();
                let _ = weak.update(cx, |this, cx| {
                    this.set_rule_enabled(&id, !enabled, window, cx);
                });
            },
        );
        let (edit, delete) = (rule.clone(), rule.clone());
        Field::new(rule.draft.name.clone(), Control::Toggle(switch))
            .help(self.rule_detail(rule))
            .accessory(
                Button::new(
                    SharedString::from(format!("highlight-edit-{}", rule.id)),
                    "Edit\u{2026}",
                    theme,
                )
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.open_highlight(Some(edit.clone()), false, window, cx);
                })),
            )
            .accessory(
                Button::new(
                    SharedString::from(format!("highlight-delete-{}", rule.id)),
                    "Delete\u{2026}",
                    theme,
                )
                .variant(ButtonVariant::Danger)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.open_highlight(Some(delete.clone()), true, window, cx);
                })),
            )
    }
}
