# 05. Plan

> Status: draft 2026-11-29. Standalone parity first, then the enterprise client, which is gated on the controller's v1 (D-021) and on the controller work in `docs/04` §6. Milestones are vertical: each ships working features with tests, no placeholders (D-022 applies to this repository too). The toolkit is GPUI, pinned to a Zed revision (`docs/02-toolkit-decision.md`); the macOS VoiceOver check is due by M4, and egui is the fallback if it fails then.

## 1. Milestones

| Milestone | Scope | Exit evidence |
|---|---|---|
| **M0 Foundation** (this design, then 2 weeks) | Workspace, crates, lints, CI (fmt, clippy pedantic, tests, `cargo deny` licences, unsafe audit of dependencies), `nsn-core` types and errors, `nsn-store` schema v1 and migrations, `nsn-term` on alacritty_terminal with transcript tests, `nsn-ui` tokens, the three skins' shells, `Modal` and `Popover` with focus rules, `TerminalView` rendering the spike's 100 MB stream. | CI green on the three platforms; the six skin × theme snapshots; the modal keyboard tests (Enter never trusts); screen-reader session on each platform recorded in `docs/02` §4. |
| **M1 Connect** (4 weeks) | `nsn-ssh`: password, key, keyboard-interactive, agent, host-key decision channel, keepalive, resize; `nsn-vault` v1 with keychain remember; host-key store and both modals; saved sessions and folders in the sidebar; Quick connect; tabs, split panes, popout windows, window-state restore; find; copy and paste with hygiene; clipboard history; native menus and shortcuts per skin; session details and host-key popovers; status line. | A user can do a day's work on SSH devices. Canary test for secrets. vttest menus listed in `docs/01` §6.1 pass. |
| **M1.5 First-class terminal UI** (added 2026-11-30) | The old app's interaction layer for what exists (`docs/00` §16, `docs/10`): one action model feeding the menu bar, context menus and the command palette; terminal right-click, links, zoom, copy-on-select; tab and pane menus and drag; sidebar search, favorites, recent, multi-select, rename, drag and drop; snippets; the settings framework and window with every section whose feature exists. | The owner checks it on a Mac, and every M1.5 row of `docs/00` §16 is done or has a reason it moved. |
| **M2 Parity** (4 weeks) | Jump chains and forwards (local, remote, dynamic); SFTP tab with drag and drop; Telnet; console through terminal servers; serial; local shell tab; recordings and playback; session logs; highlight presets; hover enrichment (OUI bundled, DNS, ASN); Guard predicate and hold modal; command-safety warning; multi-send; auto-reconnect; terminal themes; settings window; importer from NetStacks Terminal (vault, sessions, settings, known_hosts); backup and seed; SecureCRT, PuTTY and OpenSSH config import. | Every Keep and Change row of `docs/00` §§2–7, 9, 11, 13 is checked off with a test or a recorded manual check. The importer round-trips a fixture of the old database. |
| **M3 Assistant and topology** (3 weeks) | `nsn-ai`: Anthropic, OpenAI-compatible, Ollama; sanitizer with the corpus gate; the assistant popover with proposals, read-only labels, preview; conversations and quick prompts; engineer profile and knowledge packs. Topology (owner, 2026-12-13): NetStacks discovers and owns the map and an off-the-shelf editor edits it, not a canvas of ours: stable-id model in the store, pure-Rust layout, export to draw.io (`.drawio`), SVG and PNG, open in draw.io, merge of re-discovery into the user's file, a read-only preview; live SNMP status (pure-Rust SNMP client: the evidence is in `docs/12`, the owner chose `snmp2`, behind `nsn-snmp`, on 2026-12-13); CLI and SNMP neighbour discovery; traceroute dialog (`docs/12`). | Sanitizer corpus: zero misses. Architecture test: no path from model output to `TerminalHandle::input`. |
| **M4 Release engineering** (2 weeks) | `cargo-packager` bundles; signing and notarization in CI; `nsn-update` with signed manifest and apply paths; crash-free soak (24 h of connected sessions); binary size, cold start and memory budgets measured per platform and recorded; accessibility re-check with VoiceOver, Narrator and Orca; documentation. | Signed builds for macOS (arm64, x86_64), Windows (x86_64, arm64), Linux (x86_64 deb and AppImage; arm64 deb). Budgets met or the overage recorded with a decision. **Standalone 1.0.** |
| **M5 Enterprise client** (gated: controller v1 shipped, D-021; G-00, G-01, G-11 delivered) | `nsn-backend-controller`: profiles, certificate pinning, sign-in flow with client tokens (T-02), capabilities (T-04), catalogue (devices, sites, groups), brokered terminal sessions over the stream (T-03), host keys for the controller backend, credential picker by metadata, Telnet and console targets (G-02), expiry and offline behaviour, org switch. Consumer contract tests in both CIs. | T-03 and T-04 acceptance on a lab controller; the terminal-contract consumer tests pass in the controller's CI; audit chain shows every session and line. |
| **M6 Enterprise parity** (after M5; needs G-03, G-08) | SFTP over the relay; recordings from observation batches; discovery launch and progress; topology from snapshots with views; credential validation; controller assistant (G-06) when it exists. | Every Controller or cap row of `docs/00` works against a lab controller or is hidden by capability with a test proving it is hidden. |

**Status, 2026-12-13.** M2 is at its stop line and waits for the owner's Mac check (`docs/11`). M3's packet is `docs/12`, approved by the owner on 2026-12-13; M3 is under way.

Standalone mode keeps working through M5 and M6 (T-05 spirit): the Local backend's tests and a standalone smoke run are in CI at every milestone exit.

### M1 exit evidence (2026-11-30)

Recorded by M1-T9 on the headless Linux host. Screenshots are under `docs/design/vttest/` and `docs/design/m1-evidence/`.

- **vttest 2.7:** menus 1, 2, 3, 8 and the colour tests (11.6) pass or behave as `alacritty_terminal` does; the table is in `docs/01` §6.1. The run found one real bug, fixed in this task: the terminal view swallowed mouse clicks and sent no report when a device enabled mouse tracking (vttest 11.8.5). Known gaps that match alacritty: no DECCOLM (132-column) mode, no DECSCNM, no British or DEC alternate-ROM character sets, no X10 mode 9, highlight tracking or DEC locator.
- **Real OpenSSH smoke:** OpenSSH 9.6 `sshd` as the current user on `127.0.0.1:22222` (temporary host key, `authorized_keys` and config, `UsePAM no`), driven through the real app with `xdotool`. Worked: create vault; credential profile with the private key imported into the vault; Quick connect with that profile; unknown host-key modal (fingerprint matched `ssh-keygen -l`) and Trust; command output; window resize (remote `stty size` went from `35 93` to `28 69`, matching the status line); `exit`, then Reconnect with no new prompt (key already trusted); then `sshd` restarted with a new host key: the "Host key changed" modal appeared with both fingerprints, Trust and connect stayed disabled until the first four characters after `SHA256:` were typed, and Cancel left the tab failed with Reconnect offered. `sshd` logged `Accepted publickey` for each connection. Password auth cannot be run against a user-level `sshd` (no PAM, no root), so it is covered by the in-process `russh` fixture tests in `nsn-ssh`. Agent auth was not run against OpenSSH; it is covered by the same fixture tests. Keepalive: the connection is configured with the default of 30 s and three misses (`nsn-ssh` `Keepalive`); it was not observed on the wire. Seen in passing: the host-key-changed modal clips its help text at a 700 px window height, and "Repeat the master password" is clipped in the create-vault dialog; both are cosmetic and not fixed here.
- **Canary:** `cargo test -p nsn-backend-local --test canary`: 2 passed. No secret marker reaches a log, a clip or the SQLite files; the smoke run's log has no password, passphrase or key text.
- **Local gates:** `cargo fmt --check`, `cargo clippy --all-targets -j3 -- -D warnings`, `cargo test -j3` (444 passed, 0 failed) and `cargo deny check` all exit 0.
- **CI:** blocked. The GitHub Actions budget is exhausted, so no run has happened since `d65fc3c`; the last green run is at `01b52a1` (M1-T5). No workflow was dispatched for this task, and the optional macOS test build was not made; the owner builds with `./terminal-dev.sh`.
- **Owed before M1 closes:**
  - The owner's macOS build and check with `./terminal-dev.sh` on the final `main`.
  - macOS and Windows CI, once the Actions budget returns (`gh run list`, `gh run view --log-failed`).
  - Windows keychain and Pageant runtime checks, and the macOS Keychain, on real hosts: create a vault with "Remember on this device", relaunch and unlock without the password; connect with Pageant running.
  - Screen-reader checks (VoiceOver, Narrator, Orca): deferred to M4 by the owner.

### M2 exit evidence (2026-12-12)

Recorded by M2-T18. It covers every Keep and Change row of `docs/00` §§2 to 7, 9, 11 and 13 whose Standalone column names a backend (rows that read n/a, "—" or Drop there are left out: session sharing, secure notes, certificates signed by the controller, `auto_accept_changed_keys`, i18n and the dirty-tab guard). Each row has the tests that prove it, a smoke run recorded under "Smoke runs" below, or the milestone that owns it (open question 1 of `docs/11`: those are not M2 gaps). Test paths are from the repository root; every test named here exists (checked with `grep -rn "fn <name>" crates`).

| `docs/00` | Row | Evidence |
|---|---|---|
| §2 | Saved sessions with folders, drag reorder | `crates/nsn-ui/tests/sessions.rs`: `a_new_session_is_saved_through_the_catalogue_and_shows_in_the_tree`, `editing_a_session_round_trips_its_fields`; `crates/nsn-ui/tests/sidebar.rs`: `dragging_a_session_between_rows_reorders_with_an_insertion_line`; `crates/nsn-backend-local/tests/backend.rs`: `catalogue_crud_round_trips_with_typed_patches` |
| §2 | Quick Connect | `crates/nsn-ui/tests/sessions.rs`: `quick_connect_opens_the_ad_hoc_target_with_its_user`, `quick_connect_opens_a_serial_target_when_serial_is_chosen` |
| §2 | Tab kinds | Terminal, Files and playback tabs and the settings window: `crates/nsn-ui/tests/files.rs`: `open_file_browser_opens_one_files_tab_per_session`; `crates/nsn-ui/tests/recordings.rs`: `a_recording_plays_pauses_with_space_and_stops`; `crates/nsn-ui/tests/menus.rs`: `settings_opens_the_settings_window_through_the_host`. The topology tab is M3 |
| §2 | Split panes | `crates/nsn-ui/tests/panes.rs`: `a_tab_splits_into_each_layout_and_the_new_pane_takes_the_keyboard`; `crates/nsn-ui/tests/tabs_panes.rs`: `dropping_a_tab_on_the_left_half_splits_with_it_first` |
| §2 | Tab groups and saved layouts | Layouts: `crates/nsn-ui/tests/workspace_state.rs`: `saved_layouts_are_rows_that_open_a_layout`; `crates/nsn-backend-local/tests/workspace.rs`: `a_layout_is_saved_listed_opened_renamed_and_deleted`. Groups are Dropped (open question 9) |
| §2 | Tab restore on relaunch | `crates/nsn-ui/tests/panes.rs`: `the_windows_are_saved_and_restored_disconnected`, `damaged_or_missing_layouts_start_a_fresh_window` |
| §2 | Popout terminal windows | `crates/nsn-ui/tests/panes.rs`: `a_tab_moves_to_a_new_window_with_its_sessions_still_running` |
| §2 | Auto-reconnect | `crates/nsn-ui/tests/reconnect.rs`: `a_lost_connection_reconnects_after_the_delay`, `a_failure_that_needs_the_user_stops_the_cycle`, `a_clean_exit_does_not_reconnect`; smoke run: reconnect after killing sshd |
| §2 | Multi-send | `crates/nsn-ui/tests/multisend.rs`: `typing_in_a_tab_that_is_on_reaches_the_others_that_are_on`, `proceed_anyway_sends_the_enter_to_every_tab`; smoke run: multi-send across two local shells |
| §3 | Terminal emulation on `alacritty_terminal` | `crates/nsn-term/tests/transcripts.rs`: `recorded_device_transcripts_render_expected_text`; `crates/nsn-term/tests/model.rs`: `resize_scroll_and_damage_remain_consistent`; vttest in "M1 exit evidence" |
| §3 | Local shell tab | `crates/nsn-backend-local/tests/backend.rs`: `a_local_shell_opens_through_the_trait_and_runs_to_exit`; `crates/nsn-term/src/local_shell.rs`: `options_set_child_terminal_environment` |
| §3 | Session recording and playback | `crates/nsn-backend-local/src/cast.rs`: `the_writer_writes_the_golden_file`, `no_input_event_is_written`; `crates/nsn-backend-local/src/recordings.rs`: `start_stop_rename_export_and_delete_round_trip`; `crates/nsn-ui/tests/recordings.rs`: `a_playback_tab_takes_no_input_and_records_nothing`; smoke run: recording and playback |
| §3 | Session logging | `crates/nsn-backend-local/src/session_log.rs`: `the_plain_format_writes_the_golden_file`, `the_raw_format_writes_the_golden_file`, `the_html_format_writes_the_golden_file`; `crates/nsn-ui/tests/session_logs.rs`: `starting_a_log_shows_in_the_modal_the_badge_and_the_details`; smoke run: session log formats |
| §3 | Output highlighting presets | `crates/nsn-term/src/highlight.rs`: `later_rules_override_only_specified_attributes`; `crates/nsn-ui/tests/highlighting.rs`: `import_preset_lists_every_rule_marks_duplicates_and_imports_the_chosen`, `a_tab_gets_the_global_rules_and_those_of_its_saved_session`; smoke run: Cisco highlight preset |
| §3 | Hover enrichment | `crates/nsn-backend-local/src/enrich/tests.rs`: `a_mac_gets_its_vendor_and_its_type`, `an_address_gets_its_ptr_records`; `crates/nsn-backend-local/src/enrich/oui.rs`: `the_bundled_table_is_complete_and_well_formed`; `crates/nsn-backend-local/src/enrich/cymru.rs`: `an_address_gets_its_origin_and_the_name_of_the_as`; `crates/nsn-ui/tests/enrichment.rs`: `the_card_opens_after_the_hover_delay_and_closes_when_the_pointer_leaves`; smoke run: enrichment popover. Whois is out of M2 (open question 7) |
| §3 | Session Guard | `crates/nsn-term/src/guard/live/tests.rs`: `enforce_holds_the_enter_and_send_anyway_sends_it`, `dry_run_sends_at_once_and_traces_what_enforce_would_hold`; `crates/nsn-backend-local/tests/backend.rs`: `enforce_mode_holds_a_shutdown_on_cisco_targets_before_sending`; `crates/nsn-ui/tests/command_safety.rs`: `a_guard_hold_opens_the_alert_and_send_anyway_answers_proceed`; smoke run: Guard Enforce over a replayed IOS-XE transcript. A real IOS-XE device is owed |
| §3 | Command-safety warning | `crates/nsn-term/src/safety.rs`: `the_table_has_twenty_two_patterns_ten_dangerous_and_twelve_warn`; `crates/nsn-ui/tests/command_safety.rs`: `a_dangerous_enter_is_withheld_and_the_alert_opens_on_cancel`, `escape_cancels_and_proceed_anyway_sends_the_enter`; smoke run: command warning on reload |
| §4 | SSH client | `crates/nsn-ssh/tests/client.rs`: `password_authentication_succeeds_and_streams_bytes`, `resize_reaches_the_server_as_window_change`; `crates/nsn-backend-local/tests/backend.rs`: `ssh_open_answers_the_host_key_and_password_prompts_through_session_events`; smoke run: SSH via jump |
| §4 | Password, keyboard-interactive, key and certificate auth | `crates/nsn-ssh/tests/client.rs`: `private_key_authentication_succeeds_and_fails`, `keyboard_interactive_surfaces_prompts_through_the_callback`, `encrypted_private_key_asks_for_its_passphrase`, `certificate_auth_succeeds_for_valid_cert_and_rejects_expired_or_untrusted_cert` |
| §4 | ssh-agent and agent forwarding | `crates/nsn-ssh/tests/client.rs`: `agent_signing_authenticates`, `missing_agent_is_a_rejected_method_not_a_crash`, `agent_forwarding_request_reaches_server_only_when_enabled` |
| §4 | Legacy algorithms switch | `crates/nsn-ssh/tests/client.rs`: `legacy_only_server_needs_the_switch`, `legacy_switch_does_not_weaken_a_modern_connection`; `crates/nsn-ssh/src/config.rs`: `modern_defaults_exclude_sha1_and_cbc` |
| §4 | Jump hosts | `crates/nsn-ssh/tests/client.rs`: `three_server_jump_chain_verifies_host_keys_in_hop_order_with_per_hop_credentials`, `cancelling_at_hop_two_closes_hop_one`; `crates/nsn-backend-local/tests/backend.rs`: `multi_hop_jump_chain_connects_through_local_backend_with_hop_labels_and_locked_vault_check`; smoke run: SSH via jump with prompts per hop |
| §4 | Keepalive | `crates/nsn-ssh/tests/client.rs`: `keepalive_closes_a_silent_peer_after_three_misses`; `crates/nsn-ssh/src/config.rs`: `keepalive_defaults_to_30_seconds_and_three_misses` |
| §4 | Local, remote and dynamic forwards | `crates/nsn-ssh/tests/client.rs`: `local_forward_echo_round_trip_and_non_loopback_bind_refused`, `remote_forward_echo_round_trip_and_cancel_on_stop`, `socks5_dynamic_forward_connects_ipv4_ipv6_and_domain_and_refuses_other_methods_and_cmds`; `crates/nsn-backend-local/tests/backend.rs`: `standalone_tunnels_prompt_host_key_share_connection_and_refuse_non_loopback`; smoke run: local, remote and dynamic forwards |
| §4 | Host-key TOFU with approval modal | `crates/nsn-backend-local/src/host_keys.rs`: `unknown_key_prompts_and_trust_is_stored_as_first_use`; `crates/nsn-ui/tests/connect.rs`: `unknown_host_key_opens_on_cancel_and_enter_cancels`, `a_changed_key_needs_the_typed_prefix_before_trust_works` |
| §4 | Bulk exec pool | `crates/nsn-backend-local/tests/backend.rs`: `each_target_ends_on_its_own_and_unfit_targets_are_left_out`, `at_most_ten_targets_run_at_once`, `an_untrusted_host_key_is_an_error_and_is_never_trusted`; `crates/nsn-ui/tests/broadcast.rs`: `execute_sends_the_command_and_timeout_to_every_target_and_opens_the_results` |
| §5 | Telnet with ECHO, SGA, TTYPE, NAWS | `crates/nsn-telnet/src/lib.rs`: `naws_is_sent_after_agreement_and_on_resize`, `the_q_method_never_loops`; `crates/nsn-backend-local/tests/backend.rs`: `telnet_session_connects_and_negotiates_without_commands_across_reads`, `telnet_auto_login_sends_each_credential_once_at_the_device_prompts`, `nsn_smoke_telnet_logs_in_at_busybox_telnetd_prompts`; smoke run: Telnet and `stty size` after a resize. Junos over Telnet is owed |
| §5 | Console through a terminal server | `crates/nsn-backend-local/tests/backend.rs`: `console_over_ssh_opens_the_shell_and_sends_the_wake_cr`; smoke run: console path. A real Cisco console is owed |
| §5 | Physical serial port | `crates/nsn-serial/src/tty.rs`: `open_settings_and_read_write_round_trip`, `break_is_applied_and_released_without_error`, `a_disconnect_is_reported`; `crates/nsn-ui/tests/connect.rs`: `send_break_works_only_on_a_serial_tab`; smoke run: serial loopback over a socat pty. macOS and Windows ports are owed |
| §6 | SFTP browser | `crates/nsn-ssh/tests/client.rs`: `lists_kinds_links_and_permissions_and_resolves_home`, `recursive_delete_removes_everything_it_measured`, `rename_and_move_refuse_to_replace`; `crates/nsn-ui/tests/files.rs`: `files_dropped_on_a_folder_upload_into_it`, `rows_dragged_onto_a_folder_move_there`; smoke run: SFTP browse, upload, download, rename, recursive delete |
| §6 | Open remote file in the system editor | `crates/nsn-ui/tests/files.rs`: `an_edited_copy_goes_back_up_on_save`; `crates/nsn-backend-local/tests/backend.rs`: `a_browser_logs_in_lists_streams_and_cleans_up_its_edit_copies`; smoke run: SFTP edit and re-upload |
| §6 | Streaming upload and download | `crates/nsn-ssh/tests/client.rs`: `download_and_upload_stream_with_progress`, `cancel_removes_the_partial_file_on_either_side`; `crates/nsn-backend-local/tests/backend.rs`: `transfers_queue_one_at_a_time_and_cancel_removes_the_partial_file` |
| §7 | Master password: create, unlock, lock, change, wipe | `crates/nsn-vault/src/tests.rs`: `create_lock_unlock_and_status`, `creation_rejects_short_and_common_passwords`, `change_password_rewraps_only_and_leaves_records_alone`, `wipe_removes_everything_including_the_keychain_item`; `crates/nsn-ui/tests/settings.rs`: `wiping_the_vault_needs_the_typed_confirmation` |
| §7 | Key hierarchy; the old vault is read | `crates/nsn-vault/src/tests.rs`: `reencrypt_rotates_the_key_and_rewrites_every_record`; `crates/nsn-vault/src/old_format.rs`: `a_blob_sealed_the_old_way_opens_and_the_verification_value_checks`; `crates/nsn-backend-local/tests/netstacks_import.rs`: `every_secret_table_round_trips_into_the_new_vault` |
| §7 | Failed-unlock cooldown; idle lock | `crates/nsn-vault/src/tests.rs`: `cooldown_follows_the_schedule_and_skips_argon2_while_running`; `crates/nsn-ui/tests/settings.rs`: `the_vault_locks_after_the_idle_time_once_per_idle_spell` |
| §7 | Keychain wrapping key instead of Touch ID | `crates/nsn-vault/src/tests.rs`: `device_key_needs_both_the_keychain_item_and_the_vault_file`, `an_unavailable_keychain_changes_nothing`; `crates/nsn-ui/tests/connect.rs`: `the_device_key_option_is_offered_only_when_the_keychain_can_hold_it`. The macOS Keychain and Windows checks are owed from M1 |
| §7 | Credential profiles | `crates/nsn-backend-local/tests/backend.rs`: `a_saved_password_goes_to_the_vault_and_the_row_holds_only_a_reference`, `deleting_a_profile_removes_its_record_and_unlinks_sessions`; `crates/nsn-ui/tests/sessions.rs`: `a_profile_password_goes_to_the_vault_and_never_into_the_catalogue` |
| §7 | Mapped keys | `crates/nsn-backend-local/src/mapped_keys.rs`: `the_session_input_types_a_secret_command_and_enter`, `wipe_vault_leaves_a_secret_key_with_no_command`; `crates/nsn-ui/tests/mapped_keys.rs`: `a_chord_types_its_command_and_enter`, `a_secret_command_is_only_named` |
| §7 | API keys | AI provider keys are M3 (`docs/05`); SMTP and NetBox keys are not built (§12) |
| §7 | Private key files | `crates/nsn-backend-local/tests/backend.rs`: `key_files_are_imported_and_kind_changes_replace_the_record` |
| §7 | SecureCRT, PuTTY and OpenSSH import | `crates/nsn-import/src/securecrt.rs`: `a_password_is_never_in_the_preview`; `crates/nsn-import/src/putty.rs`: `a_reg_export_in_utf16le_with_a_byte_order_mark_is_read`; `crates/nsn-import/src/openssh.rs`: `a_two_hop_proxy_jump_makes_a_chain_of_jump_sessions`; `crates/nsn-backend-local/tests/data_files.rs`: `securecrt_rows_create_folders_sessions_and_the_chosen_profile`; smoke run: SecureCRT, PuTTY and OpenSSH fixtures. The Windows PuTTY path is owed |
| §9 | Own host-key store; `known_hosts` import | `crates/nsn-store/src/repository/host_keys.rs`: `host_keys_round_trip_normalize_lookup_and_allow_multiple_types`; `crates/nsn-backend-local/tests/data_files.rs`: `known_hosts_import_trusts_keys_as_imported_and_never_touches_the_file`; `crates/nsn-import/src/load.rs`: `reading_known_hosts_leaves_the_file_as_it_was` |
| §9 | Unknown or changed key prompt; Enter never trusts | `crates/nsn-ui/tests/connect.rs`: `unknown_host_key_opens_on_cancel_and_enter_cancels`, `enter_activates_trust_only_when_trust_is_focused`, `an_enter_typed_into_the_terminal_just_before_the_modal_opens_cancels`; `crates/nsn-ssh/tests/client.rs`: `an_unanswered_host_key_prompt_times_out_at_120_seconds` |
| §9 | SHA256 fingerprints and randomart | `crates/nsn-ssh/tests/client.rs`: `a_trusted_prompt_continues_and_presents_the_key`; `crates/nsn-ui/src/dialogs/randomart.rs`: `a_fingerprint_that_is_not_sha256_has_no_art` |
| §9 | Several key types per endpoint | `crates/nsn-backend-local/src/host_keys.rs`: `several_key_types_coexist_per_endpoint_and_each_is_judged_by_its_own_type`, `a_different_key_of_the_same_type_is_a_change_and_trusting_it_replaces_the_old_one` |
| §9 | Trusted Hosts page | `crates/nsn-ui/tests/settings.rs`: `a_trusted_key_unpins_and_clear_all_needs_the_typed_confirmation`, `the_trusted_hosts_filter_narrows_the_list_by_host_or_fingerprint` |
| §11 | Settings window and its sections | `crates/nsn-ui/tests/settings.rs`: `every_declared_setting_is_shown_in_its_one_section`, `search_finds_settings_across_sections_and_leads_to_them`, `a_setting_resets_alone_and_a_section_resets_after_a_confirmation` |
| §11 | App themes | `crates/nsn-ui/tests/settings.rs`: `the_application_theme_changes_every_open_window_at_once`; `crates/nsn-ui/src/settings/tests.rs`: `a_chosen_theme_and_custom_theme_read_through` |
| §11 | Terminal colour themes and custom themes | `crates/nsn-term/src/theme.rs`: `all_original_theme_ids_and_colors_are_present`, `custom_theme_preserves_base_colors`; `crates/nsn-backend-local/tests/backend.rs`: `a_session_may_name_a_built_in_theme_and_no_other` |
| §11 | Window effects where the toolkit offers them | `crates/nsn-ui/tests/skin.rs`: `window_options_match_all_three_skins_on_every_host`, `translucent_panels_off_makes_every_window_opaque` |
| §11 | Clipboard history | `crates/nsn-backend-local/src/clips.rs`: `a_copy_is_scrubbed_and_keeps_its_provenance`, `pinned_entries_list_first_then_newest`, `the_defaults_keep_200_unpinned_clips_for_30_days`; `crates/nsn-ui/tests/clip_history.rs`: `a_copied_selection_is_recorded_with_its_tab_and_origin` |
| §11 | Paste hygiene presets and the multi-line review | `crates/nsn-term/tests/paste.rs`: `steps_run_in_the_order_given`, `strip_prompts_and_echoed_commands`; `crates/nsn-ui/tests/skin.rs`: `two_lines_open_the_review_with_cancel_focused_and_enter_on_cancel_sends_nothing`, `choosing_a_preset_changes_the_preview_and_confirm_sends_the_encoded_bytes`; `crates/nsn-ui/tests/settings.rs`: `add_preset_saves_the_name_and_steps_in_order` |
| §11 | OSC 52 clipboard writes | `crates/nsn-term/tests/model.rs`: `emits_parser_events_and_secure_osc52_policy` |
| §11 | Terminal find | `crates/nsn-term/tests/model.rs`: `search_query_options_cover_case_regex_and_literals`; `crates/nsn-ui/tests/skin.rs`: `find_navigates_matches_and_reports_the_count` |
| §11 | Command palette | `crates/nsn-ui/tests/palette.rs`: `the_chord_and_the_buttons_open_it_on_every_skin`, `sessions_are_listed_and_found_by_name_or_host`, `what_was_run_comes_back_first_in_the_empty_palette`, `the_palette_lists_settings_rows_and_saved_layouts` |
| §11 | Rebindable keyboard shortcuts | `crates/nsn-ui/tests/settings.rs`: `a_recorded_shortcut_is_kept_and_one_in_use_is_refused_with_a_warning`, `a_rebound_shortcut_reaches_the_key_bindings_the_menus_and_the_palette`; `crates/nsn-ui/tests/skin.rs`: `shortcuts_match_docs_and_do_not_collide_per_skin` |
| §13 | Auto-update | M4 (`nsn-update`, signed manifests), per `docs/05` |
| §13 | Backup and shareable seed | `crates/nsn-store/src/transfer.rs`: `a_seed_has_no_vault_clips_recents_or_recordings_but_keeps_the_rest`, `the_swap_backs_up_removes_the_wal_and_renames_the_import_into_place`; `crates/nsn-backend-local/tests/data_files.rs`: `a_backup_keeps_the_vault_and_a_seed_holds_none_of_it`, `an_imported_database_waits_for_the_next_start_and_is_swapped_with_a_backup`; smoke run: backup, seed and import swap |
| §13 | Sessions JSON and CSV export | `crates/nsn-backend-local/tests/data_files.rs`: `a_json_file_round_trips_every_session_field_and_holds_no_credential`, `a_csv_with_quotes_commas_line_breaks_and_slashes_round_trips`, `the_old_one_point_zero_file_imports_as_ssh_with_its_warnings` |
| §13 | Logs redact through typed secrets | `crates/nsn-backend-local/tests/canary.rs`: `no_marker_reaches_a_log_a_clip_or_the_sqlite_files`; `crates/nsn-log/src/lib.rs`: `forbidden_words_match_anywhere_in_any_case`; `crates/nsn-log/tests/no_direct_tracing.rs`: `no_other_crate_depends_on_tracing` |
| §13 | No telemetry | No telemetry code exists. `reqwest` is used by two optional paths only: the NetBox and Crawler enrichment sources (`crates/nsn-backend-local/src/enrich/integrations.rs`) and, since M3-T2, the assistant providers in `crates/nsn-ai/src/provider/` (the user's own host, sanitized requests only, `docs/03` §4.5 and §7). For enrichment, `crates/nsn-backend-local/src/enrich/tests.rs`: `unconfigured_integrations_and_contextless_port_questions_are_never_asked` shows nothing is sent until they are configured |
| §13 | Native menu bar on every skin | `crates/nsn-ui/tests/skin.rs`: `menu_tree_has_exactly_available_menu_actions_and_no_unavailable_features`, `native_menu_installation_uses_the_same_filtered_tree`; `crates/nsn-ui/tests/menus.rs`: `native_drawn_and_context_menus_are_built_from_one_model` |
| §13 | Notifications | None in M2 (open question 14, the owner took the recommendation: GPUI has no notification API). Finished transfers and disconnects show in the status line: `crates/nsn-ui/tests/files.rs`: `the_transfers_panel_follows_each_transfer`; `crates/nsn-ui/tests/connect.rs`: `tab_states_and_the_status_line_follow_the_session_events` |
| §13 | Window state restore | `crates/nsn-ui/tests/panes.rs`: `the_windows_are_saved_and_restored_disconnected`, `closing_every_tab_clears_the_layout_but_closing_a_window_keeps_it`; `crates/nsn-ui/src/layout.rs`: `a_layout_survives_a_round_trip` |
| §13 | One data directory per OS | `crates/nsn-store/src/paths.rs`: `child_layout_matches_the_architecture`, `macos_and_windows_use_their_platform_locations`; `crates/nsn-store/src/old_terminal.rs`: `the_old_folder_follows_the_platform` |
| §13 | Accessibility | Names, roles and state are tested as built: `crates/nsn-ui/tests/polish.rs`: `icon_buttons_are_drawn_with_their_accessible_names`; `crates/nsn-ui/tests/skin.rs`: `tab_accessibility_has_roles_names_state_icons_and_close_names`. The screen-reader audit is M4 |
| §13, §7 | Importer from NetStacks Terminal (vault, sessions, settings, known_hosts) | `crates/nsn-backend-local/tests/netstacks_import.rs`: `rows_keep_their_ids_hierarchy_references_and_settings`, `a_wrong_old_password_is_refused_and_nothing_changes`, `the_old_files_are_never_touched_and_the_copy_is_removed`; `crates/nsn-backend-local/tests/canary_import.rs`: `no_old_secret_reaches_a_log_a_clip_or_the_sqlite_files_after_an_import`; `crates/nsn-ui/tests/netstacks_import.rs`: `the_right_password_shows_what_would_be_imported_and_nothing_is_written`; smoke run: NetStacks importer with the fixture under a temporary `HOME` |

**Owned by other milestones, so not M2 gaps** (open question 1): auto-update and the accessibility audit (M4), SNMP communities in credential profiles and AI provider keys (M3), and every Controller or cap column (M5 and M6).

**Blocked, recorded in T6:** Send Break over SSH, because russh 0.65 has no RFC 4335 `break` request. Telnet and serial have it.

**Owed, with how to check each:**
- macOS and Windows serial ports: connect to a real USB serial adapter and type.
- The Windows PuTTY path: import a `.reg` export on Windows.
- A real Cisco console, Junos over Telnet, and Guard on a real IOS-XE device: open each and run the packet's checks.
- macOS and Windows CI: `gh run list` once Actions starts runs again (`docs/11` state note).
- The owner's Mac check: `./terminal-dev.sh --pull`.

#### Smoke runs

Recorded by M2-T18 on the headless Linux host (2026-12-13): the debug build driven with `xdotool` on Xvfb against real local servers, under a temporary `HOME`. The full record, tool versions and 39 screenshots are in `docs/design/m2-evidence/smoke/README.md`.

- **Worked:** SSH through a jump host (host-key prompts in hop order, fingerprints matched `ssh-keygen -l`); local, remote and dynamic forwards (`nc` listeners, `curl --socks5-hostname`); SFTP browse, download, folder upload, rename, recursive delete, edit and re-upload; Telnet to `busybox telnetd` with `stty size` following a resize, and the console path; recording and playback (asciicast v2, output only); session logs in Plain, Raw and HTML; the Cisco highlight preset; the enrichment popover on an IPv4 address, a MAC (OUI vendor) and a PTR record through the system resolver; the command warning on `reload`; Guard in Enforce over a replayed IOS-XE transcript (`shut` held, Cancel sent nothing); multi-send across two local shells; Reconnect after killing `sshd`; the NetStacks Terminal importer with the fixture at the real old path; backup, seed and the import swap; the SecureCRT, PuTTY and OpenSSH importers.
- **Not run in the app:** serial loopback (the port picker lists enumerated devices only, so a `socat` pty cannot be chosen; the pty-pair tests in `nsn-serial` cover it); password and keyboard-interactive auth (no PAM or root for a user-level `sshd`; `crates/nsn-ssh/tests/client.rs` covers both).
- **Bugs found and fixed in T18:** Edit was disabled for Telnet and Serial sessions; a Telnet session saved from the dialog lost its host; Linux file choosers asked for files and folders at once and accepted only folders (now separate Files and Folder entries); an imported old Settings shortcut replaced `Ctrl+,` (the importer no longer rebinds Settings or takes a chord twice); the import results kept the preview subtitle; the plain log kept the space a shell writes to force a wrap. F2 after a click did not rename in the run but works in two new tests; not reproduced.

## 2. Ordering and dependencies

```
M0 ─▶ M1 ─▶ M1.5 ─▶ M2 ─▶ M3 ─▶ M4 (standalone 1.0)
                          │
controller v1 + G-00/G-01/G-11 ─▶ M5 ─▶ M6 (needs G-03, G-08; G-06 optional)
```

M5 cannot start before the controller's relay exists; its client-side parts that do not need the relay (profiles, sign-in, certificate pinning, catalogue, capabilities) can be built against the contract's examples as soon as G-00 and G-11 are in `contracts/openapi.json`, so M5 overlaps M4 when the controller lead delivers those first.

## 3. Work rules carried from the controller repository

- `forbid(unsafe_code)`, no dead code, no placeholders, breaking changes over workarounds (D-022).
- Every dependency's licence is allowed by `cargo deny` (Apache-2.0, MIT, BSD, MPL-2.0 file-level noted, Slint's royalty-free licence only if `docs/02` chose Slint, GPL never); native code in dependencies (ring, SQLite, serialport's libudev) is listed in `docs/02` §8 and reviewed.
- Contract types are generated upstream and pinned here; never hand-written.
- Docs are updated in place; decisions get a dated row in `docs/07-adr-proposals.md` until the controller's register adopts them.

## 4. Budgets

| Budget | Target | Where measured |
|---|---|---|
| Binary size, stripped, per architecture | 60 MB (flag over) | M4 per platform; the spike floor is in `docs/02` |
| Cold start to first frame | 500 ms on a 2020 laptop | M4 per platform |
| Idle memory, one empty window | 150 MB | M4 per platform |
| 100 MB `cat` into a visible terminal | under 2 s, UI responsive throughout | M0 spike, then M4 |
| 10k-row table scroll | 60 fps, under 4 ms per frame | M0 spike, then M4 |

## 5. v2 list: deferred by the no-platform-code rule or by scope

Everything here needs objc, AppKit, Win32 or GTK calls from our crates, a platform shim crate of our own, or a process primitive the v1 rules exclude. Each is a candidate once the owner lifts the rule for a named item.

| Item | Why it waits | What it needs |
|---|---|---|
| Biometric vault unlock (Touch ID, Windows Hello) | Keychain access control and `LAContext` are platform APIs | objc2 or windows-rs calls |
| Native menu bar on platforms where the toolkit has none (see `docs/02` §5 per toolkit) | muda needs GTK on Linux and unsafe HWND entry on Windows | a shim crate |
| System tray and status item | no toolkit option | tray-icon (GTK or ksni on Linux) |
| OS notifications where the toolkit has none | notification APIs are platform code | notify-rust (D-Bus) is pure Rust on Linux and could ship in v1; macOS and Windows need platform calls |
| Single-instance and "open with" URL handling | needs a named pipe, Unix socket or Apple event | a platform IPC primitive |
| Window materials where the toolkit has no option (Mica on Windows, vibrancy on macOS, per `docs/02` §5) | `DwmSetWindowAttribute`, `NSVisualEffectView` | platform calls |
| macOS native tabs and the traffic-light offset where the toolkit lacks the option | AppKit | platform calls |
| Quick Look of SFTP files | platform calls | GPUI's `open_with_system` covers "open with default app" in v1 (M2-T10). Finder, Explorer and Files reveal moved out of this list: `App::reveal_path` serves it (M2-T15, owner decision on open question 12) |
| Dragging remote SFTP rows out to the OS (Finder, Explorer, Files) | GPUI's `start_external_drag` exists only on macOS and Wayland, needs local files that exist when the drag starts, and has no promised-file API (`docs/02` §7, M2-T10); Download… serves v1 | a GPUI promised-file drag API, or `NSFilePromiseProvider` and `IDataObject` with `CFSTR_FILECONTENTS` through platform calls |
| Touch Bar, Windows jump lists, GNOME search provider | platform | — |
| Flatpak and RPM packaging | cargo-packager does not emit them; Flatpak needs portals | packaging work, not product code |
| 3D topology | scope | a scene renderer |
| MCP client for the assistant | scope (tool use is excluded from v1 by design) | a decision that the assistant may call tools at all |
| MobaXterm and Xshell importers | scope | format research |
| i18n | scope | string extraction, a translation workflow |
| Shared sessions (read-only viewer), bulk input over the controller | G-09, G-10 | controller work |
| System beep for the terminal bell | GPUI has no beep call; the system sound is a platform API | objc2 or windows-rs calls (or a toolkit API); until then the bell is none or a visual flash |
| Sixel and kitty graphics in the terminal | alacritty_terminal has none | a different emulation core or a fork |
| Agent forwarding to brokered sessions | the relay would need the laptop's agent | a controller design |

## 6. Risks specific to this plan

| Risk | Early warning | Mitigation |
|---|---|---|
| The toolkit's accessibility is not yet usable with a real screen reader on one platform | M0 screen-reader session fails on that platform | Record the gap per platform in `docs/02` §4; keyboard-first keeps every flow usable; track the upstream issue; re-test every toolkit release |
| The toolkit has no published release and must be pinned to a git revision | `docs/02` §6 | Pin by revision, vendor-free; update monthly with the toolkit's changelog; keep `nsn-ui` the only crate that imports it |
| The controller's relay lands later than v1 | M5 start slips | M5's relay-independent parts proceed; standalone 1.0 is not blocked |
| Binary size over 60 MB on some architecture | M4 measurement | Strip debug, `opt-level = "s"` for the UI crate only if needed, drop the bundled emoji fonts, measure again before accepting |
| Argon2 at 128 MiB too slow on low-end laptops | Unlock over 1.5 s in M1 testing | Parameters are stored per vault and may be lowered to 64 MiB; never below the controller's 19 MiB baseline |
