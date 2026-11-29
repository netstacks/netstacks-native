# 00. Feature inventory: netstacks-terminal 0.3.7 → native client

> Status: draft 2026-11-29. Source: a read of the netstacks-terminal repository at commit `f3d2a9f` (2026-11-13), its docs, `agent/src`, `frontend/src`, `pacts/terminal-controller.json` and `api-audit/mapping_master.csv`. The old app is a feature list, not code to port (ADR proposal in `docs/07-adr-proposals.md`).

## 1. How to read this document

Every behaviour of the old app is listed once with a verdict:

- **Keep**: the same user outcome in the native client.
- **Change**: the outcome stays but the mechanism or the shape changes; the note says how.
- **Drop**: not built; the note says why. Owner review is needed where a drop removes a user-facing capability (D-003 applies only to the controller's web UI, but the same discipline is used here).

The **Standalone** and **Enterprise** columns say which backend serves it (`docs/01-architecture.md` §3). `Local` is the in-process backend; `Controller` is the HTTPS/WebSocket client. "cap" means the feature appears only when the controller's capabilities endpoint advertises it (T-04). "n/a" means the feature has no meaning in that mode.

The old app's shape worth remembering: a React webview talking over loopback HTTPS and WebSocket to a Rust sidecar (Axum, sqlx/SQLite, russh 0.55), with a bearer token in an environment variable and `?token=` query strings on every WebSocket. None of that transport exists in the native client; the UI calls the backend trait directly.

## 2. Sessions and tabs

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Saved sessions with folders, drag reorder | SQLite `sessions`, `folders`; `SessionPanel.tsx` | Keep | Local | Controller (`/session-definitions`, gap G-01) | Host, port, protocol, credential profile or override, jump, CLI flavour, theme, font, scrollback, auto-reconnect, console fields. |
| Quick Connect | `QuickConnectDialog.tsx`; `WsQuery.profile_id` | Keep | Local | Controller | A modal (D-085). |
| Tab kinds: terminal, SFTP, topology, settings, AI chat | `App.tsx` tab union of 18 kinds | Change | Local | Controller | Only terminal, SFTP, topology and settings are tabs. Documents, scripts, MOP, API client, incidents, scratchpad, agent-run and workspace tabs are dropped (see §12). AI is a popover, not a tab (UI direction). |
| Split panes (4 layouts, drag to edge) | `App.tsx` split state | Keep | Local | Controller | Horizontal, vertical, 2+1, 1+2. |
| Tab groups and saved layouts | `GroupsPanel.tsx`, `LayoutsTab.tsx` | Change | Local | n/a | Saved window layouts stay; "groups" fold into folders of saved sessions. |
| Tab restore on relaunch (disconnected) | `lib/tabRestore.ts`, localStorage | Keep | Local | Controller (per profile) | Restored terminals reconnect only on user action. |
| Popout terminal windows | `PopoutTerminal.tsx` | Keep | Local | Controller | Native multi-window; a tab can be dragged out to its own window. |
| Auto-reconnect with countdown overlay | `ReconnectOverlay.tsx` | Keep | Local | Controller | Countdown, Reconnect now, Cancel, Disable. |
| Multi-send / broadcast to many sessions | `useMultiSend.tsx`, `POST /api/bulk-command` | Keep | Local | cap `terminal.bulk` | Confirmation modal lists the targets. |
| Session sharing, read-only viewer | `ShareSessionDialog.tsx`, `/ws/shared?share=` | Change | n/a | cap `terminal.share` | Controller-brokered only; the share token moves to the WebSocket handshake (T-02). |
| Dirty-tab guard | `dirtyTabsStore.ts` | Drop | — | — | Only document and script tabs were dirty; both are dropped. |

## 3. Terminal emulation

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| xterm.js 6 with WebGL, fit, search, web links | `Terminal.tsx` | Change | Local | Controller | Replaced by `alacritty_terminal` fed from the connection (decision in `docs/01-architecture.md` §6). Same outcomes: 256 and true colour, scrollback, mouse modes, OSC 8 links, bracketed paste, kitty keyboard. |
| Local shell PTY tab | `terminal.rs` (`portable-pty`), `type=local` | Keep | Local | n/a | Spawned with a cleared environment as today. |
| Session recording (asciicast) and playback | `RecordingPlayer.tsx`, `/recordings*` | Keep | Local | cap `terminal.recordings` | Playback in a terminal tab. |
| Session logging to file | `SessionLogging.tsx`, `/terminals/:id/log/*` | Keep | Local | Local file; controller audit separately | The log file is written by the client in both modes. |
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
| Bulk exec pool | `ssh/exec_pool.rs` | Keep | Local | cap `terminal.bulk` | Used by multi-send only (AI tools no longer execute, §8). |

## 5. Telnet, console and serial

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Telnet with ECHO, SGA, TTYPE, NAWS negotiation | `telnet.rs` | Keep | Local | Controller policy (gap G-02) | Own ~300-line negotiator (decision in `docs/01` §6). Prompt-detected credential injection stays opt-in. |
| Out-of-band console through a terminal server (SSH or Telnet to a port, wake CR) | `console-access-design.md`, `type=console` | Keep | Local | Controller | Console pill in the tab. |
| Physical serial port | none | Change (add) | Local | n/a | `serialport` crate; baud, parity, flow control; port picker. The old product had no real serial. |

## 6. SFTP

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Browser: ls, download, upload, mkdir, rm, rename, stat | `sftp.rs`, `SftpPanel.tsx` | Keep | Local (russh-sftp 4) | cap `terminal.sftp` (gap G-03) | Native drag and drop in and out; inline rename; copy path. |
| Open remote file in Monaco | `SftpEditorTab.tsx` | Change | Local | cap | Open with the system editor and re-upload on save; no embedded code editor. |
| Streaming upload with no body limit | `sftp.rs` | Keep | Local | Controller | No HTTP in the way any more. |

## 7. Credentials and vault

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| Master password (12+), unlock, lock, change, wipe | `providers/local.rs:2860-3250` | Keep | Local | n/a (controller vault) | Scheme in `docs/03-security.md` §2. |
| Flat key: one Argon2id key, one salt copied into every AES-GCM blob | `netstacks-credential-vault` crate | Change | Local | — | Key hierarchy with a wrapped data key; migration importer reads the old blobs (`docs/03` §2.6). |
| Five failed unlocks, 60 s cooldown; idle lock | `local.rs`, `useIdleTimeout.ts` | Keep | Local | — | |
| Touch ID unlock storing the raw master password in Keychain without an ACL | `biometric.rs` | Change | Local (macOS) | — | The OS keychain holds a wrapping key, not the password, through the `keyring` crate; biometric gating is v2 (needs platform code). |
| Credential profiles (password, key path, passphrase, SNMP communities, auto commands, jump) | `credential_profiles`, `profile_credentials` | Keep | Local | Controller profiles (`/profiles/accessible`, gap G-04) | |
| Mapped keys with encrypted command | `mapped_keys` | Keep | Local | Controller | |
| Secure notes (encrypted documents) | `documents.encrypted_content` | Drop | — | — | Documents are dropped (§12); notes belong to a password manager. |
| API keys for AI providers, SMTP, NetBox | `api_keys` | Change | Local | n/a | AI provider keys only; SMTP and NetBox go with their features. |
| Private key files referenced by path | `sessions.key_path` | Change | Local | — | Keys are imported into the vault; a path reference stays available for agent-managed keys. |
| SSH certificate auth signed by the controller | `cert_manager.rs` | Change | n/a | Controller (gap G-05) | Only if the controller re-implements its SSH CA (plan §5 port item); until then hidden by capability. |
| SecureCRT import | `SecureCRTImportDialog.tsx` | Keep | Local | — | Add PuTTY and OpenSSH config import; MobaXterm and Xshell are v2 candidates. |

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
| Store in the user's `~/.ssh/known_hosts`, rewritten in full, `host:port` form, comments lost | `ssh/host_keys.rs:445` | Change | Local | Controller | Own SQLite table; optional one-way import from `known_hosts`. Never write the user's OpenSSH file. |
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
| NetBox, LibreNMS, crawler imports | `netbox_sources`, `librenms_sources`, `netstacks_crawler_sources` | Drop | — | — | The crawler is retired (D-023); NetBox and LibreNMS are controller connector work (D-020), not a laptop feature. |
| Traceroute dialog | `TracerouteDialog.tsx` | Keep | Local | n/a | Runs on the device through the session, not on the laptop. |

## 11. Settings, themes, clipboard, search

| Feature | Old implementation | Verdict | Standalone | Enterprise | Notes |
|---|---|---|---|---|---|
| 24 settings tabs | `lib/settingsTabs.ts` | Change | Local | Controller (per profile) | Settings is a window with a left list (per skin): General, Terminal, Appearance, Keyboard, Profiles, Jump hosts, Tunnels, Highlighting, Enrichment, Security, Trusted hosts, Recordings, Logs, Clipboard, Controllers, AI. |
| App themes system, light, light-deep, dark | `appTheme.ts` | Change | Local | Controller | Light and dark from the ADR-0013 tokens plus system follow (`docs/06-ui.md`). |
| 12 terminal colour themes plus custom | `terminalThemes.ts` | Keep | Local | Controller | Same list; custom themes as JSON. |
| macOS vibrancy and Windows Mica | Tauri window effects | Change | Local | Controller | Only where the toolkit offers it as a window option (`docs/02`). |
| Clipboard history with provenance, retention, pinning, credential scrubbing | `components/clip/*` | Keep | Local | Controller | Scrubbed with the sanitizer's credentials-only mode before storage. |
| Paste hygiene presets and multi-line paste confirm | `clipTransforms.ts`, `PastePreview.tsx` | Keep | Local | Controller | Modal at two or more lines. |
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
| Backup and shareable seed (`VACUUM INTO`, secrets stripped) | `db_backup.rs` | Keep | Local | n/a | Same two export kinds; import staged and swapped at next start. |
| Sessions JSON and CSV export | frontend | Keep | Local | Controller | |
| Tracing with URI logging off to hide tokens | `main.rs` | Change | Local | Controller | No tokens in URIs exist; logs redact through typed secrets (`docs/03` §3). |
| No telemetry | — | Keep | — | — | Stays that way. |
| Native menu bar on macOS only; HTML menu elsewhere | `src-tauri/main.rs` | Change | Local | Controller | Native menus on every platform the toolkit supports; the gap list is in `docs/02`. |
| No tray, no notifications | — | Change | Local | Controller | OS notifications for disconnects and finished transfers where the toolkit exposes them; tray is v2. |
| Window state restore (main window only) | `tauri-plugin-window-state` | Keep | Local | Controller | Every window. |
| Two data directories (`netstacks/`, `net.netstacks.Terminal/`) | `dirs` crate | Change | Local | Controller | One directory per OS (`docs/01` §8). |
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
