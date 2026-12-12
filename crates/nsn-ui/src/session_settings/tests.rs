use nsn_core::{CredentialKind, Osc52Policy, ProfileSettings, SessionProtocol};

use super::*;

fn session() -> SavedSession {
    SavedSession {
        id: "s".into(),
        name: "Core".into(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some("core".into()),
        port: None,
        credential_profile_id: Some("p".into()),
        credential_override_id: None,
        jump_host_id: None,
        jump_session_id: None,
        jump_direct: false,
        cli_flavour: None,
        sftp_start_path: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: None,
        local_echo: false,
        auto_reconnect: false,
        reconnect_delay: None,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        console_protocol: None,
        console_profile_id: None,
        console_legacy_algorithms: false,
        telnet_auto_login: false,
        serial_device: None,
        serial_baud_rate: None,
        serial_data_bits: None,

        serial_parity: None,

        serial_stop_bits: None,
        serial_flow_control: None,

        legacy_algorithms: false,
        keepalive_seconds: None,
        auto_commands: None,
        osc52_policy: Osc52Policy::Disabled,
        log_to_file: false,
        record: false,
        agent_forwarding: false,
        favorite: false,
        created_at: 0,
        updated_at: 0,
    }
}

fn profile(settings: ProfileSettings) -> CredentialProfile {
    CredentialProfile {
        id: "p".into(),
        name: "Staging".into(),
        kind: CredentialKind::Agent,
        username: None,
        vault_record_id: None,
        snmp_version: None,
        snmp_community_record_id: None,
        auto_commands: None,
        jump_host_id: None,
        jump_session_id: None,
        certificate_public_key: None,
        settings,
        created_at: 0,
        updated_at: 0,
    }
}

fn application() -> Application {
    Application {
        scrollback_lines: 10_000,
        font_family: String::new(),
        font_size: 14,
        theme_id: String::new(),
        keepalive_seconds: 30,
        connect_timeout_seconds: 30,
    }
}

#[test]
fn the_session_wins_then_the_profile_then_the_application() {
    for (session_value, profile_value, expected, origin) in [
        (Some(1), Some(2), 1, Origin::Session),
        (Some(1), None, 1, Origin::Session),
        (None, Some(2), 2, Origin::Profile),
        (None, None, 3, Origin::Application),
    ] {
        assert_eq!(
            resolve(session_value.as_ref(), profile_value.as_ref(), &3),
            Resolved {
                value: expected,
                origin
            }
        );
    }
}

#[test]
fn every_value_resolves_through_the_three_levels_with_each_set_and_unset() {
    let app = application();
    // Nothing set: the application's values.
    let none = effective(&session(), None, &app);
    assert_eq!(none.scrollback_lines.value, 10_000);
    assert_eq!(none.font_size.origin, Origin::Application);
    assert_eq!(none.keepalive_seconds.value, 30);
    assert!(!none.local_echo);
    assert!(!none.auto_reconnect);
    // Nothing sets the delay, so the built-in 5 s stands.
    assert_eq!(none.reconnect_delay.value, DEFAULT_RECONNECT_DELAY);
    assert_eq!(none.reconnect_delay.origin, Origin::Application);

    // The profile sets everything: it fills what the session leaves empty.
    let profile = profile(ProfileSettings {
        default_port: Some(2222),
        keepalive_seconds: Some(0),
        connect_timeout_seconds: Some(10),
        terminal_theme_id: Some("dracula".into()),
        font_family: Some("Menlo".into()),
        font_size: Some(12),
        scrollback_lines: Some(500),
        local_echo: true,
        auto_reconnect: true,
        reconnect_delay: Some(20),
    });
    let inherited = effective(&session(), Some(&profile), &app);
    assert_eq!(inherited.scrollback_lines.value, 500);
    assert_eq!(inherited.scrollback_lines.origin, Origin::Profile);
    assert_eq!(inherited.font_family.value, "Menlo");
    assert_eq!(inherited.font_size.value, 12);
    assert_eq!(inherited.theme_id.value, "dracula");
    assert_eq!(inherited.keepalive_seconds.value, 0);
    assert!(inherited.local_echo);
    assert!(inherited.auto_reconnect);
    assert_eq!(inherited.reconnect_delay.value, 20);
    assert_eq!(inherited.reconnect_delay.origin, Origin::Profile);

    // The session sets everything: its values win.
    let own = SavedSession {
        scrollback_lines: Some(2_000),
        font_family: Some("Hack".into()),
        font_size: Some(20),
        terminal_theme_id: Some("monokai".into()),
        keepalive_seconds: Some(60),
        ..session()
    };
    let chosen = effective(&own, Some(&profile), &app);
    assert_eq!(chosen.scrollback_lines.value, 2_000);
    assert_eq!(chosen.scrollback_lines.origin, Origin::Session);
    assert_eq!(chosen.font_family.value, "Hack");
    assert_eq!(chosen.font_size.value, 20);
    assert_eq!(chosen.theme_id.value, "monokai");
    assert_eq!(chosen.keepalive_seconds.value, 60);

    // Some at one level, some at another.
    let mixed = SavedSession {
        font_size: Some(18),
        ..session()
    };
    let only_scrollback = self::profile(ProfileSettings {
        scrollback_lines: Some(700),
        ..ProfileSettings::default()
    });
    let result = effective(&mixed, Some(&only_scrollback), &app);
    assert_eq!(result.font_size.origin, Origin::Session);
    assert_eq!(result.scrollback_lines.origin, Origin::Profile);
    assert_eq!(result.keepalive_seconds.origin, Origin::Application);
}

#[test]
fn a_session_may_switch_keepalive_off_over_a_profile_that_sets_it() {
    let profile = profile(ProfileSettings {
        keepalive_seconds: Some(45),
        ..ProfileSettings::default()
    });
    let off = SavedSession {
        keepalive_seconds: Some(0),
        ..session()
    };
    assert_eq!(
        effective(&off, Some(&profile), &application())
            .keepalive_seconds
            .value,
        0
    );
}

#[test]
fn unset_fields_say_where_their_value_comes_from() {
    let app = application();
    let plain = labels(None, &app);
    assert_eq!(plain.scrollback, "Default (from Settings: 10 000)");
    assert_eq!(plain.port, "Default (from Settings: 22)");
    assert_eq!(plain.keepalive, "Default (from Settings: 30 s)");
    assert_eq!(plain.font_family, "Default (from Settings: system default)");
    assert_eq!(
        plain.theme,
        "Default (from Settings: the application's colours)"
    );

    let staging = profile(ProfileSettings {
        default_port: Some(2222),
        keepalive_seconds: Some(0),
        scrollback_lines: Some(50_000),
        terminal_theme_id: Some("dracula".into()),
        font_family: Some("Menlo".into()),
        font_size: Some(12),
        ..ProfileSettings::default()
    });
    let inherited = labels(Some(&staging), &app);
    assert_eq!(inherited.scrollback, "Default (from Staging: 50 000)");
    assert_eq!(inherited.port, "Default (from Staging: 2222)");
    assert_eq!(inherited.keepalive, "Default (from Staging: off)");
    assert_eq!(inherited.theme, "Default (from Staging: Dracula)");
    assert_eq!(inherited.font_family, "Default (from Staging: Menlo)");
    assert_eq!(inherited.font_size, "Default (from Staging: 12)");
    // The profile leaves the timeout alone, so the setting supplies it.
    assert_eq!(inherited.connect_timeout, "Default (from Settings: 30 s)");
}

#[test]
fn numbers_are_grouped_in_threes() {
    for (number, text) in [
        (0, "0"),
        (999, "999"),
        (1_000, "1 000"),
        (10_000, "10 000"),
        (100_000, "100 000"),
        (1_234_567, "1 234 567"),
        (-1_000, "-1 000"),
    ] {
        assert_eq!(group_digits(number), text);
    }
}

#[test]
fn auto_commands_round_trip_and_fall_back_from_the_session_to_the_profile() {
    let commands = vec!["terminal length 0".to_owned(), "show clock".to_owned()];
    let stored = encode_auto_commands(&commands);
    assert_eq!(parse_auto_commands(stored.as_deref()), commands);
    assert_eq!(encode_auto_commands(&[]), None);
    assert_eq!(parse_auto_commands(None).len(), 0);
    assert_eq!(parse_auto_commands(Some("not json")).len(), 0);

    let with_commands = CredentialProfile {
        auto_commands: encode_auto_commands(&["enable".to_owned()]),
        ..profile(ProfileSettings::default())
    };
    assert_eq!(
        auto_commands(&session(), Some(&with_commands)),
        ["enable".to_owned()]
    );
    let own = SavedSession {
        auto_commands: stored,
        ..session()
    };
    assert_eq!(auto_commands(&own, Some(&with_commands)), commands);
    assert_eq!(auto_commands(&session(), None).len(), 0);
}

#[test]
fn a_prompt_ends_in_one_of_four_characters_once_space_is_trimmed() {
    for prompt in [
        "router>",
        "router# ",
        "user@host:~$",
        "host% \t",
        "R1(config)#",
    ] {
        assert!(ends_in_prompt(prompt), "{prompt}");
    }
    for line in ["", "   ", "Password:", "Last login: Mon", "banner."] {
        assert!(!ends_in_prompt(line), "{line}");
    }
}

#[test]
fn local_echo_shows_what_was_typed_and_nothing_that_moves_the_cursor() {
    assert_eq!(local_echo_bytes(b"show"), b"show");
    assert_eq!(local_echo_bytes(b"\r"), b"\r\n");
    assert_eq!(local_echo_bytes(&[0x7f]), b"\x08 \x08");
    // An arrow key is an escape sequence, not text.
    assert_eq!(local_echo_bytes(b"\x1b[A"), b"");
    assert_eq!(local_echo_bytes(b"\x1b[1;5C"), b"");
    assert_eq!(local_echo_bytes(b"\x1bOP"), b"");
    // Tab and other controls are not echoed.
    assert_eq!(local_echo_bytes(b"\t\x03"), b"");
    // A typed non-ASCII character passes through.
    assert_eq!(local_echo_bytes("é".as_bytes()), "é".as_bytes());
}

#[test]
fn either_the_session_or_the_profile_turns_local_echo_on() {
    let on = profile(ProfileSettings {
        local_echo: true,
        ..ProfileSettings::default()
    });
    let off = profile(ProfileSettings::default());
    let echoing = SavedSession {
        local_echo: true,
        ..session()
    };
    assert!(local_echo(&session(), Some(&on)));
    assert!(local_echo(&echoing, Some(&off)));
    assert!(local_echo(&echoing, None));
    assert!(!local_echo(&session(), Some(&off)));
    assert!(!local_echo(&session(), None));
}
