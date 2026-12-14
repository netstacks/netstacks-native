//! Settings > AI (`docs/12` M3-T4): the providers page, the certificate
//! warning, Test connection, the data security page and the status chip. The
//! provider settings are a fake; no vault, threads or sockets.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Entity, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext,
};
use nsn_backend::{
    AiProviderDraft, AiProviderInfo, AiProviderKind, KeyChange, KeyState, MandatoryRule,
    MandatoryRules, Protection, ProviderUsage, SANITIZE_CUSTOM, SANITIZE_IPV4, SanitizerOutcome,
    SanitizerTrial,
};
use nsn_core::TokenUsage;
use nsn_ui::ai_source::{AiFailure, AiReply, AiSource};
use nsn_ui::inbox::EventSender;
use nsn_ui::sessions_source::{FailureKind, SourceReply};
use nsn_ui::settings::{
    Registry, Section, SettingsModel, SettingsServices, SettingsWindow, SettingsWindowEvent, Value,
};
use nsn_ui::settings_source::SettingsSource;
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome};
use nsn_ui::tokens::{Skin, Theme, tokens};
use tokio::sync::oneshot;

fn answered<T, E>(value: Result<T, E>) -> oneshot::Receiver<Result<T, E>> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

fn flush(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, app| {
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        });
    }
    cx.run_until_parked();
}

fn press(keys: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    if let Some(last) = keys.split_whitespace().last() {
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(last).expect("a keystroke"),
        });
    }
    flush(cx);
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    flush(cx);
}

// ----- fakes ---------------------------------------------------------------

/// What a save carried, with the key as text so a test can compare it.
const CHIP: &str = "button: Certificate not verified for LiteLLM. Open AI settings";

#[derive(Clone, Debug, Default, PartialEq)]
struct Saved {
    kind: Option<AiProviderKind>,
    enabled: bool,
    base_url: String,
    verify_tls: bool,
    ca_pem: String,
    key: Option<String>,
    models: Vec<String>,
    max_tokens: Option<u32>,
    headers: usize,
}

struct FakeAi {
    providers: RefCell<Vec<AiProviderInfo>>,
    saved: RefCell<Vec<Saved>>,
    tested: RefCell<Vec<AiProviderKind>>,
    test_answer: RefCell<Result<Vec<String>, AiFailure>>,
    save_failure: RefCell<Option<AiFailure>>,
}

fn info(kind: AiProviderKind) -> AiProviderInfo {
    AiProviderInfo {
        kind,
        enabled: false,
        base_url: String::new(),
        default_model: None,
        models: Vec::new(),
        max_tokens: None,
        header_names: Vec::new(),
        verify_tls: true,
        ca_pem: String::new(),
        key: KeyState::Missing,
        is_default: false,
        saved: false,
        protection: Protection::Tls,
    }
}

impl FakeAi {
    fn new(configured: &[AiProviderKind]) -> Rc<Self> {
        let providers = AiProviderKind::ALL
            .into_iter()
            .map(|kind| {
                let mut row = info(kind);
                if configured.contains(&kind) {
                    row.saved = true;
                    row.enabled = true;
                    row.key = KeyState::Saved;
                    if kind.is_self_hosted() {
                        "https://llm.example.net/v1".clone_into(&mut row.base_url);
                    }
                }
                row
            })
            .collect();
        Rc::new(Self {
            providers: RefCell::new(providers),
            saved: RefCell::default(),
            tested: RefCell::default(),
            test_answer: RefCell::new(Ok(vec!["m1".to_owned(), "m2".to_owned()])),
            save_failure: RefCell::default(),
        })
    }
}

impl AiSource for FakeAi {
    fn providers(&self) -> AiReply<Vec<AiProviderInfo>> {
        answered(Ok(self.providers.borrow().clone()))
    }

    fn save(&self, draft: AiProviderDraft) -> AiReply<()> {
        if let Some(failure) = self.save_failure.borrow().clone() {
            return answered(Err(failure));
        }
        let key = match &draft.key {
            KeyChange::Set(secret) => Some(secret.expose_secret().clone()),
            KeyChange::Keep => None,
        };
        self.saved.borrow_mut().push(Saved {
            kind: Some(draft.kind),
            enabled: draft.enabled,
            base_url: draft.base_url.clone(),
            verify_tls: draft.verify_tls,
            ca_pem: draft.ca_pem.clone(),
            key: key.clone(),
            models: draft.models.clone(),
            max_tokens: draft.max_tokens,
            headers: draft.headers.len(),
        });
        for row in self.providers.borrow_mut().iter_mut() {
            if row.kind == draft.kind {
                row.saved = true;
                row.enabled = draft.enabled;
                row.base_url.clone_from(&draft.base_url);
                row.verify_tls = draft.verify_tls;
                row.ca_pem.clone_from(&draft.ca_pem);
                row.models.clone_from(&draft.models);
                if key.is_some() {
                    row.key = KeyState::Saved;
                }
            }
        }
        answered(Ok(()))
    }

    fn remove_key(&self, _kind: AiProviderKind) -> AiReply<()> {
        answered(Ok(()))
    }

    fn test(&self, draft: AiProviderDraft) -> AiReply<Vec<String>> {
        self.tested.borrow_mut().push(draft.kind);
        answered(self.test_answer.borrow().clone())
    }

    fn set_default(&self, _kind: AiProviderKind) -> AiReply<()> {
        answered(Ok(()))
    }

    fn usage(&self) -> AiReply<Vec<ProviderUsage>> {
        answered(Ok(vec![ProviderUsage {
            kind: AiProviderKind::Anthropic,
            usage: TokenUsage {
                requests: 2,
                input: 100,
                output: 20,
                estimated: false,
            },
        }]))
    }

    fn reset_usage(&self) -> AiReply<()> {
        answered(Ok(()))
    }

    fn try_sanitizer(&self, trial: &SanitizerTrial) -> SanitizerOutcome {
        // A fake rule set: a pattern that is not a plausible regex is a problem.
        let problems = trial
            .custom
            .iter()
            .enumerate()
            .filter(|(_, pattern)| pattern.regex.contains('('))
            .map(|(index, _)| nsn_backend::PatternProblem {
                index,
                reason: "unclosed group".to_owned(),
            })
            .collect();
        let mut output = trial.sample.clone();
        let mut redactions = 0;
        if trial.ipv4 && output.contains("10.1.1.1") {
            output = output.replace("10.1.1.1", "[IP-1]");
            redactions += 1;
        }
        SanitizerOutcome {
            output,
            redactions,
            problems,
        }
    }

    fn mandatory_rules(&self) -> MandatoryRules {
        MandatoryRules {
            version: 2,
            rules: vec![MandatoryRule {
                name: "Passwords",
                detail: "Secrets and passwords.",
            }],
        }
    }
}

#[derive(Default)]
struct FakeSettings {
    rows: RefCell<Vec<(String, String)>>,
    watchers: RefCell<Vec<EventSender<Vec<String>>>>,
}

impl FakeSettings {
    fn get(&self, key: &str) -> Option<String> {
        self.rows
            .borrow()
            .iter()
            .find(|(stored, _)| stored == key)
            .map(|(_, value)| value.clone())
    }

    fn announce(&self, keys: &[String]) {
        for watcher in self.watchers.borrow().iter() {
            watcher.send(keys.to_vec());
        }
    }
}

impl SettingsSource for FakeSettings {
    fn with_prefix(&self, prefix: &str) -> SourceReply<Vec<(String, String)>> {
        answered(Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .cloned()
            .collect()))
    }

    fn set(&self, key: &str, value: &str) -> SourceReply<()> {
        {
            let mut rows = self.rows.borrow_mut();
            rows.retain(|(stored, _)| stored != key);
            rows.push((key.to_owned(), value.to_owned()));
        }
        self.announce(&[key.to_owned()]);
        answered(Ok(()))
    }

    fn reset(&self, keys: Vec<String>) -> SourceReply<()> {
        self.rows
            .borrow_mut()
            .retain(|(stored, _)| !keys.contains(stored));
        self.announce(&keys);
        answered(Ok(()))
    }

    fn watch(&self, changes: EventSender<Vec<String>>) {
        self.watchers.borrow_mut().push(changes);
    }
}

struct Harness {
    view: Entity<SettingsWindow>,
    model: Entity<SettingsModel>,
    ai: Rc<FakeAi>,
    settings: Rc<FakeSettings>,
    events: Rc<RefCell<Vec<SettingsWindowEvent>>>,
}

fn harness(ai: Rc<FakeAi>, cx: &mut TestAppContext) -> (Harness, &mut VisualTestContext) {
    let skin = Skin::Windows11;
    let settings = Rc::new(FakeSettings::default());
    let actions = ActionSet::local_shell(skin, false)
        .with_settings()
        .with_ai();
    let source: Rc<dyn SettingsSource> = settings.clone();
    let model = cx.update(|app| {
        install_chrome(app, skin, &actions).expect("chrome installs");
        let registry = Registry::new(skin, &actions);
        app.new(|cx| SettingsModel::new(Rc::new(registry), Some(source), cx))
    });
    let services = SettingsServices {
        ai: Some(ai.clone()),
        ..SettingsServices::default()
    };
    let window_model = model.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        SettingsWindow::new(
            skin,
            tokens(skin, Theme::dark()),
            window_model,
            actions,
            services,
            window,
            cx,
        )
    });
    // A tall window, so every row of a long page is on screen to be clicked.
    cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(4000.)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    cx.update(|window, app| {
        window.activate_window();
        app.subscribe(&view, move |_view, event: &SettingsWindowEvent, _app| {
            seen.borrow_mut().push(event.clone());
        })
        .detach();
    });
    flush(cx);
    (
        Harness {
            view,
            model,
            ai,
            settings,
            events,
        },
        cx,
    )
}

impl Harness {
    fn select(&self, section: Section, cx: &mut VisualTestContext) {
        self.view
            .update_in(cx, |view, window, cx| view.select(section, window, cx));
        flush(cx);
    }

    fn status(&self, kind: AiProviderKind, cx: &mut VisualTestContext) -> String {
        self.view
            .read_with(cx, |view, _| view.ai_status(kind))
            .expect("the provider is listed")
    }

    fn value(&self, key: &str, cx: &mut VisualTestContext) -> Option<Value> {
        self.model
            .read_with(cx, |model, _| model.settings().get(key))
    }
}

// ----- tests ---------------------------------------------------------------

#[test]
fn the_ai_pages_need_the_service() {
    let none = SettingsServices::default().served();
    assert!(!none.serves(Section::AiProviders));
    assert!(!none.serves(Section::AiSecurity));
    let with = SettingsServices {
        ai: Some(FakeAi::new(&[])),
        ..SettingsServices::default()
    }
    .served();
    assert!(with.serves(Section::AiProviders));
    assert!(with.serves(Section::AiSecurity));
}

#[test]
fn the_menu_item_exists_only_with_the_service() {
    let skin = Skin::Gnome;
    assert!(!ActionSet::local_shell(skin, false).contains(ChromeAction::AiSettings));
    assert!(
        ActionSet::local_shell(skin, false)
            .with_ai()
            .contains(ChromeAction::AiSettings)
    );
}

#[gpui::test]
fn with_nothing_configured_the_first_provider_opens(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[]), cx);
    h.select(Section::AiProviders, cx);
    assert_eq!(
        h.view.read_with(cx, |view, _| view.ai_open_card()),
        Some(AiProviderKind::Anthropic)
    );
    for kind in AiProviderKind::ALL {
        assert_eq!(h.status(kind, cx), "Not configured", "{kind:?}");
    }
}

#[gpui::test]
fn a_configured_provider_does_not_open_a_card(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[AiProviderKind::OpenAi]), cx);
    h.select(Section::AiProviders, cx);
    assert_eq!(h.view.read_with(cx, |view, _| view.ai_open_card()), None);
    assert_eq!(h.status(AiProviderKind::OpenAi, cx), "Configured");
    assert_eq!(h.status(AiProviderKind::Anthropic, cx), "Not configured");
}

#[gpui::test]
fn a_typed_key_travels_in_the_draft_and_is_cleared(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[]), cx);
    h.select(Section::AiProviders, cx);
    let key = h
        .view
        .read_with(cx, |view, _| view.ai_key_field(AiProviderKind::Anthropic))
        .expect("the key field");
    key.update(cx, |field, cx| field.set_text("sk-ant-secret", cx));
    h.view.update_in(cx, |view, window, cx| {
        view.save_ai_provider(AiProviderKind::Anthropic, window, cx);
    });
    flush(cx);
    let saved = h.ai.saved.borrow().clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].key.as_deref(), Some("sk-ant-secret"));
    assert!(key.read_with(cx, |field, _| field.text().is_empty()));
    assert!(
        h.events.borrow().contains(&SettingsWindowEvent::AiChanged),
        "windows are told so the status line follows"
    );
    assert_eq!(h.status(AiProviderKind::Anthropic, cx), "Configured");
}

#[gpui::test]
fn leaving_the_page_forgets_a_typed_key(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[]), cx);
    h.select(Section::AiProviders, cx);
    let key = h
        .view
        .read_with(cx, |view, _| view.ai_key_field(AiProviderKind::Anthropic))
        .expect("the key field");
    key.update(cx, |field, cx| field.set_text("sk-typed", cx));
    h.select(Section::General, cx);
    assert!(key.read_with(cx, |field, _| field.text().is_empty()));
}

#[gpui::test]
fn test_connection_shows_each_state(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[AiProviderKind::OpenAi]), cx);
    h.select(Section::AiProviders, cx);
    click("button: Test connection (OpenAI)", cx);
    assert_eq!(h.status(AiProviderKind::OpenAi, cx), "Connected");
    *h.ai.test_answer.borrow_mut() = Err(AiFailure {
        kind: FailureKind::Other,
        title: "Rejected key".to_owned(),
        detail: "The provider refused the key.".to_owned(),
    });
    click("button: Test connection (OpenAI)", cx);
    assert_eq!(h.status(AiProviderKind::OpenAi, cx), "Rejected key");
    assert_eq!(h.ai.tested.borrow().len(), 2);
    assert!(h.ai.saved.borrow().is_empty(), "a test saves nothing");
}

#[gpui::test]
fn turning_verification_off_asks_first_and_cancel_keeps_it(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[AiProviderKind::Custom]), cx);
    h.select(Section::AiProviders, cx);
    h.view.update(cx, |view, cx| {
        view.open_ai_card(AiProviderKind::Custom, cx);
    });
    flush(cx);
    assert!(cx.debug_bounds("toggle: Verify TLS certificate").is_some());
    h.view.update_in(cx, |view, window, cx| {
        view.set_ai_verify(AiProviderKind::Custom, false, window, cx);
    });
    flush(cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the warning");
    assert_eq!(
        alert.read_with(cx, |modal, _| modal.accessibility()).role,
        gpui::Role::AlertDialog
    );
    assert!(h.ai.saved.borrow().is_empty(), "nothing before the answer");
    // The alert opens on Cancel: Escape keeps verification on.
    press("escape", cx);
    assert!(h.view.read_with(cx, |view, _| view.alert()).is_none());
    assert!(h.ai.saved.borrow().is_empty());

    h.view.update_in(cx, |view, window, cx| {
        view.set_ai_verify(AiProviderKind::Custom, false, window, cx);
    });
    flush(cx);
    let alert = h
        .view
        .read_with(cx, |view, _| view.alert())
        .expect("the warning");
    alert.update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    let saved = h.ai.saved.borrow().clone();
    assert_eq!(saved.len(), 1);
    assert!(!saved[0].verify_tls);
    assert!(
        cx.debug_bounds("form-field: Certificate").is_some(),
        "the red indicator stays in the row"
    );
}

#[gpui::test]
fn hosted_providers_have_no_verification_switch(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[]), cx);
    h.select(Section::AiProviders, cx);
    // The Anthropic card is open on first run.
    assert!(cx.debug_bounds("toggle: Verify TLS certificate").is_none());
    h.view.update(cx, |view, cx| {
        view.open_ai_card(AiProviderKind::LiteLlm, cx);
    });
    flush(cx);
    assert!(cx.debug_bounds("toggle: Verify TLS certificate").is_some());
}

#[gpui::test]
fn the_ca_text_and_models_are_saved(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[AiProviderKind::Custom]), cx);
    h.select(Section::AiProviders, cx);
    h.view.update(cx, |view, cx| {
        view.open_ai_card(AiProviderKind::Custom, cx);
    });
    flush(cx);
    let ca = h
        .view
        .read_with(cx, |view, _| view.ai_ca_field(AiProviderKind::Custom))
        .expect("the CA field");
    ca.update(cx, |area, cx| {
        area.set_text(
            "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----",
            cx,
        );
    });
    let name = h
        .view
        .read_with(cx, |view, _| view.ai_model_field(AiProviderKind::Custom))
        .expect("the model field");
    for model in ["m1", "m2"] {
        name.update(cx, |field, cx| field.set_text(model, cx));
        click("button: Add (Custom (OpenAI-compatible))", cx);
    }
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.ai_models(AiProviderKind::Custom)),
        ["m1", "m2"]
    );
    click("button: Move up m2", cx);
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.ai_models(AiProviderKind::Custom)),
        ["m2", "m1"]
    );
    click("button: Remove m2", cx);
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.ai_models(AiProviderKind::Custom)),
        ["m1"]
    );
    h.view.update_in(cx, |view, window, cx| {
        view.save_ai_provider(AiProviderKind::Custom, window, cx);
    });
    flush(cx);
    let saved = h.ai.saved.borrow().clone();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].ca_pem.contains("BEGIN CERTIFICATE"));
    assert_eq!(saved[0].models, ["m1"]);
}

#[gpui::test]
fn data_security_writes_the_settings_the_backend_reads(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[]), cx);
    h.select(Section::AiSecurity, cx);
    click("toggle: IPv4 addresses", cx);
    assert_eq!(h.value(SANITIZE_IPV4, cx), Some(Value::Bool(true)));
    assert_eq!(h.settings.get(SANITIZE_IPV4).as_deref(), Some("true"));
}

#[gpui::test]
fn a_bad_pattern_is_refused_inline_and_a_good_one_is_stored(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[]), cx);
    h.select(Section::AiSecurity, cx);
    let [name, regex, replacement] = h
        .view
        .read_with(cx, |view, _| view.ai_pattern_fields())
        .expect("the fields");
    name.update(cx, |field, cx| field.set_text("Broken", cx));
    regex.update(cx, |field, cx| field.set_text("(oops", cx));
    replacement.update(cx, |field, cx| field.set_text("[X]", cx));
    h.view.update(cx, SettingsWindow::add_ai_pattern);
    flush(cx);
    assert_eq!(
        h.view.read_with(cx, |view, _| view.ai_pattern_error()),
        Some("unclosed group".to_owned())
    );
    assert_eq!(h.settings.get(SANITIZE_CUSTOM), None);

    regex.update(cx, |field, cx| field.set_text("TKT-[0-9]+", cx));
    name.update(cx, |field, cx| field.set_text("Tickets", cx));
    h.view.update(cx, SettingsWindow::add_ai_pattern);
    flush(cx);
    assert_eq!(
        h.view.read_with(cx, |view, _| view.ai_pattern_error()),
        None
    );
    let stored = h.settings.get(SANITIZE_CUSTOM).expect("stored");
    assert!(
        stored.contains("Tickets") && stored.contains("TKT-[0-9]+"),
        "{stored}"
    );
    assert!(name.read_with(cx, |field, _| field.text().is_empty()));
}

#[gpui::test]
fn the_live_test_follows_the_optional_rules(cx: &mut TestAppContext) {
    let (h, cx) = harness(FakeAi::new(&[]), cx);
    h.select(Section::AiSecurity, cx);
    let sample = h
        .view
        .read_with(cx, |view, _| view.ai_sample_field())
        .expect("the sample");
    sample.update(cx, |area, cx| area.set_text("ip address 10.1.1.1", cx));
    flush(cx);
    assert!(cx.debug_bounds("form-field: Sent as").is_some());
    click("toggle: IPv4 addresses", cx);
    assert_eq!(h.value(SANITIZE_IPV4, cx), Some(Value::Bool(true)));
}

// ----- the status line -------------------------------------------------------

#[derive(Default)]
struct NoTabs;

impl nsn_ui::shell::TabSource for NoTabs {
    fn open(
        &self,
        _request: nsn_ui::shell::TabRequest,
        _events: nsn_ui::shell::TabEventSender,
    ) -> std::io::Result<std::sync::mpsc::Sender<nsn_ui::shell::TabCommand>> {
        Ok(std::sync::mpsc::channel().0)
    }
}

#[gpui::test]
fn the_status_line_warns_while_the_answering_provider_is_unverified(cx: &mut TestAppContext) {
    let skin = Skin::Gnome;
    let ai = FakeAi::new(&[AiProviderKind::LiteLlm]);
    let actions = ActionSet::local_shell(skin, false).with_ai();
    let chrome = actions.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        nsn_ui::shell::ShellView::new(
            skin,
            tokens(skin, Theme::dark()),
            chrome,
            Rc::new(NoTabs),
            None,
            window,
            cx,
        )
    });
    cx.update(|_, app| install_chrome(app, skin, &actions).expect("chrome installs"));
    let source: Rc<dyn AiSource> = ai.clone();
    shell.update_in(cx, |shell, window, cx| {
        shell.set_ai_source(source, window, cx);
    });
    flush(cx);
    assert_eq!(shell.read_with(cx, |shell, _| shell.ai_unverified()), None);
    assert!(cx.debug_bounds(CHIP).is_none(), "verified: no chip");

    for row in ai.providers.borrow_mut().iter_mut() {
        if row.kind == AiProviderKind::LiteLlm {
            row.verify_tls = false;
        }
    }
    shell.update_in(cx, nsn_ui::shell::ShellView::ai_changed);
    flush(cx);
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.ai_unverified()),
        Some("LiteLLM")
    );
    assert!(cx.debug_bounds(CHIP).is_some(), "unverified: the chip");

    for row in ai.providers.borrow_mut().iter_mut() {
        if row.kind == AiProviderKind::LiteLlm {
            row.verify_tls = true;
        }
    }
    shell.update_in(cx, nsn_ui::shell::ShellView::ai_changed);
    flush(cx);
    assert!(cx.debug_bounds(CHIP).is_none(), "verified again: gone");
}

#[gpui::test]
fn a_locked_vault_names_the_unlock_action_and_keeps_the_typed_key(cx: &mut TestAppContext) {
    let ai = FakeAi::new(&[]);
    *ai.save_failure.borrow_mut() = Some(AiFailure {
        kind: FailureKind::VaultLocked,
        title: "The vault is locked".to_owned(),
        detail: "Unlock the vault to save the key.".to_owned(),
    });
    let (h, cx) = harness(ai, cx);
    h.select(Section::AiProviders, cx);
    let key = h
        .view
        .read_with(cx, |view, _| view.ai_key_field(AiProviderKind::Anthropic))
        .expect("the key field");
    key.update(cx, |field, cx| field.set_text("sk-ant-secret", cx));
    h.view.update_in(cx, |view, window, cx| {
        view.save_ai_provider(AiProviderKind::Anthropic, window, cx);
    });
    flush(cx);
    let error = h
        .view
        .read_with(cx, |view, _| view.ai_form_error(AiProviderKind::Anthropic))
        .expect("the refusal is shown");
    assert!(error.contains("Unlock the vault"), "{error}");
    assert_eq!(
        key.read_with(cx, |field, _| field.text().to_owned()),
        "sk-ant-secret",
        "nothing was saved, so nothing is lost"
    );
}
