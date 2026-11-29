# 07. Proposals for the controller's decision register and ADR index

> Status: proposals, 2026-11-29. Nothing here edits `netstacks-enterprise`; its lead session records what it accepts. Text is written in the register's own style so rows can be pasted.

## 1. ADR draft: ADR-0015 — A new native client replaces the Tauri terminal

```markdown
# ADR-0015: A New Native Client Replaces the Tauri Terminal

- Status: Proposed 2026-11-29
- Date: 2026-11-29
- Supersedes: the wording of `25-netstacks-delivery-plan.md` §6 T-03 ("Migrate the terminal to the native `/api/v1` routes"); amends D-021 and D-025's "terminal (Tauri) features follow after v1"
- Related: ADR-0010 §6, ADR-0012, ADR-0013 (shared visual system), D-085

## Context

netstacks-terminal 0.3.7 is a React webview inside Tauri talking over loopback
HTTPS and WebSocket to a Rust sidecar, with a bearer token in an environment
variable and `?token=` on every socket. Its enterprise mode targets the legacy
controller's 316 endpoints and a seat-licensed login that no longer exist. Its
vault uses one flat Argon2id key with the salt copied into every AES-GCM blob;
its host keys are written destructively into the user's `~/.ssh/known_hosts`;
its AI assistant can execute device commands under a prompt-only safety rule.
The audit of 2026-10-28 found a 12 MB JavaScript bundle and a 9,000-line
`App.tsx`. D-021 froze it until v1 ships; T-03 planned to migrate it.

A design study (`netstacks-native/docs`, 2026-11-29) compared seven pure-Rust
toolkits with measured spikes and found two that meet the accessibility,
native-menu and material criteria without platform code from us, and one of
them already renders a terminal in production (Zed).

## Decision

1. The terminal track builds **a new native client** (`netstacks-native`): one
   Rust binary, no sidecar, no IPC, no webview, no JavaScript, with
   `forbid(unsafe_code)` and the strict owned-code rules of ADR-0007 applied
   to it. The old app is a feature inventory, not code to port.
2. One app, two backends behind one trait: **Local** (SQLite, vault, russh,
   in-process) and **Controller** (HTTPS and WebSocket client using
   `netstacks-contracts`). Features a backend cannot serve are hidden by
   capabilities, never stubbed.
3. **Standalone parity ships first** (M0–M4); the enterprise client (M5–M6)
   is gated on controller v1 (D-021) and on the controller items in §3 of this
   proposal.
4. **Interactive device sessions in enterprise mode are brokered by the
   controller** (a terminal relay as P-NS-08/P-NS-20), never direct from the
   laptop with controller credentials. Credentials, policy and audit stay on
   the controller; personal sessions stay in the Local backend.
5. **Authentication** follows T-02 as specified in `docs/04` §3: the web
   session cookie flow for sign-in, short-lived client tokens minted from the
   session for API calls and for the WebSocket handshake header. No
   query-string tokens.
6. The visual system is ADR-0013's: shared tokens, light and dark, one widget
   set with three platform skins that differ only in tokens, control
   placement and shortcuts; modals and popovers over panels (D-085).
7. The toolkit decision and its gate are recorded in `docs/02` and D-NAT-02
   below; v1 contains no platform-specific code of ours, and everything that
   needs it is a listed v2 candidate (`docs/05` §5).

## Consequences

- T-03 changes from "migrate" to "build the Controller backend of the native
  client and the controller-side relay"; T-01 is done by `docs/00` and
  `docs/04`; T-02 is `docs/04` §3; T-04 is G-00; T-05 stays as written and is
  now verified on the new client from M1 on.
- The controller gains the work items in §3 of this proposal.
- netstacks-terminal is retired when the native client reaches standalone
  parity (M4); its repository is archived, and a one-time importer moves
  users' sessions, vault and settings.
- The parity bar (ADR-0012) applies to the web UI; the terminal's own bar is
  `docs/00` with every drop listed for owner review.

## Verification

Spike measurements in `docs/02`; screen-reader sessions on each platform
recorded per release; consumer contract tests for the Controller backend in
both repositories' CI; the standalone smoke run at every milestone exit.
```

## 2. Decision rows (for `24-decisions-risks.md` §1)

| Decision | Choice | Consequence |
|---|---|---|
| D-NAT-01 | 2026-11-29: The terminal track builds a new pure-Rust native client instead of migrating the Tauri app (ADR-0015 proposal) | T-03 is re-scoped; netstacks-terminal is retired at native standalone parity with a one-time importer; no sidecar, IPC, webview or JavaScript; `forbid(unsafe_code)` and no platform code of ours in v1 |
| D-NAT-02 | 2026-11-29: GUI toolkit for the native client is GPUI (Zed's framework, pinned git revision); the macOS VoiceOver check is a follow-up due by M4 (owner: not a blocker now); egui is the fallback if GPUI accessibility on macOS has not stabilised by then, with the macOS menu bar and window materials deferred to v2 | Evidence in `netstacks-native/docs/02`: both toolkits were verified with Orca on Linux; GPUI alone offers a native macOS menu bar, traffic-light placement and blurred or Mica window backgrounds as toolkit options; its costs are a git-only dependency, Rust 1.100 and a single vendor, mitigated by pinning and by keeping one crate as the sole consumer |
| D-NAT-03 | 2026-11-29: Terminal emulation is `alacritty_terminal` fed from the connection (no PTY except the local shell) | Same core Zed uses with GPUI; no sixel or kitty graphics in v1; VT target is the alacritty suite plus vttest menus 1, 2, 3, 8 |
| D-NAT-04 | 2026-11-29: Interactive sessions in enterprise mode are brokered by the controller's terminal relay (P-NS-08/P-NS-20), never direct with controller credentials | `docs/04` §4; the relay applies the console deny grammar at the line boundary, records output as observations, and audits every line; personal sessions remain local |
| D-NAT-05 | 2026-11-29: Native-client authentication is the session cookie flow plus short-lived client tokens minted from the session (`POST /sessions/current/client-tokens`, audiences `api` and `stream`), with the WebSocket authenticated by handshake header | T-02 specified; no query-string tokens; no refresh tokens; the session's idle extension is the refresh; `X-Netstacks-Client` identifies native clients for the no-cookie rule |
| D-NAT-06 | 2026-11-29: The vault is XChaCha20-Poly1305 with a wrapped data key: Argon2id (128 MiB, t=3) from the master password and, when the user opts in, a device key in the OS keychain through `keyring-core` store crates; per-record HKDF keys with AAD; one-time importer from the old flat AES-GCM format | `docs/03` §2; biometric gating is v2 (platform code) |
| D-NAT-07 | 2026-11-29: The AI assistant proposes and never executes: no tool-use path to the device, the user presses Enter; the sanitizer runs on everything leaving the process, with a known-secret match in addition to patterns | Removes the old autonomy modes and Config Mode; `docs/03` §4 |
| D-NAT-08 | 2026-11-29: Host keys live in the client's own store; the user's `~/.ssh/known_hosts` is never written; the unknown-host-key modal has no default button and a changed key needs a typed fingerprint prefix | `docs/03` §5 |
| D-NAT-09 | 2026-11-29: Dropped product areas (documents, Python scripts, MOPs, workspaces, API client, remote agent deploy, incidents, 3D topology, NetBox/LibreNMS/crawler imports) are listed in `docs/00` §12 for owner review | Each removes an observed capability of the old app; none is a controller parity item |

## 3. Controller work items (for `25-netstacks-delivery-plan.md` §6)

Replace §6 with:

1. **T-01** Done: `netstacks-native/docs/00` (feature inventory) and `docs/04` §2 (resource map).
2. **T-02** Native-client authentication as `docs/04` §3: the no-cookie bearer rule for requests carrying `X-Netstacks-Client`, `POST /sessions/current/client-tokens` with audiences `api` and `stream`, hashed storage, audit, revocation with the session, `clientKind` on session rows (G-11, G-12).
3. **T-03** Controller side of P-NS-08 and P-NS-20: the terminal relay `/terminal-sessions` with its stream, events in `asyncapi.json`, line-boundary policy from the console engine, resumable window, recording as observations, permissions `terminal.*`; session definitions and folders; Telnet and console targets; SFTP sub-resources (G-01, G-01a, G-02, G-03, G-04, G-08). Consumer contract tests from `netstacks-native` run in this CI.
4. **T-04** `GET /capabilities` with a closed `FeatureFlag` enum and limits (G-00).
5. **T-05** Unchanged: standalone mode verified at every phase exit, on netstacks-terminal until M4 of the native client, then on the native client.

## 4. Risk rows (for `24-decisions-risks.md` §4)

| Risk | Impact | Early warning | Mitigation/test |
|---|---|---|---|
| GPUI has no published crates.io release with accessibility; the client pins a git revision of a single vendor's monorepo that moves daily and tracks the newest stable Rust | Build breaks on toolkit updates; a vendor direction change strands the UI crate | A pinned-revision bump fails to build or changes behaviour; Zed's toolchain moves past ours | One crate (`nsn-ui`) is the only consumer; monthly deliberate bumps with the changelog; the egui fallback is kept buildable from the same widget contract through M1 |
| GPUI's macOS VoiceOver focus bugs (zed #66691, #67087 open 2026-11) make the macOS client unusable with a screen reader | Accessibility criterion fails on the primary platform | The M0 VoiceOver check on the spike fails | D-NAT-02 gate: fall back to egui (verified with AccessKit on all three platforms) and defer the macOS menu bar and materials to v2 |
| The terminal relay lands after native standalone 1.0, leaving enterprise users on the retired Tauri app longer | Two clients in the field | T-03 not scheduled when M4 ships | Keep netstacks-terminal's enterprise mode marked unsupported (D-021) and ship the native standalone first; M5's relay-independent parts proceed on the contract alone |
| Software-rendered Linux measurements understate or misorder the toolkits on real GPUs | A wrong toolkit ranking on one criterion | Real-hardware runs on macOS and Linux laptops (`spikes/README.md`) disagree with the ranking | Record both; the decision rests on the criteria that are not renderer-bound (menus, materials, accessibility, supply chain) |

## 5. Open question rows (for `24-decisions-risks.md` §2)

| ID | Decision | Phase | Evidence needed |
|---|---|---|---|
| O-NAT-01 | SNMP client for the native client's live topology: reuse `netstacks-device-snmp` as a path dependency or adopt a published crate | native M3 | API reusability of the controller crate outside its workspace; maintenance of candidate crates |
| O-NAT-02 | Which dropped areas in `docs/00` §12 the owner wants back as v2 items | before native M2 | Owner review |
| O-NAT-03 | Whether the relay should let a user with `terminal.override` proceed past a policy hold, or deny always as the Device Console does | T-03 | Security review against spec 19 §9 |
