# 09. M1 work packet: Connect

> Status: 2026-11-30. M0 (`docs/08`) is complete on `main`. This packet turns M1 of `docs/05` §1 into tasks. The goal is that **a user can do a day's work on SSH devices**. Each task is one branch, verified against this packet, the binding docs and the four gates, then fast-forwarded into `main` and pushed. That is the owner's rule for now; there are no pull requests.

## Stop line

**Stop after M1-T9 is on `main` and the owner has built and checked it on their Mac with `./terminal-dev.sh`** (M1-T9). Do not start M2 (`docs/05` §1): jump chains, forwards, SFTP, Telnet, serial, recordings, importers and the settings window. If a task seems to need one of them, record the need in the task's commit message and here, and stop.

## Ground rules for every task

- `CLAUDE.md` and the binding docs apply. In particular: `#![forbid(unsafe_code)]`; no dead code, placeholders or stubbed features; `Secret<T>` for every secret; nothing secret on the UI thread except user input; nothing secret in a log.
- **Visibility rule from T8 (`docs/06` §10):** an action, menu item or panel appears only when it works. It does not appear disabled while it waits for a later task.
- **Parallel builds:** every task uses its own `CARGO_TARGET_DIR`, so parallel worktrees never thrash each other. Pass `-j3` to every cargo command.
- **Tests:**
  - SSH tests run against an in-process `russh` server fixture (`docs/01` §10). M1-T9 also runs against a real OpenSSH `sshd` started as the user on a high port.
  - UI tests use `#[gpui::test]`.
  - A visual check under `xvfb-run` with `LIBGL_ALWAYS_SOFTWARE=1` is required for every task that changes what the window shows.
- **CI is part of done.** After every push to `main`, check the GitHub Actions run (`gh run list`, `gh run view --log-failed`) on Linux, macOS and Windows. A red run is fixed before the next task merges. Local gates on this Linux host do not prove the other two platforms.
- **GPUI tests stay deterministic.** No real threads, PTYs or sockets inside a `#[gpui::test]`: GPUI's test scheduler panics on activity from another thread. UI tests use fakes (a fake backend or tab source). Real I/O is tested at the crate level or in a plain `#[test]`.
- **New dependencies:** the ones listed per task are approved here and recorded in `docs/01` §6. Any other new dependency needs a written reason in the task's commit and an entry in `docs/01` §6.

## Dependency decisions for M1

| Need | Crate | Why |
|---|---|---|
| SSH client and test server | `russh` 0.65 (`ring`) | `docs/01` §6.2. |
| Key parsing, fingerprints, `known_hosts` lines | `ssh-key` | `docs/01` §6.2. |
| Vault primitives | `argon2` 0.6, `chacha20poly1305` 0.11, `hkdf`, `sha2`, `getrandom` (OS RNG) | `docs/03` §2.1. |
| Vault envelope (CBOR, versioned) | `ciborium` | `docs/03` §2.3 specifies CBOR and names no crate. `ciborium` is the maintained serde CBOR crate, Apache-2.0, pure Rust. |
| Keychain | `keyring-core` 1.x plus `apple-native-keyring-store`, `windows-native-keyring-store`, `zbus-secret-service-keyring-store` | `docs/01` §6.7. |
| Logging | `tracing`, `tracing-subscriber`, `tracing-appender` | `docs/03` §3. |
| Runtime | `tokio` (rt-multi-thread, net, time, sync, macros) | `docs/01` §5. |

The clipboard uses GPUI's own clipboard API, so no clipboard crate is added.

## Order

```
Wave A (parallel):  T1 vault    T2 ssh    T3 terminal find/copy/paste
Wave B:             T4 local backend + runtime        (needs T1, T2)
Wave C (parallel):  T5 connect flow UI   T6 sessions UI   T7 logs, canary, clipboard history   (need T4)
Wave D:             T8 panes, windows, restore, popovers   (needs T5, T6)
                    T8b skin visual polish                  (needs T8)
                    T8c UI polish pass                      (needs T8b)
                    T9 exit evidence                        (needs all)
```

## M1-T1. `nsn-vault` v1

Implement `docs/03` §2.1 to §2.4 over the existing `nsn-store` vault repositories:

- Key hierarchy: KEK_pw from Argon2id with stored parameters, an optional KEK_dev from a 32-byte device key in the OS keychain, the VDK wrapped by either, and per-record keys from HKDF.
- Envelope exactly as §2.3, including the `check` value.
- Lifecycle:
  - Create, with a 12-character minimum and the common-password list. Derive the list from the controller's list in `~/netstacks-enterprise` (read only) and embed it with its source recorded.
  - Unlock, with five failures then a cooldown of 60 s that doubles up to 15 minutes.
  - Lock, which zeroizes the VDK and every cached secret.
  - Change password, which re-wraps the VDK only.
  - Re-encrypt, which rotates the VDK and rewrites every record in one transaction.
  - Wipe.
  - Remember on this device. It is unavailable, with a reason, when there is no Secret Service.
- Typed record API for the kinds in §2.3: put, get, list, delete, with AAD `kind || record_id || revision`.
- Argon2 runs on the blocking pool. The API is async and never blocks the caller's executor.

Out of scope: the old-format importer (§2.6, M2), and backups and seeds (§2.5, M2).

Tests, from the `docs/03` §8 vault list:
- a wrong password fails at `check`;
- AAD mismatch, and moving a blob to another row, both fail;
- nonce uniqueness over 10⁶ writes, release-only like the throughput test;
- lock zeroizes, asserted on the type that owns the key;
- the device-key path needs both the keychain item and the file, using a keychain fake;
- the cooldown schedule, under paused time;
- re-encrypt is atomic;
- the common-password rejection.

## M1-T2. `nsn-ssh` client core

A `russh` 0.65 client (`docs/01` §6.2, `docs/00` §4):

- **Connect:** TCP with a timeout.
- **Algorithms:** modern defaults, plus a per-session **Legacy algorithms** switch that adds SHA-1, CBC and group1/14-sha1. Using the switch is logged on the session.
- **Host-key check:** `check_server_key` calls a caller-supplied async decision hook. That hook is the `HostKeyStore::decide` shape from T6. The handshake waits on it, and the 120 s bound is enforced here.
- **Authentication chain:**
  - password;
  - a private key from bytes held as `Secret`, with passphrase;
  - keyboard-interactive, with prompts surfaced through a callback;
  - agent signing over `SSH_AUTH_SOCK`, or Pageant on Windows.
  Each user-supplied secret comes from a callback that returns `Secret<String>`.
- **Session:** PTY request with a terminal type and size; shell; data in and out as a byte stream; window-change on resize; keepalive every 30 s, closing after 3 misses (per profile); clean close with a typed reason.
- **Errors:** `nsn_core` error types with stable codes, such as `ssh.auth.rejected`, `ssh.hostkey.rejected` and `ssh.timeout`.

Out of scope: jump chains and forwards (M2), SFTP (M2), agent forwarding (M2).

Tests run against an in-process `russh` server fixture:
- each authentication method succeeds, and each fails with its code;
- an unknown host key that is rejected aborts before authentication;
- an unanswered host-key prompt times out at 120 s, under paused time;
- resize reaches the server as window-change;
- keepalive closes a silent peer after 3 misses;
- a legacy-only server fails without the switch and works with it;
- no secret appears in any error `Display` or `Debug`.

## M1-T3. Terminal find, copy and paste

In `nsn-ui` and `nsn-term`. No backend work.

- **Find bar** (`⌘F` / `Ctrl+F` / `Ctrl+Shift+F` per skin): case and regex toggles, next and previous, match count, Escape returns focus to the terminal. It uses the model's search, which is already built.
- **Copy:** `⌘C`, or `Ctrl+Shift+C` on Windows and GNOME, as plain text. Copy with attributes stays out until something consumes it.
- **Paste:**
  - Paste goes through `encode_paste`.
  - Two or more lines open the **paste review** modal (`docs/03` §7, `docs/06` §6), built on T7's `Modal`. It shows the line count and the text, and offers trim and strip-trailing-newline as the paste-hygiene presets that exist today.
  - Raw paste (`⇧⌘V` / `Ctrl+Shift+V` where it is not ordinary paste; follow `docs/06` §4) skips hygiene but not the modal.
- Shortcuts go in T8's table, and menu items appear because they work.

Tests: find navigation and the count; Escape focus; copy text; a single line pastes without the modal; two lines open the modal with Cancel focused; confirm sends the encoded bytes.

## M1-T4. `nsn-backend-local` and the runtime

**Runtime.** `main` builds the tokio runtime, opens the store in the platform data directory and hands off to GPUI (`docs/01` §9). `AppCore` carries the backend and a UI wake handle (`docs/01` §4 and §5).

**`impl Backend for LocalBackend`:**
- `SessionCatalog` over `nsn-store`: saved sessions, folders and recents, with the `Patch` updates.
- `CredentialSource` over `nsn-vault`. `resolve` runs inside the session task, and the vault being locked is a typed error that the UI turns into the Unlock modal.
- `HostKeyStore` over the `host_keys` table, with `decide` returning `Known`, `Prompt(Unknown)` or `Prompt(Changed)` per `docs/03` §5.2. Trust writes `first-use`. Unpin deletes.
- `TerminalService::open` for SSH, through `nsn-ssh` and the two-phase open from T6, and for the local shell, moving T8's worker behind the trait.
- `capabilities()` derived from configuration: `LocalShell` always; `HostKeyPin` and `CredentialReveal` per `docs/01` §3. Everything else is absent until its milestone.
- `events()` for vault lock and unlock.

Out of scope: `FileService`, `TopologyService`, `Assistant` and `RecordingStore`. They return `None` and their UI stays hidden.

Tests:
- open SSH against the fixture through the trait, with the host-key prompt answered through `SessionEvent`;
- a locked vault gives the typed error;
- catalogue CRUD round trips;
- `decide` covers all three outcomes;
- capability derivation.

## M1-T5. Connect flow UI

The shell opens every tab through `AppCore` and the `Backend`, never directly. The modals are built on T7's widgets.

- **Host-key modals:**
  - **Unknown host key:** endpoint, key type, SHA256 fingerprint and randomart. Cancel is focused, and Enter activates only the focused button.
  - **Host key changed:** red; old and new fingerprints side by side; typed confirmation of the first four characters of the new fingerprint.
- **Password or passphrase prompt:** `Secret<String>`, cleared on close.
- **Keyboard-interactive prompt:** one field per prompt, with echo flags honoured.
- **Vault create and unlock:** Remember on this device, cooldown feedback, and progress while Argon2 runs.
- **Tab state:** a state dot with a glyph, and the status line driven by `SessionEvent`, covering Connecting, Prompting, Connected and Closed with a reason.
- **Reconnect** on a closed tab.
- **Errors:** shown through `UserFacing` (title, detail, next action) in the status line, or in the tab when it is closed.

Tests:
- each modal's focus rules;
- an Enter typed into the terminal just before the host-key modal opens cancels it, per `docs/03` §8;
- changed-key typed prefix;
- password fields clear;
- tab states follow events;
- the visual check, with screenshots of the unknown and changed host-key modals against the fixture server.

## M1-T6. Sessions UI

- **Sidebar:** the T8 sidebar fed from `SessionCatalog`, with folders as disclosure rows, saved sessions, and recents. It appears now because it has a source. Open on Enter or double-click.
- **Quick connect modal:** host, port, user, and authentication (password prompt, a key from the vault, or agent).
- **New or edit session modal:** the fields from `docs/00` §2 that M1 can use: name, folder, host, port, user, authentication method or credential profile, legacy algorithms, keepalive and theme. Jump, console and SFTP fields wait for M2.
- **Delete confirm and folder picker:** a delete confirm modal (alert) and a folder picker popover.
- **Credential profiles:** create and edit, with secrets in the vault and references in the store.
- **Sidebar collapse:** with `⌘B` / `Ctrl+B` per skin.

Tests: CRUD through the UI against a fake backend; tree accessibility; Quick connect validation; the visual check with seeded sessions.

Decisions are in `docs/06` §10 (**M1-T6 sessions**) and `docs/01` §3 (**M1-T6 decisions**): an empty catalogue draws no sidebar; Quick connect is `⇧⌘K` / `Ctrl+Shift+K` because `⌘K` is the command palette; a saved session has no user of its own; `CredentialSource` gained `save_profile` and `delete_profile`.

## M1-T7. Logs, canary and clipboard history

- **Logging:** `tracing` to a rotating file in the data directory's `logs/`, at `info`. A `LogField` newtype makes a field name matching `password|secret|token|key|passphrase|cookie|authorization` a compile error (`docs/03` §3). Spans carry ids only.
- **Clipboard history:** in `store.db` `clips`, with provenance, retention and pinning. Entries are scrubbed before storage by a **credentials-only** scrubber. Build that as the first slice of the `nsn-ai` sanitizer, limited to the credential forms in `docs/03` §4.3 and tested against the corpus forms it covers. The **Clipboard history** popover (`⇧⌘H` / `Ctrl+Shift+H`) inserts the chosen entry through the paste path, so hygiene still applies.
- **Canary test (`docs/03` §3):**
  1. Inject unique markers into a password, a key passphrase and device output.
  2. Run sessions against the fixture.
  3. Scan the log files, `clips`, the vault file and the raw SQLite pages.
  4. Assert each marker is absent everywhere except as vault ciphertext.

## M1-T8. Panes, windows, restore and popovers

- **Split panes:** horizontal, vertical, 2+1 and 1+2 (`docs/00` §2). Focus moves between panes by keyboard.
- **Popout windows:** a tab moves to its own window from the menu, and by drag where GPUI supports it. Native multi-window.
- **Window and tab restore** through the `window_layouts` repository: restored terminal tabs come back disconnected and reconnect only on user action.
- **Session details popover:** host, protocol, user, cipher and kex, uptime, bytes. Actions are Reconnect, Copy details and Edit session. Jump, recording and log rows wait for M2.
- **Host key popover:** trusted keys with fingerprints and first-seen dates, and Unpin.

Tests: pane layout and focus; restore round trip; each popover's content and keyboard rules; the visual check.

**As built:** `docs/06` §10 (M1-T8 panes, windows and popovers) has the behaviour, `docs/01` §6.10 and §8 the backend additions (`LayoutStore`, `SessionStats`) and the layout format, and `docs/02` §7 the one GPUI limit found: dragging a tab out of the strip to a new window is not built, because GPUI has no drop target outside a window.

## M1-T8b. Skin visual polish (added 2026-11-30 after the owner's first macOS run)

The owner ran `./terminal-dev.sh` on a Mac and found the macOS skin unpolished. Every earlier visual check had rendered the GNOME skin under Xvfb. Fix:

**First, one shared component system (owner rule, 2026-11-30).** The app uses standard modals, popovers, form layout and buttons everywhere. There are no one-off layouts per feature, because that fragments the UI. Build these once in `nsn-ui::widgets`, then migrate every existing screen onto them:

- **Dialog.** A dialog is declared, not laid out by hand. Each one supplies a title, an optional description, sections of fields or content, and actions. One shared modal component renders every dialog, with the alert and danger variants, sizes, dragging, fit and scroll, focus rules and responsiveness. Feature code supplies data and handles events only.
- **Form building blocks.** Section, label and field grid, field row (text, masked, picker, checkbox, read-only value, monospace value), inline error, help text, and action row. Wrapping, ellipsis and full-text access for long values (fingerprints, hosts, errors) are handled in these, once.
- **Popover.** One component with the standard header (title, drag handle, close), a body made from the same building blocks or the list, menu and details kinds, and an action row. Anchoring, clamping, detach-on-drag and keyboard rules are built in.
- **Button.** One component with primary, secondary, danger, quiet and capsule variants and an icon-only form with a required accessible name, styled per skin from tokens. Every button uses it: tab actions, +, History, header and command-row actions, and modal actions.
- **Migration.** Host key, secret, vault, Quick connect, session, folder, profile, delete, paste review, clipboard history, picker, find bar controls, and every M1-T8 popover move onto the shared components. A dialog or popover that builds its own container or button styling is a defect.
- **Enforcement.** Feature modules under `crates/nsn-ui/src/dialogs/` and `views/` do not call `div()` styling for containers, borders, radii, shadows or buttons. A source-scan test asserts this, with the shared widgets exempt. `docs/06` §6, §7 and §10 state the rule.

Then, on top of the shared system:

- **Match the design concepts.** The targets are `docs/design/*-concept.html`, and `docs/06` §4 is updated to match them, with flat surfaces and no glass in v1. On macOS that means the floating sidebar with the traffic lights in its header, and the content header row: session title and subtitle, the centred tab capsule, circular icon buttons, and the accent primary button only when its action works. It also means the terminal below the header and the bottom-right status capsule. Windows and GNOME follow their concepts. Build every element from the shared components.
- **Terminal.** Inner padding of about 10 px on every side, from a spacing token. No focus ring around the terminal view: focus shows as the filled or hollow cursor. Controls keep their rings.
- **Tabs and buttons.** The active tab is `bg.selected.subtle` with `fg.text`, not a saturated fill. Each tab has a maximum width, with an ellipsis and the full title as a tooltip and accessible name. +, History and the other action buttons share one capsule button style per skin. Check that the Windows title-bar tabs and the GNOME header bar get the same treatment.
- **Materials.** Content surfaces are opaque. The blurred window background shows only behind the floating sidebar (`docs/06` §9), and the title strip is never see-through.
- **Movable modals and popovers** (the owner's request). Each modal and popover can be dragged by its header, using a drag handle with an accessible name. It stays within the window, and it reopens at its default position. A popover the user has dragged is detached: it stays open on an outside click and closes with Escape or its close button. Focus rules from `docs/06` §6 and §7 are unchanged. `docs/06` §6 and §7 are updated in place.
- **Content fits.** Modals size to their content up to the window, less a margin. Only the body scrolls, and the title and action row stay visible. Form rows use one label and field grid, and wrap instead of clipping. Long values (fingerprints, hosts, errors) wrap or ellipsize with the full text available. Audit every existing modal and popover: host key, secret, vault, Quick connect, session, folder, profile, delete, paste review, clipboard history, picker, and the T8 popovers. Fix each, with a screenshot of each at the smallest window size.
- **Responsive layout** (`docs/06` §8):
  - The window has a minimum size.
  - Below a width breakpoint the sidebar collapses automatically and stays toggleable.
  - Tabs shrink to a minimum width, then overflow into a menu.
  - Command rows and header actions overflow into "…".
  - Popovers and modals are clamped to the window, and they reflow on resize.
  - Every primary workflow works at 200% zoom. Tests cover narrow and wide windows and the 200% case, as far as `#[gpui::test]` allows. Screenshots show narrow, default and 200%.
- **Checking.** `crates/nsn-ui/examples/skin_gallery.rs` renders the shell in each skin (macOS, Windows, GNOME) with fake tabs, a sidebar and a popover. It is screenshotted on Linux under Xvfb for every skin. The owner confirms the macOS result on a Mac.

**As built:** `docs/06` §6, §7 and §10 describe the shared `Button`, `Form`, `Modal`, `Popover`, `surface` and `Tooltip` widgets and the source-scan test (`crates/nsn-ui/tests/components.rs`); §3 lists the size and layout tokens added; §8 the responsive rules; §10 each skin as built and where it differs from its concept; `docs/02` §7 the GPUI APIs used and the limits found. `crates/nsn-ui/examples/skin_gallery.rs` renders any skin with fake data and an optional dialog or popover (`cargo run -p nsn-ui --example skin_gallery -- macos hostkey --size 640x420`). The owner's check of the macOS skin on a Mac is still owed.

## M1-T8c. UI polish pass (added 2026-11-30 after the owner's second macOS run)

The owner's second run (`docs/design/macos-after-t8b.png`) showed the structure matching the concept but still rough. Every fix goes into the shared components, so it applies across the app.

- **Icon system.** One `Icon` widget draws a small set of stroke SVG icons. They are authored in the repo, in the style of the concept's inline SVGs, and embedded through GPUI's asset source. The set covers plus, search, info, split, history, sidebar, close, chevrons, key, lock, copy and the state glyphs (ok, warning, error). Every icon button uses it, and none uses a Unicode glyph. History becomes an icon button.
- **Titles.** A tab shows the saved session name, or the host for Quick connect. A local shell shows "Local shell" and the current folder (OSC 7 cwd, or the OSC title with `user:` stripped). The header title is the same name, and the subtitle carries the detail: protocol, host, and for SSH the user and latency. Two tabs never show identical text without a distinguishing suffix.
- **Tab close.** Shown on the active and hovered tab only. Middle-click closes.
- **Colour and type** from the concept, through tokens: a darker content background, a title and subtitle hierarchy (14 px semibold over 11 px secondary), the active capsule segment as a subtle fill, and secondary text contrast that still passes 4.5:1. Check the light theme too.
- **Sidebar empty state.** On every skin the sidebar shows even with an empty catalogue, with a short empty state and working New session and Quick connect buttons. `docs/06` §10 is updated, since this replaces "hide when empty".
- **Interaction states.** Hover, pressed, focus-visible and disabled for every Button and row, with a pointer cursor on clickables, all in the shared components.
- **Focus check.** Typing works right after launch and after window activation without a click. Confirm the hollow-cursor-when-unfocused rule matches the window's real key state.
- **Opaque window** (`docs/design/macos-ssh-after-t8b.png`). The macOS window still requested the blurred background, so the desktop showed through the gutters around the floating sidebar. In v1 every skin's window background is opaque `bg.app`, and every gutter is painted. Blur returns only with a later glass pass.
- **Sidebar rows.** Every row has the same leading slot: a state dot with glyph for sessions, and an icon for credentials and library rows. Text aligns across sections.
- **Checking.** Use the skin gallery on all three skins, plus the owner's Mac.

**As built:** `docs/06` §2 and §3 list the tokens added (`bg.content`, `bg.hover`, `bg.active`, `type.heading`) and the dark `fg.muted` change; §8 the state icons; §9 the opaque window; §10 the `Icon`, `EmptyState` and button states, the glyph scan in `crates/nsn-ui/tests/components.rs`, the empty-catalogue decision, the focus rules and **M1-T8c polish** (titles, tab close, sidebar rows). `docs/01` §3 and §6.1 record `SessionEvent::WorkingDirectory` and the OSC 7 scan in `nsn-term`; `docs/02` §7 the GPUI APIs used and the limit found (a notify during paint draws no frame). The tests are in `crates/nsn-ui/tests/polish.rs`, `sessions.rs` and `connect.rs`. Two clipping defects the M1-T9 smoke run found are fixed in the shared `Form` and `Modal`: a form label longer than its column ran under its field (Create vault's "Repeat the master password"), and a scrolling dialog body cut its last line with no sign of more (the changed host key's help at 700 px); `connect.rs` checks both at 640 × 420 and 1440 × 700, and the gallery's `hostkey` and `vault-create` scenes show them. The skin gallery takes `--light` and `--empty`, opens saved-session tabs and a local shell, and installs the icon assets. Not done: latency in the SSH subtitle, because no backend measures it yet. The owner's check of the macOS skin on a Mac is still owed.

## M1-T9. Exit evidence

- **vttest:** install `vttest` with apt. Run menus 1 (cursor), 2 (screen), 3 (character sets), 8 (mouse) and the colour tests in a local-shell tab under Xvfb. Capture each screen, compare against alacritty's behaviour, and record the results in `docs/01` §6.1.
- **Real OpenSSH:** a smoke run against `sshd` started as the user on a high port with a temporary host key. Cover password, key and agent authentication, the unknown host-key prompt, resize, keepalive and reconnect.
- **Canary:** green.
- **Record:** M1's exit evidence goes in `docs/05` §1.
- **Not testable here:** anything that cannot run on this headless Linux host, such as macOS and Windows keychains and native menus. Record it as owed, with how to check it.
- **The owner's macOS check** (owner, 2026-11-30). The owner builds and checks the macOS UI on their own laptop with `./terminal-dev.sh`. M1 ends when they have done so on the final `main`. The test-build workflow below is optional.
- **A test build for the owner.** Add a GitHub Actions workflow, `test-build.yml`, that runs on manual dispatch and on `m1-*` tags. It builds `--release` for **macOS arm64 only** (the owner's choice, 2026-11-30; CI still checks all three platforms) and uploads a minimal unsigned `.app` as a workflow artifact, plus a short `TRY-ME.txt` on running an unsigned build (right-click Open, or `xattr -dr com.apple.quarantine`). It also says what to try (Quick connect to a device, saved sessions, host-key prompts, find, paste review, splits) and where the logs are. Signing, notarization and installers stay M4 (`cargo-packager`). The task is done when a dispatched run is green and its artifact link is recorded in `docs/05` §1 with M1's exit evidence.
