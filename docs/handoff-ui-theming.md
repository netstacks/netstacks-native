# Handoff — netstacks-native `ui-theming` worktree

Date: 2026-12-11 (evening). Stopped by owner request mid-session.
Worktree: `/Users/cwdavis/.local/share/opencode/worktree/d9f227/ui-theming` (branch `ui-theming`)
Main checkout: `/Users/cwdavis/scripts/netstacks-native` (branch `main`)

## Task

Two pieces of work remain, in this order:

1. **Finish and ship P4** (native hover-enrichment integrations) — code is complete and
   clippy/fmt-clean; only `cargo test` + `cargo deny` re-runs, commit, merge, push remain.
2. **Implement the owner's requested macOS Settings left-sidebar layout** — design fully
   pinned below; needs implementation, gates, docs, commit, merge.

## Context

netstacks-native is a Rust/GPUI SSH terminal app. The `ui-theming` branch carries M2-era
UI work. Four gates per change, every time, before merge:

```
cargo fmt --check
cargo clippy --all-targets -j3 --features runtime-shaders -- -D warnings
cargo test -j3 --features runtime-shaders
cargo deny check
```

- Always `CARGO_TARGET_DIR=~/.cache/nsn-targets/ui-theming` (shared target dir — cargo runs
  serialize on its lock; NEVER run two cargo commands at once, and NEVER edit files while a
  gate chain runs — a mid-run edit raced a clippy log once and burned a cycle).
- Workspace clippy runs `pedantic` + `-D warnings`; expect cast/match-arm lints on new code.
  Codebase precedent for provably-safe casts: scoped `#[allow(clippy::cast_*)]` with a
  justification comment (see `crates/nsn-backend/src/highlighting.rs:323`).
- Commit trailer, always: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
- Ship = commit on `ui-theming` → `git merge --ff-only ui-theming` in the main checkout →
  `git push origin main`. No PRs, ever. Docs updated in place (no changelog files).
- The owner verifies visuals interactively on their Mac (this shell runs ON their Mac).
  Headless GPUI captures are environmentally broken — never fabricate a visual review.
- Gate logs convention: `/private/tmp/opencode/<work>-<gate>.log`, one line `GATE=<exit>` appended.

## Git state (exact)

- `main` = `origin/main` = `36437d5` ("Retrigger CI", empty commit)
  ← `ed3f3f9` ("Let the macOS settings toolbar wrap; leave the window's width alone" —
  the macOS Settings bug fixes, merged+pushed this session)
  ← `f377147` (skin picker, "Let anyone pick any window layout in Settings → Appearance")
- `ui-theming` worktree = `ed3f3f9` + **uncommitted P4 changes**: 23 modified files +
  untracked `crates/nsn-backend-local/src/enrich/integrations.rs` (~1,450 insertions).
- **No stashes remain** (the P4 stash was popped cleanly; auto-merge with the skin-note
  edit in `rows.rs` was verified correct).
- `git log --oneline -1` in the worktree should show `ed3f3f9`.

## P4 — native hover-enrichment integrations (status: gates 3 of 4 done)

What it is: hover enrichment cards can now read from **Crawler** and **NetBox** when the
owner configures base URLs in Settings → Enrichment (new `Kind::Url` rows for
`CRAWLER_URL`, `NETBOX_URL` and a `Kind::Text` row for `NETBOX_API_TOKEN`). Requirements
that shaped the code: configurable base URLs; **off/silent by default when unconfigured**
(`Shared::available` skips asking entirely — matches the old Tauri app's null-drop);
read-only consumption (no CRUD UI); exact Tauri behavior minus the agent middleware.

Delivered pieces (all in the working tree, uncommitted):

- `crates/nsn-backend/src/enrichment.rs` — `EnrichSource` 11 variants (ids/labels/
  `is_integration`/`applies_to`), `SessionInfo`, `Integrations`, `FactTone`, `Fact.tone`.
- `crates/nsn-backend-local/src/enrich/integrations.rs` (NEW) — encode/substitute/walk/
  project_first/display/format_uptime/relative_time/civil round-trip/status_tone/plan/facts,
  `Transport` trait + reqwest `Http` impl (`Authorization: Token` header), ~20 unit tests.
- `crates/nsn-backend-local/src/enrich/mod.rs` — `Shared::available` filter (now an
  associated fn — no `&self`), composite cache keys `{base}\u{1}{value}`, dispatch arms.
- `crates/nsn-backend-local/src/enrich/tests.rs` — FakeTransport end-to-end tests (URL
  capture, auth header, per-base-URL caching, silence when unconfigured); new `CallLog`
  type alias (type_complexity lint).
- reqwest 0.12 (`default-features=false`, features `rustls-tls-native-roots`+`json`) added
  to workspace + `nsn-backend-local` manifests (Cargo.toml/Cargo.lock modified).
- UI: `Kind::Url`/`Kind::Text` + parsing/validation; `RowControl::Text` plumbing;
  enrichment settings keys/declarations/help; `EnrichSettings::integrations()` +
  configured-filter in `sources_for`; `LookupContext{integrations,session}` threaded
  through `show_hover`/`show_attached`/`begin`; `lookup_context()` in `shell/enrich.rs`;
  status pills (`Control::Pill`, `Tone::Info`); gallery `FakeEnrichment` arms +
  `Scene::EnrichInterface` ("enrich-popover-if") seeding configured URLs via
  `shell.terminal_settings()`.
- Docs updated in place: docs/01 §3, docs/03 security paragraph (egress once configured;
  token storage), docs/06 (card+pills+Integrations group), docs/11 M2-T4 dated addendum
  (deliberate policy reversal on silence-when-unconfigured).

Deliberate parity quirks (kept faithfully from Tauri, flagged to owner as follow-ups):
- crawler_port/crawler_neighbor templates carry no `{token}` — both answered from the
  session device's FIRST recorded neighbour.
- `{session_host_ip}` resolution NOT ported (no built-in seed uses it).

### Gate status (this is where work stopped)

Last full cycle (`/private/tmp/opencode/p4d-*.log`) was killed by the owner's stop order
after completing:

- fmt: **FMT=0** ✓ (`p4d-fmt.log`)
- clippy: **CLIPPY=0** ✓ (`p4d-clippy.log`) — took 4 cycles; all 25 pedantic errors fixed
  (implicit_clone→clone, match_same_arms merged + unnested_or_patterns nesting,
  collapsible_if→`.ok().filter()` idiom, cast allows with comments, `i64::try_from` in
  now_secs, let-else in plan, assert_is_empty→assert_eq, CallLog alias, gallery
  `clone_into` for assigning_clones).
- test: **NOT COMPLETE** — `p4d-test.log` was mid-run when killed. Last full green test run
  was `p4b-test.log`/`p4c-test.log` (TEST=0, 63 suites ok) but those predate the final lint
  fixes. **Re-run required.**
- deny: **NOT RUN** in this cycle (p4c-deny was DENY=0 on a near-identical tree).

### Remaining P4 steps

1. `cargo test -j3 --features runtime-shaders` then `cargo deny check` (serialize!).
   Known flake: `nsn-ssh` test `a_closed_port_is_reported_as_refused` is timing-flaky under
   parallel load (ephemeral-port race; passes in isolation) — not caused by P4.
2. Commit P4 on `ui-theming` (all 24 files incl. untracked `integrations.rs`) with the
   trailer. Suggested subject along existing style:
   "Let hover cards read Crawler and NetBox once you point them at one" — body should
   mention: silent-when-unconfigured policy, read-only, token stored as a setting,
   parity quirks kept.
3. `git merge --ff-only ui-theming` + push in `/Users/cwdavis/scripts/netstacks-native`.
4. Owner visual check: `cargo run -p nsn-ui --example skin_gallery -- gnome enrich-popover-if`
   (seeds configured URLs; shows pills + integration answers) and the real app with
   URLs/tokens configured in Settings → Enrichment.

## macOS Settings left-sidebar layout (owner request, NOT started)

Owner (verbatim): *"just use the left side layout for setting in macos its cleaner"* —
i.e. replace the macOS Settings window's toolbar-of-icon-tabs with a left sidebar, the
Ventura+ System Settings idiom. (Background: earlier same-day fixes `ed3f3f9` made the
toolbar wrap and stop snapping width — those stay for the *width* behavior; the toolbar
itself gets replaced for macOS only.)

### Pinned design (verified against the code, ready to implement)

In `crates/nsn-ui/src/settings/window.rs`:

- **Rewrite `render_macos`** (~line 673) on the GNOME pattern (`render_gnome`, ~line 836):
  - Root: `div().flex().flex_row().size_full()`.
  - Sidebar: `surface(Surface::DockedSidebar, theme).id("settings-sidebar")` +
    `.window_control_area(WindowControlArea::Drag)` (window stays draggable; Drag areas
    coexist with clickable buttons — the old toolbar proved this),
    `.flex_none().w(px(f32::from(theme.size.sidebar - spacing.space_2))).h_full()`
    (`size.sidebar` = 256 default token).
    - First child: traffic-light clearance spacer
      `.child(div().flex_none().h(px(f32::from(spacing.space_5 + spacing.space_1))))`
      — lights are positioned at (12,12) by `open_settings_window` and float over the
      sidebar top, Finder/System-Settings style.
    - Then a nav container: `.flex().flex_col().flex_1().min_h_0().overflow_y_scroll()`
      (**`overflow_y_auto` DOES NOT EXIST in this gpui rev — verified; use
      `overflow_y_scroll`**), `.p(space_1).gap(px(2.))`, containing the search field
      (`div().pb(space_1).child(self.search.clone())`) then the nav rows — same order and
      spacing as `render_gnome`'s sidebar.
  - Content column: `.flex().flex_col().flex_1().min_w_0()` with:
    - a header: `surface(Surface::Bar { top: false }, theme).id("settings-header")` +
      Drag area + `.flex_row().items_center().flex_none().h(px(theme.size.header))` +
      `.px(space_3)` + `text(TextRole::PageTitle, theme, title)` (left-aligned);
    - then `page`, then `status` (status line unchanged).
- **`nav_button`** (~line 595): collapse the `Skin::MacOs` stacked branch into the
  `Windows11 | Gnome` row branch (`Button::icon_label(...).row(true).variant(Quiet)`),
  keeping the distinct a11y ids: macOS `settings-tab-{id}`, others `settings-nav-{id}`
  (verified: no tests/docs reference these ids, but keep them anyway).
- **Keep** `fit_to_page`/`schedule_fit` exactly as they are after `ed3f3f9` (height-only
  fit, `size(viewport.width, wanted)`, 1px threshold, clamp 320..display−80). The chrome
  measurement (`viewport.height - page_scroll.bounds().height`) still works under the new
  layout. `MACOS_WIDTH` is already deleted — do not reintroduce a fixed-width resize.
- Window open size (workspace.rs `open_settings_window`): macOS opens 1040×560 — fine as-is.

### Docs to update in the same commit (docs/06-ui.md)

- §4.4 intro bullet: "**macOS** follows Xcode's settings: toolbar icon tabs…" → system
  settings idiom (sidebar of sections; window still resizes per page).
- §4.4 "As built" macOS bullet: replace the toolbar/wrap description (written earlier this
  day in `ed3f3f9`) with the sidebar description; KEEP the width-preservation sentence
  (that behavior ships and stays).
- Widget-set/history lines mentioning `Button::stacked` "(the toolbar tab)" (~line 357):
  after this change `Button::stacked` has no in-crate caller (verified: only
  `nav_button` used it). Keep the public widget; adjust the wording so docs don't claim
  it's the settings toolbar tab.

### Gates + ship for the layout change

Full four-gate cycle on the tree (expect possible pedantic lints on new layout code),
commit (suggested: "Give macOS settings the system sidebar"), trailer, ff-merge, push.
Owner verifies visually on their Mac.

## GitHub Actions is broken platform-side (do not chase it)

Since 22:13 UTC 2026-12-11, EVERY push to main produces a phantom run: `name: ""`,
`path: "BuildFailed"`, `conclusion: startup_failure`, zero jobs, no logs, not rerunnable
("cannot be retried"). Runs before 21:47 UTC were green with the identical `ci.yml`
(valid YAML, unchanged, registered `active`, Actions enabled, GitHub status page all-green,
rate limits fine). An empty retrigger commit (`36437d5`) also startup-failed. Community
research (github/orgs discussions #206702, #207957, #208368, #211590, #214835) matches
exactly: either a **billing block** (check Settings → Billing and plans — a failed invoice
blocks Actions account-wide while spending-limit views look healthy) or a corrupted
workflow-routing record needing GitHub support. `ci.yml` has no `workflow_dispatch`, so
manual dispatch is impossible; only pushes create runs.
**Consequence: local gates are the only reliable CI signal right now. Tell the owner to
check billing / contact GitHub support. Do not burn time re-pushing.**

Repo workflows: `.github/workflows/ci.yml` (push+PR; matrix ubuntu/macos/windows),
`.github/workflows/test-build.yml` (workflow_dispatch + `m1-*` tags; unsigned macOS arm64
build for the owner).

## Owner-verification backlog (needs the owner's Mac, cannot be automated)

- Skin picker (`f377147`): Settings → Appearance → Window layout → pick → **restart app**
  (applies at next start by design; the status line now says so — added in `ed3f3f9`).
- macOS Settings fixes (`ed3f3f9`): toolbar wraps at narrow widths; window keeps its width
  when fitting; theme row still restyles everything live.
- P4 + sidebar layout: as described in their sections above.
- Gallery scenes: `cargo run -p nsn-ui --example skin_gallery -- gnome settings`,
  `... windows11 settings`, `... gnome enrich-popover-if`.

## Constraints (must-not / must-preserve)

- App-wide palette stays the original cool blue/violet (a warm retune was reverted in
  `fde79a7`; do not retune). Only the hover enrichment card looks special.
- `-j3` on every cargo command; always `--features runtime-shaders` (plain check fails on
  gpui metal shaders); always the shared `CARGO_TARGET_DIR`.
- No PRs; ff-merge into main + push from `/Users/cwdavis/scripts/netstacks-native`.
- Enrichment integrations stay read-only; silent when unconfigured (pinned tests depend
  on it); token never leaves for unconfigured hosts.
- P4 is UNCOMMITTED in the worktree — do not `git checkout`/`reset` it away. If a clean
  tree is needed first, `git stash push -u` and pop after (worked cleanly last time;
  `rows.rs` + `docs/06-ui.md` auto-merge fine).
- Never fabricate visual verification; the owner confirms looks interactively.
- Docs update in place with every change (docs/01 architecture, docs/03 security,
  docs/06 UI, docs/11 packet notes with dated addenda).

## Useful paths

- Gate logs: `/private/tmp/opencode/{p4b,p4c,p4d,bug,skin}-*.log` (p4d-test.log is
  truncated mid-run; ignore it).
- gpui source (for API checks): `/Users/cwdavis/.cargo/git/checkouts/zed-a70e2ad075855582/9fa23a0/crates/gpui/`
  (rev `9fa23a0`; e.g. `overflow_y_auto` does not exist, `overflow_y_scroll` does).
- Settings window code: `crates/nsn-ui/src/settings/window.rs` (+ `window/rows.rs`,
  `window/lists.rs`, `window/recordings.rs`, `window/session_logs.rs`).
- Workspace/theme pipeline: `crates/nsn-ui/src/workspace.rs` (`apply_theme` ~line 267,
  `settings_model` ~line 155), `crates/nsn-ui/src/shell.rs` (`set_theme` ~line 1038).