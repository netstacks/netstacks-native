# 00. Feature inventory: netstacks-terminal 0.3.7 → native client

> Status: draft 2026-11-29. Source: a read of the netstacks-terminal repository at commit `f3d2a9f` (2026-11-13), its docs, `agent/src`, `frontend/src`, `pacts/terminal-controller.json` and `api-audit/mapping_master.csv`. The old app is a feature list, not code to port (ADR proposal in `docs/07-adr-proposals.md`).

## 1. How to read this document

Every behaviour of the old app is listed once with a verdict:

- **Keep**: the same user outcome in the native client.
- **Change**: the outcome stays but the mechanism or the shape changes; the note says how.
- **Drop**: not built; the note says why. Owner review is needed where a drop removes a user-facing capability (D-003 applies only to the controller's web UI, but the same discipline is used here).

The **Standalone** and **Enterprise** columns say which backend serves it (`docs/01-architecture.md` §3). `Local` is the in-process backend; `Controller` is the HTTPS/WebSocket client. "cap" means the feature appears only when the controller's capabilities endpoint advertises it (T-04). "n/a" means the feature has no meaning in that mode.

The old app's shape worth remembering: a React webview talking over loopback HTTPS and WebSocket to a Rust sidecar (Axum, sqlx/SQLite, russh 0.55), with a bearer token in an environment variable and `?token=` query strings on every WebSocket. None of that transport exists in the native client; the UI calls the backend trait directly.

§16 inventories the old app's UI interactions (context menus, menu bar, shortcuts, drag and drop, terminal behaviours, settings) with a verdict and target milestone per item.

## 2. Sessions and tabs

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Saved sessions with folders, drag reorder | SQLite `sessions`, `folders`; `SessionPanel.tsx` | Keep | Local | Controller (`/session-definitions`, gap G-01) | Host, port, protocol, credential profile or override, jump, theme, font, scrollback, auto-reconnect, console fields. |
| Quick Connect | `QuickConnectDialog.tsx`; `WsQuery.profile_id` | Keep | Local | Controller | A modal (D-085). |
| Tab kinds: terminal, SFTP, topology, settings, AI chat | `App.tsx` tab union of 18 kinds | Change | Local | Controller | Only terminal, SFTP, topology and settings are tabs. Documents, scripts, MOP, API client, incidents, scratchpad, agent-run and workspace tabs are dropped (see §12). AI is a popover, not a tab (UI direction). M3-done (T10): the topology tab kind exists and opens a `.drawio` file, from the sidebar, the palette or File > Open… (in place, never copied); it says "No preview yet" with the device and link counts until the map (T12). |
| Split panes (4 layouts, drag to edge) | `App.tsx` split state | Keep | Local | Controller | Horizontal, vertical, 2+1, 1+2. |
| Tab groups and saved layouts | `GroupsPanel.tsx`, `LayoutsTab.tsx` | Change | Local | n/a | Saved window layouts stay; "groups" fold into folders of saved sessions. M2-done (T14): saved layouts hold targets only (`WorkspaceState`). |
| Tab restore on relaunch (disconnected) | `lib/tabRestore.ts`, localStorage | Keep | Local | Controller (per profile) | Restored terminals reconnect only on user action. |
| Popout terminal windows | `PopoutTerminal.tsx` | Keep | Local | Controller | Native multi-window; a tab can be dragged out to its own window. |
| Auto-reconnect with countdown overlay | `ReconnectOverlay.tsx` | Keep | Local | Controller | Countdown, Reconnect now, Cancel, Disable. M2-done (T12): a banner in the tab, not an overlay; triggers on transport loss only (reset, timeout, keepalive misses), never a clean shell exit; a failure that needs the user (host key, vault, sign-in) stops the cycle. The old app had a max-attempts option; we retry without limit. |
| Multi-send / broadcast to many sessions | `useMultiSend.tsx`, `POST /api/bulk-command` | Keep | Local | cap `terminal.bulk` | Confirmation modal lists the targets. M2-done (T12): multi-send is eligible by the window backend's `BULK` capability, and each tab takes input through its own session; Broadcast Command opens its own SSH connection per target, trusted host keys only, nothing prompted or stored. |
| Session sharing, read-only viewer | `ShareSessionDialog.tsx`, `/ws/shared?share=` | Change | n/a | cap `terminal.share` | Controller-brokered only; the share token moves to the WebSocket handshake (T-02). |
| Dirty-tab guard | `dirtyTabsStore.ts` | Drop | — | — | Only document and script tabs were dirty; both are dropped. |

## 3. Terminal emulation

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| xterm.js 6 with WebGL, fit, search, web links | `Terminal.tsx` | Change | Local | Controller | Replaced by `alacritty_terminal` fed from the connection (decision in `docs/01-architecture.md` §6). Same outcomes: 256 and true colour, scrollback, mouse modes, OSC 8 links, bracketed paste, kitty keyboard. |
| Local shell PTY tab | `terminal.rs` (`portable-pty`), `type=local` | Keep | Local | n/a | Spawned with a cleared environment as today. |
| Session recording (asciicast) and playback | `RecordingPlayer.tsx`, `/recordings*` | Keep | Local | cap `terminal.recordings` | Playback in a terminal tab. M2-done (T8): output-only asciicast v2 — typed input is never recorded (`docs/03` §3) — scrubbed per line; playback in a read-only terminal tab; the catalogue lives in Settings > Recordings. |
| Session logging to file | `SessionLogging.tsx`, `/terminals/:id/log/*` | Keep | Local | Local file; controller audit separately | The log file is written by the client in both modes. M2-done (T11): plain, raw and HTML formats written by the local backend, scrubbed per complete line (`docs/03` §3), optional per-line timestamps in local time; the directory, format and timestamps are settings, and the folder is the list — no database table, no controller audit. |
| Output highlighting presets (cisco, juniper, linux, network) | `SettingsHighlighting.tsx`, `highlight_rules` | Keep | Local | Controller | Applied in the renderer as cell attributes. |
| Hover enrichment (OUI, DNS, whois, ASN) | `enrich/*`, `/lookup/*` | Keep | Local | Controller (`/lookup/*`, gap G-07) | Popover from the hovered token (D-085). |
| Session Guard (IOS-XE admin-down protection) | `guard/*`, `GuardHoldDialog.tsx` | Change | Local | n/a | Keep the deterministic predicate and the hold modal; drop the second probe login (it doubled logins and was skipped for jump and console sessions). Facts come from the session's own output. |
| Command-safety warning dialog | `CommandWarningDialog.tsx` | Keep | Local | Controller | Modal before sending a line that matches the destructive patterns. |

## 4. SSH

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| SSH client (russh 0.55, ring) | `ssh/mod.rs` | Keep | Local (russh 0.65) | Controller (brokered, `docs/04` §4) | In enterprise mode the laptop never opens a device socket. |
| Password, keyboard-interactive, key file, certificate auth | `ssh/mod.rs:940-1010`, `cert_manager.rs` | Keep | Local | n/a (controller holds credentials) | Key files move into the vault as imported keys (§7). |
| ssh-agent and agent forwarding | not implemented | Change (add) | Local | n/a | `SSH_AUTH_SOCK` and Pageant via russh's agent client; forwarding is opt-in per session. |
| Legacy algorithms always on; `legacy_ssh` flag ignored | `ssh/mod.rs:760-830` | Change | Local | n/a | Modern defaults; a per-session **Legacy algorithms** switch adds SHA-1, CBC and group1/14-sha1. The switch is logged on the session. |
| Jump hosts (direct-tcpip, per-hop credentials, session-as-jump) | `ssh/jump.rs` | Keep | Local | Controller policy | Chains of any depth; each hop has its own host key prompt. |
| Keepalive (30 s, 3 misses) | `ssh/mod.rs:749-758` | Keep | Local | Controller | Per profile. |
| Local and dynamic (SOCKS) forwards; remote forward refused | `tunnels/*` | Change | Local | cap `terminal.tunnels` | Local, remote and dynamic forwards all work; remote was a form field with no backing. |
| Host-key TOFU with approval modal | `ssh/host_keys.rs`, `approvals.rs` | Change | Local | Controller (`/host-keys`, §9) | Own store, not `~/.ssh/known_hosts` (§9). The modal cannot be accepted with Enter. |
| Bulk exec pool | `ssh/exec_pool.rs` | Keep | Local | cap `terminal.bulk` | Used by multi-send only (AI tools no longer execute, §8). M2-done (T12): the pool is Broadcast Command's, one SSH connection per target, at most 10 at once, output capped at 1 MiB per target; multi-send types into the tabs' own sessions instead. |

## 5. Telnet, console and serial

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Telnet with ECHO, SGA, TTYPE, NAWS negotiation | `telnet.rs` | Keep | Local | Controller policy (gap G-02) | Own ~300-line negotiator (decision in `docs/01` §6). Prompt-detected credential injection stays opt-in. |
| Out-of-band console through a terminal server (SSH or Telnet to a port, wake CR) | `console-access-design.md`, `type=console` | Keep | Local | Controller | Console pill in the tab. |
| Physical serial port | none | Change (add) | Local | n/a | `serialport` crate 4.10; a port picker with refresh, baud 300–921600 plus custom, data bits 5–8, parity, stop bits 1–2 and flow control; the default 9600 8N1; Send Break holds the line 300 ms. The old product had no real serial. (M2-done (T7)) |

## 6. SFTP

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Browser: ls, download, upload, mkdir, rm, rename, stat | `sftp.rs`, `SftpPanel.tsx` | Keep | Local (russh-sftp 4) | cap `terminal.sftp` (gap G-03) | Native drag and drop in and out; inline rename; copy path. M2-done (T10): drag in onto a folder or the list, rows onto a folder move them, inline rename, Copy Path, recursive delete. Drag out is not possible at the GPUI pin (`docs/02` §7); Download… instead (`docs/05` §5). |
| Open remote file in Monaco | `SftpEditorTab.tsx` | Change | Local | cap | Open with the system editor and re-upload on save; no embedded code editor. M2-done (T10): Edit in Default App; saves are polled every 2 s and uploaded, asking first when the remote file changed. |
| Streaming upload with no body limit | `sftp.rs` | Keep | Local | Controller | No HTTP in the way any more. M2-done (T10): both directions stream with progress; cancel removes the partial file. |

## 7. Credentials and vault

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Master password (12+), unlock, lock, change, wipe | `providers/local.rs:2860-3250` | Keep | Local | n/a (controller vault) | Scheme in `docs/03-security.md` §2. |
| Flat key: one Argon2id key, one salt copied into every AES-GCM blob | `netstacks-credential-vault` crate | Change | Local | — | Key hierarchy with a wrapped data key; migration importer reads the old blobs (`docs/03` §2.6). M2-done (T17): `nsn-vault` `OldVault` reads the old blobs. |
| Five failed unlocks, 60 s cooldown; idle lock | `local.rs`, `useIdleTimeout.ts` | Keep | Local | — | |
| Touch ID unlock storing the raw master password in Keychain without an ACL | `biometric.rs` | Change | Local (macOS) | — | The OS keychain holds a wrapping key, not the password, through the `keyring` crate; biometric gating is v2 (needs platform code). |
| Credential profiles (password, key path, passphrase, SNMP communities, auto commands, jump) | `credential_profiles`, `profile_credentials` | Keep | Local | Controller profiles (`/profiles/accessible`, gap G-04) | |
| Mapped keys with encrypted command | `mapped_keys` | Keep | Local | Controller | M2-done (T13): global; a secret command is a `mapped-key` vault record, typed by the session task so it never reaches the UI. |
| Secure notes (encrypted documents) | `documents.encrypted_content` | Drop | — | — | Documents are dropped (§12); notes belong to a password manager. |
| API keys for AI providers, SMTP, NetBox | `api_keys` | Change | Local | n/a | AI provider keys (M3) and the NetBox API token (M3.5, with NetBox import); SMTP is not built. |
| Private key files referenced by path | `sessions.key_path` | Change | Local | — | Keys are imported into the vault; a path reference stays available for agent-managed keys. |
| SSH certificate auth signed by the controller | `cert_manager.rs` | Change | n/a | Controller (gap G-05) | Only if the controller re-implements its SSH CA (plan §5 port item); until then hidden by capability. |
| SecureCRT import | `SecureCRTImportDialog.tsx` | Keep | Local | — | Add PuTTY and OpenSSH config import; MobaXterm and Xshell are v2 candidates. M2-done (T16): `nsn-import`, one shared Import dialog. |

## 8. AI assistant and sanitizer

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Providers: Anthropic, OpenAI, Ollama, OpenRouter, LiteLLM, custom | `ai/providers.rs` | Keep | Local | Controller (`/ai/*`, gap G-06) | Streaming through the provider's own protocol; no SSE proxy. |
| Sanitizing decorator on every provider call | `ai/sanitizer.rs` | Keep | Local | Controller (server side) | Rules carried over verbatim and extended (`docs/03` §4). Also applied to tool-use inputs, which the old code skipped. |
| Assistant UI: chat tab, side panel, approval cards | many | Change | Local | Controller | One popover anchored to the toolbar button (UI direction). Shows sanitizer status. Never sends a command without Enter. |
| Tool use: ssh_command, bash, write_file, edit_file, patch_file, send_email, subagent, MCP | `tasks/tools/*`, `agentTools.ts` | Change | Local | cap | The assistant **proposes** commands into the terminal input; the user presses Enter. No autonomous execution, no bash, no file tools, no email, no subagents. MCP client is a v2 candidate. |
| Autonomy modes Ask, Auto, "Go Nuts" | `aiPermissions.ts`, `tasks/permissions.rs` | Drop | — | — | The only mode is "propose". The old "never destructive" rule was prompt text only (§13 of the inventory report). |
| AI Config Mode (300 s, master password) | `ai/config_mode.rs` | Drop | — | — | Nothing executes, so nothing to unlock. |
| Read-only command filter (show, display, get, list, ping, traceroute) | `tasks/tools/filter.rs` | Keep | Local | Controller | Used to label a proposed command as read-only or not in the popover. |
| Background agent tasks, scheduled agents, agent definitions | `tasks/*`, `/ws/tasks` | Drop | — | — | Autonomy belongs to the controller's Copilot and Analysis Workflows (ADR-0004), not a laptop. |
| Engineer profile and knowledge packs | `ai/profile.rs`, `knowledge_packs/*` | Keep | Local | Controller | System-prompt context only. |
| Memory, conversations, quick prompts, device memory | `/ai/memory`, `/ai-conversations`, `/quick-prompts` | Change | Local | Controller | Conversations and quick prompts stay; "memory" and "device memory" are dropped (they leaked device output into stored prompts). |
| Sanitization test endpoint | `POST /api/ai/sanitization/test` | Keep | Local | Controller | A "Preview what the assistant would see" button in the popover. |

## 9. Host keys

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Store in the user's `~/.ssh/known_hosts`, rewritten in full, `host:port` form, comments lost | `ssh/host_keys.rs:445` | Change | Local | Controller | Own SQLite table; optional one-way import from `known_hosts`. Never write the user's OpenSSH file. M2-done (T16): Trusted Hosts > Import from known_hosts…; read-only, hashed lines skipped and counted, source "imported". |
| Unknown or changed key prompt, 120 s handshake timeout, polled every 750 ms | `approvals.rs`, `HostKeyPromptModal.tsx` | Change | Local | Controller (`POST /host-keys`) | In-process channel, no polling. Modal: Cancel focused, Enter never trusts (UI direction). A changed key shows old and new fingerprints and needs a typed confirmation. |
| SHA256 fingerprints | `host_keys.rs` | Keep | Local | Controller | Plus the randomart for visual comparison. |
| One key per host:port | `HostKeyClassification` | Change | Local | Controller (64 per endpoint) | Several key types per endpoint, as OpenSSH and the controller allow. |
| `auto_accept_changed_keys` for MOP runs | `verify_or_store` | Drop | — | — | MOPs are dropped; no bypass exists. |
| Trusted Hosts settings page (list, delete, clear all) | `HostKeysTab.tsx` | Keep | Local | Controller (`/host-keys`, `/host-key-unpins`) | |

## 10. Topology and discovery

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| 2D topology canvas: 15 device types, link styles, annotations, undo/redo, auto-layouts, export png/svg/json | `TopologyCanvas.tsx` | Keep | Local | Controller (`/network-snapshots`, `/topology-views`, read-only) | Drawn with the toolkit's canvas; ADR-0014 connection grammar where facts exist. In enterprise mode the canvas shows controller snapshots; edits are saved as topology views. |
| 3D topology (three.js) | `TopologyCanvas3D.tsx` | Drop | — | — | No GPU scene graph in the toolkits; low operator value. v2 candidate if asked. |
| Live SNMP overlay (get, walk, interface stats) | `snmp/*`, `/ws/topology-live` | Change | Local | n/a | Pure-Rust SNMP v2c/v3 client in-process; polling, no WebSocket. |
| Discovery: CDP/LLDP neighbours, SNMP neighbours, nmap, traceroute | `discovery/*`, `DiscoveryModal.tsx` | Change | Local | Controller discovery (`/discovery-*`) | Standalone keeps CLI and SNMP neighbour discovery; nmap (an external binary) is dropped. Enterprise launches controller discovery jobs. |
| NetBox import | `netbox_sources` | Keep (owner, 2026-12-13: "we need this integration") | Local | n/a | Devices from a NetBox instance become saved sessions. Planned for M3.5 (`docs/05` §1); the sync rules are settled in that packet. The M2 read-only NetBox enrichment source stays as it is. |
| LibreNMS and crawler imports | `librenms_sources`, `netstacks_crawler_sources` | Drop | — | — | The crawler is retired (D-023); LibreNMS is not wanted (owner, 2026-12-13: "only NetBox for now"). |
| Traceroute dialog | `TracerouteDialog.tsx` | Keep | Local | n/a | Runs on the device through the session, not on the laptop. |

## 11. Settings, themes, clipboard, search

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| 24 settings tabs | `lib/settingsTabs.ts` | Change | Local | Controller (per profile) | Settings is a window with a left list (per skin): General, Terminal, Appearance, Keyboard, Profiles, Jump hosts, Tunnels, Highlighting, Enrichment, Security, Trusted hosts, Recordings, Logs, Clipboard, Controllers, AI. |
| App themes system, light, light-deep, dark | `appTheme.ts` | Change | Local | Controller | Light and dark from the ADR-0013 tokens plus system follow (`docs/06-ui.md`). |
| 12 terminal colour themes plus custom | `terminalThemes.ts` | Keep | Local | Controller | Same list; custom themes as JSON. |
| macOS vibrancy and Windows Mica | Tauri window effects | Change | Local | Controller | Only where the toolkit offers it as a window option (`docs/02`). |
| Clipboard history with provenance, retention, pinning, credential scrubbing | `components/clip/*` | Keep | Local | Controller | Scrubbed with the sanitizer's credentials-only mode before storage. |
| Paste hygiene presets and multi-line paste confirm | `clipTransforms.ts`, `PastePreview.tsx` | Keep | Local | Controller | Modal at two or more lines. M2-done (T13): presets are a `paste_presets` table with five built-ins and a preset picker in the review; the review for any line break stays mandatory. |
| OSC 52 clipboard writes | `Terminal.tsx` | Keep | Local | Controller | Opt-in per session, as alacritty_terminal's `Osc52` config allows. |
| Terminal find (case, regex) | `FindBar.tsx` | Keep | Local | Controller | alacritty_terminal regex search. |
| Command palette merging commands and search hits | `search.rs` | Change | Local | Controller | Commands, sessions, settings and trusted hosts; no documents, MOPs or scripts. |
| Keyboard shortcuts, rebindable (~40 actions) | `useKeyboard.ts` | Keep | Local | Controller | Per-skin defaults in `docs/06-ui.md` §6. |

## 12. Dropped product areas (owner review)

These are whole areas the old app carried that the native client will not. Each removes a user-facing capability and is listed for the owner's decision.

| Area | Old implementation | Why dropped |
|---|---|---|
| Documents with version history and Monaco | `documents*`, `SftpEditorTab.tsx` | Not a terminal concern; an embedded code editor is a product of its own. |
| Python scripts and minijinja templates, LSP bridge, Pyrefly install | `scripts.rs`, `/lsp/ws/*` | "No Python" rule; a scripting host is out of scope. |
| MOPs, changes, snapshots with approvals and rollback | `mop_*`, `changes`, `snapshots` | Device change belongs to the controller's Phase 07 with approvals and audit (ADR-0012 §3). |
| Workspaces with a git client | `/workspace/git/*` | Not a terminal concern. |
| API client and quick actions | `api_resources`, `quick_actions` | Not a terminal concern. |
| Remote agent deploy over SFTP | `/api/remote-agents/*` | Depended on the sidecar binary. |
| Local file endpoints and run-python | `/api/local/*` | Were a service for the webview; the native UI uses the file system directly where a feature needs it. |
| Incidents, alerts, profiling agents (plugins) | `/plugins/*` | Incident management is removed (D-080); alerts live in the controller web UI. |
| Embedded docs knowledge base | `/docs-kb*` | Help opens the web documentation. |
| Config management: templates, stacks, deployments | controller-only routes | Controller web UI feature (Phase 07). |

## 13. Updates, packaging, diagnostics, platform

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Auto-update: check 3 s after launch, banner, download, relaunch; minisign-signed | `UpdateChecker.tsx`, `tauri-plugin-updater` | Change | Local | Local | Signed manifests and in-app download stay; the mechanism is in `docs/01-architecture.md` §9. |
| Backup and shareable seed (`VACUUM INTO`, secrets stripped) | `db_backup.rs` | Keep | Local | n/a | Same two export kinds; import staged and swapped at next start. M2-done (T15): the seed also drops clipboard history, recents and recordings rows; Factory Reset is staged and backed up by the swap. |
| Sessions JSON and CSV export | frontend | Keep | Local | Controller | M2-done (T15): JSON 2.0 and CSV with protocol and folder path; the old 1.0 JSON is read. |
| Tracing with URI logging off to hide tokens | `main.rs` | Change | Local | Controller | No tokens in URIs exist; logs redact through typed secrets (`docs/03` §3). |
| No telemetry | — | Keep | — | — | Stays that way. |
| Native menu bar on macOS only; HTML menu elsewhere | `src-tauri/main.rs` | Change | Local | Controller | Native menus on every platform the toolkit supports; the gap list is in `docs/02`. |
| No tray, no notifications | — | Change | Local | Controller | OS notifications for disconnects and finished transfers where the toolkit exposes them; tray is v2. |
| Window state restore (main window only) | `tauri-plugin-window-state` | Keep | Local | Controller | Every window. |
| Two data directories (`netstacks/`, `net.netstacks.Terminal/`) | `dirs` crate | Change | Local | Controller | One directory per OS (`docs/01` §8). M2-done (T17): what the old directories really are. `netstacks/` under `data_local` (`~/.local/share`, `~/Library/Application Support`, `%LOCALAPPDATA%`) is the old app's data: `netstacks.db` (and its `-wal` and `-shm`), `config.json` with an optional `db_path`, and `NETSTACKS_DB_PATH` overrides both. The second directory (the bundle identifier, which the old config spells `com.netstacks.terminal` and this row `net.netstacks.Terminal`) holds only the webview's runtime files, no database and nothing to import, so the importer never reads it; settings that lived in the webview's local storage are therefore reported as not imported. This app uses one directory per OS and never touches either. |
| Accessibility: ARIA on ~520 elements, no audit | frontend | Change | Local | Controller | First-class criterion with screen-reader testing (`docs/02` §4). |
| i18n | none | Drop (v1) | — | — | English only in v1; strings are kept in one place so a v2 can translate. |

## 14. Enterprise integration (old controller API)

The old app's enterprise mode is listed here only to show what the user could do; the new controller has a different API (`docs/04-enterprise-client.md`).

| Old behaviour | Verdict | New mechanism |
|---|---|---|
| `POST /api/auth/login` with `client_type: "terminal"`, seat limit 409 | Change | `POST /api/v1/sessions` with the prelogin CSRF flow; no seats (D-015). |
| JWT access + refresh tokens in memory | Change | Controller session cookie held by the client, bearer token minted from it for WebSockets (T-02, `docs/04` §3). |
| `?token=` on every WebSocket | Drop | WebSocket auth in the handshake (T-02). |
| `GET /api/capabilities` | Keep | `GET /api/v1/capabilities` (gap G-00). |
| Controller-proxied SSH over `/ws/ssh` with a 1-byte frame type | Change | Brokered interactive session over `/api/v1/terminal-sessions/{id}/stream` (gap G-01). |
| `switch-org` for platform admins | Keep | `PUT /sessions/current/active-organization`. |
| Self-signed controller certificate pinning with a prompt | Keep | Same behaviour: SAN check, prompt, pin fingerprint per profile, hard refuse on change. |
| 316 distinct controller endpoints across AI, MOP, config management, plugins | Drop most | Only the features in §§2–11 marked Controller or cap. |

## 15. Known defects worth designing out

From `bugs/TRACKER.md` and the audits: `Option<Option<T>>` never clearing nullable fields (97 fields), error text lost on the client, unmapped error codes becoming 500s, a locked vault surfacing as "no password configured", stale closures around the terminal connect path, a 9,000-line `App.tsx`, startup panics from index-before-migration ordering, and `NS-TERM-18` (Windows SSH logins failing with a credentials error, no root cause). The native design answers these with typed error enums end to end (`docs/01` §7), explicit vault states, versioned migrations, and one connection state machine per session.

## 16. UI interaction inventory

> Added 2026-11-30 from a read of `frontend/src` of netstacks-terminal at `~/netstacks-terminal` (read-only), checked against `docs/06-ui.md`, `docs/05-plan.md` §1, `docs/09-m1-packet.md` and `crates/nsn-ui/src/skin/actions.rs`. Source paths are relative to `frontend/src` unless they start with `../`; a few line numbers are approximate. Verdicts follow the feature area's verdict in §§2 to 14; areas §12 drops appear only in the **Dropped** tables at the end of each group.

**Target** values: `M1-done` the new app already has it; `M1.5-done` built in M1.5 (`docs/10`), with the task in the row where it matters; `M1.5` core terminal, session and tab UI proposed for the next slice (the "first-class terminal UI" set below); `M2-done` built in M2 (`docs/11`), with the task in the row (plain `M2` no longer appears); `M3` to `M6` per `docs/05` §1; `Dropped` not built. In 16.15 the Target cell reads `New settings section / milestone`.

### Summary

Recounted at M2-T18 (2026-12-12; two rows moved to Dropped on 2026-12-13 with the CLI flavour): no row reads plain `M1.5` or plain `M2`; each one is `M1-done`, `M1.5-done`, `M2-done` or names the milestone it moved to and why. The counts are made by script (the Target cell with its parentheses removed, last milestone named), and the totals, 801 and 239, are unchanged from the earlier count.

| Target | 16.1 to 16.14 | 16.15 Settings | Rows |
|---|---|---|---|
| M1-done | 135 | 2 | 137 |
| M1.5-done | 140 | 44 | 184 |
| M2-done | 163 | 104 | 267 |
| M3 | 182 | 35 | 217 |
| M4 | 8 | 0 | 8 |
| M5 | 40 | 10 | 50 |
| M6 | 3 | 0 | 3 |
| Dropped | 130 | 44 | 174 |
| Total classified rows | 801 | 239 | 1040 |

Counts are of rows in the per-surface tables, by the milestone the Target cell ends with (in 16.15 the part after the section name; `M2 if kept` counts as M2); the closing "Dropped, excluded from this group" tables and 16.15.26 are extra, and a gesture listed in two surfaces counts twice. The first summary (759 rows) was counted before M1.5 added and split rows. Since the M1.5 count, M2 closed (T1 to T17), the rows that open questions 9 to 11 settled became Dropped (tab groups, custom command items, the profile CLI flavour), and the owner dropped the CLI flavour altogether on 2026-12-13 (deprecated; `docs/11` M2-T18), and the stale M1 and M1.5 rows got their real value.

### Proposed M1.5: first-class terminal UI (129 rows)

| Surface | Items |
|---|---|
| 16.1 Native menu bar | Edit > Cut; Edit > Select All; View > Command Palette... (Cmd+Shift+P); View > Redraw Terminal; View > Actual Size (Cmd+0); View > Zoom In (Cmd+=); View > Zoom Out (Cmd+-); Session > Connect Selected Sessions (Cmd+Shift+Enter); Window > New Window (Cmd+Alt+N); Window > Close All Tabs (Cmd+Shift+W); Window > Close Tabs to the Right; Window > Reopen Closed Tab (Cmd+Shift+T); Native popup context menus (macOS) |
| 16.2 Keyboard shortcuts | Close All Tabs (Cmd+Shift+W); Reopen Closed Tab (Cmd+Shift+T); Command Palette (Cmd+Shift+P); Go to Last Tab (Cmd+9 / Ctrl+9); Zoom In (Cmd+=); Zoom Out (Cmd+-); Actual Size (Cmd+0); Connect Selected Sessions (Cmd+Shift+Enter); Ctrl/Cmd+mouse wheel in terminal; Sidebar session click: Shift+click range, Cmd/Ctrl+click toggle; Sidebar folder rename: Enter commits, Esc cancels; Context menu keys: arrows, Right/Enter opens submenu, Left/Esc back, T; Middle-click paste and copy-on-select |
| 16.3 Command palette | Open palette (Cmd+Shift+P); Command rows; Filtering and ranking; Keys: Down/Tab next, Up/Shift+Tab previous, Enter runs, Esc closes; Empty state; Search hits: session / device; Commands: File group; Commands: Edit group; Commands: View group; Commands: Session group; Commands: Window group; Commands: Navigation group; Commands: Show Sessions / Show Devices |
| 16.4 Terminal area behaviours | Right-click menu: Copy (terminalCopy chord); Right-click menu: Paste (terminalPaste chord); Copy-on-select; Middle-click paste; Link detection: URLs; Zoom in/out/reset (Cmd/Ctrl+= , -, 0); Ctrl/Cmd+wheel font size |
| 16.5 Tab strip and tab context menu | Tab: drag to reorder; Tab: drag to window edge to split; Tab context menu: Duplicate Tab; Tab context menu: Split Right; Tab context menu: Split Down; Tab context menu: Close Other Tabs; Tab context menu: Close Tabs to the Right; Tab context menu: Close All Tabs (Cmd/Ctrl+Shift+W); Tab context menu: Reopen Closed Tab (Cmd/Ctrl+Shift+T) |
| 16.6 Split panes and popout windows | Split pane: drag header to reorder; Split pane header right-click: Move Up / Move Down; Split pane menu: Remove from Split; Split pane menu: Close Tab; Split pane menu: Add Tab to Split > (tab); Split pane menu: Exit Split View; Split pane menu: Close All & Exit; Drag tab to edge: add to existing split |
| 16.7 Status bar | Command palette button (Cmd/Ctrl+Shift+P) |
| 16.8 Top bar and window header | Command center button (Search everything); Global context menu fallback |
| 16.9 Sidebar and session tree | Sidebar resize handle; Sessions / Groups sub-tabs; Refresh button; Sort toggle button; Search field (Search sessions...); Search result footer; Favorites section header; Recent section header; Session row: Cmd/Ctrl+click; Session row: Shift+click; Session row: hover reveals host:port; Session row: Connect button (hover); Session row: favorite star (hover); Folder row: click; Folder row: child count; Folder rename (inline); Recent row: click; Recent row: x button; Recent row: label; Favorite row (in Favorites section); Keyboard: Shift+Enter; Keyboard: F2 rename, Delete; Selection cleared after Connect All; Session menu: Connect All (N); Session menu: Delete Selected (N); Session menu: Connect in New Tab; Session menu: Disconnect; Session menu: Add to / Remove from Favorites; Session menu: Duplicate Session; Folder menu: New Session in Folder; Folder menu: New Subfolder; Folder menu: Rename Folder; Folder menu: Expand All Folders; Folder menu: Collapse All Folders; Recent item menu; Favorites item menu; Credential profile item menu (new tree row); Profile row buttons: Edit / Clone / Delete; Sidebar empty area menu; Menu behaviour; Drag a session into a folder; Drag to reorder sessions; Drag a session beside a folder; Drag to root; Drag a folder; Drag multi-selection; Auto-expand on hover; Drag preview; Drop insertion lines; Drag a session onto the terminal area; Recent Connections list; Connect & Save... button; Save step: Session Name (text) |
| 16.15 Settings | General (Appearance + Terminal option groups, Status Bar, Panels, Host; Terminal Font Size (number 8-32, default 14); Terminal Font Family (select, default System Default); Font Weight (select Normal or Bold, default Normal); Copy on Select (toggle, default off); Middle-Click Paste (toggle, default on); Command Palette (toggle, default on); View category: Open Settings (Mod+,), Zoom In (Mod+=), Zoom Out (Mod+-; Editor: Scrollback Lines (number, default 10000); Editor: Font Family (select), Font Size (slider 8-32, null = inherit) |

### Owner decisions (2026-11-30)

- **M1.5 runs now, before M2.** It is the first-class terminal UI set above, written up as `docs/10-m1_5-packet.md`.
- **Snippets:** Keep, kept simple, in M1.5. Inline autocomplete (ghost text): **Drop**, the owner found it poor. The quick-call menu and API-client features: **Drop for v1**.
- **Sidebar:** Favorites plus Recent, and a folder's context menu gets **Connect all**. There is no separate tab-groups concept, so the Sessions/Groups sub-tabs, Launch group and drag-a-tab-onto-a-group are Dropped.
- **Chord conflicts:** the new chords win. Cmd+Shift+W closes the window and Cmd+Shift+D splits vertically. Close All Tabs is menu-only, with no chord.
- **Terminal conveniences** the old app lacked go into M1.5: scroll to top and bottom, clear scrollback, reset terminal, cursor style and blink, bell, and a right-click behaviour setting. Tab colour, rename and pinning stay out unless the owner asks.
- **Still open, decided with their milestones:** status-line slots (M2 tunnels, M5 certificates), the missing modals (with their features), the SFTP UI (M2), mapped-keys UI and log options (M2 settings).

### Gaps needing an owner decision

Old behaviour with no home yet in `docs/00` to `docs/06`:

- Favorites and a Recent section in the sidebar (docs/06 lists Recent only as a Windows navigation item); tab-group launch (Launch all tabs, drag a tab onto a group) after groups fold into folders.
- Snippets menu, quick-call menu and terminal inline autocomplete (ghost text, Tab to accept).
- Terminal conveniences the old app lacked or did not set, now proposed: scroll to top and bottom, clear scrollback, reset terminal, middle-click tab close, cursor style and blink, bell, right-click behaviour setting.
- Tab colour, rename and pinning are absent from the old app and the design; decide whether they exist.
- Status-line slots for certificate state, tunnel indicators and the network-lost banner.
- Mapped keys (Keep in docs/00) have no settings UI slot; Light (Deep) app theme and status-bar themes are not in docs/06; idle-lock timeout has no control.
- Modals missing from docs/06 §6: command-safety warning, launch group, new topology, discovery, traceroute paste, SecureCRT import, change master password, edit device; the reconnect overlay is an in-tab banner, not a modal.
- SFTP has no designed UI for sort, hidden files, multi-select, dual panes or a breadcrumb.
- Chord conflicts: the old Cmd+Shift+W (Close All Tabs) against the new Close Window, and the old Cmd+Shift+D (Save Tabs as Group) against the new Split Vertical.
- Troubleshooting session capture and MCP servers settings: not mentioned in docs/00 (marked Drop here).

The **Dropped** table closing each group lists what was intentionally excluded (dropped product areas of §12 and dropped features of §§2 to 14).

### 16.1 Native menu bar

Old structure: macOS gets a native menu built in Rust (`../src-tauri/src/main.rs:1319` `build_menu`); Windows/Linux get an HTML menu bar (`components/MenuBar.tsx`) driven by `commands/menuModel.ts`. Both dispatch CommandRegistry commands through `commands/menuBridge.tsx` (`menu://<id>` events, `MENU_ID_TO_COMMAND` in `commands/menuIds.ts`). Items are enabled or disabled from each command's `when(ActiveContext)`; unregistered commands are disabled. On macOS, menu accelerators follow the user's rebinds (`set_menu_accelerators_batch`). Menu order: app menu (macOS only), File, Edit, View, Session, Tools, MOP, AI, Window, Help. Chords are shown as the macOS (Cmd) form; Windows/Linux swaps Cmd for Ctrl (see 16.2). Items marked "(HTML bar only)" or "(native only)" differ between the two bars.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| NetStacks > About NetStacks | macOS app menu only. Opens About dialog. On Windows/Linux it sits in Help. | Keep | M4 | `../src-tauri/src/main.rs:1338` |
| NetStacks > Settings... (Cmd+,) | macOS app menu only. Opens the Settings tab. On Windows/Linux it sits in File. | Change | M1.5-done (T7): opens the settings window | `../src-tauri/src/main.rs:1340` |
| NetStacks > Services, Hide, Hide Others, Show All | macOS predefined OS items. | Keep | M1-done | `../src-tauri/src/main.rs:1349` |
| NetStacks > Quit NetStacks (Cmd+Q) | Predefined quit. HTML bar uses File > Exit (close-requested prompt about live sessions). | Keep | M1-done | `../src-tauri/src/main.rs:1355` |
| File > New Session (Cmd+N) | Opens the Quick Connect dialog (same as Quick Connect). | Change | M1-done | `App.tsx:6161` |
| File > New Terminal Tab (Cmd+T) | Opens a new terminal tab. | Keep | M1-done | `App.tsx:6166` |
| File > New Document (Cmd+Shift+N) | Creates a notes document tab. | Drop | Dropped | `App.tsx:6171` |
| File > Quick Connect... (Cmd+Shift+Q) | Opens Quick Connect dialog. New app chord is Cmd+Shift+K. | Keep | M1-done | `App.tsx:6176` |
| File > Save (Cmd+S) | Saves the active document, script, SFTP editor or MOP tab; disabled on other tabs. | Drop | Dropped | `App.tsx:6214` |
| File > Close Tab (Cmd+W) | Closes the active tab; disabled when no tab. | Keep | M1-done | `App.tsx:6227` |
| File > Settings... (Cmd+,) (Windows/Linux) | Opens the Settings tab. | Change | M1.5-done (T7): opens the settings window | `../src-tauri/src/main.rs:1394` |
| File > Exit (Windows/Linux) | Window close request. | Keep | M1-done | `../src-tauri/src/main.rs:1401` |
| Edit > Undo | Predefined OS undo (execCommand on HTML bar). | Drop | Dropped | `../src-tauri/src/main.rs:1412` |
| Edit > Redo | Predefined OS redo. | Drop | Dropped | `../src-tauri/src/main.rs:1413` |
| Edit > Cut | Predefined OS cut. Only meaningful in text fields. | Keep | M1.5-done | `../src-tauri/src/main.rs:1415` |
| Edit > Copy | Predefined OS copy; copies terminal selection. | Keep | M1-done | `../src-tauri/src/main.rs:1416` |
| Edit > Paste | Predefined OS paste; goes through paste hygiene. | Keep | M1-done | `../src-tauri/src/main.rs:1417` |
| Edit > Select All | Predefined select all. Terminal select-all of scrollback. | Keep | M1.5-done | `../src-tauri/src/main.rs:1418` |
| Edit > Find... (Cmd+F) | Opens the terminal find bar; enabled only on terminal tabs. | Keep | M1-done | `App.tsx:6244` |
| View > Command Palette... (Cmd+Shift+P) | Opens the command palette. | Change | M1.5-done | `App.tsx:6287` |
| View > Toggle Sidebar (Cmd+B) | Shows/hides sidebar. | Keep | M1-done | `App.tsx:6292` |
| View > Toggle AI Panel (Cmd+I) | Opens or toggles the docked AI panel. Becomes a popover. | Change | M3 | `App.tsx:6297` |
| View > Redraw Terminal | Rebuilds glyphs and repaints a garbled screen; terminal tabs only. | Keep | M1.5-done | `App.tsx:6302` |
| View > Actual Size (Cmd+0) | Resets app zoom step (terminal font size step) to 0. | Keep | M1.5-done | `App.tsx:6310` |
| View > Zoom In (Cmd+=) | Increases zoom step, font 9 to 24 px range. | Keep | M1.5-done | `App.tsx:6315` |
| View > Zoom Out (Cmd+-) | Decreases zoom step. | Keep | M1.5-done | `App.tsx:6320` |
| View > Toggle Full Screen | Predefined fullscreen item (Ctrl+Cmd+F on macOS by OS). | Keep | M1-done | `../src-tauri/src/main.rs:1457` |
| Session > Reconnect (Cmd+Shift+R) | Reconnects the active terminal; enabled when connected, disconnected or error. | Keep | M1-done | `App.tsx:6327` |
| Session > Toggle Multi-Send (Cmd+Shift+M) | Toggles broadcast of typed input to selected terminals; terminal tabs only. | Keep | M2-done (T12) | `App.tsx:6340` |
| Session > Connect Selected Sessions (Cmd+Shift+Enter) | Opens all sessions multi-selected in the sidebar; enabled when selection count > 0. | Keep (the Sessions menu's **Connect Selected**, M1.5-T5; its chord is bound in the tree) | M1.5-done | `App.tsx:6348` |
| Session > Open Remote Window... | Deploys agent on active SSH server and opens a window over a tunnel. | Drop | Dropped | `App.tsx:6190` |
| Session > Start Troubleshooting... (Cmd+Shift+K) | Opens troubleshooting-session dialog (AI-led troubleshooting with recording). No home in docs/00. | Drop | Dropped | `App.tsx:6356` |
| Tools > API Client... | Opens the API client. | Drop | Dropped | `App.tsx:6396` |
| Tools > Snippets... | Opens Settings at Snippets. No home in docs/00. | Drop | Dropped | `App.tsx:6404` |
| Tools > Mapped Keys... | Opens Settings at Mapped Keys. | Keep | M2-done (T13): opens Settings > Keyboard; does not scroll to the group. | `App.tsx:6409` |
| Tools > Credential Vault... | Opens Settings at Security (vault). | Change | M1-done | `App.tsx:6413` |
| Tools > Trusted Host Keys... | Opens Settings at Host Keys. | Keep | M2-done (T14): opens Settings > Trusted Hosts. | `App.tsx:6433` |
| Tools > Recordings... | Opens Settings at Recordings. | Keep | M2-done (T14) | `App.tsx:6418` |
| Tools > Session Logs... | Opens Settings at Session Logs. | Keep | M2-done (T14) | `App.tsx:6428` |
| Tools > Saved Layouts... | Opens Settings at Layouts (saved window layouts). | Change | M2-done (T14): opens Settings > General at the Layouts group. | `App.tsx:6423` |
| Tools > Scratchpad (Cmd+Shift+J) | Opens scratchpad. | Drop | Dropped | `App.tsx:6439` |
| MOP > New MOP | Creates a MOP tab. | Drop | Dropped | `App.tsx:6450` |
| MOP > Save MOP | Saves the MOP. | Drop | Dropped | `App.tsx:6454` |
| MOP > Start Execution | Starts MOP run. | Drop | Dropped | `App.tsx:6459` |
| MOP > Run Next Step | Runs next MOP step. | Drop | Dropped | `App.tsx:6464` |
| MOP > Abort Execution... | Aborts MOP run. | Drop | Dropped | `App.tsx:6469` |
| MOP > Complete Execution | Completes MOP run. | Drop | Dropped | `App.tsx:6474` |
| AI > Toggle AI Chat Panel (Cmd+J) | Shows/hides the AI chat side panel. Becomes a popover. | Change | M3 | `App.tsx:6495` |
| AI > AI Settings... | Opens Settings at AI. | Keep | M3-done (T4) | `App.tsx:6481` |
| AI > MCP Servers... | Opens Settings at MCP servers. Not carried over (no MCP in docs/00 tool list). | Drop | Dropped | `App.tsx:6485` |
| AI > AI Memory... | Opens Settings at AI memory. | Change | M3 | `App.tsx:6491` |
| Window > New Window (Cmd+Alt+N) | Native-only item; opens a second app window. Not in the HTML bar. | Keep | M1.5-done | `../src-tauri/src/main.rs:1580` |
| Window > Minimize | Predefined minimize. | Keep | M1-done | `../src-tauri/src/main.rs:1606` |
| Window > Zoom / Maximize | Predefined maximize (toggle). | Keep | M1-done | `../src-tauri/src/main.rs:1607` |
| Window > Show Next Tab (Cmd+Shift+]) | Selects next tab, wraps; disabled with fewer than 2 tabs. | Keep | M1-done | `App.tsx:6368` |
| Window > Show Previous Tab (Cmd+Shift+[) | Selects previous tab, wraps. | Keep | M1-done | `App.tsx:6381` |
| Window > Close All Tabs (Cmd+Shift+W) | Closes every tab; disabled with no tabs. New app: menu only, no chord (owner); closing the last tab closes the window. | Keep | M1.5-done | `App.tsx:6504` |
| Window > Close Tabs to the Right | Closes tabs right of active; disabled on last tab. | Keep | M1.5-done | `App.tsx:6510` |
| Window > Reopen Closed Tab (Cmd+Shift+T) | Reopens the last closed tab; disabled when none. | Keep | M1.5-done | `App.tsx:6522` |
| Help > NetStacks Documentation | Opens www.netstacks.net/docs externally. | Keep | M4 | `App.tsx:6646` |
| Help > About NetStacks (Windows/Linux) | Opens About dialog. | Keep | M4 | `App.tsx:6657` |
| Menu bar Alt mnemonics (HTML bar) | Alt+letter opens a menu (first unused letter of each title); bare Alt press opens File; arrows move between menus and items; Esc closes. Blocked inside xterm, Monaco and modals. | Keep | M1-done | `components/MenuBar.tsx:20` |
| Native popup context menus (macOS) | `popupNativeMenu` shows NSMenu popups with accelerator, check, submenu, disabled items; ids are namespaced so they never fire menu-bar items. New app: the drawn `ContextMenu` on every skin, with the same items, keys and states; GPUI has no native popup menu at the pin (docs/02 §7). | Change | M1.5-done | `lib/nativeMenu.ts:42` |
| Menu enable/disable by context | Each item greyed by the command's `when` predicate on every tab switch. | Keep | M1-done | `commands/menuBridge.tsx:90` |
| Menu accelerator follows rebinds (macOS) | Menu chords re-pushed whenever the user rebinds an action. | Keep | M1.5-done (T7): a rebind re-installs the menus | `commands/menuBridge.tsx:124` |
| Panes, Sessions (folder, credential profile), Vault (create/unlock/lock) menus | Do not exist in the old app. New app already has them. | New | M1-done | docs/06-ui.md |

### 16.2 Keyboard shortcuts

Defaults are in `hooks/useKeyboard.ts:84` `DEFAULT_KEYBINDINGS`, built with `both(chord)`: macOS `Cmd+X`, Windows/Linux `Ctrl+X`. Where mac and win/linux columns match apart from Cmd to Ctrl, only the mac form is shown. Rebinding: Settings > Keyboard captures a chord, refuses conflicts with other actions or reserved keys, persists to localStorage and to the agent/controller (`/settings/keybindings` or `/user-settings/keybindings`). Global dispatch is a capture-phase keydown that defers single-Ctrl chords to xterm and single-modifier chords to text inputs. The New app chord column gives the per-skin chord already built (`crates/nsn-ui/src/skin/actions.rs`); rebinding does not exist yet there.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| New Terminal (Cmd+T / Ctrl+T) | New terminal tab. New app: mac Cmd+T, win Ctrl+T, gnome Ctrl+Shift+T. | Keep | M1-done | `hooks/useKeyboard.ts:86` |
| New Session (Cmd+N / Ctrl+N) | Opens Quick Connect. New app: Cmd+N, Ctrl+N, gnome Ctrl+Shift+N. | Keep | M1-done | `hooks/useKeyboard.ts:87` |
| New Document (Cmd+Shift+N) | New notes document. | Drop | Dropped | `hooks/useKeyboard.ts:88` |
| Close Tab (Cmd+W / Ctrl+W) | Closes active tab. New app: Cmd+W, Ctrl+W, gnome Ctrl+Shift+W. | Keep | M1-done | `hooks/useKeyboard.ts:89` |
| Close All Tabs (Cmd+Shift+W) | Closes all tabs. New app maps Cmd+Shift+W to Close Window instead; Close All Tabs is menu only. | Change | M1.5-done | `hooks/useKeyboard.ts:90` |
| Reopen Closed Tab (Cmd+Shift+T) | Reopens last closed tab. New app: Cmd+Shift+T, Ctrl+Shift+T, GNOME Ctrl+Shift+Alt+T; the last 10 closed tabs. | Keep | M1.5-done | `hooks/useKeyboard.ts:91` |
| Quick Connect (Cmd+Shift+Q) | Opens Quick Connect. New app: Cmd+Shift+K, Ctrl+Shift+K. | Change | M1-done | `hooks/useKeyboard.ts:92` |
| Command Palette (Cmd+Shift+P) | Opens command palette. | Keep | M1.5-done | `hooks/useKeyboard.ts:93` |
| Find in Terminal (Cmd+F / Ctrl+F) | Opens find bar (handled in Terminal keydown because xterm defers Ctrl). New app: Cmd+F, Ctrl+F, gnome Ctrl+Shift+F. | Keep | M1-done | `hooks/useKeyboard.ts:94` |
| Save Terminal Output to Docs (Cmd+Shift+S) | Opens save-to-docs dialog for the terminal. | Drop | Dropped | `hooks/useKeyboard.ts:95` |
| AI Assistant (Cmd+I) | Opens AI chat with active terminal as context. Becomes the AI popover. | Change | M3 | `hooks/useKeyboard.ts:96` |
| Toggle AI Chat Panel (Cmd+J) | Toggles docked AI panel. No docked panels in new design. | Change | M3 | `hooks/useKeyboard.ts:97` |
| AI Generate Script (Cmd+Shift+G) | Opens AI script generator. | Drop | Dropped | `hooks/useKeyboard.ts:98` |
| AI: Open Chat Tab (Cmd+Shift+A) | Opens full chat as a tab. AI is a popover, not a tab. | Change | M3 | `hooks/useKeyboard.ts:109` |
| Toggle Sidebar (Cmd+B / Ctrl+B) | Shows/hides sidebar. New app: Cmd+B, Ctrl+B. | Keep | M1-done | `hooks/useKeyboard.ts:99` |
| Next Tab (Cmd+Shift+] / Ctrl+Shift+]) | Selects next tab. New app: mac Cmd+Shift+], win and gnome Ctrl+Tab. | Keep | M1-done | `hooks/useKeyboard.ts:100` |
| Previous Tab (Cmd+Shift+[ / Ctrl+Shift+[) | Selects previous tab. New app: mac Cmd+Shift+[, win and gnome Ctrl+Shift+Tab. | Keep | M1-done | `hooks/useKeyboard.ts:101` |
| Go to Tab 1..8 (Cmd+1..8 / Ctrl+1..8) | Jumps to Nth tab; fixed, not rebindable. New app: Cmd+1..8, Ctrl+1..8 (9 is the last tab since M1.5-T1). | Keep | M1-done | `App.tsx:6560` |
| Go to Last Tab (Cmd+9 / Ctrl+9) | Jumps to the last tab (browser convention). New app: Cmd+9, Ctrl+9 since M1.5-T1 (it mapped 9 to tab 9 before). | Change | M1.5-done | `App.tsx:6581` |
| Toggle Multi-Send (Cmd+Shift+M) | Toggles multi-send for the tab. | Keep | M2-done (T12) | `hooks/useKeyboard.ts:102` |
| Reconnect Session (Cmd+Shift+R) | Reconnects the active terminal. No chord in new app yet (menu item only). | Keep | M1-done | `hooks/useKeyboard.ts:103` |
| Open Settings (Cmd+,) | Opens Settings tab. Becomes the settings window. | Change | M1.5-done (T7): opens the settings window | `hooks/useKeyboard.ts:104` |
| Zoom In (Cmd+=) | Increases terminal zoom step. | Keep | M1.5-done | `hooks/useKeyboard.ts:105` |
| Zoom Out (Cmd+-) | Decreases zoom step. | Keep | M1.5-done | `hooks/useKeyboard.ts:106` |
| Actual Size (Cmd+0) | Resets zoom. | Keep | M1.5-done | `hooks/useKeyboard.ts:107` |
| Connect Selected Sessions (Cmd+Shift+Enter) | Opens all sidebar-selected sessions. | Keep (`⇧⌘↩`, `Ctrl+Shift+Enter`, while the tree has the keyboard, M1.5-T5) | M1.5-done | `hooks/useKeyboard.ts:108` |
| Quick Look: Notes / Templates / Outputs (Cmd+Shift+E / L / U) | Opens docs sidebar at a category. | Drop | Dropped | `hooks/useKeyboard.ts:112` |
| Save Document (Cmd+S) | Saves the active editable tab; passes through on other tabs. | Drop | Dropped | `hooks/useKeyboard.ts:116` |
| Run Script (Cmd+Enter) | Runs active script tab; passes through elsewhere. | Drop | Dropped | `hooks/useKeyboard.ts:117` |
| Start Troubleshooting Session (Cmd+Shift+K) | Opens troubleshooting dialog. | Drop | Dropped | `hooks/useKeyboard.ts:118` |
| Open Scratchpad (Cmd+Shift+J) | Opens scratchpad. | Drop | Dropped | `hooks/useKeyboard.ts:120` |
| Clipboard History (Cmd+Shift+H) | Opens clipboard history palette. New app: Cmd+Shift+H, Ctrl+Shift+H. | Keep | M1-done | `hooks/useKeyboard.ts:121` |
| Copy Selection (Cmd+Shift+C / Ctrl+Shift+C) | Copies terminal selection without sending SIGINT. Fixed alias Ctrl+Insert. New app: Cmd+C, Ctrl+Shift+C. | Keep | M1-done | `hooks/useKeyboard.ts:124` |
| Paste, preset + confirm dialog (Cmd+V / Ctrl+V) | Paste with hygiene preset and review. Fixed alias Shift+Insert. New app: Cmd+V, Ctrl+Shift+V. | Keep | M1-done | `hooks/useKeyboard.ts:125` |
| Paste Passthrough, raw (Cmd+Shift+V / Ctrl+Shift+V) | Raw paste, no dialog. New app: Cmd+Shift+V, Ctrl+Alt+Shift+V. | Keep | M1-done | `hooks/useKeyboard.ts:126` |
| Group Selected Tabs (Cmd+G) | Groups the selected tabs. docs/00: groups fold into folders of saved sessions. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `hooks/useKeyboard.ts:127` |
| Save Tabs as Group (Cmd+Shift+D) | Saves open tabs as a named group; standalone only. Conflicts with new app split-vertical chord. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `hooks/useKeyboard.ts:129` |
| Fixed reserved chords (Cmd+Alt+N new window, Cmd+C/X/A/Z, Cmd+Shift+Z, Cmd+Q or Alt+F4, Cmd+H, Cmd+M) | Offered to the rebind editor so a new chord cannot silently lose. | Keep | M1.5-done (T7): the fixed chords (New Window, clipboard, Select All, Quit, Minimize) count as holders, so a rebind onto one is refused | `hooks/useKeyboard.ts:158` |
| Settings > Keyboard page | Search box, actions grouped Terminal/Navigation/View/Sessions/AI/Documents, per-row chord kbd, Edit (press keys, Save/Cancel, conflict error), Reset, Reset All. Enterprise hides standalone-only rows. | Keep | M1.5-done (T7); Mapped Keys group M2-done (T13) | `components/KeyboardSettings.tsx:127` |
| Settings > Mapped Keys page | List chord to command (optionally vault secret, Reveal/Hide), Edit, Delete confirm, add form with chord capture; duplicates refused. | Keep | M2-done (T13) | `components/SettingsMappedKeys.tsx:216` |
| Mapped key firing in terminal | Matching chord in xterm sends the saved command plus Enter instead of the key; secret commands fetched from vault on demand (toast if locked). | Keep | M2-done (T13): a locked vault shows "Unlock the vault to use <chord>" in the status line, with Unlock. | `components/Terminal.tsx:2486` |
| Ctrl/Cmd+mouse wheel in terminal | Changes the terminal font size 8 to 32 px, per terminal. | Keep | M1.5-done | `components/Terminal.tsx:2668` |
| Terminal inline autocomplete: Tab accepts, Esc dismisses | When ghost suggestion shows, Tab accepts the first, Esc clears. No home in docs/00. | Drop | Dropped | `components/Terminal.tsx:3496` |
| Terminal capture mode: Ctrl/Cmd+D completes, Esc cancels | Output-capture mode for saving to docs. | Drop | Dropped | `components/Terminal.tsx:2628` |
| Find bar: Enter next, Shift+Enter previous, Esc closes | Keys inside the find input; case and regex toggles are checkboxes. | Keep | M1-done | `components/FindBar.tsx:48` |
| Sidebar session click: Shift+click range, Cmd/Ctrl+click toggle | Multi-select sessions (and folders) for Connect Selected and bulk actions. | Keep (M1.5-T5) | M1.5-done | `components/SessionPanel.tsx:1260` |
| Sidebar section bar: Left/Right/Up/Down | Arrow keys switch the activity-bar view in the macOS navigator bar. | Drop | Dropped | `components/SidebarSections.tsx:24` |
| Sidebar folder rename: Enter commits, Esc cancels | Inline rename input. | Keep (M1.5-T5; leaving the field commits too since M1.5-T8) | M1.5-done | `components/SessionPanel.tsx:1479` |
| Modal: Esc closes, Enter submits, Tab trapped | Enter submits only when not in a textarea, select or contenteditable and no modifier is held. | Keep | M1-done | `hooks/useModalKeyboard.ts:112` |
| Modal / overlay Esc dismiss | Shared Escape dismiss for popovers and overlays. | Keep | M1-done | `hooks/useOverlayDismiss.ts:66` |
| Paste review dialog: Enter pastes, Ctrl/Cmd+Enter pastes from editor | Enter on the dialog pastes; inside the text editor only Ctrl/Cmd+Enter does. | Keep | M1-done | `components/clip/PastePreview.tsx:59` |
| Clipboard history: Up/Down, Enter pastes, Ctrl/Cmd+Enter copies, Delete removes | Keys in the palette; Delete only with empty query. | Keep | M1-done | `components/clip/ClipHistoryPalette.tsx:159` |
| Quick Connect dialog: Esc | Closes, or closes the nested save dialog first. | Keep | M1-done | `components/QuickConnectDialog.tsx:116` |
| Context menu keys: arrows, Right/Enter opens submenu, Left/Esc back, Tab closes | Keyboard navigation of context menus. | Keep | M1.5-done | `components/ContextMenu.tsx:141` |
| Broadcast dialog: Ctrl/Cmd+Enter sends | Submits the broadcast. | Keep | M2-done (T12) | `components/BroadcastCommandDialog.tsx:147` |
| macOS Force Touch on terminal | Force click opens an action popover for the selection. | Drop | Dropped | `components/Terminal.tsx:2700` |
| Middle-click paste and copy-on-select | Settings toggles; middle click pastes unless the app reports mouse. | Keep | M1.5-done | `components/Terminal.tsx:2680` |

### 16.3 Command palette

Old behaviour: opened by Cmd+Shift+P or View > Command Palette; a centred overlay with one text input ("Type a command..."), no mode prefixes (no `>` or `@` syntax). The list merges (a) entity search hits from `GET /search` under a "Results" heading, debounced 150 ms, and (b) every registered command (CommandRegistry) plus a small legacy list from `App.tsx`. Disabled commands (failing `when`) are shown greyed and skipped by arrow keys.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Open palette (Cmd+Shift+P) | Overlay with search input focused, selection reset. Click outside or Esc closes. | Change | M1.5-done | `components/CommandPalette.tsx:271` |
| Command rows | Each row shows category, label and shortcut (current rebound chord, glyphs on macOS); hover selects; disabled rows show "Not available in the current context" tooltip. | Change | M1.5-done | `components/CommandPalette.tsx:297` |
| Filtering and ranking | Case-insensitive: label prefix, word prefix, substring, then category or description match. Enabled rows first, then rank, then alphabetical. | Keep | M1.5-done | `components/CommandPalette.tsx:103` |
| Recently used items kept between runs | Not in the old app (no use ranking). New app: the palette ranks what was used lately, kept in memory (M1.5-T2). | New | M2-done (T14): the last 50 commands and sessions picked, as ids, in `app_state`. | `components/CommandPalette.tsx:103` |
| Keys: Down/Tab next, Up/Shift+Tab previous, Enter runs, Esc closes | One cursor spans hits then commands; disabled rows skipped. | Keep | M1.5-done | `components/CommandPalette.tsx:196` |
| Empty state | "No commands found" when nothing matches and no hits. | Keep | M1.5-done | `components/CommandPalette.tsx:295` |
| Search hits: session / device | Opens the session (`netstacks:open-session`). docs/00: palette lists sessions, settings and trusted hosts. | Keep | M1.5-done | `App.tsx:2981` |
| Search hits: topology | Opens the topology tab. | Keep | M3-done (T10): the palette lists every topology of the library by name, and Enter opens its tab; not recorded in the history. | `App.tsx:2987` |
| Search hits: mop / doc / script / workspace / quick-action / snippet | Opens a MOP, document or script tab; the last three have no opener. | Drop | Dropped | `App.tsx:2990` |
| Search hits: settings pages and trusted hosts | Not in old hits; docs/00 adds them to the new palette. | New | M2-done (T14): settings pages and rows, trusted hosts and saved layouts; not recorded in the history. | docs/00-feature-inventory.md:142 |
| Commands: File group | New Session, New Terminal Tab, Quick Connect..., Close Tab. | Keep | M1.5-done | `App.tsx:6161` |
| Commands: Edit group | Find..., Clipboard: History..., Clipboard: Paste with preview..., Clipboard: Import from OS clipboard (records the OS clipboard in history). | Keep | M1.5-done | `App.tsx:6244` |
| Commands: View group | Settings..., Command Palette..., Toggle Sidebar, Redraw Terminal, Actual Size, Zoom In, Zoom Out. Settings is M1.5-done (T7), like the others. | Keep | M1.5-done | `App.tsx:6237` |
| Commands: Session group | Reconnect, Toggle Multi-Send, Connect Selected Sessions. | Keep | M1.5-done | `App.tsx:6327` |
| Commands: Window group | Show Next Tab, Show Previous Tab, Close All Tabs, Close Tabs to the Right, Reopen Closed Tab. | Keep | M1.5-done | `App.tsx:6368` |
| Commands: Navigation group | Go to Tab 1..8 and Go to Last Tab (only when that many tabs exist). | Keep | M1.5-done | `App.tsx:6531` |
| Commands: Show Sessions / Show Devices | Switches sidebar view and opens the sidebar; label depends on mode. | Change (**Show Sessions** in the View menu and the palette shows the sidebar and gives its tree the keyboard, M1.5-T8; there is one sidebar view, so no switch; Show Devices comes with the controller's devices, M5) | M1.5-done | `App.tsx:6611` |
| Commands: Show Topology | Switches sidebar to topology. | Change | M3-done (T10): **Show Topology** in the View menu and the palette shows the sidebar, opens its Topologies section and gives the tree the keyboard (the Topologies section is part of the one sidebar, so there is no view to switch) | `App.tsx:6616` |
| Commands: Tools group (Snippets, Mapped Keys, Credential Vault, Recordings, Saved Layouts, Session Logs, Trusted Host Keys) | Each opens a Settings tab. Become settings-window pages. | Change | M2-done (T14) | `App.tsx:6404` |
| Commands: AI group (Toggle AI Assistant, AI Settings, AI Memory, AI: Open Chat, AI: Open Chat Tab) | Open AI surfaces. Become the popover. | Change | M3 | `App.tsx:6481` |
| Commands: Help group | NetStacks Documentation, About NetStacks. | Keep | M4 | `App.tsx:6646` |
| Commands: Setup Wizard (standalone only) | Opens first-run setup wizard for AI and integrations. | Change | M2-done (T17): the first-run offer "Bring your sessions from NetStacks Terminal?" | `App.tsx:5504` |
| Commands: Deploy Remote Agent..., Open Remote Window... | Remote agent over SSH; only with active SSH tab. | Drop | Dropped | `App.tsx:6181` |
| Commands: Documents, scripts, MOPs, API client, scratchpad, agents, workspaces | New Document, New Script, New MOP, Save MOP, Start/Run Next/Abort/Complete Execution, API Client..., API Client: New Request, Scratchpad..., Show Documents/MOPs/Agents/Workspaces, AI: Generate Script. | Drop | Dropped | `App.tsx:6450` |

#### Dropped, excluded from this group

| Item | Old behaviour | Source |
|---|---|---|
| File > New Document, Save, shortcuts New Document / Save Document / Quick Look Notes, Templates, Outputs | Document tabs and the docs library. | `App.tsx:6171` |
| Run Script (Cmd+Enter), AI Generate Script (Cmd+Shift+G), New Script | Script tabs and AI script generation. | `hooks/useKeyboard.ts:117` |
| MOP menu (New, Save, Start, Run Next, Abort, Complete) | MOP planning and execution. | `commands/menuModel.ts:54` |
| Tools > API Client, API Client: New Request | API client and quick actions. | `App.tsx:6396` |
| Tools > Scratchpad (Cmd+Shift+J) | Scratchpad. | `App.tsx:6439` |
| Session > Open Remote Window, Deploy Remote Agent | Remote agent deploy over SFTP and sidecar window. | `App.tsx:6181` |
| Session > Start Troubleshooting (Cmd+Shift+K) | Troubleshooting session dialog. No home in docs/00 (gap). | `App.tsx:6356` |
| Tools > Snippets | Snippets library and terminal snippets menu. No home in docs/00 (gap). | `App.tsx:6404` |
| AI > MCP Servers | MCP server settings. No home in docs/00 (gap). | `App.tsx:6485` |
| Edit > Undo, Redo | OS undo and redo; no terminal meaning. | `../src-tauri/src/main.rs:1412` |
| Save Terminal Output to Docs (Cmd+Shift+S), capture mode (Ctrl+D, Esc) | Output capture to documents. | `hooks/useKeyboard.ts:95` |
| Terminal inline autocomplete (Tab accept, Esc dismiss) | Ghost-text command suggestions. No home in docs/00 (gap). | `components/Terminal.tsx:3496` |
| Force Touch popover on terminal | macOS force-click action popover; platform code is out of v1. | `components/Terminal.tsx:2700` |
| Sidebar section bar arrow keys | macOS navigator bar for multi-view activity bar; new app has no activity bar. | `components/SidebarSections.tsx:24` |
| Show Documents, Show MOPs, Show Agents, Show Workspaces (palette) | Sidebar views for dropped areas. | `App.tsx:6620` |
| Search hits mop, doc, script, workspace, quick-action, snippet | Entity types of dropped areas. | `api/search.ts:3` |


### 16.4 Terminal area behaviours

Right-click menu on the terminal (no detection under pointer). Order as built in `Terminal.tsx` (aiMenuItems, loggingMenuItems, recordingMenuItems, saveToDocs, traceroute, custom commands). The old app has no Clear Scrollback, Reset Terminal, Select All, Copy as HTML, Send Break or word/line selection items; View > Redraw Terminal is the only repaint command.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Right-click menu: Ask AI | Opens floating AI chat at the click point, seeded with the selection | Change (becomes the assistant popover, D-085) | M3 | `components/ContextMenu.tsx:539` |
| Right-click menu: AI: Explain | Disabled without a selection; sends selection to AI explain | Change (assistant popover with proposal chips) | M3 | `components/ContextMenu.tsx:569` |
| Right-click menu: AI: Fix/Debug | Disabled without a selection; AI fix action | Change (assistant popover) | M3 | `components/ContextMenu.tsx:583` |
| Right-click menu: AI: Suggest | Disabled without a selection; AI suggest action | Change (assistant popover) | M3 | `components/ContextMenu.tsx:595` |
| Right-click menu: Copy (terminalCopy chord) | Disabled without a selection; copies selection with clipboard-history provenance | Keep | M1.5-done | `components/ContextMenu.tsx:612` |
| Right-click menu: Paste (terminalPaste chord) | Reads OS clipboard; multi-line goes to paste review dialog, flavor preset applied | Change (the review always starts on Raw; the user picks a preset in it; owner 2026-12-13: CLI flavour deprecated) | M1.5-done | `components/ContextMenu.tsx:626` |
| Right-click menu: Session Settings | Only for saved sessions; opens session settings dialog | Change (modal, Edit session; **Edit Session…** at the menu's end, only over a saved session's tab, M1.5-T8) | M1.5-done | `components/ContextMenu.tsx:645` |
| Right-click menu: Start / Stop Session Logging | After a divider; toggles plain-text session log to file; LOG badge shown while on | Keep | M2-done (T11) | `components/Terminal.tsx:3803` — Start Session Log… opens the modal, Stop is one click; the LOG badge's tooltip is the file's path. |
| Right-click menu: Start / Stop Recording | Only with capability local_session_recording; asciicast recording; REC badge while on | Keep (output only: typed input is never recorded, `docs/03` §3) | M2-done (T8) | `components/Terminal.tsx:3834` |
| Right-click menu: Save Output to Docs... (Cmd/Ctrl+Shift+S) | Opens path dialog and saves buffer as a document | Drop (documents dropped) | Dropped | `components/Terminal.tsx:3858` |
| Right-click menu: Visualize Traceroute / MTR | Only when selection parses as traceroute output; opens topology view of hops | Keep (Traceroute dialog) | M3 | `components/Terminal.tsx:3879` |
| Right-click menu: custom command items | Divider then user-defined custom commands (static ones always, detection ones on match); needs local_integrations | Drop (owner, open question 10: the Custom Actions tab is Dropped, 16.15.26; the Snippets submenu covers the need) | Dropped | `components/ContextMenu.tsx:677` |
| Right-click on detected token: Ping (value) | IPv4/IPv6/hostname: types ping into the session; label shows Private/Multicast/Loopback badge | Keep (typed at the prompt **without Return**, as snippets are; the old app sent CR. The badge is dropped: the card says what an address is) | M2-done (T4) | `components/ContextMenu.tsx:1020` |
| Right-click on detected token: Traceroute | IP, hostname, CIDR-less: runs traceroute in the session | Keep (typed without Return) | M2-done (T4) | `components/ContextMenu.tsx:1026` |
| Right-click on detected token: MTR | IP or hostname: runs mtr in the session | Keep (typed without Return) | M2-done (T4) | `components/ContextMenu.tsx:1032` |
| Right-click on detected token: DNS Reverse Lookup | IP: reverse DNS lookup command | Change (**Reverse Lookup** opens the lookup card on its DNS section, through `hickory-resolver` and the system configuration; no command is typed) | M2-done (T4) | `components/ContextMenu.tsx:1038` |
| Right-click on detected token: Whois Lookup | IP, hostname, CIDR: whois | Drop (owner, 2026-12-01: laptop whois is out of M2; the old app ran the system `whois` binary and external binaries are refused, section 10. The AS section of the card, Team Cymru DNS, covers the AS) | Dropped | `components/ContextMenu.tsx:1044` |
| Right-click on detected token: OUI Lookup: (mac) | MAC: vendor lookup | Keep (opens the card on the vendor section; the vendor comes from the bundled IEEE registry, longest prefix across MA-L, MA-M and MA-S) | M2-done (T4) | `components/ContextMenu.tsx:1055` |
| Right-click on detected token: DNS Lookup: (host) | Hostname: DNS lookup | Change (opens the card on its DNS section: the A and AAAA records) | M2-done (T4) | `components/ContextMenu.tsx:1066` |
| Right-click on detected token: SNMP Stats: (interface) | Interface name, only with saved session plus profile; opens SNMP quick-look popover | Keep (popover) | M3 | `components/ContextMenu.tsx:1099` |
| Right-click on detected token: Show Interface: (interface) | Types show interface command | Change (an AI action in the old app, not a typed command; with SNMP Stats it moves to the assistant) | M3 | `components/ContextMenu.tsx:1108` |
| Right-click on detected token: Show VLAN Info: (vlan) | Types show vlan command | Change (an AI action in the old app; moves to the assistant) | M3 | `components/ContextMenu.tsx:1117` |
| Right-click on detected token: Calculate Subnet / Ping Network (cidr) | CIDR: subnet calculation and network ping | Change (**Calculate Subnet** opens the card with the facts computed locally: network, mask, wildcard, broadcast, hosts; the old app sent an AI prompt. **Ping Network** is typed without Return) | M2-done (T4) | `components/ContextMenu.tsx:1127` |
| Right-click on detected token: ASN Lookup: (asn) | ASN: lookup | Change (Team Cymru DNS, opt-in and off by default: the item appears only once the source is on, because it sends the value to a third party) | M2-done (T4) | `components/ContextMenu.tsx:1158` |
| Right-click on detected token: Copy: (value) | Last item after divider; copies normalised value | Keep (the identifier's items head the menu, with **Look Up**, the keyboard path to the card; Copy is the last of them) | M2-done (T4) | `components/ContextMenu.tsx:1170` |
| Right-click on detected token: custom command items | Detection-typed custom commands appended | Drop (open question 10: the Custom Actions tab is dropped, section 16.15.26; the Snippets submenu covers the need) | Dropped | `components/Terminal.tsx:3913` |
| Mouse selection (drag) | xterm drag selection; double-click selects word, triple-click selects line; no block mode | Keep | M1-done | `components/Terminal.tsx:2415` |
| Copy-on-select | Setting terminal.copyOnSelect (session or profile override); on mouseup copies selection | Keep | M1.5-done | `components/Terminal.tsx:2646` |
| Middle-click paste | Pastes clipboard unless remote app has mouse tracking on; setting terminal.middleClickPaste | Keep | M1.5-done | `components/Terminal.tsx:2655` |
| Right-click paste | None in old app: right-click always opens the menu | Change (new setting `terminal.right_click`: `menu`, the default, or `paste` like PuTTY; Shift+right-click still opens the menu) | M1.5-done | `components/Terminal.tsx:2635` |
| Right-click menu: Paste Raw, Select All, Find, Clear Scrollback, Reset Terminal, Scroll to Top and Bottom, Split Right and Down | Not in the old menu; each is the shared action of the menu bar, enabled only when it works | Keep (add) | M1.5-done | `components/ContextMenu.tsx:612` |
| Right-click menu: Copy Link, Open Link | Not in the old menu; shown only over a link (URL or OSC 8) | Keep (add) | M1.5-done | `components/Terminal.tsx:2432` |
| Block selection (Alt-drag) | No block mode in the old app | Keep (add) | M1.5-done | `components/Terminal.tsx:2415` |
| Copy chord (Cmd/Ctrl+Shift+C, Ctrl+Insert) | Rebindable; copies selection, never reaches the shell | Keep | M1-done | `components/Terminal.tsx:2526` |
| Paste chord (Cmd/Ctrl+V, Shift+Insert) | Rebindable; smart paste with multi-line review dialog | Keep | M1-done | `components/Terminal.tsx:2531` |
| Paste Passthrough (Cmd/Ctrl+Shift+V) | Raw clipboard, no dialog, no preset | Keep (Paste raw) | M1-done | `components/Terminal.tsx:2529` |
| Paste image | Image on clipboard or dropped: saved as numbered PNG, path typed at prompt (remote: base64 over stty -echo) | Drop (shell-injection style upload; SFTP covers it) | Dropped | `components/Terminal.tsx:1128` |
| Drop files on terminal | Tauri native drop routes image files to the paste-image handler | Change (SFTP drag and drop) | M2-done (T10): on an SSH tab, "Upload N items to host:folder?", into the OSC 7 folder, else the start folder | `components/Terminal.tsx:1189` |
| Link detection: URLs | xterm WebLinksAddon; click opens in default browser, toast on failure | Keep | M1.5-done | `components/Terminal.tsx:2432` |
| Link detection: OSC 8 hyperlinks | No custom handler; xterm default | Keep (alacritty OSC 8, docs/00 section 3) | M1.5-done | `components/Terminal.tsx:2418` |
| Link detection: IPs, hostnames, MACs, CIDR, VLAN, interface, ASN | useDetection recognises these for the right-click menu only; not underlined or clickable | Keep (context menu), and the identifier under the pointer is underlined (merges section 16.15.11). Built into `nsn-term` as nine matchers, found on demand for the cell under the pointer, never while the device tracks the mouse or a selection is dragged. The interface forms are two matchers, Cisco and Junos, each with its own switch, and both always on (the old app gated them by a CLI flavour; dropped, owner 2026-12-13) | M2-done (T4) | `hooks/useDetection.ts` |
| Hover enrichment popup | Link providers per matcher; after hover delay (default 500 ms) shows streaming card per source; x, Ctrl/Cmd or click snoozes token 30 s | Keep (popover, D-085). One shared popover hangs beside the pointer without taking the keyboard, drawn as the old card (header with × and type badge, a tagged section per source, `{}` raw-JSON toggle on the integration sources); each source's section reads "Looking up…" until it answers; answers are cached 300 s; an answer for an earlier token is dropped; × , Escape, Ctrl or ⌘, a click or a key snooze the token for 30 s | M2-done (T4) | `lib/enrichPopup.ts:1` |
| Hover enrichment: AI Digest button | Optional button swaps source sections for an LM summary; setting off by default | Change (assistant, sanitizer) | M3 | `lib/enrichPopup.ts:5` |
| Hover tooltips on highlight matches | Mouse over a highlighted span shows its rule tooltip; Ctrl/Cmd closes | Keep | M2-done (T3) | `components/Terminal.tsx:3256` |
| Highlighting (keyword rules) | HighlightEngine decorates visible lines from presets | Keep (applied at render time to the visible rows, so scrollback and matches split across reads are covered; the old engine injected SGR codes into future output only; 64 matches per line) | M2-done (T3) | `components/Terminal.tsx:678` |
| AI highlights toggle | Live AI scan of output for errors and anomalies (status bar button) | Drop (assistant never reads output unprompted) | Dropped | `components/StatusBar.tsx:897` |
| Zoom in/out/reset (Cmd/Ctrl+= , -, 0) | View step applied on top of font size, clamped 9 to 24 px; saved as view.zoomStep | Keep | M1.5-done | `commands/zoom.ts:1` |
| Ctrl/Cmd+wheel font size | Per-terminal font size 8 to 32, one px per notch, refits | Keep (M1.5-T3, with the zoom commands) | M1.5-done | `components/Terminal.tsx:2666` |
| Redraw Terminal (View menu) | Rebuilds GPU glyph atlas and repaints; fixes garbled screen | Keep (owner packet: View > Redraw Terminal; it repaints the whole terminal) | M1.5-done | `App.tsx:6302` |
| Clear scrollback / Reset terminal | Not present in old app (only via typing clear or reset) | Keep (add) | M1.5-done | `components/Terminal.tsx:2415` |
| Find (Cmd/Ctrl+F) | Opens FindBar over the terminal; xterm search addon | Keep | M1-done | `components/Terminal.tsx:2618` |
| FindBar: search field, match count | Placeholder Find in terminal...; shows current of total | Keep | M1-done | `components/FindBar.tsx:76` |
| FindBar: Previous (Shift+Enter) / Next (Enter) | Step through matches | Keep | M1-done | `components/FindBar.tsx:90` |
| FindBar: Match case / Use regular expression | Two checkboxes | Keep | M1-done | `components/FindBar.tsx:113` |
| FindBar: Close (Escape) | Closes bar | Keep | M1-done | `components/FindBar.tsx:131` |
| Scrollback size | Per session scrollbackLines, default 1000 | Keep | M1-done | `components/Terminal.tsx:231` |
| Scroll to top/bottom, page keys | No custom handling; xterm defaults (Shift+PageUp/PageDown, wheel) | Keep (add scroll-to-top and bottom shortcuts) | M1.5-done | `components/Terminal.tsx:2415` |
| Line numbers gutter | Setting terminal.lineNumbers; gutter beside terminal | Drop | Dropped | `components/Terminal.tsx:3118` |
| Cursor | Blinking block, fixed; no setting in terminal | Keep (cursor style and blink are settings keys read live since M1.5-T3; their UI is M1.5-T7) | M1.5-done (T3 keys, T7 settings) | `components/Terminal.tsx:2420` |
| Bell | No bell handling | Change (owner: none or visual flash, default visual; a system beep needs a platform call GPUI lacks, so it is v2, `docs/05` section 5) | M1.5-done (T3 key, T7 settings) | `components/Terminal.tsx:2415` |
| OSC 52 clipboard write | Handler decodes base64 and copies; ignores read requests | Keep (opt-in per session) | M2-done (T1: "Allow programs to copy to the clipboard (OSC 52)" on the session Terminal page writes `osc52_policy`) | `components/Terminal.tsx:2447` |
| Mouse reporting to apps | Mouse tracking modes forwarded by xterm | Keep | M1-done | `components/Terminal.tsx:2658` |
| Force Touch (macOS force click) | Popover with Search the Web, Copy and custom actions | Drop (macOS only gesture; platform code) | Dropped | `components/Terminal.tsx:2700` |
| Mapped keys | Per-profile chord sends a stored command plus Enter; secret ones revealed from vault | Keep | M2-done (T13) | `components/Terminal.tsx:2486` |
| Multi-send toggle (Cmd/Ctrl+Shift+M) | Per tab flag; keystrokes in one enabled terminal are broadcast to the other enabled ones; link icon on tab | Keep (confirmation modal lists targets) | M2-done (T12) | `hooks/useMultiSend.tsx:36` — Eligibility is the window backend's `BULK` capability (one backend per window); the confirm modal lists targets and the excluded tabs with the reason (not connected, playback, file browser). A tab keeps its flag while closed, failed or reconnecting and receives input only while connected. |
| Broadcast Command dialog | Send one command to chosen sessions | Keep | M2-done (T12) | `components/BroadcastCommandDialog.tsx:88` — Opens its own SSH connection per target (at most 10 at once); host keys are trusted-only (an unknown or changed key is an error for that target, never prompted or stored); Telnet, serial, console and local are excluded with a reason; output is capped at 1 MiB per target; Enforce-mode Guard holds any interface-shutdown line statically, as there are no session facts to prove the way in stands. |
| Capture syntax: >> docs/path and command then redirect to docs/path | Typed redirect saves output to a document; indicator with byte count, Ctrl+D complete, Esc cancel | Drop (documents dropped) | Dropped | `components/Terminal.tsx:2072` |
| Inline AI suggestion | Ghost text from AI while typing; Tab accepts, Esc dismisses | Change (assistant proposes into input on request only) | M3 | `components/Terminal.tsx:3496` |
| Next-step suggestions after command | Chips of suggested follow-up commands | Drop (autonomous suggestion) | Dropped | `components/Terminal.tsx:4112` |
| Command-safety warning dialog | Modal on dangerous line before Enter; Proceed, Cancel (Ctrl-U wipe), Use alternative; indicator while typing | Keep (modal; as built the badge row shows a warning icon while the line matches, Cancel is focused and wipes the line, an alternative is typed without Return) | M2-done (T2) | `components/Terminal.tsx:3741` |
| Session Guard hold dialog | Modal when Guard holds a command; Proceed or Cancel sent back | Change (hold modal, deterministic predicate; as built the line stays on the device and Cancel wipes it with Ctrl-U, and an unanswered hold cancels after 60 s) | M2-done (T2) | `components/Terminal.tsx:3774` |
| Reconnect overlay | Over terminal when dropped; countdown, attempt count | Keep | M2-done (T12) | `components/ReconnectOverlay.tsx:50` — Reconnect triggers on transport loss only (reset, timeout, keepalive misses), never a clean shell exit; a failure that needs the user (host key, vault, sign-in) stops the cycle. The old app had a max-attempts option; we retry without limit, as the packet says. |
| Reconnect overlay: Reconnect Now / Connect | Immediate reconnect (Connect on restored tab) | Keep | M1-done | `components/ReconnectOverlay.tsx:78` |
| Reconnect overlay: Cancel | Stops the countdown | Keep | M2-done (T12) | `components/ReconnectOverlay.tsx:83` |
| Reconnect overlay: Don't auto-reconnect this session | Turns auto-reconnect off for the session | Keep | M2-done (T12) | `components/ReconnectOverlay.tsx:97` |
| Terminal badges | LOG, REC, via (controller), console (terminal server), via (jump host) pills over the terminal | Keep | M2-done (T6: the row and its pills; T8: the REC pill) | `components/Terminal.tsx:3949` |
| Snippets (status bar menu) | Inserts saved snippet text into active terminal | Keep (owner: simple) | M1.5-done | `components/SnippetsMenu.tsx:91` |
| Quick Prompts (status bar menu) | Sends saved prompt to AI | Change (assistant popover quick prompts) | M3 | `components/QuickPromptsMenu.tsx:72` |
| Quick Calls (status bar menu) | Runs saved API quick actions | Drop (API client dropped) | Dropped | `components/QuickCallsMenu.tsx:69` |
| Clipboard history (Cmd/Ctrl+Shift+H) | Palette of copied text; Enter pastes into terminal | Keep | M1-done | `App.tsx:6253` |
| Paste with preview command | Shows OS clipboard next to preset result | Keep | M1-done | `App.tsx:6259` |

### 16.5 Tab strip and tab context menu

Tab strip is a div row in `App.tsx` (no TabStrip component). Overflow is a hidden horizontal scrollbar (`overflow-x: auto`); there is no overflow menu. No rename, no tab-colour menu (tab colour comes from the session colour via `--tab-color`), no pinning, no double-click or middle-click handler on tabs.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Tab: click | Activates; Shift+click range-selects, Cmd/Ctrl+click toggles multi-selection | Change (activate only) | M1-done | `App.tsx:7631` |
| Tab: Enter/Space | Keyboard activate | Keep | M1-done | `App.tsx:7642` |
| Tab icon and status dot | Icon by kind (terminal, console, topology, settings, others); status dot by connection state | Keep | M1-done | `App.tsx:7648` |
| Tab: multi-send indicator | Link icon when multi-send enabled | Keep | M2-done (T12) | `App.tsx:7702` |
| Tab: share indicator and viewer count | Click manages sharing; badge shows viewers | Change (controller brokered) | M5 | `App.tsx:7710` |
| Tab: close button (x) | Always shown, tooltip with Close Tab chord | Keep (hover close) | M1-done | `App.tsx:7734` |
| Tab: middle-click close | Not present in old app | Keep (add) | M1.5-done | `App.tsx:7630` |
| Tab: double-click | Not present (no rename) | Drop | Dropped | `App.tsx:7630` |
| Tab: drag to reorder | Pointer drag in the bar; before/after drop marker | Keep | M1.5-done | `App.tsx:4372` |
| Tab: move with the keyboard | Not present in old app (drag only) | Keep (add: **Move Tab Left** and **Right** in the Window menu and the palette; `⇧⌘←` and `⇧⌘→` in the terminal on macOS, as iTerm2, `Ctrl+Shift+PgUp` and `PgDn` elsewhere, as GNOME Terminal; M1.5-T8) | M1.5-done | `App.tsx:4372` |
| Tab: drag to window edge to split | Drag into 60 px edge zone of terminal area splits with active tab; left/top puts dragged first | Keep | M1.5-done | `App.tsx:4510` |
| Tab: drag out to new window | Not present; only context menu Pop Out | Change (stays the menu action Move Tab to New Window: GPUI cannot drag out of the window, `docs/02` §7) | M1-done | `App.tsx:4372` |
| New tab button (+) | Opens new local terminal; no menu | Change (menu with local shell and Quick Connect) | M1-done | `App.tsx:7747` |
| Tab context menu: Reconnect | Reconnects the terminal | Keep | M1-done | `components/TabContextMenu.tsx:246` |
| Tab context menu: Duplicate Tab | Opens another tab to same session | Keep | M1.5-done | `components/TabContextMenu.tsx:247` |
| Tab context menu: Pop Out Terminal | Terminal tabs; not for enterprise local shells | Keep | M1-done | `components/TabContextMenu.tsx:249` |
| Tab context menu: Group Selected Tabs (n) (Cmd/Ctrl+G) | Only with 2 or more selected tabs; makes a tab group | Drop (groups fold into folders) | Dropped | `components/TabContextMenu.tsx:252` |
| Tab context menu: Split Right | Splits with active terminal tab or a new local shell, horizontal | Keep | M1.5-done | `components/TabContextMenu.tsx:256` |
| Tab context menu: Split Down | Same, vertical | Keep | M1.5-done | `components/TabContextMenu.tsx:257` |
| Tab context menu: Session Settings | Only for saved sessions; opens settings dialog | Change (Edit session modal; **Edit Session…** after Duplicate Tab, only on a saved session's tab, M1.5-T8) | M1.5-done | `components/TabContextMenu.tsx:259` |
| Tab context menu: Open Console | Saved session, not already console; opens out-of-band console | Keep | M2-done (T6) | `components/TabContextMenu.tsx:260` |
| Tab context menu: Device Details | Opens device details tab | Change (Session details popover) | M1-done | `components/TabContextMenu.tsx:261` |
| Tab context menu: Share Session | Enterprise saved sessions only | Change (cap terminal.share) | M5 | `components/TabContextMenu.tsx:262` |
| Tab context menu: Open / Close File Browser | Saved sessions with SFTP; toggles SFTP for session | Keep | M2-done (T10) | `components/TabContextMenu.tsx:264` |
| Tab context menu: Deploy Remote Agent | SSH linux/auto flavour only | Drop (remote agent dropped) | Dropped | `components/TabContextMenu.tsx:266` |
| Tab context menu: Enable / Disable Multi-Send | After divider; check icon when on | Keep | M2-done (T12) | `components/TabContextMenu.tsx:270` |
| Tab context menu: Select All Tabs | Selects every tab for group or multi-send | Drop (tab groups dropped) | Dropped | `components/TabContextMenu.tsx:271` |
| Tab context menu: Group Tabs... > New Group... | Submenu; prompts for a name | Drop | Dropped | `components/TabContextMenu.tsx:273` |
| Tab context menu: Group Tabs... > Move to (group) / Remove from Group | Lists other groups; remove if in group | Drop | Dropped | `components/TabContextMenu.tsx:240` |
| Tab context menu: Discover Topology | Only when tab is in a group; discovery over group tabs | Change (discovery launch) | M3 | `components/TabContextMenu.tsx:276` |
| Tab context menu: Close Tab | Danger styling | Keep | M1-done | `components/TabContextMenu.tsx:280` |
| Tab context menu: Close Other Tabs | Closes all but this | Keep | M1.5-done | `components/TabContextMenu.tsx:281` |
| Tab context menu: Close Tabs to the Right | Closes tabs after this in strip order | Keep | M1.5-done | `components/TabContextMenu.tsx:283` |
| Tab context menu: Close All Tabs (Cmd/Ctrl+Shift+W) | Closes every tab | Keep | M1.5-done | `components/TabContextMenu.tsx:284` |
| Tab context menu: Reopen Closed Tab (Cmd/Ctrl+Shift+T) | Disabled when ring buffer empty | Keep | M1.5-done | `components/TabContextMenu.tsx:285` |
| Show Next / Previous Tab (Cmd/Ctrl+Shift+] and [) | Cycles tabs with wrap | Keep | M1-done | `App.tsx:6368` |
| Go to Tab 1 to 8, last tab (Cmd/Ctrl+1 to 9) | 9 jumps to last tab | Keep | M1-done | `App.tsx:6533` |
| Tab restore on relaunch | Tabs saved and reopened disconnected | Keep | M1-done | `lib/tabRestore.ts:1` |
| Combined split tab | One tab titled A and B while split active; x exits split; right-click opens split menu | Change (panes menu) | M1-done | `App.tsx:7527` |

### 16.6 Split panes and popout windows

Split view is fluid state in `App.tsx` (up to 4 terminal tabs, 4 layouts); a pane header with title, layout toggle and remove button shows above each pane.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Layouts: horizontal, vertical, 2 top 1 bottom, 1 top 2 bottom | Four layouts; 4 tabs make a 2x2 grid | Keep | M1-done | `App.tsx:1157` |
| Split pane header: layout toggle | First pane only; cycles layouts by tab count (2: toggle H/V; 3: cycle all four) | Keep (Panes menu) | M1-done | `App.tsx:7878` |
| Split pane header: Remove from split view (x) | Returns tab to the strip | Keep (Close pane) | M1-done | `App.tsx:7906` |
| Split pane: drag header to reorder | Drop on another pane swaps order; drop outside area removes from split | Keep | M1.5-done | `App.tsx:4286` |
| Split pane resize handles | Drag between panes; min 15 percent; sizes remembered per layout and count | Keep | M1-done | `App.tsx:4145` |
| Split pane header right-click: Move Up / Move Down | Reorders pane (when not first or last) | Keep | M1.5-done | `App.tsx:7293` |
| Split pane menu: Remove from Split | Takes pane out of split | Keep | M1.5-done | `App.tsx:7296` |
| Split pane menu: Close Tab | Closes the pane's tab | Keep (Close Pane: a pane is a tab) | M1.5-done | `App.tsx:7297` |
| Split pane menu: Add Tab to Split > (tab) | Submenu of other terminal tabs; only below 4 panes | Keep | M1.5-done | `App.tsx:7303` |
| Split pane menu: Save as Layout | Standalone only; saves window layout | Keep (saved layouts stay) | M2-done (T14): Save Layout… in the Split menu, the Window menu and the palette. | `App.tsx:7315` |
| Split pane menu: Create Group from Split | Makes tab group of split tabs | Drop (groups dropped) | Dropped | `App.tsx:7317` |
| Split pane menu: Create Group & Discover Topology | Standalone only | Change (discovery launch) | M3 | `App.tsx:7319` |
| Split pane menu: Enable / Disable Multi-Send on All | Toggles multi-send for all panes | Keep | M2-done (T12) | `App.tsx:7324` |
| Split pane menu: Exit Split View | Danger; back to tabs | Keep | M1.5-done | `App.tsx:7329` |
| Split pane menu: Close All & Exit | Danger; closes every split tab | Keep | M1.5-done | `App.tsx:7330` |
| Drag tab to edge: add to existing split | Up to 4; third pane picks asymmetric layout by edge | Keep | M1.5-done | `App.tsx:4380` |
| Popout window (PopoutTerminal) | Separate window with its own Terminal for the session; title is session name; toasts container | Keep (native multi-window) | M1-done | `components/PopoutTerminal.tsx:60` |
| Popout title bar: status dot | Colour by connection state | Keep | M1-done | `components/PopoutTerminal.tsx:61` |
| Popout title bar: Pop back into main window | Emits pop-back-in snapshot, tab re-created in main window, popout closes | Keep | M1-done | `components/PopoutTerminal.tsx:63` |
| Popout: reopened on relaunch | Tracked popouts reopen disconnected until user connects | Keep | M1-done | `App.tsx:1011` |
| EdgeDock | Floating vertical dock on right window edge for panel tabs (AI panel tab, Team Knowledge); drag to move, position saved | Drop (no docked panels, D-085) | Dropped | `components/EdgeDock.tsx:30` |

### 16.7 Status bar

Bottom bar `StatusBar.tsx` (left, empty centre, right). Whole bar: right-click shows one item, Customize Status Bar (opens settings). Theme and element toggles live in `StatusBarSettings.tsx`. New design: status line (state, backend tag, sanitizer, hint) per `docs/06-ui.md`; macOS gets a status capsule.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Right-click bar: Customize Status Bar | Opens status bar settings | Change (settings window) | M2-done (T14) | `components/StatusBar.tsx:468` |
| Remote agent indicator (host) | VS Code style badge when connected to remote agent | Drop | Dropped | `components/StatusBar.tsx:498` |
| Controller button (instance name, dot) | Enterprise: click toggles controller info popover | Keep (popover) | M5 | `components/StatusBar.tsx:508` |
| Controller popover: User, auth provider, email | Shows signed-in user | Keep | M5 | `components/StatusBar.tsx:527` |
| Controller popover: Organization / Switch organization select | Platform admins switch org | Keep (cap) | M5 | `components/StatusBar.tsx:543` |
| Controller popover: Roles, Permissions (expandable), Controller URL and state, License tier, Features | Read-only facts | Keep | M5 | `components/StatusBar.tsx:569` |
| Certificate status | Enterprise: Cert time remaining or expired, tooltip with expiry | Change (SSH certificate in vault) | M5 | `components/StatusBar.tsx:632` |
| Connection count | Standalone: dot plus N connected or No connections; button does nothing | Change (status line state) | M1-done | `components/StatusBar.tsx:648` |
| MCP N/M button and popover | Lists MCP servers with transport, tools, Connect, MCP Settings | Drop (MCP client is v2) | Dropped | `components/StatusBar.tsx:658` |
| Active session (name as profile) | Shows active tab session | Keep (status line) | M1-done | `components/StatusBar.tsx:702` |
| Session tunnel dots (fwd) | Dots per session forward with status tooltip | Keep | M2-done (T9) | `components/StatusBar.tsx:710` |
| SFTP button (count) | Terminal focused and SFTP allowed; toggles file browser | Keep | M2-done (T10): "SFTP (N)" while an SSH or Files tab is selected; switches between the two | `components/StatusBar.tsx:726` |
| Troubleshoot button (Cmd/Ctrl+Shift+K) | Starts troubleshooting session (recording of commands and AI) | Change (recordings, session logs) | M2-done (T8, T11): no troubleshooting dialog (dropped above); the REC and LOG pills and the status capsule show recording and logging | `components/StatusBar.tsx:741` |
| Troubleshooting indicator and popover | Active session: Recording Session, duration, commands, AI messages, terminals; Attach Topology; End and Generate Report | Drop (report generation and AI session capture) | Dropped | `components/TroubleshootingIndicator.tsx:98` |
| Quick Look: Notes, Templates, Outputs (Cmd/Ctrl+Shift+E, L, U) | Three icon buttons for docs categories | Drop (documents dropped) | Dropped | `components/StatusBar.tsx:772` |
| Tunnels button (count or failed badge) | Standalone; opens tunnel popover | Keep | M2-done (T9) | `components/StatusBar.tsx:801` |
| Tunnel popover: search | Filters tunnels | Keep | M2-done (T9) | `components/TunnelPopover.tsx:156` |
| Tunnel popover: Tunnels / Session Tunnels lists | Rows with dot, spec via host, uptime, retry count | Keep | M2-done (T9) | `components/TunnelPopover.tsx:127` |
| Tunnel popover: row switch | Start or stop persistent tunnel | Keep | M2-done (T9) | `components/TunnelPopover.tsx:144` |
| Tunnel popover: row right-click Pause / Reconnect / Copy local address / Edit | Pause when connected; Reconnect when failed or disconnected; Edit opens tunnel settings | Keep | M2-done (T9) | `components/TunnelPopover.tsx:115` |
| Tunnel popover: Manage Tunnels... | Opens tunnel settings | Keep | M2-done (T9) | `components/TunnelPopover.tsx:196` |
| Snippets button and menu | Search, pick to insert, Manage | Keep | M1.5-done | `components/StatusBar.tsx:825` |
| Prompts button and menu | Search, pick, Manage Prompts... | Change (assistant quick prompts) | M3 | `components/StatusBar.tsx:849` |
| Calls button and menu | Search, pick, Manage Quick Calls... | Drop | Dropped | `components/StatusBar.tsx:873` |
| AI Highlights toggle | Live output scanning | Drop | Dropped | `components/StatusBar.tsx:897` |
| Agent runs N | Shown while agents run; opens run tab | Drop (agents dropped) | Dropped | `components/StatusBar.tsx:910` |
| Scratch button (Cmd/Ctrl+Shift+J) | Opens scratchpad; dot when minimised | Drop | Dropped | `components/StatusBar.tsx:920` |
| Command palette button (Cmd/Ctrl+Shift+P) | Opens palette; optional shortcut hint | Keep | M1.5-done | `components/StatusBar.tsx:931` |
| Settings button | Opens settings tab | Keep (settings window) | M2-done (T14) | `components/StatusBar.tsx:941` |
| Status Bar Settings: Show Status Bar | Hide or show the bar | Change | M2-done (T14) | `components/StatusBarSettings.tsx:102` |
| Status Bar Settings: Theme (presets, custom colours) | Theme buttons plus background and text colour pickers for custom | Change (skin decides) | Dropped | `components/StatusBarSettings.tsx:113` |
| Status Bar Settings: Show Keyboard Shortcuts, Compact Mode | Style toggles | Drop | Dropped | `components/StatusBarSettings.tsx:31` |
| Status Bar Settings: item toggles (10) | Connection Status, Active Session, Quick Look, Snippets, Quick Prompts, AI Button, Command Palette, Scratchpad, Settings, Quick Calls | Drop (fixed status line) | Dropped | `components/StatusBarSettings.tsx:19` |
| Status Bar Settings: Reset to Defaults | Restores defaults | Drop | Dropped | `components/StatusBarSettings.tsx:99` |
| Network status banner | Offline: persistent banner; online again: Connection restored for 3 s | Keep (status line note, no controller means skip) | M5 | `components/NetworkStatusBanner.tsx:14` |
| Update toast (UpdateChecker) | 3 s after start checks for update; banner with version, Install Now (progress bar), Later; error text | Keep | M4 | `components/UpdateChecker.tsx:55` |
| Toast container | Stack max 5; success/info/warning 3 s, error persistent; click dismisses; up to 3 action buttons; x button | Change (status line plus modals; actions as popover) | M1-done | `components/Toast.tsx:48` |

### 16.8 Top bar and window header

Old window chrome: `TopBar` (command center, clipboard button, drag regions), Win/Linux `MenuBar` in its left slot, native menu on macOS, Tauri decorations per platform. New design: per-skin title bar and header (docs/06-ui.md section 5 skins).

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Top bar drag region | Left, centre, right all `data-tauri-drag-region`; double-click maximises natively | Keep (window-move area) | M1-done | `components/TopBar.tsx:27` |
| Traffic-light gap (macOS) | Left area reserved for overlaid traffic lights | Keep | M1-done | `components/TopBar.tsx:28` |
| Menu bar slot (Windows, Linux) | HTML MenuBar: File, Edit, View, Session, Tools, MOP, AI, Window, Help | Change (native menus per skin, documented elsewhere) | M1-done | `components/TopBar.tsx:29` |
| Command center button (Search everything) | Wide button; opens command palette (chord tooltip) | Keep | M1.5-done | `components/TopBar.tsx:35` |
| Clipboard history button | Icon button on the right; opens clipboard history | Keep | M1-done | `components/TopBar.tsx:50` |
| Caption buttons (Windows) | Min, Max, Close drawn in the bar | Keep | M1-done | `App.tsx:772` |
| Browser build: no top bar | Hidden when not in desktop window | Drop | Dropped | `App.tsx:7353` |
| Global context menu fallback | Right-click on text outside terminal: Cut, Copy, Paste, Select All as applicable; native menu suppressed | Keep | M1.5-done | `App.tsx:6686` |
| ModalFrame: centred overlay, backdrop | Portaled; click outside or Esc dismiss; page made inert, Tab wraps | Keep (modals, D-085) | M1-done | `components/ModalFrame.tsx:1` |
| ModalFrame: drag by header | Header or data-drag-handle moves dialog, clamped to window | Drop (modals stay centred) | Dropped | `components/ModalFrame.tsx:270` |
| ModalFrame: resize from edges and corners | Eight handles, size remembered per id | Drop | Dropped | `components/ModalFrame.tsx:314` |
| ModalFrame: double-click header | Restores default size and position | Drop | Dropped | `components/ModalFrame.tsx:275` |
| About NetStacks modal | Title, close x (autofocus), NetStacks version (Tauri), copyright, Built with list, Open Source Licenses (collapsible per library) | Keep | M4 | `components/AboutModal.tsx:50` |
| Welcome screen | No tabs: logo and hint Press (new terminal chord) to open a terminal | Keep | M1-done | `App.tsx:7766` |

#### Dropped, excluded from this group

| Item | Old behaviour | Source |
|---|---|---|
| Save Output to Docs and capture syntax | Terminal buffer or redirect saved to a document | `components/Terminal.tsx:3858` |
| Tab groups (new, move, remove, group selected, select all) | Named groups of tabs with discovery | `components/TabContextMenu.tsx:235` |
| Deploy Remote Agent | Installs agent on SSH host | `components/TabContextMenu.tsx:266` |
| Remote agent indicator, MCP status, Agent runs | Status bar items for dropped areas | `components/StatusBar.tsx:498` |
| Quick Look Notes, Templates, Outputs | Documents shortcuts | `components/StatusBar.tsx:772` |
| Quick Calls menu | API client quick actions | `components/QuickCallsMenu.tsx:69` |
| Scratchpad button | Quick notes | `components/StatusBar.tsx:920` |
| Troubleshooting report | Session capture with AI report | `components/TroubleshootingIndicator.tsx:98` |
| EdgeDock | Right-edge floating panel-tab dock (AI, Team Knowledge) | `components/EdgeDock.tsx:30` |
| AI Highlights, next-step suggestions | Autonomous AI scanning and suggestions | `components/StatusBar.tsx:897` |
| Force Touch popover | macOS force-click actions | `components/Terminal.tsx:2700` |
| Line numbers gutter | Optional gutter | `components/Terminal.tsx:3118` |
| Pasted-image upload | Image saved to /tmp and path typed | `components/Terminal.tsx:1128` |
| Redraw Terminal | Rebuilds GPU glyph cache | `App.tsx:6302` |
| Status bar theme and item toggles | Per-item show/hide, custom colours | `components/StatusBarSettings.tsx:19` |
| ModalFrame move and resize | Draggable, resizable dialogs | `components/ModalFrame.tsx:270` |
| Browser build chrome | Hidden title bar and menu | `App.tsx:7353` |


### 16.9 Sidebar and session tree

Surfaces: sidebar rail and section switcher, header buttons, session tree, right-click menus, DnD, import/export, Quick Connect, Session settings, Credential profile editor, Groups sub-tab.

#### 16.9.1 Rail, sections and panel settings

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Sidebar section capsule (macOS) | Full-width icon capsule switching Sessions, Topology, Documents, Changes, Agents, plugins, SFTP (only while an SFTP connection is open), Workspaces. Arrow keys step the selection. | Change | M1-done | `components/SidebarSections.tsx:38` |
| Activity bar (Windows/Linux) | Vertical icon bar with the same views plus a Settings button at the bottom; toggle buttons with pressed state. | Change | M1-done | `App.tsx:7358` |
| Panel tab rail (sidebar hidden) | SecureCRT-style vertical text tabs on the left edge while the macOS sidebar is hidden; click re-opens that panel. | Drop | Dropped | `components/PanelTabRail.tsx:12` |
| Right-edge dock tabs | Draggable floating dock of panel tabs on the right edge (AI, Team Knowledge). | Drop | Dropped | `components/EdgeDock.tsx:34` |
| Sidebar title (header) | Text title (Sessions or Devices in enterprise) plus a slot where the active panel portals its header buttons. | Change | M1-done | `App.tsx:1656` |
| Pin / unpin sidebar button | Header button; pinned keeps the sidebar open, unpinned auto-hides when focus leaves. Persisted. | Drop | Dropped | `App.tsx:7261` |
| Panel setting: Left Sidebar Pinned | Switch for the pin state. | Drop | Dropped | `components/PanelSettings.tsx:46` |
| Panel setting: AI Panel Pinned | Switch; AI panel auto-hide. AI is a popover in the new app. | Drop | Dropped | `components/PanelSettings.tsx:56` |
| Panel setting: Sidebar Overlay | Switch; sidebar floats over the terminal instead of pushing it. | Drop | Dropped | `components/PanelSettings.tsx:66` |
| Panel setting: Hot Edges | Switch; mouse at the window edge (150 ms delay) reveals the hidden sidebar. | Drop | Dropped | `components/PanelSettings.tsx:76` |
| Panel settings: Reset to Defaults | Button restoring the four panel switches. | Drop | Dropped | `components/PanelSettings.tsx:42` |
| Sidebar resize handle | Drag handle on the sidebar's right edge sets its width (persisted). | Change | M1.5-done | `App.tsx:7551` |
| Sidebar toggle (collapse) | Keyboard and menu toggle of the sidebar; auto-collapse is new-app behaviour below 900 px. | Keep | M1-done | `App.tsx:7399` |
| Sessions / Groups sub-tabs | Segmented control at the top of the Sessions panel; choice persisted. Dropped (owner, 2026-11-30): there is no tab-groups concept, so the sidebar has one tree. | Drop | Dropped | `components/SessionPanel.tsx:1640` |

#### 16.9.2 Sessions panel header buttons and filters

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| New Session (+) button | Primary icon button; opens the Session settings dialog in create mode. | Keep | M1-done | `components/SessionPanel.tsx:1659` |
| New Folder button | Creates "New Folder" at root and starts inline rename. | Keep | M1-done | `components/SessionPanel.tsx:1666` |
| Local Shell button | Opens a local shell tab. | Keep | M2-done (T14): the New Tab action, labelled "New Tab", in the sessions heading. | `components/SessionPanel.tsx:1673` |
| Refresh button | Reloads sessions, folders, history; disabled while loading. | Keep | M1.5-done | `components/SessionPanel.tsx:1680` |
| Sort toggle button | Toggles folders-first vs sessions-first at each level; persisted; shows active state when reversed. | Keep | M1.5-done | `components/SessionPanel.tsx:1688` |
| Export CSV button | Downloads all sessions as netstacks-sessions.csv (name, host, port, folder, profile, console fields). | Keep | M2-done (T15): File menu, Export Sessions as CSV…; the CSV adds `protocol` and the folder as a path `A/B`. | `components/SessionPanel.tsx:1696` |
| Import CSV/JSON button | File picker (.json, .csv); shows counts and warnings in a toast. | Keep | M2-done (T15): File menu and the sidebar menus, Import Sessions…; ends with a results modal (counts and warnings), not a toast. | `components/SessionPanel.tsx:1703` |
| Download Example CSV Template button | Saves netstacks-example.csv showing the column set. | Keep | M2-done (T15): File menu, Download Example CSV Template…. | `components/SessionPanel.tsx:1710` |
| Search field (Search sessions...) | Filters by name or host substring, case-insensitive; auto-expands matching folders; hides Favorites and Recent while active; clear (x) button. | Keep | M1.5-done | `components/SessionPanel.tsx:1720` |
| Search result footer | Shows "N sessions found" or "No sessions match ...". | Keep | M1.5-done | `components/SessionPanel.tsx:1912` |
| Empty state | "No sessions configured. Click + to add one." | Keep | M1-done | `components/SessionPanel.tsx:1919` |
| Loading and error state | "Loading sessions..." and an error line with Retry. | Keep | M1-done | `components/SessionPanel.tsx:1729` |
| Favorites section header | Collapsible section (persisted) with star, count; hidden during search. | Keep | M1.5-done | `components/SessionPanel.tsx:1751` |
| Recent section header | Collapsible section (persisted), last 5 connections with count; hidden during search. | Keep | M1.5-done | `components/SessionPanel.tsx:1811` |

#### 16.9.3 Tree rows: gestures, hover buttons, keyboard

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Session row: click | Selects only this session (clears folder selection). | Keep | M1-done | `components/SessionPanel.tsx:1366` |
| Session row: Cmd/Ctrl+click | Toggles this session in the multi-selection. | Keep | M1.5-done | `components/SessionPanel.tsx:1259` |
| Session row: Shift+click | Range-selects from the last clicked session in display order. | Keep | M1.5-done | `components/SessionPanel.tsx:1259` |
| Session row: double-click | Connects (reuses a disconnected tab for the session if one exists). | Keep | M1-done | `components/SessionPanel.tsx:1367` |
| Session row: hover reveals host:port | Second line with host:port expands on hover; tooltip shows host:port. | Keep | M1.5-done | `components/SessionPanel.tsx:1395` |
| Session row: Connect button (hover) | Small text button on the row; connects without changing selection. | Keep | M1.5-done | `components/SessionPanel.tsx:1385` |
| Session row: favorite star (hover) | Toggles favorite; persisted in localStorage, synced across windows. | Keep | M1.5-done | `components/SessionPanel.tsx:1372` |
| Session row: console icon | Shown when console host/port is configured; tooltip host:port. | Keep | M2-done (T6) | `components/SessionPanel.tsx:1380` |
| Folder row: click | Selects folder only (Cmd/Ctrl toggles, Shift range). Does not expand. | Keep | M1.5-done | `components/SessionPanel.tsx:1434` |
| Folder row: double-click | Toggles expand/collapse. | Keep | M1-done | `components/SessionPanel.tsx:1448` |
| Folder row: chevron or icon click | Toggles expand/collapse. | Keep | M1-done | `components/SessionPanel.tsx:1453` |
| Folder row: child count | Shows sessions plus subfolders (or matching sessions during search). | Keep | M1.5-done | `components/SessionPanel.tsx:1491` |
| Folder rename (inline) | Input with select-all; Enter or blur saves, Esc cancels; opened by New Folder, New Subfolder, Rename. | Keep | M1.5-done | `components/SessionPanel.tsx:1472` |
| Recent row: click | Connects the matching saved session; does nothing if the session was deleted. | Keep | M1.5-done | `components/SessionPanel.tsx:1824` |
| Recent row: x button | Removes the history entry (optimistic). | Keep | M1.5-done | `components/SessionPanel.tsx:1844` |
| Recent row: label | Session name or user@host, relative time ("2h ago"), tooltip user@host:port. | Keep | M1.5-done | `components/SessionPanel.tsx:1836` |
| Favorite row (in Favorites section) | Same as session row without DnD or selection; double-click connects; context menu works. | Keep | M1.5-done | `components/SessionPanel.tsx:1766` |
| Nested indentation and virtualization | 16 px per depth; virtualized list for large trees. | Keep | M1-done | `components/SessionPanel.tsx:1285` |
| Keyboard: Shift+Enter | Connects all selected sessions (command "Connect Selected Sessions"). | Change | M1.5-done | `hooks/useKeyboard.ts:100` |
| Keyboard: arrows, Enter, type-ahead in tree | None in the old tree (mouse only). The new tree already has arrows and Enter. | Change | M1-done | `components/SessionPanel.tsx:1360` |
| Keyboard: F2 rename, Delete | None in the old tree. | Change | M1.5-done | `components/SessionPanel.tsx:1360` |
| Selection cleared after Connect All | Selection resets once bulk connect finishes. | Keep | M1.5-done | `components/SessionPanel.tsx:1538` |

#### 16.9.4 Right-click menus

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Session menu: Connect All (N) | Only when more than one session is selected; opens a tab per session; disabled while running. | Keep | M1.5-done | `components/SessionPanel.tsx:1583` |
| Session menu: Broadcast Command... | Only with multi-selection; opens the broadcast dialog for the selected sessions. | Keep | M2-done (T12) | `components/SessionPanel.tsx:1584` |
| Session menu: Delete Selected (N) | Only with multi-selection; confirms, deletes, then removes folders it emptied. | Keep | M1.5-done | `components/SessionPanel.tsx:1585` |
| Session menu: Connect | Connects, reusing a disconnected tab for the session. | Keep | M1-done | `components/SessionPanel.tsx:1590` |
| Session menu: Connect in New Tab | Always opens a fresh tab. | Keep | M1.5-done | `components/SessionPanel.tsx:1591` |
| Session menu: Open Console / Open Console... | Opens the OOB console tab; if none configured, opens Settings on the Console tab with Save and Open Console. | Keep | M2-done (T6) | `components/SessionPanel.tsx:1594` |
| Session menu: Disconnect | Only while the session has a connected tab; closes those tabs. | Keep | M1.5-done | `components/SessionPanel.tsx:1597` |
| Session menu: Add to / Remove from Favorites | Toggles favorite. | Keep | M1.5-done | `components/SessionPanel.tsx:1601` |
| Session menu: Open Remote Window | Only for SSH Linux/auto-flavour sessions; deploys the remote agent and opens a window. | Drop | Dropped | `components/SessionPanel.tsx:1606` |
| Session menu: Settings... | Opens Session settings for the session (new app: Edit session). | Keep | M1-done | `components/SessionPanel.tsx:1611` |
| Session menu: Duplicate Session | Creates "<name> (Copy)" with all fields; forwards get fresh ids. | Keep | M1.5-done | `components/SessionPanel.tsx:1612` |
| Session menu: Export Session... | Downloads the session as JSON. | Keep | M2-done (T15): Export Session…, JSON or CSV by the chosen file name. | `components/SessionPanel.tsx:1614` |
| Session menu: Delete Session | Checks jump-host dependents, confirms (lists dependents), deletes. | Keep | M1-done | `components/SessionPanel.tsx:1616` |
| Folder menu: New Session in Folder | Opens Session settings with the folder preselected. | Keep | M1.5-done | `components/SessionPanel.tsx:1622` |
| Folder menu: New Subfolder | Creates a child folder, expands parent, starts inline rename. | Keep | M1.5-done | `components/SessionPanel.tsx:1623` |
| Folder menu: Rename Folder | Starts inline rename. | Keep | M1.5-done | `components/SessionPanel.tsx:1625` |
| Folder menu: Expand All Folders | Expands every folder. | Keep | M1.5-done | `components/SessionPanel.tsx:1627` |
| Folder menu: Collapse All Folders | Collapses every folder. | Keep | M1.5-done | `components/SessionPanel.tsx:1628` |
| Folder menu: Export Folder... | Downloads the folder subtree (sessions and subfolders) as JSON. | Keep | M2-done (T15): Export Folder…, the subtree. | `components/SessionPanel.tsx:1630` |
| Folder menu: Import Sessions... | File picker for JSON/CSV. | Keep | M2-done (T15): Import Sessions…, into the folder; the empty-area menu imports at the root. | `components/SessionPanel.tsx:1631` |
| Folder menu: Delete Folder | Confirms; sessions inside move to root. | Keep | M1-done | `components/SessionPanel.tsx:1633` |
| Recent item menu | None in the old app (only the x button). | Change | M1.5-done | `components/SessionPanel.tsx:1820` |
| Favorites item menu | Same session menu as a normal row. | Keep | M1.5-done | `components/SessionPanel.tsx:1770` |
| Credential profile item menu (new tree row) | Old app has no profile row in the sidebar; profiles live in Settings, Profiles with Edit, Clone, Delete buttons. | Change | M1.5-done | `components/ProfilesTab.tsx:151` |
| Profile row buttons: Edit / Clone / Delete | Edit opens the editor, Clone opens it prefilled, Delete confirms. Delete is a danger style button. | Keep | M1.5-done | `components/ProfilesTab.tsx:151` |
| Profile list: + New profile | Opens the editor in create mode. First profile is badged "default". | Keep | M1-done | `components/ProfilesTab.tsx:124` |
| Sidebar empty area menu | No custom menu; the generic app menu shows only Select All over the sidebar. New app: New Session, New Folder, Import, Expand/Collapse All. | Change | M1.5-done | `App.tsx:6664` |
| Menu behaviour | A menu closes when another opens (session vs folder); dividers; danger items in red. | Keep | M1.5-done | `components/SessionPanel.tsx:1531` |

#### 16.9.5 Drag and drop

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Drag a session into a folder | Pointer-based drag after 5 px; drop on the middle half of a folder row moves it inside. | Keep | M1.5-done | `components/SessionPanel.tsx:842` |
| Drag to reorder sessions | Drop on the top/bottom half of a session row inserts before/after; sort_order planned, siblings renumbered by 1000. | Keep | M1.5-done | `components/SessionPanel.tsx:1060` |
| Drag a session beside a folder | Top/bottom quarter of a folder header places it among that folder's parent's sessions. | Keep | M1.5-done | `components/SessionPanel.tsx:925` |
| Drag to root | Drop on empty list area moves to root (list highlights). | Keep | M1.5-done | `components/SessionPanel.tsx:966` |
| Drag a folder | Same drop zones; cycle guard blocks self and descendants (drop-invalid style). | Keep | M1.5-done | `components/SessionPanel.tsx:1080` |
| Drag multi-selection | Dragging a selected row moves all selected sessions (or folders) in order. | Keep | M1.5-done | `components/SessionPanel.tsx:1029` |
| Auto-expand on hover | A folder under the drag for 500 ms expands. | Keep | M1.5-done | `components/SessionPanel.tsx:1013` |
| Drag preview | Floating chip with the item name following the pointer. | Keep | M1.5-done | `components/SessionPanel.tsx:1973` |
| Drop insertion lines | Top/bottom line and inside highlight on the target. | Keep | M1.5-done | `components/SessionPanel.tsx:1347` |
| Drag a session onto the terminal area | Not in the old app (only tabs drag onto a group row). | Change | M1.5-done | `components/GroupsPanel.tsx:133` |
| Drag a tab onto a group row | Adds the tab to that saved group (MIME application/x-tab-id). | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:145` |

**How M1.5-T5 built the rows marked `M1.5-done` above** (differences from the old behaviour, each deliberate):

- Favorites, Recent and Credentials collapse behind their headings since M1.5-T8 (a chevron button at the heading's end, shown on hover and while collapsed, as in Finder; Expand All Folders opens them again); the state is the window's, not stored. Sessions does not collapse. Recent shows the last five connections and a typed connection (Quick connect) is a Recent row too. Its row label is the session name or `user@host:port`, and since M1.5-T8 it ends with the relative time ("2h ago"), as Quick connect's list does.
- A click on a folder selects it; its chevron, a double-click and Left and Right open and close it. New Folder and New Subfolder open the New folder form; Rename is inline (F2, or Enter on macOS; Enter commits and Esc cancels; since M1.5-T8 leaving the field commits, as in the old app).
- Sort is one toggle that cycles your order, name and recently used (stored in the `sidebar.sort` setting); the old folders-first toggle is not built. Dragging between rows applies in your order only. The width is the `sidebar.width` setting.
- Connect Selected is `⇧⌘Enter` or `Ctrl+Shift+Enter` while the tree has the keyboard (the old app used Shift+Enter); a selected folder stands for its sessions. Connect All and Delete Selected carry the count in the menu.
- A session menu's Delete is the one item in the danger colour. The star of a favourite shows always; every other hover control, and the host and port, shows over the row's right end while the pointer is on it.
- The credential profile's Duplicate opens the Duplicate credential profile form (T7), named "<name> copy"; the secret is not copied (the vault is not read by the UI).

#### 16.9.6 Groups sub-tab (tab groups)

Verdict note: docs/00 says groups fold into folders and saved window layouts stay. No new-app home is named for launch-all-tabs.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Search groups field | Filters by group name or tab title. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:154` |
| + Save current button | Saves all open tabs as a group (shortcut shown). | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:161` |
| Group row click | Opens the launch dialog for the group. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:187` |
| Group row: live dot | Marks the group launched in this window. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:195` |
| Group row: ... button | Opens the group menu. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:217` |
| Group menu: Rename | Inline rename; Enter or blur saves, Esc cancels. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:105` |
| Group menu: Run topology discovery | Starts discovery from the group's tabs. | Drop | Dropped | `components/GroupsPanel.tsx:112` |
| Group menu: Delete group | Deletes immediately, no confirm. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:114` |
| Group row: Discover topology / topology badge | Pill starts discovery; badge opens the group's topology tab. | Drop | Dropped | `components/GroupsPanel.tsx:233` |
| Group row: tab chips | Hover reveals chips naming each tab. | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/GroupsPanel.tsx:260` |

#### 16.9.7 Quick Connect dialog

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Open chord | Cmd/Ctrl+Shift+Q (new app: Cmd/Ctrl+Shift+K). Also opened from the command palette and topology (prefilled host and profile). | Change | M1-done | `hooks/useKeyboard.ts:84` |
| Host (text) | Required; placeholder "192.168.1.1 or hostname"; focused on open (profile select focused if host prefilled). | Keep | M1-done | `components/QuickConnectDialog.tsx:292` |
| Port (number) | 1-65535, default 22. | Keep | M1-done | `components/QuickConnectDialog.tsx:302` |
| Credential Profile (select) | Required in standalone; "Select a profile..." default; enterprise default "Device's assigned profile" (optional). | Keep | M1-done | `components/QuickConnectDialog.tsx:292` |
| Profile hint | "Will connect as: user (auth type)"; warning when no profiles exist. | Keep | M1-done | `components/QuickConnectDialog.tsx:339` |
| Recent Connections list | Last 5 history entries user@host:port with relative time; click fills host, port and a matching-user profile. | Keep | M1.5-done | `components/QuickConnectDialog.tsx:352` |
| Connect button | Validates, records history, connects, closes. | Keep | M1-done | `components/QuickConnectDialog.tsx:352` |
| Connect & Save... button | Standalone only; asks for a session name (default user@host), creates the saved session, then connects. | Keep | M1.5-done | `components/QuickConnectDialog.tsx:383` |
| Cancel and Esc | Esc closes the dialog (or the save step first). | Keep | M1-done | `components/QuickConnectDialog.tsx:121` |
| Save step: Session Name (text) | Placeholder "My Server"; Back and Save & Connect buttons. | Keep | M1.5-done | `components/QuickConnectDialog.tsx:249` |

#### 16.9.8 Session settings dialog (fields)

Tabs: General, SSH (named Auth for Telnet), Console, Terminal, Context and Device Memory (existing sessions with AI only; both dropped as device memory is dropped in docs/00).

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| General: Session Name (text) | AI-assist capable; placeholder "My Server". | Keep | M1-done | `components/SessionSettingsDialog.tsx:643` |
| General: Protocol (select) | SSH or Telnet. | Keep | M2-done (T6) | `components/SessionSettingsDialog.tsx:659` |
| General: Host (text), Port (number) | Host placeholder "192.168.1.1 or hostname". | Keep | M1-done | `components/SessionSettingsDialog.tsx:675` |
| General: Folder (select) | "No folder" or any folder. | Keep | M1-done | `components/SessionSettingsDialog.tsx:698` |
| SSH: Credential Profile (select, required) | Profile supplies auth; hint shows user@:port and auth type; "New profile" link opens the profile editor and auto-selects the result. | Keep | M1-done | `components/SessionSettingsDialog.tsx:721` |
| SSH: Jump (select) | Inherit from profile, None (direct), a saved session, or a Jump Host record; SSH standalone only. | Keep | M2-done (T5) | `components/SessionSettingsDialog.tsx:771` |
| SSH: Port Forwarding list | Rows with enable switch, type, spec, delete button. | Keep | M2-done (T9) | `components/SessionSettingsDialog.tsx:850` |
| SSH: Add forward (type select, local port, remote host, remote port, + button) | Types Local -L, Remote -R, Dynamic -D (SOCKS). | Keep | M2-done (T9) | `components/SessionSettingsDialog.tsx:882` |
| SSH: Legacy SSH Algorithms (switch) | Enables old ciphers/KEX for old devices. | Keep | M2-done (T5) | `components/SessionSettingsDialog.tsx:949` |
| SSH: SFTP Starting Directory (text) | Optional, e.g. /var/log or disk0:/; else the login's home. | Change (the CLI-flavour default folders are gone with the flavour, owner 2026-12-13) | Keep | M2-done (T10): Connection page; schema v8 | `components/SessionSettingsDialog.tsx:961` |
| Console: Protocol (select) | SSH or Telnet to the terminal server. | Keep | M2-done (T6) | `components/SessionSettingsDialog.tsx:989` |
| Console: Terminal Server (text), Port (number) | Host and port mapped to the serial line (placeholders 3001 SSH, 2001 Telnet). | Keep | M2-done (T6) | `components/SessionSettingsDialog.tsx:1004` |
| Console: Login profile (select) | Required for SSH, optional for Telnet ("None (no login prompt)"). | Keep | M2-done (T6) | `components/SessionSettingsDialog.tsx:1034` |
| Console: Legacy SSH Algorithms (switch) | For old terminal servers. | Keep | M2-done (T6) | `components/SessionSettingsDialog.tsx:1070` |
| Console: Clear console access (button) | Empties console fields. | Keep | M2-done (T6) | `components/SessionSettingsDialog.tsx:1090` |
| Terminal: Auto-Reconnect (switch), Reconnect Delay (number 1-60 s) | Delay field shown when on. | Keep | M2-done (T12) | `components/SessionSettingsDialog.tsx:1104` |
| Terminal: Scrollback Lines (number 100-100000) | History lines. | Keep | M2-done (T1) | `components/SessionSettingsDialog.tsx:1126` |
| Terminal: Local Echo (switch) | Echo typed characters locally. | Keep | M2-done (T1) | `components/SessionSettingsDialog.tsx:1141` |
| Terminal: Auto Commands on Connect (list + text + Add) | Ordered commands sent after login; Enter adds; remove buttons. | Keep | M2-done (T1) | `components/SessionSettingsDialog.tsx:1149` |
| Terminal: CLI Flavor (select) | Auto-detect, Linux, Cisco IOS/IOS-XE, IOS-XR, NX-OS, Juniper, Arista, Palo Alto, Fortinet. | Drop (owner 2026-12-13: deprecated; built in M2-T2, removed in T18 by migration 16) | Dropped | `components/SessionSettingsDialog.tsx:1212` |
| Terminal: Terminal Theme (select) | Default or a built-in theme. | Keep | M2-done (T1) | `components/SessionSettingsDialog.tsx:1233` |
| Terminal: Font Family (select) | Default plus 11 monospace stacks. | Keep | M2-done (T1) | `components/SessionSettingsDialog.tsx:1251` |
| Terminal: Font Size (slider 8-32) | Live preview in open terminal. | Keep | M2-done (T1; a number field 8 to 32 with live preview in the open tabs, not a slider) | `components/SessionSettingsDialog.tsx:1268` |
| Context tab | Team knowledge entries for the session (AI). | Drop | Dropped | `components/SessionSettingsDialog.tsx:1294` |
| Device Memory tab | AI device memory. | Drop | Dropped | `components/SessionSettingsDialog.tsx:1305` |
| Ask AI help button (SSH and Console tabs) | Header button that opens AI chat with a prefilled question. | Change | M3 | `components/SessionSettingsDialog.tsx:604` |
| Save / Save & Open Console / Cancel | Footer; Save & Open Console appears when opened from Open Console...; Esc or Close dismisses (blocked while saving). | Keep | M1-done | `components/SessionSettingsDialog.tsx:1318` |
| Settings inherited from profile | Selecting a profile prefills reconnect, scrollback, echo, theme, font, size on create. | Change | M2-done (T1: live inheritance. An empty session field follows its profile, then Settings, and says so as "Default (from <profile>: 10 000)", so a profile change reaches its sessions; the old app copied the values once at creation. Reconnect arrives with T12) | `components/SessionSettingsDialog.tsx:560` |

#### 16.9.9 Credential profile editor (fields)

Tabs: Auth, Connection, Terminal, SNMP. Dialog does not close on outside click; a dirty guard prompts on close.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Auth: Profile Name (text) | Placeholder "e.g., Cisco Production". | Keep | M1-done | `components/ProfileEditorDialog.tsx:453` |
| Auth: Username (text) | Placeholder "admin". | Keep | M1-done | `components/ProfileEditorDialog.tsx:469` |
| Auth: Auth Type (radio) | Password or SSH Key. | Keep | M1-done | `components/ProfileEditorDialog.tsx:483` |
| Auth: Password (secret) | "(leave blank to keep existing)" when editing. | Keep | M1-done | `components/ProfileEditorDialog.tsx:510` |
| Auth: Key File Path (text) | Placeholder ~/.ssh/id_ed25519 (new app imports into vault). | Change | M1-done | `components/ProfileEditorDialog.tsx:524` |
| Auth: Key Passphrase (secret, optional) | For encrypted keys. | Keep | M1-done | `components/ProfileEditorDialog.tsx:534` |
| Connection: Default Port (number 1-65535) | Used by sessions with this profile. | Keep | M2-done (T1) | `components/ProfileEditorDialog.tsx:554` |
| Connection: Keepalive Interval (number 0-600 s) | SSH keepalive. | Keep | M2-done (T1: 0 to 86400 s, 0 for none, empty uses the Settings value) | `components/ProfileEditorDialog.tsx:568` |
| Connection: Connection Timeout (number 1-300 s) | Connect timeout. | Keep | M2-done (T1) | `components/ProfileEditorDialog.tsx:582` |
| Connection: Default Jump (select) | None, a session or a Jump Host record. | Keep | M2-done (T5) | `components/ProfileEditorDialog.tsx:597` |
| Terminal: Auto-Reconnect, Reconnect Delay, Scrollback, Local Echo | Same controls and ranges as the session dialog. | Keep | M2-done (T12; T1 built Scrollback and Local Echo) | `components/ProfileEditorDialog.tsx:639` |
| Terminal: Terminal Theme, Font Family, Font Size | Same as the session dialog. | Keep | M2-done (T1) | `components/ProfileEditorDialog.tsx:709` |
| Terminal: Auto Commands on Connect | Same list editor. | Keep | M2-done (T1) | `components/ProfileEditorDialog.tsx:773` |
| SNMP: Community strings (list, secret input, + button) | Enter or + adds; masked list; delete per row; saving replaces stored set; stored in vault. | Keep | M3 | `components/ProfileEditorDialog.tsx:839` |
| Title and footer | New Profile, Edit Profile: name, Clone Profile; Save and Cancel. | Keep | M1-done | `components/ProfileEditorDialog.tsx:420` |

### 16.10 SFTP

The old SFTP panel is a sidebar file tree (one tree, dirs first then name, no columns, no breadcrumb, no multi-select, no sort or hidden toggle, no keyboard navigation). Appears only while an SFTP connection is open; opened from the terminal tab menu "Open SFTP". Downloads go through the browser download; uploads stream through the agent. New app: an SFTP tab (docs/00 section 6).

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Empty state | "No SFTP connections open. Right-click a session tab and select Open SFTP." | Change | M2-done (T10): a Files tab opens per session, so there is no panel without a connection; it shows "Opening files on <host>…" until SFTP is ready | `components/SftpPanel.tsx:836` |
| Connection select | Dropdown of open SFTP connections by device name. | Change | M2-done (T10): gone, one Files tab per session | `components/SftpPanel.tsx:854` |
| Disconnect SFTP button | Closes the active connection. | Keep | M2-done (T10): Close File Browser, or closing the tab | `components/SftpPanel.tsx:866` |
| Path bar (text) | Editable absolute path; Enter loads that directory as root. No breadcrumb. | Change | M2-done (T10): breadcrumb; ⌘L or Ctrl+L types a path | `components/SftpPanel.tsx:879` |
| Refresh button | Reloads root; disabled while loading. | Keep | M2-done (T10) | `components/SftpPanel.tsx:887` |
| Start directory | Session override, else the server's home (`realpath .`), else `/`. | Change (the CLI-flavour default folders were dropped with the flavour, owner 2026-12-13) | M2-done (T10, T18) | `lib/sftpStartPaths.ts:20` |
| Toolbar: Upload button | Opens a file picker (multiple) for the current root. | Keep | M2-done (T10) | `components/SftpPanel.tsx:936` |
| Toolbar: New Folder button | Opens a name dialog (Create, Cancel, Enter) under the root. | Keep | M2-done (T10) | `components/SftpPanel.tsx:946` |
| Toolbar: active-transfer chip | "N transfers" with dot; click restores the transfer list. | Keep | M2-done (T10) | `components/SftpPanel.tsx:960` |
| Tree: expand and collapse | Chevron click or double-click on a directory; lazy load with "Loading..." and "Empty directory". | Keep | M2-done (T10) | `components/SftpPanel.tsx:752` |
| Tree: sort | Directories first, then name, case-insensitive. No user sort control. | Change | M2-done (T10) | `components/SftpPanel.tsx:122` |
| Tree: hidden files | Dotfiles always shown; no toggle. | Change | M2-done (T10) | `components/SftpPanel.tsx:122` |
| Tree: columns | Name and size (files); no date, mode or owner. | Change | M2-done (T10) | `components/SftpPanel.tsx:794` |
| Row click | Selects one row (single selection only). | Change | M2-done (T10) | `components/SftpPanel.tsx:746` |
| Row double-click: directory | Expands or collapses. | Keep | M2-done (T10) | `components/SftpPanel.tsx:380` |
| Row double-click: text file | Opens in the editor tab (known text extensions, or small extensionless files up to 64 KB). New app: open with the system editor and re-upload on save. | Change | M2-done (T10) | `components/SftpPanel.tsx:382` |
| Row double-click: other file | Downloads it. | Keep | M2-done (T10) | `components/SftpPanel.tsx:384` |
| Inline rename | Input; Enter commits, Esc cancels, blur commits; same name is a no-op. | Keep | M2-done (T10) | `components/SftpPanel.tsx:773` |
| File menu: Download | Downloads with real byte progress. | Keep | M2-done (T10) | `components/SftpPanel.tsx:688` |
| File menu: Open in Editor | Only for text files; opens SftpEditorTab. | Change | M2-done (T10): Edit in Default App (GPUI cannot name the default app) | `components/SftpPanel.tsx:690` |
| Folder menu: New Folder | Name dialog under that folder. | Keep | M2-done (T10) | `components/SftpPanel.tsx:694` |
| Folder menu: Upload Here | File picker (native dialog under Tauri) targeting that folder. | Keep | M2-done (T10) | `components/SftpPanel.tsx:695` |
| Row menu: Rename | Inline rename (files and folders). | Keep | M2-done (T10) | `components/SftpPanel.tsx:700` |
| Row menu: Copy Path | Copies the full remote path. | Keep | M2-done (T10) | `components/SftpPanel.tsx:701` |
| Row menu: Delete | Confirm modal; folders delete recursively with a warning. | Keep | M2-done (T10) | `components/SftpPanel.tsx:703` |
| Empty-area menu: Upload Files | File picker into the current root. | Keep | M2-done (T10) | `components/SftpPanel.tsx:680` |
| Empty-area menu: New Folder | Name dialog in the root. | Keep | M2-done (T10) | `components/SftpPanel.tsx:681` |
| Empty-area menu: Refresh | Reloads the root. | Keep | M2-done (T10) | `components/SftpPanel.tsx:683` |
| Drag: OS files onto the panel | Drop zone overlay "Drop files to upload"; uploads to the root (Tauri bridge reads paths). Not onto a specific subfolder. | Keep | M2-done (T10) | `components/SftpPanel.tsx:652` |
| Drag: remote rows to OS | Not supported (download is by menu or double-click). New app: native drag out. | Change | M2-done (T10): not possible at the GPUI pin (`docs/02` §7); Download… instead; drag out is a v2 item (`docs/05` §5) | `components/SftpPanel.tsx:846` |
| Drag: remote row onto folder (move) | Not supported; rename to a new path is the only move. | Change | M2-done (T10) | `components/SftpPanel.tsx:700` |
| Local pane / local-remote dual pane | None in the old app (single remote tree). | Change | M2-done (T10): one remote pane, as before; a dual pane is open question 19 | `components/SftpPanel.tsx:845` |
| Keyboard | Only Enter/Esc in path, rename and new-folder inputs. No arrow nav, Delete, F2. | Change | M2-done (T10) | `components/SftpPanel.tsx:883` |
| Multi-select | None. | Change | M2-done (T10) | `components/SftpPanel.tsx:746` |
| Multi-file upload | Files upload one after another; first active, rest pending; directory refreshes at the end. | Keep | M2-done (T10) | `components/SftpPanel.tsx:393` |
| Transfers list: row | Filename, direction, size, percent bar, speed, ETA ("Xs left"), status (pending, active, completed, error text, cancelled). | Keep | M2-done (T10) | `components/TransferProgress.tsx:100` |
| Transfers: Cancel transfer button | Active or pending rows. | Keep | M2-done (T10) | `components/TransferProgress.tsx:155` |
| Transfers: Remove from list button | Finished rows. | Keep | M2-done (T10) | `components/TransferProgress.tsx:167` |
| Transfers: Clear completed button | Removes completed and failed rows. | Keep | M2-done (T10) | `components/TransferProgress.tsx:234` |
| Transfers: Minimize | Collapses to a bar "N transfers in progress" / "Transfers complete"; click expands. | Keep | M2-done (T10) | `components/TransferProgress.tsx:209` |
| Transfers: overall progress footer | Aggregate bar with text while any transfer is active. | Keep | M2-done (T10) | `components/TransferProgress.tsx:270` |
| Error banner | Dismissable error line (rename, delete, mkdir failures); connection error line. | Keep | M2-done (T10) | `components/SftpPanel.tsx:900` |
| SFTP editor tab (open action only) | "Open in Editor" opens a tab with the remote file text (Monaco). | Change | M2-done (T10): Edit in Default App, through the system's app | `components/SftpEditorTab.tsx:8` |
| Enterprise SFTP | Same panel over the controller relay. | Keep | M6 | `components/SftpPanel.tsx:845` |

### 16.11 Enterprise

The old enterprise sidebar replaces the session tree with a flat device list (no folders). The new app's M5 catalogue shows devices, sites and groups per signed-in controller profile (docs/04); the old "profile selector" here is an AI-engineer profile picker, not a controller sign-in.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Sidebar title "Devices" and count badge | Header shows the filtered device count. | Change | M5 | `components/EnterpriseDevicePanel.tsx:203` |
| Refresh button (header) | Reloads up to 1000 devices; disabled while loading. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:204` |
| Search field (Search devices...) | Matches name, host, site, manufacturer, model. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:240` |
| Filter: Source (select) | All Sources or any source seen. | Change | M5 | `components/EnterpriseDevicePanel.tsx:222` |
| Filter: Type (select) | All Types or any device type. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:257` |
| Filter: Site (select) | All Sites or any site. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:269` |
| Favorites section | Per-user (scoped key) favourites, collapsible, hidden while searching. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:278` |
| Device row: click | Opens the connect dialog (choose profile). | Keep | M5 | `components/EnterpriseDevicePanel.tsx:370` |
| Device row: Connect button (hover) | Quick connect with the device-anchored default credential, no dialog. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:391` |
| Device row: favorite star (hover) | Toggles favourite. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:383` |
| Device row: hover details | host:port, source badge, type badge, site, manufacturer and model. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:399` |
| Device menu: Connect | Opens the connect-profile dialog. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:153` |
| Device menu: Add to / Remove from Favorites | Toggles favourite. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:154` |
| Device menu: Edit Device | Opens the device edit dialog. New app: read-only catalogue unless the controller grants write. | Change | M5 | `components/EnterpriseDevicePanel.tsx:156` |
| Device menu: View Latest Backup | Opens the device's latest config backup. | Drop | Dropped | `components/EnterpriseDevicePanel.tsx:158` |
| Device menu: Backup History | Opens backup history tab. | Drop | Dropped | `components/EnterpriseDevicePanel.tsx:159` |
| Device list empty / error states | "No devices found"; error with Retry. | Keep | M5 | `components/EnterpriseDevicePanel.tsx:337` |
| Connect dialog: header and info | "Connect to <device>"; shows Host, optional Description. | Keep | M5 | `components/EnterpriseConnectDialog.tsx:143` |
| Connect dialog: Select Profile (select) | Device default (recommended) with resolved name; groups My Profiles, Shared, Service; labels "name (user) [auth mode]". | Keep | M5 | `components/EnterpriseConnectDialog.tsx:197` |
| Connect dialog: profile detail card | Name, type badge, description, auth mode and transports. | Keep | M5 | `components/EnterpriseConnectDialog.tsx:246` |
| Connect dialog: no personal profile hint | "No personal profiles yet". | Keep | M5 | `components/EnterpriseConnectDialog.tsx:241` |
| Connect dialog: Connect / Cancel | Device default sends no profile id (device-anchored). | Keep | M5 | `components/EnterpriseConnectDialog.tsx:281` |
| Device edit dialog: Properties tab | Fields Name, Host, Port, Device Type, Site, Manufacturer, Model (text; port number 1-65535); Save, Cancel. | Change | M5 | `components/EnterpriseDeviceEditDialog.tsx:85` |
| Device edit dialog: Device Memory tab | AI device memory. | Drop | Dropped | `components/EnterpriseDeviceEditDialog.tsx:89` |
| Device edit dialog: Context tab | Team Knowledge entries for the device. | Drop | Dropped | `components/EnterpriseDeviceEditDialog.tsx:97` |
| Context dialog | Opens a Team Knowledge entry on the device's Context tab, or a session-definition-only editor. | Drop | Dropped | `components/EnterpriseContextDialog.tsx:52` |
| Quick Connect (enterprise variant) | Host must be a controller device; profile optional; no history, no Connect & Save. | Keep | M5 | `components/QuickConnectDialog.tsx:292` |
| Settings, Profiles: My Profiles list | Rows with name, type and username, Default and Selected badges; click selects. | Keep | M5 | `components/EnterpriseProfilesTab.tsx:255` |
| Settings, Profiles: Default connection profile (select) | "Auto (controller decides)" or a profile. | Keep | M5 | `components/EnterpriseProfilesTab.tsx:229` |
| Profiles: Set as default button | Per non-default row. | Keep | M5 | `components/EnterpriseProfilesTab.tsx:269` |
| Auth methods: + add button and form | Fields Type (Password, SSH Key, SNMP, API Token, Secret), Username, Secret, Host (optional), Port (optional); Add. Only for profiles you can edit. | Keep | M5 | `components/EnterpriseProfilesTab.tsx:288` |
| Auth methods: Reveal button | Modal asks Audit Reason (required) then shows the secret once; Close. | Change | M5 | `components/EnterpriseProfilesTab.tsx:354` |
| Auth methods: Delete button | Confirm modal "Remove auth method". | Keep | M5 | `components/EnterpriseProfilesTab.tsx:355` |
| AI Engineer Profile selector | Select "None (use default AI)" or controller AI profile; shows working style, autonomy, vendor and domain focus, verbosity, risk. Not a sign-in profile. | Change | M5 | `components/EnterpriseProfileSelector.tsx:68` |
| Signed-in controller profile switcher and per-profile sidebar section | No old equivalent; new design (several profiles, Sign in action, expiry countdown). | Change | M5 | `App.tsx:7416` |
| Right-click on controller profile or section header | No old equivalent; new app menu: Sign in/out, Refresh, Copy URL. | Change | M5 | `App.tsx:6664` |

#### Dropped, excluded from this group

| Item | Old behaviour | Source |
|---|---|---|
| Topology panel in the rail | Sidebar panel listing topologies and discovery. M3-done (T10): the list is the Topologies section of the one sidebar (not a separate view); topologies open as tabs. | `App.tsx:7222` |
| Documents panel (Docs) | Sidebar list of documents with categories. | `components/DocsPanel.tsx:455` |
| Changes panel | MOP and change list. | `App.tsx:7223` |
| Agents panel | Agent runs and scheduled tasks list. | `components/AgentsPanel.tsx:1` |
| Workspaces panel (scripts, API client, git) | Workspaces, scripts, API requests tree. | `App.tsx:7236` |
| Plugin panels (Incidents, Alerts, Profiling agents, generic plugin tables) | Rail entries that render plugin panels. | `App.tsx:7226` |
| Scripts panel | Script list in the sidebar. | `components/ScriptsPanel.tsx:1` |
| Scheduled Tasks panel | Task list. | `components/ScheduledTasksPanel.tsx:1` |
| Right-edge dock (Team Knowledge, AI collapsed tab) | Floating draggable tabs. | `components/EdgeDock.tsx:34` |
| Pin sidebar, Overlay, Hot Edges, panel tab rail | Panel placement options (no docked panels, D-085). | `components/PanelSettings.tsx:46` |
| Open Remote Window | Remote agent deploy over SFTP. | `components/SessionPanel.tsx:1606` |
| Group topology discovery | Group-driven discovery pill and menu entry. | `components/GroupsPanel.tsx:112` |
| Session Context and Device Memory tabs | AI knowledge per device. | `components/SessionSettingsDialog.tsx:1294` |
| Enterprise device backups (View Latest Backup, Backup History) | Config backup tabs. | `components/EnterpriseDevicePanel.tsx:158` |
| Enterprise Edit Device Memory/Context, Context dialog | Team Knowledge editors. | `components/EnterpriseContextDialog.tsx:52` |
| Embedded SFTP code editor (Monaco) | Replaced by system editor open and re-upload. | `components/SftpEditorTab.tsx:8` |


### 16.12 Topology

Notes: the 2D canvas is Keep (docs/00 §10); detail cards and tooltips become popovers (docs/06 §7 lists "Device quick view" and "Overlays and legend"; no docked panel, no inspector). All of it is M3 except controller snapshots (M6). 3D is dropped. Hotkeys below are bare keys on the canvas, ignored while an input is focused. Context menus do not exist yet in the new app.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Canvas: left-click device | Selects it and opens the device detail card at the pointer; click again closes. Shift/Ctrl/Cmd-click toggles multi-select and opens no card | Change (card becomes Device quick view popover) | M3 | `components/TopologyTabEditor.tsx:993` |
| Canvas: drag device | Drag moves it; if it is part of a multi-selection the whole group moves; position saved on release (undoable) | Keep | M3 | `components/TopologyCanvas.tsx:2078` |
| Canvas: double-click device | Opens or focuses a terminal session for that device and closes overlays | Keep (opens a session tab) | M3 | `App.tsx:2762` |
| Canvas: click link | Opens the link detail card (source and destination interface); click again closes | Change (popover) | M3 | `components/TopologyTabEditor.tsx:1018` |
| Canvas: hover device | After 200 ms shows DeviceTooltip (name, vendor/platform, uptime, CPU/mem bars; hop class and ASN for traceroute) | Change (Hover popover; no SNMP data without the overlay) | M3 | `components/TopologyCanvas.tsx:44` |
| Canvas: hover link | After 200 ms shows LinkTooltip (endpoint names, interface names, status, rates when live) | Change | M3 | `components/TopologyCanvas.tsx:215` |
| Canvas: drag on empty space (select tool) | Marquee rectangle; releasing selects devices inside; Shift/Ctrl/Cmd adds to selection; tiny marquee clears selection | Keep | M3 | `components/TopologyCanvas.tsx:2200` |
| Canvas: click empty space | Clears selection and closes cards; with a placement tool it places the item at the pointer | Keep | M3 | `components/TopologyTabEditor.tsx:1744` |
| Canvas: mouse wheel | Zoom centred on pointer, step 0.1, range 0.25x to 4x | Keep | M3 | `components/TopologyCanvas.tsx:2541` |
| Canvas: middle-button drag | Pans regardless of tool | Keep | M3 | `components/TopologyCanvas.tsx:2052` |
| Canvas: hold Space and drag | Temporary pan, cursor becomes a hand | Keep | M3 | `components/TopologyCanvas.tsx:2409` |
| Canvas: Pan tool drag (H) | Left-drag pans the view | Keep | M3 | `components/TopologyCanvas.tsx:2052` |
| Canvas: drag annotation | Moves text, shape or line annotation; select on press | Keep | M3 | `components/TopologyCanvas.tsx:2146` |
| Canvas: drag shape resize handle | Eight handles on the selected shape resize it with matching cursors | Keep | M3 | `components/TopologyCanvas.tsx:2118` |
| Canvas: double-click annotation | Edits text in place (Enter commits, Esc cancels, blur commits) | Keep | M3 | `components/TopologyTabEditor.tsx:2785` |
| Canvas: double-click empty space (Line tool) | Finishes the line being drawn | Keep | M3 | `components/TopologyTabEditor.tsx:1692` |
| Canvas: Connect tool, click source then target | Creates a link between the two devices (undoable); hint text guides each step | Keep (ADR-0014 grammar where facts exist) | M3 | `components/TopologyTabEditor.tsx:1115` |
| Canvas: zoom in button | Zooms one step about the canvas centre | Keep | M3 | `components/TopologyCanvas.tsx:2757` |
| Canvas: zoom level readout | Shows current zoom percent | Keep | M3 | `components/TopologyCanvas.tsx:2765` |
| Canvas: zoom out button | Zooms one step out | Keep | M3 | `components/TopologyCanvas.tsx:2771` |
| Canvas: reset view button | Resets pan to origin and zoom to 100% | Keep | M3 | `components/TopologyCanvas.tsx:2781` |
| Key: V | Select tool | Keep | M3 | `components/TopologyTabEditor.tsx:2584` |
| Key: H | Pan tool | Keep | M3 | `components/TopologyTabEditor.tsx:2587` |
| Key: D | Device placement tool | Keep | M3 | `components/TopologyTabEditor.tsx:2590` |
| Key: C | Connect tool | Keep | M3 | `components/TopologyTabEditor.tsx:2593` |
| Key: T | Text annotation tool | Keep | M3 | `components/TopologyTabEditor.tsx:2596` |
| Key: S | Shape annotation tool | Keep | M3 | `components/TopologyTabEditor.tsx:2599` |
| Key: L | Line annotation tool | Keep | M3 | `components/TopologyTabEditor.tsx:2602` |
| Key: Esc | Cancels link drawing, line in progress, returns to Select, clears multi-selection | Keep | M3 | `components/TopologyTabEditor.tsx:2535` |
| Key: Cmd/Ctrl+Z | Undo | Keep (per-skin chord) | M3 | `components/TopologyTabEditor.tsx:2554` |
| Key: Cmd/Ctrl+Shift+Z or Cmd/Ctrl+Y | Redo | Keep (per-skin chord) | M3 | `components/TopologyTabEditor.tsx:2561` |
| Key: Delete or Backspace | Deletes selected annotation, else the selected devices | Keep | M3 | `components/TopologyTabEditor.tsx:2568` |
| Toolbar: 2D / 3D toggle | Segmented switch between 2D canvas and three.js scene | Drop (3D dropped; 2D only, toggle disappears) | Dropped | `components/TopologyToolbar.tsx:447` |
| Toolbar: Auto-layout dropdown | Applies Hierarchical, Force-Directed, Circular or Grid layout (positions saved, undoable) | Keep | M3 | `components/TopologyToolbar.tsx:480` |
| Toolbar: Select (V) | Select tool | Keep | M3 | `components/TopologyToolbar.tsx:517` |
| Toolbar: Pan (H) | Pan tool | Keep | M3 | `components/TopologyToolbar.tsx:528` |
| Toolbar: Device (D) with type dropdown | Chooses one of 15 types (Router, Switch, Firewall, Server, Cloud, Access Point, Load Balancer, WAN Optimizer, Voice Gateway, Wireless Controller, Storage, Virtual, SD-WAN, IoT, Unknown) then click canvas to place | Keep | M3 | `components/TopologyToolbar.tsx:546` |
| Toolbar: Connect (C) | Link tool | Keep | M3 | `components/TopologyToolbar.tsx:577` |
| Toolbar: Text (T) | Text annotation tool | Keep | M3 | `components/TopologyToolbar.tsx:595` |
| Toolbar: Shape (S) with dropdown | Rectangle, Circle, Diamond, Arrow, Cloud | Keep | M3 | `components/TopologyToolbar.tsx:607` |
| Toolbar: Line (L) | Polyline tool; click points, double-click ends | Keep | M3 | `components/TopologyToolbar.tsx:662` |
| Toolbar: Undo (Cmd+Z) | Undo last edit; disabled when none | Keep | M3 | `components/TopologyToolbar.tsx:677` |
| Toolbar: Redo (Cmd+Shift+Z) | Redo; disabled when none | Keep | M3 | `components/TopologyToolbar.tsx:689` |
| Toolbar: hint text | Contextual line such as "Click target device (ESC to cancel)" or "N devices selected: drag to move, Del to delete" | Keep | M3 | `components/TopologyTabEditor.tsx:2501` |
| Toolbar: Enrich dropdown (Lookups: DNS Reverse, WHOIS / ASN) | Checkboxes, then Run enriches all devices that have an IP; progress shows "Enriching n/m devices" | Change (becomes hover-enrichment style lookups; no integrations) | M3 | `components/TopologyToolbar.tsx:277` |
| Toolbar: Enrich: Discover neighbors (1 hop) | Runs SNMP LLDP/CDP on each device with a profile and adds neighbours as nodes | Keep (SNMP in-process) | M3 | `components/TopologyToolbar.tsx:293` |
| Toolbar: Enrich: LibreNMS port stats, Integrations (NetBox), MCP Servers sections | Pick external sources to merge data | Drop | Dropped | `components/TopologyToolbar.tsx:297` |
| Toolbar: Discover (traceroute topologies only) | Discovers neighbours for each hop along a traceroute; needs integrations tier | Keep | M3 | `components/TopologyToolbar.tsx:728` |
| Toolbar: Live toggle | Starts or stops live SNMP polling that colours links and fills tooltips | Change (polling, no WebSocket; part of Overlays popover) | M3 | `components/TopologyToolbar.tsx:746` |
| Toolbar: Layers dropdown (Devices, Connections, Annotations, Grid) | Checkbox visibility per layer | Change (Overlays and legend popover) | M3 | `components/TopologyToolbar.tsx:775` |
| Toolbar: Layers: Discovery filter (Managed, Neighbors) | Hides device classes | Change (same popover) | M3 | `components/TopologyToolbar.tsx:803` |
| Toolbar: Layers: Status filter (Online, Warning, Offline, Unknown) | Hides devices by status | Change (same popover) | M3 | `components/TopologyToolbar.tsx:820` |
| Toolbar: Save topology | Saves a temporary (traceroute or discovery) topology to the database | Keep | M3 | `components/TopologyToolbar.tsx:841` |
| Toolbar: Export snapshot to Docs | Saves a snapshot into the documents feature | Drop (documents dropped) | Dropped | `components/TopologyToolbar.tsx:857` |
| Toolbar: Export > Export as PNG | Raster export of the canvas | Keep | M3 | `components/TopologyToolbar.tsx:890` |
| Toolbar: Export > Export as SVG | Vector export | Keep | M3 | `components/TopologyToolbar.tsx:900` |
| Toolbar: Export > Export as JSON | Topology JSON export (also re-importable from panel) | Keep | M3 | `components/TopologyToolbar.tsx:909` |
| Device right-click: Edit Device | Opens the device edit dialog (name, type, address, session link) | Change (modal; not in docs/06 §6 list) | M3 | `components/ContextMenu.tsx:315` |
| Device right-click: Delete Device (Del) | Deletes the device and its links | Keep (Delete confirm modal) | M3 | `components/ContextMenu.tsx:322` |
| Device right-click: Connect | Opens a terminal to the device; only when it has a connectable session | Keep | M3 | `components/ContextMenu.tsx:338` |
| Device right-click: AI: Analyze Device | Opens AI chat seeded with an analyse prompt for the device | Change (seeds Assistant popover; proposals only) | M3 | `components/ContextMenu.tsx:355` |
| Device right-click: AI: Show Config | Seeds AI with "generate a baseline configuration" prompt | Change (same) | M3 | `components/ContextMenu.tsx:366` |
| Device right-click: AI: Troubleshoot | Seeds AI with a troubleshooting prompt | Change (same) | M3 | `components/ContextMenu.tsx:377` |
| Device right-click: AI: Find Path To... | Seeds AI to find a path from the device | Change (same) | M3 | `components/ContextMenu.tsx:388` |
| Device right-click: Focus Terminal (Enter) | Focuses the terminal tab for that device | Keep | M3 | `components/ContextMenu.tsx:403` |
| Device right-click: Open AI Assistant (Cmd+I) | Opens AI chat about the device | Change (Assistant popover, Cmd+Alt+I) | M3 | `components/ContextMenu.tsx:415` |
| Device right-click: Add to Discovery | Adds the device to a discovery run; only shown when a discovery context exists | Keep | M3 | `components/ContextMenu.tsx:427` |
| Link right-click: Ask AI: why is this link erroring? | Opens AI about that link | Change (Assistant popover) | M3 | `components/TopologyTabEditor.tsx:3051` |
| Link right-click: Ask AI about this link | Opens AI about that link | Change | M3 | `components/TopologyTabEditor.tsx:3059` |
| Link right-click: Delete link | Deletes the link (undoable) | Keep | M3 | `components/TopologyTabEditor.tsx:3068` |
| Canvas right-click: Discuss this topology with AI | Opens AI with the whole topology as context; only item on free space | Change (Assistant popover) | M3 | `components/TopologyTabEditor.tsx:3035` |
| Annotation right-click: Edit Text | Edits the text in place; only for text annotations | Keep | M3 | `components/ContextMenu.tsx:898` |
| Annotation right-click: Delete (Del) | Deletes the annotation | Keep | M3 | `components/ContextMenu.tsx:908` |
| Annotation right-click: Bring to Front | Z-order to top | Keep | M3 | `components/ContextMenu.tsx:926` |
| Annotation right-click: Bring Forward | Z-order up one | Keep | M3 | `components/ContextMenu.tsx:932` |
| Annotation right-click: Send Backward | Z-order down one | Keep | M3 | `components/ContextMenu.tsx:938` |
| Annotation right-click: Send to Back | Z-order to bottom | Keep | M3 | `components/ContextMenu.tsx:944` |
| Multi-selection right-click: Delete N devices (Del) | Deletes every selected device | Keep | M3 | `components/TopologyTabEditor.tsx:3009` |
| Multi-selection right-click: Clear selection | Empties the selection | Keep | M3 | `components/TopologyTabEditor.tsx:3019` |
| Annotation properties panel | Docked panel to set colour, font size/weight, stroke, fill, border style (solid, dashed, dotted) of the selected annotation | Change (popover, no docked panel) | M3 | `components/topology/AnnotationPropertiesPanel.tsx:1` |
| Device detail card: header | Draggable card; shows hostname and type; Close button; Esc closes | Change (Device quick view popover) | M3 | `components/DeviceDetailCard.tsx:352` |
| Device detail card: Resources | CPU and memory bars with level colours | Keep (SNMP only) | M3 | `components/DeviceDetailCard.tsx:380` |
| Device detail card: Interfaces (n) section | Collapsible list of interfaces with status colour, speed, description | Keep | M3 | `components/DeviceDetailCard.tsx:307` |
| Device detail card: Open in Tab | Opens the full device-detail tab | Drop (detail tabs not in the tab set; popover only) | Dropped | `components/DeviceDetailCard.tsx:397` |
| Device detail card: Save to Docs | Saves enrichment to Documents; shown when enriched | Drop | Dropped | `components/DeviceDetailCard.tsx:402` |
| Device detail card: Open Terminal | Opens a terminal to the device; shown when not enriched | Keep | M3 | `components/DeviceDetailCard.tsx:407` |
| Link detail card: header | Draggable card "A <-> B"; Close (Esc) | Change (popover) | M3 | `components/LinkDetailCard.tsx:240` |
| Link detail card: Source and Destination interface sections | Interface name, status, speed, errors, rates per end | Keep | M3 | `components/LinkDetailCard.tsx:252` |
| Link detail card: empty state | "No interface data available. Run Discover..." | Keep | M3 | `components/LinkDetailCard.tsx:266` |
| Link detail card: Open in Tab | Opens full link-detail tab | Drop | Dropped | `components/LinkDetailCard.tsx:280` |
| Link detail card: Save to Docs | Saves to Documents | Drop | Dropped | `components/LinkDetailCard.tsx:290` |
| SNMP interface quick look (opened from terminal right-click on an interface name) | Floating popover with in/out rate (two-sample), errors in/out, discards; Refresh, Retry on failure, Esc closes | Keep (popover) | M3 | `components/InterfaceSnmpQuickLook.tsx:229` |
| Topology panel: New Topology | Opens New Topology dialog | Change (no sidebar panel; entry from menu or toolbar) | M3-done (T10): the Topologies heading's + button, the Sessions menu and the folder menu open a name-only modal that makes an empty `.drawio` file; the device checklist and discovery come with T14/T16 | `components/TopologyPanel.tsx:1147` |
| Topology panel: Import topology JSON | File picker, imports JSON | Keep | M3 | `components/TopologyPanel.tsx:1154` |
| Topology panel: Paste Traceroute / MTR | Opens traceroute dialog | Keep | M3 | `components/TopologyPanel.tsx:1188` |
| Topology panel: New Folder | Creates a folder (inline name edit) | Change (list lives in a modal or picker) | M3-done (T10): the heading's folder button and the folder menu's New Subfolder make a real folder under the topologies folder; the name is checked like a file name | `components/TopologyPanel.tsx:1195` |
| Topology panel: Refresh | Reloads list | Keep | M3-done (T10): the heading's Refresh button; the folder is also read every 2 s, so a file another program adds, renames or deletes shows without it | `components/TopologyPanel.tsx:1202` |
| Topology panel: Sort toggle | Folders first or topologies first | Keep | M3-done (T10): the heading's Sort button flips folders first and topologies first; names sort case-insensitively | `components/TopologyPanel.tsx:1210` |
| Topology panel: Search topologies | Filter box | Keep | M3-done (T10): the sidebar's one search field filters the Topologies rows too, with folders of a match opened | `components/TopologyPanel.tsx:1220` |
| Topology panel: click / double-click row | Select; double-click opens as a topology tab | Keep | M3-done (T10): Enter, double-click or Open on a topology opens its tab, or selects it when open; a folder opens and closes | `components/TopologyPanel.tsx:994` |
| Topology panel: drag row or folder | Drag topologies and folders to reorder or move into folders; multi-select for bulk delete | Keep | M3-done (T10): drag topologies and folders into a folder or onto the top level, which moves the file; the list is alphabetical, so there is no reordering | `components/TopologyPanel.tsx:1394` |
| Topology panel: Team Topologies section | Enterprise shared topologies with a "team" badge | Change (controller topology views) | M6 | `components/TopologyPanel.tsx:1302` |
| Topology panel: Devices list for the open topology | Rows with status dot and "(connected)"; click selects, double-click connects | Change (no docked list; quick view popover) | M3 | `components/TopologyPanel.tsx:1324` |
| Topology row right-click: Delete Selected (N) | Bulk delete when several selected | Keep | M3-done (T10) | `components/TopologyPanel.tsx:1123` |
| Topology row right-click: Rename | Inline rename | Keep | M3-done (T10): F2 or Rename renames the file in place; an open tab follows the new name | `components/TopologyPanel.tsx:1126` |
| Topology row right-click: Publish to Team / Unpublish | Shares topology with team; enterprise only | Change (controller topology views) | M6 | `components/TopologyPanel.tsx:1127` |
| Topology row right-click: Delete | Deletes with confirm | Keep | M3-done (T10): a confirmation that says the file is removed for good; an open tab of it closes | `components/TopologyPanel.tsx:1129` |
| Folder right-click: New Subfolder | Creates a nested folder | Keep | M3-done (T10) | `components/TopologyPanel.tsx:1133` |
| Folder right-click: Rename Folder | Inline rename | Keep | M3-done (T10): Rename, in place | `components/TopologyPanel.tsx:1135` |
| Folder right-click: Expand All Folders | Expands tree | Keep | M3-done (T10) | `components/TopologyPanel.tsx:1137` |
| Folder right-click: Collapse All Folders | Collapses tree | Keep | M3-done (T10) | `components/TopologyPanel.tsx:1138` |
| Folder right-click: Delete Folder | Deletes folder with confirm | Keep | M3-done (T10): the confirmation lists what the folder holds, and a folder that holds a file that is not a topology is refused so nothing stray is lost | `components/TopologyPanel.tsx:1140` |
| New Topology dialog: Name field | Text, AI Tab-autocomplete, autofocus | Keep (no Tab-AI, see 16.13) | M3 | `components/NewTopologyDialog.tsx:154` |
| New Topology dialog: sessions or devices checklist | "Active sessions to discover" (standalone) or "Devices to discover" (controller); n/m selected; Select All / Deselect All; search when more than 5 controller devices | Keep | M3 | `components/NewTopologyDialog.tsx:169` |
| New Topology dialog: Discover Topology / Cancel | Starts discovery; disabled until name and one target; Cancel disabled while starting | Keep (modal; add to docs/06 §6 list) | M3 | `components/NewTopologyDialog.tsx:238` |
| Discovery modal: header | Title, group name, nmap availability text, Ask AI help, Close (cancels a running run) | Change (no nmap; no Ask AI help button) | M3 | `components/DiscoveryModal.tsx:277` |
| Discovery modal: progress bar and live log | Percent, elapsed seconds, timestamped INFO/OK/WARN/ERR lines per device | Keep | M3 | `components/DiscoveryModal.tsx:305` |
| Discovery modal: Start Discovery / Cancel | Idle footer lists devices to scan | Keep | M3 | `components/DiscoveryModal.tsx:340` |
| Discovery modal: Cancel Discovery | While running; closing discards results (hint shown) | Keep | M3 | `components/DiscoveryModal.tsx:354` |
| Discovery modal: View Topology / Close | After success | Keep | M3 | `components/DiscoveryModal.tsx:361` |
| Discovery modal: Retry / Close | After error | Keep | M3 | `components/DiscoveryModal.tsx:365` |
| Traceroute dialog: paste area | Accepts traceroute, tracert, tracepath, mtr --report output; live preview shows Destination, Hops, Complete or Incomplete; parse error shown | Keep | M3 | `components/TracerouteDialog.tsx:104` |
| Traceroute dialog: Visualize Path / Cancel (Esc closes) | Builds a temporary topology; Visualize disabled until parse succeeds | Keep | M3 | `components/TracerouteDialog.tsx:151` |
| Terminal right-click: Visualize traceroute (tracerouteMenuItems) | Selected traceroute text becomes a topology | Keep (belongs to terminal menu, 16.x terminal) | M3 | `components/Terminal.tsx:3943` |
| 3D canvas (orbit, zoom, pick) | three.js scene | Drop | Dropped | `components/TopologyCanvas3D.tsx:1` |

### 16.13 AI assistant

Notes: per docs/00 §8 and docs/06 §7 the assistant is ONE popover (420 x 560, Cmd+Alt+I / Ctrl+Alt+I) with the conversation, message field, sanitizer status line and proposal chips. It never sends to the device: a chip inserts the command into the terminal input and the user presses Enter. All target M3. The old app had four surfaces (side panel, floating chat, inline popup, chat tab); they collapse into this popover. Autonomy modes, agents, memory, tool calls and approvals are dropped.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Open assistant: toolbar button / Cmd+I | Toggles the side panel, floating chat or chat tab | Change (one popover, Cmd+Alt+I / Ctrl+Alt+I) | M3 | `App.tsx:6098` |
| Panel header: Chat history | Lists past conversations; click loads one | Keep (conversations, docs/05 M3) | M3 | `components/AISidePanel.tsx:1304` |
| Panel history: Delete conversation | Trash icon per row | Keep | M3 | `components/AISidePanel.tsx:1240` |
| Panel header: New chat | Clears and starts a fresh conversation | Keep | M3 | `components/AISidePanel.tsx:1314` |
| Panel header: token usage readout | Tooltip with in/out tokens and requests | Change (sanitizer status line instead) | M3 | `components/AISidePanel.tsx:1272` |
| Panel header: Reset token counter | Zeroes the counter | Drop | Dropped | `components/AISidePanel.tsx:1278` |
| Panel header: Promote to background task | Turns chat into an agent task | Drop (agents) | Dropped | `components/AISidePanel.tsx:1293` |
| Panel header: Dock to side panel | Moves floating chat into docked panel | Drop (no docked panels) | Dropped | `components/AISidePanel.tsx:1328` |
| Panel header: Pop out into its own window | Opens chat in a separate window | Drop (v1 popover only) | Dropped | `components/AISidePanel.tsx:1337` |
| Panel header: Open as a full chat tab | Moves chat into a tab | Drop (AI is not a tab) | Dropped | `components/AISidePanel.tsx:1347` |
| Panel header: Pin / Unpin (auto-collapse) | Pinned stays open; unpinned collapses on outside click | Change (popover can be detached by dragging its header, docs/06 §7) | M3 | `components/AISidePanel.tsx:1357` |
| Panel header: Collapse (Esc) | Esc or button collapses to a right-edge tab | Change (Esc closes popover, focus to anchor) | M3 | `components/AISidePanel.tsx:1375` |
| Panel header: Close | Closes panel; tooltip shows chord | Keep | M3 | `components/AISidePanel.tsx:1387` |
| Quick actions: Show/Collapse quick actions | Toggles a row of prompt buttons | Change (Quick prompts menu) | M3 | `components/AISidePanel.tsx:1404` |
| Quick actions: favourite prompt buttons (up to 8) | Click sends the prompt text; tooltip shows full prompt | Keep (quick prompts, docs/05 M3) | M3 | `components/AISidePanel.tsx:1521` |
| Quick actions: Edit quick prompts | Opens prompt management in settings | Keep | M3 | `components/AISidePanel.tsx:1426` |
| Quick actions: empty state "Favorite prompts to pin them here" | Button opens prompt management | Keep | M3 | `components/AISidePanel.tsx:1533` |
| Script quick actions (Explain Script, Improve Script, Fix / Harden, Add Comments) | Shown when editing a script | Drop (scripts dropped) | Dropped | `components/AISidePanel.tsx:210` |
| Message area: right-click Copy (Cmd+C) | Copies selected text; only when text is selected | Keep | M3 | `components/AISidePanel.tsx:1156` |
| Message right-click: Copy Message | User, agent, system and error messages | Keep | M3 | `components/AISidePanel.tsx:1164` |
| Message right-click: Copy as Markdown | Agent messages only (copies same text) | Keep | M3 | `components/AISidePanel.tsx:1168` |
| Message right-click: Copy Command | On command-request messages | Change (on proposal chips) | M3 | `components/AISidePanel.tsx:1171` |
| Message right-click: Copy Output | On command-result messages | Drop (nothing executes) | Dropped | `components/AISidePanel.tsx:1173` |
| Message list: Apply to Script button on python blocks | Writes code into the open script | Drop | Dropped | `components/AISidePanel.tsx:1593` |
| Message list: tool-call rows, activity group, reasoning block, progress panel, context summary | Shows agent steps and thinking | Drop (no tool use) | Dropped | `components/AIToolCallRow.tsx:1` |
| Input: Enter sends, Shift+Enter newline | Textarea, placeholder "Describe what to troubleshoot..." | Keep | M3 | `components/AISidePanel.tsx:1673` |
| Input: Expand to edit a large prompt | Opens a large prompt editor; Cmd/Ctrl+Enter sends; Done and Send buttons | Keep (modal or growing field) | M3 | `components/AISidePanel.tsx:1681` |
| Input: queued message with Discard | Message typed during a reply is queued | Keep | M3 | `components/AISidePanel.tsx:1657` |
| Input: Agent mode select | Chooses agent type (chat, troubleshoot, etc.) | Drop | Dropped | `components/AISidePanel.tsx:1699` |
| Input: AI provider select | Switches provider for this chat | Keep (in popover or settings) | M3 | `components/AISidePanel.tsx:1715` |
| Input: AI model select | Per-chat model | Keep | M3 | `components/AISidePanel.tsx:1753` |
| Input: Permission mode select | Autonomy level (ask, auto-approve, etc.) | Drop (autonomy modes) | Dropped | `components/AISidePanel.tsx:1770` |
| Input: Target session select | Which terminal the AI reads and acts on | Change (active tab is the context) | M3 | `components/AISidePanel.tsx:1785` |
| Input: Stop generating | Cancels the reply | Keep | M3 | `components/AISidePanel.tsx:1811` |
| Input: Send (Enter) | Sends | Keep | M3 | `components/AISidePanel.tsx:1822` |
| Terminal right-click: Ask AI | Opens floating chat at pointer with the selection; always enabled | Change (opens Assistant popover; needs the terminal context menu from M1.5) | M3 | `components/ContextMenu.tsx:554` |
| Terminal right-click: AI: Explain | Needs a selection; explains it | Change (same) | M3 | `components/ContextMenu.tsx:572` |
| Terminal right-click: AI: Fix/Debug | Needs a selection | Change (same) | M3 | `components/ContextMenu.tsx:585` |
| Terminal right-click: AI: Suggest | Needs a selection; proposes next commands | Change (same) | M3 | `components/ContextMenu.tsx:596` |
| Floating chat: draggable header, resize handle | Small chat anchored near the click; Esc closes | Keep (popover, draggable header, docs/06 §7) | M3 | `components/AIFloatingChat.tsx:342` |
| Floating chat: Continue in panel | Hands conversation to the side panel | Drop (one surface) | Dropped | `components/AIFloatingChat.tsx:354` |
| Floating chat: input "Ask about <session>..." with Send / Stop | Enter sends, Shift+Enter newline | Keep | M3 | `components/AIFloatingChat.tsx:426` |
| Floating chat: provider not configured notice with Settings button | Opens AI settings | Keep | M3 | `components/AIFloatingChat.tsx:313` |
| Inline popup: header drag, resize, Continue in panel, Close, Esc | Result popup at the pointer for Explain, Fix, Suggest | Change (same popover) | M3 | `components/AIInlinePopup.tsx:351` |
| Inline popup: follow-up input "Ask a follow-up question..." with Send / Stop | Continues the thread | Keep | M3 | `components/AIInlinePopup.tsx:449` |
| Approval card: Approve / Approve All | Lets the agent run the listed commands | Drop (assistant never executes; chips are inserted by the user) | Dropped | `components/AIApprovalCard.tsx:19` |
| Approval card: Reject | Refuses the pending commands | Drop | Dropped | `components/AIApprovalCard.tsx:28` |
| Quick prompts menu (status bar button): Search prompts | Filter box | Keep | M3 | `components/QuickPromptsMenu.tsx:72` |
| Quick prompts menu: favourites (star) then other prompts | Click inserts the prompt and closes; arrow keys navigate; Esc closes | Keep | M3 | `components/QuickPromptsMenu.tsx:92` |
| Quick prompts menu: loading, error Retry, empty states | "Loading...", "Couldn't load prompts. Retry", "No prompts yet" | Keep | M3 | `components/QuickPromptsMenu.tsx:77` |
| Quick prompts menu: Manage Prompts... | Opens prompt settings | Keep | M3 | `components/QuickPromptsMenu.tsx:125` |
| Force-touch popover (macOS force click on selection): Search the Web | Google search of the selection | Drop (no platform gesture code in v1; external search not in docs) | Dropped | `lib/forceTouchActions.ts:37` |
| Force-touch popover: Copy | Copies the selection | Drop (covered by Edit > Copy) | Dropped | `lib/forceTouchActions.ts:45` |
| Force-touch popover: custom command actions | Commands flagged for force touch | Drop | Dropped | `App.tsx:1833` |
| Ask AI help button (beside complex settings and the Discovery modal) | Opens popover with a seeded explainer prompt; hidden when contextual help is off | Change (optional; only if the assistant popover can be seeded) | M3 | `components/AskAiHelp.tsx:30` |
| Tab-to-autocomplete in text fields (AITabInput) | Empty focused field shows "Tab sparkle" badge; Tab generates a value from field name and siblings; Esc cancels; never on passwords | Drop (a fill-in-the-form AI path contradicts the proposal-only assistant) | Dropped | `components/AITabInput.tsx:96` |
| Inline ghost suggestion in terminal (InlineSuggestion) | Greyed completion after the typed text; Tab accepts; setting ai.inlineSuggestions | Drop (writes into the device line without a user action) | Dropped | `components/InlineSuggestion.tsx:1` |
| Next-step suggestions strip after a command | Collapsible list of AI-proposed next commands with category icon and confidence; Dismiss; click inserts | Change (becomes proposal chips; input insertion only) | M3 | `components/NextStepSuggestions.tsx:55` |
| AI settings tab, Engineer tab, Memory tab, Script generator | Providers, keys, behaviour, memory, script generation | Change for providers and keys (Settings window); Drop for Engineer, Memory, Script generator | M3-done (T4: providers and keys; Engineer is T9) | `components/AISettingsTab.tsx:1` |

### 16.14 Dialogs and overlays

Notes: docs/06 §6 modal list: Quick connect, New or edit session, Unknown host key, Host key changed, Password or passphrase prompt, Keyboard-interactive prompt, Guard hold, Paste review, Broadcast confirm, Discard changes, Delete confirm, Sign in to controller, Trust controller certificate, Change password required, Vault create, Vault unlock, Vault wipe, Import from NetStacks Terminal, Update available. "Covered" below means a row of that list. The new modal rules: Escape or the dismiss button closes; Enter activates only the focused button on alert modals; Cancel focused on alerts; movable header.

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Host key prompt: unknown key (covered by "Unknown host key") | Title "Confirm SSH host key"; shows host:port and SHA-256 fingerprint; 60 s auto-reject countdown; buttons Reject, Trust This Key | Keep (Cancel focused, no default, Enter only on focused button) | M1-done | `components/HostKeyPromptModal.tsx:121` |
| Host key prompt: changed key (covered by "Host key changed") | Warning title; shows previous and new fingerprint; buttons Reject, Trust New Key Anyway (danger) | Change (typed fingerprint prefix required, docs/03 §5.3) | M1-done | `components/HostKeyPromptModal.tsx:170` |
| Reconnect overlay | Overlay on a dead terminal: "Connection Lost", countdown "Reconnecting in N seconds", attempt n/max; buttons Reconnect Now, Cancel; "Session Ended" after max attempts; "Not Connected" (Connect) for restored tabs | Change (in-tab banner; File > Reconnect exists; not on docs/06 modal list because it is not modal) | M2-done (T12) | `components/ReconnectOverlay.tsx:25` |
| Reconnect overlay: Disable auto-reconnect | One-shot button turns auto-reconnect off for the session | Keep | M2-done (T12) | `components/ReconnectOverlay.tsx:98` |
| Broadcast command dialog (covered by "Broadcast confirm") | Title "Broadcast Command to N Sessions"; first 5 sessions plus "+n more"; Command textarea (Cmd+Enter runs); Timeout select 10/30/60/120 s; Execute, Cancel | Change (confirm modal lists targets, docs/00 §3) | M2-done (T12) | `components/BroadcastCommandDialog.tsx:218` |
| Broadcast dialog: results list | Per session expandable row with status icon (success, error, timeout, auth failed) and output | Keep | M2-done (T12) | `components/BroadcastCommandDialog.tsx:300` |
| Broadcast dialog: Copy All, Export Results | Copy all outputs; export as Markdown | Keep | M2-done (T12) | `components/BroadcastCommandDialog.tsx:357` |
| Command warning dialog | Alert dialog "Command Warning" or "Dangerous Command"; command and bullet list; "Consider instead" alternative buttons; Cancel focused, Enter is a no-op; buttons Cancel, Continue or Proceed Anyway (danger) | Keep (added to the docs/06 §6 list) | M2-done (T2) | `components/CommandWarningDialog.tsx:38` |
| Guard hold dialog (covered by "Guard hold") | Alert "Session Guard: this will sever your session"; command, block line count, reason, affected objects, error text; Esc cancels, Enter no-op; buttons Cancel, Send anyway (danger) | Keep | M2-done (T2) | `components/GuardHoldDialog.tsx:40` |
| Name prompt modal | Small dialog with one text field; used for new folder, new item names; confirm disabled while empty; Enter confirms | Change (replaced by per-feature modals; folder modal already exists) | M1-done | `components/NamePromptModal.tsx:39` |
| Confirm dialog | Alert dialog with title, body, optional destructive style; buttons Cancel, Confirm (autofocus on confirm); Esc resolves false | Change (Cancel focused per docs/06 §6; Delete confirm covers it) | M1-done | `components/ConfirmDialog.tsx:137` |
| Vault gate: setup | Full-screen "Create a master password" with Password and Confirm fields, "Setting up..." state; submit button | Keep (Vault create modal) | M1-done | `components/VaultUnlockGate.tsx:365` |
| Vault gate: unlock | Master password field and Unlock submit; failures counted | Keep (Vault unlock modal) | M1-done | `components/VaultUnlockGate.tsx:395` |
| Vault gate: Unlock with Touch ID | Biometric button on macOS when enrolled | Drop (platform code, docs/05 §5 v2) | Dropped | `components/VaultUnlockGate.tsx:354` |
| Vault gate: Forgot password? then Reset vault, then "Yes, permanently reset" | Two-step reset; saves a backup of the database first; Cancel link | Change (Vault wipe modal) | M1-done | `components/VaultUnlockGate.tsx:455` |
| Vault gate: Sign in to a Controller instead | Switches the gate to a Controller URL form (Controller URL field, Connect, Back to local vault) | Change (Sign in to controller modal; controller profiles, not a mode switch) | M5 | `components/VaultUnlockGate.tsx:487` |
| Vault settings: Lock Vault, Unlocked/Locked badge | Locks vault; badge shows state | Keep (Vault menu: Lock) | M1-done | `components/VaultSettings.tsx:276` |
| Vault settings: Master Password create and unlock forms | Password (min 8) and Confirm; unlock field | Keep (min is 12 in docs/00 §7) | M1-done | `components/VaultSettings.tsx:293` |
| Vault settings: Change Master Password | Fields Current, New (at least 8), Confirm; Change Password button; re-encrypts everything | Keep (Change password modal) | M1.5-done (T7) | `components/VaultSettings.tsx:352` |
| Vault settings: Touch ID Unlock Enable / Disable | macOS only; confirm master password to enrol | Drop | Dropped | `components/VaultSettings.tsx:420` |
| Vault settings: Wipe Vault | Confirm with master password, then alert "Wipe the vault?" with Wipe everything (danger) | Keep (Vault wipe modal) | M1-done | `components/VaultSettings.tsx:466` |
| Onboarding wizard | Five steps: Welcome, Set up the AI assistant (provider select, API key or base URL, model with live list, Save & test), Connect NetBox (optional), A few concepts, You're all set; buttons Back, Next, Skip setup, Finish | Change (first run is the importer prompt; only the AI step survives, in the assistant popover or Settings) | M3-done (T4: the AI step is Settings > AI Providers; the popover notice is T5) | `components/OnboardingWizard.tsx:146` |
| Onboarding: Connect NetBox step, concepts step | NetBox setup, API Resources explainer | Drop | Dropped | `components/OnboardingWizard.tsx:229` |
| Launch dialog | "Launch Group": options Open alongside, Replace current tabs, Open in new window, checkbox "Don't ask again", Cancel | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `components/LaunchDialog.tsx:35` |
| About modal | Version, "Built with" list, Open Source Licenses accordions; Close button autofocused | Keep (needs a Rust crates and licences list) | M4 | `components/AboutModal.tsx:50` |
| SecureCRT import dialog: choose XML file | File picker for .xml export | Keep (docs/00 §7 importers: SecureCRT, PuTTY, OpenSSH) | M2-done (T16) | `components/SecureCRTImportDialog.tsx:534` |
| SecureCRT import: Credential Profile select | Profile applied to imported sessions | Keep | M2-done (T16) | `components/SecureCRTImportDialog.tsx:564` |
| SecureCRT import: Folders to Import tree with Select All, Select None | Checkbox tree; summary "N sessions selected" | Keep | M2-done (T16) | `components/SecureCRTImportDialog.tsx:582` |
| SecureCRT import: Import (N), Cancel | Disabled until a file, selection and profile are set | Keep | M2-done (T16) | `components/SecureCRTImportDialog.tsx:642` |
| SecureCRT import: progress and Cancel | Progress bar with text; Cancel finishes current row | Keep | M2-done (T16) | `components/SecureCRTImportDialog.tsx:653` |
| SecureCRT import: results and Done | Folders and sessions created counts, Warnings list | Keep | M2-done (T16) | `components/SecureCRTImportDialog.tsx:620` |
| Troubleshooting dialog "Start Troubleshooting Session" | Session Name (AI autocomplete), Terminals to Capture checklist with Select All, Include AI conversations checkbox, auto-timeout line; Start Recording, Cancel | Drop (an AI-linked capture feature; not in docs/00; gap) | Dropped | `components/TroubleshootingDialog.tsx:105` |
| Troubleshooting indicator and settings tab | Banner while a troubleshooting session records | Drop | Dropped | `components/TroubleshootingIndicator.tsx:1` |
| Update checker banner | Appears 3 s after launch: "Update Available, Version X is ready to install"; Install Now with progress bar, Later; error line | Keep (docs/06 §6 "Update available" modal) | M4 | `components/UpdateChecker.tsx:145` |
| Session logging panel | Title "Session Logging"; Format radios Plain Text, Raw (ANSI), HTML; Timestamp each line checkbox; Start Logging / Stop Logging; "Recording" badge | Keep (modal or popover from terminal menu) | M2-done (T11) | `components/SessionLogging.tsx:75` — the Start Session Log modal: the name, the format picker, the timestamps checkbox; the settings page holds the directory, the defaults and the log files. |
| Terminal right-click: Start / Stop Session Logging | Toggles logging for the terminal | Keep | M2-done (T11) | `components/Terminal.tsx:3810` |
| Terminal right-click: Start / Stop Recording | Toggles asciicast recording; shown only with recording capability | Keep (output only: typed input is never recorded, `docs/03` §3) | M2-done (T8) | `components/Terminal.tsx:3833` |
| Recording player: Play / Pause / Stop | Transport buttons | Keep (Pause toggles with Space, as media players do) | M2-done (T8) | `components/RecordingPlayer.tsx:381` |
| Recording player: progress slider | Click to seek; arrows seek 5 s, PageUp/PageDown 30 s, Home, End | Keep (the shared `Slider` widget) | M2-done (T8) | `components/RecordingPlayer.tsx:300` |
| Recording player: speed select | 0.5x, 1x, 1.5x, 2x, 4x | Keep (a picker of 0.5×, 1×, 1.5×, 2× and 4×) | M2-done (T8) | `components/RecordingPlayer.tsx:429` |
| Recording player: Close, error close | Closes player | Keep (playback in a terminal tab, docs/00) | M2-done (T8) | `components/RecordingPlayer.tsx:365` |
| Recordings tab: Refresh, filter by name or date | List with date and duration | Keep (the list in Settings > Recordings: name, date, duration and size) | M2-done (T8) | `components/RecordingsTab.tsx:170` |
| Recordings tab: Play | Opens the player below the list; Close player button | Keep (playback opens in its own terminal tab, not below the list — docs/00) | M2-done (T8) | `components/RecordingsTab.tsx:221` |
| Recordings tab: Rename | Inline field, Enter saves, Esc cancels, Save and Cancel buttons | Keep (Enter saves, Escape keeps the name) | M2-done (T8) | `components/RecordingsTab.tsx:222` |
| Recordings tab: Download .cast | Exports asciinema-compatible file | Keep (Export .cast… through the system save panel) | M2-done (T8) | `components/RecordingsTab.tsx:223` |
| Recordings tab: Delete | Alert "Delete recording?" with Delete (danger); removes file | Keep (the shared delete alert; removes the row and its .cast file) | M2-done (T8) | `components/RecordingsTab.tsx:230` |

#### Dropped, excluded from this group

| Item | Old behaviour | Source |
|---|---|---|
| 3D topology canvas and 2D/3D toggle | three.js scene with orbit and picking | `components/TopologyCanvas3D.tsx:1` |
| Topology Save to Docs (toolbar, device card, link card) | Saves snapshot into Documents | `components/TopologyToolbar.tsx:857` |
| Topology Open in Tab (device card, link card) | Opens full device-detail or link-detail tab | `components/DeviceDetailCard.tsx:397` |
| Topology enrichment via NetBox, LibreNMS, MCP servers | External source pickers in Enrich dropdown | `components/TopologyToolbar.tsx:297` |
| nmap capability in Discovery modal | Reports nmap availability and OS detection | `components/DiscoveryModal.tsx:286` |
| AI panel docking, pop-out window, chat tab, Continue in panel | Four AI surfaces | `components/AISidePanel.tsx:1328` |
| Promote to background task, agent mode, permission mode selects | Autonomy and agents | `components/AISidePanel.tsx:1699` |
| AI approval card (Approve, Approve All, Reject) | Gates agent tool execution | `components/AIApprovalCard.tsx:19` |
| AI tool-call rows, reasoning blocks, activity groups, progress panel | Agent transcript parts | `components/AIToolCallRow.tsx:1` |
| AI memory tab, engineer tab, script generator, script quick actions | Agent memory and script help | `components/AIMemoryTab.tsx:1` |
| Token counter and reset | Usage readout in panel | `components/AISidePanel.tsx:1272` |
| AITabInput Tab-to-fill AI in form fields | AI fills form fields | `components/AITabInput.tsx:96` |
| InlineSuggestion ghost text and Tab accept | Writes completions into the terminal line | `components/InlineSuggestion.tsx:1` |
| Force-touch popover (Search the Web, Copy, custom commands) | macOS force click actions | `components/ForceTouchPopover.tsx:1` |
| Touch ID unlock and enrol | Biometric vault unlock | `components/VaultUnlockGate.tsx:354` |
| Onboarding NetBox and concepts steps | Integration setup in wizard | `components/OnboardingWizard.tsx:229` |
| Troubleshooting session dialog and indicator | AI-linked capture session | `components/TroubleshootingDialog.tsx:105` |
| Vault gate controller switch as app mode | Switches the whole app to enterprise mode | `components/VaultUnlockGate.tsx:487` |


### 16.15 Settings

Old app: one Settings tab (tab kind `settings`) with a left list of 24 tabs (`lib/settingsTabs.ts:28-60`), a search box ("Search all settings...") that dims non-matching tabs and jumps to the first match (`components/SettingsPanel.tsx:381,540`), and per-mode availability (standalone vs enterprise). New app: a settings window with the left list General, Terminal, Appearance, Keyboard, Profiles, Jump hosts, Tunnels, Highlighting, Enrichment, Security, Trusted hosts, Recordings, Logs, Clipboard, Controllers, AI (docs/00 §11). Verdict "Undecided" means docs/00 has no row for it; the proposed verdict follows. M1.5 = terminal needs it now.

#### 16.15.0 Old tab to new section map

| Old tab | New section | Verdict | Target | Source |
|---|---|---|---|---|
| General (Appearance + Terminal option groups, Status Bar, Panels, Hostname Display, Onboarding, Reset) | General, Terminal, Appearance (split) | Change | Terminal opts, theme, palette button and restore windows M1.5-done (T7); the rest M2-done (T14, T15, T16, T17) | `components/SettingsPanel.tsx:548` |
| AI | AI | Change | AI / M3-done (T4: AI Providers and AI Data Security; Context is T6, Engineer and Prompts T9; controller-managed in M5) | `components/AISettingsTab.tsx:1225` |
| AI Engineer | AI | Keep (engineer profile) | AI / M3 | `components/AIEngineerSettingsTab.tsx:181` |
| Prompts | AI (quick prompts only) | Change | AI / M3 | `components/PromptsSettingsTab.tsx:445` |
| Snippets | General (snippets list) | Keep | M1.5-done | `components/SnippetsSettingsTab.tsx:113` |
| Custom Actions | none | Drop (backed by scripts and quick actions) | Dropped | `components/CustomCommandsSettingsTab.tsx:515` |
| Keyboard | Keyboard | Keep | Keyboard / M1.5-done (T7: rebinding per skin; mapped keys M2-done (T13)) | `components/KeyboardSettings.tsx:130` |
| Mapped Keys | Keyboard (mapped keys sub-list) | Keep | Keyboard / M2-done (T13) | `components/SettingsMappedKeys.tsx:221` |
| Profiles | Profiles | Keep | Profiles / M1.5-done (T7: list, edit, duplicate, delete through the profile dialog) | `components/ProfilesTab.tsx:116` |
| Jump Hosts | Jump hosts | Keep | Jump hosts / M2-done (T5) | `components/JumpHostsTab.tsx:232` |
| Tunnels | Tunnels | Change | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:286` |
| Highlighting | Highlighting | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:701` |
| Enrichment | Enrichment | Change | Enrichment / M2-done (T4) | `components/SettingsEnrichment.tsx:173` |
| Documents | none | Drop | Dropped | `components/SettingsDocuments.tsx:66` |
| Security (vault) | Security | Keep / Change | Security / M1.5-done (T7: idle lock, lock now, change master password, remember on this device; wipe M2-done (T14)) | `components/VaultSettings.tsx:268` |
| Trusted Hosts | Trusted hosts | Keep | Trusted hosts / M1.5-done (T7: list, unpin, clear all with typed confirm; T8: filter) | `components/HostKeysTab.tsx:124` |
| Recordings | Recordings | Keep | Recordings / M2-done (T8) | `components/RecordingsTab.tsx:167` |
| Layouts | General (saved layouts list) | Change | General / M2-done (T14) | `components/LayoutsTab.tsx:127` |
| Session Logs | Logs | Keep (files, not documents) | Logs / M2-done (T11) | `components/SessionLogsTab.tsx:151` |
| Workspaces | none | Drop | Dropped | `components/WorkspaceSettingsTab.tsx:107` |
| Integrations (NetBox, LibreNMS, Crawler, session import/export, Backup and Seed, SMTP) | General (import/export/backup only) | Change | General / M2-done (T15, T16, T17); sources Dropped | `components/IntegrationsTab.tsx:649,830,845` |
| Troubleshooting | none | Drop (AI documents) | Dropped | `components/SettingsTroubleshooting.tsx:78` |
| Clipboard | Clipboard | Keep | Clipboard / M1.5-done (T7: retention count and age, scrubbing shown; the rest M2-done (T13)) | `components/ClipboardSettingsTab.tsx:126` |
| Enterprise (controller connection, TLS) | Controllers | Change | Controllers / M5 | `components/SettingsConnection.tsx:151` |
| Account (enterprise only: sign out, profiles, SSH certs) | Controllers | Change | Controllers / M5 | `components/SettingsPanel.tsx:772` |

#### 16.15.1 General tab: Appearance group

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Theme (segmented: System, Light, Light (Deep), Dark; default System) | App theme; System follows OS. Light (Deep) is a slate-grey variant with dark activity bar. Applied live, persisted pre-paint | Change (light and dark plus system follow; Deep variant not in docs/06) | Appearance / M1.5-done (T7: system, light, dark; no Deep variant; every open window changes at once, and follows the system's switch) | `components/SettingsPanel.tsx:89`, `lib/appTheme.ts:9` |
| Font Size (number 8-32, default 13; 14 on Windows) | Base UI font size in px for the whole app | Change (UI scale from skin tokens) | Appearance / M2-done (T14): Text size, Small, Default or Large (90, 100, 115 %). | `components/SettingsPanel.tsx:103` |
| Font Family (select, default System Default) | UI font: System Default, VS Code (Segoe UI), Helvetica Neue, Inter, SF Mono, Menlo, JetBrains Mono, Fira Code | Change (skin-defined UI font; override optional) | Appearance / M2-done (T14): Interface font, the skin's or any installed family. | `components/SettingsPanel.tsx:117` |
| Editor Font Size (number 8-32, default 13) | Size for document, script and config editors | Drop (editors dropped) | Dropped | `components/SettingsPanel.tsx:135` |
| Translucent Panels (toggle, default on; macOS and Windows; **built**, glass pass 2026-12-12) | Blurred chrome, modals, popovers; off gives opaque surfaces | Change (window effects only where toolkit offers them, docs/02) | Appearance / M2-done | `components/SettingsPanel.tsx:233` |
| Sidebar Navigation List (toggle, default on; macOS desktop only) | Sidebar views as list at sidebar top instead of icon activity bar | Drop (no activity bar; single sessions sidebar) | Dropped | `components/SettingsPanel.tsx:242` |

#### 16.15.2 General tab: Terminal group

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Terminal Font Size (number 8-32, default 14) | Terminal text size px; Ctrl/Cmd+scroll zooms one tab; session font overrides | Keep | Terminal / M1.5-done (T7) | `components/SettingsPanel.tsx:147` |
| Terminal Font Family (select, default System Default) | Monospace face: System Default, Menlo, SF Mono, JetBrains Mono, Fira Code, Cascadia Code, Source Code Pro, Consolas; session font overrides | Keep | Terminal / M1.5-done (T7; installed monospace families of the old list) | `components/SettingsPanel.tsx:158` |
| Font Weight (select Normal or Bold, default Normal) | Bolder terminal text | Keep | Terminal / M1.5-done (T7) | `components/SettingsPanel.tsx:221` |
| Default Theme (select of the 12 terminal themes, default "Default Dark") | Color theme for new sessions; per session and per profile override | Keep | Appearance / M1.5-done (T7: terminal colours with preview and custom JSON import; per-session theme M1-done) | `components/SettingsPanel.tsx:176` |
| Copy on Select (toggle, default off) | Copy selection to clipboard automatically (SecureCRT style) | Keep | Terminal / M1.5-done (T7) | `components/SettingsPanel.tsx:185` |
| Middle-Click Paste (toggle, default on) | Paste on middle click; ignored while remote app uses the mouse | Keep | Terminal / M1.5-done (T7) | `components/SettingsPanel.tsx:193` |
| Line Numbers (toggle, default off) | Gutter with line numbers beside terminal | Drop | Dropped (open question 11) | `components/SettingsPanel.tsx:253` |
| GPU-Accelerated Rendering (toggle, default on) | WebGL renderer on or off if text garbles | Drop (GPUI renders on the GPU always) | Dropped | `components/SettingsPanel.tsx:261` |
| Hover Lookups (toggle, default on) | Popup with MAC vendor and reverse DNS on hover | Keep (merges with Enrichment enable switch) | M2-done (T4) | `components/SettingsPanel.tsx:269` |
| Session Guard (toggle, default off) | Recognise commands that would sever own SSH session; applies to new sessions; IOS flavor, standalone only | Change (keep predicate and hold modal, drop probe login; as built facts come only from the session's own output and are believed for 600 s; runs for every saved SSH session, and on a device that does not speak IOS the facts stay unknown, so it never holds; the CLI flavour gate was dropped, owner 2026-12-13) | Security / M2-done (T2) | `components/SettingsPanel.tsx:201` |
| Session Guard Mode (select: Dry run trace only, Enforce hold and ask; default Dry run) | Dry run logs trace only; Enforce holds the command and asks | Change | Security / M2-done (T2) | `components/SettingsPanel.tsx:209` |
| (gap) Scrollback lines, cursor style, cursor blink, bell, right-click behaviour | No global setting in old app; scrollback is only per profile/session (default 10000, see 16.15.9); the rest do not exist | Undecided (new options the terminal needs now) | Terminal / M1.5-done (T3 behaviour, T7 rows: scrollback for tabs that are not saved sessions) | `components/ProfileEditorDialog.tsx:124` |

#### 16.15.3 General tab: Status Bar section

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Reset to Defaults (button) | Restores all status bar settings | Undecided (propose Keep) | General / M2-done (T14) | `components/StatusBarSettings.tsx:103` |
| Show Status Bar (toggle, default on) | Shows or hides the bottom bar | Keep (status line exists M1-done; toggle not) | General / M2-done (T14) | `components/StatusBarSettings.tsx:106` |
| Theme (button group: VS Code Blue, Dark, Minimal, plus Custom; default Minimal on macOS else accent) | Status bar color scheme | Change (skin tokens decide; no per-bar theme) | Appearance / M2-done (T14): none, the skin decides. | `components/StatusBarSettings.tsx:113`, `api/statusBarSettings.ts:70` |
| Background color / Text color (color pickers, defaults #007acc and #ffffff; only when theme is Custom) | Custom bar colors | Drop (skin tokens) | Dropped | `components/StatusBarSettings.tsx:138,147` |
| Connection Status (toggle, default on) | Show connection state item | Keep | General / M2-done (T14) | `components/StatusBarSettings.tsx:24` |
| Active Session (toggle, default on) | Show active session item | Keep | General / M2-done (T14): default off. | `components/StatusBarSettings.tsx:25` |
| Quick Look Buttons (toggle, default on) | Quick look notes, templates, outputs buttons | Drop (documents dropped) | Dropped | `components/StatusBarSettings.tsx:26` |
| Snippets (toggle, default on) | Snippets button | Drop (fixed status line, as the toggles above) | Dropped | `components/StatusBarSettings.tsx:27` |
| Quick Prompts (toggle, default on) | Quick prompts button | Change (inside AI popover) | AI / M3 | `components/StatusBarSettings.tsx:28` |
| AI Button (toggle, default on) | AI toolbar button | Change (popover anchor) | AI / M3 | `components/StatusBarSettings.tsx:29` |
| Command Palette (toggle, default on) | Palette button | Keep | General / M1.5-done (T7) | `components/StatusBarSettings.tsx:30` |
| Scratchpad Button (toggle, default on) | Scratchpad button | Drop | Dropped | `components/StatusBarSettings.tsx:31` |
| Settings Button (toggle, default on) | Settings button | Keep | General / M2-done (T14) | `components/StatusBarSettings.tsx:32` |
| Quick Calls (toggle, default on) | Quick calls (API quick actions) button | Drop | Dropped | `components/StatusBarSettings.tsx:33` |
| Show Keyboard Shortcuts (toggle, default on) | Show chord hints in the bar | Undecided (propose Keep) | General / M2-done (T14) | `components/StatusBarSettings.tsx:37` |
| Compact Mode (toggle) | Smaller bar height | Drop | Dropped (open question 11) | `components/StatusBarSettings.tsx:38` |

#### 16.15.4 General tab: Panels, Hostname Display, Onboarding, Reset

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Panels: Reset to Defaults (button) | Restores panel settings | Drop with the panel options | Dropped | `components/PanelSettings.tsx:50` |
| Left Sidebar Pinned (toggle, default on) | Sidebar stays open vs auto-hides on focus loss | Drop (responsive collapse exists) | Dropped (open question 11; the sidebar has its own auto-hide setting) | `components/PanelSettings.tsx:54` |
| AI Panel Pinned (toggle, default on) | AI panel stays open | Drop (AI is a popover, D-085) | Dropped | `components/PanelSettings.tsx:64` |
| Sidebar Overlay (toggle, default off) | Sidebar floats over terminal instead of pushing it | Drop (no docked panels, D-085) | Dropped | `components/PanelSettings.tsx:74` |
| Enable Hot Edges (toggle, default on) | Mouse at window edge reveals hidden panels | Drop | Dropped | `components/PanelSettings.tsx:84` |
| Hostname Display: Enable hostname stripping (toggle) | Strip domain suffixes from displayed hostnames (display only) | Undecided (propose Keep) | General / M2-done (T14) | `components/SettingsHostnames.tsx:57` |
| Hostname Display: Strip patterns (ordered list of regex text fields with move up, move down, remove, add) | Case-insensitive regexes applied in order | Undecided (propose Keep) | General / M2-done (T14): one multi-line text area, one regex per line, in order. | `components/SettingsHostnames.tsx:61-101` |
| Hostname Display: Live test (text field) | Shows result of patterns on a sample hostname | Undecided (propose Keep) | General / M2-done (T14) | `components/SettingsHostnames.tsx:113` |
| Onboarding: Re-run Setup Wizard (button; standalone only) | Re-opens first-run wizard for AI and NetBox setup | Drop (wizard set up NetBox and AI keys; AI key entry lives in AI section) | Dropped | `components/SettingsPanel.tsx:567` |
| Reset: Reset to defaults... (danger button, confirm) | Restores every General-tab setting; AI keys, sessions, profiles untouched | Keep | General / M1.5-done (T7: Reset section on every section, after a confirmation) | `components/SettingsPanel.tsx:586` |

#### 16.15.5 Keyboard tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Reset All (button) | Restores every binding | Keep | Keyboard / M1.5-done (T7: Reset section) | `components/KeyboardSettings.tsx:132` |
| Search shortcuts (search field) | Filters actions by text | Keep | Keyboard / M1.5-done (T7: the settings search finds actions) | `components/KeyboardSettings.tsx:135` |
| Per-action row: label, current chord, Edit button | Edit captures the next key chord (text input); conflicting chord is refused; Save applies | Keep (per-skin defaults, docs/06 §4) | Keyboard / M1.5-done (T7: record a chord, a conflict is refused with a warning) | `components/KeyboardSettings.tsx:148-172` |
| Per-action Reset (button, shows default chord in tooltip) | Restores one binding; shown only when changed | Keep | Keyboard / M1.5-done (T7: shown only when changed) | `components/KeyboardSettings.tsx:158` |
| Platform hint (description) | Notes modifier names (Cmd vs Ctrl) | Keep | Keyboard / M1.5-done (T7) | `components/KeyboardSettings.tsx:131` |
| Terminal category: New Terminal (Mod+T), Close Tab (Mod+W), Reconnect Session (Mod+Shift+R), Toggle Multi-Send (Mod+Shift+M), Find in Terminal (Mod+F), Clipboard History (Mod+Shift+H), Copy Selection (Mod+Shift+C), Paste with preset and confirm (Mod+V), Paste Passthrough raw (Mod+Shift+V) | Rebindable terminal actions; Mod is Cmd on macOS, Ctrl elsewhere | Keep | Keyboard / M1.5-done (T7 rebinding; multi-send M2-done (T12)) | `hooks/useKeyboard.ts:128-137` |
| Terminal category: Save Terminal Output to Docs (Mod+Shift+S) | Saves output as a document | Drop (documents dropped) | Dropped | `hooks/useKeyboard.ts:132` |
| Navigation category: Command Palette (Mod+Shift+P), Toggle Sidebar (Mod+B), Next Tab (Mod+Shift+]), Previous Tab (Mod+Shift+[), Close All Tabs (Mod+Shift+W), Reopen Closed Tab (Mod+Shift+T) | Rebindable navigation | Keep | Keyboard / M1.5-done (T7) | `hooks/useKeyboard.ts:140-145` |
| Navigation: Group Selected Tabs (Mod+G), Save Tabs as Group (Mod+Shift+D; standalone only) | Tab groups | Drop (owner, 2026-11-30 and open question 9: there is no tab-groups concept; saved layouts, M2-T14, replace it) | Dropped | `hooks/useKeyboard.ts:146-148` |
| View category: Open Settings (Mod+,), Zoom In (Mod+=), Zoom Out (Mod+-), Actual Size (Mod+0) | Rebindable view actions | Keep | Keyboard / M1.5-done (zoom T3, Settings and rebinding T7) | `hooks/useKeyboard.ts:151-154` |
| View: Quick Look Notes (Mod+Shift+E), Templates (Mod+Shift+L), Outputs (Mod+Shift+U), Open Scratchpad (Mod+Shift+J) | Quick look and scratchpad | Drop | Dropped | `hooks/useKeyboard.ts:155-158` |
| Sessions category: New Session (Mod+N), Quick Connect (Mod+Shift+Q), Connect Selected Sessions (Mod+Shift+Enter) | Rebindable session actions | Keep (new app quick connect is Cmd+Shift+K) | Keyboard / M1.5-done (T7) | `hooks/useKeyboard.ts:161-163` |
| Sessions: Start Troubleshooting Session (Mod+Shift+K) | Starts AI troubleshooting recorder | Drop | Dropped | `hooks/useKeyboard.ts:164` |
| AI category: AI Assistant (Mod+I), Toggle AI Chat Panel (Mod+J), AI: Open Chat Tab (Mod+Shift+A) | Open or toggle AI | Change (one popover action) | Keyboard / M3 | `hooks/useKeyboard.ts:167-169` |
| AI: AI Generate Script (Mod+Shift+G) | Generates a script | Drop (scripts dropped) | Dropped | `hooks/useKeyboard.ts:170` |
| Documents category: New Document (Mod+Shift+N), Save Document (Mod+S), Run Script (Mod+Enter) | Document and script actions | Drop | Dropped | `hooks/useKeyboard.ts:173-175` |
| Fixed shortcuts (not rebindable): Go to Tab 1-9 (Mod+1..9), New Window (Alt+N), Copy, Cut, Select All, Undo, Redo, Quit, Hide, Minimize; Ctrl+Insert and Shift+Insert as copy and paste aliases | Reserved chords offered to the conflict check | Keep | Keyboard / M1.5-done (T7: kept fixed and offered to the conflict check) | `hooks/useKeyboard.ts:185-200` |

#### 16.15.6 Mapped Keys tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| New shortcut form: key combo capture (button, Clear), Command to send (text), Description (text, optional), Secret toggle (command stored encrypted), Add | Binds a chord to text sent to the terminal in every session, effective immediately | Keep (stored encrypted, docs/00 §7) | Keyboard / M2-done (T13) | `components/SettingsMappedKeys.tsx:329-380` |
| List row: chord, description, command (hidden if secret), Reveal for secret, Edit, Delete | Edit re-captures chord, command, description, secret flag; Delete removes | Keep (Reveal needs unlocked vault) | Keyboard / M2-done (T13) | `components/SettingsMappedKeys.tsx:307-323` |
| Duplicate or conflicting chord check | Refuses a chord already used by an app shortcut or another mapped key | Keep | Keyboard / M2-done (T13) | `components/SettingsMappedKeys.tsx:23,36` |

#### 16.15.7 Clipboard tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Record copies in history (toggle, default on) | Enables clipboard history | Keep | Clipboard / M2-done (T13) (history popover M1-done) | `components/ClipboardSettingsTab.tsx:138` |
| Keep unpinned clips for (number hours 1-720, default 24) | Expiry for unpinned clips; pinned never expire | Keep | Clipboard / M1.5-done (T7: in days, 1-365, default 30, as the store already kept it) | `components/ClipboardSettingsTab.tsx:145` |
| Maximum unpinned clips (number 10-5000, default 500) | Cap on stored clips | Keep | Clipboard / M1.5-done (T7: default 200, as the store already kept it) | `components/ClipboardSettingsTab.tsx:148` |
| Clear history (danger button "Delete N unpinned clips") | Deletes unpinned clips; disabled at zero | Keep | Clipboard / M2-done (T13) | `components/ClipboardSettingsTab.tsx:151` |
| Enable advanced paste (toggle, default on) | Off: every paste chord is plain paste, no preset, no dialog | Change (not built: the review for a line break is mandatory, docs/03 §7) | Clipboard / M2-done (T13) | `components/ClipboardSettingsTab.tsx:181` |
| Confirm multi-line pastes (toggle, default on) | Opens paste dialog before sending | Change (not built: the review modal at 2 lines stays, docs/03 §7) | Clipboard / M2-done (T13) | `components/ClipboardSettingsTab.tsx:191` |
| Confirm when the paste has at least (number lines, default 2) | Threshold; 1 confirms single-line too | Keep (threshold fixed at 2 in new app) | Clipboard / M2-done (T13): no "confirm single-line pastes too" switch yet | `components/ClipboardSettingsTab.tsx:202` |
| Apply the flavor's preset on paste (toggle, default on) | Auto-pick transform preset from session CLI flavor | Drop (owner 2026-12-13: CLI flavour deprecated; the review always starts on Raw) | Dropped | `components/ClipboardSettingsTab.tsx:214` |
| Paste Presets: Restore built-in presets (button) | Restores the 5 built-ins: IOS clean paste, Junos set-mode, PAN-OS, Linux shell, Raw | Keep | Clipboard / M2-done (T13) | `components/ClipboardSettingsTab.tsx:230`, `lib/clipTransforms.ts:127-152` |
| Paste Presets: + Add preset (button) | Creates custom preset | Keep | Clipboard / M2-done (T13) | `components/ClipboardSettingsTab.tsx:238` |
| Preset row: Preset name (text), Steps (checkbox list, ordered), Delete | Steps: strip trailing whitespace, collapse blank lines, tabs to spaces, strip comment lines, remove common indentation, strip prompts and echoed commands, Junos display set cleanup | Keep (plus Normalize line endings, an eighth step; the Auto for chips were dropped with the CLI flavour, owner 2026-12-13) | Clipboard / M2-done (T13) | `components/ClipboardSettingsTab.tsx:253-290`, `lib/clipTransforms.ts:64-112` |

#### 16.15.8 Profiles tab (credential profiles)

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Add profile (button in section header) | Opens Credential Profile editor dialog | Keep | Profiles / M1.5-done (T7: New Profile… in Settings) | `components/ProfilesTab.tsx:116` |
| List row: name, "default" badge on first, auth badge, username and port, session count; Edit, Clone, Delete | Reusable auth and connection settings; delete asks confirmation | Keep (Clone is new vs. modal) | Profiles / M1.5-done (T7: name, kind and user; Edit, Duplicate, Delete; no default badge or session count) | `components/ProfilesTab.tsx:134-153` |
| Editor: Profile name (text), Username (text) | Identity | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:451-475` |
| Editor: Auth Type (radio Password, Public Key) | Chooses secret fields | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:483` |
| Editor: Password (password text; blank keeps existing when editing) | Stored in vault | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:515` |
| Editor: Key path (text, ~/.ssh/id_ed25519), Key passphrase (password) | Key file reference and passphrase | Change (keys imported into vault; path stays for agent keys) | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:530-539` |
| Editor: Default Port (number, 22) | SSH port | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:554` |
| Editor: Keepalive Interval (seconds, default 30, 0 disables) | Keepalive packets | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:568` |
| Editor: Connection Timeout (seconds, default 30) | Connect timeout | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:582` |
| Editor: Default Jump (select: none, Sessions, Jump Hosts) | Default jump hop or session-as-jump | Keep | Profiles / M2-done (T5) | `components/ProfileEditorDialog.tsx:598-616` |
| Editor: Auto-Reconnect (toggle, default on), Reconnect Delay (seconds, default 5) | Reconnect on drop | Keep | Profiles / M2-done (T12) | `components/ProfileEditorDialog.tsx:646-660` |
| Editor: Scrollback Lines (number, default 10000) | Terminal history length | Keep | Profiles / M2-done (T1; moved from M1.5, a page of the paged profile editor) | `components/ProfileEditorDialog.tsx:666` |
| Editor: Local Echo (toggle, default off) | Echo typed characters locally | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:685` |
| Editor: CLI Flavor (select, default auto) | Drives paste preset, highlighting, guard | Drop (a profile spans devices of several flavours; later the session field went too, owner 2026-12-13) | Dropped | `components/ProfileEditorDialog.tsx:690` |
| Editor: Terminal Theme (select: Default or one of 12) | Per-profile theme | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:712` |
| Editor: Font Family (select), Font Size (slider 8-32, null = inherit) | Per-profile font | Keep | Profiles / M2-done (T1; moved from M1.5, with live preview in the open tabs of the sessions that inherit it) | `components/ProfileEditorDialog.tsx:730-760` |
| Editor: Auto Commands on Connect (list with text field, Add, remove) | Commands run after connect | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:773-827` |
| Editor: SNMP Community Strings (list with text field, Add, remove; existing ones hidden) | Communities for topology SNMP | Keep | Profiles / M3 (topology) | `components/ProfileEditorDialog.tsx:839-899` |
| Editor: Save (primary), Cancel/close with unsaved-changes guard | Persists profile | Keep | Profiles / M2-done (T1) | `components/ProfileEditorDialog.tsx:916` |
| Delete confirmation modal | Confirms profile delete | Keep | Profiles / M1.5-done (T7: the shared delete confirmation) | `components/ProfilesTab.tsx:174` |

#### 16.15.9 Jump Hosts tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Add jump host (button) | Opens New Jump Host modal | Keep | Jump hosts / M2-done (T5) | `components/JumpHostsTab.tsx:163,232` |
| Form: Name (text), Profile (select), Host (text), Port (number 1-65535, default 22), Through (optional jump host) | Bastion definition | Keep (chains up to 8 hops, per-hop host key prompt) | Jump hosts / M2-done (T5) | `components/JumpHostsTab.tsx:166-215` |
| Form: Create or Save, Cancel | Persists | Keep | Jump hosts / M2-done (T5) | `components/JumpHostsTab.tsx:218` |
| List row: name; Edit, Delete (confirm modal) | Manage jump hosts; selected on profile or session; delete refused when in use | Keep | Jump hosts / M2-done (T5) | `components/JumpHostsTab.tsx:258-278` |

#### 16.15.10 Tunnels tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| + New tunnel (button) | Opens Create Tunnel form | Change (remote forwards now work) | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:294` |
| Name (text), SSH Host (text), Port (number) | Tunnel host | Change | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:309-342` |
| Credential Profile (select) | Auth for the tunnel | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:355` |
| Jump (optional) (select: inherit from profile, Sessions, Jump Hosts) | Hop for the tunnel | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:365` |
| Forward Type (select: Local -L, Remote -R, Dynamic -D SOCKS5) | Forward kind | Change (remote supported) | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:401` |
| Local Port (number), Remote Host (text, default localhost), Remote Port (number); remote fields hidden for dynamic | Forward endpoints | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:418-442` |
| Bind address (default 127.0.0.1, non-loopback rejected) | Listen address | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:85,194` |
| Auto-start (checkbox), Auto-reconnect (checkbox), Max retries (number 0-100) | Start on launch; retry on drop | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:456-480` |
| Create Tunnel or Save Changes, Cancel | Persists | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:484` |
| List row: status dot, name; Start or Stop, Edit, Delete (confirm) | Runtime control of each tunnel | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:505-524` |
| Retry (button on load error) | Reloads list | Keep | Tunnels / M2-done (T9) | `components/SettingsTunnels.tsx:496` |

#### 16.15.11 Highlighting tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Highlight detected network identifiers (toggle, default on) | Underlines IPs, MACs, hostnames, ASNs; right-click for lookups | Change (hover enrichment popover; merged into the Enrichment switch, and the underline shows under the pointer) | M2-done (T4) | `components/SettingsHighlighting.tsx:704` |
| Warn on dangerous commands (toggle, default on) | Warning while typing reload, wr erase, shutdown; Enter opens confirmation with safe alternatives | Keep (command-safety warning, M2) | Security / M2-done (T2) | `components/SettingsHighlighting.tsx:714` |
| + Add rule (button) | New rule | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:736` |
| Search rules (search field), Filter by category (select, All Categories default) | Filters list | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:742-748` |
| Import Preset (button) | Modal listing presets (cisco, juniper, linux, network) with Select All and "Already exists" flags | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:756,1123` |
| Import from SecureCRT words.ini, Import from JSON (buttons/modals) | File imports with select-all and duplicate flags | Keep (SecureCRT importer in M2) | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:1222,1309` |
| Export (button) | Writes rules to JSON | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:765` |
| Rule list: grouped by category; badges Global, Session, Regex; enable state | Select a row to edit | Keep (per-session scope kept) | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:819-824` |
| Editor: Name (text) | Rule name | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:874` |
| Editor: Pattern (text), Regex (toggle) | Literal or regex | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:890` |
| Editor: Matching Options: Case Sensitive, Whole Word (checkboxes) | Match mode | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:922-942` |
| Editor: Colors FG, BG (color pickers) | Rule colors | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:949-959` |
| Editor: Text Style Bold, Italic, Underline (checkboxes) | Text attributes | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:970-996` |
| Editor: Category (select, default Custom), Priority (number, default 100) | Grouping and ordering | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:1005-1020` |
| Editor: Scope (radio Global or This session only), Enabled (checkbox) | Scope and on/off | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:1036-1069` |
| Editor: Test Pattern (text) | Live match preview on sample text | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:1075` |
| Save, Delete (confirm modal) | Persist or remove rule | Keep | Highlighting / M2-done (T3) | `components/SettingsHighlighting.tsx:1108` |

#### 16.15.12 Enrichment tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Enable hover enrichment (toggle, default on) | Master switch for hover popovers | Keep (key `enrichment.enabled`) | M2-done (T4) | `components/SettingsEnrichment.tsx:177` |
| Hover delay (select Instant, N ms; default 500) | Dwell time before popover; Ctrl or Cmd tap dismisses | Keep (key `enrichment.delay`: Instant, 250, 500, 1000, 2000 ms) | M2-done (T4) | `components/SettingsEnrichment.tsx:185` |
| Show AI Digest button (toggle, default off) | Adds AI summary button to popover | Change (via assistant popover, sanitized) | Enrichment / M3 | `components/SettingsEnrichment.tsx:199` |
| Backup: Export TOML, Import TOML... (buttons), Overwrite existing rows on import (toggle) | Export or import all matchers and sources | Drop (open question 11: with the custom matchers there is nothing to back up; the settings are in the settings table) | Dropped | `components/SettingsEnrichment.tsx:213-232` |
| Matchers list: Add, row with enable and edit | Token types recognized in output, each with assigned sources | Change (the nine built-in matchers, one enable switch each, keys `enrichment.matcher.<id>`; no Add or edit: open question 11) | M2-done (T4) | `components/SettingsEnrichment.tsx:250` |
| Matcher editor: Name, Priority, Description, Patterns (one regex per line), CLI flavors, Assigned sources, Test against sample text, Delete | Custom token matcher | Drop (open question 11: built-ins only) | Dropped | `components/SettingsEnrichment.tsx:510-580` |
| Sources list: per-source enable checkbox ("Use X for hover lookups") | Enables built-in lookups | Keep (five sources, keys `enrichment.source.<id>`: OUI vendor, address type, DNS, AS (Team Cymru, **off by default**: it sends the value to a third party), subnet) | M2-done (T4) | `components/SettingsEnrichment.tsx:302-339` |
| Source editor: Name, Kind (api_resource or builtin), Description, API resource, Method, Path template, Response unwrap, Test source, Picked fields (key, label, format), Live preview | Custom HTTP source through API Resources | Drop (API client dropped; NetBox is controller work) | Dropped | `components/SettingsEnrichment.tsx:692-814` |

#### 16.15.13 Security tab (vault)

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Status badge Unlocked or Locked; Lock Vault (button) | Shows state; locks vault | Keep (Vault menu lock M1-done) | Security / M1.5-done (T7: state, Lock Now, Unlock…) | `components/VaultSettings.tsx:272-280` |
| Create: Master Password, Confirm Password (password fields; no master yet) | Sets master password (old min 8; new design 12+) | Keep (12+ chars) | Security / M1-done (modal) | `components/VaultSettings.tsx:293-308` |
| Unlock: Master Password (password), Unlock Vault (button) | Unlocks vault | Keep | Security / M1-done (modal) | `components/VaultSettings.tsx:327,340` |
| Change Master Password: Current, New, Confirm New (password fields) | Re-encrypts everything under new key | Keep | Security / M1.5-done (T7: re-wraps the key; secrets are not re-encrypted) | `components/VaultSettings.tsx:356-393` |
| Touch ID Unlock: Enable (needs master password confirm), Enabled badge, Disable | Stores master password in OS keychain for biometric unlock | Change (OS key with ACL; macOS only) | Security / M1.5-done (T7: Remember on this device, the OS keychain device key on every OS where it exists) | `components/VaultSettings.tsx:421-445` |
| Wipe Vault (danger button, confirm) | Deletes all secrets and master password | Keep (wipe) | Security / M2-done (T14) | `components/VaultSettings.tsx:470` |
| (not in tab) Idle lock timeout and warning dialog | Auto-lock after idle with countdown | Keep; needs a setting for the timeout | Security / M1.5-done (T7: timeout setting, default 15 min; T8: the sidebar card says "Locks in N min" and, in the last 30 s, the status line counts down, "Vault locks in 24 s unless you type or click"; a warning dialog is not built, the status line is the warning) | `components/auth/AuthProvider.tsx:195` |
| (not in tab) Session Guard toggle and mode | See 16.15.2 | Change | Security / M2-done (T2) | `components/SettingsPanel.tsx:201` |

#### 16.15.14 Trusted Hosts tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Refresh (button) | Reloads list | Keep | Trusted hosts / M1.5-done (T7: the list reads again after every change; no button) | `components/HostKeysTab.tsx:128` |
| Purge All (danger button, confirm; shown when list not empty) | Removes all trusted keys | Keep (delete, clear all) | Trusted hosts / M1.5-done (T7: typed confirmation) | `components/HostKeysTab.tsx:137` |
| Filter by host, port, key type, fingerprint (search field) | Filters list; shows "Showing N of M" | Keep | Trusted hosts / M1.5-done (T8: a **Filter** field over the list matches host and port, key type and fingerprint; "No trusted host key matches the filter." when none does; no "Showing N of M") | `components/HostKeysTab.tsx:158` |
| Row: host:port, key type badge, fingerprint; Revoke (button) | Next connection re-prompts | Keep | Trusted hosts / M1.5-done (T7: Unpin… through the shared unpin dialog) | `components/HostKeysTab.tsx:168-183` |

#### 16.15.15 Recordings tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Filter by name or date (search field) | Filters list | Keep | Recordings / M2-done (T8) | `components/RecordingsTab.tsx:183` |
| Row: Play, Rename (inline text, Save, Cancel), Download .cast, Delete | Play opens player modal; Download is asciinema-compatible | Keep (playback in a terminal tab) | Recordings / M2-done (T8) | `components/RecordingsTab.tsx:191-245` |

#### 16.15.16 Session Logs tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Filter by name or date (search field) | Filters list | Keep | Logs / M2-done (T11) | `components/SessionLogsTab.tsx:167` |
| Row: name, date; View (modal), Download .log, Delete | Logs were stored as documents under Logs folder | Change (plain log files, not documents) | Logs / M2-done (T11): Open, Export… and Delete…; no View modal, the system app opens the file | `components/SessionLogsTab.tsx:175-210` |
| (gap) Log directory, naming, timestamps options | Not in old tab; Start Log is a tab action | Undecided | Logs / M2-done (T11): directory, format (plain, raw, HTML) and timestamps are settings | `components/SessionLogging.tsx` |

#### 16.15.17 Layouts tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Filter by name or shape (search field) | Filters saved layouts | Change (saved window layouts stay) | General / M2-done (T14) | `components/LayoutsTab.tsx:143` |
| Row: name, updated date; Rename (inline, Save, Cancel), Delete | Layouts are saved from the tab-group menu and loaded there | Change | General / M2-done (T14) | `components/LayoutsTab.tsx:151-181` |

#### 16.15.18 Snippets tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| + New snippet (button): Name (text), Command (text), Save, Cancel | Global command snippets usable in all sessions (standalone only) | Keep | M1.5-done | `components/SnippetsSettingsTab.tsx:113-150` |
| Row: Edit, Delete (confirm) | Manage snippets | Keep | M1.5-done | `components/SnippetsSettingsTab.tsx:189-194` |

#### 16.15.19 Integrations tab (kept parts)

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Import sessions from a file: Import... (button) | JSON or CSV import | Keep | M2-done (T15): File menu and sidebar menus; JSON 2.0 or CSV, the old 1.0 JSON is read. | `components/IntegrationsTab.tsx:832` |
| Import from SecureCRT: Import... (button) | Reads SecureCRT export | Keep (importers M2) | General / M2-done (T16) | `components/IntegrationsTab.tsx:835` |
| Export sessions to a file: Export... (button) | JSON or CSV export | Keep | M2-done (T15): File menu: Export Sessions as JSON… and as CSV…. | `components/IntegrationsTab.tsx:838` |
| Backup and Seed: Database Location (path text, Browse, open folder) | Show or move the database location | Change (one data directory per OS) | M2-done (T15): shown read-only with Show in Finder, Explorer or Files; moving it is dropped. | `components/IntegrationsTab.tsx:850-870` |
| Export database (radio Full backup with secrets or Shareable seed without secrets) | Two export kinds | Keep | M2-done (T15): Export Backup… and Export Seed… are two buttons, not radios. | `components/IntegrationsTab.tsx:880-890` |
| Import database... (button) | Replaces current data after backup; restart applies | Keep | M2-done (T15): staged, applied at the next start after a `store.db.bak-<stamp>` copy. | `components/IntegrationsTab.tsx:897` |
| Factory reset... (danger button) | Wipes all data after backup | Keep | M2-done (T15): typed "factory reset"; stages an empty database, the current one is backed up at the next start. | `components/IntegrationsTab.tsx:900` |
| (gap) Importers for PuTTY, OpenSSH config, old NetStacks app | Not in old app; M2 plan | Keep (new) | General / M2-done (T16, T17) | n/a |

#### 16.15.20 AI tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Providers: per-provider enable toggle (Anthropic, OpenAI, Ollama, OpenRouter, LiteLLM, custom), status badge (Configured, Testing, Connected, Error) | Choose enabled providers and a default | Keep (controller manages them in enterprise) | AI / M3-done (T4) | `components/AISettingsTab.tsx:1249-1307` |
| Provider: API Key (password, remove), Base URL (text) | Key stored in vault; endpoint | Keep (key as `Secret`) | AI / M3-done (T4) | `components/AISettingsTab.tsx:1319-1350` |
| Custom provider: API Format (select: OpenAI Compatible, Gemini / Vertex AI, Anthropic on Vertex AI), Model Name, Authentication (API Key or OAuth2), Token URL, Client ID, Custom Headers | Custom endpoint config | Keep, narrowed (OpenAI-compatible only, API key and custom headers; no Gemini, Vertex or OAuth2, owner 2026-12-13) | AI / M3-done (T4) | `components/AISettingsTab.tsx:1395-1490` |
| Provider: Models list (move up makes default, move down, remove, add, refresh from provider, Available Models), Max Tokens (number) | Model list and token cap | Keep | AI / M3-done (T4) | `components/AISettingsTab.tsx:1499-1640` |
| Provider: Set as default, Save buttons (default needs key) | Persist provider | Keep | AI / M3-done (T4) | `components/AISettingsTab.tsx:1669-1677` |
| AI Automation: Command Autocomplete (toggle, default on) | Suggest commands as you type, 300 ms pause | Undecided (assistant only proposes; autocomplete not in docs) | AI / M3 | `components/AISettingsTab.tsx:1715` |
| AI Automation: Next Step Suggestions (toggle, default on) | Follow-up command suggestions | Undecided | AI / M3 | `components/AISettingsTab.tsx:1722` |
| AI Automation: Show AI Reasoning (toggle, default off) | Folded Thinking block | Keep | AI / M3 | `components/AISettingsTab.tsx:1730` |
| AI Automation: Contextual Ask AI help (toggle, default on) | Ask AI buttons on setup areas | Drop (no per-setting AI helpers) | Dropped | `components/AISettingsTab.tsx:1740` |
| AI Automation: Allow AI to edit topologies (toggle, default off) | Structural topology edits by AI | Drop (assistant only proposes) | Dropped | `components/AISettingsTab.tsx:1750` |
| AI Automation: AI Terminal Mode (toggle, allows write_file, edit_file, patch_file) | File tools on devices | Drop (no file tools) | Dropped | `components/AISettingsTab.tsx:1761` |
| AI Automation: AI Configuration Mode (toggle, master password, 300 s) | Unlocks config changes | Drop (docs/00 §8) | Dropped | `components/AISettingsTab.tsx:1782` |
| Context: Max Conversation Messages (number, default 20, 0 unlimited) | History cap | Keep | AI / M3 | `components/AISettingsTab.tsx:1847` |
| Context: Live Workspace Context (toggle, default on) | Sends terminal scrollback with each request | Change (sanitized, user-visible) | AI / M3 | `components/AISettingsTab.tsx:1860` |
| Context: Include Editor Content (toggle) | Sends editor file | Drop (no editors) | Dropped | `components/AISettingsTab.tsx:1869` |
| Context: Terminal Scrollback Lines (number 20-1000, default 200) | Lines included | Keep | AI / M3 | `components/AISettingsTab.tsx:1876` |
| AI Agents: Model override (text), Temperature (0-1), Max Tokens, Max Iterations, System Prompt pointer | Background ReAct agents | Drop (agents dropped) | Dropped | `components/AISettingsTab.tsx:1900-1954` |
| Token Usage: totals (Total, Input, Output, Requests), per-provider rows with Reset | Counts tokens since start | Undecided (propose Keep) | AI / M3-done (T4) | `components/AISettingsTab.tsx:1960-2016` |
| AI Tools: Permission mode (select), Mode names (text x2), per-tool and per-category enable toggles | Autonomy modes and tool allow list | Drop (only "propose" mode) | Dropped | `components/AISettingsTab.tsx:2032-2126` |
| Bash Command Deny List (text field, add, remove) | Blocks AI bash commands | Drop (no bash tool) | Dropped | `components/AISettingsTab.tsx:2164` |
| AI Overlord: Provider (select), Model (text) | Watcher agent that flags issues | Drop (background agents dropped) | Dropped | `components/AISettingsTab.tsx:2218` |
| AI Data Security: Mandatory patterns (19, read only), Organization rules (admin managed) | Sanitizer status | Keep (shown in popover and here) | AI / M3-done (T4) | `components/AISettingsTab.tsx:2255-2292` |
| Optional Redaction toggles: IPv4, IPv6, MAC, Hostnames/FQDNs, Usernames | Extra scrubbing | Keep | AI / M3-done (T4) | `components/AISettingsTab.tsx:2301-2319` |
| Custom Redaction Patterns (name, regex, replacement, add, remove) | User sanitizer rules | Keep | AI / M3-done (T4) | `components/AISettingsTab.tsx:2321-2380` |
| Allowlist (strings never redacted) | Sanitizer exceptions | Keep | AI / M3-done (T4) | `components/AISettingsTab.tsx:2382` |

#### 16.15.21 AI Engineer tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Empty state: open AI assistant to onboard, or create manually | No profile yet | Change | AI / M3 | `components/AIEngineerSettingsTab.tsx:181` |
| Identity: AI Name (text) | Name the assistant goes by | Keep | AI / M3 | `components/AIEngineerSettingsTab.tsx:229` |
| Knowledge Packs: per-pack checkboxes, ordered loading until budget full | Vendor and domain context | Keep (system-prompt context only) | AI / M3 | `components/AIEngineerSettingsTab.tsx:248-313` |
| Expertise: Certification Perspective (select, default vendor-neutral), Environment Type (select, default production) | Profile selects | Keep | AI / M3 | `components/AIEngineerSettingsTab.tsx:329-330` |
| Behavior: Verbosity (default balanced), Risk Tolerance (default conservative), Troubleshooting Method (default top-down), Experience Level (default mid), Syntax Style (default full) (selects) | Tone and depth | Keep | AI / M3 | `components/AIEngineerSettingsTab.tsx:336-340` |
| Communication Style (text) | Free-text personality notes | Keep | AI / M3 | `components/AIEngineerSettingsTab.tsx:342` |
| Custom Safety Rules (text list, add, remove) | Extra rules on top of built-ins | Keep | AI / M3 | `components/AIEngineerSettingsTab.tsx:364-400` |
| Reset Profile (danger button) | Clears profile; onboarding restarts | Keep | AI / M3 | `components/AIEngineerSettingsTab.tsx:417` |
| Enterprise mode: shows connection profile selector instead | Enterprise has no local engineer profile tab | Change | Controllers / M5 | `components/SettingsPanel.tsx:622` |

#### 16.15.22 Prompts tab

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| AI Mode Prompts: row per mode (Auto Pilot, Overlord names), Edit, Copy | System prompt each mode starts from | Drop (modes dropped) | Dropped | `components/PromptsSettingsTab.tsx:445,400-410` |
| Task Prompts (discovery, topology, scripts, workspaces) with Edit and Copy | System prompts for specialized tasks | Undecided (propose Drop for scripts and workspaces; topology and discovery prompts Keep) | AI / M3 | `components/PromptsSettingsTab.tsx:451` |
| Your Prompts: + New (button), row with favorite star, Edit, Delete | Quick prompts; favorites first | Keep (quick prompts stay) | AI / M3 | `components/PromptsSettingsTab.tsx:458-437` |
| Prompt editor modal: Name (text), Prompt (textarea), Add to favorites (checkbox), Save | Edits a quick prompt | Keep | AI / M3 | `components/PromptsSettingsTab.tsx:537-576` |

#### 16.15.23 Enterprise tab (controller connection)

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Controller URL (text, https://controller.example.com:3000; Connect or Change button) | Switches the app to enterprise mode; restart applies | Change (controller profiles, sign-in in new design) | Controllers / M5 | `components/SettingsConnection.tsx:160-175` |
| TLS Certificate: status badge, CA Fingerprint (SHA-256), Install CA Certificate (button) | Trust a controller CA | Change (pin fingerprint per profile with a prompt) | Controllers / M5 | `components/SettingsConnection.tsx:192-219` |
| Switch to Standalone (button) | Disconnect and restart in standalone mode | Change (switch profile, no restart) | Controllers / M5 | `components/SettingsConnection.tsx:255` |
| Standalone promo panel: NetStacks Enterprise feature list | Marketing text | Drop | Dropped | `components/SettingsPanel.tsx:725-760` |

#### 16.15.24 Account tab (enterprise only)

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Your Account: Username, Auth Provider (read only), Sign Out (danger button) | Shows signed-in user | Keep | Controllers / M5 | `components/SettingsPanel.tsx:775-790` |
| My Profiles: Default connection profile (select, Auto), profile list with Default and Selected badges | Choose identity for connections | Keep (credential picker, M5) | Controllers / M5 | `components/EnterpriseProfilesTab.tsx:217-264` |
| Auth methods for selected profile: Add auth method (Type select, Username, Secret, Host, Port), Reveal (asks reason, audited), Delete (confirm) | Controller-held credentials | Change (laptop never holds device secrets; reveal policy per controller) | Controllers / M5 | `components/EnterpriseProfilesTab.tsx:285-400` |
| SSH Certificate Authentication: Status, Expires, Public Key | Short-lived SSH cert status | Keep (docs/00 §7 certificates) | Controllers / M5 | `components/SettingsPanel.tsx:793,820-830` |

#### 16.15.25 Terminal themes (12) and app themes

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Terminal themes: NetStacks Light, Default Dark, Monokai, Dracula, Solarized Dark, Solarized Light, Nord, Gruvbox Dark, Cisco Blue, Matrix Green, Retro Amber, SunNight | The 12 built-in colour themes (id default = Default Dark); chosen globally, per profile, per session | Keep (same list) | Terminal / M1.5-done (T7) | `lib/terminalThemes.ts:12-312` |
| Custom terminal theme (colors merged over a base theme) | `buildCustomTheme` for user colors; no editor seen in Settings | Keep (custom themes as JSON) | Terminal / M1.5-done (T7): a JSON text area over a base theme | `lib/terminalThemes.ts:345-353` |
| App themes: System (default), Light, Light (Deep), Dark | `data-theme`; Deep adds `data-theme-variant="deep"` | Change (light, dark, system follow; Deep not in docs) | Appearance / M1.5-done (T7): System, Light and Dark; Light (Deep) was never built | `lib/appTheme.ts:9-47` |
| Status bar themes: VS Code Blue, Dark, Minimal, Custom | Bar color scheme | Drop (see 16.15.3) | Dropped | `api/statusBarSettings.ts:70-93` |

#### 16.15.26 Dropped settings areas

| Item | Old behaviour | Verdict | Target | Source |
|---|---|---|---|---|
| Custom Actions tab | Terminal right-click actions (static or on detected value) bound to commands, scripts or quick actions; Name, Action Type, Command, Script, Quick Action, When to Show, Detection Types, Regex | Drop (scripts and quick actions dropped) | Dropped | `components/CustomCommandsSettingsTab.tsx:515,282-458` |
| Documents tab (Auto-save Locations) | Category and folder per document source | Drop (documents dropped) | Dropped | `components/SettingsDocuments.tsx:66` |
| Workspaces tab (Workspace Defaults) and Git Accounts | New workspace defaults, GitHub and GitLab accounts | Drop (workspaces and git dropped) | Dropped | `components/WorkspaceSettingsTab.tsx:107`, `components/GitAccountsSettingsTab.tsx:173` |
| Troubleshooting tab | Inactivity Timeout (min), Auto-save on Timeout, Capture AI Conversations for AI troubleshooting sessions | Drop (documents and agents dropped) | Dropped | `components/SettingsTroubleshooting.tsx:87-112` |
| Integrations: NetBox Sources | Add, Sync, Edit, Delete NetBox instances importing devices as sessions | Keep (owner, 2026-12-13: "we need this integration"; NetBox only, not LibreNMS) | M3.5 | `components/IntegrationsTab.tsx:649` |
| Integrations: LibreNMS Sources | Name, API resource, Test, Edit, Delete | Drop | Dropped | `components/IntegrationsTab.tsx:693` |
| Integrations: NetStacks-Crawler Sources | Name, API resource, Test, Edit, Delete | Drop (crawler retired, D-023) | Dropped | `components/IntegrationsTab.tsx:759` |
| Integrations: Email Notifications (SMTP) | SMTP host, port, username, password, from email, from name | Drop (SMTP goes with email tool; docs/00 §7) | Dropped | `components/SmtpSettingsSection.tsx:224-308` |
| Backup History (Config Backups) | Config backups, diff, timeline, notes (opened from device views, not a settings tab) | Drop (config management dropped) | Dropped | `components/BackupHistoryTab.tsx:440` |
| Enrichment: API-resource sources and TOML backup | Custom HTTP sources | Drop (see 16.15.12); the built-in Crawler and NetBox sources were added read-only (T4 addendum, `docs/11`) | Dropped | `components/SettingsEnrichment.tsx:692` |
| AI Agents, AI Tools, Bash Deny List, AI Overlord, AI Config Mode, AI Terminal Mode, topology edit | See 16.15.20 | Drop | Dropped | `components/AISettingsTab.tsx:1700-2230` |
| Re-run Setup Wizard, Editor Font Size, Sidebar Navigation List, GPU rendering, AI Panel Pinned, Sidebar Overlay, Hot Edges, Scratchpad and Quick Calls and Quick Look status items | Misc General options | Drop | Dropped | `components/SettingsPanel.tsx:233-261`, `components/PanelSettings.tsx:64-84` |

