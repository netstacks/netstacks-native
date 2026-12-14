//! The AI Providers page (`docs/12` M3-T4): a section per provider with its
//! status, key, address, certificate policy, models and limits, and the token
//! usage under them.
//!
//! A key is typed into a masked field, travels to the runtime inside the
//! provider's draft and is cleared at once; the page never shows a saved key
//! again, only that one is saved. Every operation runs on the runtime through
//! the [`AiSource`]; the page keeps what the runtime last said.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, FocusHandle, PathPromptOptions, SharedString, Subscription, Window,
};
use nsn_backend::{
    AiProviderDraft, AiProviderInfo, AiProviderKind, HeaderChange, KeyChange, KeyState, Protection,
    ProviderUsage,
};
use nsn_core::{Secret, TokenUsage};

use super::{Hosted, HostedDialog, SettingsWindow, SettingsWindowEvent};
use crate::ai_source::{AiFailure, AiSource};
use crate::dialogs::VaultDialogKind;
use crate::sessions_source::FailureKind;
use crate::widgets::{
    Button, ButtonVariant, Checkbox, Control, Field, Form, Modal, ModalEvent, Picker, PickerEvent,
    PickerOption, TextArea, TextAreaEvent, TextField, TextFieldEvent, Tone,
};

/// What the last Test connection said about a provider.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Check {
    /// The model list is being fetched.
    Testing,
    /// The provider answered with this many models.
    Connected(usize),
    /// The provider or the transport refused.
    Failed {
        /// The short title the status pill shows.
        title: String,
        /// What happened and what to do.
        detail: String,
    },
}

/// The fields and the draft of one provider's section.
pub(super) struct ProviderForm {
    enabled: bool,
    enabled_focus: FocusHandle,
    verify: bool,
    verify_focus: FocusHandle,
    key: Entity<TextField>,
    address: Entity<TextField>,
    ca: Entity<TextArea>,
    max_tokens: Entity<TextField>,
    models: Vec<String>,
    default_model: Option<String>,
    default_picker: Entity<Picker>,
    add_model: Entity<TextField>,
    from_provider: Entity<Picker>,
    header_name: Entity<TextField>,
    header_value: Entity<TextField>,
    check: Option<Check>,
    fetched: Vec<String>,
    error: Option<String>,
    /// Edited and not yet saved: a reload does not overwrite it.
    touched: bool,
    _subscriptions: Vec<Subscription>,
}

/// The Providers and Data security pages' state.
pub(super) struct AiState {
    pub(super) source: Rc<dyn AiSource>,
    pub(super) providers: Vec<AiProviderInfo>,
    pub(super) forms: BTreeMap<AiProviderKind, ProviderForm>,
    pub(super) open: Option<AiProviderKind>,
    pub(super) usage: Vec<ProviderUsage>,
    pub(super) usage_note: Option<String>,
    pub(super) security: super::ai_security::SecurityState,
    _subscriptions: Vec<Subscription>,
}

/// The status pill's text and tone.
pub(super) fn status_of(info: &AiProviderInfo, check: Option<&Check>) -> (String, Tone) {
    match check {
        Some(Check::Testing) => ("Testing\u{2026}".to_owned(), Tone::Info),
        Some(Check::Connected(_)) => ("Connected".to_owned(), Tone::Success),
        Some(Check::Failed { title, .. }) => (title.clone(), Tone::Danger),
        None if info.configured() => ("Configured".to_owned(), Tone::Info),
        None => ("Not configured".to_owned(), Tone::Muted),
    }
}

/// One provider's token counts as a sentence.
pub(super) fn usage_text(usage: &TokenUsage) -> String {
    if usage.requests == 0 {
        return "No requests yet.".to_owned();
    }
    format!(
        "{} request{} \u{b7} {} sent \u{b7} {} received{}",
        usage.requests,
        if usage.requests == 1 { "" } else { "s" },
        usage.input,
        usage.output,
        if usage.estimated {
            " \u{b7} estimated"
        } else {
            ""
        }
    )
}

fn field_id(prefix: &str, kind: AiProviderKind) -> SharedString {
    SharedString::from(format!("ai-{prefix}-{}", kind.id()))
}

impl SettingsWindow {
    /// Build the AI pages' state, when the backend serves provider settings.
    pub(super) fn build_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.ai.clone() else {
            return;
        };
        let mut forms = BTreeMap::new();
        for kind in AiProviderKind::ALL {
            forms.insert(kind, self.provider_form(kind, window, cx));
        }
        let (security, subscriptions) = self.security_state(window, cx);
        self.ai = Some(AiState {
            source,
            providers: Vec::new(),
            forms,
            open: None,
            usage: Vec::new(),
            usage_note: None,
            security,
            _subscriptions: subscriptions,
        });
    }

    fn text_field(
        &self,
        id: SharedString,
        label: &'static str,
        placeholder: &'static str,
        masked: bool,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        let theme = self.theme;
        cx.new(|field_cx| {
            TextField::new(id, label, placeholder, theme, field_cx).with_masked(masked)
        })
    }

    // One provider's fields and their listeners are one build.
    #[allow(clippy::too_many_lines)]
    fn provider_form(
        &self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ProviderForm {
        let theme = self.theme;
        let key = self.text_field(field_id("key", kind), "API key", "", true, cx);
        let address = self.text_field(
            field_id("address", kind),
            "Address",
            kind.address_hint(),
            false,
            cx,
        );
        let max_tokens = self.text_field(field_id("max-tokens", kind), "Max tokens", "", false, cx);
        let add_model = self.text_field(
            field_id("add-model", kind),
            "Model name",
            "model-name",
            false,
            cx,
        );
        let header_name = self.text_field(
            field_id("header-name", kind),
            "Header name",
            "x-api-key",
            false,
            cx,
        );
        let header_value =
            self.text_field(field_id("header-value", kind), "Header value", "", true, cx);
        let ca = cx.new(|area_cx| {
            TextArea::new(
                field_id("ca", kind),
                "Custom CA certificate",
                "-----BEGIN CERTIFICATE-----",
                theme,
                area_cx,
            )
            .with_monospace(true)
            .with_rows(3)
        });
        let default_picker = cx.new(|picker_cx| {
            Picker::new(
                field_id("default-model", kind),
                "Default model",
                vec![PickerOption::new("", "First in the list")],
                "",
                theme,
                picker_cx,
            )
        });
        let from_provider = cx.new(|picker_cx| {
            Picker::new(
                field_id("from-provider", kind),
                "Add from the provider's list",
                vec![PickerOption::new("", "Add from the provider's list")],
                "",
                theme,
                picker_cx,
            )
        });
        let mut subscriptions = Vec::new();
        for field in [&address, &max_tokens, &key] {
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                move |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Changed => this.touch_provider(kind, cx),
                    TextFieldEvent::Submit => this.save_provider_form(kind, window, cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &add_model,
            window,
            move |this, _field, event: &TextFieldEvent, window, cx| {
                if *event == TextFieldEvent::Submit {
                    this.add_typed_model(kind, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &ca,
            window,
            move |this, _area, event: &TextAreaEvent, _window, cx| {
                if *event == TextAreaEvent::Changed {
                    this.touch_provider(kind, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &default_picker,
            window,
            move |this, picker, _event: &PickerEvent, _window, cx| {
                let chosen = picker.read(cx).selected().to_owned();
                if let Some(form) = this.ai.as_mut().and_then(|ai| ai.forms.get_mut(&kind)) {
                    form.default_model = (!chosen.is_empty()).then_some(chosen);
                    form.touched = true;
                }
                cx.notify();
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &from_provider,
            window,
            move |this, picker, _event: &PickerEvent, window, cx| {
                let chosen = picker.read(cx).selected().to_owned();
                if !chosen.is_empty() {
                    this.add_model(kind, &chosen, window, cx);
                }
            },
        ));
        ProviderForm {
            enabled: false,
            enabled_focus: cx.focus_handle().tab_stop(true),
            verify: true,
            verify_focus: cx.focus_handle().tab_stop(true),
            key,
            address,
            ca,
            max_tokens,
            models: Vec::new(),
            default_model: None,
            default_picker,
            add_model,
            from_provider,
            header_name,
            header_value,
            check: None,
            fetched: Vec::new(),
            error: None,
            touched: false,
            _subscriptions: subscriptions,
        }
    }

    fn touch_provider(&mut self, kind: AiProviderKind, cx: &mut Context<Self>) {
        if let Some(form) = self.ai.as_mut().and_then(|ai| ai.forms.get_mut(&kind)) {
            form.touched = true;
            form.error = None;
        }
        cx.notify();
    }

    /// Read the providers and the token counts again.
    pub(super) fn reload_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.ai else {
            return;
        };
        let (providers, usage) = (state.source.providers(), state.source.usage());
        cx.spawn_in(window, async move |this, cx| {
            let (providers, usage) = (providers.await, usage.await);
            let _ = this.update_in(cx, |this, window, cx| {
                match providers {
                    Ok(Ok(providers)) => this.apply_providers(providers, window, cx),
                    Ok(Err(failure)) => this.list_error = Some(failure.text()),
                    Err(_) => {}
                }
                if let (Some(state), Ok(Ok(usage))) = (this.ai.as_mut(), usage) {
                    state.usage = usage;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_providers(
        &mut self,
        providers: Vec<AiProviderInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.ai.as_mut() else {
            return;
        };
        let first_run = !providers.iter().any(AiProviderInfo::configured);
        for info in &providers {
            if let Some(form) = state.forms.get_mut(&info.kind)
                && !form.touched
            {
                form.enabled = info.enabled;
                form.verify = info.verify_tls;
                form.models.clone_from(&info.models);
                form.default_model.clone_from(&info.default_model);
                let (address, ca, tokens) = (
                    info.base_url.clone(),
                    info.ca_pem.clone(),
                    info.max_tokens.map(|tokens| tokens.to_string()),
                );
                form.address
                    .update(cx, |field, field_cx| field.set_text(&address, field_cx));
                form.ca
                    .update(cx, |area, area_cx| area.set_text(&ca, area_cx));
                form.max_tokens.update(cx, |field, field_cx| {
                    field.set_text(tokens.as_deref().unwrap_or(""), field_cx);
                });
            }
        }
        state.providers = providers;
        // Nothing is set up: the first card opens, with its Test connection.
        if state.open.is_none() && first_run {
            state.open = AiProviderKind::ALL.first().copied();
        }
        let kinds: Vec<AiProviderKind> = state.forms.keys().copied().collect();
        for kind in kinds {
            self.sync_model_pickers(kind, window, cx);
        }
    }

    /// Bring a provider's two model pickers to its list and its fetched models.
    fn sync_model_pickers(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.ai.as_ref().and_then(|ai| ai.forms.get(&kind)) else {
            return;
        };
        let mut chosen = vec![PickerOption::new("", "First in the list")];
        chosen.extend(
            form.models
                .iter()
                .map(|model| PickerOption::new(model.clone(), model.clone())),
        );
        let selected = form.default_model.clone().unwrap_or_default();
        let mut more = vec![PickerOption::new("", "Add from the provider's list")];
        more.extend(
            form.fetched
                .iter()
                .filter(|model| !form.models.contains(model))
                .map(|model| PickerOption::new(model.clone(), model.clone())),
        );
        let (default_picker, from_provider) =
            (form.default_picker.clone(), form.from_provider.clone());
        default_picker.update(cx, |picker, picker_cx| {
            picker.set_options(chosen, window, picker_cx);
            picker.set_selected(&selected, picker_cx);
        });
        from_provider.update(cx, |picker, picker_cx| {
            picker.set_options(more, window, picker_cx);
            picker.set_selected("", picker_cx);
        });
    }

    /// Forget every typed key and header value, as the page is left.
    pub(super) fn clear_ai_secrets(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &self.ai else {
            return;
        };
        for form in state.forms.values() {
            form.key.update(cx, TextField::clear);
            form.header_value.update(cx, TextField::clear);
        }
    }

    // ----- the page --------------------------------------------------------

    /// The Providers page.
    pub(super) fn providers_form(&mut self, cx: &mut Context<Self>) -> Form {
        let mut form = Form::new().help(
            "Requests go to the default provider after every mandatory redaction rule has run. Keys are kept in the vault and are never shown again.",
        );
        form = self.vault_notice(form, cx);
        for kind in AiProviderKind::ALL {
            let section = self.provider_section(kind, cx);
            form = form.section(Some(kind.label()), section);
        }
        self.usage_section(form, cx)
    }

    /// A notice with an Unlock or Create button while the vault cannot hold a
    /// key.
    fn vault_notice(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        let Some(info) = self.vault.clone() else {
            return form;
        };
        if info.state.unlocked {
            return form;
        }
        let (text, label, kind) = if info.state.exists {
            (
                "The vault is locked. Unlock it to save or test API keys.",
                "Unlock\u{2026}",
                VaultDialogKind::Unlock,
            )
        } else {
            (
                "API keys are kept in the vault. Create one to save a key.",
                "Create vault\u{2026}",
                VaultDialogKind::Create,
            )
        };
        form.section(
            None::<SharedString>,
            Form::new()
                .status("ai-vault-notice", Tone::Warning, text)
                .field(Field::row(label.trim_end_matches('\u{2026}')).accessory(
                    Button::new("ai-open-vault", label, self.theme).on_click(cx.listener(
                        move |this, _event, window, cx| {
                            this.open_vault_dialog(kind, window, cx);
                        },
                    )),
                )),
        )
    }

    fn provider_section(&mut self, kind: AiProviderKind, cx: &mut Context<Self>) -> Form {
        let Some(state) = &self.ai else {
            return Form::new();
        };
        let (Some(info), Some(provider)) = (
            state.providers.iter().find(|info| info.kind == kind),
            state.forms.get(&kind),
        ) else {
            return Form::new().text("Reading the provider\u{2026}");
        };
        let info = info.clone();
        let open = state.open == Some(kind);
        let (status, tone) = status_of(&info, provider.check.as_ref());
        let mut notes = Vec::new();
        if info.is_default {
            notes.push("The default provider.".to_owned());
        }
        match (&provider.check, kind.needs_key(), info.key) {
            (Some(Check::Failed { detail, .. }), _, _) => notes.push(detail.clone()),
            (Some(Check::Connected(count)), _, _) => notes.push(format!(
                "{count} model{} available.",
                if *count == 1 { "" } else { "s" }
            )),
            (None, true, KeyState::Missing | KeyState::Locked) if !info.configured() => {
                notes.push("Add an API key.".to_owned());
            }
            _ => {}
        }
        let check = provider.check.clone();
        // The enable switch leads: the macOS layout names a group by its first
        // checkbox row.
        let mut form = Form::new().field(self.enabled_field(kind, check.as_ref(), open, cx));
        form = form
            .field(Field::new("Status", Control::Pill(status.into(), tone)).help(notes.join(" ")));
        if info.unverified() || (!self.draft_verifies(kind) && kind.is_self_hosted()) {
            form = form.field(Field::new(
                "Certificate",
                Control::Pill("Certificate not verified".into(), Tone::Danger),
            ));
        }
        if open {
            form = self.provider_details(form, kind, &info, cx);
        }
        form
    }

    /// A button named for the provider it acts on, so two cards never share a name.
    fn kind_button(&self, prefix: &str, kind: AiProviderKind, label: &str) -> Button {
        Button::labelled(
            field_id(prefix, kind),
            label.to_owned(),
            format!("{label} ({})", kind.label()),
            self.theme,
        )
    }

    fn draft_verifies(&self, kind: AiProviderKind) -> bool {
        self.ai
            .as_ref()
            .and_then(|state| state.forms.get(&kind))
            .is_none_or(|form| form.verify)
    }

    fn test_button(
        &self,
        kind: AiProviderKind,
        check: Option<&Check>,
        cx: &mut Context<Self>,
    ) -> Button {
        let testing = matches!(check, Some(Check::Testing));
        self.kind_button("test", kind, "Test connection")
            .enabled(!testing)
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.test_provider(kind, window, cx);
            }))
    }

    fn enabled_field(
        &self,
        kind: AiProviderKind,
        check: Option<&Check>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> Field {
        let Some(form) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return Field::row("Enabled");
        };
        let (on, weak) = (form.enabled, cx.weak_entity());
        Field::new(
            "Enabled",
            Control::Toggle(Checkbox::new(
                field_id("enabled", kind),
                format!("Use {}", kind.label()),
                on,
                &form.enabled_focus,
                move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.set_provider_enabled(kind, !on, window, cx);
                    });
                },
            )),
        )
        .accessory(self.test_button(kind, check, cx))
        .accessory(
            self.kind_button(
                "toggle",
                kind,
                if open { "Hide" } else { "Settings\u{2026}" },
            )
            .on_click(cx.listener(move |this, _event, _window, cx| {
                if let Some(state) = this.ai.as_mut() {
                    state.open = (state.open != Some(kind)).then_some(kind);
                }
                cx.notify();
            })),
        )
    }

    fn provider_details(
        &mut self,
        mut form: Form,
        kind: AiProviderKind,
        info: &AiProviderInfo,
        cx: &mut Context<Self>,
    ) -> Form {
        form = form.field(self.key_field(kind, info, cx));
        form = if kind.is_self_hosted() {
            form.field(self.address_field(kind, info))
        } else {
            form.short_value("Address", kind.hosted_address())
        };
        if kind.is_self_hosted() {
            form = self.certificate_fields(form, kind, cx);
        }
        form = self.model_fields(form, kind, cx);
        if let Some(provider) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) {
            form = form.field(
                Field::new("Max tokens", provider.max_tokens.clone())
                    .help("The longest reply to ask for. Empty leaves it to the provider."),
            );
        }
        if kind.takes_headers() {
            form = self.header_fields(form, kind, info, cx);
        }
        self.action_fields(form, kind, info, cx)
    }

    fn key_field(
        &self,
        kind: AiProviderKind,
        info: &AiProviderInfo,
        cx: &mut Context<Self>,
    ) -> Field {
        let Some(form) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return Field::row("API key");
        };
        let help = match info.key {
            KeyState::Saved => {
                "A key is saved in the vault. Type a new one to replace it; it is never shown again."
            }
            KeyState::Missing if kind.needs_key() => "No key is saved. Type one here.",
            KeyState::Missing => "Optional. A key is sent only if you save one.",
            KeyState::Locked => "Unlock the vault to see whether a key is saved.",
        };
        let mut field = Field::new("API key", form.key.clone()).help(help);
        if info.key == KeyState::Saved {
            field = field.accessory(
                self.kind_button("remove-key", kind, "Remove key")
                    .variant(ButtonVariant::Danger)
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.remove_provider_key(kind, window, cx);
                    })),
            );
        }
        field
    }

    fn address_field(&self, kind: AiProviderKind, info: &AiProviderInfo) -> Field {
        let Some(form) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return Field::row("Address");
        };
        let note = match info.protection {
            Protection::PlainPrivate => {
                "Not encrypted: this address uses http:// on a private network, so anyone on it can read your prompts."
            }
            Protection::Loopback => "On this computer: nothing leaves it.",
            Protection::Tls => {
                "https:// is always allowed; http:// only for this computer or a private network."
            }
        };
        Field::new("Address", form.address.clone()).help(note)
    }

    /// The Verify switch and the CA certificate of a self-hosted provider.
    fn certificate_fields(
        &mut self,
        form: Form,
        kind: AiProviderKind,
        cx: &mut Context<Self>,
    ) -> Form {
        let Some(provider) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return form;
        };
        // Ollama is usually plain http on this computer, where there is no
        // certificate to verify.
        let https = provider
            .address
            .read(cx)
            .text()
            .trim()
            .starts_with("https://");
        if kind == AiProviderKind::Ollama && !https {
            return form;
        }
        let (on, weak) = (provider.verify, cx.weak_entity());
        let toggle = Checkbox::new(
            field_id("verify", kind),
            "Verify TLS certificate",
            on,
            &provider.verify_focus,
            move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.set_provider_verify(kind, !on, window, cx);
                });
            },
        );
        let ca = provider.ca.clone();
        form.field(Field::new("Verify TLS certificate", Control::Toggle(toggle)).help(
            "On by default. Turn it off only for a server whose certificate cannot be checked: anyone on the network path could then read your prompts and your API key.",
        ))
        .field(
            Field::new("Custom CA certificate", ca)
                .help("Trusted in addition to the system's certificates. The certificate text is kept, so the provider keeps working if the file moves.")
                .accessory(
                    self.kind_button("choose-ca", kind, "Choose file\u{2026}")
                        .on_click(cx.listener(move |_this, _event, window, cx| {
                            Self::choose_ca_file(kind, window, cx);
                        })),
                )
                .accessory(
                    self.kind_button("clear-ca", kind, "Clear").on_click(
                        cx.listener(move |this, _event, _window, cx| {
                            if let Some(provider) =
                                this.ai.as_mut().and_then(|state| state.forms.get_mut(&kind))
                            {
                                provider.ca.update(cx, |area, area_cx| area.set_text("", area_cx));
                            }
                        }),
                    ),
                ),
        )
    }

    /// The default model, the list and the add controls.
    fn model_fields(
        &mut self,
        mut form: Form,
        kind: AiProviderKind,
        cx: &mut Context<Self>,
    ) -> Form {
        let Some(provider) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return form;
        };
        let (default_picker, from_provider, add_model) = (
            provider.default_picker.clone(),
            provider.from_provider.clone(),
            provider.add_model.clone(),
        );
        let models = provider.models.clone();
        form = form.field(
            Field::new("Default model", default_picker)
                .help("The model a request uses. Add models below to choose among them."),
        );
        let count = models.len();
        for (index, model) in models.into_iter().enumerate() {
            form = form.field(self.model_row(kind, index, count, &model, cx));
        }
        form.field(
            Field::new("Add a model", add_model)
                .help("Type a model name, or pick one from the provider's list after Refresh.")
                .accessory(self.kind_button("add-model-button", kind, "Add").on_click(
                    cx.listener(move |this, _event, window, cx| {
                        this.add_typed_model(kind, window, cx);
                    }),
                )),
        )
        .field(
            Field::new("From the provider", from_provider).accessory(
                self.kind_button("refresh-models", kind, "Refresh list")
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.test_provider(kind, window, cx);
                    })),
            ),
        )
    }

    fn model_row(
        &self,
        kind: AiProviderKind,
        index: usize,
        count: usize,
        model: &str,
        cx: &mut Context<Self>,
    ) -> Field {
        let named = |action: &str| format!("{action} {model}");
        Field::row(model.to_owned())
            .accessory(
                Button::icon(
                    SharedString::from(format!("ai-model-up-{}-{index}", kind.id())),
                    crate::widgets::IconName::ChevronUp,
                    named("Move up"),
                    self.theme,
                )
                .variant(ButtonVariant::Quiet)
                .enabled(index > 0)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.move_model(kind, index, true, window, cx);
                })),
            )
            .accessory(
                Button::icon(
                    SharedString::from(format!("ai-model-down-{}-{index}", kind.id())),
                    crate::widgets::IconName::ChevronDown,
                    named("Move down"),
                    self.theme,
                )
                .variant(ButtonVariant::Quiet)
                .enabled(index + 1 < count)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.move_model(kind, index, false, window, cx);
                })),
            )
            .accessory(
                Button::labelled(
                    SharedString::from(format!("ai-model-remove-{}-{index}", kind.id())),
                    "Remove",
                    named("Remove"),
                    self.theme,
                )
                .variant(ButtonVariant::Quiet)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.remove_model(kind, index, window, cx);
                })),
            )
    }

    /// The custom headers of the custom provider: names only; values stay in the vault.
    fn header_fields(
        &mut self,
        mut form: Form,
        kind: AiProviderKind,
        info: &AiProviderInfo,
        cx: &mut Context<Self>,
    ) -> Form {
        let Some(provider) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return form;
        };
        let (name, value) = (provider.header_name.clone(), provider.header_value.clone());
        for header in &info.header_names {
            let forgotten = header.clone();
            form = form.field(
                Field::row(header.clone())
                    .help("The value is kept in the vault and is never shown.")
                    .accessory(
                        Button::new(
                            SharedString::from(format!("ai-header-remove-{header}")),
                            "Remove",
                            self.theme,
                        )
                        .variant(ButtonVariant::Danger)
                        .on_click(cx.listener(
                            move |this, _event, window, cx| {
                                this.change_header(
                                    kind,
                                    HeaderChange::Remove(forgotten.clone()),
                                    window,
                                    cx,
                                );
                            },
                        )),
                    ),
            );
        }
        form.field(Field::new("Header name", name).help(
            "Extra headers sent with every request, such as a gateway token. The value is stored in the vault.",
        ))
        .field(
            Field::new("Header value", value).accessory(
                self.kind_button("add-header", kind, "Add header").on_click(
                    cx.listener(move |this, _event, window, cx| {
                        this.add_header(kind, window, cx);
                    }),
                ),
            ),
        )
    }

    fn action_fields(
        &mut self,
        form: Form,
        kind: AiProviderKind,
        info: &AiProviderInfo,
        cx: &mut Context<Self>,
    ) -> Form {
        let error = self
            .ai
            .as_ref()
            .and_then(|state| state.forms.get(&kind))
            .and_then(|provider| provider.error.clone());
        let mut field = Field::row("Changes")
            .help("Save keeps the settings above and the key you typed.")
            .error(error)
            .accessory(
                self.kind_button("save", kind, "Save")
                    .variant(ButtonVariant::Primary)
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.save_provider_form(kind, window, cx);
                    })),
            );
        if info.configured() && !info.is_default {
            field = field.accessory(
                self.kind_button("default", kind, "Set as default")
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.set_default_provider(kind, window, cx);
                    })),
            );
        }
        form.field(field)
    }

    fn usage_section(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        let Some(state) = &self.ai else {
            return form;
        };
        let mut rows = Form::new();
        let mut total = TokenUsage::default();
        for row in &state.usage {
            total = TokenUsage {
                requests: total.requests + row.usage.requests,
                input: total.input + row.usage.input,
                output: total.output + row.usage.output,
                estimated: total.estimated || row.usage.estimated,
            };
            if row.usage.requests > 0 {
                rows = rows.value(row.kind.label(), usage_text(&row.usage));
            }
        }
        let note = state.usage_note.clone();
        rows = rows.field(
            Field::new("All providers", Control::Value(usage_text(&total).into()))
                .help("Counts since the app started or the last reset, kept in memory only. Estimated means the provider sent no counts (four characters a token).")
                .error(note),
        );
        rows = rows.field(
            Field::row("Reset counts").accessory(
                Button::new("ai-reset-usage", "Reset", self.theme)
                    .enabled(total.requests > 0)
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.reset_ai_usage(window, cx);
                    })),
            ),
        );
        form.section(Some("Token usage"), rows)
    }

    // ----- what the buttons do ---------------------------------------------

    /// The provider as the form stands, or the reason it cannot be read.
    fn provider_draft(
        &self,
        kind: AiProviderKind,
        cx: &Context<Self>,
    ) -> Result<AiProviderDraft, String> {
        let Some(form) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return Err("The provider is not available.".to_owned());
        };
        let tokens = form.max_tokens.read(cx).text().trim().to_owned();
        let max_tokens = if tokens.is_empty() {
            None
        } else {
            Some(
                tokens
                    .parse::<u32>()
                    .ok()
                    .filter(|tokens| *tokens > 0)
                    .ok_or_else(|| "Max tokens must be a whole number above zero.".to_owned())?,
            )
        };
        let typed = form.key.read(cx).text().trim().to_owned();
        Ok(AiProviderDraft {
            kind,
            enabled: form.enabled,
            base_url: form.address.read(cx).text().trim().to_owned(),
            default_model: form.default_model.clone(),
            models: form.models.clone(),
            max_tokens,
            verify_tls: form.verify || !kind.is_self_hosted(),
            ca_pem: form.ca.read(cx).text().trim().to_owned(),
            key: if typed.is_empty() {
                KeyChange::Keep
            } else {
                KeyChange::Set(Secret::new(typed))
            },
            headers: Vec::new(),
        })
    }

    fn set_form_error(
        &mut self,
        kind: AiProviderKind,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .ai
            .as_mut()
            .and_then(|state| state.forms.get_mut(&kind))
        {
            form.error = error;
        }
        cx.notify();
    }

    /// Save one provider from its form; the typed key goes with it and is
    /// cleared.
    pub(super) fn save_provider_form(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = match self.provider_draft(kind, cx) {
            Ok(draft) => draft,
            Err(reason) => return self.set_form_error(kind, Some(reason), cx),
        };
        self.save_draft(kind, draft, window, cx);
    }

    fn save_draft(
        &mut self,
        kind: AiProviderKind,
        draft: AiProviderDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.ai else {
            return;
        };
        let reply = state.source.save(draft);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(Ok(())) => this.saved_provider(kind, window, cx),
                Ok(Err(failure)) => this.provider_refused(kind, &failure, window, cx),
                Err(_) => {}
            });
        })
        .detach();
    }

    fn saved_provider(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .ai
            .as_mut()
            .and_then(|state| state.forms.get_mut(&kind))
        {
            form.touched = false;
            form.error = None;
            form.key.update(cx, TextField::clear);
            form.header_value.update(cx, TextField::clear);
            form.header_name.update(cx, TextField::clear);
        }
        self.note = Some(SharedString::from(format!("Saved {}", kind.label())));
        cx.emit(SettingsWindowEvent::AiChanged);
        self.reload_ai(window, cx);
    }

    fn provider_refused(
        &mut self,
        kind: AiProviderKind,
        failure: &AiFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A switch that was refused goes back to what is saved.
        if let Some(state) = self.ai.as_mut()
            && let Some(info) = state.providers.iter().find(|info| info.kind == kind)
            && let Some(form) = state.forms.get_mut(&kind)
        {
            (form.enabled, form.verify) = (info.enabled, info.verify_tls);
        }
        self.set_form_error(kind, Some(failure.text()), cx);
        if failure.kind == FailureKind::VaultLocked
            && self.can_open()
            && let Some(info) = self.vault.clone()
        {
            let kind = if info.state.exists {
                VaultDialogKind::Unlock
            } else {
                VaultDialogKind::Create
            };
            self.open_vault_dialog(kind, window, cx);
        }
    }

    fn set_provider_enabled(
        &mut self,
        kind: AiProviderKind,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .ai
            .as_mut()
            .and_then(|state| state.forms.get_mut(&kind))
        {
            form.enabled = enabled;
        }
        self.save_provider_form(kind, window, cx);
    }

    /// Turning verification off asks first, in an alert that opens on Cancel;
    /// turning it back on needs no question.
    fn set_provider_verify(
        &mut self,
        kind: AiProviderKind,
        verify: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if verify {
            if let Some(form) = self
                .ai
                .as_mut()
                .and_then(|state| state.forms.get_mut(&kind))
            {
                form.verify = true;
            }
            self.save_provider_form(kind, window, cx);
        } else {
            self.confirm_unverified(kind, window, cx);
        }
    }

    /// The warning that stands between the user and an unverified connection.
    pub fn confirm_unverified(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open() {
            return;
        }
        let name = kind.label();
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "settings-ai-tls-warning",
                format!("Stop verifying the certificate for {name}?"),
                "Cancel",
                "Turn off verification",
                move |_window, _cx| {
                    Form::new()
                        .toned(
                            Tone::Danger,
                            "Anyone on the network path can read your prompts and your API key, and can impersonate the server.",
                        )
                        .help("Redaction still runs, but what it leaves is sent to whoever answers. Prefer adding the server's certificate authority instead. The provider shows a red \u{201c}Certificate not verified\u{201d} mark until you turn verification back on.")
                },
                self.theme,
                modal_cx,
            )
            .with_danger()
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    if let Some(form) = this
                        .ai
                        .as_mut()
                        .and_then(|state| state.forms.get_mut(&kind))
                    {
                        form.verify = false;
                    }
                    this.dialog_finished(window, cx);
                    this.save_provider_form(kind, window, cx);
                } else {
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

    /// Ask the provider for its models with the form's values.
    fn test_provider(&mut self, kind: AiProviderKind, window: &mut Window, cx: &mut Context<Self>) {
        let draft = match self.provider_draft(kind, cx) {
            Ok(draft) => draft,
            Err(reason) => return self.set_form_error(kind, Some(reason), cx),
        };
        let Some(state) = self.ai.as_mut() else {
            return;
        };
        let reply = state.source.test(draft);
        if let Some(form) = state.forms.get_mut(&kind) {
            form.check = Some(Check::Testing);
            form.error = None;
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.tested_provider(kind, outcome, window, cx);
            });
        })
        .detach();
    }

    fn tested_provider(
        &mut self,
        kind: AiProviderKind,
        outcome: Result<Result<Vec<String>, AiFailure>, tokio::sync::oneshot::error::RecvError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let locked =
            matches!(&outcome, Ok(Err(failure)) if failure.kind == FailureKind::VaultLocked);
        if let Some(form) = self
            .ai
            .as_mut()
            .and_then(|state| state.forms.get_mut(&kind))
        {
            match outcome {
                Ok(Ok(models)) => {
                    form.check = Some(Check::Connected(models.len()));
                    form.fetched = models;
                }
                Ok(Err(failure)) => {
                    form.check = Some(Check::Failed {
                        title: failure.title,
                        detail: failure.detail,
                    });
                }
                Err(_) => form.check = None,
            }
        }
        self.sync_model_pickers(kind, window, cx);
        if locked
            && self.can_open()
            && let Some(info) = self.vault.clone()
        {
            let dialog = if info.state.exists {
                VaultDialogKind::Unlock
            } else {
                VaultDialogKind::Create
            };
            self.open_vault_dialog(dialog, window, cx);
        }
        cx.notify();
    }

    fn remove_provider_key(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.ai else {
            return;
        };
        let reply = state.source.remove_key(kind);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(Ok(())) => {
                    this.note = Some(SharedString::from(format!(
                        "Removed the {} key",
                        kind.label()
                    )));
                    cx.emit(SettingsWindowEvent::AiChanged);
                    this.reload_ai(window, cx);
                }
                Ok(Err(failure)) => this.provider_refused(kind, &failure, window, cx),
                Err(_) => {}
            });
        })
        .detach();
    }

    fn set_default_provider(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.ai else {
            return;
        };
        let reply = state.source.set_default(kind);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(Ok(())) => {
                    this.note = Some(SharedString::from(format!(
                        "{} is the default provider",
                        kind.label()
                    )));
                    cx.emit(SettingsWindowEvent::AiChanged);
                    this.reload_ai(window, cx);
                }
                Ok(Err(failure)) => this.provider_refused(kind, &failure, window, cx),
                Err(_) => {}
            });
        })
        .detach();
    }

    fn reset_ai_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.ai else {
            return;
        };
        let reply = state.source.reset_usage();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let (Some(state), Ok(Err(failure))) = (this.ai.as_mut(), &outcome) {
                    state.usage_note = Some(failure.text());
                }
                this.reload_ai(window, cx);
            });
        })
        .detach();
    }

    fn add_typed_model(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return;
        };
        let typed = form.add_model.read(cx).text().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        form.add_model.update(cx, TextField::clear);
        self.add_model(kind, &typed, window, cx);
    }

    fn add_model(
        &mut self,
        kind: AiProviderKind,
        model: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .ai
            .as_mut()
            .and_then(|state| state.forms.get_mut(&kind))
            && !form.models.iter().any(|existing| existing == model)
        {
            form.models.push(model.to_owned());
            form.touched = true;
        }
        self.sync_model_pickers(kind, window, cx);
        cx.notify();
    }

    fn remove_model(
        &mut self,
        kind: AiProviderKind,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .ai
            .as_mut()
            .and_then(|state| state.forms.get_mut(&kind))
            && index < form.models.len()
        {
            let removed = form.models.remove(index);
            if form.default_model.as_deref() == Some(removed.as_str()) {
                form.default_model = None;
            }
            form.touched = true;
        }
        self.sync_model_pickers(kind, window, cx);
        cx.notify();
    }

    fn move_model(
        &mut self,
        kind: AiProviderKind,
        index: usize,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .ai
            .as_mut()
            .and_then(|state| state.forms.get_mut(&kind))
        {
            let other = if up {
                index.checked_sub(1)
            } else {
                Some(index + 1)
            };
            if let Some(other) =
                other.filter(|other| *other < form.models.len() && index < form.models.len())
            {
                form.models.swap(index, other);
                form.touched = true;
            }
        }
        self.sync_model_pickers(kind, window, cx);
        cx.notify();
    }

    fn add_header(&mut self, kind: AiProviderKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.ai.as_ref().and_then(|state| state.forms.get(&kind)) else {
            return;
        };
        let name = form.header_name.read(cx).text().trim().to_owned();
        let value = form.header_value.read(cx).text().to_owned();
        if name.is_empty() || value.is_empty() {
            return self.set_form_error(
                kind,
                Some("Give the header a name and a value.".to_owned()),
                cx,
            );
        }
        self.change_header(
            kind,
            HeaderChange::Set(name, Secret::new(value)),
            window,
            cx,
        );
    }

    /// Save the provider with one header added or removed.
    fn change_header(
        &mut self,
        kind: AiProviderKind,
        change: HeaderChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut draft = match self.provider_draft(kind, cx) {
            Ok(draft) => draft,
            Err(reason) => return self.set_form_error(kind, Some(reason), cx),
        };
        draft.headers.push(change);
        self.save_draft(kind, draft, window, cx);
    }

    /// Read a certificate file into the provider's CA field.
    fn choose_ca_file(kind: AiProviderKind, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose the certificate authority (PEM)".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let shown = path.display().to_string();
            let read = cx
                .background_spawn(async move { std::fs::read_to_string(&path) })
                .await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(text) => {
                    if let Some(form) = this.ai.as_ref().and_then(|state| state.forms.get(&kind)) {
                        form.ca
                            .update(cx, |area, area_cx| area.set_text(text.trim(), area_cx));
                    }
                }
                Err(error) => {
                    this.set_form_error(kind, Some(format!("Could not read {shown}: {error}")), cx);
                }
            });
        })
        .detach();
    }

    /// The text of a provider's status pill, for tests.
    #[must_use]
    pub fn ai_status(&self, kind: AiProviderKind) -> Option<String> {
        let state = self.ai.as_ref()?;
        let info = state.providers.iter().find(|info| info.kind == kind)?;
        Some(status_of(info, state.forms.get(&kind)?.check.as_ref()).0)
    }

    /// The provider whose card is open, for tests.
    #[must_use]
    pub fn ai_open_card(&self) -> Option<AiProviderKind> {
        self.ai.as_ref()?.open
    }

    /// The masked key field of a provider, so a test can type into it.
    #[must_use]
    pub fn ai_key_field(&self, kind: AiProviderKind) -> Option<Entity<TextField>> {
        Some(self.ai.as_ref()?.forms.get(&kind)?.key.clone())
    }

    /// The address field of a provider, so a test can type into it.
    #[must_use]
    pub fn ai_address_field(&self, kind: AiProviderKind) -> Option<Entity<TextField>> {
        Some(self.ai.as_ref()?.forms.get(&kind)?.address.clone())
    }

    /// The inline error under a provider's buttons, for tests.
    #[must_use]
    pub fn ai_form_error(&self, kind: AiProviderKind) -> Option<String> {
        self.ai.as_ref()?.forms.get(&kind)?.error.clone()
    }

    /// The custom CA certificate field of a provider, for tests.
    #[must_use]
    pub fn ai_ca_field(&self, kind: AiProviderKind) -> Option<Entity<TextArea>> {
        Some(self.ai.as_ref()?.forms.get(&kind)?.ca.clone())
    }

    /// The field a model name is typed into, for tests.
    #[must_use]
    pub fn ai_model_field(&self, kind: AiProviderKind) -> Option<Entity<TextField>> {
        Some(self.ai.as_ref()?.forms.get(&kind)?.add_model.clone())
    }

    /// The model names of a provider's form, in order.
    #[must_use]
    pub fn ai_models(&self, kind: AiProviderKind) -> Vec<String> {
        self.ai
            .as_ref()
            .and_then(|state| state.forms.get(&kind))
            .map_or_else(Vec::new, |form| form.models.clone())
    }

    /// Open a provider's card, for the gallery and tests.
    pub fn open_ai_card(&mut self, kind: AiProviderKind, cx: &mut Context<Self>) {
        if let Some(state) = self.ai.as_mut() {
            state.open = Some(kind);
        }
        cx.notify();
    }

    /// Save a provider from its form, for tests.
    pub fn save_ai_provider(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_provider_form(kind, window, cx);
    }

    /// Test a provider's connection, for tests.
    pub fn test_ai_provider(
        &mut self,
        kind: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.test_provider(kind, window, cx);
    }

    /// Turn a provider's verification switch, for tests.
    pub fn set_ai_verify(
        &mut self,
        kind: AiProviderKind,
        verify: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_provider_verify(kind, verify, window, cx);
    }
}
