use std::collections::BTreeSet;
use std::rc::Rc;

use super::*;
use crate::skin::{ActionSet, shortcut};

/// Every action the application can have.
fn everything(skin: Skin) -> ActionSet {
    ActionSet::local_shell(skin, true)
        .with_clipboard_history()
        .with_sessions()
        .with_snippets()
        .with_settings()
        .with_host_keys()
        .with_windows()
        .with_vault()
}

fn registry(skin: Skin) -> Rc<Registry> {
    Rc::new(Registry::new(skin, &everything(skin)))
}

fn stored(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn every_key_is_declared_once_on_every_skin() {
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        let registry = Registry::new(skin, &everything(skin));
        let mut keys = BTreeSet::new();
        for setting in registry.all() {
            assert!(
                keys.insert(setting.key.to_string()),
                "{} is declared twice on {skin:?}",
                setting.key
            );
            assert!(!setting.label.is_empty(), "{} has no label", setting.key);
            assert!(!setting.group.is_empty(), "{} has no group", setting.key);
        }
        // Another skin's shortcuts are not this skin's settings.
        let other = if skin == Skin::MacOs {
            "keyboard.gnome."
        } else {
            "keyboard.macos."
        };
        assert!(keys.iter().all(|key| !key.starts_with(other)));
    }
}

#[test]
fn every_default_is_a_value_its_declaration_reads() {
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        for setting in Registry::new(skin, &everything(skin)).all() {
            assert_eq!(
                setting.parse(&setting.default.encode()),
                Ok(setting.default.clone()),
                "{}",
                setting.key
            );
        }
    }
}

#[test]
fn the_documented_defaults() {
    let settings = Settings::defaults(registry(Skin::MacOs));
    assert!(settings.flag(keys::RESTORE_WINDOWS));
    assert!(settings.flag(keys::PALETTE_BUTTON));
    assert_eq!(settings.number(keys::FONT_SIZE), 14);
    assert_eq!(settings.text(keys::FONT_FAMILY), "");
    assert_eq!(settings.text(keys::FONT_WEIGHT), "normal");
    assert_eq!(settings.number(keys::SCROLLBACK), 10_000);
    assert!(!settings.flag(keys::COPY_ON_SELECT));
    assert!(settings.flag(keys::MIDDLE_CLICK_PASTE));
    assert_eq!(settings.text(keys::RIGHT_CLICK), "menu");
    assert_eq!(settings.text(keys::CURSOR_STYLE), "block");
    assert!(!settings.flag(keys::CURSOR_BLINK));
    assert_eq!(settings.text(keys::BELL), "visual");
    assert_eq!(settings.app_theme(), AppTheme::System);
    assert_eq!(settings.terminal_theme(), None);
    assert_eq!(settings.number(keys::CLIPS_MAX_COUNT), 200);
    assert_eq!(settings.number(keys::CLIPS_MAX_AGE_DAYS), 30);
    assert_eq!(settings.idle_lock_minutes(), Some(15));
    assert_eq!(settings.shortcuts(), crate::skin::UserShortcuts::default());
    // The integrations start unconfigured, so their sources stay quiet.
    assert_eq!(settings.text(enrichment::CRAWLER_URL), "");
    assert_eq!(settings.text(enrichment::NETBOX_URL), "");
    assert_eq!(settings.text(enrichment::NETBOX_API_TOKEN), "");
}

#[test]
fn an_address_reads_only_as_an_http_or_https_url_and_a_token_as_text() {
    let registry = registry(Skin::MacOs);
    let url = registry.get(enrichment::CRAWLER_URL).expect("declared");
    assert_eq!(
        url.parse("https://netbox.example/"),
        Ok(Value::Text("https://netbox.example".to_owned()))
    );
    assert_eq!(url.parse(""), Ok(Value::Text(String::new())));
    assert!(url.parse("ftp://netbox.example").is_err());
    assert!(url.parse("not a url").is_err());
    assert!(url.parse("https://two words.example").is_err());
    let token = registry
        .get(enrichment::NETBOX_API_TOKEN)
        .expect("declared");
    // A token is any text: it carries no scheme to check.
    assert_eq!(
        token.parse("tok0_live_read only"),
        Ok(Value::Text("tok0_live_read only".to_owned()))
    );
}

#[test]
fn an_invalid_stored_value_reads_as_the_default_and_others_still_apply() {
    let settings = Settings::from_stored(
        registry(Skin::Gnome),
        stored(&[
            (keys::FONT_SIZE, "99"),
            (keys::COPY_ON_SELECT, "yes"),
            (keys::BELL, "beep"),
            (keys::TERMINAL_THEME, "neon"),
            (keys::CUSTOM_THEME, "{not json"),
            (keys::CURSOR_STYLE, "underline"),
            (keys::IDLE_LOCK_MINUTES, "0"),
            ("sessions.recents", "a\nb"),
        ]),
    );
    assert_eq!(settings.number(keys::FONT_SIZE), 14);
    assert!(!settings.flag(keys::COPY_ON_SELECT));
    assert_eq!(settings.text(keys::BELL), "visual");
    assert_eq!(settings.terminal_theme(), None);
    assert_eq!(settings.custom_theme(), None);
    assert_eq!(settings.text(keys::CURSOR_STYLE), "underline");
    assert_eq!(settings.idle_lock_minutes(), None);
    let size = settings.registry().get(keys::FONT_SIZE).expect("declared");
    assert!(settings.is_stored(size));
    assert!(!settings.is_changed(size));
    // Rows nothing declares belong to someone else and read as nothing here.
    assert_eq!(settings.get("sessions.recents"), None);
}

#[test]
fn values_are_checked_against_their_kind() {
    let registry = Registry::new(Skin::MacOs, &everything(Skin::MacOs));
    let size = registry.get(keys::FONT_SIZE).expect("declared");
    assert_eq!(size.parse(" 16 "), Ok(Value::Int(16)));
    assert!(size.parse("7").expect_err("too small").contains("8 to 32"));
    let bell = registry.get(keys::BELL).expect("declared");
    assert_eq!(bell.parse("none"), Ok(Value::Text("none".to_owned())));
    let theme = registry.get(keys::TERMINAL_THEME).expect("declared");
    for id in ["", "custom", "dracula", "netstacks-light"] {
        assert!(theme.parse(id).is_ok(), "{id}");
    }
    let custom = registry.get(keys::CUSTOM_THEME).expect("declared");
    assert!(custom.parse(r##"{"red":"#ff0000"}"##).is_ok());
    assert!(custom.parse(r#"{"red":"red"}"#).is_err());
    let chord = registry
        .chord(ChromeAction::NewTab)
        .expect("New Tab is rebindable");
    assert!(chord.parse("cmd-shift-y").is_ok());
    assert!(chord.parse("").is_ok());
    assert!(chord.parse("cmd--x-y").is_err());
}

#[test]
fn a_chosen_theme_and_custom_theme_read_through() {
    let settings = Settings::from_stored(
        registry(Skin::MacOs),
        stored(&[
            (keys::TERMINAL_THEME, "custom"),
            (
                keys::CUSTOM_THEME,
                r##"{"name":"Mine","background":"#000000"}"##,
            ),
            (keys::APP_THEME, "light"),
        ]),
    );
    let theme = settings.terminal_theme().expect("the custom theme");
    assert_eq!(theme.name, "Mine");
    assert_eq!(settings.app_theme(), AppTheme::Light);
    let dracula = Settings::from_stored(
        registry(Skin::MacOs),
        stored(&[(keys::TERMINAL_THEME, "dracula")]),
    );
    assert_eq!(
        dracula.terminal_theme().map(|theme| theme.id),
        Some("dracula".to_owned())
    );
}

#[test]
fn keyboard_declarations_cover_the_rebindable_menu_actions_with_the_table_defaults() {
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        let registry = Registry::new(skin, &everything(skin));
        let declared = registry
            .section(Section::Keyboard)
            .map(|setting| match setting.kind {
                Kind::Chord(action) => action,
                _ => panic!("{} is not a chord", setting.key),
            })
            .collect::<Vec<_>>();
        for (_, sections) in menu_plan() {
            for action in sections.into_iter().flatten() {
                assert_eq!(
                    declared.contains(&action),
                    action.rebindable() && everything(skin).contains(action),
                    "{action:?} on {skin:?}"
                );
            }
        }
        let new_tab = registry.chord(ChromeAction::NewTab).expect("declared");
        assert_eq!(
            new_tab.default.as_text(),
            shortcut(ChromeAction::NewTab, skin).expect("a chord").gpui
        );
        assert_eq!(
            new_tab.key.as_ref(),
            format!("keyboard.{}.NewTab", skin_key(skin))
        );
        let settings_chord = registry.chord(ChromeAction::Settings).expect("declared");
        assert_eq!(settings_chord.group, "Application");
    }
}

#[test]
fn chosen_chords_become_the_users_shortcuts_and_an_empty_one_takes_the_chord_away() {
    let registry = registry(Skin::MacOs);
    let key = |action| chord_key(action, Skin::MacOs).expect("a key");
    let settings = Settings::from_stored(
        Rc::clone(&registry),
        vec![
            (key(ChromeAction::NewTab), "cmd-shift-y".to_owned()),
            (key(ChromeAction::Find), String::new()),
            (key(ChromeAction::ToggleSidebar), "cmd-b".to_owned()),
        ],
    );
    let shortcuts = settings.shortcuts();
    let new_tab = shortcuts
        .chord(ChromeAction::NewTab, Skin::MacOs)
        .expect("a chord");
    assert_eq!(new_tab.gpui, "shift-cmd-y");
    // Shift and Command, in the order macOS prints them, then the key.
    assert!(new_tab.display.ends_with('Y'));
    assert_eq!(new_tab.display.chars().count(), 3);
    assert_eq!(shortcuts.chord(ChromeAction::Find, Skin::MacOs), None);
    assert!(shortcuts.is_changed(ChromeAction::Find));
    // A stored default is no change.
    assert!(!shortcuts.is_changed(ChromeAction::ToggleSidebar));
    let actions = ActionSet::local_shell(Skin::MacOs, true);
    assert_eq!(
        shortcuts.conflict(ChromeAction::Find, &new_tab, Skin::MacOs, &actions),
        Some(ChromeAction::NewTab)
    );
}

#[test]
fn search_finds_settings_across_sections_by_label_help_and_keywords() {
    let registry = Registry::new(Skin::Windows11, &everything(Skin::Windows11));
    let keys_of = |query: &str| {
        registry
            .search(query)
            .into_iter()
            .map(|setting| setting.key.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(keys_of("bell"), vec![keys::BELL.to_owned()]);
    let clipboard = keys_of("clipboard");
    assert!(clipboard.contains(&keys::COPY_ON_SELECT.to_owned()));
    assert!(clipboard.contains(&keys::CLIPS_MAX_COUNT.to_owned()));
    assert!(keys_of("FONT size").contains(&keys::FONT_SIZE.to_owned()));
    assert!(keys_of("dark mode").contains(&keys::APP_THEME.to_owned()));
    assert!(
        keys_of("new tab")
            .iter()
            .any(|key| key.ends_with(".NewTab"))
    );
    assert_eq!(keys_of(""), Vec::<String>::new());
    assert_eq!(keys_of("nothing like this"), Vec::<String>::new());
}

#[test]
fn sections_round_trip_their_ids() {
    for section in Section::ALL {
        assert_eq!(Section::from_id(section.id()), Some(section));
        assert_ne!(section.keywords().len(), 0);
    }
    assert_eq!(Section::from_id("nowhere"), None);
}

#[test]
fn an_action_the_application_does_not_have_has_no_shortcut_setting() {
    let without_vault = Registry::new(Skin::Gnome, &ActionSet::local_shell(Skin::Gnome, false));
    assert!(without_vault.chord(ChromeAction::NewTab).is_some());
    assert!(without_vault.chord(ChromeAction::LockVault).is_none());
    assert!(
        Registry::new(Skin::Gnome, &everything(Skin::Gnome))
            .chord(ChromeAction::LockVault)
            .is_some()
    );
}

#[test]
fn window_opacity_shows_only_where_the_window_has_a_material() {
    for skin in [Skin::MacOs, Skin::Windows11] {
        assert!(registry(skin).get(keys::WINDOW_OPACITY).is_some());
    }
    let actions = everything(Skin::Gnome);
    assert!(
        Registry::new(Skin::Gnome, &actions)
            .get(keys::WINDOW_OPACITY)
            .is_none(),
        "GNOME off COSMIC has no material"
    );
    let cosmic = Registry::on_desktop(Skin::Gnome, &actions, true);
    assert!(cosmic.get(keys::WINDOW_OPACITY).is_some());
    assert!(cosmic.get(keys::TRANSLUCENT_PANELS).is_none());
}

#[test]
fn window_opacity_reads_auto_or_a_step_in_range_and_nothing_else() {
    let registry = registry(Skin::MacOs);
    let setting = registry.get(keys::WINDOW_OPACITY).expect("declared");
    let auto = Value::Text("auto".to_owned());
    assert_eq!(setting.default, auto);
    assert_eq!(setting.parse(""), Ok(auto.clone()));
    assert_eq!(setting.parse("auto"), Ok(auto.clone()));
    assert_eq!(setting.parse("50"), Ok(Value::Int(50)));
    assert_eq!(setting.parse("100"), Ok(Value::Int(100)));
    for refused in ["49", "101", "72", "wide"] {
        assert!(setting.parse(refused).is_err(), "{refused}");
    }
    let read = |stored: &str| {
        let settings = Settings::from_stored(Rc::clone(&registry), stored_pairs(stored));
        (settings.window_opacity(), settings.window_alpha())
    };
    assert_eq!(read("75"), (Some(75), Some(191)));
    assert_eq!(read("100"), (Some(100), Some(255)));
    assert_eq!(read("50"), (Some(50), Some(128)));
    assert_eq!(read("150"), (None, None), "out of range reads as auto");
    assert_eq!(read("auto"), (None, None));
}

fn stored_pairs(value: &str) -> Vec<(String, String)> {
    stored(&[(keys::WINDOW_OPACITY, value)])
}

#[test]
fn hostname_display_is_off_until_enabled_and_strips_in_order() {
    let off = Settings::from_stored(
        registry(Skin::Gnome),
        stored(&[(keys::HOSTNAME_PATTERNS, "\\.example\\.com$")]),
    );
    assert_eq!(
        off.hostname_strip().apply("core.example.com"),
        "core.example.com"
    );
    let on = Settings::from_stored(
        registry(Skin::Gnome),
        stored(&[
            (keys::HOSTNAME_STRIP, "true"),
            (keys::HOSTNAME_PATTERNS, "\\.example\\.com$\n^lab-"),
        ]),
    );
    assert_eq!(on.hostname_strip().apply("lab-core.example.com"), "core");
}

#[test]
fn the_text_size_and_interface_font_default_to_the_skins_own() {
    let settings = Settings::defaults(registry(Skin::MacOs));
    assert_eq!(settings.text_scale(), 100);
    assert_eq!(settings.ui_font(), "");
    let large = Settings::from_stored(
        registry(Skin::MacOs),
        stored(&[(keys::TEXT_SIZE, "large"), (keys::UI_FONT, "Inter")]),
    );
    assert_eq!(large.text_scale(), 115);
    assert_eq!(large.ui_font(), "Inter");
}
