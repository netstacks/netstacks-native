//! The settings window (`docs/10` M1.5-T7, `docs/06` §4.4).
//!
//! One window for every setting, laid out as each platform lays out its own
//! settings, from the shared widgets only:
//!
//! - **macOS**, like System Settings: a sidebar of sections
//!   beside the page under its title; the window keeps its size; the
//!   page is a centred form, labels right-aligned against the controls.
//! - **Windows**, like Windows 11 Settings: a search field over a navigation
//!   list with icons on the left; a page title and a card per setting.
//! - **GNOME**, like a GNOME preferences window: a sidebar of sections; a
//!   header bar with the page title; boxed groups of rows.
//!
//! The skins differ in where the navigation sits and in the shared Form's
//! row layout (`layout.settings_rows`); every row, button, field, picker and
//! switch is the shared one. The rows of the registry's settings are built
//! from their declarations ([`super::Registry`]); the lists (credential
//! profiles, trusted hosts, snippets) and the vault's actions reuse the
//! application's dialogs.

mod ai;
mod ai_security;
mod clipboard;
mod data;
mod highlighting;
mod import;
mod layouts;
mod lists;
mod mapped_keys;
mod recordings;
mod rows;
mod session_logs;

pub use data::{BACKUP_NAME, FINISH_NOTE, RESET_CONFIRMATION, SEED_NAME, reveal_label};
pub use highlighting::{EXPORT_NAME, ImportFormat};
pub use layouts::WIPE_CONFIRMATION;
pub use lists::CLEAR_CONFIRMATION;

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, Render, Role, ScrollHandle, SharedString, Subscription, Window, WindowControlArea,
    div, prelude::*, px,
};
use nsn_backend::{HighlightRule, SavedLayoutInfo, Snippet, TunnelSnapshot};
use nsn_core::{
    CredentialProfile, HostKeyRecord, JumpHost, LogFile, MappedKey, PastePreset, Recording,
};

use super::{Section, Served, SettingsModel, SettingsTarget};
use crate::ai_source::AiSource;
use crate::clip_source::ClipSource;
use crate::data_source::DataSource;
use crate::dialogs::{
    ChangePasswordDialog, DeleteDialog, HighlightDialog, HighlightImportDialog, ImportDialog,
    JumpHostDialog, KnownHostsImportDialog, MappedKeyDialog, NetStacksImportDialog,
    PastePresetDialog, ProfileDialog, SnippetDialog, TunnelDialog, UnpinDialog, VaultDialog,
};
use crate::enrichment_source::EnrichmentSource;
use crate::highlights_source::HighlightsSource;
use crate::host_key_source::HostKeySource;
use crate::mapped_keys_source::MappedKeysSource;
use crate::paste_presets_source::PastePresetsSource;
use crate::recordings_source::RecordingSource;
use crate::session_logs_source::SessionLogSource;
use crate::sessions_source::{CatalogData, SessionsSource};
use crate::skin::actions::{CloseWindow, OpenSettings, Quit};
use crate::skin::{ActionSet, ChromeAction};
use crate::snippets_source::SnippetsSource;
use crate::tokens::{MaterialTokens, Skin, Theme};
use crate::tunnels_source::TunnelsSource;
use crate::vault_source::{VaultInfo, VaultSource};
use crate::views::resolve_font_family;
use crate::widgets::{
    Button, ButtonVariant, Form, Modal, Picker, PickerEvent, Surface, TextField, TextFieldEvent,
    TextRole, surface, text,
};
use crate::workspace_source::WorkspaceSource;

/// The widest a page's column grows on macOS and GNOME, as their settings do.
const PAGE_COLUMN: f32 = 640.;

/// What the settings window reaches besides the settings: each list or
/// action shows only when its source is there.
#[derive(Clone, Default)]
pub struct SettingsServices {
    /// The credential profiles.
    pub sessions: Option<Rc<dyn SessionsSource>>,
    /// The trusted host keys.
    pub host_keys: Option<Rc<dyn HostKeySource>>,
    /// The snippets.
    pub snippets: Option<Rc<dyn SnippetsSource>>,
    /// Hover enrichment, which has a page of its own.
    pub enrichment: Option<Rc<dyn EnrichmentSource>>,
    /// The highlight rules.
    pub highlights: Option<Rc<dyn HighlightsSource>>,
    /// The recordings.
    pub recordings: Option<Rc<dyn RecordingSource>>,
    /// The session logs (`docs/11` M2-T11).
    pub session_logs: Option<Rc<dyn SessionLogSource>>,
    /// The mapped keys (`docs/11` M2-T13).
    pub mapped_keys: Option<Rc<dyn MappedKeysSource>>,
    /// The paste presets (`docs/11` M2-T13).
    pub paste_presets: Option<Rc<dyn PastePresetsSource>>,
    /// The saved layouts (`docs/11` M2-T14).
    pub workspace: Option<Rc<dyn WorkspaceSource>>,
    /// Where the database is, and its backup, seed, import and reset (`docs/11` M2-T15).
    pub data: Option<Rc<dyn DataSource>>,
    /// The clipboard history, for Clear History….
    pub clips: Option<Rc<dyn ClipSource>>,
    /// The vault.
    pub vault: Option<Rc<dyn VaultSource>>,
    /// Standalone SSH tunnels.
    pub tunnels: Option<Rc<dyn TunnelsSource>>,
    /// The assistant's providers and data security (`docs/12` M3-T4).
    pub ai: Option<Rc<dyn AiSource>>,
}

impl SettingsServices {
    /// Which sections these services give the window something to show on.
    #[must_use]
    pub fn served(&self) -> Served {
        Served {
            sessions: self.sessions.is_some(),
            tunnels: self.tunnels.is_some(),
            host_keys: self.host_keys.is_some(),
            snippets: self.snippets.is_some(),
            highlights: self.highlights.is_some(),
            recordings: self.recordings.is_some(),
            session_logs: self.session_logs.is_some(),
            vault: self.vault.is_some(),
            enrichment: self.enrichment.is_some(),
            clips: self.clips.is_some(),
            paste_presets: self.paste_presets.is_some(),
            ai: self.ai.is_some(),
        }
    }
}

/// Events the settings window sends its owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SettingsWindowEvent {
    /// The credential profiles or snippets changed: windows reload them.
    CatalogChanged,
    /// Play a recording in a terminal window.
    Playback(Recording),
    /// Open a saved layout in a new window (`docs/11` M2-T14).
    OpenLayout(String),
    /// A provider was saved, removed or made the default: windows refresh
    /// what the status line says about the assistant (`docs/12` M3-T4).
    AiChanged,
}

/// The modal the settings window is showing.
enum Hosted {
    Profile(Entity<ProfileDialog>),
    JumpHost(Entity<JumpHostDialog>),
    Tunnel(Entity<TunnelDialog>),
    Delete(Entity<DeleteDialog>),
    Snippet(Entity<SnippetDialog>),
    Highlight(Entity<HighlightDialog>),
    HighlightImport(Entity<HighlightImportDialog>),
    Import(Entity<ImportDialog>),
    KnownHostsImport(Entity<KnownHostsImportDialog>),
    NetStacksImport(Entity<NetStacksImportDialog>),
    Unpin(Entity<UnpinDialog>),
    Alert(Entity<Modal>),
    Password(Entity<ChangePasswordDialog>),
    Vault(Entity<VaultDialog>),
    MappedKey(Entity<MappedKeyDialog>),
    PastePreset(Entity<PastePresetDialog>),
}

struct HostedDialog {
    kind: Hosted,
    _subscription: Subscription,
}

/// The settings window's view.
pub struct SettingsWindow {
    skin: Skin,
    theme: Theme,
    model: Entity<SettingsModel>,
    actions: ActionSet,
    services: SettingsServices,
    section: Section,
    search: Entity<TextField>,
    controls: BTreeMap<SharedString, rows::RowControl>,
    /// The action whose shortcut is being recorded.
    recording: Option<ChromeAction>,
    /// Why the last recorded shortcut was refused, by action.
    chord_note: Option<(ChromeAction, String)>,
    /// The custom theme's JSON as it was last refused.
    theme_error: Option<String>,
    profiles: Vec<CredentialProfile>,
    jump_hosts: Vec<JumpHost>,
    tunnels: Vec<TunnelSnapshot>,
    catalog: CatalogData,
    host_keys: Vec<HostKeyRecord>,
    /// The field that narrows the Trusted Hosts list.
    host_filter: Entity<TextField>,
    snippets: Vec<Snippet>,
    highlights: Vec<HighlightRule>,
    recordings: Vec<Recording>,
    /// The field that narrows the Recordings list.
    recording_filter: Entity<TextField>,
    /// The recording being renamed in place, with its field.
    renaming: Option<(String, Entity<TextField>)>,
    /// The session log files as last read.
    session_logs: Vec<LogFile>,
    mapped_keys: Vec<MappedKey>,
    paste_presets: Vec<PastePreset>,
    /// The saved layouts as last read.
    layouts: Vec<SavedLayoutInfo>,
    /// The field that narrows the Layouts list.
    layout_filter: Entity<TextField>,
    /// The layout being renamed in place, with its field.
    layout_renaming: Option<(String, Entity<TextField>)>,
    /// The hostname the strip patterns' live test starts from.
    hostname_sample: Entity<TextField>,
    /// Unpinned clips in the history, for Clear History….
    unpinned_clips: usize,
    /// The field that narrows the Session logs list.
    session_log_filter: Entity<TextField>,
    /// The saved sessions a rule can be limited to, as `(id, name)`.
    saved_sessions: Vec<(String, String)>,
    /// The AI pages' state, when the backend serves provider settings.
    ai: Option<ai::AiState>,
    /// The field that narrows the rule list.
    highlight_filter: Entity<TextField>,
    /// The category the rule list is narrowed to.
    highlight_category: Entity<Picker>,
    /// The enable switch of each rule row.
    rule_focus: BTreeMap<String, FocusHandle>,
    vault: Option<VaultInfo>,
    list_error: Option<String>,
    /// What the last dialog did, for the status line.
    note: Option<SharedString>,
    dialog: Option<HostedDialog>,
    /// A form that waits behind the vault modal it asked for.
    parked: Option<HostedDialog>,
    root_focus: FocusHandle,
    /// The Remember on this device switch.
    remember_focus: FocusHandle,
    font: SharedString,
    page_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsWindowEvent> for SettingsWindow {}

impl SettingsWindow {
    /// The settings window over `model`, showing `section` first. `actions`
    /// are the application's, for the Keyboard section and its conflicts.
    // The window's fields and their listeners are one build.
    #[allow(clippy::too_many_lines)]
    pub fn new(
        skin: Skin,
        theme: Theme,
        model: Entity<SettingsModel>,
        actions: ActionSet,
        services: SettingsServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = match skin {
            Skin::MacOs => "Search",
            Skin::Windows11 => "Find a setting",
            Skin::Gnome => "Search settings",
        };
        let search = cx.new(|field_cx| {
            TextField::new(
                "settings-search",
                "Search settings",
                placeholder,
                theme,
                field_cx,
            )
            .with_search()
        });
        let mut subscriptions = vec![
            cx.subscribe_in(
                &search,
                window,
                |this, field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Changed => {
                        cx.notify();
                    }
                    TextFieldEvent::Cancelled => {
                        field.update(cx, TextField::clear);
                        let focus = this.root_focus.clone();
                        window.focus(&focus, cx);
                    }
                    TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {}
                },
            ),
            cx.observe_in(&model, window, |this, _model, window, cx| {
                this.sync_controls(window, cx);
                cx.notify();
            }),
        ];
        let host_filter = cx.new(|field_cx| {
            TextField::new(
                "settings-host-filter",
                "Filter trusted hosts",
                "Host, key type or fingerprint",
                theme,
                field_cx,
            )
            .with_search()
        });
        subscriptions.push(cx.subscribe_in(
            &host_filter,
            window,
            |_this, field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Changed => cx.notify(),
                TextFieldEvent::Cancelled => field.update(cx, TextField::clear),
                TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {}
            },
        ));
        let layout_filter = cx.new(|field_cx| {
            TextField::new(
                "settings-layout-filter",
                "Filter layouts",
                "Name or date",
                theme,
                field_cx,
            )
            .with_search()
        });
        subscriptions.push(cx.subscribe_in(
            &layout_filter,
            window,
            |_this, field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Changed => cx.notify(),
                TextFieldEvent::Cancelled => field.update(cx, TextField::clear),
                TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {}
            },
        ));
        let hostname_sample = cx.new(|field_cx| {
            let mut field = TextField::new(
                "settings-hostname-sample",
                "Sample hostname",
                "core01-lab.dc1.net.example.com",
                theme,
                field_cx,
            );
            field.set_text("core01-lab.dc1.net.example.com", field_cx);
            field
        });
        subscriptions.push(cx.subscribe_in(
            &hostname_sample,
            window,
            |_this, _field, event: &TextFieldEvent, _window, cx| {
                if *event == TextFieldEvent::Changed {
                    cx.notify();
                }
            },
        ));
        let recording_filter = cx.new(|field_cx| {
            TextField::new(
                "settings-recording-filter",
                "Filter recordings",
                "Name or date",
                theme,
                field_cx,
            )
            .with_search()
        });
        subscriptions.push(cx.subscribe_in(
            &recording_filter,
            window,
            |_this, field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Changed => cx.notify(),
                TextFieldEvent::Cancelled => field.update(cx, TextField::clear),
                TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {}
            },
        ));
        let session_log_filter = cx.new(|field_cx| {
            TextField::new(
                "settings-session-log-filter",
                "Filter logs",
                "Name or date",
                theme,
                field_cx,
            )
            .with_search()
        });
        subscriptions.push(cx.subscribe_in(
            &session_log_filter,
            window,
            |_this, field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Changed => cx.notify(),
                TextFieldEvent::Cancelled => field.update(cx, TextField::clear),
                TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {}
            },
        ));
        let highlight_filter = cx.new(|field_cx| {
            TextField::new(
                "settings-highlight-filter",
                "Search rules",
                "Name or pattern",
                theme,
                field_cx,
            )
            .with_search()
        });
        subscriptions.push(cx.subscribe_in(
            &highlight_filter,
            window,
            |_this, field, event: &TextFieldEvent, _window, cx| match event {
                TextFieldEvent::Changed => cx.notify(),
                TextFieldEvent::Cancelled => field.update(cx, TextField::clear),
                TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {}
            },
        ));
        let highlight_category = cx.new(|picker_cx| {
            Picker::new(
                "settings-highlight-category",
                "Category",
                highlighting::category_filter_options(),
                "",
                theme,
                picker_cx,
            )
        });
        subscriptions.push(cx.subscribe_in(
            &highlight_category,
            window,
            |_this, _picker, _event: &PickerEvent, _window, cx| cx.notify(),
        ));
        let font = resolve_font_family(
            theme.typography.font_ui,
            "sans-serif",
            cx.text_system().as_ref(),
        );
        let mut this = Self {
            skin,
            theme,
            model,
            actions,
            services,
            section: Section::General,
            search,
            controls: BTreeMap::new(),
            recording: None,
            chord_note: None,
            theme_error: None,
            profiles: Vec::new(),
            jump_hosts: Vec::new(),
            tunnels: Vec::new(),
            catalog: CatalogData::default(),
            host_keys: Vec::new(),
            host_filter,
            snippets: Vec::new(),
            highlights: Vec::new(),
            recordings: Vec::new(),
            recording_filter,
            renaming: None,
            session_logs: Vec::new(),
            mapped_keys: Vec::new(),
            paste_presets: Vec::new(),
            layouts: Vec::new(),
            layout_filter,
            layout_renaming: None,
            hostname_sample,
            unpinned_clips: 0,
            session_log_filter,
            saved_sessions: Vec::new(),
            ai: None,
            highlight_filter,
            highlight_category,
            rule_focus: BTreeMap::new(),
            vault: None,
            list_error: None,
            note: None,
            dialog: None,
            parked: None,
            root_focus: cx.focus_handle().tab_stop(true),
            remember_focus: cx.focus_handle().tab_stop(true),
            font,
            page_scroll: ScrollHandle::new(),
            _subscriptions: Vec::new(),
        };
        this.build_controls(window, cx);
        this.build_ai(window, cx);
        subscriptions.push(Self::watch_keystrokes(window, cx));
        this.watch_vault(window, cx);
        let mut this = Self {
            _subscriptions: subscriptions,
            ..this
        };
        this.reload_lists(window, cx);
        this
    }

    /// Show the window material `material` without rebuilding the window:
    /// the Window opacity slider restyles it on every tick, and a slider on
    /// Match desktop follows it.
    pub fn set_material(&mut self, material: MaterialTokens, cx: &mut Context<Self>) {
        self.theme.material = material;
        self.show_percents(cx);
        cx.notify();
    }
    /// The section on show.
    #[must_use]
    pub const fn section(&self) -> Section {
        self.section
    }

    /// The theme the window was opened with.
    #[must_use]
    pub const fn theme(&self) -> Theme {
        self.theme
    }

    /// Scroll the page to its last row, for the gallery.
    pub fn scroll_page_to_end(&self) {
        self.page_scroll.scroll_to_bottom();
    }

    /// The search field, for tests.
    #[must_use]
    pub fn search_field(&self) -> Entity<TextField> {
        self.search.clone()
    }

    /// The sections the window lists: those with something to show.
    #[must_use]
    pub fn sections(&self) -> Vec<Section> {
        let served = self.services.served();
        Section::ALL
            .into_iter()
            .filter(|section| served.serves(*section))
            .collect()
    }

    /// Open the window on `target`: a page, a setting's row found by a search
    /// for it, or the trusted host list narrowed to one host.
    pub fn show_target(
        &mut self,
        target: &SettingsTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            SettingsTarget::Section(section) => self.select(*section, window, cx),
            SettingsTarget::Setting(key) => {
                let registry = Rc::clone(self.model.read(cx).settings().registry());
                let Some(setting) = registry.get(key) else {
                    return;
                };
                self.select(setting.section, window, cx);
                // The label finds the row; a label that other rows share is
                // narrowed by the name of the page.
                let query = if registry.search(&setting.label).len() > 1 {
                    format!("{} {}", setting.section.label(), setting.label)
                } else {
                    setting.label.to_string()
                };
                self.search
                    .update(cx, |search, search_cx| search.set_text(&query, search_cx));
            }
            SettingsTarget::TrustedHost(endpoint) => {
                self.select(Section::TrustedHosts, window, cx);
                let host = endpoint
                    .rsplit_once(':')
                    .map_or(endpoint.as_str(), |(host, _)| host);
                self.host_filter
                    .update(cx, |filter, filter_cx| filter.set_text(host, filter_cx));
            }
        }
    }

    /// Show `section`, leaving any search.
    pub fn select(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search.read(cx).text().is_empty() {
            self.search.update(cx, TextField::clear);
        }
        self.clear_ai_secrets(cx);
        self.recording = None;
        self.section = section;
        self.page_scroll.set_offset(gpui::Point::default());
        window.set_window_title(&self.window_title());
        if section == Section::Keyboard {
            self.reload_mapped_keys(window, cx);
        }
        if section == Section::SessionLogs {
            self.reload_session_logs(window, cx);
        }
        if matches!(section, Section::AiProviders | Section::AiSecurity) {
            self.reload_ai(window, cx);
        }
        cx.notify();
    }

    fn window_title(&self) -> String {
        match self.skin {
            // The macOS settings window is named after its page.
            Skin::MacOs => self.section.label().to_owned(),
            Skin::Windows11 | Skin::Gnome => "Settings".to_owned(),
        }
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).text().trim().to_owned()
    }

    /// The status line's text: what the last dialog did, or why a list could
    /// not be read.
    #[must_use]
    pub fn note(&self) -> Option<SharedString> {
        self.list_error
            .clone()
            .map(SharedString::from)
            .or_else(|| self.note.clone())
    }

    /// Whether a modal is open over the window.
    #[must_use]
    pub const fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    /// The open modal, for the inert page.
    fn open_modal(&self, cx: &App) -> Option<Entity<Modal>> {
        self.dialog.as_ref().map(|hosted| match &hosted.kind {
            Hosted::Profile(dialog) => dialog.read(cx).modal(),
            Hosted::JumpHost(dialog) => dialog.read(cx).modal(),
            Hosted::Tunnel(dialog) => dialog.read(cx).modal(),
            Hosted::Delete(dialog) => dialog.read(cx).modal(),
            Hosted::Snippet(dialog) => dialog.read(cx).modal(),
            Hosted::Highlight(dialog) => dialog.read(cx).modal(),
            Hosted::HighlightImport(dialog) => dialog.read(cx).modal(),
            Hosted::Import(dialog) => dialog.read(cx).modal(),
            Hosted::KnownHostsImport(dialog) => dialog.read(cx).modal(),
            Hosted::NetStacksImport(dialog) => dialog.read(cx).modal(),
            Hosted::Unpin(dialog) => dialog.read(cx).modal(),
            Hosted::Alert(modal) => modal.clone(),
            Hosted::Password(dialog) => dialog.read(cx).modal(),
            Hosted::Vault(dialog) => dialog.read(cx).modal(),
            Hosted::MappedKey(dialog) => dialog.read(cx).modal(),
            Hosted::PastePreset(dialog) => dialog.read(cx).modal(),
        })
    }

    fn dialog_element(&self) -> Option<AnyElement> {
        self.dialog.as_ref().map(|hosted| match &hosted.kind {
            Hosted::Profile(dialog) => dialog.clone().into_any_element(),
            Hosted::JumpHost(dialog) => dialog.clone().into_any_element(),
            Hosted::Tunnel(dialog) => dialog.clone().into_any_element(),
            Hosted::Delete(dialog) => dialog.clone().into_any_element(),
            Hosted::Snippet(dialog) => dialog.clone().into_any_element(),
            Hosted::Highlight(dialog) => dialog.clone().into_any_element(),
            Hosted::HighlightImport(dialog) => dialog.clone().into_any_element(),
            Hosted::Import(dialog) => dialog.clone().into_any_element(),
            Hosted::KnownHostsImport(dialog) => dialog.clone().into_any_element(),
            Hosted::NetStacksImport(dialog) => dialog.clone().into_any_element(),
            Hosted::Unpin(dialog) => dialog.clone().into_any_element(),
            Hosted::Alert(modal) => modal.clone().into_any_element(),
            Hosted::Password(dialog) => dialog.clone().into_any_element(),
            Hosted::Vault(dialog) => dialog.clone().into_any_element(),
            Hosted::MappedKey(dialog) => dialog.clone().into_any_element(),
            Hosted::PastePreset(dialog) => dialog.clone().into_any_element(),
        })
    }

    /// The page's content as a form: the search results, or the section.
    fn page_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Form {
        let query = self.query(cx);
        let form = if query.is_empty() {
            self.section_form(self.section, window, cx)
        } else {
            self.search_form(&query, window, cx)
        };
        form.rows(self.theme.layout.settings_rows)
    }

    /// One section's page.
    fn section_form(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Form {
        let mut form = Form::new();
        match section {
            Section::Keyboard => form = form.help(self.keyboard_hint()),
            Section::Profiles => return self.profiles_form(cx),
            Section::JumpHosts => return self.jump_hosts_form(cx),
            Section::Tunnels => return self.tunnels_form(cx),
            Section::TrustedHosts => {
                let form = self.host_keys_form(cx);
                return self.known_hosts_extras(form, cx);
            }
            Section::Snippets => return self.snippets_form(cx),
            Section::Highlighting => return self.highlighting_form(cx),
            Section::Recordings => return self.recordings_form(cx),
            Section::AiProviders => return self.providers_form(cx),
            Section::AiSecurity => form = self.mandatory_rules_section(),
            _ => {}
        }
        form = self.registry_groups(section, form, cx);
        match section {
            Section::Appearance => form = self.appearance_extras(form, window, cx),
            Section::Clipboard => form = self.clipboard_extras(form, cx),
            Section::Security => {
                form = self.security_extras(form, cx);
                form = self.wipe_extras(form, cx);
            }
            Section::General => {
                form = self.import_extras(form, cx);
                form = self.layouts_extras(form, cx);
                form = self.data_extras(form, cx);
            }
            Section::SessionLogs => form = self.session_logs_extras(form, cx),
            Section::Keyboard => form = self.mapped_keys_extras(form, cx),
            _ => {}
        }
        self.reset_section_row(section, form, cx)
    }

    /// The settings and sections that match `query`, each under its section.
    fn search_form(&mut self, query: &str, _window: &mut Window, cx: &mut Context<Self>) -> Form {
        let registry = Rc::clone(self.model.read(cx).settings().registry());
        let matches = registry.search(query);
        let mut form = Form::new();
        let mut found = 0;
        for section in self.sections() {
            let rows = matches
                .iter()
                .filter(|setting| setting.section == section)
                .map(|setting| self.setting_field(setting, cx))
                .collect::<Vec<_>>();
            let named = section
                .label()
                .to_lowercase()
                .contains(&query.to_lowercase())
                || section
                    .keywords()
                    .iter()
                    .any(|keyword| keyword.contains(&query.to_lowercase()));
            if rows.is_empty() && !named {
                continue;
            }
            found += rows.len().max(1);
            let mut group = Form::new();
            for row in rows {
                group = group.field(row);
            }
            group = group.field(self.go_to_row(section, cx));
            form = form.section(Some(section.label()), group);
        }
        if found == 0 {
            form = form.status(
                "settings-no-results",
                crate::widgets::Tone::Muted,
                format!("No settings match \u{201c}{query}\u{201d}."),
            );
        }
        form
    }

    /// A row that opens `section`.
    fn go_to_row(&self, section: Section, cx: &mut Context<Self>) -> crate::widgets::Field {
        crate::widgets::Field::row(format!("All {} settings", section.label())).accessory(
            Button::new(
                SharedString::from(format!("settings-open-{}", section.id())),
                "Show",
                self.theme,
            )
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.select(section, window, cx);
            })),
        )
    }

    /// The navigation entry of `section`.
    fn nav_button(&self, section: Section, searching: bool, cx: &mut Context<Self>) -> Button {
        let selected = !searching && self.section == section;
        let prefix = match self.skin {
            Skin::MacOs => "settings-tab",
            Skin::Windows11 | Skin::Gnome => "settings-nav",
        };
        Button::icon_label(
            SharedString::from(format!("{prefix}-{}", section.id())),
            section.icon(),
            section.label(),
            self.theme,
        )
        .row(true)
        .variant(ButtonVariant::Quiet)
        .selected(selected)
        .on_click(cx.listener(move |this, _event, window, cx| {
            this.select(section, window, cx);
        }))
    }

    fn page_title(&self, cx: &App) -> SharedString {
        if self.query(cx).is_empty() {
            SharedString::new_static(self.section.label())
        } else {
            SharedString::new_static("Search results")
        }
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let form = self.page_form(window, cx).render(theme, window);
        let spacing = theme.spacing;
        let column = div().w_full().min_w_0().child(form);
        let column = match self.skin {
            Skin::MacOs | Skin::Gnome => column.max_w(px(PAGE_COLUMN)),
            Skin::Windows11 => column,
        };
        div()
            .id("settings-page")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .w_full()
                    .px(px(f32::from(spacing.space_5)))
                    .py(px(f32::from(spacing.space_4)))
                    .when(self.skin == Skin::Windows11, gpui::Styled::items_start)
                    .child(column),
            )
            .into_any_element()
    }

    fn status_line(&self) -> Option<AnyElement> {
        self.note().map(|note| {
            div()
                .id("settings-status")
                .role(Role::Status)
                .aria_label(note.clone())
                .px(px(f32::from(self.theme.spacing.space_3)))
                .py(px(f32::from(self.theme.spacing.space_1)))
                .child(text(TextRole::Caption, self.theme, note))
                .into_any_element()
        })
    }

    /// macOS: System Settings' layout. A sidebar of sections, with the search
    /// field at its top under the traffic lights, beside the page under a
    /// header with its title.
    fn render_macos(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let spacing = theme.spacing;
        let searching = !self.query(cx).is_empty();
        let nav = self
            .sections()
            .into_iter()
            .map(|section| self.nav_button(section, searching, cx).into_any_element())
            .collect::<Vec<_>>();
        let title = self.page_title(cx);
        let page = self.page(window, cx);
        let status = self.status_line();
        div()
            .flex()
            .flex_row()
            .size_full()
            .child(
                surface(Surface::DockedSidebar { solid: false }, theme)
                    .id("settings-sidebar")
                    .window_control_area(WindowControlArea::Drag)
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(f32::from(theme.size.sidebar - spacing.space_2)))
                    .h_full()
                    // Room for the traffic lights, which float over the
                    // sidebar's top as they do in System Settings.
                    .child(
                        div()
                            .flex_none()
                            .h(px(f32::from(spacing.space_5 + spacing.space_1))),
                    )
                    .child(
                        div()
                            .id("settings-sidebar-nav")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(px(f32::from(spacing.space_1)))
                            .gap(px(2.))
                            .child(
                                div()
                                    .pb(px(f32::from(spacing.space_1)))
                                    .child(self.search.clone()),
                            )
                            .children(nav),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        surface(Surface::Bar { top: false }, theme)
                            .id("settings-header")
                            .window_control_area(WindowControlArea::Drag)
                            .flex()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .h(px(f32::from(theme.size.header)))
                            .px(px(f32::from(spacing.space_3)))
                            .child(text(TextRole::PageTitle, theme, title)),
                    )
                    .child(page)
                    .children(status),
            )
            .into_any_element()
    }

    /// Windows: the title bar, then the navigation column (the search field
    /// over the sections) beside the page with its title.
    fn render_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let spacing = theme.spacing;
        let searching = !self.query(cx).is_empty();
        let nav = self
            .sections()
            .into_iter()
            .map(|section| self.nav_button(section, searching, cx).into_any_element())
            .collect::<Vec<_>>();
        let title = self.page_title(cx);
        let page = self.page(window, cx);
        let status = self.status_line();
        let caption = |id: &'static str, area, icon, name| {
            Button::icon(id, icon, name, theme)
                .variant(ButtonVariant::Quiet)
                .height(px(f32::from(theme.size.header)))
                .hook(move |element| element.window_control_area(area))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .id("settings-titlebar")
                    .window_control_area(WindowControlArea::Drag)
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .h(px(f32::from(theme.size.header)))
                    .child(
                        div()
                            .flex_1()
                            .px(px(f32::from(spacing.space_3)))
                            .child(text(TextRole::Caption, theme, "Settings")),
                    )
                    .child(caption(
                        "settings-minimize",
                        WindowControlArea::Min,
                        crate::widgets::IconName::Minimize,
                        "Minimize",
                    ))
                    .child(caption(
                        "settings-maximize",
                        WindowControlArea::Max,
                        crate::widgets::IconName::Maximize,
                        "Maximize",
                    ))
                    .child(caption(
                        "settings-close",
                        WindowControlArea::Close,
                        crate::widgets::IconName::Close,
                        "Close",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(f32::from(theme.size.sidebar + spacing.space_6 * 2)))
                            .px(px(f32::from(spacing.space_2)))
                            .gap(px(f32::from(spacing.space_1)))
                            .child(
                                div()
                                    .pb(px(f32::from(spacing.space_2)))
                                    .child(self.search.clone()),
                            )
                            .children(nav),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .px(px(f32::from(spacing.space_5)))
                                    .pt(px(f32::from(spacing.space_2)))
                                    .child(text(TextRole::PageTitle, theme, title)),
                            )
                            .child(page)
                            .children(status),
                    ),
            )
            .into_any_element()
    }

    /// GNOME: the sidebar of sections under its header bar, beside the page
    /// under a header bar with its title and the close button.
    fn render_gnome(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let spacing = theme.spacing;
        let searching = !self.query(cx).is_empty();
        let nav = self
            .sections()
            .into_iter()
            .map(|section| self.nav_button(section, searching, cx).into_any_element())
            .collect::<Vec<_>>();
        let title = self.page_title(cx);
        let page = self.page(window, cx);
        let status = self.status_line();
        let header = |id: &'static str| {
            surface(Surface::HeaderBar, theme)
                .id(id)
                .window_control_area(WindowControlArea::Drag)
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .h(px(f32::from(theme.size.header)))
                .px(px(f32::from(spacing.space_1)))
        };
        div()
            .flex()
            .flex_row()
            .size_full()
            .child(
                surface(Surface::DockedSidebar { solid: false }, theme)
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(f32::from(theme.size.sidebar - spacing.space_2)))
                    .h_full()
                    .child(
                        header("settings-sidebar-header")
                            .justify_center()
                            .child(text(TextRole::Title, theme, "Settings")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .p(px(f32::from(spacing.space_1)))
                            .gap(px(2.))
                            .child(
                                div()
                                    .pb(px(f32::from(spacing.space_1)))
                                    .child(self.search.clone()),
                            )
                            .children(nav),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        header("settings-header")
                            .child(div().flex_none().w(px(f32::from(theme.size.icon_button))))
                            .child(div().flex().flex_1().min_w_0().justify_center().child(text(
                                TextRole::Title,
                                theme,
                                title,
                            )))
                            .child(
                                Button::icon(
                                    "settings-close",
                                    crate::widgets::IconName::Close,
                                    "Close",
                                    theme,
                                )
                                .variant(ButtonVariant::Capsule)
                                .height(px(f32::from(theme.spacing.space_4 + 8)))
                                .on_click(|_event, window, _cx| window.remove_window()),
                            ),
                    )
                    .child(page)
                    .children(status),
            )
            .into_any_element()
    }
}

impl Focusable for SettingsWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.root_focus.clone()
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.skin {
            Skin::MacOs => self.render_macos(window, cx),
            Skin::Windows11 => self.render_windows(window, cx),
            Skin::Gnome => self.render_gnome(window, cx),
        };
        let page = match self.open_modal(cx) {
            Some(modal) => modal
                .read(cx)
                .inert_page("settings-content", "Settings", body)
                .size_full()
                .into_any_element(),
            None => body,
        };
        surface(Surface::Window, self.theme)
            .id("settings-window")
            .role(Role::Group)
            .aria_label("Settings")
            .track_focus(&self.root_focus)
            .capture_any_mouse_down(|_event, _window, cx| crate::idle::note_input(cx))
            .on_action(|_: &CloseWindow, window, _cx| window.remove_window())
            .on_action(|_: &Quit, _window, cx| cx.quit())
            .on_action(|_: &OpenSettings, window, _cx| window.activate_window())
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .font_family(self.font.clone())
            .text_size(px(f32::from(self.theme.typography.body)))
            .child(page)
            .children(self.dialog_element())
    }
}
