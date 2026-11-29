# 05. Plan

> Status: draft 2026-11-29. Standalone parity first, then the enterprise client, which is gated on the controller's v1 (D-021) and on the controller work in `docs/04` §6. Milestones are vertical: each ships working features with tests, no placeholders (D-022 applies to this repository too). The toolkit is GPUI, pinned to a Zed revision (`docs/02-toolkit-decision.md`); the macOS VoiceOver check is due by M4, and egui is the fallback if it fails then.

## 1. Milestones

| Milestone | Scope | Exit evidence |
|---|---|---|
| **M0 Foundation** (this design, then 2 weeks) | Workspace, crates, lints, CI (fmt, clippy pedantic, tests, `cargo deny` licences, unsafe audit of dependencies), `nsn-core` types and errors, `nsn-store` schema v1 and migrations, `nsn-term` on alacritty_terminal with transcript tests, `nsn-ui` tokens, the three skins' shells, `Modal` and `Popover` with focus rules, `TerminalView` rendering the spike's 100 MB stream. | CI green on the three platforms; the six skin × theme snapshots; the modal keyboard tests (Enter never trusts); screen-reader session on each platform recorded in `docs/02` §4. |
| **M1 Connect** (4 weeks) | `nsn-ssh`: password, key, keyboard-interactive, agent, host-key decision channel, keepalive, resize; `nsn-vault` v1 with keychain remember; host-key store and both modals; saved sessions and folders in the sidebar; Quick connect; tabs, split panes, popout windows, window-state restore; find; copy and paste with hygiene; clipboard history; native menus and shortcuts per skin; session details and host-key popovers; status line. | A user can do a day's work on SSH devices. Canary test for secrets. vttest menus listed in `docs/01` §6.1 pass. |
| **M2 Parity** (4 weeks) | Jump chains and forwards (local, remote, dynamic); SFTP tab with drag and drop; Telnet; console through terminal servers; serial; local shell tab; recordings and playback; session logs; highlight presets; hover enrichment (OUI bundled, DNS, ASN); Guard predicate and hold modal; command-safety warning; multi-send; auto-reconnect; terminal themes; settings window; importer from NetStacks Terminal (vault, sessions, settings, known_hosts); backup and seed; SecureCRT, PuTTY and OpenSSH config import. | Every Keep and Change row of `docs/00` §§2–7, 9, 11, 13 is checked off with a test or a recorded manual check. The importer round-trips a fixture of the old database. |
| **M3 Assistant and topology** (3 weeks) | `nsn-ai`: Anthropic, OpenAI-compatible, Ollama; sanitizer with the corpus gate; the assistant popover with proposals, read-only labels, preview; conversations and quick prompts; engineer profile and knowledge packs. Topology canvas 2D with import and export, annotations, layouts; live SNMP overlay (pure-Rust SNMP client decided at M3 start with evidence: candidates are the controller's `netstacks-device-snmp` as a path dependency if its API is reusable, else a published crate reviewed for maintenance); CLI and SNMP neighbour discovery; traceroute dialog. | Sanitizer corpus: zero misses. Architecture test: no path from model output to `TerminalHandle::input`. |
| **M4 Release engineering** (2 weeks) | `cargo-packager` bundles; signing and notarization in CI; `nsn-update` with signed manifest and apply paths; crash-free soak (24 h of connected sessions); binary size, cold start and memory budgets measured per platform and recorded; accessibility re-check with VoiceOver, Narrator and Orca; documentation. | Signed builds for macOS (arm64, x86_64), Windows (x86_64, arm64), Linux (x86_64 deb and AppImage; arm64 deb). Budgets met or the overage recorded with a decision. **Standalone 1.0.** |
| **M5 Enterprise client** (gated: controller v1 shipped, D-021; G-00, G-01, G-11 delivered) | `nsn-backend-controller`: profiles, certificate pinning, sign-in flow with client tokens (T-02), capabilities (T-04), catalogue (devices, sites, groups), brokered terminal sessions over the stream (T-03), host keys for the controller backend, credential picker by metadata, Telnet and console targets (G-02), expiry and offline behaviour, org switch. Consumer contract tests in both CIs. | T-03 and T-04 acceptance on a lab controller; the terminal-contract consumer tests pass in the controller's CI; audit chain shows every session and line. |
| **M6 Enterprise parity** (after M5; needs G-03, G-08) | SFTP over the relay; recordings from observation batches; discovery launch and progress; topology from snapshots with views; credential validation; controller assistant (G-06) when it exists. | Every Controller or cap row of `docs/00` works against a lab controller or is hidden by capability with a test proving it is hidden. |

Standalone mode keeps working through M5 and M6 (T-05 spirit): the Local backend's tests and a standalone smoke run are in CI at every milestone exit.

## 2. Ordering and dependencies

```
M0 ─▶ M1 ─▶ M2 ─▶ M3 ─▶ M4 (standalone 1.0)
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
| Quick Look of SFTP files, Finder reveal, Explorer "show in folder" | platform calls | `open` crate covers "open with default app" in v1 |
| Touch Bar, Windows jump lists, GNOME search provider | platform | — |
| Flatpak and RPM packaging | cargo-packager does not emit them; Flatpak needs portals | packaging work, not product code |
| 3D topology | scope | a scene renderer |
| MCP client for the assistant | scope (tool use is excluded from v1 by design) | a decision that the assistant may call tools at all |
| MobaXterm and Xshell importers | scope | format research |
| i18n | scope | string extraction, a translation workflow |
| Shared sessions (read-only viewer), bulk input over the controller | G-09, G-10 | controller work |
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
