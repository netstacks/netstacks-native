//! Workspace state and the remaining settings (`docs/11` M2-T14): the
//! palette's history between runs, its settings, trusted-host and layout
//! hits, the Tools menu, text size and the status line.

use std::rc::Rc;

use gpui::TestAppContext;
use nsn_backend::{PALETTE_HISTORY_KEY, SavedLayoutInfo};
use nsn_core::{HostKeyFingerprint, HostKeyRecord, HostKeySource as TrustSource};
use nsn_ui::palette::{self, Group, History, ItemKey, LAYOUT_LABEL};
use nsn_ui::settings::{Registry, Section, Served, keys, text_scale_percent};
use nsn_ui::skin::{ActionSet, ActionState, ChromeAction, menu_tree};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::workspace_source::{FakeWorkspaceSource, WorkspaceSource};

const SKINS: [Skin; 3] = [Skin::MacOs, Skin::Windows11, Skin::Gnome];

fn host_key(host: &str, port: i64) -> HostKeyRecord {
    HostKeyRecord {
        endpoint_host: host.to_owned(),
        endpoint_port: port,
        key_type: "ssh-ed25519".to_owned(),
        public_key: b"AAA".to_vec(),
        fingerprint_sha256: HostKeyFingerprint::new("SHA256:AAA".to_owned()),
        first_seen: 1_764_460_800,
        last_seen: 1_764_460_800,
        source: TrustSource::FirstUse,
    }
}

fn everything(skin: Skin) -> ActionSet {
    ActionSet::local_shell(skin, false)
        .with_settings()
        .with_sessions()
        .with_host_keys()
        .with_recordings()
        .with_session_logs()
        .with_mapped_keys()
        .with_workspace()
}

// ----- the history between runs ---------------------------------------------

#[test]
fn only_commands_and_sessions_are_written_to_the_history() {
    for key in [
        ItemKey::SettingsPage(Section::General),
        ItemKey::Setting(keys::TEXT_SIZE.to_owned()),
        ItemKey::TrustedHost("10.0.0.1:22".to_owned()),
        ItemKey::Layout("layout-1".to_owned()),
    ] {
        assert_eq!(key.persisted(), None, "{key:?} is not kept");
    }
    let session = ItemKey::Session("s1".to_owned());
    assert_eq!(session.persisted().as_deref(), Some("session:s1"));
    assert_eq!(ItemKey::from_persisted("session:s1"), Some(session));
    let action = ItemKey::Action(ChromeAction::CloseTab);
    let stored = action.persisted().expect("a command is kept");
    assert_eq!(ItemKey::from_persisted(&stored), Some(action));
    assert_eq!(ItemKey::from_persisted("typed text"), None);
}

#[gpui::test]
fn the_history_is_bounded_and_survives_a_restart(cx: &mut TestAppContext) {
    let source = FakeWorkspaceSource::new();
    let stored = cx.update(|app| {
        app.set_global(History::default());
        for index in 0..60 {
            History::record(app, ItemKey::Session(format!("s{index}")));
        }
        History::record(app, ItemKey::Action(ChromeAction::CloseTab));
        History::encoded(app)
    });
    let list: Vec<String> = serde_json::from_str(&stored).expect("a list");
    assert_eq!(list.len(), 50, "the last 50 are kept");
    assert_eq!(
        list[0],
        ItemKey::Action(ChromeAction::CloseTab).persisted().unwrap()
    );
    assert!(!stored.contains("typed"), "no typed text is kept");
    source.keep(PALETTE_HISTORY_KEY, &stored);

    // A new run starts with nothing, reads the state and ranks as before.
    cx.update(|app| app.set_global(History::default()));
    let kept = source.kept(PALETTE_HISTORY_KEY).expect("kept");
    cx.update(|app| History::restore(app, &kept));
    let again = cx.update(|app| History::encoded(app));
    assert_eq!(again, stored);
}

#[gpui::test]
fn a_garbled_history_is_ignored(cx: &mut TestAppContext) {
    cx.update(|app| {
        app.set_global(History::default());
        History::restore(app, "not json");
        assert_eq!(History::encoded(app), "[]");
        History::restore(app, "[\"nonsense\",\"session:s9\"]");
        assert_eq!(History::encoded(app), "[\"session:s9\"]");
    });
}

// ----- settings, trusted hosts and layouts in the palette --------------------

#[test]
fn the_palette_finds_settings_rows_and_only_the_pages_that_exist() {
    let skin = Skin::Gnome;
    let registry = Registry::new(skin, &everything(skin));
    let served = Served {
        host_keys: true,
        ..Served::default()
    };
    let items = palette::settings(&registry, served);
    let labels: Vec<_> = items.iter().map(|item| item.label.to_string()).collect();
    assert!(
        labels.iter().any(|label| label == "Text size"),
        "{labels:?}"
    );
    assert!(labels.iter().any(|label| label == "Show status bar"));
    assert!(labels.iter().any(|label| label == "Trusted Hosts"));
    assert!(
        !labels.iter().any(|label| label == "Recordings"),
        "not served"
    );
    assert!(items.iter().all(|item| item.group == Group::Settings));
    let text_size = items
        .iter()
        .find(|item| item.label == "Text size")
        .expect("the row");
    assert_eq!(text_size.key, ItemKey::Setting(keys::TEXT_SIZE.to_owned()));
}

#[test]
fn trusted_hosts_are_listed_once_per_endpoint() {
    let items = palette::trusted_hosts(&[
        host_key("10.0.0.1", 22),
        host_key("10.0.0.1", 22),
        host_key("10.0.0.2", 2222),
    ]);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].key, ItemKey::TrustedHost("10.0.0.1:22".to_owned()));
    assert_eq!(
        items[1].key,
        ItemKey::TrustedHost("10.0.0.2:2222".to_owned())
    );
    assert!(items.iter().all(|item| item.group == Group::TrustedHosts));
}

#[test]
fn saved_layouts_are_rows_that_open_a_layout() {
    let items = palette::layouts(&[SavedLayoutInfo {
        id: "layout-1".to_owned(),
        name: "Core site".to_owned(),
        updated_at: 1,
    }]);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, format!("{LAYOUT_LABEL}Core site"));
    assert_eq!(items[0].key, ItemKey::Layout("layout-1".to_owned()));
}

// ----- the Tools menu ---------------------------------------------------------

#[test]
fn the_tools_menu_lists_its_five_entries_on_every_skin() {
    for skin in SKINS {
        let actions = everything(skin);
        let state = ActionState::new(actions, |_| true);
        let tree = menu_tree(&state, skin);
        let tools = tree
            .iter()
            .find(|group| group.name == "Tools")
            .unwrap_or_else(|| panic!("a Tools menu on {skin:?}"));
        let labels: Vec<_> = tools
            .items
            .iter()
            .map(|item| item.label.to_string())
            .collect();
        assert_eq!(
            labels,
            [
                "Mapped Keys…",
                "Trusted Host Keys…",
                "Recordings…",
                "Session Logs…",
                "Saved Layouts…"
            ],
            "{skin:?}"
        );
        let window = tree
            .iter()
            .find(|group| group.name == "Window")
            .expect("Window");
        let window: Vec<_> = window
            .items
            .iter()
            .map(|item| item.label.to_string())
            .collect();
        assert!(window.contains(&"Save Layout…".to_owned()), "{skin:?}");
        assert!(window.contains(&"Open Layout…".to_owned()), "{skin:?}");
    }
}

#[test]
fn a_backend_without_workspace_state_hides_the_layout_commands() {
    let actions = ActionSet::local_shell(Skin::Gnome, false);
    for hidden in [
        ChromeAction::SaveLayout,
        ChromeAction::OpenLayout,
        ChromeAction::SavedLayoutsSettings,
    ] {
        assert!(!actions.contains(hidden), "{hidden:?}");
    }
}

// ----- text size ---------------------------------------------------------------

#[test]
fn text_size_scales_the_type_tokens_and_default_changes_nothing() {
    for skin in SKINS {
        let base = tokens(skin, Theme::dark());
        assert_eq!(text_scale_percent("default"), 100);
        assert_eq!(base.with_text_scale(100), base);
        let (small, large) = (
            base.with_text_scale(text_scale_percent("small")),
            base.with_text_scale(text_scale_percent("large")),
        );
        for (shrunk, normal, grown) in [
            (
                small.typography.body,
                base.typography.body,
                large.typography.body,
            ),
            (
                small.typography.caption,
                base.typography.caption,
                large.typography.caption,
            ),
            (
                small.typography.title,
                base.typography.title,
                large.typography.title,
            ),
            (
                small.typography.heading,
                base.typography.heading,
                large.typography.heading,
            ),
        ] {
            assert!(shrunk < normal && normal < grown, "{skin:?}");
        }
        // Spacing and control sizes stay as they are.
        assert_eq!(small.spacing, base.spacing);
        assert_eq!(large.size, base.size);
    }
}

#[test]
fn the_interface_font_leads_the_skins_own_and_empty_changes_nothing() {
    let base = tokens(Skin::Gnome, Theme::dark());
    assert_eq!(base.with_ui_font(""), base);
    let chosen = base.with_ui_font("Inter");
    assert_eq!(chosen.typography.font_ui[0], "Inter");
    assert_eq!(&chosen.typography.font_ui[1..], base.typography.font_ui);
}

// ----- the state a backend keeps ---------------------------------------------------

#[tokio::test]
async fn layouts_are_saved_renamed_and_deleted_by_name() {
    let source: Rc<dyn WorkspaceSource> = Rc::new(FakeWorkspaceSource::new());
    let info = source
        .save_layout("Core site".to_owned(), "{}".to_owned())
        .await
        .unwrap()
        .unwrap();
    let again = source
        .save_layout("core site".to_owned(), "{}".to_owned())
        .await
        .unwrap();
    assert!(again.is_err(), "a name is kept once, in any case");
    source
        .rename_layout(&info.id, "Main site".to_owned())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        source.layouts().await.unwrap().unwrap()[0].name,
        "Main site"
    );
    source.delete_layout(&info.id).await.unwrap().unwrap();
    assert_eq!(source.layouts().await.unwrap().unwrap(), vec![]);
}
