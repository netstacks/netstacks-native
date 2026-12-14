//! Settings > AI Data Security (`docs/12` M3-T4): what is removed from text
//! before it leaves the computer. The mandatory rules are listed and cannot
//! be turned off; the optional rules, the allowlist and the custom patterns
//! are settings the backend reads when it sanitizes a request; a live test
//! runs a sample through exactly those.

use gpui::{AppContext, Context, Entity, SharedString, Subscription, Window};
use nsn_backend::{
    CustomPatternDraft, SANITIZE_ALLOWLIST, SANITIZE_CUSTOM, SANITIZE_HOSTNAMES, SANITIZE_IPV4,
    SANITIZE_IPV6, SANITIZE_MAC, SANITIZE_USERNAMES, SanitizerTrial, encode_custom_patterns,
    parse_custom_patterns,
};

use super::SettingsWindow;
use crate::settings::Value;
use crate::widgets::{
    Button, ButtonVariant, Control, Field, Form, TextArea, TextAreaEvent, TextField, TextFieldEvent,
};

/// The sample the live test starts from: one of each thing the rules look for.
const SAMPLE: &str = "hostname edge-sw1.lab.example.net\nusername admin privilege 15 secret 9 $9$abc\ninterface Vlan10\n ip address 10.20.30.40 255.255.255.0\n mac 00:1b:21:3a:4f:5c via 2001:db8::1";

/// The fields of the page that are not settings rows.
pub(super) struct SecurityState {
    name: Entity<TextField>,
    regex: Entity<TextField>,
    replacement: Entity<TextField>,
    sample: Entity<TextArea>,
    error: Option<String>,
}

impl SettingsWindow {
    /// The fields of Data security, with their subscriptions.
    pub(super) fn security_state(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (SecurityState, Vec<Subscription>) {
        let theme = self.theme;
        let field = |id: &'static str,
                     label: &'static str,
                     placeholder: &'static str,
                     cx: &mut Context<Self>| {
            cx.new(|field_cx| TextField::new(id, label, placeholder, theme, field_cx))
        };
        let name = field("ai-pattern-name", "Pattern name", "Ticket numbers", cx);
        let regex = field("ai-pattern-regex", "Regular expression", "TKT-[0-9]{6}", cx);
        let replacement = field("ai-pattern-replacement", "Replacement", "[TICKET]", cx);
        let sample = cx.new(|area_cx| {
            let mut area = TextArea::new(
                "ai-sanitizer-sample",
                "Sample text",
                "Paste text to see what is sent",
                theme,
                area_cx,
            )
            .with_monospace(true)
            .with_rows(5);
            area.set_text(SAMPLE, area_cx);
            area
        });
        let mut subscriptions = Vec::new();
        for entry in [&name, &regex, &replacement] {
            subscriptions.push(cx.subscribe_in(
                entry,
                window,
                |this, _field, event: &TextFieldEvent, _window, cx| match event {
                    TextFieldEvent::Submit => this.add_custom_pattern(cx),
                    TextFieldEvent::Changed => {
                        if let Some(state) = this.ai.as_mut() {
                            state.security.error = None;
                        }
                        cx.notify();
                    }
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &sample,
            window,
            |_this, _area, event: &TextAreaEvent, _window, cx| {
                if *event == TextAreaEvent::Changed {
                    cx.notify();
                }
            },
        ));
        (
            SecurityState {
                name,
                regex,
                replacement,
                sample,
                error: None,
            },
            subscriptions,
        )
    }

    fn setting_text(&self, key: &str, cx: &Context<Self>) -> String {
        let settings = self.model.read(cx).settings();
        settings
            .registry()
            .get(key)
            .map(|setting| settings.value(setting))
            .and_then(|value| match value {
                Value::Text(text) => Some(text),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn setting_on(&self, key: &str, cx: &Context<Self>) -> bool {
        let settings = self.model.read(cx).settings();
        settings
            .registry()
            .get(key)
            .is_some_and(|setting| settings.value(setting) == Value::Bool(true))
    }

    fn custom_patterns(&self, cx: &Context<Self>) -> Vec<CustomPatternDraft> {
        parse_custom_patterns(&self.setting_text(SANITIZE_CUSTOM, cx))
    }

    fn trial(
        &self,
        patterns: Vec<CustomPatternDraft>,
        sample: String,
        cx: &Context<Self>,
    ) -> SanitizerTrial {
        SanitizerTrial {
            ipv4: self.setting_on(SANITIZE_IPV4, cx),
            ipv6: self.setting_on(SANITIZE_IPV6, cx),
            mac: self.setting_on(SANITIZE_MAC, cx),
            hostnames: self.setting_on(SANITIZE_HOSTNAMES, cx),
            usernames: self.setting_on(SANITIZE_USERNAMES, cx),
            custom: patterns,
            allowlist: self
                .setting_text(SANITIZE_ALLOWLIST, cx)
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
            sample,
        }
    }

    /// The page's first section: the mandatory rules, which are not settings.
    pub(super) fn mandatory_rules_section(&self) -> Form {
        let Some(state) = &self.ai else {
            return Form::new();
        };
        let rules = state.source.mandatory_rules();
        let mut rows = Form::new().help(format!(
            "These rules always run, before anything is sent. They cannot be turned off, and the allowlist never applies to them. Rule set version {}.",
            rules.version
        ));
        for rule in &rules.rules {
            rows = rows.value(rule.name, rule.detail);
        }
        Form::new().section(Some("Always redacted"), rows)
    }

    /// The custom patterns under their heading row: each with its problem and
    /// Remove, then the add form.
    pub(super) fn custom_pattern_rows(&self, mut rows: Form, cx: &mut Context<Self>) -> Form {
        let Some(state) = &self.ai else {
            return rows;
        };
        let patterns = self.custom_patterns(cx);
        let trial = self.trial(patterns.clone(), String::new(), cx);
        let problems = state.source.try_sanitizer(&trial).problems;
        for (index, pattern) in patterns.iter().enumerate() {
            let problem = problems
                .iter()
                .find(|problem| problem.index == index)
                .map(|problem| problem.reason.clone());
            rows = rows.field(
                Field::row(pattern.name.clone())
                    .help(format!("{} becomes {}", pattern.regex, pattern.replacement))
                    .error(problem)
                    .accessory(
                        Button::new(
                            SharedString::from(format!("ai-pattern-remove-{index}")),
                            "Remove",
                            self.theme,
                        )
                        .variant(ButtonVariant::Danger)
                        .on_click(cx.listener(
                            move |this, _event, _window, cx| {
                                this.remove_custom_pattern(index, cx);
                            },
                        )),
                    ),
            );
        }
        let security = &state.security;
        rows.field(Field::new("Name", security.name.clone()))
            .field(Field::new("Regular expression", security.regex.clone()))
            .field(
                Field::new("Replacement", security.replacement.clone())
                    .error(security.error.clone())
                    .accessory(
                        Button::new("ai-pattern-add", "Add pattern", self.theme).on_click(
                            cx.listener(|this, _event, _window, cx| this.add_custom_pattern(cx)),
                        ),
                    ),
            )
    }

    /// The live test under the allowlist: a sample and what would be sent.
    pub(super) fn sanitizer_test_rows(&self, rows: Form, cx: &Context<Self>) -> Form {
        let Some(state) = &self.ai else {
            return rows;
        };
        let sample = state.security.sample.read(cx).text().to_owned();
        let outcome = state
            .source
            .try_sanitizer(&self.trial(self.custom_patterns(cx), sample, cx));
        let count = outcome.redactions;
        let summary = format!(
            "{count} replacement{} by the optional rules and custom patterns; the mandatory rules also run.",
            if count == 1 { "" } else { "s" }
        );
        rows.field(Field::new("Live test", state.security.sample.clone()))
            .field(Field::new("Sent as", Control::Mono(outcome.output.into())).help(summary))
    }

    fn add_custom_pattern(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &self.ai else {
            return;
        };
        let security = &state.security;
        let draft = CustomPatternDraft {
            name: security.name.read(cx).text().trim().to_owned(),
            regex: security.regex.read(cx).text().to_owned(),
            replacement: security.replacement.read(cx).text().to_owned(),
        };
        let (name, regex, replacement) = (
            security.name.clone(),
            security.regex.clone(),
            security.replacement.clone(),
        );
        let error = if draft.name.is_empty() || draft.regex.is_empty() {
            Some("Give the pattern a name and a regular expression.".to_owned())
        } else {
            let mut patterns = self.custom_patterns(cx);
            patterns.push(draft.clone());
            let index = patterns.len() - 1;
            let problem = state
                .source
                .try_sanitizer(&self.trial(patterns.clone(), String::new(), cx))
                .problems
                .into_iter()
                .find(|problem| problem.index == index);
            if let Some(problem) = problem {
                Some(problem.reason)
            } else {
                self.write(
                    SANITIZE_CUSTOM,
                    &Value::Text(encode_custom_patterns(&patterns)),
                    cx,
                );
                for field in [&name, &regex, &replacement] {
                    field.update(cx, TextField::clear);
                }
                None
            }
        };
        if let Some(state) = self.ai.as_mut() {
            state.security.error = error;
        }
        cx.notify();
    }

    fn remove_custom_pattern(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut patterns = self.custom_patterns(cx);
        if index < patterns.len() {
            patterns.remove(index);
            self.write(
                SANITIZE_CUSTOM,
                &Value::Text(encode_custom_patterns(&patterns)),
                cx,
            );
        }
        cx.notify();
    }

    /// The page's pattern problem, for tests.
    #[must_use]
    pub fn ai_pattern_error(&self) -> Option<String> {
        self.ai.as_ref()?.security.error.clone()
    }

    /// The fields that add a custom pattern, for tests: name, expression, replacement.
    #[must_use]
    pub fn ai_pattern_fields(&self) -> Option<[Entity<TextField>; 3]> {
        let security = &self.ai.as_ref()?.security;
        Some([
            security.name.clone(),
            security.regex.clone(),
            security.replacement.clone(),
        ])
    }

    /// Add the pattern typed into the fields, for tests.
    pub fn add_ai_pattern(&mut self, cx: &mut Context<Self>) {
        self.add_custom_pattern(cx);
    }

    /// The live test's sample field, for tests.
    #[must_use]
    pub fn ai_sample_field(&self) -> Option<Entity<TextArea>> {
        Some(self.ai.as_ref()?.security.sample.clone())
    }
}
