# 08. M0 work packet

> Status: 2026-11-29. Tasks T1 to T5 are for an implementing session (any model). Tasks T6 to T8 are reserved for the design session and are **not** to be started by the implementer. Each task is one branch and one pull request, reviewed against this packet and the binding docs before merge.

## Stop line

**Stop after T5 is merged.** Do not begin T6, T7 or T8, and do not modify anything they own: `nsn-core::error`, `nsn-backend`, `nsn-ui::widgets::{modal, popover}`, `nsn-ui::skin`, or any `WindowOptions`, menu, or window-chrome code. If a T1–T5 task seems to need one of those, write the need into the PR description and stop there.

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

## Reserved for the design session (do not start)

- **T6.** `nsn-core` typed errors and `UserFacing`; the `Backend` trait and sub-traits (`docs/01` §3 and §7).
- **T7.** `nsn-ui::widgets::{modal, popover}` with focus trapping, inert page, Enter-never-trusts, accessibility node attributes (`docs/06` §6 and §7).
- **T8.** The three skins' window setup: `WindowOptions` per platform, native menus, the floating sidebar, the title-bar tabs, the header bar (`docs/06` §4 and `docs/02` §7).
