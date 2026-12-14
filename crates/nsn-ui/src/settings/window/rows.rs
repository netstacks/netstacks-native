//! The rows of the registry's settings: one control per declaration, kept
//! in step with the model, and the Keyboard section's shortcut recorder.

use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, FocusHandle, Focusable, Keystroke, PathPromptOptions,
    SharedString, Subscription, Window,
};
use nsn_term::TerminalTheme;

use super::{Hosted, HostedDialog, SettingsWindow};
use crate::settings::{CustomTheme, Kind, Section, Setting, Settings, Value, keys};
use crate::skin::{ChromeAction, recorded_chord};
use crate::terminal_settings::{font_family_options, ui_font_options};
use crate::tokens::{Color, Skin};
use crate::widgets::{
    Button, ButtonVariant, Checkbox, Code, ColourEvent, ColourField, Control, Field, Form,
    IconName, Modal, ModalEvent, Picker, PickerEvent, PickerOption, Slider, SliderEvent, TextArea,
    TextAreaEvent, TextField, TextFieldEvent,
};

/// A setting row's control, kept between frames.
pub(super) enum RowControl {
    /// A checkbox or switch.
    Toggle(FocusHandle),
    /// A whole number, written when Enter is pressed or the field is left.
    Number {
        field: Entity<TextField>,
        error: Option<String>,
        _subscriptions: [Subscription; 2],
    },
    /// Free text — an address or a token — written when Enter is pressed or
    /// the field is left.
    Text {
        field: Entity<TextField>,
        error: Option<String>,
        _subscriptions: [Subscription; 2],
    },
    /// A percentage: a slider, and the focus of the **Match desktop** switch
    /// that stands for the setting's automatic value.
    Percent {
        slider: Entity<Slider>,
        auto: FocusHandle,
        _subscription: Subscription,
    },
    /// A picker of the setting's values.
    Choice {
        picker: Entity<Picker>,
        _subscription: Subscription,
    },
    /// The custom theme's JSON, stored by Import.
    Json {
        area: Entity<TextArea>,
        _subscription: Subscription,
    },
    /// A shortcut, recorded from the keyboard.
    Chord(FocusHandle),
    /// A colour, chosen from a palette or typed as hex.
    Colour {
        field: Entity<ColourField>,
        _subscription: Subscription,
    },
    /// The strip patterns, one per line, written when the editor is left.
    Patterns {
        area: Entity<TextArea>,
        _subscriptions: [Subscription; 2],
    },
    /// A directory path: a text field written on Enter or blur, and a
    /// **Choose…** button beside it that opens the folder picker.
    Path {
        field: Entity<TextField>,
        _subscriptions: [Subscription; 2],
    },
    /// A setting whose page draws its own editor (the custom patterns).
    Managed,
}

fn id(prefix: &str, key: &str) -> SharedString {
    SharedString::from(format!("{prefix}-{key}"))
}

fn rgb(color: nsn_term::Rgb) -> Color {
    Color::rgb(color.r, color.g, color.b)
}

impl SettingsWindow {
    pub(super) fn build_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.model.read(cx).settings().clone();
        for setting in settings.registry().all() {
            let control = self.control_for(setting, &settings, window, cx);
            self.controls.insert(setting.key.clone(), control);
        }
    }

    /// The text field of the setting `key`, so a test can read or drive it.
    #[must_use]
    pub fn control_field(&self, key: &str) -> Option<Entity<TextField>> {
        match self.controls.get(key)? {
            RowControl::Path { field, .. }
            | RowControl::Number { field, .. }
            | RowControl::Text { field, .. } => Some(field.clone()),
            _ => None,
        }
    }

    /// Move every percentage slider to its setting's value.
    pub(super) fn show_percents(&mut self, cx: &mut Context<Self>) {
        let settings = self.model.read(cx).settings().clone();
        for setting in settings.registry().all() {
            if let Some(RowControl::Percent { slider, .. }) = self.controls.get(&setting.key) {
                let notch = percent_notch(setting, &settings, self.theme.material.root);
                slider.update(cx, |slider, slider_cx| {
                    slider.show_position(notch, slider_cx);
                });
            }
        }
    }

    /// The slider of the percentage setting `key`, so a test can drive it.
    #[must_use]
    pub fn percent_slider(&self, key: &str) -> Option<Entity<Slider>> {
        match self.controls.get(key)? {
            RowControl::Percent { slider, .. } => Some(slider.clone()),
            _ => None,
        }
    }

    fn control_for(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        match setting.kind {
            Kind::Bool => RowControl::Toggle(cx.focus_handle().tab_stop(true)),
            Kind::Chord(_) => RowControl::Chord(cx.focus_handle().tab_stop(true)),
            Kind::Int { .. } => self.number_control(setting, settings, window, cx),
            Kind::Text | Kind::Url => self.text_control(setting, settings, window, cx),
            Kind::ThemeJson => self.json_control(setting, settings, window, cx),
            Kind::Colour => self.colour_control(setting, settings, window, cx),
            Kind::Choice(_) | Kind::FontFamily | Kind::UiFont | Kind::TerminalTheme => {
                self.choice_control(setting, settings, window, cx)
            }
            Kind::Path => self.path_control(setting, settings, window, cx),
            Kind::StripPatterns | Kind::Lines => {
                self.patterns_control(setting, settings, window, cx)
            }
            Kind::CustomPatterns => RowControl::Managed,
            Kind::Percent { min, max, step } => {
                self.percent_control(setting, settings, (min, max, step), window, cx)
            }
        }
    }

    /// A whole-number field, committed on submit and on blur.
    fn number_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let value = settings.value(setting).to_string();
        let field = cx.new(|field_cx| {
            let mut field = TextField::new(
                id("setting", &key),
                setting.label.clone(),
                "",
                theme,
                field_cx,
            );
            field.set_text(&value, field_cx);
            field
        });
        let submit_key = key.clone();
        let changed = cx.subscribe_in(
            &field,
            window,
            move |this, _field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Submit => this.commit_number(&submit_key, cx),
                TextFieldEvent::Changed => this.clear_number_error(&submit_key, cx),
                TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
            },
        );
        let focus = field.read(cx).focus_handle(cx);
        let blur_key = key.clone();
        let left = cx.on_blur(&focus, window, move |this, _window, cx| {
            this.commit_number(&blur_key, cx);
        });
        RowControl::Number {
            field,
            error: None,
            _subscriptions: [changed, left],
        }
    }

    /// A free-text field — an address or a token — committed on submit and
    /// on blur, exactly like the number field but with no parsing.
    fn text_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let value = settings.value(setting).to_string();
        let placeholder = match setting.kind {
            Kind::Url => "https://…",
            _ => "",
        };
        let field = cx.new(|field_cx| {
            let mut field = TextField::new(
                id("setting", &key),
                setting.label.clone(),
                placeholder,
                theme,
                field_cx,
            );
            field.set_text(&value, field_cx);
            field
        });
        let submit_key = key.clone();
        let changed = cx.subscribe_in(
            &field,
            window,
            move |this, _field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Submit => this.commit_text(&submit_key, cx),
                TextFieldEvent::Changed => this.clear_text_error(&submit_key, cx),
                TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
            },
        );
        let focus = field.read(cx).focus_handle(cx);
        let blur_key = key.clone();
        let left = cx.on_blur(&focus, window, move |this, _window, cx| {
            this.commit_text(&blur_key, cx);
        });
        RowControl::Text {
            field,
            error: None,
            _subscriptions: [changed, left],
        }
    }

    /// The custom-theme JSON editor; it retires a parse error as soon as the
    /// text changes again.
    fn json_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let stored = settings.value(setting).to_string();
        let area = cx.new(|area_cx| {
            let mut area = TextArea::new(
                id("setting", &key),
                setting.label.clone(),
                "{ \"base\": \"nord\", \"background\": \"#101820\" }",
                theme,
                area_cx,
            )
            .with_monospace(true)
            .with_rows(6);
            area.set_text(&stored, area_cx);
            area
        });
        let subscription = cx.subscribe_in(
            &area,
            window,
            |this, _area, event: &TextAreaEvent, _window, cx| {
                if *event == TextAreaEvent::Changed && this.theme_error.take().is_some() {
                    cx.notify();
                }
            },
        );
        RowControl::Json {
            area,
            _subscription: subscription,
        }
    }

    /// A colour swatch that writes each choice straight through.
    fn colour_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let stored = settings.value(setting).to_string();
        let terminal = nsn_term::TerminalTheme::default();
        let field = cx.new(|field_cx| {
            let mut field = ColourField::new(
                id("setting", &key),
                setting.label.clone(),
                &terminal,
                true,
                theme,
                field_cx,
            );
            field.set_value((!stored.is_empty()).then_some(stored.as_str()), field_cx);
            field
        });
        let subscription = cx.subscribe_in(
            &field,
            window,
            move |this, field, _event: &ColourEvent, _window, cx| {
                let value = field.read(cx).value().unwrap_or_default().to_owned();
                this.write(&key, &Value::Text(value), cx);
            },
        );
        RowControl::Colour {
            field,
            _subscription: subscription,
        }
    }

    /// A path field with a "Choose…" button beside it.
    fn path_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let value = settings.value(setting).to_string();
        let field = cx.new(|field_cx| {
            let mut field = TextField::new(
                id("setting", &key),
                setting.label.clone(),
                "",
                theme,
                field_cx,
            );
            field.set_text(&value, field_cx);
            field
        });
        let submit_key = key.clone();
        let changed = cx.subscribe_in(
            &field,
            window,
            move |this, _field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Submit => this.commit_path(&submit_key, cx),
                TextFieldEvent::Changed
                | TextFieldEvent::SubmitBackward
                | TextFieldEvent::Cancelled => {}
            },
        );
        let focus = field.read(cx).focus_handle(cx);
        let blur_key = key.clone();
        let left = cx.on_blur(&focus, window, move |this, _window, cx| {
            this.commit_path(&blur_key, cx);
        });
        RowControl::Path {
            field,
            _subscriptions: [changed, left],
        }
    }

    /// The strip patterns' editor: one pattern per line, committed on blur.
    fn patterns_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let stored = settings.value(setting).to_string();
        let area = cx.new(|area_cx| {
            let mut area = TextArea::new(
                id("setting", &key),
                setting.label.clone(),
                if setting.kind == Kind::Lines {
                    "10.0.0.1"
                } else {
                    "\\.net\\.example\\.com$"
                },
                theme,
                area_cx,
            )
            .with_monospace(true)
            .with_rows(4);
            area.set_text(&stored, area_cx);
            area
        });
        let changed = cx.subscribe_in(
            &area,
            window,
            |_this, _area, event: &TextAreaEvent, _window, cx| {
                if *event == TextAreaEvent::Changed {
                    cx.notify();
                }
            },
        );
        let focus = area.read(cx).focus_handle(cx);
        let blur_key = key;
        let left = cx.on_blur(&focus, window, move |this, _window, cx| {
            this.commit_patterns(&blur_key, cx);
        });
        RowControl::Patterns {
            area,
            _subscriptions: [changed, left],
        }
    }

    fn commit_patterns(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(RowControl::Patterns { area, .. }) = self.controls.get(key) else {
            return;
        };
        let typed = area.read(cx).text().to_owned();
        let settings = self.model.read(cx).settings();
        let Some(setting) = settings.registry().get(key).cloned() else {
            return;
        };
        let Ok(value) = setting.parse(&typed) else {
            return;
        };
        if value != settings.value(&setting) {
            self.write(key, &value, cx);
        }
    }

    /// The first strip pattern that is not a valid regular expression, as a
    /// sentence for its row, or none when every line is.
    fn pattern_problem(&self, key: &str, cx: &Context<Self>) -> Option<String> {
        let Some(RowControl::Patterns { area, .. }) = self.controls.get(key) else {
            return None;
        };
        area.read(cx)
            .text()
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty())
            .find_map(|(index, line)| {
                nsn_term::hostname::check_pattern(line.trim())
                    .err()
                    .map(|problem| format!("Line {}: {}", index + 1, problem.message))
            })
    }

    /// The live test of the strip patterns: a hostname to type, and what the
    /// patterns make of it. It tests the patterns as typed, before they are
    /// stored, and ignores the enable switch.
    pub(super) fn hostname_test_field(&self, cx: &Context<Self>) -> Field {
        let patterns: Vec<String> = match self.controls.get(keys::HOSTNAME_PATTERNS) {
            Some(RowControl::Patterns { area, .. }) => {
                area.read(cx).text().lines().map(str::to_owned).collect()
            }
            _ => Vec::new(),
        };
        let sample = self.hostname_sample.read(cx).text().trim().to_owned();
        let shown = nsn_term::hostname::HostnameStrip::new(&patterns).apply(&sample);
        Field::new("Live test", self.hostname_sample.clone()).help(format!("Shown as {shown}"))
    }

    fn choice_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let options = choice_options(setting, settings, cx);
        let selected = settings.value(setting).to_string();
        let label = setting.label.clone();
        let picker = cx.new(|picker_cx| {
            Picker::new(
                id("setting", &key),
                label,
                options,
                &selected,
                theme,
                picker_cx,
            )
        });
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, picker, _event: &PickerEvent, _window, cx| {
                let value = picker.read(cx).selected().to_owned();
                this.write(&key, &Value::Text(value), cx);
                if key == keys::APP_SKIN {
                    // The layout resolves once at start-up; say so here, or
                    // the change looks like a dead control.
                    this.note = Some(SharedString::new_static(
                        "The new window layout applies the next time the app starts.",
                    ));
                    cx.notify();
                }
            },
        );
        RowControl::Choice {
            picker,
            _subscription: subscription,
        }
    }

    /// A percentage slider, one step of `step` per notch, written on every
    /// move; the switch beside it (see [`Self::match_field`]) stores `auto`.
    fn percent_control(
        &self,
        setting: &Setting,
        settings: &Settings,
        (min, max, step): (i64, i64, i64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RowControl {
        let theme = self.theme;
        let key = setting.key.clone();
        let notches = u64::try_from((max - min) / step).unwrap_or(0);
        let shown = percent_notch(setting, settings, self.theme.material.root);
        let slider = cx.new(|slider_cx| {
            let mut slider = Slider::new(
                id("setting", &key),
                setting.label.clone(),
                notches,
                1,
                2,
                theme,
                slider_cx,
            );
            slider.show_position(shown, slider_cx);
            slider
        });
        let subscription = cx.subscribe_in(
            &slider,
            window,
            move |this, _slider, event: &SliderEvent, _window, cx| {
                let SliderEvent::Changed(notch) = *event;
                let percent = min + i64::try_from(notch).unwrap_or(0) * step;
                this.write(&key, &Value::Int(percent), cx);
            },
        );
        RowControl::Percent {
            slider,
            auto: cx.focus_handle().tab_stop(true),
            _subscription: subscription,
        }
    }

    /// The **Match desktop** row above a percentage slider: on while the
    /// setting is `auto`; switching it off keeps the slider's percentage.
    pub(super) fn match_field(&self, setting: &Setting, cx: &Context<Self>) -> Option<Field> {
        let Some(RowControl::Percent { slider, auto, .. }) = self.controls.get(&setting.key) else {
            return None;
        };
        let Kind::Percent { min, step, .. } = setting.kind else {
            return None;
        };
        let settings = self.model.read(cx).settings();
        let on = matches!(settings.value(setting), Value::Text(_));
        let (model, slider, key) = (self.model.clone(), slider.clone(), setting.key.clone());
        let label = SharedString::new_static("Match desktop");
        Some(Field::new(
            label.clone(),
            Control::Toggle(
                Checkbox::new(
                    id("setting-auto", &key),
                    label,
                    on,
                    auto,
                    move |_window, cx| {
                        let value = if on {
                            let notch = i64::try_from(slider.read(cx).position()).unwrap_or(0);
                            Value::Int(min + notch * step)
                        } else {
                            Value::Text("auto".to_owned())
                        };
                        let refused = model
                            .update(cx, |model, model_cx| model.set(&key, &value, model_cx))
                            .err();
                        if let Some(reason) = refused {
                            nsn_log::warn!(setting = %key, reason = %reason, "a setting was refused");
                        }
                    },
                )
                .disabled(Self::material_off(settings)),
            ),
        ))
    }

    /// Whether the Translucent Panels switch exists on this skin and is off:
    /// the window has no material for a percentage to apply to.
    fn material_off(settings: &Settings) -> bool {
        settings.registry().get(keys::TRANSLUCENT_PANELS).is_some()
            && !settings.translucent_panels()
    }

    /// Store `value` for `key`; a refusal is logged, as the controls only
    /// offer values their declarations accept.
    pub(super) fn write(&mut self, key: &str, value: &Value, cx: &mut Context<Self>) {
        let refused = self
            .model
            .update(cx, |model, model_cx| model.set(key, value, model_cx))
            .err();
        if let Some(reason) = refused {
            nsn_log::warn!(setting = %key, reason = %reason, "a setting was refused");
        }
    }

    pub(super) fn reset(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        self.model
            .update(cx, |model, model_cx| model.reset(keys, model_cx));
    }

    fn commit_number(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(RowControl::Number { field, .. }) = self.controls.get(key) else {
            return;
        };
        let typed = field.read(cx).text().trim().to_owned();
        let settings = self.model.read(cx).settings();
        let Some(setting) = settings.registry().get(key).cloned() else {
            return;
        };
        if typed == settings.value(&setting).to_string() {
            return;
        }
        let outcome = setting.parse(&typed);
        match outcome {
            Ok(value) => {
                self.write(key, &value, cx);
                self.set_number_error(key, None, cx);
            }
            Err(reason) => self.set_number_error(key, Some(reason), cx),
        }
    }

    fn commit_path(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(RowControl::Path { field, .. }) = self.controls.get(key) else {
            return;
        };
        let typed = field.read(cx).text().trim().to_owned();
        let settings = self.model.read(cx).settings();
        let Some(setting) = settings.registry().get(key).cloned() else {
            return;
        };
        if typed == settings.value(&setting).to_string() {
            return;
        }
        self.write(key, &Value::Text(typed), cx);
    }

    /// Ask for the directory `key` points at, and write what was chosen.
    fn choose_directory(key: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the directory for session logs".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let chosen = path.to_string_lossy().into_owned();
                if let Some(RowControl::Path { field, .. }) = this.controls.get(&key) {
                    let field = field.clone();
                    field.update(cx, |field, field_cx| field.set_text(&chosen, field_cx));
                }
                this.write(&key, &Value::Text(chosen), cx);
            });
        })
        .detach();
    }

    fn clear_number_error(&mut self, key: &str, cx: &mut Context<Self>) {
        if matches!(
            self.controls.get(key),
            Some(RowControl::Number { error: Some(_), .. })
        ) {
            self.set_number_error(key, None, cx);
        }
    }

    fn set_number_error(&mut self, key: &str, reason: Option<String>, cx: &mut Context<Self>) {
        if let Some(RowControl::Number { field, error, .. }) = self.controls.get_mut(key) {
            let invalid = reason.is_some();
            *error = reason;
            field.update(cx, |field, field_cx| field.set_invalid(invalid, field_cx));
            cx.notify();
        }
    }

    fn commit_text(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(RowControl::Text { field, .. }) = self.controls.get(key) else {
            return;
        };
        let typed = field.read(cx).text().trim().to_owned();
        let settings = self.model.read(cx).settings();
        let Some(setting) = settings.registry().get(key).cloned() else {
            return;
        };
        if typed == settings.value(&setting).to_string() {
            return;
        }
        match setting.parse(&typed) {
            Ok(value) => {
                self.write(key, &value, cx);
                self.set_text_error(key, None, cx);
            }
            Err(reason) => self.set_text_error(key, Some(reason), cx),
        }
    }

    fn clear_text_error(&mut self, key: &str, cx: &mut Context<Self>) {
        if matches!(
            self.controls.get(key),
            Some(RowControl::Text { error: Some(_), .. })
        ) {
            self.set_text_error(key, None, cx);
        }
    }

    fn set_text_error(&mut self, key: &str, reason: Option<String>, cx: &mut Context<Self>) {
        if let Some(RowControl::Text { field, error, .. }) = self.controls.get_mut(key) {
            let invalid = reason.is_some();
            *error = reason;
            field.update(cx, |field, field_cx| field.set_invalid(invalid, field_cx));
            cx.notify();
        }
    }

    /// Bring every control to the model's values: a change made elsewhere
    /// (another window, a reset) shows here. A field being typed in keeps
    /// its text.
    pub(super) fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.model.read(cx).settings().clone();
        let mut rebuild = Vec::new();
        for setting in settings.registry().all() {
            let value = settings.value(setting).to_string();
            match self.controls.get(&setting.key) {
                Some(RowControl::Number { field, .. }) => {
                    let focused = field.read(cx).focus_handle(cx).is_focused(window);
                    if !focused && field.read(cx).text() != value {
                        field.update(cx, |field, field_cx| field.set_text(&value, field_cx));
                    }
                }
                Some(RowControl::Text { field, .. }) => {
                    let focused = field.read(cx).focus_handle(cx).is_focused(window);
                    if !focused && field.read(cx).text() != value {
                        field.update(cx, |field, field_cx| field.set_text(&value, field_cx));
                    }
                }
                Some(RowControl::Choice { picker, .. }) => {
                    let options = choice_options(setting, &settings, cx);
                    if picker.read(cx).options() == options.as_slice() {
                        picker.update(cx, |picker, picker_cx| {
                            picker.set_selected(&value, picker_cx);
                        });
                    } else {
                        rebuild.push(setting.clone());
                    }
                }
                Some(RowControl::Json { area, .. }) => {
                    let focused = area.read(cx).focus_handle(cx).is_focused(window);
                    if !focused && area.read(cx).text() != value {
                        area.update(cx, |area, area_cx| area.set_text(&value, area_cx));
                    }
                }
                Some(RowControl::Patterns { area, .. }) => {
                    let focused = area.read(cx).focus_handle(cx).is_focused(window);
                    if !focused && area.read(cx).text() != value {
                        area.update(cx, |area, area_cx| area.set_text(&value, area_cx));
                    }
                }
                Some(RowControl::Colour { field, .. }) => {
                    let shown = (!value.is_empty()).then_some(value.as_str());
                    if field.read(cx).value() != shown {
                        field.update(cx, |field, field_cx| field.set_value(shown, field_cx));
                    }
                }
                Some(RowControl::Path { field, .. }) => {
                    let focused = field.read(cx).focus_handle(cx).is_focused(window);
                    if !focused && field.read(cx).text() != value {
                        field.update(cx, |field, field_cx| field.set_text(&value, field_cx));
                    }
                }
                Some(RowControl::Percent { slider, .. }) => {
                    let notch = percent_notch(setting, &settings, self.theme.material.root);
                    slider.update(cx, |slider, slider_cx| {
                        slider.show_position(notch, slider_cx);
                    });
                }
                Some(RowControl::Toggle(_) | RowControl::Chord(_) | RowControl::Managed) | None => {
                }
            }
        }
        for setting in rebuild {
            let control = self.choice_control(&setting, &settings, window, cx);
            self.controls.insert(setting.key.clone(), control);
        }
    }

    /// The row of `setting`: its control, its help, the reason its last
    /// value was refused and, when it differs from its default, a reset.
    pub(super) fn setting_field(&mut self, setting: &Setting, cx: &mut Context<Self>) -> Field {
        let theme = self.theme;
        let settings = self.model.read(cx).settings();
        let changed = settings.is_changed(setting);
        let value = settings.value(setting);
        let label = setting.label.clone();
        let key = setting.key.clone();
        let mut field = match (self.controls.get(&key), setting.kind) {
            (Some(RowControl::Toggle(focus)), _) => {
                let on = value == Value::Bool(true);
                let model = self.model.clone();
                let toggle_key = key.clone();
                Field::new(
                    label.clone(),
                    Control::Toggle(Checkbox::new(
                        id("setting", &key),
                        label.clone(),
                        on,
                        focus,
                        move |_window, cx| {
                            let refused = model
                                .update(cx, |model, model_cx| {
                                    model.set(&toggle_key, &Value::Bool(!on), model_cx)
                                })
                                .err();
                            if let Some(reason) = refused {
                                nsn_log::warn!(setting = %toggle_key, reason = %reason, "a setting was refused");
                            }
                        },
                    )),
                )
            }
            (
                Some(
                    RowControl::Number { field, error, .. } | RowControl::Text { field, error, .. },
                ),
                _,
            ) => Field::new(label.clone(), field.clone()).error(error.clone()),
            (Some(RowControl::Choice { picker, .. }), _) => {
                Field::new(label.clone(), picker.clone())
            }
            (Some(RowControl::Percent { slider, .. }), _) => {
                let slider = slider.clone();
                let off = Self::material_off(self.model.read(cx).settings());
                slider.update(cx, |slider, slider_cx| slider.set_disabled(off, slider_cx));
                Field::new(label.clone(), Control::View(slider.into()))
            }
            (Some(RowControl::Colour { field, .. }), _) => Field::new(label.clone(), field.clone()),
            (Some(RowControl::Patterns { area, .. }), _) => {
                let note = (setting.kind == Kind::StripPatterns)
                    .then(|| self.pattern_problem(&key, cx))
                    .flatten();
                Field::new(label.clone(), area.clone()).error(note)
            }
            (Some(RowControl::Path { field, .. }), _) => {
                let choose_key = SharedString::from(key.as_ref());
                Field::new(label.clone(), field.clone()).accessory(
                    Button::new(id("settings-choose", &key), "Choose…", theme).on_click(
                        cx.listener(move |_this, _event, window, cx| {
                            Self::choose_directory(choose_key.clone(), window, cx);
                        }),
                    ),
                )
            }
            (Some(RowControl::Json { area, .. }), _) => Field::new(label.clone(), area.clone())
                .error(self.theme_error.clone())
                .accessory(
                    Button::new("settings-import-theme", "Import", theme)
                        .on_click(cx.listener(|this, _event, _window, cx| this.import_theme(cx))),
                ),
            (Some(RowControl::Chord(focus)), Kind::Chord(action)) => {
                let focus = focus.clone();
                self.chord_field(action, &value, &focus, cx)
            }
            _ => Field::row(label.clone()),
        };
        if !setting.help.is_empty() {
            field = field.help(setting.help.clone());
        }
        if changed {
            let reset_key = key.to_string();
            field = field.accessory(
                Button::icon(
                    id("settings-reset", &key),
                    IconName::Reset,
                    format!("Reset {label} to default"),
                    theme,
                )
                .variant(ButtonVariant::Quiet)
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.reset(vec![reset_key.clone()], cx);
                })),
            );
        }
        field
    }

    /// The groups of `section`'s declarations, in the registry's order.
    pub(super) fn registry_groups(
        &mut self,
        section: Section,
        mut form: Form,
        cx: &mut Context<Self>,
    ) -> Form {
        let registry = Rc::clone(self.model.read(cx).settings().registry());
        let mut groups: Vec<(&'static str, Vec<Setting>)> = Vec::new();
        for setting in registry.section(section) {
            match groups.last_mut() {
                Some((group, members)) if *group == setting.group => members.push(setting.clone()),
                _ => groups.push((setting.group, vec![setting.clone()])),
            }
        }
        for (group, members) in groups {
            let mut rows = Form::new();
            for setting in &members {
                if let Some(auto) = self.match_field(setting, cx) {
                    rows = rows.field(auto);
                }
                rows = rows.field(self.setting_field(setting, cx));
            }
            if group == crate::settings::HOSTNAME_GROUP {
                rows = rows.field(self.hostname_test_field(cx));
            }
            if group == crate::settings::PATTERNS_GROUP {
                rows = self.custom_pattern_rows(rows, cx);
            }
            if group == crate::settings::ALLOWLIST_GROUP {
                rows = self.sanitizer_test_rows(rows, cx);
            }
            form = form.section(Some(group), rows);
        }
        form
    }

    /// The last row of a section with settings: return them all to their
    /// defaults, after a confirmation.
    pub(super) fn reset_section_row(
        &self,
        section: Section,
        form: Form,
        cx: &mut Context<Self>,
    ) -> Form {
        let settings = self.model.read(cx).settings();
        let mut declared = settings.registry().section(section).peekable();
        if declared.peek().is_none() {
            return form;
        }
        let changed = settings
            .registry()
            .section(section)
            .any(|setting| settings.is_changed(setting));
        form.section(
            None::<SharedString>,
            Form::new().field(
                Field::row("Reset section")
                    .help(format!(
                        "Return every {} setting to its default.",
                        section.label()
                    ))
                    .accessory(
                        Button::new(
                            id("settings-reset-section", section.id()),
                            "Reset…",
                            self.theme,
                        )
                        .enabled(changed)
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.confirm_reset_section(section, window, cx);
                            },
                        )),
                    ),
            ),
        )
    }

    fn confirm_reset_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() {
            return;
        }
        let consequence = format!(
            "Every {} setting goes back to its default. Other sections stay as they are.",
            section.label()
        );
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "settings-reset-section",
                format!("Reset {} settings?", section.label()),
                "Cancel",
                "Reset",
                move |_window, _cx| Form::new().text(consequence.clone()),
                self.theme,
                modal_cx,
            )
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    let keys = this
                        .model
                        .read(cx)
                        .settings()
                        .registry()
                        .section(section)
                        .map(|setting| setting.key.to_string())
                        .collect();
                    this.reset(keys, cx);
                    this.note = Some(SharedString::from(format!(
                        "{} settings reset to their defaults",
                        section.label()
                    )));
                }
                if matches!(
                    event,
                    ModalEvent::Dismissed | ModalEvent::Closed | ModalEvent::Confirmed
                ) {
                    this.dialog_finished(window, cx);
                }
            },
        );
        let opener = self.root_focus.clone();
        modal.update(cx, |modal, modal_cx| modal.open(&opener, window, modal_cx));
        self.dialog = Some(HostedDialog {
            kind: Hosted::Alert(modal),
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The Keyboard section's hint on how to record a shortcut.
    pub(super) const fn keyboard_hint(&self) -> &'static str {
        match self.skin {
            Skin::MacOs => {
                "Click a shortcut and press the new keys, holding Command, Option or Control. \
                 Backspace removes the shortcut and Esc keeps it."
            }
            Skin::Windows11 | Skin::Gnome => {
                "Select a shortcut and press the new keys, holding Ctrl or Alt. Backspace \
                 removes the shortcut and Esc keeps it."
            }
        }
    }

    fn chord_field(
        &self,
        action: ChromeAction,
        value: &Value,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> Field {
        let recording = self.recording == Some(action);
        let shown = self
            .model
            .read(cx)
            .settings()
            .shortcuts()
            .chord(action, self.skin);
        let caption: SharedString = if recording {
            SharedString::new_static("Press keys…")
        } else {
            shown.map_or_else(
                || SharedString::new_static("None"),
                |chord| chord.display.into(),
            )
        };
        let note = self
            .chord_note
            .as_ref()
            .filter(|(noted, _)| *noted == action)
            .map(|(_, note)| note.clone());
        let label = action.menu_label();
        let name = if value.as_text().is_empty() && !recording {
            format!("{label}: no shortcut")
        } else {
            format!("{label}: {caption}")
        };
        Field::row(label.clone()).error(note).accessory(
            Button::labelled(
                SharedString::from(format!(
                    "settings-chord-{}",
                    action.id().unwrap_or_default()
                )),
                caption,
                name,
                self.theme,
            )
            .toggled(recording)
            .focus(focus)
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.start_recording(action, window, cx);
            })),
        )
    }

    /// Wait for the next chord for `action`.
    pub fn start_recording(
        &mut self,
        action: ChromeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording = Some(action);
        self.chord_note = None;
        let key = self
            .model
            .read(cx)
            .settings()
            .registry()
            .chord(action)
            .map(|setting| setting.key.clone());
        if let Some(RowControl::Chord(focus)) = key.and_then(|key| self.controls.get(&key)) {
            let focus = focus.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// The action whose shortcut is being recorded.
    #[must_use]
    pub const fn recording(&self) -> Option<ChromeAction> {
        self.recording
    }

    /// The warning shown for an action's refused shortcut.
    #[must_use]
    pub fn chord_note(&self, action: ChromeAction) -> Option<&str> {
        self.chord_note
            .as_ref()
            .filter(|(noted, _)| *noted == action)
            .map(|(_, note)| note.as_str())
    }

    /// Every keystroke reaches the recorder first while it records, so the
    /// chord it records never runs the command it is bound to.
    pub(super) fn watch_keystrokes(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let this = cx.weak_entity();
        let own = window.window_handle().window_id();
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != own {
                return;
            }
            let consumed = this
                .update(cx, |this, cx| this.record(&event.keystroke, cx))
                .unwrap_or(false);
            if consumed {
                cx.stop_propagation();
            }
        })
    }

    /// Take `keystroke` as the recorded chord. Returns whether it was the
    /// recorder's.
    fn record(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(action) = self.recording else {
            return false;
        };
        if keystroke.is_modifier_key() {
            return true;
        }
        let modifiers = keystroke.modifiers;
        let bare = !(modifiers.control || modifiers.alt || modifiers.platform || modifiers.shift);
        let settings = self.model.read(cx).settings().clone();
        let Some(setting) = settings.registry().chord(action).cloned() else {
            self.recording = None;
            return true;
        };
        if bare && keystroke.key == "escape" {
            self.recording = None;
            cx.notify();
            return true;
        }
        if bare && matches!(keystroke.key.as_str(), "backspace" | "delete") {
            self.recording = None;
            self.write(&setting.key, &Value::Text(String::new()), cx);
            return true;
        }
        let Some(chord) = recorded_chord(action, keystroke, self.skin) else {
            self.chord_note = Some((
                action,
                match self.skin {
                    Skin::MacOs => "Hold Command, Option or Control with the key.",
                    Skin::Windows11 | Skin::Gnome => "Hold Ctrl or Alt with the key.",
                }
                .to_owned(),
            ));
            cx.notify();
            return true;
        };
        self.recording = None;
        let shortcuts = settings.shortcuts();
        if let Some(other) = shortcuts.conflict(action, &chord, self.skin, &self.actions) {
            self.chord_note = Some((
                action,
                format!(
                    "{} is already {}. Choose another shortcut, or change {} first.",
                    chord.display,
                    other.menu_label(),
                    other.menu_label()
                ),
            ));
        } else {
            self.chord_note = None;
            self.write(&setting.key, &Value::Text(chord.gpui.to_owned()), cx);
        }
        cx.notify();
        true
    }

    /// Check the custom theme's JSON and keep it, and use it for every tab
    /// that names no theme of its own.
    fn import_theme(&mut self, cx: &mut Context<Self>) {
        let Some(RowControl::Json { area, .. }) = self.controls.get(keys::CUSTOM_THEME) else {
            return;
        };
        let json = area.read(cx).text().trim().to_owned();
        match CustomTheme::parse(&json) {
            Ok(custom) => {
                self.theme_error = None;
                self.write(keys::CUSTOM_THEME, &Value::Text(json), cx);
                self.write(
                    keys::TERMINAL_THEME,
                    &Value::Text(CustomTheme::ID.to_owned()),
                    cx,
                );
                self.note = Some(SharedString::from(format!(
                    "Imported the terminal theme {}",
                    custom.name()
                )));
            }
            Err(error) => self.theme_error = Some(error.to_string()),
        }
        cx.notify();
    }

    /// The preview of the terminal colours in use.
    pub(super) fn appearance_extras(
        &self,
        form: Form,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Form {
        let settings = self.model.read(cx).settings();
        let theme = settings
            .terminal_theme()
            .unwrap_or_else(|| crate::views::default_terminal_theme(&self.theme));
        form.section(
            Some("Preview"),
            Form::new().code(None::<SharedString>, theme_preview(&theme)),
        )
    }
}

/// The options of a picker setting, in the order they are offered.
/// Where the slider of a percentage setting stands: the stored percent, or
/// under `auto` the window's own opacity (`root` alpha) rounded to the step.
fn percent_notch(setting: &Setting, settings: &Settings, root: u8) -> u64 {
    let Kind::Percent { min, max, step } = setting.kind else {
        return 0;
    };
    let percent = match settings.value(setting) {
        Value::Int(percent) => percent,
        _ => (i64::from(root) * 100 + 127) / 255,
    };
    let notch = ((percent - min) + step / 2).div_euclid(step);
    u64::try_from(notch.clamp(0, (max - min) / step)).unwrap_or(0)
}

fn choice_options(setting: &Setting, settings: &Settings, cx: &gpui::App) -> Vec<PickerOption> {
    match setting.kind {
        Kind::Choice(choices) => choices
            .iter()
            .map(|choice| PickerOption::new(choice.value, choice.label))
            .collect(),
        Kind::FontFamily => {
            font_family_options(cx, &settings.value(setting).to_string(), "System default")
        }
        Kind::UiFont => ui_font_options(cx, &settings.value(setting).to_string(), "Look's own"),
        Kind::TerminalTheme => {
            let mut options = vec![PickerOption::new("", "Match the application")];
            options.extend(
                TerminalTheme::builtins()
                    .into_iter()
                    .map(|theme| PickerOption::new(theme.id, theme.name)),
            );
            if let Some(custom) = settings.custom_theme() {
                options.push(PickerOption::new(
                    CustomTheme::ID,
                    format!("{} (imported)", custom.name()),
                ));
            }
            options
        }
        Kind::Bool
        | Kind::Int { .. }
        | Kind::Text
        | Kind::Url
        | Kind::ThemeJson
        | Kind::Chord(_)
        | Kind::Colour
        | Kind::Percent { .. }
        | Kind::StripPatterns
        | Kind::Lines
        | Kind::CustomPatterns
        | Kind::Path => Vec::new(),
    }
}

/// A prompt and the sixteen colours by name, each in its colour, on the
/// theme's background.
fn theme_preview(theme: &TerminalTheme) -> Code {
    const NAMES: [&str; 8] = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];
    let foreground = rgb(theme.foreground);
    let prompt = vec![
        (
            SharedString::new_static("admin@core-sw1"),
            rgb(theme.palette[2]),
        ),
        (SharedString::new_static(":"), foreground),
        (SharedString::new_static("~"), rgb(theme.palette[4])),
        (SharedString::new_static("$ show version"), foreground),
    ];
    let row = |offset: usize| {
        NAMES
            .iter()
            .enumerate()
            .map(|(index, name)| {
                (
                    SharedString::from(format!("{name} ")),
                    rgb(theme.palette[offset + index]),
                )
            })
            .collect::<Vec<_>>()
    };
    Code::new(
        "settings-theme-preview",
        format!("Preview of {}", theme.name),
        format!("{}: a prompt and the sixteen terminal colours", theme.name),
    )
    .colors(rgb(theme.background), foreground)
    .lines(vec![prompt, row(0), row(8)])
}
