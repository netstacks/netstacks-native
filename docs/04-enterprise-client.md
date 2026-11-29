# 04. Enterprise client

> Status: draft 2026-11-29. The native client against NetStacks Enterprise's `/api/v1` as specified in `docs/netrace/specifications/02-http-api.md` ("spec 02") and `04-authentication-authorization-secrets.md` ("spec 04"), with the terminal track T-01..T-05 of `25-netstacks-delivery-plan.md` §6. The controller is read-only input here; the gaps in §6 are proposals for its lead session (`docs/07-adr-proposals.md`).

## 1. Principles

1. **One app.** Enterprise mode is a second backend (`docs/01` §3), not a second UI. The Local backend keeps working while signed in.
2. **Types from the contract.** Every request and response is a `netstacks_contracts::http` type; every operation's access metadata comes from `netstacks_contracts::operations`. No hand-written shape.
3. **The controller decides.** Permissions, policy, audit and credentials stay on the controller. The client shows what the capabilities and permissions allow and never infers more.
4. **Hidden, not stubbed.** A feature the controller does not advertise is absent from menus and toolbars for that backend's tabs.
5. **No secrets to the laptop.** Device credentials never leave the controller (§4). Controller session material lives in memory only.

## 2. Resource map per feature

Routes exist today in `contracts/openapi.json` unless marked **gap**. "Perm" is the permission the operation requires (spec 04 §6).

| Client feature | Operation(s) | Perm | Notes |
|---|---|---|---|
| Sign in, sign out, session state | `POST /prelogin`, `POST /sessions`, `GET /sessions/current`, `POST /sessions/current/refresh`, `DELETE /sessions/current` | — | spec 02 §3; flow in §3 below. |
| Org switch (platform admins) | `PUT /sessions/current/active-organization` | `platform.admin` | Rotates tokens; the client drops its client token and streams and re-mints (§3.4). |
| Capabilities | **gap G-00** `GET /capabilities` | session | T-04. Until it exists the client derives capabilities from `SessionInfo.permissions` and the operations the contract lists. |
| Device catalogue (sidebar) | `GET /devices`, `GET /devices/{id}`, `GET /sites`, `GET /device-groups` | `inventory.read` | Cursor paging (spec 02 §1); `/devices` lands with P01-10. |
| Saved sessions and folders | **gap G-01a** `/terminal-session-definitions` | `terminal.definitions.*` | Per-user and shared definitions with a folder tree; the old `/session-definitions` family has no equivalent. |
| Open an interactive terminal to a device | **gap G-01** `POST /terminal-sessions`, `GET /terminal-sessions/{id}`, `POST /terminal-sessions/{id}/close`, WebSocket `/terminal-sessions/{id}/stream` | `terminal.open` | Brokered PTY relay (§4). P-NS-08 port item. |
| Telnet and console targets through the controller | **gap G-02** `TerminalTarget.protocol: ssh | telnet`, console `{host, port}` | `terminal.open` | Same relay; the controller's command policy applies regardless of protocol. |
| SFTP to a device | **gap G-03** `/terminal-sessions/{id}/sftp/*` (list, stat, download, upload, rename, mkdir, remove) | `terminal.sftp` | Over the same brokered connection; uploads stream. P-NS-20. |
| Credential profiles to pick from | `GET /credentials` (metadata only), assignments via `POST /credential-assignments` | `credentials.read-metadata` | The client shows name, kind, username, `secretConfigured`; never a secret. **gap G-04**: a `credentials.use-for-terminal` grant, so an operator may use a credential without reading metadata of all. |
| Host keys | `GET /host-keys?address=&port=`, `POST /host-keys`, `POST /host-key-unpins` | `discovery.read`, `discovery.write` | Shown in Trusted hosts for the controller backend. The relay reports `host-key.unknown` as a session event (§4.3). |
| Topology (read) | `GET /network-snapshots`, `GET /network-snapshots/{id}/nodes`, `/edges`, `/topology-query`, `GET /topology-views` | `topology.read` | Phase 03 routes; client draws with the ADR-0014 grammar. |
| Topology views (write) | `/topology-views` create and update with revision | `topology.views.write` | Same optimistic-revision rules. |
| Launch discovery | `POST /discovery-jobs`, `GET /discovery-jobs/{id}`, `GET /discovery-jobs/{id}/targets` | `discovery.execute`, `discovery.read` | A modal with the definition picker; progress in a popover. |
| Credential validation (test a profile) | `POST /credential-validations`, `GET /credential-validations/{id}` | `credentials.validate` | |
| AI assistant | **gap G-06** `POST /assistant/completions` (streaming) with controller-side sanitizer status | `assistant.use` | Until then the assistant is a Local-backend feature only, with the client's own sanitizer. |
| Enrichment lookups | **gap G-07** `GET /lookups/{oui|dns|asn}` | `inventory.read` | Optional; the client can do OUI locally from its bundled table. |
| Recordings | **gap G-08** recordings as observation batches: `GET /terminal-sessions/{id}/recording` | `terminal.recordings.read` | The relay records; the client plays back. |
| Session sharing (read-only viewer) | **gap G-09** `POST /terminal-sessions/{id}/shares` → viewer joins the stream read-only | `terminal.share` | Low priority; v1 hides it unless advertised. |
| Bulk send | **gap G-10** `POST /terminal-sessions/bulk-input` | `terminal.bulk` | Each line still passes policy per session. |
| Audit of my sessions | `GET /sessions` (own), later `/audit` | `audit.read` | Shown in Settings → Controllers → Activity. |

Spec 02 §16A's `/device-console-sessions` is **not** used by the terminal: the Device Console is command-oriented with no keystroke channel (spec 19 §11, "No raw terminal keystroke channel is required") and the web UI's own feature. The interactive relay is the separate P-NS-08 port item that the plan reserves for the terminal track.

## 3. Authentication (T-02)

### 3.1 Why the web flow does not fit as is

Spec 02 §3 makes the session a cookie, protects mutations with a CSRF header, and treats a request whose `Sec-Fetch-Site` is anything but `same-origin` as carrying no session. A native client is not a browser: it sends no `Sec-Fetch-*` headers, has no origin, and can set arbitrary headers on a WebSocket handshake (which browsers cannot, which is why web clients fall back to cookies or query strings). The plan's T-02 asks for "short-lived bearer tokens minted from a session, and WebSocket authentication without query-string tokens". The design below does exactly that and changes nothing for the web UI.

### 3.2 Flow

```
client                                   controller
  │ POST /api/v1/prelogin                   │  (rate-limited per address; sets __Host-netstacks_prelogin; body csrfToken)
  │ POST /api/v1/sessions                   │  X-Netstacks-CSRF: <prelogin csrf>, X-Netstacks-Client: terminal/<ver>
  │   {organization, username, password}    │  201 SessionView; Set-Cookie __Host-netstacks_session, __Host-netstacks_csrf
  │ POST /api/v1/sessions/current/client-tokens   (gap G-11)  cookie + CSRF header
  │   {audience: "api", ttl: 900}           │  201 {token, expiresAt, audience}
  │ every later call: Authorization: Bearer <client token>; no cookie, no CSRF header needed
  │ before expiresAt - 60 s: mint again (cookie + CSRF, which the in-memory jar still holds)
  │ WebSocket handshake: Authorization: Bearer <client token with audience "stream">
```

- **The session is the long-lived credential** (idle and absolute expiry from `SessionInfo`). The client keeps the two cookies in an in-memory jar per profile; nothing is written to disk. The `X-Netstacks-Client` header lets the controller apply the native-client rule (G-11): a request with `Authorization: Bearer` and no cookie is authenticated by the client token and needs no CSRF (there is no browser ambient credential to forge). Requests that carry the cookie keep every web rule, including `Sec-Fetch-Site`; the native client does not send cookies on ordinary calls.
- **Client tokens** are 32 random bytes, base64url, stored hashed (SHA-256, like session tokens, spec 04 §1), bound to the session id and its permission epoch, with `audience` `api` or `stream` and a TTL of 15 minutes (`stream` tokens 60 seconds, single-use, consumed by the handshake). Revoking or expiring the session revokes its client tokens. Minting is a CSRF-protected mutation on the session, audited as `session.client-token.mint` with the audience, never the token.
- **Expected-org header.** Every mutation carries `X-Netstacks-Expected-Org` with the profile's active org id (spec 02 §1A), so a platform administrator's org switch in another client cannot land a write in the wrong org.
- **Password-change-required** (`SessionInfo.passwordChangeRequired`) opens the change-password modal; until done the client calls only the allowed operations (`operations::OneTimePassword::Allowed`).

### 3.3 Why not the alternatives

- *Session token in the body for native clients:* breaks "session token is cookie only" (spec 02 §3) and would make the long-lived credential travel on every request.
- *Query-string tokens on the WebSocket:* excluded by P-NS-03 and T-02; they land in proxy logs.
- *First-frame authentication on the WebSocket:* works, but the handshake header is simpler, standard, and lets the controller refuse before upgrading. Kept as an option if a customer proxy strips `Authorization` on upgrades (evidence first).
- *Refresh tokens:* the controller has none by design; the session's idle extension (`POST /sessions/current/refresh`) is the refresh.

### 3.4 Profiles, switching, offline and expiry

- A **controller profile** is `{id, display name, url, organization slug, username, pinned certificate fingerprint?, last signed in}` in `store.db`. No password is stored (the vault reserves a record kind, unused in v1).
- Several profiles can be signed in at once; each has its own client, jar, tokens, capability set and sidebar section. Tabs are tagged with the profile. **Switching** is choosing a different section, not a global mode. Signing out of a profile closes its streams and its tabs' connections (the tabs keep scrollback, read-only, with a Sign in action).
- **Org switch** (platform administrators): `PUT /sessions/current/active-organization` rotates the session and CSRF tokens and bumps the permission epoch, so the client discards its client tokens and open streams for that profile (the controller closes them, spec 04 §6A), re-reads `SessionView`, re-mints, and reloads the catalogue. Open brokered terminals end with a clear reason: "Your organization changed."
- **Idle and absolute expiry.** The client reads `idleExpiresAt` and `absoluteExpiresAt`, shows a countdown in the profile header when under five minutes, and extends idle with `POST /sessions/current/refresh` only on user activity in that profile's tabs (never on a timer, matching the web rule). At expiry (`SESSION_EXPIRED` or a `401`) the profile moves to `Expired`; brokered terminals close with the reason; the sidebar catalogue stays visible read-only with its "as of" time; one Sign in modal re-runs the flow and reopens nothing automatically.
- **Unreachable** (connection error, 503 `DEPENDENCY_UNAVAILABLE`): the profile shows `Unreachable since`, open streams reconnect with backoff only if the relay offers resumption (G-01 asks for a 60 s resumable window), otherwise the tab shows Closed with Reconnect. Nothing is resubmitted automatically (UX spec §3).
- **Offline start:** profiles are listed with their cached catalogue (devices, sites, definitions; never credentials) and a Sign in action; the Local backend is unaffected.

### 3.5 Transport trust

TLS via rustls with the system roots; a self-signed controller is accepted only after the certificate modal and is pinned per profile (`docs/03` §6). `http://` is refused.

## 4. Where the interactive session runs

### 4.1 Options

| | Direct from the laptop | Brokered by the controller (relay) |
|---|---|---|
| Credentials | Must be released to the laptop (`credentials.reveal`, off by default and never for switched admins, spec 04 §6). Plaintext in laptop memory and in reach of same-user malware. | Stay in the controller; the relay opens the device session with the org's credential and host-key store (spec 02 §5). |
| Policy | Only a client-side filter the user controls. | The console policy engine (spec 19 §9: allow and deny grammar, deny wins, re-evaluated immediately before send) applied per line of the PTY stream, plus `terminal.open` permission and target scope (platform denylist, private-address rule, spec 02 §6). |
| Audit | Client-side log only; nothing in the org's audit chain. | Session request, connect, ready, every submitted line, close and revoke in the org's audit chain; the byte stream recorded as an observation batch under retention. |
| Reachability | The laptop must reach every device network. | The controller's workers already reach the devices for discovery. |
| Host keys | Laptop store. | Org store, with pins, first-use audit and unpins honoured in handshake. |
| Latency and failure | One hop. | Two hops; a controller restart ends sessions (mitigated by the resumable window). |
| Controller work | Credential reveal endpoint, nothing else. | P-NS-08 and P-NS-20 relay: a new resource and a WebSocket. |

### 4.2 Recommendation

**Brokered.** The controller already has the SSH runtime, credential vault, host-key store, deny-first policy engine and audit chains, and the plan's port items P-NS-08 and P-NS-20 are reserved exactly for this. Direct sessions would need credential exposure to the laptop, which spec 04 refuses to ordinary roles, and would leave device interaction out of the org's audit. Direct SSH remains what it is today: the Local backend with the user's own credentials, for the user's own devices.

### 4.3 The relay (gap G-01) in enough detail to build the client

- `POST /terminal-sessions` `{deviceId | target: {address, port, protocol}, credentialId?, terminal: {cols, rows, term: "xterm-256color"}, reason?}` → 201 `TerminalSession {id, state, deviceId, policyRevision, streamPath, expiresAt}`; `202` is not used: the relay connects while the client opens the stream, and connection progress arrives as events. Permission `terminal.open`; `terminal.adhoc-target` for a raw address. The address passes the same scope rules as a discovery target.
- `GET /terminal-sessions/{id}/stream` upgrades to a WebSocket (handshake `Authorization: Bearer <stream token>`). Frames: binary, first byte a type: `0x01` output bytes, `0x02` input bytes, `0x03` resize `{cols u16, rows u16}`, `0x04` event (JSON `TerminalSessionEvent`: `connecting`, `host-key` `{fingerprint, keyType, status: unknown|changed|trusted}`, `authenticated`, `ready`, `policy-held {line, rule}`, `policy-denied {line, rule}`, `recording {batchId}`, `expiring {at}`, `closed {reason}`), `0x05` ping, `0x06` pong. The type byte is the only framing; everything is contract-typed through `netstacks-contracts::events`.
- Policy at the line boundary: the relay buffers the input line (it sees echo state), evaluates the deny grammar at Enter, and either forwards, **holds** (`policy-held`: the client shows the Guard modal with Proceed only when the user holds `terminal.override`) or **denies** (`policy-denied`: the line is dropped and the client shows the rule). Control characters that are not part of a line (Ctrl-C, Ctrl-Z, arrows, tab) pass through.
- State machine as spec 19 §10, with `resumable` for 60 s after a stream loss so a laptop network blip does not end the device session. Idle expiry 15 min and absolute 60 min defaults, org-settable.
- `POST /terminal-sessions/{id}/close` idempotent; `GET /terminal-sessions` lists the caller's own and, with `terminal.revoke`, the org's, with `DELETE` as revoke.
- Recording: the relay stores output as an observation batch item (`sha256`, truncation explicit) and reports its id; playback needs `terminal.recordings.read` and `observations.content.read` for the bytes.
- SFTP (G-03) rides on the same `TerminalSession` as sub-resources with streaming bodies, so the device connection is opened once and audited once.

## 5. Capabilities (T-04)

`GET /api/v1/capabilities` (G-00) returns a contract-typed `Capabilities {version, features: [FeatureFlag], limits: {maxTerminalSessions, maxBulkTargets, streamResumeSeconds}}`, where `FeatureFlag` is a closed enum in the contract (`terminal.sessions`, `terminal.sftp`, `terminal.telnet`, `terminal.recordings`, `terminal.share`, `terminal.bulk`, `assistant`, `topology.read`, `topology.views`, `discovery`). The client intersects it with `SessionInfo.permissions` to build the `Capabilities` set of `docs/01` §3. A flag the client does not know is ignored; a flag the controller does not list hides the feature. Until G-00 exists, the client treats the controller as serving only what the contract lists operations for and the session permits; the sidebar says "Controller version does not advertise terminal sessions" with nothing clickable rather than a disabled stub.

## 6. Gaps the controller must add

| Gap | What | Depends on | Suggested item |
|---|---|---|---|
| G-00 | `GET /capabilities` with a closed `FeatureFlag` enum and limits | — | T-04 |
| G-01 | Interactive terminal relay: `/terminal-sessions` resource, stream WebSocket, events in `asyncapi.json`, line-boundary policy, resumable window, recording as observations, permissions `terminal.open`, `terminal.adhoc-target`, `terminal.override`, `terminal.revoke`, `terminal.recordings.read` | P01-10 devices, P01-18 policy engine, P01-06 credentials per target | T-03 (P-NS-08) |
| G-01a | Terminal session definitions and folders (per user, shareable) | G-01 | T-03 |
| G-02 | Telnet and console targets in the relay | G-01 | T-03 |
| G-03 | SFTP sub-resources on a terminal session | G-01 | T-03 (P-NS-20) |
| G-04 | `credentials.use-for-terminal` grant separate from `credentials.read-metadata` | — | T-03 |
| G-05 | SSH CA client certificates for the laptop (the old `cert_manager` flow) | the controller SSH CA port item | not needed while sessions are brokered (§4); v2 only if direct sessions are ever allowed |
| G-06 | Controller-side assistant endpoint with sanitizer status | AI port item (plan §5) | after T-03 |
| G-07 | Lookup endpoints (optional) | — | optional |
| G-08 | Recording retrieval | G-01 | T-03 |
| G-09 | Read-only session shares | G-01 | v2 |
| G-10 | Bulk input to many sessions | G-01 | v2 |
| G-11 | Native-client rule and `POST /sessions/current/client-tokens` (audiences `api`, `stream`), hashed storage, audit, revocation with the session | — | T-02 |
| G-12 | `X-Netstacks-Client` header recorded in session rows (`clientKind`) so administrators can see terminal sessions in `GET /sessions` | — | T-02 |

Consumer contract tests (T-03): the client repository runs its `nsn-backend-controller` tests against the pinned `contracts/openapi.json` examples, and the controller's CI runs the same tests as a provider check so a shape change fails there first.

## 7. Error mapping

| Controller code | Client behaviour |
|---|---|
| `AUTHENTICATION_REQUIRED`, `SESSION_EXPIRED` | Profile → `Expired`; close that profile's streams; Sign in action. |
| `PERMISSION_DENIED` | The feature disappears for this profile; a status line explains once. |
| `ORG_CONTEXT_CHANGED` | Re-read session, re-mint, reload catalogue, close brokered terminals with the reason. |
| `REVISION_CONFLICT` | Reload the resource and re-open the dialog with the new revision. |
| `RATE_LIMITED` | Wait `retryAfterSeconds`; show the wait. |
| `DEPENDENCY_UNAVAILABLE` | Profile → `Unreachable`; retry with backoff for reads only. |
| `RESOURCE_NOT_FOUND` on a device the sidebar lists | Drop it from the cache and say it changed. |
| `VALIDATION_FAILED` | Field errors to the field by `path`; the dialog stays open. |
| Unknown code | Show `code` and `correlationId`; never a bare 500. |
