# 08. M0 work packet

> Status: 2026-11-30. Tasks T1 to T5 were for an implementing session (any model). On 2026-11-30 the owner lifted the design-session reservation on T6, T7 and T8, and replaced pull requests with direct commits to `main` for now: each task is still one branch, verified against this packet, the binding docs and the four gates, then fast-forwarded into `main` and pushed.

## Stop line (updated 2026-11-30: stop after T8)

**Stop after T8 is on `main`.** M1 work (`docs/05`) is not started from this packet. If a task seems to need something outside its scope, record the need in its commit message and the task section here, and stop there.

## Ground rules for every task

- Read `CLAUDE.md` and the binding docs it lists before starting.
- `#![forbid(unsafe_code)]`, no dead code, no placeholders, tests in the same PR.
- Dependencies: only those named in `docs/01` §6 and §2, at the versions there or newer patch releases. Adding any other dependency is a question for review, not a decision.
- GPUI is imported only by `nsn-ui`. Pin: `gpui` and `gpui_platform` at the revision in `spikes/spike-gpui/Cargo.toml`.
- Each PR description lists: what was built, how it was tested, what was left out and why.

## T1. Workspace and CI

Create the Cargo workspace from `docs/01` §2: `netstacks-native` (bin, a `main` that opens one empty GPUI window titled "NetStacks" and exits cleanly on close), and empty-but-compiling library crates `nsn-core`, `nsn-backend`, `nsn-term`, `nsn-ssh`, `nsn-telnet`, `nsn-serial`, `nsn-vault`, `nsn-store`, `nsn-ai`, `nsn-backend-local`, `nsn-backend-controller`, `nsn-ui`, `nsn-update`, each with its `lib.rs` doc comment stating its purpose from the table in `docs/01` §2 and `#![forbid(unsafe_code)]`. Workspace lints: `unsafe_code = "forbid"`, `missing_docs = "warn"` promoted to deny in CI, clippy pedantic. `rust-toolchain.toml` 1.100.1. `deny.toml` allowing Apache-2.0, MIT, BSD-2/3, ISC, Zlib, Unicode, MPL-2.0 (file-level, noted), denying GPL and unknown. GitHub Actions: fmt, clippy, test, deny, on ubuntu, macos and windows runners (windows may be `continue-on-error` until a Windows machine has confirmed the toolchain; say so in the workflow).

Acceptance: `cargo build`, `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo deny check` pass locally; CI green on Linux and macOS.

## T2. `nsn-store`: SQLite schema v1 and migrations

`rusqlite` (bundled), WAL, foreign keys on, files 0600 on Unix. `PRAGMA user_version` migrations as an ordered list of SQL steps applied in one transaction each; a test asserts that applying all migrations to an empty database and to a database at each prior version yields the same schema. Tables for v1 (columns from `docs/00`, `docs/01` §8, `docs/03` §2.3 and §5.1): `settings`, `folders`, `saved_sessions`, `credential_profiles` (metadata only; secrets are vault records), `jump_hosts`, `tunnels`, `host_keys`, `vault_meta`, `vault_records`, `clips`, `recordings`, `highlight_rules`, `terminal_themes`, `controller_profiles`, `window_layouts`. Repositories with typed structs and `Patch` updates (`Set | Clear | Keep` per field, `docs/01` §7), no `Option<Option<T>>`. One data directory per OS as `docs/01` §8.

Acceptance: round-trip tests per repository; migration test; a test that a `Patch` with `Clear` nulls a field and `Keep` leaves it.

## T3. `nsn-term`: terminal model

Port `spikes/spike-common` into `nsn-term` as product code: `TerminalModel` on `alacritty_terminal` 0.26 fed from bytes, resize, scroll, damage, runs per visible line with resolved colours from a `TerminalTheme` (the 12 built-ins of `docs/00` §11 as data, plus custom), selection (click, drag, double-click word, triple-click line; copy as plain text), regex search state (next, previous, match count), mouse-mode reporting helpers (which events to encode given the terminal's mode), bracketed paste and OSC 52 policy flags, highlight rules applied as an overlay on cell attributes. No PTY use except a `local_shell` module that uses alacritty_terminal's `tty` for the local shell tab.

Acceptance: transcript tests (recorded device output in `tests/transcripts/*.ansi` with expected rendered text), selection and search tests, a 100 MiB feed test that stays under 3 s in release on CI's Linux runner.

## T4. `nsn-ui::tokens`

The `Theme` struct from `docs/06` §2 and §3: colour tokens, typography, spacing, radius, elevation, motion; `Theme::light()` and `Theme::dark()`; `Skin::{MacOs, Windows11, Gnome}` and `fn tokens(skin, theme) -> Theme` applying the per-skin overrides from the table in §3 (values only; no window code). A contrast test asserts every text/background and control/background pair in §2 meets WCAG 2.2 AA (4.5:1 and 3:1) in both themes.

Acceptance: the contrast test; a snapshot test that serialises both themes for all three skins so a token change is visible in review.

## T5. `nsn-ui::views::{terminal, table}` from the spike

Port the spike's terminal element and `uniform_list` table into `nsn-ui` as views that read tokens (no literal colours), take their data from `nsn-term` and from a `TableSource` trait (cursor-paged, so a controller list can back it later), and expose accessibility roles and labels as the spike does. No window, no skin, no menus, no modal: the views render inside whatever container the design session later provides. A `cargo run --example terminal_view` in `nsn-ui` opens a bare GPUI window with the view and feeds `OutputGenerator` output, for manual checks.

Acceptance: the example runs on Linux (Xvfb) and macOS; the table scrolls 10k rows with per-row accessibility nodes only for visible rows; clippy clean.

## T6. Core domain types and backend contracts (permitted)

Implement `nsn-core` typed errors and `UserFacing`, the shared domain types and `Secret<T>`, and the `Backend` facade and sub-traits in `docs/01` §3. The final method lists and the `nsn-backend` → `nsn-term` dependency are recorded in `docs/01`. Acceptance: the four gates; `UserFacing` tests for every error variant; capability and secret-redaction tests; a dyn-compatible in-memory backend fake with absent optional services; and the host-key prompt/answer round trip plus its 120 s timeout using paused Tokio time.

## T7 and T8 (released by the owner on 2026-11-30)

- **T7.** `nsn-ui::widgets::{modal, popover}` with focus trapping, inert page, Enter-never-trusts, accessibility node attributes (`docs/06` §6 and §7).
- **T8.** The three skins' window setup: `WindowOptions` per platform, native menus, the floating sidebar, the title-bar tabs, the header bar (`docs/06` §4 and `docs/02` §7).

## Review of T1–T5 (2026-11-29) and T5.1

**Verdict: accepted.** All gates pass locally and in CI on Linux, macOS and Windows; no `unsafe`, no placeholders, no dependency outside the list, GPUI confined to `nsn-ui`, every crate tested. The defects below are follow-up work in one PR, **T5.1**, which the implementer may do. The stop line then moves to "stop after T5.1 is merged".

### T5.1 Fixes from review (implementer)

1. **Font tokens are prose, not font families.** `TypographyTokens::font_ui` and `font_mono` hold strings such as `"SF Mono → Menlo"` and `"system (SF)"`, copied from the table in `docs/06` §3, and `TerminalView` hands `font_mono` to GPUI as a family name, so on macOS the terminal falls back to GPUI's default font. Change both to ordered family lists (`&'static [&'static str]`, for example `&["SF Mono", "Menlo", "DejaVu Sans Mono"]` and `&["Cascadia Mono", "Consolas"]`, `&["monospace"]` on GNOME), resolve the first family the text system can load (and fall back to the platform's default monospace), and add a test that every list entry is a bare family name. `docs/06` §3 now states the lists. (Cause: the design doc; not the implementer's error.)
2. **Schema v1 is missing fields the inventory requires.** Because nothing has shipped, migration 1 may still be rewritten in place (rule: until the first release, migration 1 is editable; afterwards only appended migrations). Add to `credential_profiles`: `kind TEXT NOT NULL CHECK (kind IN ('password','key','agent','certificate'))`, `snmp_version`, `snmp_community_record_id` (vault record), `auto_commands TEXT` (JSON array), `jump_host_id`. Add to `saved_sessions`: `legacy_algorithms INTEGER NOT NULL DEFAULT 0`, `keepalive_seconds INTEGER`, `auto_commands TEXT`, `osc52_policy TEXT NOT NULL DEFAULT 'disabled'`, `log_to_file INTEGER NOT NULL DEFAULT 0`, `record INTEGER NOT NULL DEFAULT 0`, `agent_forwarding INTEGER NOT NULL DEFAULT 0`. Add `CHECK` constraints on closed sets the way `host_keys.source` has one: `saved_sessions.protocol IN ('ssh','telnet','serial','local','console')`, `tunnels.direction IN ('local','remote','dynamic')`, `saved_sessions.serial_parity`, `serial_flow_control`. Update the repositories, patches and tests.
3. **Windows CI is no longer advisory.** It passed on every run; remove `continue-on-error` for `windows-latest` and note the change in the workflow comment.
4. **No panics on the product path.** `nsn_ui::run` uses `expect` when the window cannot open. Print the error to stderr and exit with a non-zero status instead; the `# Panics` section goes away. The `expect` in `nsn-term/src/theme.rs` (built-in default theme) is acceptable because the value is a compile-time constant; add a unit test that `builtin("default")` exists so the invariant is tested rather than assumed.
5. **Note, no change:** `TerminalElement` shapes every run on every frame with no per-line cache. Acceptable for M0. The first time a profile shows it in a frame budget, add a line cache keyed by run text and style, as Zed's terminal does.
6. **Note, no change:** keyboard input to the device and "any key scrolls to bottom" are not in `TerminalView`; they arrive with the session wiring in T6+ by design.

Acceptance for T5.1: the four gates; the font-family test; the migration test still passing with the rewritten migration 1; CI required on all three OSes.

## Second review of T1–T5.1 (2026-11-29) and T5.2

Gates pass again (fmt, clippy pedantic, `cargo deny`, 73 tests; the release throughput test feeds 100 MiB in 1.7 s). T5.1 did what was asked. A second, adversarial read of every file found defects that the existing tests do not reach. They are one more implementer PR, **T5.2**; the stop line moves to "stop after T5.2 is merged". Each item names the file and the failing scenario; add a test for each bug that reproduces it first.

### T5.2 Bugs (must fix)

1. **Backward drag selection loses both end cells** (`nsn-term/src/model.rs` `select_click` always `Side::Left`, `select_drag` always `Side::Right`). Scenario: text `alpha beta gamma`, click column 9, drag to column 6: alacritty orders the range to (6, Right)…(9, Left) and drops both ends, so the copy is `et` instead of `beta`. Fix: the view passes the side from the pointer's position within the cell (left half → `Left`, right half → `Right`) on both click and drag, as alacritty's own UI does; `select_drag` takes a side. Test: a backward drag copies the full word.
2. **Search position is lost when output scrolls** (`refresh_search` keys matches by screen-relative line; a feed that scrolls the grid shifts every match, so `current` is not found and resets). Scenario: search with three matches, press next twice, a device newline arrives, press next: it restarts from the first match. Fix: track the current match by its text offset in the grid's stable line numbering (alacritty's `Point` plus `grid().history_size()` gives a stable "absolute line"), or re-find the current match by content after a scroll. Test: feed enough to scroll during an active search and assert `current` follows.
3. **Non-bracketed paste is sent raw** (`nsn-term/src/input.rs` `encode_paste(.., false)` returns the text untouched). A pasted `\x1b[2J` or `\x03` goes to the device as a control sequence, and `\n` is not converted to `\r`, which Telnet, serial and most device CLIs require. Fix: when not bracketed, convert `\r\n` and `\n` to `\r` and strip C0 controls except `\r` and `\t` (alacritty's behaviour plus the control strip); when bracketed, keep the ESC strip. Update the test that currently asserts the raw pass-through. (The multi-line paste modal of `docs/03` §7 is separate and stays deferred to T7.)
4. **Adjacent wide characters overlap** (`nsn-ui/src/views/terminal.rs` shapes a merged run of wide cells with `force_width = cell_width`; gpui advances one cell per glyph, so `界界` draws the second glyph one cell too far left). Fix: split runs at wide characters so each wide glyph is its own run with `force_width = 2 × cell_width`, or shape wide runs with the doubled width. Test: a snapshot with two adjacent wide characters produces runs whose columns advance by two.
5. **Trackpad scrolling is 10 to 20 times too fast** (`scroll_lines` rounds and clamps every non-zero delta to at least one line, with no remainder). Fix: keep a fractional pixel remainder in the view and scroll only whole lines. Test: ten events of 2 px at a 19 px line height scroll one line, not ten.
6. **`tokens()` discards reduced motion** (`nsn-ui/src/tokens.rs`: the Windows 11 and GNOME branches overwrite `motion` unconditionally, so `tokens(Skin::Gnome, Theme::dark().with_reduced_motion())` has 150/250 ms motion). Fix: apply the skin override and then re-apply reduced motion if the input had it (or make `with_reduced_motion` a flag the override respects). Test both orders.
7. **Font enumeration on every frame** (`TerminalView::prepaint` and `TableView::render` call `window.text_system().all_font_names()`, which at this gpui revision collects, sorts and dedups every installed font name per call). Fix: resolve the family once per view (on construction and when the theme changes) and store the chosen `SharedString`. Test: a counting fake confirms one resolution across many renders where the harness allows; otherwise assert the resolved family is cached in the view state.
8. **No way to size the model from the view** (`TerminalView` keeps cell geometry private; the example fixes the model at 100×30 and never resizes; a resized window clips the grid and the device never learns the new size). Fix: after prepaint computes the geometry, if the grid that fits the bounds differs from the model's size, resize the model and emit `TerminalViewEvent::Resized { columns, lines }` through `cx.emit`, so the session wiring in T6 can send a window-change; expose `grid_size()`. Test: a bounds change leads to a model resize and one emitted event.
9. **All-`Keep` updates are indistinguishable from "row not found"** (`nsn-store` `update_by_id` returns `false` when there are no assignments). Decide and document: `update` returns whether the row exists; with no assignments it runs `SELECT 1 … WHERE id = ?` and returns that. Also require `updated_at` to be `Set` whenever any other field is `Set`: make `updated_at` a plain `i64` argument of `update`, not a patch field, so a stale timestamp is impossible. Update tests that currently assert `false` for an existing row.
10. **Migration race** (`schema.rs` `migrate` reads `user_version` outside the transaction; two processes opening a new store both see 0 and the second fails with "table already exists"). Fix: `BEGIN IMMEDIATE`, re-read `user_version` inside, then apply. Test: the migration path tolerates a second `Store::open` on the same new file.

### T5.2 Smaller fixes (do in the same PR)

11. `local_shell::read` calls a non-blocking PTY reader directly and returns `WouldBlock` when idle; there is no poll or wait. Either expose alacritty's `EventedPty` registration so T6 can drive it from a reader thread, or provide a blocking `read_blocking` on a dedicated thread. Document which, and add a test that spawns `/bin/sh -c 'echo hi'` and reads `hi` (Unix only, `#[cfg(unix)]`).
12. The model's event queue grows without bound if nobody drains it (every `feed` pushes `Wakeup`; a device spamming `\e[6n` queues a `PtyWrite` each). Cap it (drop the oldest `Wakeup`s; never drop `PtyWrite`), and stop pushing a synthetic `Wakeup` from `feed`: the caller already knows it fed.
13. `visible_highlights` allocates a lines × columns overlay even with no rules; return early. `HighlightRule::new` accepts an empty pattern that matches every cell; refuse it with `PatternError`.
14. Run coalescing compares hyperlinks by URI only; two adjacent OSC 8 links with the same URI and different `id` merge. Compare the whole hyperlink.
15. `Dim*` named colours and `DimForeground` resolve to the undimmed palette; apply alacritty's 2/3 scaling in `named_color`, and render SGR 2 the same way instead of 0.7 alpha, so dimming is consistent and background-independent.
16. GNOME font list: `"monospace"` is a fontconfig alias and is never in `all_font_names()`, so the user's configured monospace font is skipped and `DejaVu Sans Mono` wins. Verify whether gpui's Linux text system resolves the alias when asked for `Font { family: "monospace" }`; if it does, try the alias through `resolve_font` before name matching; if it does not, record that fontconfig aliases need a later change and keep the list.
17. `clips.session_id` and `recordings.session_id` have no foreign key; add `REFERENCES saved_sessions(id) ON DELETE SET NULL` (a clip or recording outlives its session, but should not dangle). Document in the folder repository that deleting a folder moves its sessions and subfolders to the root, and in the vault repository that deleting a record nulls every profile reference to it.
18. `Dotted`, `Dashed` and `Double` underlines draw as single; the block cursor does not turn hollow when the view is unfocused; the cursor over a wide character is one cell wide. Fix the cursor cases now; leave the underline variants with a note (gpui's `UnderlineStyle` has no dotted or dashed).
19. `paths.rs` honours a relative `XDG_DATA_HOME`; the XDG spec says to ignore it. Ignore it and fall back to `~/.local/share`.
20. Tests to add for existing logic with no coverage: table page eviction, `Pending` → `Ready` transition, cursor propagation on a non-neighbouring jump (document that a pure cursor source cannot jump; it walks pages and shows `Pending` rows with a loading label, not blank rows with empty accessible names).

Acceptance for T5.2: the four gates; one new test per numbered bug above; the release throughput test still under 3 s.
