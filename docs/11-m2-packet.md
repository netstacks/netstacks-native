# 11. M2 work packet: Parity

> **Status, 2026-12-01.** M1.5's code is complete on `main` (`docs/10`). M1.5 closes when the owner has checked it on a Mac; M2-T1 starts after that check.
>
> This packet turns M2 of `docs/05` §1 into tasks. The goal is **standalone parity with NetStacks Terminal**: every Keep and Change row of `docs/00` §§2–7, 9, 11, 13 is done with a test or a recorded manual check, and the importer round-trips a fixture of the old database. The UI rows are the M2 rows of `docs/00` §16, including the §16.10 SFTP and §16.15 settings rows marked M2 and the rows M1.5-T7 and T8 moved here (palette history kept between runs, per-profile scrollback and font).
>
> Rules carried from `docs/09` and `docs/10`:
> - One branch per task.
> - Each task passes the four gates, then is fast-forwarded into `main` and pushed. There are no pull requests (`CLAUDE.md`).
> - The owner checks the macOS UI on their Mac with `./terminal-dev.sh --pull`.

## Stop line

**Stop after M2-T18, once the owner has checked M2 on their Mac.** Do not start M3 (`docs/05` §1): the assistant, the sanitizer beyond the credentials-only scrubber, topology, SNMP, and traceroute visualisation. If a task seems to need one of them, record the need in the task's commit message and here, and stop.

If a task cannot be done as specified, merge what is done, record here what is blocked and why, and stop (`CLAUDE.md`).

## State, 2026-12-12

`main` holds **M2-T1 to T18**. M2 is at its stop line: the exit evidence is in `docs/05` §1, the smoke runs in `docs/design/m2-evidence/smoke/`, every gallery scene was captured on the three skins, dark and light, and looked at, and the four local gates pass (1487 tests). M2 ends when the owner has checked it on their Mac (`./terminal-dev.sh --pull`). The
2026-12-11 handoff that this section replaces is spent: both tasks it listed as
unverified snapshots were finished and merged (`M2-T8: Recordings and playback`
`c64108f`, `M2-T7: Serial` `43feb14`, each with the `fix:` commits CI asked
for), and T11 and T12 landed after them (`225ff60` for T11). The stale `m2-t7`
and `m2-t8` branches on the remote are those snapshots and can be deleted.

- **Blocked, carried forward:** the SSH half of Send Break. RFC 4335's `break`
  channel request is not exposed by russh 0.65 or `nsn-ssh`; Telnet and serial
  only (recorded in T6).
- **Carried forward from T12:** the banner's Reconnect button reads
  "Reconnect", not the packet's "Reconnect Now", because it reuses the Reconnect
  action. Multi-send exclusion by capability is window-wide, as a window has one
  backend.
- **CI is down, and it is not our workflow.** Every push from `ed3f3f9`
  (2026-12-11 22:13 UTC) onward ends in `startup_failure` at 0 s with no job
  ever created; the run before it, at `f377147`, was green in 21m48s. Both
  workflow files parse, both are `active`, and the repository has Actions
  enabled with `allowed_actions: all`, so nothing in the tree explains it. The
  Actions spending limit is the remaining candidate and matches the budget
  history above, but the token on this host lacks the `user` scope needed to
  read billing, and a startup failure cannot be re-run. **This needs the
  owner:** check the Actions spending limit for the `netstacks` account. Until
  a run is green again, the four local gates are the only evidence, and they do
  not cover macOS or Windows. `cargo-deny` is not installed on this host; run it
  as `nix-shell -p cargo-deny --run 'cargo deny check'`.
- **Build environment, this host (`torqlaptop`, TorqOS/NixOS).**
  - `./terminal-dev.sh` builds and runs here as of `d23c162`, which added
    `libudev` and a working Vulkan driver path to `shell.nix`; see that commit
    for why the system's own GPU drivers cannot be used from the Nix shell.
  - Build per task with the packet's own `~/.cache/nsn-targets/<task>`; the old
    host's paths are gone. The first build in a fresh target directory is cold.
  - The Nix binary cache at `192.168.50.21:5000` is unreachable, and every
    store-path query waits out about 20 s of retries against it before falling
    back. Pass `--option substituters https://cache.nixos.org` to a slow
    `nix-build`, or drop the dead substituter from `nix.conf`.
  - `gh` is not on `PATH`, but the authenticated binary the git credential
    helper points at still works for `gh run list` and the API.
  - This checkout had no `user.name` or `user.email`; they are now set
    repo-local to the identity the existing history uses.

## Ground rules

Everything in the ground rules of `docs/09` and `docs/10` applies. In short, with what M2 adds:

- **Binding docs.** `CLAUDE.md` and the binding docs apply. In particular:
  - `#![forbid(unsafe_code)]`.
  - No dead code, placeholders or stubbed features.
  - `Secret<T>` for every secret, and nothing secret on the UI thread except user input.
  - No platform code of ours. A feature that needs it is a `docs/05` §5 v2 item; say so instead of building it.
- **Worktree and target directory.** Each task gets its own git worktree and its own `CARGO_TARGET_DIR` under `~/.cache/nsn-targets/<task>`, for example `~/.cache/nsn-targets/m2-t5`. Parallel tasks then never share a build. Pass `-j3` to every cargo command.
- **The four gates,** run locally before merging:
  - `cargo fmt --check`
  - `cargo clippy --all-targets -j3 -- -D warnings` (pedantic on)
  - `cargo test -j3`
  - `cargo deny check`
- **CI is part of done.** After each push to `main`, check the GitHub Actions run on Linux, macOS and Windows (`gh run list`, `gh run view --log-failed`). Fix a red run before the next task merges. Local gates on this Linux host do not prove the other two platforms.
  - **CI stopped starting again on 2026-12-11**, from `ed3f3f9` onward, after one green run at `f377147`. The cause is outside the tree and needs the owner; see the state note above. While it is down, record each task's local gate results in its commit and treat macOS and Windows as unproven.
- **Tests.**
  - GPUI tests are deterministic. A `#[gpui::test]` has no real threads, sockets, PTYs, serial ports or DNS, and uses fakes (a fake backend, fake sources, paused time).
  - Real I/O is tested at the crate level or in a plain `#[test]`:
    - the in-process `russh` server fixture, with `direct-tcpip`, forwarding and SFTP subsystems;
    - recorded Telnet transcripts;
    - `serialport`'s `TTYPort::pair` on Unix;
    - a fake resolver.
  - Tests against real servers (OpenSSH `sshd` and `sftp-server`, busybox `telnetd`, `socat`) run only with `NSN_SMOKE=1`, and T18 runs them all.
  - This host has `/usr/sbin/sshd`, `/usr/lib/openssh/sftp-server` and busybox (`telnetd`, `nc`). `socat` installs with `sudo apt`.
- **Visual checks.** A task that changes what the window shows adds its scenes to `crates/nsn-ui/examples/skin_gallery.rs`.
  - Capture every scene on all three skins (`macos`, `windows`, `gnome`), dark and `--light`, under `xvfb-run` with `LIBGL_ALWAYS_SOFTWARE=1`, and look at the captures. Each task names its scenes.
  - Label every capture "Linux, Xvfb, llvmpipe". The owner's Mac is the check for macOS.
- **One shared component system** (`CLAUDE.md`, `docs/06` §10). Dialogs, popovers, menus, forms, lists, buttons and settings rows come from `nsn-ui::widgets`.
  - A new control (colour well, slider, progress bar, paged form, path field) is added once as a shared widget, never built inside a feature.
  - The source-scan test in `crates/nsn-ui/tests/components.rs` covers every new module.
- **Follow platform conventions, never reinvent** (owner, 2026-11-30). Where a platform has a convention, follow it per skin: the Finder, Explorer and Nautilus list views for the file browser, standard media keys for playback, platform chords for hidden files and path entry. Record the per-skin chord in `docs/06` §4.
- **Old-app behaviour, cited per row.**
  - For every row, follow the old app's behaviour (`docs/00` §16 Source column, and the files each task names under `~/netstacks-terminal`, read-only).
  - Where we deliberately differ, record why in the §16 row. Each task lists the old defects it designs out.
  - A row built in M2 reads `M2-done (Tn)` in its Target cell. This is a new value; T18 adds it to the legend in `docs/00` §16.
- **Logging only through `nsn_log`.** Its macros are the only way to log, and no secret goes into a field name. Device output, typed lines and secrets never reach a log. Where a trace needs a command line, the line passes `nsn_ai::scrub_credentials` first.
- **Settings.**
  - Every new setting is one declaration in the M1.5-T7 registry (`nsn_ui::settings::Registry`, `docs/01` §3). The registry gains the kinds `Path` and `Colour` where a task first needs them.
  - Lists (jump hosts, tunnels, highlight rules, mapped keys, paste presets, recordings, session logs, layouts) are rows with buttons on their section's page, as Credential Profiles and Trusted Hosts are (`docs/06` §4.4).
  - A section whose source the backend does not serve is not listed.
- **Visibility rule** (`docs/10`). An action, menu item, field or panel appears only when it works. An item that does not apply right now is shown disabled in menus, so they do not jump. A field whose behaviour arrives in a later task arrives with that task.
- **Schema.**
  - Migrations are appended, and no task edits an earlier one.
  - A task that adds tables or columns adds one migration. When two tasks race, the one that merges second renumbers its migration on rebase.
- **Backend surfaces.** A new backend surface is an optional sub-service that defaults to `None`, like `clips()`, `layouts()` and `snippets()`. Record it in `docs/01` §3 as "M2-Tn decisions".
- **Secrets and the canary.** Every new secret path resolves inside the runtime and is added to `crates/nsn-backend-local/tests/canary.rs` in its task (`docs/03` §3). The new paths are jump-hop credentials, Telnet auto-login, tunnel credentials, mapped-key secrets and the old-vault import. Recordings, session logs and seed files are also scanned.
- **Dependencies.** Only those in the table below, recorded in `docs/01` §6 by the task that adds them. Any other dependency needs a written reason in the commit and an entry in `docs/01` §6.
- **Docs in place.** Update these as each task is built:
  - `docs/00` §16 rows;
  - `docs/06` §10 (an "M2-Tn" note) and the §6 modal list;
  - `docs/01` §3 and §6;
  - `docs/02` §7, for GPUI limits found;
  - `docs/03`, where a security mechanism is built.

## Dependency decisions for M2

"In `docs/01` §6" says whether the binding architecture already names the crate. Rows marked **OWNER DECISION** wait for the owner. The task follows the recommendation unless the owner says otherwise before it starts.

| Need | Crate or source | Version line | Licence | Why | In `docs/01` §6 | Decision |
|---|---|---|---|---|---|---|
| SFTP client | `russh-sftp` | 4 (4.0.0) | Apache-2.0 | SFTP v3 with the OpenSSH extensions, on a `russh` channel. | Yes, §6.2 | Approved (T10). |
| Serial ports | `serialport` | 4.10, default features (`libudev` on Linux) | MPL-2.0 (file-level) | Port enumeration, and blocking I/O on dedicated threads. `TTYPort::pair` serves the tests. | Yes, §6.4 | Approved (T7). `libudev` is native code, already listed in `docs/05` §3. This host has `libudev`. |
| Telnet | none: our own codec in `nsn-telnet` | — | — | Published crates are dormant. | Yes, §6.3 | Own (T6). |
| SOCKS5 for dynamic forwards | none: our own CONNECT-only, no-auth server in `nsn-ssh` | — | — | It is the old app's whole scope (`agent/src/tunnels/dynamic_forward.rs`). `fast-socks5` 1.0 (MIT) brings a client and auth methods we refuse. | No: record in §6.2 | Own (T9). |
| DNS: reverse, forward and TXT | `hickory-resolver` | 0.26, `default-features = false`, features `tokio`, `system-config` | MIT OR Apache-2.0 | PTR and TXT need more than `getaddrinfo`. It uses the system resolver configuration, as the old app did (`agent/src/api.rs:6163-6175`). | No: new §6 entry | Approved (T4). |
| OUI vendor table | none (a data file): the IEEE Registration Authority MA-L, MA-M and MA-S CSVs, converted to a compact sorted table in `crates/nsn-backend-local/data/`. Source URL, date and SHA-256 are recorded beside it, as `common-passwords.txt` is (`docs/03` §2.4). | — | IEEE public listing, with no OSI licence. Its terms are recorded beside the file. | `docs/05` says "OUI bundled". The old app downloaded `oui.csv` at runtime, with an `api.macvendors.com` fallback (`agent/src/enrich/oui.rs`, `pipeline.rs:492-518`). | No | **OWNER DECISION.** Recommend the IEEE CSVs, about 1.5 MB uncompressed, with a refresh example in the repo that converts downloaded CSVs and does no networking. Rejected alternatives: `oui-data` 0.2 (MIT code over the same IEEE data, one maintainer) and Wireshark's `manuf` (GPL-2.0). |
| ASN lookups | none: Team Cymru's DNS service (`origin.asn.cymru.com`, `origin6.asn.cymru.com`, `AS<n>.asn.cymru.com` TXT) through `hickory-resolver` | — | Team Cymru's free-service terms | The old app shelled out to the system `whois` binary (`agent/src/api.rs:6374`). External binaries are refused, as `nmap` was (`docs/00` §10). | No | **OWNER DECISION.** It sends the looked-up address to a third party. Recommend an opt-in source, off by default. |
| Recording format | none: an asciicast **v2** writer and reader on `serde_json` (already a dependency) | — | — | The old player reads v2 only (`RecordingPlayer.tsx:49-51`), and asciinema 2 and 3 play it. The `asciinema` crate is a GPL-3.0 application. | n/a | Approved (T8). |
| Old-vault decryption | `aes-gcm` | 0.11 | Apache-2.0 OR MIT | Named in `docs/03` §2.6. Already in the lockfile through `ssh-cipher`. | No: named in `docs/03`; record in §6.8 | Approved (T17). |
| Old-vault key derivation | `argon2` (existing) | 0.6, with explicit `Params::new(19456, 2, 1, Some(32))`, Argon2id v0x13 | MIT OR Apache-2.0 | The old crate used `argon2` 0.5 defaults. The parameters are stated, not defaulted (`docs/03` §2.6). | Yes, §6.8 | Existing. |
| OpenSSH config | none: our own parser for `Host`, `HostName`, `Port`, `User`, `IdentityFile`, `ProxyJump` and `Include` | — | — | Considered: `ssh2-config` 0.9 (MIT; pulls in `dirs`, `glob`, `wildmatch`, `log`) and `russh-config` 0.65 (Apache-2.0; resolves one host at a time and carries ProxyCommand process helpers we must not use). | No: record in §6.2 | Own (T16). |
| `known_hosts` lines | `ssh-key` through `russh::keys` (existing) | the `russh` pin | Apache-2.0 OR MIT | `docs/01` §6.2 already names it for this import. | Yes, §6.2 | Existing. |
| SecureCRT XML export | `roxmltree` | 0.20 (the lockfile version; M2-T16) | MIT OR Apache-2.0 | A read-only DOM fits the `<key>` tree. Already in the lockfile through `usvg`. | No: record | Approved (T16). |
| SecureCRT `words.ini`, PuTTY session files | none: our own line parsers | — | — | Both are simple text formats (`frontend/src/lib/parseWordsIni.ts`). | n/a | Own (T3, T16). |
| PuTTY sessions on Windows | `winreg` 0.56 (MIT; in the lockfile as a build dependency of `embed-resource`), or a `.reg` export | — | — | Windows PuTTY keeps sessions only in `HKCU\Software\SimonTatham\PuTTY\Sessions`. Reading it through `winreg` is a dependency, but our own `cfg(windows)` code would call a Win32 API through it. | No | **OWNER DECISION.** Recommend importing a `.reg` export (`reg export HKCU\Software\SimonTatham\PuTTY\Sessions putty.reg`, UTF-16LE text), parsed the same way on every OS, plus `~/.putty/sessions` on macOS and Linux. Direct registry reading would become a `docs/05` §5 v2 row. |
| Session CSV import and export | `csv` | 1.4 | Unlicense OR MIT | Quoting and escaping done right, for a format users edit in spreadsheets. | No: record | Approved (T15). |
| Backups | none: SQLite `VACUUM INTO` through `rusqlite`; a backup is one `.db` file | — | — | `docs/03` §2.5. `docs/01` §5 mentions zip or tar; neither is needed while a backup is the database alone (open question 13). | n/a | No archive crate. |
| Local time in session logs | `chrono` | 0.4, `default-features = false`, feature `clock` | MIT OR Apache-2.0 | Local wall-clock line stamps. Already in the lockfile through GPUI. | No: record | Approved (T11). |
| File pickers, reveal, open with the system app, OS file drops | none: GPUI's `App::prompt_for_paths`, `prompt_for_new_path`, `reveal_path`, `open_with_system` and `ExternalPaths` drops at the pin | — | — | These are toolkit APIs, so no code of ours. | `docs/02` §7 | Use them, and record them in `docs/02` §7 (`reveal_path`: open question 12). |
| Watching a locally edited SFTP file | none: poll its mtime every 2 s on the runtime | — | — | `notify` 9 is CC0-1.0, which `deny.toml` does not allow. | n/a | Own (T10). |
| Subnet maths | none: `std::net` | — | — | `ipnet` 2 was considered; the maths is about 60 lines. | n/a | Own (T4). |

## Order

```
Wave A (parallel):   T1 session and profile model   T2 Guard and command warning
                     T3 highlighting                T4 hover enrichment and detected tokens
Wave B (after T1):   T5 jump chains and SSH completeness   T6 Telnet and console
                     T7 serial                             T8 recordings and playback
Wave C:              T9 forwards and tunnels (T5)    T10 SFTP (T5)
                     T11 session logs (T8)           T12 reconnect, multi-send, broadcast (T2, T6)
Wave D:              T13 mapped keys, paste presets, clipboard settings (T1, T2)
                     T14 workspace state and remaining settings (T8, T11, T13)
                     T15 session files, backup and seed (T5, T6, T7, T9)
                     T16 SecureCRT, PuTTY, OpenSSH and known_hosts import (T5, T6, T7)
Wave E:              T17 import from NetStacks Terminal (T3, T5, T9, T13, T16)
                     T18 exit evidence and the owner's check (all)
```

The CLI flavour field arrives with its first consumer, T2 or T3, whichever merges first; the other uses it. A console through an SSH jump is wired by whichever of T5 and T6 merges second.

## M2-T1. Session and profile model

**Rows:** §16.9.8 (session dialog fields: Terminal page, OSC 52, inherit from profile), §16.9.9 and §16.15.8 (profile editor). This includes the rows moved from M1.5: per-profile scrollback, and per-profile font family and size.

**Old app:**
- `components/SessionSettingsDialog.tsx` (General, SSH, Console and Terminal tabs);
- `components/ProfileEditorDialog.tsx`;
- `agent/src/models.rs:92-168`;
- auto commands in `agent/src/ws.rs:338-341,918-936`.

**Scope:**
- **A shared paged form.** The session and profile dialogs become paged: a `Capsule` switcher over the `Form` body, as the old dialog's tabs, and as macOS tab views, the Windows pivot and the Adwaita view switcher.
  - Build it once in `widgets::form`. Later tasks add their own page (Connection, Console, Serial, Forwards, SFTP).
  - Keyboard: `⌃Tab` and `⌃⇧Tab` on macOS and Windows, and Ctrl+PgDn and Ctrl+PgUp on GNOME, change the page, as each platform's tab views do. They are bound in the dialog's key context, so they never reach the tab strip.
  - The unsaved-changes guard is the existing Discard changes modal.
- **Migration.** `credential_profiles` gains:
  - `default_port`;
  - `keepalive_seconds` (0 disables keepalive);
  - `connect_timeout_seconds` (1 to 300, default 30);
  - `terminal_theme_id`, `font_family`, `font_size`, `scrollback_lines`, `local_echo`.

  `saved_sessions` gains `local_echo`, and its `scrollback_lines` becomes nullable so a session can inherit (a table rebuild). `auto_commands` already exists on both tables.
- **Resolution.** For theme, font family, font size, scrollback, keepalive and connect timeout, the order is: session, then profile, then the global setting. This is the registry's `Scope::SessionOverrides`.
  - An empty session field inherits, and the dialog shows the inherited value as "Default (from <profile>: 10 000)".
  - Deliberate difference: the old app copied the profile's values into a new session once at creation (§16.9.8 row "Settings inherited from profile"). Live inheritance means a profile change reaches its sessions.
- **Terminal page:**
  - Scrollback (100 to 100 000).
  - Terminal theme.
  - Font family and size (8 to 32), with live preview in an open tab.
  - Local echo.
  - Auto commands on connect: an ordered list where Enter adds and remove buttons delete.
  - "Allow programs to copy to the clipboard (OSC 52)", which writes `osc52_policy`.
- **Profile editor:** default port, keepalive interval, connection timeout, the same terminal fields, and auto commands. Save is the primary button.
- **Behaviour:**
  - **Local echo** feeds typed printable input into the tab's model as well as the connection. The old switch was stored and never read, which this designs out.
  - **Auto commands:** the session's list, else the profile's. Each is sent with CR once output ends in a prompt (`>`, `#`, `$`, `%` after trimming), within an 8 KB window. They are never sent to a console. They pass through the same input path as typing, so T2's Guard sees them.

**Out of scope:**
- The Jump select (T5), port forwarding (T9), console fields (T6), serial fields (T7), the SFTP start directory (T10), and auto-reconnect fields (T12).
- CLI flavour, which arrives with T2 or T3.

**Tests:**
- Migration.
- Resolution order with every level set and unset.
- Local echo reaches the model.
- Auto commands run once after the prompt, never on a console, and fall back to the profile.
- Paged form keyboard and focus.
- Field ranges.
- Discard guard.
- The profile editor round trip through a fake `SessionsSource`.

**Gallery:** `session-form-terminal`, `profile-form` (each page), `session-form-inherit`.

**Acceptance:** the four gates. The rows above read `M2-done (T1)`. `docs/06` §10 has the paged form, and `docs/01` §3 has the resolution order.

## M2-T2. Command safety: Guard and the command warning

**Rows:**
- §16.4 "Command-safety warning dialog" and "Session Guard hold dialog";
- §16.14 "Command warning dialog" and "Guard hold dialog";
- §16.15.2 Session Guard and Guard Mode;
- §16.15.11 "Warn on dangerous commands", which moves to Security;
- §16.15.13 Session Guard toggle.

`docs/00` §3: keep the deterministic predicate and the hold modal, drop the probe login, and take facts from the session's own output.

**Old app:**
- `frontend/src/lib/commandSafetyEngine.ts:36-450`;
- `hooks/useCommandSafety.ts`;
- `components/CommandWarningDialog.tsx`;
- `components/CommandWarningIndicator.tsx`;
- `agent/src/guard/{mod,verbs,context,object,path,live,trace}.rs`;
- `components/GuardHoldDialog.tsx`;
- `gaurd work.md`.

**Scope:**
- **The line about to be sent** (`nsn-term`). Read it back from the device's echo on the cursor row after the prompt, as `guard/live.rs` does. If the device has not echoed within 1 s, use the keystroke buffer since the last Enter, as `commandSafetyEngine` did. Both the warning and Guard use this one function.
- **CLI flavour** (if T3 has not added it): a session and profile field with these values:
  - Auto (unknown: the old app had no detector, `docs/00` §16.9.8);
  - Linux;
  - Cisco IOS/IOS-XE;
  - IOS-XR;
  - NX-OS;
  - Juniper;
  - Arista;
  - Palo Alto;
  - Fortinet.
- **Command warning** (UI side). On Enter, check the line against the old table: 22 patterns, 10 rated dangerous and 12 rated warn, with vendor gates by flavour. A hostname that looks like production (`prod-`, `core-`, `edge-`, `spine-`, `fw-` and the rest of `:222-235`) escalates warn to dangerous.
  - On a match the Enter is withheld and the **Command warning** alert opens:
    - the command, and the reasons as bullets;
    - "Consider instead" buttons (`:388-450`), which clear the line with Ctrl-U and type the alternative **without** Return;
    - **Cancel**, which is focused and clears the line with Ctrl-U;
    - **Proceed Anyway**, the danger button, which sends the Enter.
  - Enter in the alert is a no-op, and an Enter typed just before it opens cancels it (`docs/03` §5.3 pattern).
  - A multi-line paste is checked when Paste review confirms, and a match shows in Paste review's body rather than in a second modal.
  - While the current line matches, a warning icon shows in the terminal's badge row. It is checked on every keystroke.
  - Setting `command_safety.enabled` (Security section, default on).
- **Guard** (backend, in the session task). The predicate is pure, in `nsn-term`, ported from `guard/{verbs,context,object,path}.rs`:
  - The verbs are the IOS-XE ones of `verbs.rs:91-110`. `do …` in config is evaluated as exec.
  - The context stack is cross-checked against each prompt, and the device wins.
  - `interface range` expands, up to 1024 members.
  - One predicate is registered, `interface.admin_down` on the session's path objects with no STP alternate. Unknown facts pass for a person, as before.

  The input stage withholds only CR and waits for the echo to go quiet: 75 ms, or 300 ms without echo, at most 1 s. Then:
  - **Dry run** writes a trace.
  - **Enforce** publishes `SessionEvent::Guarded(Held)`, which opens the **Guard hold** alert: command, reason, affected objects, and the number of lines in a block. Escape cancels and Enter is a no-op. **Cancel** sends Ctrl-U. **Send anyway** (danger) sends the CR.
  - A hold times out after 60 s as Cancel.
  - A pasted block is evaluated line by line and held as a whole.
- **Facts from the session's own output.** Parsers for `show ip route`, `show ip cef`, `show interfaces trunk`, `show spanning-tree vlan`, `show users` and `show run | section line vty` read output the user already ran. Facts live 600 s. **There is no probe login** (`guard_probe.rs` is not ported).
- **Scope of Guard:**
  - Flavour Cisco IOS/IOS-XE only. Other flavours skip it, as `agent/src/ws.rs:219-239` did.
  - Settings `guard.enabled` (default off) and `guard.mode` (Dry run or Enforce, default Dry run), in the Security section, applying to new sessions.
  - The trace goes through `nsn_log`: verb, verdict and reason, and the line only after `scrub_credentials`.
- Both apply to every byte-stream tab: SSH, and in later tasks Telnet, console and serial.
- Add **Command warning** to `docs/06` §6's modal list. Guard hold is already there.

**Out of scope:**
- Auto-armed rollback (`reload in 5`), which the old app never started.
- Agent-session DENY, which comes with the assistant in M3 and stays propose-only.

**Tests:**
- The pattern table per flavour, production-name escalation, and alternatives.
- The Enter is withheld, Cancel is focused, Enter is a no-op, and an Enter typed just before the alert opens cancels it.
- Paste-review integration.
- Guard: verbs per context, prompt cross-check, range expansion.
- Fact parsers on the old fixtures. Copy `agent/src/guard/fixtures/ios_xe/*` with their source cited.
- Dry run sends at once, Enforce holds, the 60 s timeout under paused time, and pasted blocks.
- The hold modal with a fake backend.

**Gallery:** `command-warning`, `command-warning-indicator`, `guard-hold`, `settings-security` (with the Guard rows).

**Acceptance:** the four gates, and the rows read `M2-done (T2)`.

## M2-T3. Highlighting

**Rows:** §16.4 "Highlighting (keyword rules)" and "Hover tooltips on highlight matches", and §16.15.11 (every row except the two that move to T2 and T4). `docs/00` §3 says highlight rules are applied in the renderer as cell attributes.

**Old app:**
- `frontend/src/data/highlightPresets/{network,cisco,juniper,linux}.ts` (11, 20, 19 and 22 rules);
- `api/highlightRules.ts:12-43`;
- `components/SettingsHighlighting.tsx`;
- `lib/parseWordsIni.ts`;
- `lib/ruleExport.ts`;
- `lib/ansiHighlighter.ts`.

**Scope:**
- **Migration.** `highlight_rules` gains `is_regex`, `case_sensitive`, `whole_word`, `category`, `priority` (a lower number wins) and `session_id` (null means global). Categories are Network, Status, Security and Custom.
- **Renderer.** Rules are applied as an overlay on cell attributes at render time, on the visible rows (`nsn-term` `highlight.rs`, which exists). They therefore cover scrollback, and matches across read boundaries.
  - Deliberate difference: the old engine injected SGR codes into future output only, and missed matches split across chunks.
  - Limit: 64 matches per line.
  - A tab's rules are the global ones plus those scoped to its saved session.
- **Hover tooltip** over a highlighted span names its rule. Ctrl or ⌘ closes it.
- **Presets.** The four built-ins are copied as data, with their source cited. **Import Preset…** lists them with Select All and an "Already exists" mark for duplicate patterns.
- **Settings > Highlighting:**
  - **Add Rule…**;
  - search, and a category filter;
  - the rule list grouped by category, with Global, Session and Regex badges and the enabled state;
  - the editor:
    - Name;
    - Pattern;
    - Regex;
    - Case sensitive and Whole word;
    - Foreground and background colours (shared colour control);
    - Bold, Italic and Underline;
    - Category;
    - Priority;
    - Scope: Global, or one saved session through a picker;
    - Enabled;
    - **Test pattern**, a live preview on sample text;
  - Save, and Delete through the shared delete confirmation.
- **Import from SecureCRT `words.ini`.**
  - Lines are `"pattern"=enabled,FG,BG` under `[Section]`s.
  - Colours are BGR, converted to RGB, and a `000000` background means none.
  - A pattern is a regex if it holds a metacharacter.
  - Sections map to categories by keyword.
  - `;` and `#` lines are comments.
- **Import and export JSON:** `{version: "1.0", exported_at, source: "NetStacks", rules}`. Export drops id, timestamps, session and enabled. Import also accepts a bare array.
- **Shared colour control** (`Control::Colour`, and the registry kind `Colour`). A swatch button opens a popover with the 16 terminal colours, the theme's own colours and a hex field. The system colour panels are platform code, so they are not used.

**Out of scope:** detection highlights and lookups (T4), and AI highlights (M3).

**Tests:**
- Preset import counts and duplicate marking.
- `words.ini`: BGR, comments, section mapping and regex detection.
- JSON round trip, and reading the old format.
- Priority and scope resolution.
- Overlay across wrapped rows and read boundaries.
- The per-line limit.
- The editor's live preview.

**Gallery:** `settings-highlighting`, `highlight-editor`, `highlight-import`, `terminal-highlight` (Cisco preset over recorded output), `highlight-tooltip`.

**Acceptance:** the four gates, and the rows read `M2-done (T3)`.

**Status, 2026-12-01: built.** Where it landed: `docs/01` §3 (**M2-T3 decisions**: `Backend::highlights()`, the renderer), `docs/06` §4.4 and §10 (**M2-T3 highlighting**), `docs/02` §7. Choices the section left open: the Highlight output switch (`highlight.enabled`) is the only registry setting, the rules are rows on the page like Snippets; the colour field exists as `Control::Colour` and `Kind::Colour` (no registry setting uses the kind yet, so the settings window builds its row and a test covers its parsing); Delete is the alert modal of Delete snippet, not `DeleteDialog`, because that one deletes catalogue records through `SessionsSource`; Alacritty's DFAs have no Unicode word boundaries, so `\b` in a rule is an ASCII boundary. Precedence (after M2-T4): the colours of a highlight always apply, but its tooltip is shown only when no link and no enrichable identifier is under the pointer; the identifier's card wins.

## M2-T4. Hover enrichment and detected tokens

**Rows:**
- §16.4: "Link detection: IPs, hostnames, MACs, CIDR, VLAN, interface, ASN", "Hover enrichment popup", and every "Right-click on detected token" row;
- §16.15.12;
- §16.15.2 Hover Lookups;
- §16.15.11 "Highlight detected network identifiers", merged into the enrichment switch.

`docs/00` §3: a popover from the hovered token (D-085). The plan names three sources: OUI bundled, DNS and ASN.

**Old app:**
- `agent/src/enrich/{matcher,oui,cache,pipeline}.rs`;
- `agent/src/db/mod.rs:265-450` (seeded matchers and sources);
- `frontend/src/lib/enrichPopup.ts`;
- `hooks/useDetection.ts`;
- `types/detection.ts`;
- `components/ContextMenu.tsx:1015-1170`.

**Scope:**
- **Detection** (`nsn-term`, on demand at hover or right-click, on the visible rows):
  - IPv4 and IPv6;
  - MAC: colon, dash and Cisco dotted forms;
  - CIDR;
  - ASN (`AS\d+`);
  - FQDN hostnames;
  - VLAN;
  - interfaces: the Cisco and Junos forms, gated by flavour.

  Not while the device tracks the mouse, nor during a selection drag.
- **Backend:** a new optional sub-service, `Backend::enrichment() -> Option<&dyn Enrichment>` (`lookup(token)` returns a stream of per-source results). Local serves it; the controller's G-07 comes later.
  - Results are cached for 300 s.
  - Sources run in parallel.
  - A stale answer is dropped by a hover generation counter (`enrichPopup.ts:434-480`).
- **Sources:**
  - **OUI vendor**, from the bundled table (owner decision above), longest prefix across MA-L, MA-M and MA-S. Deliberate difference: the old app folded MA-M and MA-S into their MA-L parent.
  - **MAC address type**: broadcast, multicast, locally administered (`pipeline.rs:411`).
  - **DNS**: reverse lookup (PTR) for addresses and forward A/AAAA for hostnames, through `hickory-resolver` and the system configuration.
  - **ASN** through Team Cymru's DNS (owner decision; recommended off by default).
  - **Subnet facts** for CIDR, computed locally: network, broadcast, mask, wildcard, usable hosts.

  The `api.macvendors.com` fallback and the API-resource sources are dropped (`docs/00` §16.15.12).
- **Popover.** After the hover delay (default 500 ms), a shared `Popover` opens, anchored to the token's cells:
  - one section per source, each showing "Looking up…" until it answers;
  - × or a Ctrl or ⌘ tap snoozes that token for 30 s, and moving to another token lifts earlier snoozes;
  - **Look Up** in the right-click menu opens the same popover attached, which is the keyboard path.
- **Right-click on a detected token:**
  - Ping, Traceroute and MTR (address or hostname): typed at the prompt **without Return**. Deliberate difference: the old app sent CR (`Terminal.tsx:3530-3536`). This follows the snippets rule (`docs/06` §10, M1.5-T6).
  - DNS Lookup, Reverse Lookup, OUI Lookup and ASN Lookup: open the popover on that source.
  - Calculate Subnet: the popover, computed locally. Deliberate difference: the old app sent an AI prompt.
  - Ping Network: typed, without Return.
  - Copy <value>: the normalised value.

  Show Interface, Show VLAN Info and SNMP Stats were AI or SNMP actions, so they move to M3. Whois is open question 8. Custom command items are open question 10.
- **Settings > Enrichment:**
  - Enable hover enrichment (on);
  - Hover delay: Instant, 250, 500, 1000 or 2000 ms;
  - one switch per source;
  - the built-in matchers, listed with an enable switch.

  The matcher editor and TOML backup follow open question 11.

**Out of scope:** laptop whois, AI digest (M3), and controller lookups (M5).

**Tests:**
- Detection tables, including near-misses: version strings, times, IPv6 shorthand.
- OUI longest prefix on an MA-S entry.
- Cache TTL under paused time.
- DNS and Team Cymru TXT parsing against a fake resolver.
- Subnet maths for v4 and v6.
- Hover delay, snooze and stale-answer drop with a fake enrichment.
- Right-click items per token type, and that nothing sends Return.

**Gallery:** `enrich-popover-mac`, `enrich-popover-ip`, `enrich-popover-cidr`, `token-menu`, `settings-enrichment`.

**Acceptance:** the four gates. The OUI table's provenance file is checked in, and the rows read `M2-done (T4)`.

**Status, 2026-12-11: integrations added (owner request).** The API-resource sources this section dropped were rebuilt natively — no agent middleware; the app owns matching and talks to the services directly. Where it landed: `docs/01` §3 (**integration sources**: six Crawler and NetBox sources with the old app's path templates, unwraps and picked fields verbatim, behind a `Transport` trait), `docs/06` §10 (the **Integrations** group in Settings → Enrichment — Crawler address, NetBox address (`Kind::Url`), NetBox API token (`Kind::Text`) — and the card's status pills, `Control::Pill` + `Tone::Info`), `docs/03` (what leaves the machine once an integration is configured). Choices this section left closed, decided here: unconfigured integrations are never asked and stay out of every card (the old app's silent no-op for sources without an API resource); the port and neighbour sources keep the old app's behaviour of answering from the session device's *first* recorded neighbour, because their templates carried no `{token}` marker — flagged to the owner as a follow-up candidate; read-only consumption only, no CRUD UI for custom sources; `{session_host_ip}` resolution is not ported (no built-in source uses it). New gallery scene: `enrich-popover-if` (an interface with both integrations configured).

## M2-T5. Jump chains and SSH completeness

**Rows:**
- §16.9.8 "SSH: Jump" and "Legacy SSH Algorithms" (check the latter, which M1-T6 built);
- §16.9.9 and §16.15.8 Default Jump;
- §16.15.9;
- §16.4 "Terminal badges" (the via pill);
- `docs/06` §7 Session details "jump chain";
- `docs/00` §4: jump chains of any depth with a host-key prompt per hop, certificate auth, and opt-in agent forwarding;
- `docs/03` §5.3: prompt per hop, in order.

**Old app:**
- `agent/src/ssh/jump.rs:38-87`;
- `agent/src/ws.rs:1140-1478`;
- `agent/src/db/mod.rs:3112-3175`;
- `components/JumpHostsTab.tsx`;
- the Jump select in `SessionSettingsDialog.tsx:770-845` and `ProfileEditorDialog.tsx:597-627`.

The old app supported one hop only.

**Scope:**
- **Model and migration.** A jump host is name, host, port (default 22), profile, and an optional **through** jump host (`parent_jump_host_id`, which exists). Session-as-jump needs `jump_session_id` on `saved_sessions` and `credential_profiles`.
  - Chains are at most 8 hops.
  - A cycle is refused when saved and again at open.
  - Deleting a jump host or session that something uses is refused, with the users listed (`local.rs:4878-4891`).
- **Resolution:** the session's jump, else its profile's default jump (`ws.rs:1140-1150`). Quick connect uses the profile's jump.
- **Connect, hop by hop:**
  1. TCP to the first hop, or a `direct-tcpip` channel through the previous hop, wrapped as a stream for `connect_stream` (`docs/01` §6.2).
  2. The host-key decision for that hop. Each prompt is its own modal, in hop order, named "<hop> (hop n of m)".
  3. Authentication with that hop's own profile, resolved inside the task.

  Every hop has keepalive (designed out: the old jump path ignored it) and the connect timeout.
  - Cancel at any hop closes the earlier hops.
  - A refused `direct-tcpip` is `ssh.jump.forward_refused`, with "check `AllowTcpForwarding yes` on <hop>" (`jump.rs:65-71`).
  - A missing record is "<hop> no longer exists. Edit the session or profile" (`ws.rs:1435-1463`).
  - A locked vault at any hop is `VaultLocked`.
- **UI:**
  - The Connection page has a Jump picker: "Inherit from profile (<resolved>)", None (direct), sessions, and jump hosts as `user@host:port`.
  - The profile editor has Default Jump.
  - **Settings > Jump hosts** lists jump hosts with Edit and Delete, plus **New Jump Host…** (Name, Host, Port, Profile, Through).
  - A "via <first hop>" pill in the terminal's badge row.
  - The jump chain row in Session details.
- **Certificate authentication.** A `certificate` profile holds a private key (an `ssh-key` vault record) and an OpenSSH user certificate (public text in a new profile column), through `russh`'s OpenSSH certificate auth.
  - Remove the M1-T4 refusal (`docs/01` §3).
  - Errors are `ssh.auth.certificate_*`.
- **Agent forwarding,** opt-in per session (`agent_forwarding` exists):
  - a Connection page switch, "Forward SSH agent", with help that says a forwarded agent can be used by the remote host's administrators;
  - it serves `auth-agent@openssh.com` channels from `SSH_AUTH_SOCK` or Pageant (`docs/01` §6.2);
  - the switch is shown only where an agent is reachable.

**Out of scope:**
- ProxyCommand: no process spawning.
- Forwards (T9) and SFTP (T10).
- Telnet through a jump: the old app had none.

**Tests** (in-process `russh` fixtures):
- A chain of three servers.
- Prompts arrive in hop order on the open's own channel.
- Cancel at hop 2 closes hop 1.
- Per-hop credentials.
- Cycle and depth refusals.
- Forwarding refused.
- Locked vault at hop 2.
- Certificate auth succeeds against a test CA and fails for an expired certificate.
- An agent forwarding request reaches the server only when enabled.
- The canary gains a jump-hop password marker.

**Gallery:** `hostkey-hop` (hop label), `session-form-connection` (jump picker), `settings-jump-hosts`, `jump-host-form`, `session-details-chain`, `badge-via`.

**Acceptance:** the four gates, and the rows read `M2-done (T5)`.

**Status, 2026-12-10: built.** Schema v6 adds `saved_sessions.{jump_session_id, jump_direct}` and `credential_profiles.{jump_session_id, certificate_public_key}`. `nsn-ssh` supports multi-hop `connect_chain` (up to 8 hops, per-hop host-key prompts with `HopLabel`, per-hop credentials and keepalive, cleanup of earlier hops on failure/cancel, `ssh.jump.forward_refused`), OpenSSH user certificate auth (`ssh.auth.certificate_{invalid,expired,rejected}`), and opt-in agent forwarding (`auth-agent@openssh.com` rejected when disabled). `LocalBackend` validates cycles, depth and in-use deletes (`BackendError::InUse`). UI adds Session Connection page (Jump picker + agent-gated Forward SSH agent), Profile Default Jump + Certificate kind, Settings > Jump Hosts + `JumpHostDialog`, `via <first hop>` terminal badge, Session details jump chain row, and all six gallery scenes.

## M2-T6. Telnet and console

**Rows:**
- §16.9.8 "General: Protocol" (Telnet) and the Console rows;
- §16.5 "Tab context menu: Open Console";
- §16.9.3 "Session row: console icon";
- §16.9.4 "Session menu: Open Console";
- §16.4 "Terminal badges" (the console pill);
- `docs/00` §5: Telnet, and out-of-band console through a terminal server.

**Old app:**
- `agent/src/telnet.rs`;
- `agent/src/ws.rs:527-543,1557-1790`;
- `docs/console-access-design.md`;
- `App.tsx:311-323,5071-5124`;
- `SessionPanel.tsx:532-546,1594`;
- `TabContextMenu.tsx:258-260`.

**Scope:**
- **`nsn-telnet` codec** (`docs/01` §6.3, about 300 lines):
  - IAC parsed across reads; IAC is doubled on output.
  - Per-option state with the RFC 1143 Q method, so negotiation never loops.
  - ECHO, SGA, TTYPE (`xterm-256color`, answering SB SEND only), NAWS (sent at WILL and on every resize) and BINARY in both directions.
  - In NVT mode, Enter is sent as CR LF (Telnet New Line, PuTTY's default) and a bare CR as CR NUL.
  - Designed out from the old code: no command buffering across reads, no IAC doubling, NAWS only on resize, BINARY refused, SB not checked.
- **Telnet sessions:**
  - `ConnectTarget::Telnet`, a saved protocol `telnet`, default port 23, connect timeout, and closed reasons with `telnet.*` codes.
  - The protocol picker and Quick connect gain Telnet.
  - **Log in at the device's prompts** is a per-session switch, default off (`docs/00` §5: opt-in; the old app always injected). It watches the last 256 characters for `username:`, `login:`, `user:` or `user name:`, then `password:` or `secret:`, and sends each once, ending in CR LF. The secret is resolved inside the task.
- **Console through a terminal server.** The session's Console page has:
  - Protocol (SSH or Telnet);
  - Terminal server and Port (placeholders 3001 and 2001);
  - Login profile (required for SSH, optional for Telnet as "None (no login prompt)");
  - Legacy algorithms;
  - Clear console access.

  Migration: `console_protocol`, `console_profile_id`, `console_legacy_algorithms`.
  - A wake CR is sent `console_wake_delay_ms` after connect (default 300, the old constant).
  - Auto commands and forwards are never applied to a console.
  - The tab title is "<name> — console", with a "console host:port" pill.
  - The console's SSH host key is prompted per (host, port) like any other.
  - With T5 on `main`, the console login profile's jump applies (`ws.rs:1758-1764`).
- **Open Console** in the tab context menu and the sidebar session menu.
  - Without console access configured, the item reads **Open Console…** and opens the session dialog on its Console page with **Save and Open Console**.
  - It reuses a disconnected console tab, never the SSH tab.
  - A sidebar row with a console gets the console icon, with "host:port" as its tooltip.
- **Send Break** (new: the old app had none, §16.4 note). Telnet IAC BRK and the SSH `break` request (RFC 4335) are in the Session menu, the terminal menu and the palette, only for tabs whose session can send one. T7 adds serial.

**Out of scope:** Telnet through a jump, controller Telnet (G-02, M5), and Telnet encryption or authentication options.

**Tests:**
- Codec transcripts, hand-made from IOS, Junos and terminal-server negotiation (the old repo has none): split IAC, doubling, Q method, NAWS on resize, BINARY.
- Auto-login prompts and once-only behaviour.
- A console over SSH against the fixture, with the wake CR seen.
- Console validation (SSH needs a profile; host and port go together).
- Open Console routing.
- An `NSN_SMOKE` test against `busybox telnetd -F -p 2323 -l /bin/sh`.
- The canary gains a Telnet auto-login password marker.

**Gallery:** `session-form-console`, `session-form-telnet`, `tab-console-pill`, `sidebar-console-icon`, `quick-connect-telnet`.

**Acceptance:** the four gates, and the rows read `M2-done (T6)`.

**Status, 2026-12-11: built.** Where it landed: the codec in `crates/nsn-telnet` (`docs/01` §6.3), the Telnet session task and the console (SSH and Telnet) through a terminal server in `nsn-backend-local/src/{telnet,terminals}.rs`, and the UI (Protocol picker, prompt-login switch, Console page with "Save and Open Console", Open Console in the tab context and sidebar menus, the console pill and sidebar icon, Send Break) in `nsn-ui`. Schema migration 9 adds `console_protocol`, `console_profile_id`, `console_legacy_algorithms` and `telnet_auto_login`. The canary carries a Telnet auto-login password marker; an `NSN_SMOKE` test logs into busybox `telnetd`; the console-over-SSH fixture test sees the wake CR. **Blocked:** the SSH half of Send Break. RFC 4335's break needs a `break` channel request that neither russh 0.65.4 nor `nsn-ssh` exposes (there is no generic channel-request primitive to build on), so SSH tabs do not offer Send Break; Telnet sends `IAC BRK`. The menu item appears (disabled) only where the backend cannot serve it.

## M2-T7. Serial

**Rows:** `docs/00` §5 "Physical serial port" (Change: add), with port picker, baud, parity and flow control. The old app had no serial (`agent/src/models.rs:188-192`). **M2-done (T7).**

**Scope:**
- **`nsn-serial`** on `serialport` 4.10:
  - one dedicated thread per open port (`docs/01` §5, §6.4), reading into a channel; the session task writes;
  - the thread exits when the tab closes;
  - errors `serial.open.busy`, `serial.open.denied` and `serial.disconnected`. On Linux, `denied` says to add the user to the `dialout` group.
- **Enumeration.** `available_ports()` with USB vendor, product, manufacturer and serial number, read again whenever a picker opens.
  - The `Serial` capability and protocol option appear when the platform reports a port, or when a saved serial session exists.
- **Settings per session:**
  - device;
  - baud: a picker of 300 to 921 600, plus custom;
  - data bits 5 to 8;
  - parity none, even or odd;
  - stop bits 1 or 2;
  - flow control none, software or hardware.

  The default is 9600 8N1 with no flow control, which suits a Cisco console. Migration: `serial_data_bits`, `serial_stop_bits`.
- **UI:** the session dialog's Serial page and Quick connect's serial form, each with the port picker. Local echo applies. Send Break holds the break for 300 ms.

**Out of scope:** modem control lines in the UI, and file transfer protocols (XMODEM and similar).

**Tests:**
- `TTYPort::pair` on Unix: open, read and write, settings applied, break, and the disconnect path.
- Enumeration through a port-source fake in UI tests.
- Settings validation.
- Port picker refresh.
- Real loopback through `socat` in T18.

**Gallery:** `quick-connect-serial`, `session-form-serial`.

**Acceptance:** the four gates. The `docs/00` §5 row reads done. Windows and macOS port checks are recorded as owed in T18.

**Status, 2026-12-11: built.** The snapshot rebased onto `main` at `c64108f` (T6, T8, T9 and T10 landed), the conflicts in `session.rs`, `quick_connect.rs`, `docs/00` §5, `docs/01` and `docs/06` resolved keep-both, and the rebase's compile fallout fixed: the duplicate `protocol` field in `sessions_source.rs`'s draft and patch, the duplicate SendBreak arms in `shell.rs` and `skin/actions.rs`, and the test fixtures for the widened `ConnectTarget::Serial` (`data_bits`, `stop_bits`) and `NewSavedSession` (`serial_data_bits`, `serial_stop_bits`) in `recordings.rs`, `nsn-backend` and `nsn-backend-local`. Schema migration 11 adds `saved_sessions.{serial_data_bits, serial_stop_bits}` beside the four serial columns `main` already carried; `SCHEMA_VERSION = 11`. As built: `crates/nsn-serial` wraps `serialport` 4.10 (open with typed settings, read/write, the break line held `BREAK_HOLD` 300 ms, enumeration, and an error taxonomy that keeps internals out of `detail()`); the serial session worker in `nsn-backend-local/src/serial.rs` runs its own blocking thread, serves `TabCommand::Break`, and seeds the new `Capabilities::SERIAL` bit at backend construction (`capabilities_for(vault_unlocked, serial_available)`); the session dialog gains a sixth page, **Serial** (index 4), with the port picker, Refresh, baud, data bits, parity, stop bits and flow control, and its Host/Port fields hide while Serial is the protocol; Quick connect's Protocol picker carries Serial and swaps its body for the same line settings with a protocol-aware help; `send_break` is the single canonical path (`TabCommand::Break`) for serial and Telnet tabs, offered without a saved-session catalogue so ad-hoc targets work (`pane_can_break`, `action_shown` no longer gate it on the catalogue; `ActionSet::with_serial` keeps the test harnesses correct). Tests: PTY round-trip, disconnect and break through `TTYPort::pair` (`nsn-serial/src/tty.rs`); the session-form and quick-connect serial tests, `send_break_works_only_on_a_serial_tab`, the capability matrix and the blank-device refusal in `nsn-backend-local/tests/backend.rs`. Gallery scenes `session-form-serial` and `quick-connect-serial` were captured on all three skins × dark/light (12 images) and reviewed; two capture-time bugs were found and fixed that way (the quick-connect serial pick had landed in the wrong gallery arm, and the Serial page discarded its page capsule and Refresh button). Deviations: the packet's Xvfb capture procedure is Linux-only, so on this Mac the scenes were captured natively (macOS, Metal) and are labelled accordingly; a macOS PTY refuses `serialport`'s `set_baud_rate` (the IOSSIOSPEED ioctl, ENOTTY), so the round-trip test asserts the baud read-back only where the set succeeds — Linux CI still asserts it unconditionally; Send Break over SSH stays unsupported because russh 0.65 lacks RFC 4335's break request (recorded in `docs/01`), so T7's break covers serial and Telnet only; in the Mac captures the gnome and windows skins' terminal glyphs look spaced, the pre-existing font-fallback deviation recorded for T8. All four gates re-run green after the last edits: `cargo fmt --check`, `cargo clippy --all-targets -j3 --features runtime-shaders -- -D warnings`, `cargo test -j3 --features runtime-shaders`, `cargo deny check`. Windows and macOS real-port checks are owed in T18. **Post-merge fixes:** the Mac gates cannot see platform gaps, so CI found two — `d750743` gates `nsn-serial`'s test module on unix (on Windows every test was `#[cfg(unix)]` and the module held nothing but an unused import, which the workspace's deny-unused lint turns into an error) and `bac4131` adds `libudev-dev` to the Linux CI job (`serialport`'s `libudev-sys` needs its headers; this host has libudev, the runner did not).

## M2-T8. Recordings and playback

**Rows:**
- §16.4 "Right-click menu: Start / Stop Recording";
- §16.14 recording player and Recordings tab rows;
- §16.15.15;
- §16.1 Tools > Recordings…;
- §16.4 "Terminal badges" (REC);
- `docs/06` §4.1 status capsule recording state and §7 Session details recording row;
- `docs/00` §3 (playback in a terminal tab).

**Old app:**
- `frontend/src/api/recordings.ts:79-211`;
- `components/RecordingPlayer.tsx`;
- `components/RecordingsTab.tsx`;
- `agent/src/providers/local.rs:5442-5559`.

**Scope:**
- **Recorder.** A task subscribes to the session's byte stream (`docs/01` §4 step 5) and writes asciicast v2 to `<data dir>/recordings/<id>.cast`.
  - The header carries version 2, width, height, timestamp, title and `env.TERM`.
  - The events are output (`o`) and resize (`r`). There are **no input events**: the old app recorded every keystroke, passwords included, which this designs out. See open question 2 on `docs/03` §3's wording.
  - Output passes `scrub_credentials` per complete line, and a partial line is flushed after 2 s.
  - Writes run on the blocking pool, and the file is synced on stop.
- **Backend.** `RecordingStore` gains `rename`, `delete` and `export`, and starting or stopping a tab's recording through its handle. Record in `docs/01` §3: §16.14 "Delete" is the inventory requirement that note asked for. The `Recordings` capability is on for Local. Migration: duration, columns and rows.
- **Start/Stop Recording** in the terminal menu, the Session menu and the palette.
  - "Record automatically" (`saved_sessions.record`) on the Terminal page.
  - The REC pill, the status capsule's recording state, and the Session details row.
- **Playback tab** (a new tab kind). A read-only `TerminalView` is fed by a player. It accepts v2 only, as the old app did.
  - **Transport:** Play and Pause (`Space`, as media players do; new) and Stop.
  - **Position:** a shared `Slider` (new widget, role slider). Click to seek; arrows ±5 s; PageUp and PageDown ±30 s; Home and End.
  - **Speed:** 0.5×, 1×, 1.5×, 2× or 4×. Elapsed and total time are shown.
  - **Seeking** resets the model and replays to the target without drawing the frames in between.
  - A missing or invalid file shows an error in the tab.
- **Settings > Recordings:**
  - the list (name, date, duration, size), with a filter by name or date;
  - **Play** (opens the playback tab);
  - inline **Rename** (Enter and Escape);
  - **Export .cast…** (`prompt_for_new_path`; the old Download);
  - **Delete…** (alert).

  Tools > Recordings… opens this page (the Tools menu is T14).
- **Canary:** the device-output marker and the typed-password marker are absent from `.cast` files.

**Out of scope:** recordings from the controller (G-08, M6), and an idle-time cap. The old app had no idle cap.

**Tests:**
- Writer golden files.
- Scrubbing across read boundaries.
- No `i` events.
- Player timing, speed and seek equivalence (a model replayed to time t equals one seeked to t) under paused time.
- Slider keys.
- Store CRUD.
- UI with a fake `RecordingStore`.

**Gallery:** `playback-tab`, `settings-recordings`, `badge-rec`, `session-details-recording`.

**Acceptance:** the four gates, and the rows read `M2-done (T8)`.

**Status, 2026-12-11: built.** The snapshot rebased onto `main` (all seventeen conflict files resolved keep-both), its recordings migration renumbered 7 → 10 with `SCHEMA_VERSION = 10`, and the rebase's compile fallout fixed: the session dialog keeps T6's console and forwards fields beside the record checkbox, the canary keeps the SFTP rig beside the echo-off handler, `LocalTerminals` takes its nine arguments including the recording hub, and the recordings test rig gained the five `NewSavedSession` fields T6 and T10 added. As built: the recorder writes asciicast v2 to `<data dir>/recordings/<id>.cast` (`nsn-backend-local/src/cast.rs`), output only, scrubbed per complete line with a 2 s partial flush, writes on the blocking pool and a sync on stop; `RecordingStore` gains `start`, `stop`, `rename`, `delete` and `export` (`docs/01` §3) and Local serves the `Recordings` capability; Start/Stop Recording sit in the terminal menu, the Session menu and the palette, "Record automatically" is on the session dialog's Terminal page, and the REC badge, the status capsule's recording state and the Session details row show it; the playback tab is a read-only `TerminalView` fed by the pure clock-injected player (`src/playback.rs`) over the shared `Slider`, with Play/Pause on Space, Stop, seek, five speeds and an error line for a missing file; Settings > Recordings lists, filters, renames inline, exports through the save panel and deletes through the shared alert; the canary scans every `.cast` for the markers. Gallery scenes: `playback-tab`, `settings-recordings`, `badge-rec`, `session-details-recording`. Deviations: this host has no Xcode `metal` compiler, so every cargo command ran with `--features runtime-shaders`, the same fallback `terminal-dev.sh` uses, while CI runs the plain commands; the packet's Xvfb capture procedure is Linux-only, so on this Mac the scenes were captured natively (macOS, Metal) and are labelled accordingly; in these Mac captures the gnome and windows skins' terminal glyphs look spaced, because neither Cascadia or Consolas nor DejaVu Mono is installed here and CoreText's generic fallback runs wide — it affects every tab on those skins alike, existing before T8, while the macOS skin's SF Mono is tight. Send Break over SSH stays blocked by russh 0.65's missing RFC 4335 `break`; recorded for T7. **Post-merge fix (`7ed54e7`):** the Windows job failed because the runner checks text files out with CRLF and the golden-file test compares the writer's LF output byte-for-byte against `tests/data/golden.cast`; the fixture is now marked `text eol=lf` like the other fixture patterns.

## M2-T9. Port forwards and tunnels

**Rows:**
- §16.9.8 "SSH: Port Forwarding list" and "Add forward";
- §16.15.10;
- §16.7 "Session tunnel dots (fwd)", "Tunnels button" and every "Tunnel popover" row;
- `docs/00` §4: local, remote and dynamic forwards all work.

**Old app:**
- `agent/src/tunnels/{mod,local_forward,dynamic_forward,health}.rs`;
- `components/SettingsTunnels.tsx`;
- `components/TunnelPopover.tsx`;
- `components/StatusBar.tsx:708-812`;
- `agent/src/ws.rs:634-715`;
- `agent/src/api.rs:15138-15262`.

**Depends on** open question 4: a Local-only `Backend::tunnels()` sub-service.

**Scope:**
- **`nsn-ssh` forwards:**
  - **Local:** listen, then one `direct-tcpip` channel per client, with the client's own address as the origin.
  - **Remote:** a `tcpip-forward` request, with each `forwarded-tcpip` channel connected to the local target, and a cancel on stop.
  - **Dynamic:** SOCKS5 with no authentication only (other methods get 0xFF), CONNECT only, to IPv4, IPv6 or domain targets (`dynamic_forward.rs:122-196`).

  The bind address for local and dynamic must be loopback (127.0.0.0/8 or ::1), for tunnels **and** per-session forwards. Designed out: the old per-session forwards were never checked.
- **Per-session forwards.** The session dialog's Forwards page lists rows with an enable switch, type (Local -L, Remote -R, Dynamic -D), local port, remote host and remote port.
  - They ride on the session's **own** SSH connection. Designed out: the old app logged in a second time through its tunnel manager.
  - They start after connect and stop at disconnect.
  - The status line shows a "fwd" dot per forward, with a tooltip.
- **Standalone tunnels.** Migration: `tunnels` is rebuilt with nullable `session_id`, plus `host`, `port`, `credential_profile_id`, `jump_host_id`, `jump_session_id`, `bind_address`, `auto_start`, `auto_reconnect` and `max_retries`.
  - Tunnels share one connection per (host, port, profile, resolved jump), which closes with its last tunnel.
  - A health probe runs every 30 s with a 10 s timeout.
  - Reconnect backs off 1, 2, 4, 8, 16, 32, then 60 s (capped). `max_retries` 0 means unlimited; the default is 5.
  - States: disconnected, connecting, connected, reconnecting, failed. Each tunnel reports uptime, bytes, last error and retry count.
  - Auto-start runs at launch and waits for the vault when a secret is needed.
  - A tunnel's host-key prompt is a window modal naming the tunnel. Designed out: the old tunnel path trusted unknown keys silently.
- **Settings > Tunnels:**
  - rows with a status dot and name; Start or Stop, Edit and Delete;
  - **New Tunnel…** with these fields:
    - Name;
    - SSH host and Port;
    - Profile;
    - Jump (Inherit, None, a session or a jump host);
    - Type (Remote now works);
    - Local port;
    - Remote host (default `localhost`) and Remote port, hidden for Dynamic;
    - Bind address (127.0.0.1);
    - Auto-start, Auto-reconnect, and Max retries (0 to 100).
- **Status line and tunnel popover.** A **Tunnels** button appears while any tunnel exists (open question 18). It shows the active count, or the failed count in the danger colour. It opens a list `Popover` with:
  - search;
  - **Tunnels**, and **Session Tunnels** grouped by host;
  - rows: a dot, "spec via host · up 3h", and "retry N" while reconnecting;
  - a start switch on standalone rows;
  - a right-click `ContextMenu`: Pause (when connected), Reconnect (when failed or disconnected), Copy Local Address, Edit;
  - **Manage Tunnels…**, which opens the settings page.
- The `Tunnels` capability is on for Local. The canary gains a tunnel-profile password marker.

**Out of scope:** controller tunnels (`terminal.tunnels`, M5/M6), and binding to other than loopback.

**Tests** (fixture server with forwarding):
- A local-forward echo round trip.
- A remote forward.
- SOCKS5 CONNECT to v4, v6 and a domain; other methods refused; BIND and UDP refused.
- Non-loopback bind refused.
- Health check and backoff under paused time.
- Connection sharing.
- A tunnel host-key prompt.
- Per-session forwards on the session's connection, stopped at disconnect.
- The popover and settings with a fake tunnel service.

**Gallery:** `tunnels-popover`, `tunnel-menu`, `settings-tunnels`, `tunnel-form`, `session-form-forwards`, `status-fwd-dots`.

**Acceptance:** the four gates, and the rows read `M2-done (T9)`.

**Status, 2026-12-10: built.** Schema v7 rebuilds `tunnels` with nullable `session_id` and standalone SSH/reconnect columns. `nsn-ssh` implements local (`-L`), remote (`-R` via `tcpip-forward` + `forwarded-tcpip` + cancel), and dynamic (`-D` RFC 1928 SOCKS5 CONNECT-only, no-auth, IPv4/IPv6/domain) forwards with loopback-only bind enforcement and `SshConnection::probe`. `LocalBackend::tunnels()` serves standalone tunnels (shared connection pool per `(host, port, profile, resolved jump)`, 30 s health probe with 10 s timeout, 1..60 s capped backoff, host-key prompt modal naming the tunnel, auto-start waiting on vault unlock) plus per-session forwards riding on each session's own SSH connection. UI adds Session Forwards page, `TunnelDialog`, Settings > Tunnels, status line `fwd` dots, Tunnels popover (shown only when tunnels exist), canary tunnel-profile marker, and all six gallery scenes.

## M2-T10. SFTP

**Rows:**
- every row of §16.10;
- §16.5 "Tab context menu: Open / Close File Browser";
- §16.7 "SFTP button";
- §16.4 "Drop files on terminal" (Change);
- §16.9.8 "SSH: SFTP Starting Directory";
- `docs/00` §6: native drag and drop in and out, inline rename, copy path, open with the system editor, streaming.

The owner's open item "the SFTP UI (M2)" (`docs/00` §16, Owner decisions) is answered by the design below; open question 19 asks for confirmation.

**Old app:**
- `agent/src/sftp.rs`;
- `components/SftpPanel.tsx`;
- `components/TransferProgress.tsx`;
- `lib/sftpStartPaths.ts`;
- `components/SftpEditorTab.tsx`;
- `stores/sftpStore.ts`.

**Scope:**
- **Backend.** `FileService` (`docs/01` §3) on `russh-sftp` 4.
  - When a tab to the same saved session is connected, the backend opens the `sftp` subsystem on that connection: one login.
  - Otherwise it opens its own connection, through the same jump chain and prompts. The old app always logged in again.

  Record this in `docs/01` §3.
  - Operations: list (name, size, modified, permissions, kind), stat, mkdir, rename (`posix-rename` when offered), **recursive** delete, and streamed download and upload.
  - Progress is a `FileEvent` from the backend.
  - **Cancel really aborts.** It removes the partial local file, or the partial remote file of an upload.
  - Designed out: downloads read whole files into memory, progress existed only in the client, cancel only changed the UI, and delete was not recursive though the dialog said it was.
  - One transfer runs at a time per connection, and the rest queue, as before.
  - The `Sftp` capability is on for Local.
- **Start directory:**
  1. the session's SFTP Starting Directory (a new Connection page field; migration `sftp_start_path`);
  2. else the CLI flavour's default: `flash:/` for IOS and Arista, `harddisk:/` for IOS-XR, `bootflash:/` for NX-OS, `/var/` for Juniper, `/` for Palo Alto and Fortinet (`sftpStartPaths.ts:7-15`);
  3. else home (`realpath .`);
  4. else `/`.
- **Files tab.** A tab of its own, "<name> — files", one per session (opening it again focuses it). It opens from:
  - **Open File Browser** in the tab context menu and the sidebar session menu;
  - the File menu and the palette, for a focused SSH tab;
  - the status line's SFTP button.

  The old app's connection dropdown is gone, since there is one tab per connection.
- **Layout,** following the Finder list view, the Explorer details view and the Nautilus list view, built from the shared table and list rows:
  - **Path bar:** a breadcrumb. `⌘L` (Ctrl+L elsewhere) turns it into an editable path; Enter loads and Escape restores.
  - **Toolbar:** Up, Refresh, Upload Files…, Upload Folder…, New Folder…, and Show Hidden Files (`⇧⌘.` on macOS as in Finder, Ctrl+H on Windows and GNOME as in Nautilus).
  - **Columns:** Name, Size, Modified, Permissions. Sort by header click, with folders first.
  - **Folders** expand with a disclosure triangle, loading lazily ("Loading…", "Empty folder").
- **Selection and keys:**
  - ⌘-click or Ctrl-click and Shift-click multi-select; `⌘A` or `Ctrl+A` selects all.
  - Arrows move, and typing a name selects it.
  - Open is `⌘↓` on macOS and Enter elsewhere. On macOS, Enter renames, as in Finder.
  - F2 renames on Windows and GNOME.
  - Parent folder is `⌘↑` on macOS, Alt+Up on Windows and Backspace on GNOME.
  - Delete is `⌘⌫` on macOS and Delete elsewhere, through the confirm.
  - Inline rename: Enter or blur commits, Escape cancels, and an unchanged name does nothing.
- **Context menus** (shared `ContextMenu`):
  - **File:** Open, Edit with <default app>, Download…, Rename, Copy Path, Delete…
  - **Folder:** Open, New Folder…, Upload Here…, Rename, Copy Path, Delete…
  - **Empty area:** Upload Files…, New Folder…, Refresh, Show Hidden Files.
  - **Delete…** is an alert that counts the files and folders it will remove.
- **Edit with the system app** (`docs/00` §6 Change; Monaco is gone):
  - The file downloads to `<data dir>/sftp-edit/<session>/…` and opens with GPUI's `open_with_system`.
  - Its mtime is polled every 2 s while the Files tab is open. Each save uploads, shows in the transfers list and is reported in the status line.
  - If the remote mtime changed since the download, the upload asks first.
  - The copy is removed when the tab closes.
- **Drag and drop:**
  - **OS files and folders onto the list** upload into the folder under the pointer, marked by `drop_zone`, or the current folder. The old app took drops only at the root.
  - **Remote rows onto a folder** move them (rename).
  - **OS files onto an SSH terminal tab** ask "Upload N items to <host>:<folder>?" before uploading. The folder is the OSC 7 directory, else the start directory.
  - **Dragging remote rows out to the OS:** check GPUI's `external_drag_payload` at the pin. If it cannot hand file paths to the platform, record the limit in `docs/02` §7 and as a `docs/05` §5 row; Download… is then the way.
- **Conflicts.** An upload or download onto an existing name asks **Replace** or **Skip**, with "Apply to all". Designed out: the old upload silently truncated the existing file.
- **Transfers panel** at the bottom of the tab. Rows show file, direction, size, a progress bar (a new shared `ProgressBar`), speed, ETA and status, with **Cancel** and **Remove**.
  - **Clear Completed**, and **Minimize** to "N transfers in progress".
  - An overall footer.
  - A toolbar chip, "N transfers".
- **Errors** show in the shared banner, dismissable. A lost connection offers Reconnect.
- **Finished transfers** are announced in the status line. GPUI has no notification API (open question 14).

**Out of scope:** a dual local and remote pane (open question 19), Quick Look (`docs/05` §5), and SFTP over the controller (M6).

**Tests:**
- `russh-sftp` server fixture:
  - list;
  - transfer with progress;
  - cancel removes the partial file;
  - recursive delete;
  - conflict replace and skip;
  - rename and move;
  - start-directory order per flavour;
  - the shared-connection path.
- With a fake `FileService`:
  - keys per skin;
  - multi-select;
  - sort;
  - hidden toggle;
  - an `ExternalPaths` drop onto a folder and onto a terminal;
  - the transfers panel;
  - edit-and-reupload under paused time.

**Gallery:** `files-tab`, `files-menu`, `files-path-entry`, `files-transfers`, `files-conflict`, `files-drop`, `terminal-drop-upload`.

**Acceptance:** the four gates, and the rows read `M2-done (T10)`.

**Status, 2026-12-11: built.** Schema v8 adds `saved_sessions.sftp_start_path` (the Connection page's SFTP Starting Directory). `nsn-ssh` serves SFTP on `russh-sftp` 4 (`docs/01` §6.2): list, stat, mkdir, rename (`posix-rename` when offered; it never overwrites), recursive delete, and streamed download and upload with progress, where cancel removes the partial file. `LocalBackend::files()` opens the `sftp` subsystem on a connected tab's connection to the same saved session, else its own connection through the jump chain and prompts. Transfers run one at a time per connection and the rest queue. A conflict asks Replace or Skip after the transfer starts, and an unanswered prompt counts as Skip. Edited copies live under `<data dir>/sftp-edit/<session>/` and are removed when the tab closes (`docs/01` §3). The UI adds the Files tab (`FilesView`), the shared `ProgressBar`, `PathBar` and `TreeTable` widgets, the Files modals, Open and Close File Browser, the SFTP status button, uploads dropped on an SSH pane, and the seven gallery scenes (`docs/06` §4, §6 and §10). Where it differs from the section: **Drag out is not built.** GPUI cannot hand remote files to the OS at the pin (`docs/02` §7), so Download… does it and drag out is a `docs/05` §5 row. The file menu reads **Edit in Default App**, because GPUI's `open_with_system` does not say which app it uses. **Modified** shows UTC, since no approved crate gives the local time-zone offset. Folder downloads are refused as unsupported (Download… takes files). There is no separate Disconnect SFTP: Close File Browser, or closing the tab, ends the connection. Files tabs are not restored with the window layout.

## M2-T11. Session logs

**Rows:**
- §16.4 "Right-click menu: Start / Stop Session Logging";
- §16.14 "Session logging panel" and "Terminal right-click: Start / Stop Session Logging";
- §16.15.16;
- §16.1 Tools > Session Logs…;
- the LOG pill;
- the Session details log-file row;
- `docs/00` §3 (the log file is written by the client).

**Old app:**
- `components/SessionLogging.tsx` (formats; never rendered);
- `components/SessionLogsTab.tsx`;
- `agent/src/api.rs:1390-1617`;
- `Terminal.tsx:1944-1975,3803-3824`.

**Scope:**
- **Writer.** A task on the byte stream writes one of three formats:
  - **Plain:** escape sequences removed with the VT parser.
  - **Raw:** bytes as received.
  - **HTML:** one document with the session theme's colours. Designed out: the old app wrapped every chunk in its own `<pre>`.
- **Timestamps** (optional): `[YYYY-MM-DD HH:MM:SS.mmm]` in local time at the start of each line. Designed out: the old app stamped each chunk, partial lines included.
- **Scrubbing.** Every format passes `scrub_credentials` per complete line before it is written (`docs/03` §3). The old app had no scrubbing.
- **Flushing** happens every 2 s and on stop.
- **Location** is the setting `session_logs.directory` (registry kind `Path`, with a shared path field and **Choose…** through `prompt_for_paths`). The default is open question 12.
  - File name: `<session>-<YYYYmmdd-HHMMSS>.<log|ansi.log|html>`, sanitised.
  - An existing name is never overwritten: add `-2`, `-3` and so on.
- **Start Session Log…** in the terminal menu, the Session menu and the palette opens a small modal: format, timestamps, the file name, **Start**. Stop is one click.
  - "Log to file automatically" (`saved_sessions.log_to_file`) on the Terminal page uses the default format.
  - The LOG pill, with the path as its tooltip, and the Session details row.
- **Settings > Session logs:**
  - directory;
  - default format;
  - timestamps;
  - the files in the directory (name, date, size) with a filter;
  - **Open** (`open_with_system`: the old in-app viewer becomes the system's);
  - **Export…**;
  - **Delete…**.

  Tools > Session Logs… opens it. There is no table; the folder is the list.
- **Canary:** the device-output secret marker and the typed-password marker are absent from log files of every format.

**Out of scope:** storing logs as documents (documents are dropped, `docs/00` §12), and controller audit.

**Tests:**
- Golden files per format.
- Stamps at line starts across reads.
- HTML escaping and colours.
- Scrubbing across reads.
- Unique names.
- The directory setting.
- The modal and settings with fakes.

**Gallery:** `log-start`, `settings-logs`, `badge-log`, `session-details-log`.

**Acceptance:** the four gates, and the rows read `M2-done (T11)`.

## M2-T12. Auto-reconnect, multi-send and broadcast

**Rows:**
- §16.4 "Reconnect overlay" and its buttons, "Multi-send toggle" and "Broadcast Command dialog";
- §16.14 reconnect and broadcast rows;
- §16.5 multi-send indicator and menu items;
- §16.6 "Enable / Disable Multi-Send on All";
- §16.1 and §16.2 Toggle Multi-Send;
- §16.2 "Broadcast dialog: Ctrl/Cmd+Enter sends";
- §16.9.4 "Session menu: Broadcast Command…";
- §16.9.8 and §16.9.9 Auto-Reconnect and Reconnect Delay;
- `docs/00` §2 auto-reconnect and multi-send, and §4 bulk exec.

**Old app:**
- `components/ReconnectOverlay.tsx`;
- `Terminal.tsx:1601-1826`;
- `hooks/useMultiSend.tsx`;
- `components/BroadcastCommandDialog.tsx`;
- `agent/src/ssh/mod.rs:745,1265-1321,2027`.

**Broadcast Command depends on** open question 3.

**Scope:**
- **Auto-reconnect** for SSH, Telnet, console and serial.
  - Fields: Auto-reconnect (`saved_sessions.auto_reconnect`) and Reconnect delay (migration, 1 to 60 s, default 5), on the session's Terminal page and in the profile editor.
  - `TabState::Reconnecting { attempt, at }` (`docs/01` §8).
  - It triggers on transport loss only (reset, timeout, keepalive misses), never when the shell ends cleanly.
  - The delay is fixed with no backoff, and attempts are unlimited, as before.
  - An **in-tab banner** (the shared `surface` banner, not a modal) shows "Connection lost · Reconnecting in N s · attempt n", with **Reconnect Now**, **Cancel** and **Don't Auto-Reconnect This Session**. The last is one-way for the tab and does not change the saved session.
  - It appears only after the tab has connected once. Restored tabs keep their Reconnect strip.
- **Multi-send:**
  - **Toggle:** **Enable Multi-Send** per tab, in the tab context menu, the Session menu and the palette. Its chord is `⇧⌘M` or Ctrl+Shift+M, checked against the table per skin.
  - **Panes:** **Enable Multi-Send on All** in the pane menu.
  - **Enabling** opens the **Broadcast confirm** modal (`docs/06` §6), which lists the targets and the excluded tabs with the reason.
  - **Tabs:** a link icon (new icon) on each enabled tab.
  - **Sending:** keystrokes and confirmed pastes in an enabled tab go to every enabled tab, through each tab's own input (`docs/01` §3).
  - **Eligibility** is checked against each target's backend `Bulk` capability. Local gains `Bulk`.
  - **Guard** runs per target in its own session.
  - **The command warning:** an Enter it withholds on the source is not mirrored until **Proceed Anyway**, which sends it to the source and every target. Mapped keys stay on the focused tab only, as before.
- **Broadcast Command…** (sidebar multi-selection). A modal titled "Broadcast Command to N Sessions" shows the first five targets and "+n more".
  - It has a Command `TextArea` (`⌘Enter` or Ctrl+Enter runs) and a timeout of 10, 30, 60 or 120 s (default 30).
  - Before anything is sent, the command passes the command warning once and the Guard predicate statically per target flavour. In Enforce mode, a hold lists the held targets.
  - Each SSH target gets an exec channel on its own connection, with at most 10 at once. Telnet and serial targets are excluded and listed.
  - **Results:** an expandable row per session with status (success, error, timeout, auth failed) and output, plus **Copy All** and **Export Results…** (Markdown).

**Out of scope:** controller bulk input (G-10, v2), and a "Session Ended" state.

**Tests:**
- Reconnect timing, Cancel, Disable, no reconnect after a clean exit, and the attempt count, under paused time.
- Multi-send fan-out with fake tabs; exclusion by capability; a held Enter is not mirrored; Proceed mirrors it.
- Broadcast against two fixture servers, one with an auth failure and one with a timeout.
- The concurrency cap.
- The export format.

**Gallery:** `reconnect-banner`, `multisend-confirm`, `tab-multisend`, `broadcast-dialog`, `broadcast-results`.

**Acceptance:** the four gates, and the rows read `M2-done (T12)`.

**Status, 2026-12-12: built.** Migration 12 adds `saved_sessions.reconnect_delay` and `credential_profiles.{auto_reconnect, reconnect_delay}`; the delay and the switch resolve session, then profile, then 5 s. `TabEvent::ConnectionLost` tells a lost transport from a clean end, and only it starts the cycle (`shell/reconnect.rs`), for a saved-session tab that has been up in this run; a failed attempt whose next action is none or Retry waits again, anything that needs the user stops on the Failed banner. Cancel Reconnecting and Don't Auto-Reconnect This Session sit in the Session menu, disabled outside a cycle, and on the banner. Multi-send (`shell/multisend.rs`, `dialogs/multisend.rs`) fans out through `send_typed` and `write_paste` per target; Local advertises `BULK`. Broadcast Command is the Local-only `Backend::bulk_exec()` (`nsn-backend-local/src/bulk_exec.rs`, `SshConnection::exec`), with the shared `widgets/result_rows.rs` for its results. Gates on this host (Linux): `cargo fmt --check`, `cargo clippy --all-targets -j3 -- -D warnings`, `cargo test -j3` (1222 passed) and `cargo deny check`, all green; CI still does not start (state note above), so macOS and Windows are unproven. Gallery scenes `reconnect-banner`, `multisend-confirm`, `tab-multisend`, `broadcast-dialog` and `broadcast-results` were captured on the three skins, dark and light (Linux, Xvfb, llvmpipe), and looked at; the `multisend-confirm` fixture has no other enabled or excluded tab, so it shows one target and no "left out" list.

## M2-T13. Mapped keys, paste presets and clipboard settings

**Rows:**
- §16.15.6;
- §16.2 "Settings > Mapped Keys page" and "Mapped key firing in terminal";
- §16.4 "Mapped keys";
- §16.1 Tools > Mapped Keys…;
- §16.15.7 rows marked M2;
- `docs/00` §7 "Mapped keys with encrypted command";
- `docs/00` §11 paste hygiene presets.

**Old app:**
- `components/SettingsMappedKeys.tsx`;
- `lib/mappedKeys.ts`;
- `Terminal.tsx:2486-2516`;
- `components/ClipboardSettingsTab.tsx`;
- `lib/clipTransforms.ts:64-152`.

**Scope:**
- **Mapped keys** are global, as before.
  - Migration: a `mapped_keys` table with chord, command, description, `is_secret` and `vault_record_id`. A secret command is a `mapped-key` vault record (`docs/03` §2.3).
  - **Settings > Keyboard** gains a Mapped Keys group:
    - rows show the chord, the description, and the command, or "Secret" with **Reveal…** (the `CredentialReveal` capability, in a masked field cleared on close);
    - **New Mapped Key…**: the T7 chord recorder, command, description, Secret;
    - **Edit…** and **Delete…**.
  - A chord already used by an app shortcut or another mapped key is refused with T7's message.
- **Firing.** The terminal checks mapped chords before encoding a key. A match sends the command and CR, which is the feature's purpose (open question 17).
  - A non-secret command passes the command warning first. Designed out: the old app skipped it.
  - A secret command goes as `TermInput::MappedKey(id)`. The session task resolves it from the vault, so it never reaches the UI. Guard checks it in the backend.
  - A locked vault shows "Unlock the vault to use <chord>" in the status line, with Unlock.
  - Mapped keys act on the focused tab only.
- **Paste presets.** A migration adds a `paste_presets` table holding the five built-ins:
  - IOS clean paste;
  - Junos set-mode;
  - PAN-OS;
  - Linux shell;
  - Raw.

  The steps are:
  - strip trailing whitespace;
  - collapse blank lines;
  - tabs to spaces;
  - strip comment lines;
  - remove common indentation;
  - strip prompts and echoed commands;
  - Junos display-set clean-up.
- **Paste review** gains a preset picker, replacing today's two fixed toggles. **Apply the flavour's preset on paste** (on) picks a preset by CLI flavour.
- **Settings > Clipboard:**
  - Record copies in history;
  - **Clear History…** (danger, "Delete N unpinned clips", disabled at 0);
  - Apply the flavour's preset;
  - the preset list, with name, "Auto for" flavour chips, ordered step checkboxes, and Delete;
  - **Add Preset**;
  - **Restore Built-in Presets**.

  "Enable advanced paste" and "Confirm multi-line pastes" follow open question 5. The paste review for text with a line break stays, as `docs/03` §7 requires.
- The canary gains a mapped-key secret marker.

**Out of scope:** per-profile mapped keys. The old app had none.

**Tests:**
- Each preset step against golden input.
- Flavour auto-pick.
- Chord conflict refusal.
- Firing with a fake backend.
- Secret resolution in the task.
- The locked-vault path.
- The warning before a non-secret mapped command.
- Clear History.

**Gallery:** `settings-keyboard-mapped`, `mapped-key-form`, `settings-clipboard`, `paste-preset-editor`, `paste-review-presets`.

**Acceptance:** the four gates, and the rows read `M2-done (T13)`.

**Status, 2026-12-12: built.** Migration 13 adds `mapped_keys` and 14 adds `paste_presets` with the five built-ins (`SCHEMA_VERSION` 14). `Backend::mapped_keys()` (`MappedKeyService`: list, create, update, delete, reveal; `MappedCommand::Plain`, `Secret` or `KeepSecret`) and `Backend::paste_presets()` (`PastePresets`: list, save, delete, restore built-ins) are served by Local. A secret command is a `mapped-key` vault record; `TabCommand::MappedKey(id)` becomes `TermInput::MappedKey(id)`, and the forwarder in `nsn-backend-local/src/mapped_keys.rs` types the command and Enter into the session task, so it never reaches the UI and Guard checks it there. A plain command passes the command warning first (`shell/mapped_keys.rs`); mapped keys act on the focused tab only. Settings > Keyboard has the Mapped Keys group with the New, Edit and Reveal dialog (chord conflicts refused with T7's message); Settings > Clipboard has Clear History…, the flavour switch, the preset list, Add Preset and Restore Built-in Presets, with the preset editor dialog. The paste review's two toggles are replaced by a preset picker, and `nsn_term::paste::PasteStep` and `apply_steps` replace `PasteHygiene`, with golden files under `crates/nsn-term/tests/data/paste/`. The canary saves a secret mapped key and counts seven vault records. Gates on this host (Linux): `cargo fmt --check`, `cargo clippy --all-targets -j3 -- -D warnings`, `cargo test -j3` (1298 passed) and `cargo deny check`, all green; CI still does not start (state note above), so macOS and Windows are unproven. Gallery scenes `settings-keyboard-mapped`, `mapped-key-form`, `settings-clipboard`, `paste-preset-editor` and `paste-review-presets` were captured on the three skins, dark and light. Not done:
- The packet listed seven paste steps; `paste.rs` has an eighth, **Normalize line endings** (`normalize-lf`), which the built-ins use.
- No "Confirm single-line pastes too" switch (open question 5's stricter option). "Enable advanced paste" and "Confirm multi-line pastes" are not built, by design: the review for a line break is mandatory.
- **Tools > Mapped Keys…** opens Settings > Keyboard but does not scroll to the Mapped Keys group.
- Saving a secret mapped key with the vault locked (or missing) shows an inline message in the form ("Unlock the vault to save a secret command."), not the unlock modal.
- The Add Preset test calls `open_paste_preset` directly, because the button lies below the fold of the test window; it asserts the button's bounds exist first.
- Firing a secret mapped key with the vault locked shows "Unlock the vault to use <chord>" in the status line with an **Unlock** button, as scoped, and sends nothing. The check reads the window's last vault state; if the vault locks between that and the runtime reading it, the key types nothing and the backend logs only the error code, with no message in the UI.

## M2-T14. Workspace state and remaining settings

**Rows:**
- §16.3 "Recently used items kept between runs" (moved from M1.5-T8), "Search hits: settings pages and trusted hosts" and "Commands: Tools group";
- §16.1 Tools menu items;
- §16.6 "Split pane menu: Save as Layout";
- §16.15.17;
- §16.1 Tools > Saved Layouts…;
- `docs/00` §2 "Tab groups and saved layouts" (saved window layouts stay);
- §16.7 "Right-click bar: Customize Status Bar", "Settings button" and "Status Bar Settings: Show Status Bar";
- §16.15.3 and §16.15.4 rows marked M2;
- §16.15.1 UI Font Size, Font Family and Translucent Panels;
- §16.15.13 Wipe Vault;
- §16.9.2 "Local Shell button".

**Old app:**
- `components/CommandPalette.tsx`;
- `components/LayoutsTab.tsx`;
- `components/StatusBar.tsx`;
- `components/StatusBarSettings.tsx`;
- `components/SettingsHostnames.tsx`;
- `components/SettingsPanel.tsx:103-233`;
- `components/VaultSettings.tsx:470`;
- `components/SessionPanel.tsx:1673`.

**Scope:**
- **Palette history kept between runs.**
  - A migration adds an `app_state` key-value table, so application state stays out of the settings registry, which shows every key it declares (`docs/00` §16.3).
  - `palette.history` keeps the last 50 action ids and session ids, never typed text.
  - The palette also finds settings rows (opening the window on that row) and trusted hosts (opening Trusted Hosts filtered).
- **Tools menu** (as the old app's; open question 16). It holds:
  - Mapped Keys…;
  - Trusted Host Keys…;
  - Recordings…;
  - Session Logs…;
  - Saved Layouts…;
  - Import ▸ (T15 to T17).

  Each opens its settings page. On Windows and GNOME it sits in the drawn menu trees, and its commands are in the palette.
- **Saved layouts.** **Save Layout…** (pane menu, Window menu, palette) names the window's tabs and splits. It saves targets only, as `window_layouts`, with no secrets and no content.
  - **Window > Open Layout ▸** and the palette open a layout in a new window, each tab connecting as Connect All does (open question 9).
  - **Settings > General > Layouts**: a filter, inline rename, and Delete….
- **Status line and capsule settings** (General):
  - Show Status Bar;
  - Connection Status;
  - Active Session;
  - Settings Button, a new status-line icon button that opens Settings;
  - Show Keyboard Shortcuts, chord hints in the status line;
  - Reset section, which already exists.

  Right-clicking the status line offers **Customize Status Bar…**. On macOS the same toggles apply to the status capsule.
- **Appearance.**
  - **Text size** (Small, Default, Large) scales the type tokens.
  - **Interface font**: the skin's font, or any installed family.
  - **Translucent Panels** is built by the glass pass (owner decision 2026-12-12, `docs/06` §9): `appearance.translucent_panels`, default on, not offered on GNOME; off makes the window material `Opaque` and every chrome surface opaque, live in every window.
- **Hostname display** (if open question 11 keeps it): enable, an ordered list of strip patterns, and a live test. It applies to tab and sidebar titles, for display only.
- **Wipe Vault…** (Security; `docs/03` §2.4). A danger alert with the typed confirmation "wipe vault" deletes `vault_meta`, every record and the keychain item. Profiles keep their metadata, with their secrets cleared.
- **Local Shell** button in the sidebar header.

**Out of scope:** the undecided rows that open question 11 proposes to drop, and the setup wizard (dropped). Its palette row becomes the importer's first-run offer (T17).

**Tests:**
- `app_state` round trip, and history ranking across a restart.
- Settings and trusted-host hits.
- The Tools menu built from the action model on every skin.
- Save, open, rename and delete a layout.
- Status-line toggles.
- Token scaling at each text size.
- Wipe atomicity, and keychain removal through the keychain fake.

**Gallery:** `palette-history`, `palette-settings-hit`, `menu-tools`, `settings-layouts`, `settings-general-statusbar`, `settings-appearance-text`, `vault-wipe`.

**Acceptance:** the four gates, and the rows read `M2-done (T14)`.

**Status, 2026-12-12: built.** Migration 15 adds `app_state` (`SCHEMA_VERSION` 15). `Backend::workspace_state()` (`WorkspaceState`: state, set state, layouts, save, get, rename and delete a layout) is served by Local; a saved layout is a `window_layouts` row with a `layout-` id, targets only. The palette keeps its last 50 picks as ids in `app_state`, and gains settings pages and rows, trusted hosts and saved layouts as hits. Tools holds Mapped Keys…, Trusted Host Keys…, Recordings…, Session Logs… and Saved Layouts…; Save Layout… and Open Layout… are in the Window menu and palette, and Save Layout… in the Split menu too. Settings > General has Layouts, the status line switches and Hostname display; Appearance has Text size and Interface font; Security has Wipe Vault… (`VaultService::wipe`, typed "wipe vault"; secret mapped keys read "Command cleared by Wipe Vault"). Gates on this host (Linux): `cargo fmt --check`, `cargo clippy --all-targets -j3 -- -D warnings`, `cargo test -j3` (1333 passed) and `cargo deny check`, all green. Gallery scenes `palette-history`, `palette-settings-hit`, `menu-tools`, `settings-layouts`, `settings-general-statusbar`, `settings-appearance-text` and `vault-wipe` were captured on the three skins, dark and light. Deviations:
- **Open Layout ▸** is **Open Layout…**, which opens the palette filtered to the saved layouts (menus were flat when built).
- The hostname strip patterns are a multi-line text area, one regex per line in order, with a live test, not per-pattern rows.
- A settings hit opens the right page with the row's label in the search box, not an exact row highlight.
- Active Session defaults off.
- The sidebar's local-shell button is the New Tab action, labelled "New Tab".
- Settings, host and layout hits are not recorded in the palette history.
- Palette settings hits are untested at click-through level (no window spawner in the test harness).
- **Owner change, 2026-12-12:** the vault card left the sidebar for a status-line padlock (tooltip "Vault unlocked · Locks in N min · click to lock"); a click locks, unlocks or creates.

## M2-T15. Session files, backup and seed

**Rows:**
- §16.9.2 Export CSV, Import CSV/JSON and Download Example CSV Template;
- §16.9.4 "Session menu: Export Session…", "Folder menu: Export Folder…" and "Folder menu: Import Sessions…";
- §16.15.19 (except the importers);
- `docs/00` §13 "Backup and shareable seed" and "Sessions JSON and CSV export";
- `docs/03` §2.5.

**Old app:**
- `frontend/src/api/sessions.ts:487-842`;
- `agent/src/providers/local.rs:4193-4333`;
- `agent/src/models.rs:752-810`;
- `agent/src/db_backup.rs`;
- `agent/src/db/mod.rs:3662-3700`;
- `components/IntegrationsTab.tsx:540-900`.

**Scope:**
- **Sessions JSON:** `{version: "2.0", format: "netstacks-sessions", exported_at, folders: [{name, parent_name}], sessions: [...]}`.
  - Every saved-session field is included: protocol, console, serial, jump by name, forwards and auto commands. The profile is given by name, and **no secrets**.
  - It reads the old 1.0 files, with protocol SSH when absent.
  - Designed out: the old export had no protocol field, and import forced SSH.
- **Sessions CSV:** the old ten columns plus `protocol`, with the folder as a path `A/B`. The old app flattened folders to bare names.
  - **Download Example CSV Template**.
  - Export the whole catalogue, one session, or a folder's subtree. Import into the root or a folder.
  - The import ends with a results modal: counts and warnings.
- **Settings > General > Data.**
  - **Database location** is shown read-only with **Show in Finder** (open question 12). The location is one directory per OS (`docs/01` §8); moving the database is dropped.
  - **Export Backup…** runs `VACUUM INTO` to a 0600 file. Envelopes stay encrypted, and the keychain key is not included, so a restore needs the master password.
  - **Export Seed…** is a backup, then delete `vault_records` and `vault_meta` (references clear through `ON DELETE SET NULL`). Host keys and settings are kept (open question 13).
  - **Import Database…** opens the file read-only, refuses a newer `user_version` or missing tables, and stages `store.db.incoming`.
  - **Factory Reset…** is a danger alert with typed confirmation. It makes a backup, then stages an empty database.
  - The status line says "Quit and reopen to finish".
- **Swap at start** (`nsn-store`, before the store opens). If `store.db.incoming` exists:
  1. back up to `store.db.bak-<YYYYmmdd-HHMMSS>`;
  2. remove `-wal` and `-shm`;
  3. rename it into place.
- **Canary:** a seed file holds no vault rows and no marker.

**Out of scope:** recordings and session logs inside a backup (open question 13), and moving the database.

**Tests:**
- JSON and CSV round trips, including quoting.
- An old 1.0 JSON fixture written in the old app's format.
- Seed stripping.
- The swap with WAL files present.
- Refusal of a newer schema.
- Factory reset.
- Results-modal content.

**Gallery:** `settings-general-data`, `import-results`, `factory-reset`.

**Acceptance:** the four gates, and the rows read `M2-done (T15)`.

**Status, 2026-12-12: built.** `Backend::data_files()` (`DataFiles`: export sessions for all, one session or a folder as JSON 2.0 or CSV, the example CSV, import, database location, backup, seed, stage a database, stage a factory reset) is served by Local. The codec (`nsn-backend-local/src/session_files.rs`) writes JSON 2.0 and CSV (the old ten columns plus `protocol`, the folder as a path `A/B`) with no secret, and reads the old 1.0 JSON (fixture `tests/data/sessions-1.0.json`). `nsn-store` `transfer.rs` makes the 0600 backup and the seed, validates and stages an import, and `DataDir::open_store` swaps a staged file in before the store opens (`docs/01` §3 M2-T15 decisions); no migration, the schema stays 15. The File menu and the sidebar menus hold the import and export entries and Download Example CSV Template…; Settings > General > Data holds the location, Export Backup…, Export Seed…, Import Database… and Factory Reset… (typed "factory reset"); an import ends in a results modal. Gates on this host (Linux): `cargo fmt --check`, `cargo clippy --all-targets -j3 -- -D warnings`, `cargo test -j3` (1369 passed) and `cargo deny check`, all green. Gallery scenes `settings-general-data`, `import-results` and `factory-reset` were captured on the three skins, dark and light. Deviations:
- **Factory Reset** stages an empty database; the backup of the current one is made by the swap at the next start (`store.db.bak-<stamp>`), not at reset time.
- **The seed** also drops the recordings' index rows, beyond the packet's clipboard history and recents; recording and log files are in neither export.
- **Mapped keys and snippets** in an imported sessions file (the old 1.0 per-session lists) are read only to be counted: they are not created, and one warning says how many were left out.
- The file choosers are GPUI's own prompts and have no automated test; tests call the path-taking methods.
- No shell-level test drives an import through the sidebar; the menu entries, the source fake and the results modal are covered separately.

## M2-T16. SecureCRT, PuTTY, OpenSSH and known_hosts import

**Rows:**
- every §16.14 "SecureCRT import" row;
- §16.15.19 "Import from SecureCRT" and "(gap) Importers for PuTTY, OpenSSH config";
- `docs/00` §7 SecureCRT import (add PuTTY and OpenSSH);
- `docs/00` §9 optional one-way `known_hosts` import;
- `docs/03` §5.1.

**Old app:**
- `components/SecureCRTImportDialog.tsx`;
- `lib/securecrt.ts`.

**Scope:**
- **One shared Import dialog** for every importer. The steps are:
  1. Choose a file or folder, through `prompt_for_paths`.
  2. A preview tree with checkboxes, Select All and Select None, and "N sessions selected".
  3. A credential profile applied to the imported sessions, as before.
  4. **Import (N)**, disabled until ready.
  5. Progress, with Cancel, which finishes the current row.
  6. Results: folders and sessions created, and warnings.

  The old dialog is the pattern (`SecureCRTImportDialog.tsx:534-653`). Add **Import** to `docs/06` §6's modal list.
- **SecureCRT** VanDyke XML export, read with `roxmltree`:
  - the session tree under `<key name="Sessions">`, where a session has `Is Session`=1;
  - `Hostname`;
  - `[SSH2] Port` (hex dword) or `[Telnet] Port`;
  - `Protocol Name`;
  - the folder path.

  Passwords are never read. Designed out: sessions at the root were dropped.
- **PuTTY:**
  - session files in `~/.putty/sessions`, URL-encoded names holding `key=value` lines;
  - on every OS, a `.reg` export (owner decision);
  - the fields `HostName`, `PortNumber` and `Protocol` (ssh, telnet or serial);
  - the serial fields `SerialLine`, `SerialSpeed`, `SerialDataBits`, `SerialStopHalfbits`, `SerialParity` and `SerialFlowControl`;
  - `UserName` and `PublicKeyFile` become warnings, because a saved session's login comes from its profile (`docs/01` §3, M1-T6).
- **OpenSSH config** (our own parser):
  - `Host` blocks without wildcards become sessions, with `HostName` and `Port`;
  - `ProxyJump` becomes jump-host chains;
  - `Include` paths are resolved relative to `~/.ssh`;
  - `User` and `IdentityFile` become warnings;
  - `Match` blocks are skipped, with a warning.
- **`known_hosts`.** Settings > Trusted Hosts gets **Import from known_hosts…**, defaulting to `~/.ssh/known_hosts`.
  - It reads plain `host` and `[host]:port` lines, with source `imported`.
  - Hashed lines are skipped and counted.
  - `@cert-authority` and `@revoked` lines are skipped, with a warning.
  - The file is never written (`docs/03` §5.1). Its hash is unchanged after the import, a `docs/03` §8 check.
- **Entry points:** Settings > General > Import ▸ (SecureCRT…, PuTTY…, OpenSSH Config…), Tools > Import ▸, and the palette.

**Out of scope:** MobaXterm and Xshell (`docs/05` §5), SecureCRT passwords, and SecureCRT colour schemes. `words.ini` highlight import is in T3.

**Tests.** Hand-written fixtures, with no real customer data:
- SecureCRT XML with nested folders, root sessions, telnet entries and a session without a hostname;
- PuTTY files, and a UTF-16LE `.reg` file;
- an `ssh_config` with `Include` and a two-hop `ProxyJump`;
- `known_hosts` with hashed, bracketed and `@cert-authority` lines.

Also test cancel mid-import, and the shared dialog's keyboard and focus.

**Gallery:** `import-dialog`, `import-progress`, `import-results`, `trusted-hosts-import`.

**Status, 2026-12-12: built.** New crate `nsn-import` (pure parsers: SecureCRT XML via `roxmltree`, PuTTY session files and `.reg` in UTF-16LE, OpenSSH config with `Include`, `ProxyJump` chains and `Match` skipped with a warning, and `known_hosts`) producing a neutral `Preview`. `DataFiles::import_rows` and `HostKeyStore::import_known_hosts` are served by Local, reusing the T15 `Importer`. One shared `ImportDialog` (Preview, Importing, Finished) and a `KnownHostsImportDialog`. Entry points: Settings > General > Import, the Tools menu, the palette, and Trusted Hosts > Import from known_hosts…. Gallery scenes `import-dialog`, `import-progress`, `import-results` and `trusted-hosts-import`.

T16 deviations:

- The Tools "Import ▸" submenu is three flat items (Import from SecureCRT…, PuTTY…, OpenSSH Config…) in a Tools section, because `menu_plan` has no nested level.
- The preview "tree" is folder checkboxes with indented session checkboxes (`Checkbox::indent`), not a TreeTable. Select All and Select None are two buttons; a folder checkbox toggles its subtree; every session starts selected.
- The file or folder prompt (`prompt_for_paths`) happens before the dialog opens, so the dialog starts at the preview step.
- Jump sessions a chosen session goes through are imported automatically and counted in Import (N). A `ProxyJump` hop that is not a `Host` alias becomes a synthesized session with a warning. `User` and `IdentityFile` become warnings; passwords are never read.
- Import is one backend call per row so Cancel can finish the current row; a failing row stops the import and says so in the results.
- The known_hosts dialog has a path field holding `~/.ssh/known_hosts` (expanded on import) plus Browse…, because GPUI path prompts take no start directory. The file is only read; a test checks its hash and mtime are unchanged. Hashed lines are skipped and counted; `@cert-authority` and `@revoked` are skipped with a warning.
- A different key for an already trusted host and key type is reported as a conflict and never replaces the trusted key.
- Settings > General order is Import, Layouts, Data (Import above Layouts so the existing layouts test still scrolls to its rows).
- PuTTY mark and space parity, 1.5 stop bits and DSR/DTR flow control degrade with a warning.
- New shared widget API: `Modal::set_buttons`, `set_dismiss_keeps_open`, `refocus`, `button_labels`, and `Checkbox::indent`.
- `roxmltree` is 0.20 (the lockfile version), not 0.21.
- The file choosers have no automated test; tests call the path-taking methods.

T16 gates: 1432 tests pass, clippy pedantic and fmt clean.

**Acceptance:** the four gates, and the rows read `M2-done (T16)`.

## M2-T17. Import from NetStacks Terminal

**Rows:**
- `docs/03` §2.6 and §8 ("importer round-trips a fixture old database with every secret table populated");
- `docs/00` §7 "Flat key…" (the migration importer);
- `docs/00` §13 "Two data directories";
- §16.15.19 "(gap) Importers for … old NetStacks app";
- §16.3 "Commands: Setup Wizard", which becomes the first-run offer;
- `docs/06` §6 "Import from NetStacks Terminal".

This is `docs/05`'s exit evidence: "the importer round-trips a fixture of the old database".

**Old app:**
- `agent/src/db/schema.sql`;
- `agent/src/db/mod.rs:3617-3654`;
- `agent/src/crypto.rs:13-63`;
- `agent/src/providers/local.rs:24,506-513,2891-2902`;
- the `netstacks-credential-vault` 0.1.0 crate (`keyring.rs`, `encryption.rs`).

**Scope:**
- **Finding it.** The database is found in this order:
  1. `NETSTACKS_DB_PATH`;
  2. `db_path` in `<data_local>/netstacks/config.json`;
  3. `<data_local>/netstacks/netstacks.db`, which is `~/.local/share/netstacks/`, `~/Library/Application Support/netstacks/` or `%LOCALAPPDATA%\netstacks\`.

  The importer copies `netstacks.db` and its `-wal` and `-shm` into a temporary folder in the data directory and opens the copy read-only. The old files are never touched; their hash is unchanged.
- **Decrypting** (`nsn-vault`, the old-format reader, `docs/01` §2):
  - The old master password is asked as a `Secret`.
  - It is verified against `vault_config.verification_data`, which must decrypt to `COCKPIT_VAULT_OK`.
  - Each blob is `salt[32] || nonce[12] || AES-256-GCM(ct || tag)`, with no AAD, decrypted with `aes-gcm` 0.11.
  - The key is Argon2id v0x13 with m=19456 KiB, t=2, p=1 and a 32-byte output, over the raw password bytes and that blob's salt, with the parameters stated explicitly.
  - The new vault must be unlocked, or created first.
- **Mapping:**
  - **Folders:** only scope `session`, keeping their hierarchy.
  - **Credential profiles,** with all their fields. Each `profile_credentials` JSON (`password`, `key_passphrase`, `snmp_communities`) becomes vault records. SNMP communities are kept for M3.
  - **Key files:** a `key_path` becomes an `ssh-key` record when the file exists, else the path reference is kept (`docs/03` §2.6).
  - **Sessions:**
    - the protocol;
    - the profile;
    - per-session `credentials`, which become a `session-override` record;
    - `jump_host_id` and `jump_session_id`;
    - the `port_forwards` JSON, which becomes per-session forwards;
    - auto commands;
    - CLI flavour;
    - the theme name, mapped to a built-in id;
    - font;
    - scrollback;
    - local echo;
    - auto-reconnect and its delay;
    - console fields;
    - `legacy_ssh`;
    - `sftp_start_path`.

    Colour and icon are dropped.
  - **Jump hosts.**
  - **Standalone tunnels.**
  - **Highlight rules.**
  - **Snippets:** a snippet's `session_id` becomes a host filter on that session's host.
  - **Mapped keys:** `command_encrypted` becomes a `mapped-key` record.
  - **`api_keys`:** these become `api-key` records, which M3 reads.
  - **Settings:** the database rows only. `keybindings` maps to `keyboard.<skin>.<Action>` where the action exists.
  - **`known_hosts`:** the `host:port key` lines the old app wrote into `~/.ssh/known_hosts`, through T16's importer.
- **Not imported, and said so in the results:**
  - settings that lived in the webview's localStorage (open question 15);
  - `cert_auth_state`, which belongs to the controller;
  - recordings, because the old files hold raw keystrokes, passwords included. They stay where they are.
- **Running it twice.** Old ids are UUIDs, so they are kept. A second run skips rows whose id exists, and reports how many it skipped.
- **Entry points:**
  - **At first run** (no vault, an empty catalogue, and an old database found), a "Bring your sessions from NetStacks Terminal?" sheet: **Import…** or **Not Now**. It replaces the old setup wizard command.
  - Settings > General > Import ▸ NetStacks Terminal….
  - The palette.
- **Fixture.** A throwaway generator in `spikes/old-vault-fixture/` (spikes are not product code) builds `crates/nsn-backend-local/tests/fixtures/old-netstacks.db`. It uses the old `netstacks-credential-vault` v0.1.0 crate and a read-only copy of the old `schema.sql`, with the source commit noted.
  - The fixture populates every secret table: `credentials`, `profile_credentials`, `api_keys`, `mapped_keys.command_encrypted`, `vault_config` and `cert_auth_state`.
  - It also populates every mapped table.
  - A `README` beside the fixture names its password and contents.
  - The `deny.toml` git-source rule does not apply, because the generator is not a workspace member.
- **Canary:** the old secrets' markers are absent from logs, clips and plaintext store pages after an import.

**Out of scope:** documents, MOPs, scripts and the other dropped areas (`docs/00` §12), and the old `com.netstacks.terminal` directory, which holds only the webview's runtime files (open question 15).

**Tests:**
- The round trip: every secret decrypts from the new vault equal to the fixture's known value.
- Every row is mapped.
- A wrong old password.
- The second run skips.
- The old file's hash is unchanged.
- First-run detection with a fake data directory.
- The `NETSTACKS_DB_PATH` and `config.json` paths.

**Gallery:** `import-netstacks-password`, `import-netstacks-preview`, `import-netstacks-results`, `first-run-import`.

**Status, 2026-12-12: built.** `nsn-vault` has the old-format reader (`OldVault`: verify against `vault_config`, decrypt with Argon2id and AES-256-GCM, a key cached per salt). `nsn-store` has `old_terminal`: it finds the old database by the three rules, copies it with its `-wal` and `-shm` into a private `netstacks-import-*` folder of the data directory and reads the copy read-only. `nsn-backend` has the `NetStacksImport` trait (`find_database`, `first_run_offer`, `decline_offer`, `preview`, `import`) behind `Backend::netstacks_import()`; Local serves it from `nsn-backend-local/src/netstacks/` (`apply.rs`, `apply_rest.rs`, `secrets.rs`, `map.rs`). `nsn-ui` has `NetStacksImportDialog` (Password, Preview, Importing, Finished) and the first-start `NetStacksOfferDialog`; entry points are Settings > General > Import > NetStacks Terminal…, Tools > Import from NetStacks Terminal… and the palette. The fixture is generated by `spikes/old-vault-fixture/` (outside the workspace, with its own `Cargo.lock`) from `netstacks-terminal` commit `f3d2a9f`. Gallery scenes `import-netstacks-password`, `import-netstacks-preview`, `import-netstacks-results` and `first-run-import`.

T17 deviations:

- A `Key` credential profile whose key file is missing is created with no key record, and the results carry a warning that names the path. The store has no field for a path reference, so "the path reference is kept" is the warning only.
- Vault record ids: `{profile}:password`, `{profile}:key`, `{profile}:key-passphrase`, `{profile}:snmp-communities` (a JSON array that the profile's `snmp_community_record_id` points at), `{session}:override`, `{session}:override-passphrase`, `mapped-key:{id}`, and the old `key_type` for API keys.
- Settings: only `keybindings` has a counterpart, written as `keyboard.<skin>.<Action>` for the 18 old actions that exist here (a test checks each target is a rebindable action) and for existing keys never overwritten. The other rows (AI, workspace) are listed as not imported.
- The profile's CLI flavour has no destination here and is not carried. A session with no profile keeps no username (a warning says so). Colour and icon are dropped, as scoped.
- A theme name that is not built in is warned and the session keeps the default theme; custom terminal themes are not imported.
- The preview counts rows whose id already exists as "already here", except API keys, which are not checked.
- A wrong old password is `InvalidInput { field: "old master password" }` and `FailureKind::OldPasswordWrong` in the UI, which refuses on the password field. An old database with no `vault_config` skips the check.
- The first-run decline is stored in the setting `import.netstacks_declined`. A process-wide flag stops a second window from offering again before the answer is stored.
- Without a found database the command opens `prompt_for_paths` for the file; this chooser has no automated test.
- Preview reads the database with the password (so a wrong password is caught before anything is written); the import reads the password again from the still-open field, and the field is cleared when the dialog closes.
- The `known_hosts` import takes only the old app's `host:port key` lines from `~/.ssh/known_hosts` (read only), through T16's importer.
- The fixture generator is built with plain `cargo` in its own directory, not in the Nix shell's workspace.
- The new canary is its own test binary (`tests/canary_import.rs`) because the log is process-wide. The Settings window's hosting of the dialog (its resume after the vault modal) has no test of its own; the shell's is covered by the dialog's resume test.
- `aes-gcm` 0.11 is a workspace dependency of `nsn-vault`; `rusqlite` is a dev-dependency of `nsn-backend-local` (to read the fixture), so `cargo deny` is unchanged.

T17 gates: 1473 tests pass, clippy pedantic, fmt and `cargo deny check` clean.

**Acceptance:** the four gates. The round-trip test passes. `docs/00` §13 says what the old directories really are, and the rows read `M2-done (T17)`.

## M2-T18. Exit evidence and the owner's check

- **Feature rows.** Add a table to `docs/05` §1, "M2 exit evidence", covering every Keep and Change row of `docs/00` §§2–7, 9, 11, 13, Standalone column. Each row gets one of:
  - the tests that prove it;
  - a recorded manual check;
  - or the milestone that owns it per `docs/05` (open question 1).
- **§16 rows.** Every M2 row reads `M2-done (Tn)`, or names where it moved and why. Add `M2-done` to the Target legend and recount the summary table.
  - **Stale rows** that M1 or M1.5 already built get their real value. These include:
    - Settings… (§16.1, §16.2);
    - "Menu accelerator follows rebinds";
    - Settings > Keyboard page;
    - Change Master Password;
    - Vault Create and Unlock in §16.15.13;
    - the terminal and app themes in §16.15.25;
    - Legacy SSH Algorithms;
    - profile name and username.
  - The rows open questions 9 to 11 settle follow the owner's answers.
- **Smoke runs on real servers** (headless, driven with `xdotool`, as M1-T9):
  - **SSH:** OpenSSH `sshd` on 127.0.0.1:22222, behind a second `sshd` on 22223 as a jump, with prompts per hop in order.
  - **Forwards:** a local forward to a `busybox nc` listener; a remote forward; a dynamic forward checked with `curl --socks5-hostname`.
  - **SFTP** with `sftp-server`: browse, upload, download, rename, recursive delete, edit and re-upload.
  - **Telnet** to `busybox telnetd -p 2323`, with `stty size` after a resize. The console path goes to the same server.
  - **Serial** loopback over a `socat` pty pair (`sudo apt install socat`).
  - **Capture:** a recording and its playback; a session log in each format.
  - **Highlighting and enrichment:** the Cisco preset over recorded output; the enrichment popover on an address (system resolver) and a MAC.
  - **Command safety:** the command warning on `reload` in a local shell. Guard in Enforce over a replayed IOS-XE transcript; a real device is owed.
  - **Multi-session:** multi-send across two local shells; reconnect after killing `sshd`.
  - **Importers:** the NetStacks importer with the fixture at the real old path under a temporary `HOME`; a backup, a seed, and an import swap; the SecureCRT, PuTTY and OpenSSH fixtures.

  Record each in `docs/05` §1, with screenshots in `docs/design/m2-evidence/`.
- **Canary** green, with recordings, session logs, imported secrets, tunnel, jump and mapped-key markers, and a seed file.
- **Gallery:** every M2 scene on the three skins, dark and light, captured and looked at.
- **Gates:** the four local gates, and CI per the ground rules' caveat.
- **Owed,** with how to check each:
  - macOS and Windows serial ports;
  - the Windows PuTTY path chosen by the owner decision;
  - a real Cisco console, Junos over Telnet, and Guard on a real IOS-XE device;
  - macOS and Windows CI;
  - the owner's Mac check with `./terminal-dev.sh --pull`.
- **Stop.** M2 ends when the owner has checked it on their Mac.

**Status, 2026-12-12 (documentation half):**
- **`docs/05` §1, "M2 exit evidence (2026-12-12)".** 67 rows cover every Keep and Change row of `docs/00` §§2 to 7, 9, 11 and 13 that has a Standalone backend. 65 name tests, each checked to exist with `grep -rn "fn <name>"`, and 19 of those also cite a smoke run. Two rest on the milestone that owns them: API keys (M3) and auto-update (M4). Notifications (none in M2, open question 14) and no telemetry give their reason beside the tests. The blocked and owed items are listed under the table, and the "Smoke runs" sub-heading is left for the smoke run to fill.
- **`docs/00` §16.** No row reads plain `M2` or plain `M1.5` now, and `M2-done` is in the Target legend. The summary table was recounted by script and the totals, 801 and 239, did not change; M2-done is 269 rows (164 + 105). 41 rows were edited: 15 stale rows got their M1 or M1.5 value (both Settings… rows, Open Settings, menu accelerator follows rebinds, fixed reserved chords, Settings > Keyboard page, Change Master Password, Vault Create and Unlock, the two terminal-theme rows and the app-theme row, and the Cursor and Bell rows), 11 rows read `M2-done` with their task, and 15 became Dropped.
- **Dropped by open questions 9 to 11:** 13 tab-group rows, the custom command items in the terminal menu, and the profile editor's CLI flavour. The last one is my reading, not an owner answer: the flavour is a session field (T2), the profile has none, and T17's importer already reports it as not carried; if the owner wants it on profiles, it is a new task. Q11's proposals were already followed by T14 and the earlier tasks.
- **Rows I found already marked.** Legacy SSH Algorithms and the profile name and username already read `M2-done`. "Light (Deep)" was never built, so the app-theme row names System, Light and Dark.
- **Enrichment rows:** 16.15.12 (custom sources and TOML backup) and 16.15.19 (NetBox and LibreNMS device-import sources) stay Dropped: T4's 2026-12-11 addendum built only the fixed, read-only Crawler and NetBox enrichment sources and no editor for custom sources. Row 16.15.19 "API-resource sources" now says so.
- **`docs/05` §5:** Finder, Explorer and Files reveal is out of the v2 list, because `App::reveal_path` serves it (T15, open question 12).

**Smoke-run fixes (2026-12-13).** The smoke run (`docs/design/m2-evidence/smoke/README.md`, "Bugs found") found five faults; each is fixed with a regression test:
- **Edit** is enabled for saved SSH, Telnet and Serial sessions, every protocol the session dialog edits (`selection_is_editable`; tests `a_saved_telnet_session_can_be_edited_and_keeps_its_fields`, `a_saved_serial_session_can_be_edited_and_keeps_its_line_settings`).
- **A Telnet session** made in the dialog keeps its host and login profile; `create_session` stored the host for SSH only (test `a_telnet_session_keeps_its_host_port_and_login_profile`).
- **File choosers never ask for files and folders at once**, because the Linux portal chooser then accepts folders only. SFTP has Upload Files… and Upload Folder… (toolbar, empty-area menu; Upload Files Here… and Upload Folder Here… on a folder row). Import has two entries for PuTTY, Import from PuTTY .reg File… and Import from PuTTY Sessions Folder… (File menu and Settings > General > Import); SecureCRT asks for its XML file, OpenSSH for its config file (tests `an_upload_chooser_asks_for_files_or_folders_never_both`, `an_import_chooser_never_asks_for_files_and_folders_at_once`).
- **The NetStacks import never rebinds Settings** (it keeps its platform chord, so Settings can always be opened) and leaves out a shortcut whose chord an earlier imported action already takes; each is a warning in the results (tests `the_settings_chord_is_never_rebound_by_an_import`, `a_chord_an_earlier_imported_action_takes_is_left_out_and_reported`, and the fixture test `rows_keep_their_ids_hierarchy_references_and_settings`).
- **Gallery-review fixes (2026-12-13).** From the visual review of the skin gallery:
  - Switching a session between SSH and Telnet moves a port that still holds the other protocol's default (22 to 23 and back); a port the user chose stays (test `switching_a_session_between_ssh_and_telnet_moves_a_default_port`). Before, an edited SSH session on port 22 stayed on 22 as Telnet.
  - A highlight rule's colour is kept at 3:1 contrast against the cell it paints on, darkened toward black on a light theme and lightened toward white on a dark one, so the presets' pale yellow reads on white (`nsn-term`, test `a_highlight_colour_is_kept_readable_on_the_themes_background`). Rules are still written once for every theme.
  - Session details (and every `InfoPopover`) show a value on one line with an ellipsis and a tooltip of the whole text (`Form::short_value`), so a long log file name no longer runs past the popover.
  - A context menu taller than the window already moved up and scrolled; it now draws a thin scroll thumb on its right edge so the cut at the window edge reads as scrollable (`docs/06` §10).
  - `Pages::select_label` selects a form page by its label (test `pages_step_and_select_within_their_bounds_and_wrap`); the gallery uses it, so adding a page cannot shift the scenes.
  - The Import dialog's progress step drops the "Choose the sessions…" subtitle too (test `cancel_finishes_the_row_under_way_and_stops_before_the_next`).
  - The revealed auto-hide sidebar is opaque on every skin (`Surface::FloatingSidebar { solid }`, `Surface::DockedSidebar { solid }`: `bg.panel_tint` at full alpha while it overlays content), so terminal text no longer shows through it on macOS and Windows.
  - The terminal context menu listed Send Break twice (after Reset Terminal and again after Edit Session…); it is now only in the scrollback group (test `the_terminal_menu_lists_each_action_once`).
  - The reconnect banner keeps the message at its natural width and wraps the button row below it when the bar is too narrow, so the countdown is no longer cut on GNOME.
  - Gallery `files-drop` on GNOME pointed at the "configs" row; its row position is corrected so all three skins outline "backups".
  - Gallery scenes fixed (scene set-up only, no app change): `session-form-forwards`, `settings-layouts` (the Data group is left out so the page ends at Layouts), `palette-query` and `palette-settings-hit` (typed once the palette is open), `tunnels-popover`, `tunnel-menu`, `status-fwd-dots`, `host-key-popover` (their sources and actions are given), `reconnect-banner` (the 5 s auto-reconnect had finished before the capture; the delay is 60 s), `highlight-tooltip` and the tab drags on GNOME (positions are read from the terminal, or follow the header-bar tabs), `sidebar-auto-hide` (the setting is set after the settings model has loaded; before, the load overwrote it), `sidebar-recent-menu` (opened at the Recent row), `menu-tools` (no longer forces the macOS skin; every skin shows its own menu), `files-drop` (waits for the listing; the drop mark is the outline on the folder row).
- **Minor:** the Import dialog's results step drops its "Choose the sessions…" subtitle; the plain session log drops the space a shell writes before a carriage return to force a wrap (`a_space_that_forces_a_wrap_is_not_part_of_the_word`); F2 after a mouse click renames the row in the tests (`f2_after_a_mouse_click_on_a_row_starts_the_rename_in_the_shell`), so the smoke run's failure is not reproduced in our code and is recorded as a driving-tool timing issue.

**Owner change after the stop line (2026-12-13): CLI flavour removed.** The owner called the CLI flavour old and deprecated and allowed breaking changes, so there is no shim and no deprecated path: the concept is deleted. Migration 16 (`SCHEMA_VERSION` 16) drops `saved_sessions.cli_flavour` and `paste_presets.auto_for` (test `version_16_drops_the_flavour_columns_and_keeps_every_row`). What replaced each use:
- **Command warning** (`nsn_term::safety`): every rule applies to every session. The rules that were gated (`edit`, `commit`, `request system halt|power-off|reboot`, `execute formatlogdisk|factory|shutdown`) now match by command text everywhere. The alternatives that were gated are offered when the text has that vendor's shape: `show | compare` and `commit check` for a Junos `commit` (the word alone or with a Junos option, not `git commit`), the Junos `request system` pair, and the FortiOS `execute shutdown` pair. `analyse(command, hostname)` and `alternatives(command)` lost their flavour parameter.
- **Session Guard**: runs for every saved SSH session when `guard.enabled` is on. Telnet sessions never had Guard plumbing and still have none, and a direct (quick) connection stays unguarded. The only predicate needs facts from the session's own IOS `show` output and passes while they are unknown, so on other devices it never holds. Broadcast Command holds a shutdown on every target in Enforce mode (the broadcast Guard test now has two undeclared targets, both held).
- **Token matchers**: both interface forms are always allowed (the old `Auto`); `Matcher::allowed_for` and `Matchers::for_flavour` are gone.
- **Paste steps**: Strip comments drops lines starting with `!` or `#` (the old code chose one leader by flavour and used `#` for Auto; both now apply, so the IOS preset's step still strips `!` lines; golden file `strip-comments.out.txt` follows). Strip prompts accepts every shape the per-flavour code recognised (Cisco-style, Junos, PAN-OS and Linux). `apply_steps(text, steps)`.
- **Paste presets**: no `auto_for` in the record, draft, store, editor dialog, settings rows or seeds, and the setting `paste.apply_flavour_preset` is removed. A paste review always starts on Raw; Paste Raw is therefore the same as Paste (the action is kept, and the owner may want to drop it).
- **SFTP start folder**: the session's `sftp_start_path`, else the server's `realpath .`, else `/`. The per-flavour folders (`flash:/`, `bootflash:/`, `harddisk:/`, `/var/`) are gone.
- **Assistant context** (`AssistantContext`): the `cli_flavour` field is gone.
- **Session form**: the CLI flavour picker is removed from the Terminal page, and the SFTP start folder's help says "Empty: your home folder."
- **Importers**: the sessions file (JSON 2.0) no longer writes `cli_flavour` and ignores it when a file from the old app has it; the CSV has no such column (its header never carried one) and a column of that name would be ignored; the NetStacks Terminal importer no longer reads `cli_flavor` and lists it once under "Not imported".
- **Gallery**: no scene set a flavour; the paste-preset sample data lost its Auto-for lists. Every scene still builds.
- **Docs**: `docs/00` §16 (the CLI Flavor rows are Dropped, "owner 2026-12-13: deprecated"; summary counts follow), `docs/01`, `docs/03`, `docs/05` and `docs/06` describe the neutral behaviour. The historical task text above (T2, T3, T10, T13, T17) is left as written.

## Owner decisions (2026-12-01)

- **OUI vendor data:** bundle the IEEE registry CSVs, with their terms recorded beside the file. Wireshark's GPL list is refused.
- **ASN lookups** through Team Cymru DNS are opt-in and off by default. Until enabled, the hover card shows OUI and reverse DNS only.
- **PuTTY import** reads a `.reg` export on every OS. There is no `winreg` and no Windows-only code of ours.
- **Recordings** capture output only, scrubbed; typed input is never recorded (`docs/03` §3 is updated).
- **The remaining open questions below take the packet's recommended option** unless the owner says otherwise:
  - broadcast and standalone tunnels are Local-only backend services;
  - paste review stays mandatory;
  - dropped tab-group rows stay dropped;
  - Undecided settings rows follow the inventory's proposals;
  - logs and recordings live under the app data directory;
  - Ping, Traceroute and MTR are typed without Return;
  - laptop whois is out of M2;
  - no OS notifications;
  - a Tools menu;
  - the tunnels status button shows only while tunnels exist;
  - single-pane SFTP;
  - Send Break is added;
  - the docs/00 §13 data directory is corrected to `com.netstacks.terminal`.
- **M2-T1 starts now** (owner: "Do it m2"). It does not wait for a separate M1.5 sign-off; the owner checks UI changes on their Mac as tasks land.

## Open questions for the owner

1. **Exit-evidence scope.** `docs/05` says every Keep and Change row of §§2–7, 9, 11, 13. Some of those rows belong to other milestones: auto-update (M4), the accessibility audit (M4), SNMP communities (M3), AI provider keys (M3) and the controller columns (M5/M6). **Recommend:** record those as owned by their milestone, not as M2 gaps.
2. **Recording input.** `docs/03` §3 says input is recorded, scrubbed, and suppressed while echo is off. The client cannot see a remote PTY's echo state, and the old app recorded passwords. **Recommend:** record output and resize only, and update `docs/03` §3 (T8).
3. **Broadcast Command path.** The old app opened a fresh exec connection per target. `docs/01` §3 defines no bulk method; it routes multi-send through tab inputs only. **Recommend:** a Local-only optional `BulkExec` sub-service, with the command warning and the Guard predicate applied before anything is sent, recorded in `docs/01` §3. The alternative is broadcast to open tabs only (multi-send), and dropping the results list.
4. **Live tunnel service.** `docs/01` §3 says "no live tunnel-mutation API is invented ahead of the controller relay contract". Standalone tunnels need start, stop and status. **Recommend:** a Local-only `Backend::tunnels()`, `None` for controller backends until the relay contract exists.
5. **Paste settings against `docs/03` §7.** The old switches "Enable advanced paste" off and "Confirm multi-line pastes" off would bypass the binding paste review. **Recommend:** keep the review mandatory for any line break, build the preset switch, and offer only a stricter "confirm single-line pastes too".
6. **OUI data, ASN source, PuTTY on Windows.** See the three OWNER DECISION rows in the dependency table.
7. **Whois.** The old app ran the system `whois` binary. **Recommend:** omit laptop whois in M2, and move the whois rows to M5, where RDAP over HTTPS could use the controller milestone's `reqwest`.
8. **Detected-token commands.** Ping, Traceroute and MTR were sent with CR. **Recommend:** type them without Return, as snippets do (T4).
9. **Tab groups.** Rows that the 2026-11-30 decision dropped still read M2 (Change): §16.2 Group Selected Tabs and Save Tabs as Group, §16.9.5 "Drag a tab onto a group row", §16.9.6, and §16.14 Launch dialog. **Recommend:** mark them Dropped per that decision. Saved layouts stay: open in a new window and connect (T14).
10. **Custom command items** in the terminal menu (§16.4) read Keep, while the Custom Actions tab is Dropped (§16.15.26). **Recommend:** Dropped, with the Snippets submenu covering the need.
11. **Undecided §16.15 rows.** The packet follows these proposals unless told otherwise:
    - Line Numbers: Drop.
    - Status bar Reset: Keep.
    - Show Keyboard Shortcuts: Keep.
    - Compact Mode: Drop.
    - Hostname display, the three rows: Keep.
    - Left Sidebar Pinned: Drop (responsive collapse exists).
    - Enrichment TOML backup: Drop.
    - Custom matcher editor: Drop (built-ins only).
12. **Where files live, and reveal.**
    - Session logs and recordings default to the data directory (`docs/01` §8); the old app used `~/Documents/NetStacks/`. **Recommend:** the data directory, with a chooser for logs.
    - GPUI at the pin has `App::reveal_path` and `open_with_system`, while `docs/05` §5 lists Finder or Explorer reveal as v2. **Recommend:** use the toolkit call ("Show in Finder", "Show in Explorer", "Show in Files"), and move that row out of §5.
13. **Seed and backup contents.** **Recommend:**
    - A shareable seed also drops clipboard history and recents, which are personal and may hold device output.
    - A full backup is the database only, with no recordings or logs, so no archive crate is needed (`docs/01` §5 mentions zip or tar).
14. **OS notifications.** GPUI has no notification API. `notify-rust` would work on Linux only. **Recommend:** none in M2; finished transfers and disconnects show in the status line. The §13 row is recorded with that reason.
15. **Old data the importer cannot reach.**
    - Most old terminal settings lived in the webview's localStorage. **Recommend:** do not read webview storage; list what was not imported.
    - `docs/00` §13 names `net.netstacks.Terminal/`; the old app actually uses `com.netstacks.terminal/`, which holds only runtime files. T17 corrects §13.
16. **Tools menu.** The old app had one; `docs/06` §4.1's menu tree has none. **Recommend:** add Tools, holding the settings shortcuts and Import (T14).
17. **Mapped keys send Return.** That is the feature's point, unlike snippets. **Recommend:** keep it, behind the command warning and Guard.
18. **Status-line slot for tunnels** (still open since `docs/00` §16, Owner decisions). **Recommend:** a Tunnels button shown only while tunnels exist (T9).
19. **SFTP layout.** **Recommend:** one remote pane in the platform's list-view style (T10), with the OS file manager as the local side through drag and drop and pickers; no dual-pane view. Also confirm **Send Break** for Telnet, SSH and serial. The old app had none; it is added in T6 and T7.
