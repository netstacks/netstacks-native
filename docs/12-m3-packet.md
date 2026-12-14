# 12. M3 work packet: Assistant and topology

> **Status, 2026-12-13: shelved (owner).** Work stopped part-way through M3 (`docs/05` §1 status says why).
> - **Built and gated:** T1, T2, T3 and T10.
> - **Merged as they stood:** T4 (Settings > AI) and T11 (layout and export). Their agents were stopped mid-task, before review and before their gallery and docs were finished. They pass the four gates, but their status paragraphs below may describe more than was done. Treat them as unreviewed.
> - **Not started:** T5 to T9 and T12 to T17. A popover start for T5 was discarded.
> - **The AI direction this packet describes is superseded.** The owner wants agentic AI. If work resumes, the ideas to start from are in `docs/design/agent-tools-note.md`, and the old app's agent system is described in `docs/design/old-agent-inventory.md`.

> **Status, 2026-12-13: approved, M3 is under way.** The owner approved this packet ("move yes") on 2026-12-13 and answered every open question on 2026-12-13; the answers are in "Owner decisions" and no question is open. M2's code is complete on `main` (`docs/11`) and sits at its stop line, waiting for the owner's Mac check (`./terminal-dev.sh --pull`); M3 does not wait for it.
>
> This packet turns M3 of `docs/05` §1 into tasks. The goal is **an assistant that proposes and never executes, and a network map that NetStacks discovers and draw.io edits**. Two owner directions shape it:
> - The assistant never sends a command to a device. It proposes, and the user presses Enter (`docs/03` §4).
> - **Topology (owner, 2026-12-13):** "use something off the shelf and open source; I do not want to reinvent the wheel on topology diagrams." NetStacks therefore owns the data, discovers it, lays it out and exports it to draw.io. It does not build a diagram editor. `docs/05` §1's "Topology canvas 2D with import and export, annotations, layouts" is replaced by this design (see "Topology design" below); the `docs/05` M3 row is edited in place with this packet.
>
> The rows are the M3 rows of `docs/00` §16 (219 of them: 184 in §§16.1 to 16.14 and 35 in §16.15; two inline-autocomplete rows come back from Dropped, see T8) and the §§7, 8 and 10 rows named per task. 182 rows are built, and 37 move to Dropped because draw.io is the editor. Every row is assigned once (coverage note below).
>
> Rules carried from `docs/09`, `docs/10` and `docs/11`:
> - One branch per task.
> - Each task passes the four gates, then is fast-forwarded into `main` and pushed. There are no pull requests (`CLAUDE.md`).
> - The owner checks the macOS UI on their Mac with `./terminal-dev.sh --pull`.

## Stop line

**Stop after M3-T17, once the owner has checked M3 on their Mac.** Do not start M4 (`docs/05` §1): packaging, signing, `nsn-update`, the soak run, the budget measurements and the screen-reader audit. Do not start M5 or M6: controller profiles and the controller assistant (G-06). If a task seems to need one of them, record the need in the task's commit message and here, and stop.

If a task cannot be done as specified, merge what is done, record here what is blocked and why, and stop (`CLAUDE.md`).

## State, 2026-12-13

`main` holds M2 (T1 to T19) and the CLI-flavour removal (migration 16, `SCHEMA_VERSION` 16). What M3 starts from:

- **`nsn-ai`** holds `scrub_credentials`: rules 1 to 15 of `docs/03` §4.3, `RULESET_VERSION` 1, and a corpus test (`crates/nsn-ai/tests/corpus.rs`). It depends on `regex` only. No provider, no HTTP, no context assembly, no classifier.
- **`nsn-backend`** has the `Assistant` and `TopologyService` traits and `nsn-core` has their types (`AssistantRequest`, `AssistantContext`, `CommandProposal`, `SanitizedRequest`, `TopologySnapshot`, `TopologyView`, `DiscoveryRequest`). `Backend::assistant()` and `Backend::topology()` return `None` for Local, and nothing implements either. They are skeletons written for the controller's shape; M3-T3 and M3-T10 revise them in place where the local design needs it, and record that in `docs/01` §3 as "M3-Tn decisions".
- **Capabilities** `ASSISTANT`, `TOPOLOGY_EDIT` and `TOPOLOGY_LIVE` exist (`crates/nsn-core/src/capabilities.rs`). Local does not set them yet.
- **Vault.** `RecordKind::ApiKey` (`api-key`) exists. The NetStacks importer (M2-T17) already writes the old app's AI keys as `api-key` records under the old `key_type` as the record id: `ai.anthropic`, `ai.openai`, `ai.openrouter`, `ai.litellm`, `ai.custom` (`crates/nsn-backend-local/src/netstacks/apply_rest.rs`, `api_keys`). It also writes each profile's SNMP communities as `{profile}:snmp-communities` (a JSON array). M3 reads those ids as they are; it adds no second scheme and **adds nothing to the importer** (owner, 2026-12-13: "None from old Tauri").
- **`reqwest` 0.12** is a workspace dependency (rustls, native roots, `json`), used today by the enrichment integrations in `nsn-backend-local`. `hickory-resolver`, `regex`, `serde_json`, `resvg` 0.49 and `usvg` 0.49 (through GPUI), `quick-xml`, `flate2` and `base64` are in the lockfile. No `openssl` or `native-tls` crate is.
- **`BulkExec`** (M2-T12) runs a command over its own connection and exec channel per target, with the target's credential profile, jump chain and trusted host keys, and never asks the user anything. Discovery reuses that path (M3-T15).
- **Schema** is at version 16. M3's migrations start at 17.
- **GPUI at the pin** (`9fa23a0`) has `canvas`, `PathBuilder` (stroke and `dash_array`), `Window::paint_path`, `paint_quad`, `paint_image` and `RenderImage`, and `App::open_with_system` and `App::reveal_path`. Its `svg()` element renders an SVG as a one-colour alpha mask (`docs/02` §7, M1-T8c), so it cannot draw a coloured map; see the preview decision below.
- **This host (`torqlaptop`)** has `snmpd`, `snmpget` and `snmpwalk` (net-snmp) and `mtr`. It has no `ollama`, `traceroute`, `xdotool` or `xvfb-run` on `PATH`; the M2 smoke tools come from `nix-shell`. T17 checks each before relying on it.
- The CI and build-environment notes of `docs/11` (State) still apply: CI is down until the owner checks the Actions spending limit, `cargo deny` runs as `nix-shell -p cargo-deny --run 'cargo deny check'`, and builds use `~/.cache/nsn-targets/<task>`.

## Topology design (owner decision, 2026-12-13: option "A + B")

NetStacks discovers and owns the data. draw.io edits it. The pieces:

1. **Model, kept in the file.** Discovery (SNMP LLDP and CDP, CLI neighbours, traceroute) builds a topology of devices and links with **stable ids** (`ns-dev-<uuid>` and `ns-link-<uuid>`, assigned once and never reused), interface names on both ends, a device kind, an address, an optional saved-session link and the time each was last seen. **There is no topology data in the database** (owner, 2026-12-13): all of it is attributes on the cells of a `.drawio` file, and the file is the source of truth.
2. **Layout** with an off-the-shelf pure-Rust crate (`layout-rs` first, `rust-sugiyama` as the fallback; dependency table). No Graphviz binary, no process. It places devices only when they have no position in the file yet.
3. **Export** to the native draw.io file (uncompressed `.drawio`, `mxfile` and `mxGraphModel`), with draw.io's own network and Cisco shape styles chosen by device kind, link labels with interface names, and NetStacks metadata as cell attributes. Also **SVG** and **PNG**.
4. **Open in draw.io:** hand the file to the system with `App::open_with_system`. The user edits it in the draw.io desktop app, which is open source (Apache-2.0) and installed separately. The files live in one folder, `<data directory>/topologies/`; the library is that folder's listing.
5. **Re-discovery merges into the file.** NetStacks parses the existing `.drawio`, keeps the user's positions, styles, extra shapes and annotations for cells whose ids match, adds new devices and links near their neighbours, and marks vanished ones (dashed and greyed, plus an attribute) instead of deleting them.
6. **In-app preview, read-only.** A topology tab renders the map: pan, zoom, select, tooltips, a device list, "last discovered", and status colours from the SNMP poll. Double-click a node to connect to its session. There is no in-app diagram editor, annotation tool, layout editor or 3D view; the rows that asked for them move to Dropped (listed in M3-T12's out-of-scope note and in "Rows moved", below).
7. **Import.** Opening a `.drawio` file that NetStacks made, or one the user edited, shows it in the preview and links cells back to sessions and devices where ids match.

What stays out: a webview or any JavaScript (`CLAUDE.md`; embedding draw.io in a webview was considered and refused because it breaks the no-webview rule), an in-app copy of draw.io's editor, and a draw.io account or cloud service. NetStacks never calls diagrams.net.

## Ground rules

Everything in the ground rules of `docs/09`, `docs/10` and `docs/11` applies. In short, with what M3 adds:

- **Binding docs.** `CLAUDE.md` and the binding docs apply. In particular:
  - `#![forbid(unsafe_code)]` in every crate, including the new ones.
  - No dead code, placeholders or stubbed features. A feature a backend cannot serve is hidden by capability: the assistant on a tab whose backend has no `ASSISTANT`, the topology tab for a backend without topology.
  - `Secret<T>` for every secret, and nothing secret on the UI thread except user input. API keys and SNMP communities resolve inside the runtime.
  - No platform code of ours. "Open in draw.io" is `App::open_with_system`; reveal is `App::reveal_path`. Anything that needs more (a registered file type, asking the OS which app handles `.drawio`) is a `docs/05` §5 v2 item; say so instead of building it.
  - No JavaScript, no webview, no sidecar, no IPC, no localhost server of ours. Connecting out to an Ollama server that the user runs on `localhost` is a client connection, not a server of ours.
- **Worktree and target directory.** Each task gets its own git worktree and its own `CARGO_TARGET_DIR` under `~/.cache/nsn-targets/<task>`, for example `~/.cache/nsn-targets/m3-t5`. Pass `-j3` to every cargo command.
- **The four gates,** run locally before merging:
  - `cargo fmt --check`
  - `cargo clippy --all-targets -j3 -- -D warnings` (pedantic on)
  - `cargo test -j3`
  - `cargo deny check`
- **CI is part of done.** After each push to `main`, check the GitHub Actions run on Linux, macOS and Windows (`gh run list`, `gh run view --log-failed`). Fix a red run before the next task merges. While CI is down (`docs/11` State), record each task's local gate results in its commit and treat macOS and Windows as unproven.
- **Tests.**
  - GPUI tests are deterministic (`#[gpui::test]`): no real threads, sockets, UDP, DNS or HTTP. They use fakes: a fake `Assistant`, a fake `TopologyService`, a fake SNMP agent source, paused time.
  - Real I/O is tested at the crate level or in a plain `#[test]`:
    - provider clients against in-process fake servers on a loopback TCP listener that speak the real wire format (SSE, NDJSON, JSON errors, slow and cut streams);
    - the SNMP client against an in-process UDP agent that answers GET, GETNEXT and GETBULK;
    - `.drawio` fixtures: one real draw.io export per fixture, and files edited by hand.
  - Tests against real servers run only with `NSN_SMOKE=1`, and T17 runs them: `snmpd` from net-snmp for the SNMP client, Ollama if the host has it, and the draw.io desktop app if the owner has it installed.
- **The corpus gate.** The sanitizer's corpus test is a merge gate with zero misses (`docs/03` §8). Any task that changes `nsn-ai`'s rules, or adds a field that reaches a provider, adds corpus forms for it in the same task.
- **No path from model output to a device.** An architecture test asserts it (M3-T7): `nsn-ai` and the `Assistant` trait do not depend on, name or receive `TerminalHandle`, `TermInput` or any session input sender, whether the proposal came as a marked block or as a provider tool call. A proposal reaches a terminal only when the user clicks its chip, and then only through the snippet path (typed at the prompt, never with Return, and the Paste review modal for more than one line).
- **No provider call without a user action, unless the owner's opt-in is on.** Settings > AI > **Background suggestions** (T8) is off by default; with it off, a test proves no typing, command, prompt or timer sends anything to a provider. With it on, requests take the same sanitizer path, show in Preview, count in token usage and show a status indicator.
- **No topology data in the database** (owner, 2026-12-13). Topologies are `.drawio` files in `<data directory>/topologies/` (T10); a test asserts no topology row reaches SQLite.
- **Visual checks.** A task that changes what the window shows adds its scenes to `crates/nsn-ui/examples/skin_gallery.rs`. Capture every scene on all three skins (`macos`, `windows`, `gnome`), dark and `--light`, under `xvfb-run` with `LIBGL_ALWAYS_SOFTWARE=1`, and look at the captures. Label every capture "Linux, Xvfb, llvmpipe". The owner's Mac is the check for macOS.
- **One shared component system** (`CLAUDE.md`, `docs/06` §10). Dialogs, popovers, menus, forms, lists and buttons come from `nsn-ui::widgets`. New controls (a rich-text message block, a chat composer, a zoomable image surface) are added once as shared widgets, never built inside a feature. The source-scan test in `crates/nsn-ui/tests/components.rs` covers every new module.
- **Follow platform conventions, never reinvent** (owner, 2026-11-30). Where a platform has a convention, follow it per skin. Record any per-skin chord in `docs/06` §4.
- **Old-app behaviour, cited per row.** Follow the old app's behaviour (`docs/00` §16 Source column, and the files each task names under `~/netstacks-terminal`, read-only). Where we deliberately differ, record why in the §16 row. A row built in M3 reads `M3-done (Tn)` in its Target cell; T17 adds the value to the legend.
- **Provenance of copied text.** The old app is AGPL-3.0 and this repository is Apache-2.0. Knowledge packs, prompt texts, sanitizer patterns, parser fixtures and device-kind tables are copied as data with their source file and commit cited beside them, as M2 did for highlight presets. The owner holds the copyright of both the old app and this repository (owner decision, 2026-12-13: copying is approved; each copied file still cites its source commit).
- **Logging only through `nsn_log`.** No prompt, reply, terminal text, API key, community string or address from a lookup reaches a log. A trace may name a provider id, a status class, a token count and a duration. Provider error text passes `scrub_credentials` before it is shown or logged.
- **Settings.** Every new setting is one declaration in the settings registry (`docs/01` §3). New sections: AI (pages Providers, Context, Data security, Engineer, Prompts) and Topology. A section whose backend does not serve it is not listed.
- **Visibility rule** (`docs/10`). An action, menu item, field or panel appears only when it works. A setting whose behaviour arrives in a later task arrives with that task.
- **Schema.** Migrations are appended from 17, and no task edits an earlier one. A task that adds tables or columns adds one migration; when two tasks race, the one that merges second renumbers on rebase.
- **Backend surfaces.** A new surface is an optional sub-service that defaults to `None`. Record it in `docs/01` §3 as "M3-Tn decisions".
- **Secrets and the canary.** Every new secret path resolves inside the runtime and is added to `crates/nsn-backend-local/tests/canary.rs` in its task (`docs/03` §3): API keys (in request headers, error bodies, previews and conversations), SNMP communities and SNMPv3 keys (in requests, errors, exports and the `.drawio` file), the known-secret match, and device output that carries a marker through context assembly. M2 left "API keys" for this milestone.
- **Dependencies.** Only those in the table below, recorded in `docs/01` §6 by the task that adds them. Any other dependency needs a written reason in the commit and an entry in `docs/01` §6.
- **Docs in place.** Update these as each task is built: `docs/00` §16 rows and §§7, 8 and 10; `docs/01` §3 and §6 (and §2's crate table for `nsn-topology` and `nsn-snmp`); `docs/03` §3, §4 and §7 (what leaves the machine); `docs/06` §6, §7 and §10; `docs/02` §7 for GPUI limits found; `docs/05` §1.

## Dependency decisions for M3

"In `docs/01` §6" says whether the binding architecture already names the crate. Every row is approved or decided (owner, 2026-12-13). Facts from crates.io were read on 2026-12-13; anything marked "check" was not inspected, because the crate is not in `~/.cargo/registry` on this host.

| Need | Crate or source | Version line | Licence | Why | In `docs/01` §6 | Decision |
|---|---|---|---|---|---|---|
| SNMP client | `snmp2` | 0.5.3 (the old app used 0.4.14), features `tokio` and `crypto-rust`, plus `v3` | MIT OR Apache-2.0 | v1, v2c and **v3** client, async on tokio, with GET, GETNEXT, GETBULK and walks. `crypto-rust` selects RustCrypto (`md-5`, `sha1`, `sha2`, `aes`, `des`, `hmac`, `cbc`, `cfb-mode`; most are already in the lockfile) and **not** `openssl`. Updated 2026-11-02, 1.5 M downloads, one `asn1-rs` dependency that is already in the lockfile. The old app ran it for v2c (`agent/Cargo.toml:109`, `agent/src/snmp/mod.rs`). | No: new §6 entry | **Approved (owner, 2026-12-13): `snmp2`, behind `nsn-snmp`'s trait.** Evidence below the table. Check at T14 start: its behaviour on a non-increasing OID in a walk, its v3 USM discovery and time-window handling against `snmpd`, its `unsafe` use, and that it never logs a community. |
| SNMP client, alternative | `netstacks-device-snmp` from the controller repository (a `git` dependency pinned by `rev`, Apache-2.0) | the pin | Apache-2.0 | Bounded GET and walks with a deadline, a row limit, an answer budget and a `WalkEnd` verdict; communities wiped on drop. Its dependencies (`tokio`, `getrandom`, `zeroize`) are already ours. **v1 and v2c only: SNMPv3 "lands with P01-05"** (`src/lib.rs`), so it does not meet `docs/00` §10's "v2c/v3". It would need a `deny.toml` `allow-git` entry for the controller repository and CI access to it. | No | Not used (owner chose `snmp2`, 2026-12-13). Reconsider when P01-05 lands: its bounded walk is better than `snmp2`'s, and `nsn-snmp` hides the choice behind one trait. |
| SNMP client, rejected | `csnmp` 0.6.0 (CC0-1.0, v2c only, last release 2024-01) and `rasn-snmp` 0.30 (message types only, no transport) | — | CC0-1.0 is refused by `deny.toml` | | n/a | Rejected. |
| HTTP client for providers | `reqwest` (existing workspace dependency) | 0.12, features `rustls-tls-native-roots` and `json` as now | MIT OR Apache-2.0 | `docs/01` §6.6 names it for the controller. It is already in the app for enrichment. Providers use `Response::chunk()`, so the `stream` feature is not needed. TLS is `rustls` with the OS roots; the lockfile has no `openssl` or `native-tls`. | Yes, §6.6 | Approved (owner, 2026-12-13): `nsn-ai` depends on it. This ends the claim "the one HTTP client is the optional enrichment" (`docs/05` §1 M2 exit evidence); T2 rewrites that sentence and `docs/03` §7's list of what leaves the machine. |
| SSE and NDJSON parsing | none: our own incremental parsers in `nsn-ai` | — | — | About 150 lines each, tested against split chunks. `eventsource-stream` and `reqwest-eventsource` add dependencies and a reconnect policy we must not have (a retry would resend a prompt). | No: record in §6 | Own (T2). |
| Provider request and reply types | none: our own `serde` types for the fields used | — | — | Vendor SDK crates bring their own HTTP stacks and API surface we do not use. | n/a | Own (T2). |
| Message rendering | `pulldown-cmark` | 0.13 (0.13.6 on 2026-10-30) | MIT | Replies are Markdown with code fences. The parser is pure Rust, 157 KB. Rendering is a new shared widget (`widgets::RichText`) over its events: paragraphs, lists, headings as bold, fenced code with a Copy button, inline code, emphasis. Raw HTML is shown as text. Links open only through the modifier-click path of `docs/03` §7. | No: new §6 entry | Approved (owner, 2026-12-13). Not in the lockfile today. The alternative is plain text with fences split by hand, which reads poorly for lists. |
| Regex for the sanitizer | `regex` (existing in `nsn-ai`) | 1 | MIT OR Apache-2.0 | Linear-time matching, so a user's custom pattern cannot cause catastrophic backtracking. A compile size limit is set. It has no look-around or back-references; the rule table already avoids them. | Yes, §6.8 | Existing. |
| Topology layout | **`rust-sugiyama`** (the T10 spike rejected `layout-rs` 0.1.3: 5 s for 500 nodes, `docs/01` §6.13) | 0.4.0 | MIT | A Graphviz-dot-style layered layout in pure Rust, no `dot` binary, one optional dependency (`log`). 44 KB. Last release 2025-04-24, about 20 months ago, so maintenance is the risk. Check in the T10 spike: whether node and edge positions can be read without its SVG backend, how it handles cycles, disconnected components and 500 nodes, and its issue tracker. | No: new §6 entry | Approved (owner, 2026-12-13): `layout-rs`, confirmed by a one-day spike at the start of T10 (the layout runs in T11, the spike comes first so a failure is known early). Fallback `rust-sugiyama` 0.4.0 (MIT, 2025-09, depends on `petgraph`, returns coordinates directly; check). If neither works on a 300-node fixture, our own layered layout (the old one is 295 lines for four layouts, `frontend/src/lib/topologyLayout.ts`). Rejected: `petgraph` alone (no layout) and Graphviz (an external process). Force-directed and circular layouts are not shipped: draw.io's Arrange menu has them. |
| draw.io and SVG writing, and draw.io reading | `quick-xml` | 0.41 (in the lockfile) or 0.42 (current) | MIT | One crate reads and writes XML events, so the merge keeps every element and attribute it does not understand (`roxmltree` is read-only and `xmlwriter` is write-only). The merge works on a small element tree built from its events. | No: record in §6 | Approved (T11). |
| Reading compressed draw.io pages | `flate2` and `base64` (both in the lockfile; `flate2` through `russh`) | as locked | MIT OR Apache-2.0 | draw.io can save a page compressed (base64 of raw deflate of the URL-encoded XML). NetStacks reads that form and always writes the uncompressed one. | No: record | Approved (T13). |
| Rasterising the map (preview, PNG export) | `resvg` and `tiny-skia`, as direct dependencies | 0.49 and 0.12, the lockfile versions | MPL-2.0 (resvg) and BSD-3-Clause (tiny-skia); both allowed by `deny.toml` | Already compiled into the app through GPUI. The preview renders our SVG to a `tiny_skia::Pixmap` and paints it as a GPUI `RenderImage`; PNG export encodes the same pixmap. GPUI's own `svg()` is a one-colour mask and cannot show a coloured map. Check at T12 start: that `usvg`'s `text` feature and system fonts are on in the lockfile build, else labels are drawn by GPUI over the image. | No: record | Approved (owner, 2026-12-13). |
| Canvas drawing in GPUI | none: nothing needed | — | — | The preview needs no canvas element of its own: it is an image plus GPUI overlays (selection ring, status chip, hover). `PathBuilder` and `canvas` at the pin remain available if a later need arises. | n/a | None. |
| SVG and `.drawio` shape tables | none: data tables in `nsn-topology` | — | — | Device kind to draw.io style (`mxgraph.cisco.*`, `mxgraph.networks.*`), copied from draw.io's sidebar definitions and checked against a real export; the file and commit are cited beside the table. | n/a | Own (T11). |
| CDP, LLDP and traceroute text parsers | none: our own, on `regex` | — | — | Ports of `agent/src/discovery/cli_neighbors.rs` and `frontend/src/lib/tracerouteParser.ts`. | n/a | Own (T15, T16). |
| Knowledge packs and prompts | none: text files in `crates/nsn-ai/data/`, included with `include_str!` | — | AGPL-3.0 source; the owner's copyright | About 15 KB across ten packs (`agent/src/ai/knowledge_packs/*.rs`). | n/a | Own (T9). Copying approved (owner, 2026-12-13); each file cites its source commit. |

**SNMP evidence.** The decision `docs/05` asked for is made on three facts.
1. The controller's crate is well built (bounded walks, wiped communities, 2 931 lines with a 1 364-line test file) and is usable as a `git` dependency, but it has no SNMPv3, and `docs/00` §10 promises v2c and v3.
2. `snmp2` 0.5 has v3 with pure-Rust crypto, is current, and is the crate the old app ran in production.
3. Neither is in `~/.cargo/registry` here, so T14 starts by reading `snmp2`'s source for the four checks in the table.

`nsn-snmp` wraps the choice behind its own small trait (GET, bounded walk, interface counters, system info), so changing the crate later touches one file. The bounds the controller's crate has (a deadline, a row limit, a non-increasing-OID stop, a response budget) are written in `nsn-snmp` over whatever the client returns.

## Order

```
Wave A (parallel):   T1 sanitizer and corpus gate   T2 provider clients and streaming
                     T10 topology model, store and library
Wave B (after A):    T3 assistant service in the Local backend (T1, T2)
                     T11 layout and export (T10)
Wave C:              T4 Settings > AI (T3)      T5 assistant popover (T3)
                     T13 draw.io round trip and import (T11)
Wave D:              T6 context and terminal entry points (T5)   T7 proposals (T5)
                     T9 engineer profile, packs, quick prompts (T4, T5)
                     T8 background suggestions (T7 proposals path, T6 entry points)
                     T12 topology tab: preview, cards, menus (T11, T13, T6)
Wave E:              T14 SNMP and live status (T12)   T15 discovery (T12, T14)
                     T16 traceroute (T12)
Wave F:              T17 exit evidence and the owner's check (all)
```

T1, T2 and T10 are the risky foundations: the corpus gate, streaming against three wire formats, and the stable-id model that every later topology task relies on. The new crates `nsn-topology` (model, ids, layout, the `.drawio` and SVG writers, the merge, the CDP, LLDP and traceroute parsers; no GPUI) and `nsn-snmp` are added by T10 and T14, with their rows in `docs/01` §2.

## M3-T1. Sanitizer and the corpus gate

**Rows:** `docs/00` §8 "Sanitizing decorator on every provider call" and "Sanitization test endpoint" (the engine half; the popover's Preview is T5). No §16 row closes here; the §16.15.20 data-security rows close in T4, on this engine.

**Old app:**
- `agent/src/ai/sanitizer.rs:26-63` (`SanitizationConfig`, `credentials_only`);
- `:234-356` (mandatory patterns), `:357-421` (optional), `:422-434` (custom);
- `:162-219` (apply, allowlist);
- `:491-532` (identity terms, structured fields), `:533-586` (`sanitize_chat_request`);
- `:748` (`test_sanitization`).

**Scope:**
- **Finish `docs/03` §4.3 in `nsn-ai`.** Rule 16, the **known-secret match**, is new: `KnownSecrets` is a set of byte strings (passwords, key passphrases, communities, API keys) that the runtime registers when it resolves a secret for an open session and removes when the session closes or the vault locks. Matching is byte for byte, also on the common transformations a device echo can make (the secret split by a line wrap, with a trailing CR, or JSON-escaped). Entries are `Zeroizing` and never printed.
- **Optional rules**, off by default, per user: IPv4 and IPv6, MAC (colon, dash and Cisco dotted), hostnames including prompt hostnames and the open sessions' names, usernames. Each replaces with a stable placeholder inside one request (`[IP-1]`, `[HOST-2]`), so the model can still say "the first address"; the map lives only for that request and is never stored. Deliberate difference: the old app used one fixed word per kind.
- **Custom patterns** (name, regex, replacement) and the **allowlist**. The allowlist applies **only to optional rules**; the old behaviour, where an entry could defeat a mandatory rule, is removed (`docs/03` §4.3). A custom pattern is compiled with a size limit; a bad one is reported to the settings page and never panics.
- **A type that proves it.** `Sanitized<T>` has a private constructor in `nsn-ai`. Provider clients (T2) accept only `SanitizedRequest`, so an unsanitized string cannot reach a provider. Every field goes through it: the user's message, terminal text, the engineer profile and knowledge text, conversation history, quick-prompt text, and any structured field of the request.
- **The rule table** stays a versioned table; `RULESET_VERSION` becomes 2. The status the popover shows is `{ rules_version, redactions }` per request (`SanitizerStatus`, `nsn-core`).
- **Corpus.** Extend `crates/nsn-ai/tests/corpus.rs` to every rule and every optional rule across IOS, IOS XR, NX-OS, EOS, Junos and PAN-OS, two forms each, plus: a password echoed by a misconfigured device (rule 16), a secret in a wrapped line, a secret inside a JSON string, multi-line PEM, and near-misses that must **not** redact (a word `password` in prose, an interface named `key1`). The merge gate is zero misses and zero false redactions on the near-miss list.
- A property test: sanitizing twice changes nothing more; no output contains a registered known secret; the optional rules never touch text a mandatory rule already replaced.

**Out of scope:** providers (T2), persistence of the settings (T4), context assembly (T3), and the organisation rules the old settings page showed (controller-managed, M5).

**Tests:** the corpus above; known-secret registration, wrap and removal on lock; the allowlist cannot defeat a mandatory rule; placeholders are stable within a request and absent from the next; custom pattern errors; the property tests; `Sanitized<T>` cannot be built outside the crate (a `compile_fail` doc-test).

**Gallery:** none.

**Acceptance:** the four gates, and the corpus gate at zero misses. `docs/03` §4.3 states what is built; `docs/01` §6 records `regex`'s limits.

**Status, 2026-12-13: built.** Where it landed: `crates/nsn-ai` (`src/known.rs` rule 16, `src/optional.rs` the optional rules and custom patterns, `src/sanitizer.rs` `Sanitizer`, `RequestSanitizer`, `Sanitized<T>`, `src/scrub.rs` rules 1 to 15 at `RULESET_VERSION` 2; tests `tests/corpus.rs`, `tests/sanitizer_corpus.rs`, `tests/properties.rs`), `docs/03` §4.3 (what is built, the limits) and `docs/01` §6.9 (regex limits). Deviations and choices the section left open: the status type is `nsn_ai::RequestStatus { rules_version: u32, redactions }`, not `nsn_core::SanitizerStatus` (`nsn-ai` does not depend on `nsn-core`; T3 maps it and revises `SanitizedRequest`, whose `payload` is still a public `String` today); the properties are loops over a deterministic generator because the workspace has no property-test crate; secrets shorter than 4 bytes are not registered; `Sanitizer::new` fails closed on a bad custom pattern; `nsn-ai` gains `zeroize` and `serde_json` (both already in the graph). The corpus work found four real misses in the M1 table, fixed with corpus forms: a typeless line `password cisco` (rule 2b), `ntp authentication-key` (8b), `crypto isakmp key` (8c) and Junos `pre-shared-key ascii-text` (9d); and one false redaction, `Password:` at the end of a line eating the next line's first word (the assignment forms no longer cross a line break). Gate, local on Linux: fmt and clippy (pedantic, `-D warnings`) clean, `cargo deny check` ok, 1525 tests passed and 0 failed.

## M3-T2. Provider clients and streaming

**Rows:** `docs/00` §8 "Providers: Anthropic, OpenAI, Ollama, OpenRouter, LiteLLM, custom". No §16 row closes here; the settings rows close in T4.

**Old app:**
- `agent/src/ai/providers.rs:597` (the `AiProvider` trait), `:16-55` (`AiError` and status mapping), `:537-590` (`TokenUsage`, `StreamEvent`);
- `:671` (Anthropic), `:1454` (OpenAI and the compatible kinds), `:3761` (Ollama), `:4294` (OpenRouter), `:4695` (LiteLLM), `:242` (`ApiFormat`);
- `agent/src/ai/models.rs:84-230` (model lists).

**Scope:**
- **One trait in `nsn-ai`:** `Provider::stream(SanitizedRequest, Options) -> Stream<ProviderEvent>` and `Provider::models()`. `ProviderEvent` is `Text`, `Reasoning`, `Proposal(RawProposal)`, `Usage { input, output }` and `Done`. **The one tool** (owner, 2026-12-13): `Options` may ask the provider for a single tool, `propose_command(command, rationale)`, which T7 turns on per provider; a call to it arrives as `Proposal`. The trait cannot declare any other tool and has **no way to send a tool result back**, so nothing a model proposes is ever answered as if it ran (`docs/00` §8, rewritten in T7).
- **Three wire formats.** Anthropic (`/v1/messages`, SSE with `content_block_delta`, `message_delta`, `message_stop`; `GET /v1/models`), OpenAI-compatible (`/chat/completions`, SSE ending in `[DONE]`, usage through `stream_options`, `reasoning_content`; `GET /models`), and Ollama (`/api/chat`, NDJSON, a `thinking` field; `GET /api/tags`). OpenAI, OpenRouter, LiteLLM and the custom provider are the OpenAI-compatible client with a preset base URL and, for the custom one, extra headers.
- **Incremental SSE and NDJSON parsers** that accept any chunk split, comments, CRLF, a `data:` line split across reads, and a stream that ends without a terminator (an error, not a silent success).
- **Transport rules.**
  - `https://` always. `http://` only for a loopback or private-range host (Ollama on `localhost` or the LAN), shown with a "not encrypted" marker for anything but loopback; a public `http://` host is refused.
  - **TLS verification** (owner decision, 2026-12-13, overriding the earlier recommendation of no switch): the client verifies the server certificate against the OS roots by default, and optionally against a **custom CA certificate** (PEM) added to them. A per-provider **Verify TLS certificate** setting, on by default, can turn verification off for the **Custom provider and the self-hosted LiteLLM and Ollama kinds only**; the type that carries `verify: false` cannot be built for Anthropic, OpenAI or OpenRouter, and a test proves it. The settings, the warning and the indicator are T4's.
  - A connect timeout (10 s), a first-byte timeout (60 s) and an idle timeout (60 s) per stream; dropping the stream cancels the request.
  - The API key travels as a `Secret<String>` read from the vault inside the runtime and set as a **sensitive** header (never in `Debug`). It is never put in a URL.
  - No automatic retry of a request that was sent (a retry would resend a prompt); only the model-list call retries once.
  - Redirects are not followed to another host.
- **Errors** are typed: `Auth` (401 and 403), `Rejected` (400, 404 and 422), `RateLimited` (with the `Retry-After`), `Unavailable`, `Timeout`, `Cancelled`, `Malformed` and `Network`. The provider's own message is kept, truncated and passed through `scrub_credentials`, because an error body can echo a request. Each carries a user-facing title, detail and next action (`docs/01` §7).
- **Model list** with a 10-minute cache (`models.rs:24-45`).
- **Token usage** is read from the stream's usage events; where a provider sends none the count is marked estimated (four characters a token) and never presented as exact.

**Out of scope:** Gemini, Vertex AI and OAuth2 authentication (owner decision, 2026-12-13), any tool but the one above, multi-turn memory, the vault and settings (T3, T4).

**Tests** (in-process fake servers on loopback): each wire format end to end with split chunks; a mid-stream cut; a 401 with a body that echoes the key (the key is gone from the error); a 429 with `Retry-After`; cancel stops the read; `http://` rules; a redirect to another host is refused; the key header is sensitive; usage totals. TLS: a fake HTTPS server with a self-signed certificate is refused by default, accepted with its CA, and accepted with `verify` off for a custom provider; the built-in kinds cannot be given `verify: false`. The canary gains the API-key marker in the request headers of a fake server's log of what it received (the test asserts the server saw the key and no log or error text did).

**Gallery:** none.

**Acceptance:** the four gates. `docs/01` §6 records `reqwest` in `nsn-ai` and the own parsers; `docs/03` §7 lists what leaves the machine once a provider is configured (the sanitized request, and the model-list call, to the host the user typed) and the M2 exit-evidence sentence about the one HTTP client is rewritten.


**Status, 2026-12-13: built.** Where it landed: `crates/nsn-ai/src/provider/` (`mod.rs` the `Provider` trait, `SanitizedRequest`, `SanitizedMessage`, `Options`, `ProviderEvent`, `RawProposal`, `Usage`; `config.rs` `ProviderConfig` with the transport and TLS rules; `framing.rs` the SSE and NDJSON parsers; `wire.rs` the three request bodies and decoders; `http.rs` `HttpProvider`; `stream.rs` `EventStream` and `CancelHandle`; `models.rs` the model list and its 10-minute cache; `error.rs` `ProviderError`, which implements `UserFacing`), tests in `tests/providers.rs` over `tests/fixture/mod.rs` (an in-process HTTP and HTTPS server on loopback with a generated CA; it is a test fixture, the product has no server), and the docs in place: `docs/03` §4.5 and §7, `docs/01` §2 and §6.6, `docs/05` §1 (the "one HTTP client" sentence in the M2 exit evidence). Choices and deviations the section left open:
- **Own request type.** `nsn_ai::SanitizedRequest` (system text plus turns, built only from `Sanitized<String>`) is what providers take. It is not `nsn_core::SanitizedRequest`, whose `payload` is a public `String`; T3 reconciles the two and maps `RequestStatus`.
- **`Usage` has a third field**, `estimated: bool`. A `Usage` event is always sent before `Done`: the provider's counts, or four characters a token, marked estimated.
- **`RawProposal { command, rationale }` is already parsed** from the tool call, in all three formats (an Anthropic `tool_use` block split over `input_json_delta` events, an OpenAI `tool_calls` delta list, an Ollama `tool_calls` object). A call to another tool name is ignored; a call with bad arguments is delivered as `Text`. The setting, the prompt for the marked-block route and the parser for it are T7.
- **`verify_tls(false)` is a runtime refusal** (`ConfigError::VerificationLocked`) on the hosted kinds, not an unbuildable type: `ProviderConfig::hosted` takes a `HostedKind` and `self_hosted` a `SelfHostedKind`, and `tests/providers.rs::the_hosted_kinds_cannot_carry_verify_false` proves it. Custom headers are accepted on the custom kind only.
- **Private `http://` names.** A name cannot be resolved here, so a host name counts as private only by shape: a single label or a `.local`, `.lan`, `.home.arpa` or `.internal` suffix. Any other name must be `https://`.
- **Cancellation** is dropping the `EventStream` or `CancelHandle::cancel()` from another task, which makes the next read return `Cancelled` and closes the connection. A request that was sent is never retried and no pooled connection is reused; a redirect is followed only within the same host.
- **Wire details.** The decoders read `serde_json::Value` pointers rather than derive structs (only the fields used are named). OpenAI proper gets `max_completion_tokens`, the compatible kinds `max_tokens`. An OpenAI stream that ends after a `finish_reason` but without `[DONE]` is accepted; any other end without a terminator is `Malformed`. The model list is `GET /v1/models?limit=1000` for Anthropic (first page only), `GET /models` and `GET /api/tags`.
- **Canary.** The API-key marker is checked in `tests/providers.rs` (`a_401_whose_body_echoes_the_key_leaves_no_key_in_the_error`: the fake server received the key, and no error, `Debug` or `Display` text has it). The row in `crates/nsn-backend-local/tests/canary.rs` arrives with T3, when the backend first resolves a key from the vault; no provider is wired into the backend yet.
- **Dependencies.** `nsn-ai` gains `reqwest`, `async-trait`, `thiserror`, `tokio` (`macros`, `sync`, `time`) and `nsn-core` (for `Secret`, `UserFacing`); dev-dependencies `rcgen` 0.14 and `tokio-rustls` 0.26 (the fake HTTPS server). The lockfile gains `rcgen` and its few dependencies and no `openssl` or `native-tls`.

Gate, local on Linux: fmt and clippy (pedantic, `-D warnings`) clean, `cargo deny check` ok, 1573 tests passed and 0 failed.

## M3-T3. The assistant service in the Local backend

**Rows:** `docs/00` §8 "Assistant UI" (the backend half), "Read-only command filter", "Memory, conversations, quick prompts" (storage), and §7 "API keys" (AI keys). No §16 row closes here.

**Old app:**
- `agent/src/ai/chat.rs:1061-1232` (`prepare_agent_chat`: context assembly), `:926-1034` (the system prompt), `:555-822` (settings resolution);
- `agent/src/ai/safety.rs` (the safety rules);
- `agent/src/tasks/tools/filter.rs:47-232` and `read_only_commands.json`;
- `frontend/src/lib/aiSessionContext.ts`, `aiLiveContext.ts`;
- `frontend/src/api/aiConversations.ts`, `quickPrompts.ts`.

**Scope:**
- **`LocalBackend::assistant()`** returns a `LocalAssistant` implementing `nsn_backend::Assistant`, built on `nsn-ai`. The capability `ASSISTANT` is set when at least one provider is enabled and usable (a key in the unlocked vault, or a provider that needs none, like Ollama); it is dropped on vault lock and announced with `CapabilitiesChanged` as the vault already does.
- **`Assistant` trait changes** (recorded in `docs/01` §3): `complete` takes the request and returns the stream with its `SanitizedRequest`; `preview` and `complete` run the **same** function, so Preview shows exactly what is sent (a test compares the two); conversation methods gain `delete_conversation`; quick prompts gain `delete_quick_prompt`. `AssistantContext` keeps `terminal_text`, `engineer_profile` and `knowledge_pack` and gains `session_label` and `topology_text` (T12).
- **Context assembly** (`nsn-ai::context`): the system prompt in a fixed order (the safety rules, the engineer profile, knowledge packs up to a character budget, the context block), then the history window (`Max Conversation Messages`, default 20, 0 unlimited), then the user's message. Every string passes the sanitizer, including history and the profile. The safety-rules text is ported with one change: the old rule "always run a show command" becomes "ask the user to run it", because the assistant cannot run anything.
- **Proposals and the read-only classifier** are specified here and built in T7; this task defines the `Proposal` type and the classifier module (`docs/03` §4.4: first token in `show`, `display`, `get`, `list`, `ping`, `traceroute`, `trace`, `monitor`, and none of the deny patterns), ported from `tasks/tools/filter.rs` with its fixtures.
- **Storage** (migration 17): `ai_providers` (id, kind, name, base URL, enabled, default model, models JSON, max tokens, custom header names), `ai_conversations`, `ai_messages` (sanitized text only; proposals as JSON), `quick_prompts`, `ai_profile` and `ai_prompts` (system prompt overrides). Header values and every key are vault records: `api-key` records named `ai.<provider>` (the importer's ids) and `ai.<provider>:headers`. Token usage is kept in memory per run and reset on request.
- **Vault.** Keys are read inside the runtime when a request starts. A locked vault is `BackendError::VaultLocked` with `NextAction::UnlockVault`.
- **The Local backend alone serves it.** Controller backends return `None` (G-06, M5 or later).

**Out of scope:** the settings pages (T4), the popover (T5), any change to the NetStacks importer (owner: none from the old app), and any tool or execution path.

**Tests:** migration; a request through a fake provider with a vault key, the engineer profile and a terminal marker, and the `preview` payload equal to what the fake server received; history window and truncation; the capability follows the vault; a locked vault; conversations round-trip and hold no unsanitized text (a marker typed by the user is stored redacted); the classifier on the old fixtures. **The canary** gains: an API key, an SNMP-style community in terminal text, a device-echoed password (rule 16), all through a full request, with `store.db`, the logs, the conversation rows and the fake server's captured body scanned.

**Gallery:** none.

**Acceptance:** the four gates. `docs/01` §3 has "M3-T3 decisions"; `docs/03` §3's canary paragraph lists the new paths.

**Status, 2026-12-13: built.** Where it landed: `crates/nsn-backend-local/src/assistant.rs` (`LocalAssistant`: provider choice, keys from the vault, the one `prepare` behind `preview` and `complete`, the forwarding task, conversations and quick prompts), `crates/nsn-ai/src/context.rs` (`assemble`, the safety rules and role prompt) and `src/classify.rs` (the read-only classifier, with the old shared fixture in `tests/data/`), `crates/nsn-store` (migration 17, `repository/ai.rs`), `nsn-core` and `nsn-backend` (the types and the `Assistant` trait), and the docs in place: `docs/01` §3 ("M3-T3 decisions" and the trait), `docs/03` §3 (canary), §4.3 and §4.4. Tests: `crates/nsn-backend-local/tests/assistant.rs` (a fake Ollama and a fake custom provider on loopback; preview equals what the server received; the profile, a terminal marker; history window; capability follows the vault; locked vault; default provider; 401 echoing the key; a cut stream; conversations and quick prompts), the canary (`Rig::ask_the_assistant`), unit tests in `context.rs`, `classify.rs` and `ai.rs`, and `schema.rs` (version 17 keeps rows). Choices and deviations:
- **`nsn_core::SanitizedRequest` is replaced** by `RequestPreview` (display data: provider, model, system, turns, `SanitizerStatus`), not made unforgeable. A type that every caller can build cannot prove anything, and the provider path is already unforgeable (`nsn_ai::SanitizedRequest`). `SanitizerStatus.rules_version` became a `u32` to take `nsn_ai::RequestStatus` as it is. Recorded in `docs/01` §3.
- **`BackendError::Provider { code, title, detail, next }`** is new: the provider's typed failure (`ProviderError` text, already scrubbed) crosses the trait without `nsn-core` depending on `nsn-ai`.
- **Trait additions beyond the section:** `AssistantStream.conversation_id` (the caller must learn the id of a new conversation), and `token_usage` / `reset_token_usage` (the section asks for counts kept in memory and reset on request; a trait method is how the popover will read them).
- **System text order:** safety rules, role prompt (default or the `ai_prompts` override), profile, knowledge, context. The role prompt's place was not in the packet's list. The default role prompt is the old agent prompt with its tools, documents, topology-enrichment and run-it-yourself parts removed; the safety rules keep the old eight with rule 1 changed as specified (and rule 2 reworded, because nothing here runs commands).
- **Sanitizer settings.** Until T4 adds Data security, requests run with the mandatory rules and the known secrets only; the optional rules and custom patterns are built and tested in T1 but not yet configured by any setting.
- **Known secrets** are registered where `LocalCredentials` resolves a password and where a provider key or header value is read; a password typed at a prompt is not registered (it never passes `LocalCredentials`) and is covered by the mandatory rules only. The set clears on vault lock or wipe, not on session close (owners are credential profiles, not sessions), which only ever redacts more.
- **Provider rows have no writer yet** (T4). The capability is refreshed on every vault unlock, lock and wipe; T4's save path must call the same refresh. Tests insert rows through `nsn-store`.
- **`ai_profile` and `ai_prompts`** exist and are read by the service (the profile is used when the request carries none; the prompt `system` replaces the default role prompt); nothing writes them until T9 and T4.
- **Custom TLS columns** (verify, CA) are not in migration 17; T4 adds them with its settings page in its own migration, as `docs/12` "Schema" allows.
- The classifier's first tokens are the spec's eight (`monitor` added to the old seven); the deny table is the old one unchanged.

Gate, local on Linux: fmt and clippy (pedantic, `-D warnings`) clean over all targets, `cargo deny check` ok. `cargo test` over the affected crates (nsn-core, nsn-store, nsn-ai, nsn-backend, nsn-backend-local, nsn-vault, nsn-import): 534 passed, 0 failed. The workspace-wide run could not finish: the host was at load average 100 or more from other jobs and the full test build was killed twice by the time limit, so the other crates (nsn-ui and the rest) were compiled by clippy but their tests were not re-run; none of their code changed except for the `capabilities_for` arity and `BackendError` variant, which compile.

## M3-T4. Settings > AI: providers, data security and first-run setup

**Rows:** §16.15.0 AI (the section row); §16.15.20 Providers (enable, status badge, default), Provider API key and base URL, Custom provider (narrowed: OpenAI-compatible only, owner 2026-12-13), Models list and max tokens, Set as default and Save, Token usage, and the four AI Data Security rows (mandatory patterns, optional redaction toggles, custom patterns, allowlist); §16.1 "AI > AI Settings…"; §16.13 "AI settings tab, Engineer tab, Memory tab, Script generator" (providers and keys here; Engineer in T9; Memory and Script generator are Dropped); §16.14 "Onboarding wizard" (only its AI step survives).

**Old app:**
- `components/AISettingsTab.tsx:1225-1307` (provider cards and badges), `:1319-1350` (key, base URL), `:1395-1490` (custom), `:1499-1677` (models, max tokens, save), `:1960-2016` (token usage), `:2255-2380` (data security);
- `components/OnboardingWizard.tsx:146`;
- `components/aiProviderValidation.ts`.

**Scope:**
- **The AI section** in Settings, a page per group (Providers, Context, Data security, Engineer, Prompts; T6 and T9 fill the last three). Shared form blocks only; every list is rows with buttons.
- **Providers page.** A row per provider (Anthropic, OpenAI, Ollama, OpenRouter, LiteLLM, Custom) with an enable switch and a status pill (Not configured, Configured, Testing, Connected, Error with the error title). **Test connection** calls the model list through T2 and shows the typed error. The key field is a secret field (`Secret<String>`, cleared on close, stored as the `ai.<provider>` record). Base URL, default model (a picker over the fetched list, with free entry), the model list (reorder, add, remove, refresh), **Max tokens**, **Set as default**. Custom provider: base URL, model name, API-key authentication and custom headers (values in the vault). The saved key is never shown again; a **Remove key** button deletes the record.
- **TLS per provider** (owner decision, 2026-12-13). Each self-hosted provider (the Custom provider, LiteLLM and Ollama over `https`) has a **Verify TLS certificate** switch, **on by default**, and a **Custom CA certificate (PEM file)** field, which stores the certificate text (public, not a secret) so the provider keeps working if the file moves. Turning verification off opens an alert modal that opens on Cancel and says what it means ("Anyone on the network path can read your prompts and your API key, and can impersonate the server."), and from then on the provider shows a **persistent indicator**: a red "Certificate not verified" pill on its row, a warning icon on its entry in the assistant's provider picker, and a status-line chip while it is the active provider. The switch does not exist for Anthropic, OpenAI or OpenRouter; their endpoints always verify. `docs/03` §4 gains "4.5 Provider connections" recording this as an owner decision that overrides the earlier recommendation of no switch.
- **Data security page.** The mandatory rules listed read-only with the rule-set version, the optional toggles (IPv4, IPv6, MAC, hostnames, usernames), custom patterns (name, regex, replacement, add, remove, with a live test on sample text through the T1 engine) and the allowlist. A bad regex shows its error inline.
- **Token usage:** totals and a row per provider with Reset.
- **First-run setup** (the surviving step of the onboarding wizard): with no provider configured, the assistant popover (T5) shows a notice with **Open AI settings**; the Providers page opens on the first provider card with Test connection. No wizard modal.
- **Menu and palette:** AI > **AI Settings…** (the AI section), in the menu bar, the palette and the macOS application menu; shown only where the Local backend serves the assistant.
- **No importer change.** The old app's provider choices are not imported (owner, 2026-12-13); the keys that M2 already imports under `ai.<provider>` are used as they are. A provider the user did not set up shows "Add an API key".

**Out of scope:** Engineer (T9), Prompts (T9), Context (T6), organisation rules (M5), and an Anthropic-on-Vertex or Gemini format (owner decision, 2026-12-13).

**Tests:** registry declarations and ranges; the TLS switch (default on, the warning modal opens on Cancel, the indicator in all three places, absent for the built-in kinds, the CA text stored and used); a key is stored under `ai.<provider>` and read back through the vault, and the field is cleared on close; Test connection against a fake provider for each state; the model list actions; data-security edits reach the sanitizer; the custom pattern preview; a missing vault key names the unlock action.

**Gallery:** `settings-ai-providers` (each state), `settings-ai-custom`, `settings-ai-tls-warning`, `settings-ai-tls-off`, `assistant-provider-unverified`, `settings-ai-security`, `settings-ai-usage`.

**Acceptance:** the four gates, and the rows read `M3-done (T4)`.

## M3-T5. The assistant popover

**Rows:** §16.1 "View > Toggle AI Panel (Cmd+I)", "AI > Toggle AI Chat Panel (Cmd+J)", "AI > AI Memory…" (becomes **Conversations…**); §16.2 "AI Assistant (Cmd+I)", "Toggle AI Chat Panel (Cmd+J)", "AI: Open Chat Tab"; §16.3 "Commands: AI group"; §16.13 Open assistant, Chat history, Delete conversation, New chat, token usage readout, Pin or Unpin, Collapse, Close, Message area right-click Copy, Copy Message, Copy as Markdown, Enter sends, Expand to a large prompt editor, queued message, provider select, model select, Stop generating, Send, "provider not configured notice"; §16.15.3 "AI Button" and §16.15.5 "AI category"; §16.15.20 "Max Conversation Messages".

**Old app:**
- `components/AISidePanel.tsx:1156-1415` (header, history, token readout, pin, collapse, copy menus), `:1657-1785` (composer, queue, expand, selects);
- `components/AIFloatingChat.tsx`;
- `hooks/useKeyboard.ts:96-109`;
- `App.tsx:6098,6297,6481-6495`;
- `components/AIChatMarkdown.css`.

**Scope:**
- **One popover** (`docs/06` §7): 420 × 560, anchored to the toolbar button, opened by `⌥⌘I` or `Ctrl+Alt+I`, built from `widgets::Popover` with a **chat body** added as a shared widget (message list, composer). The button, the menu items and the palette commands appear only when the focused tab's backend has `ASSISTANT`. The three old chords collapse to one action; Open Chat Tab is not built (AI is not a tab, `docs/00` §16.13); the old Cmd+J is not bound.
- **Header:** title, the **sanitizer status line** (rule version and the redaction count of the last request; also shown in the status line's sanitizer slot, `docs/06` §5), conversation history (a list popover with Delete), **New chat**, the token readout (a tooltip with input, output and requests), and **Keep open** (the pin: the shared popover's detach, set by a button as well as by dragging the header; unpinned, an outside click closes it).
- **Messages:** streamed text rendered through the new `widgets::RichText` (the `pulldown-cmark` events; code fences with a Copy button). Right-click: Copy (selection), Copy Message, Copy as Markdown (assistant messages). The user's own messages show **as sent after sanitizing**, with a mark where something was redacted.
- **Composer:** Enter sends, Shift+Enter inserts a line, a field that grows to six lines, **Expand** opens the large-prompt editor modal (`Cmd/Ctrl+Enter` sends, Done keeps the text), a message typed during a reply is **queued** with a Discard button, **Stop** cancels the stream and keeps what arrived. Provider and model pickers (this conversation only; the default stays in Settings).
- **Not configured:** the notice with **Open AI settings** (T4).
- **Preview what the assistant sees:** a button that opens a modal with the exact sanitized payload from `Assistant::preview`, scrollable and selectable, each redaction marked. It sends nothing.
- **Conversations:** stored by the backend (T3); history lists title (the first message, sanitized) and date; the last conversation reopens with the popover; the window keeps a `Max Conversation Messages` setting.
- **Escape** closes the popover and returns focus to the anchor; a stream in flight keeps running only while the popover is open or pinned, and stops when it closes unpinned (so closing never leaves a hidden request).

**Out of scope:** terminal context and the right-click entries (T6), proposals and chips (T7), the quick-prompt strip (T9), and a docked panel, a chat tab, a pop-out window, resizing (`docs/00` §16.13).

**Tests** (fake `Assistant`): open and close and focus; chords per skin; hidden without the capability; streaming, Stop, queue and Discard; History, Delete and New chat; the redaction mark on a sent message; Preview equals the request; Escape; the status line slot; the rich text widget's blocks and that a link opens only on modifier-click through `is_openable`; the source scan covers the new widgets.

**Gallery:** `assistant-empty`, `assistant-notconfigured`, `assistant-streaming`, `assistant-conversation` (with a code fence), `assistant-history`, `assistant-preview`, `assistant-large-editor`, `assistant-pinned`.

**Acceptance:** the four gates, and the rows read `M3-done (T5)`. `docs/06` §7 and §10 describe the chat body, `docs/06` §4 records the chords.

## M3-T6. Context and terminal entry points

**Rows:** §16.4 "Right-click menu: Ask AI", "AI: Explain", "AI: Fix/Debug", "AI: Suggest", "Right-click on detected token: Show Interface" and "Show VLAN Info", "Hover enrichment: AI Digest button"; §16.9.8 "Ask AI help button"; §16.13 Target session select, the four "Terminal right-click" rows, "Floating chat: draggable header", "Floating chat: input", "Inline popup: header drag…", "Inline popup: follow-up input", "Ask AI help button (beside complex settings)"; §16.15.12 "Show AI Digest button"; §16.15.20 "Live Workspace Context" and "Terminal Scrollback Lines".

**Old app:**
- `components/ContextMenu.tsx:539-569` and `:554`;
- `components/AIFloatingChat.tsx:342`, `components/AIInlinePopup.tsx:351`;
- `components/AskAiHelp.tsx:30`;
- `components/AISettingsTab.tsx:1847-1900`;
- `frontend/src/lib/aiLiveContext.ts`.

**Scope:**
- **Terminal context** from the focused pane's model: the last N visible rows (setting `Terminal Scrollback Lines`, 20 to 1000, default 200) read in the **UI** as text and sent to the runtime as `AssistantContext.terminal_text`, where the sanitizer runs (it is device output, not a secret; nothing secret is in UI hands). A **Target session** picker in the composer chooses which open terminal is read; the default is the focused pane. A switch **Live Workspace Context** (default on) turns the terminal text off entirely; with it off the popover says "Terminal text is not sent" in its status line.
- **The context is always visible.** Under the composer a chip shows "Terminal: <session>, last 200 lines, sanitized". Clicking it opens Preview.
- **Terminal right-click.** **Ask AI** (always enabled) opens the same popover **at the pointer** (`Popover::open_at_pointer`) seeded with the selection as a quoted block. **AI: Explain**, **Fix/Debug** and **Suggest** need a selection and send a prompt template with it; they send at once, because the user chose the action, and the answer streams in the popover. The templates are text files, listed in Settings > AI > Prompts (T9). Each shows the context chip, so the user sees what was included.
- The popover opened at the pointer is movable by its header (the shared rule), so "draggable header" is built; "resize" is not (the popover's size is fixed by `docs/06` §7) and the row records that.
- **Detected-token items:** "Show Interface <name>" and "Show VLAN Info <n>" type `show interface <name>` and `show vlan id <n>` at the prompt **without Return**, through the snippet path (owner decision, 2026-12-13: the syntax is guessed from the shape of the name, in a table in `nsn-core` with a test per vendor form). The old "SNMP Stats" item is T14's.
- **AI Digest** in the hover card (`Enrichment > Show AI Digest button`, default off): a button on the card that opens the popover with the card's facts (address, vendor, DNS names) as a sanitized prompt. The facts pass the same sanitizer; with the optional rules on, addresses in them are redacted too.
- **Ask AI help** buttons beside the session dialog's complex fields (`SessionSettingsDialog.tsx:604`) and, in T15, the discovery modal: a small icon button that opens the popover with a seeded explainer prompt. A setting **Contextual help buttons** (default on) hides them.
- **Context page** in Settings > AI: Live Workspace Context, Terminal Scrollback Lines.

**Out of scope:** proposals (T7), topology entries (T12), and sending anything on its own: no entry point here calls a provider without a user action (the opt-in Background suggestions are T8).

**Tests:** the context text is the visible rows, wrapped lines joined, with the cap; the target picker; the chip; each menu item's enable rule; a seeded popover at the pointer; the prompt templates reach the fake provider after sanitizing (a password marker in the selection is gone); Live Workspace Context off sends nothing; items typed without Return; AI Digest and help buttons hidden by their settings.

**Gallery:** `terminal-menu-ai`, `assistant-at-pointer`, `assistant-context-chip`, `enrich-popover-digest`, `session-form-ask-ai`, `settings-ai-context`.

**Acceptance:** the four gates, and the rows read `M3-done (T6)`.

## M3-T7. Proposals, read-only labels and the architecture test

**Rows:** §16.13 "Message right-click: Copy Command" and §16.15.20 "Show AI Reasoning". `docs/00` §8 "Tool use" (rewritten, see below).

**Old app:**
- `components/AISidePanel.tsx` (command-request messages);
- `agent/src/tasks/tools/filter.rs`;
- `components/AIReasoningBlock.tsx`;
- `docs/03` §4.1 and §4.4.

**Scope:**
- **Two ways for the model to propose a command, one result** (owner decision, 2026-12-13; it overrides `docs/00` §8's "no tool use" for proposal-only tool calls, and this task rewrites `docs/00` §8 and `docs/03` §4.1 in place). Settings > AI > Providers gets, per provider, **How commands are proposed**: **Marked block in the reply** (the default) or **Provider tool call**.
  - **Marked block.** The model is told to put each command in a fenced block tagged `netstacks-command`, with its reason on the line before. The parser in `nsn-ai` turns each block into `Proposal { command, read_only, rationale }`; a block that is not well formed stays plain text. It works with every provider and model.
  - **Provider tool call.** NetStacks sends the provider one tool, `propose_command(command, rationale)`, and no other. A call to it becomes the same `Proposal`. The option is offered only for a provider and model that support tools: Anthropic and OpenAI always, the other OpenAI-compatible kinds when the model's metadata or the user says so, and Ollama when `/api/show` lists the `tools` capability (check at T7 start). Where it is not supported the setting is disabled, the provider uses the marked block, and the row says "This model cannot make tool calls; the reply uses a marked block."
  - **NetStacks never executes a tool call and never answers one.** There is no tool-result path in the provider trait: the stream ends, the proposal is stored in the conversation as an assistant message (never as a `tool_use` turn), and the model is never told a command ran. The trait has no way to declare any other tool.
  - **Same card either way.** The user sees one **Send to terminal** card per proposal (the chip below) and must click it. Nothing in the reply tells them which route produced it.
- **Chips** under the message that holds them: the command in monospace, the rationale as a tooltip, and a label, **Read-only** (neutral) or **Changes device state** (orange, with a state icon, never colour alone), from the T3 classifier. The label is advice; the chip says so in its tooltip. Its button reads **Send to terminal**, and its tooltip says "Types the command at the prompt. You press Enter." Right-click or the chip's menu has **Copy Command**.
- **Choosing a chip** closes the popover and inserts the command at the prompt of the **target** session's terminal **without Return**, through the snippet path: a one-line command is typed, and more than one line opens **Paste review** (`docs/03` §7). Nothing is sent. The command warning and Guard run on Enter as they always do.
- A chip for a terminal that has since closed or disconnected is disabled with a reason.
- **Reasoning.** With `Show AI Reasoning` on (default off), reasoning text the provider returns (`Reasoning` events) shows in a folded "Thinking" block, never stored, never inserted. The setting does not ask providers to think.
- **The architecture test** (`docs/05` §1 exit evidence), covering **both** routes: a test reads every manifest and the `Assistant` trait's source and asserts that `nsn-ai` has no dependency on `nsn-term`, `nsn-ssh`, `nsn-telnet` or `nsn-serial`, that `nsn-backend/src/assistant.rs` names no `TerminalHandle`, `TermInput` or input sender, that no type in `nsn-core::assistant` carries one, and that the provider trait declares exactly one tool and has no method that sends a tool result. A second test drives a chip click made from a marked block and one made from a tool call on a fake terminal and asserts the bytes it received contain no Return and arrived through the snippet path.

**Out of scope:** any other tool, any execution, returning a result to the model, an "apply all" button, the next-step strip and ghost text (T8).

**Tests:** the parser on well-formed, malformed, nested and split-across-chunk blocks; the tool-call route on fake Anthropic, OpenAI and Ollama streams (a call split across chunks, an unknown tool name ignored, a call with a bad argument shown as text), and that a conversation continued after a tool call sends no `tool_use` or `tool_result` back; the setting is disabled and falls back with its message for an unsupported model; the classifier labels (the old fixtures plus pipes, redirections, newlines, `no`, `commit`); a chip inserts without Return; multi-line goes to Paste review; the disabled chip; Copy Command; the reasoning block and its setting; the two architecture tests.

**Gallery:** `assistant-chips` (read-only and changes-state), `assistant-chip-disabled`, `assistant-reasoning`, `settings-ai-propose-mode` (supported and unsupported model).

**Acceptance:** the four gates, and the rows read `M3-done (T7)`. This task is the exit evidence for "no path from model output to `TerminalHandle::input`" (`docs/05` §1). `docs/00` §8 and `docs/03` §4.1 describe both routes.

## M3-T8. Background suggestions: next steps and command autocomplete

**Owner decision (2026-12-13):** background AI requests are allowed, **opt in, off by default**. This reverses the 2026-11-30 drop of ghost-text autocomplete (`docs/00` §16 Owner decisions) for users who switch it on.

**Rows:** §16.2 "Terminal inline autocomplete: Tab accepts, Esc dismisses" and §16.4 "Inline AI suggestion" (both move from Dropped or Change to M3); §16.13 "Inline ghost suggestion in terminal (InlineSuggestion)" (Dropped to M3) and "Next-step suggestions strip after a command"; §16.15.20 "AI Automation: Command Autocomplete" and "Next Step Suggestions". The two duplicates in the Dropped-excluded tables (§16.3 group and §16.14 group) are updated with them.

**Old app:**
- `components/InlineSuggestion.tsx`, `components/Terminal.tsx:3496`;
- `components/NextStepSuggestions.tsx:55`;
- `components/AISettingsTab.tsx:1715-1730`;
- `lib/aiTerminalMode.ts`.

**Scope:**
- **One master switch**, Settings > AI > Context > **Background suggestions** (default **off**). While it is off, **nothing ever calls a provider without a user action**: a test types, runs commands, hits prompts and advances paused time against a counting fake provider and asserts zero requests. When it is on, two sub-switches appear under it, both on: **Next-step suggestions** and **Command autocomplete (ghost text)**. Each is a registry setting, and a tab menu item **Pause background suggestions in this tab** stops both for that tab.
- **What a background request is.** The same path as a user's request, no shortcuts:
  - the same context assembly and the **same sanitizer** (rule 16 included), with the typed line as part of the context;
  - **visible in Preview** (the popover's Preview shows the last request, whether the user's or a background one, labelled so);
  - **counted in token usage**, in a "background" row per provider;
  - a **status indicator** while one is in flight (a small spinner and "Suggesting…" in the status line next to the sanitizer slot, with the provider name; clicking opens Preview);
  - it uses the default provider and model, or the setting **Background model** if the user picks a cheaper one.
- **When it must not send.** Never while a secret is being typed: the cursor row matches a secret-prompt table (`password`, `passphrase`, `secret`, `PIN`, `[sudo] password`, `Enter ... key`, SSH and Telnet prompts), an SSH or Telnet auth prompt is open, or the device is **not echoing** what is typed (no echo of the last character within 300 ms, read as Guard reads it, `docs/11` M2-T2). Never in a full-screen program (the alternate screen), never while a paste or Paste review is open, never for a session whose tab is not focused, never while the vault is locked. The prompt table is tested against the corpus of prompts in `nsn-term`.
- **Limits.** One background request in flight per window. Debounce 300 ms after the last keystroke (autocomplete, a line of at least 3 characters); next steps only after a command finished (a new prompt appeared after Enter), at most one per 10 s per session. A global cap of 20 requests a minute. Any keystroke, a new command or a focus change **cancels** the one in flight and drops its answer.
- **Command autocomplete.** The answer appears as **ghost text**: greyed characters after the cursor drawn as an overlay by the terminal view, never as terminal data. It is accepted with **Right Arrow at the end of the line** (or **End**), the convention of shell autosuggestions; Tab is **not** taken, because devices use Tab for their own completion, and Esc is not taken, because it reaches editors. Any other key dismisses it. Accepting inserts the suffix through the snippet path (typed at the prompt, never with Return). Deliberate difference from the old app (Tab accepts, Esc dismisses): they would have broken a device's own completion.
- **Next-step suggestions.** A thin collapsible strip (a new shared `widgets::ChipStrip`) above the status line of the pane: up to three **Send to terminal** chips with a category icon and a read-only or changes-state label, **Dismiss**, and a collapse button. A chip inserts as T7's does. The strip appears only after a background request and never takes keyboard focus.
- **It only suggests.** Neither feature types, sends or runs anything by itself. Ghost text and chips are overlays that a user's key or click turns into typed text, and the command warning and Guard run on Enter as always. The T7 architecture test is extended to these two paths.
- **Settings text.** The switch's help says what leaves the machine: the current line, the last lines of the terminal and the profile, sanitized, to the named provider, on every keystroke pause and after each command.

**Out of scope:** AI fill-in for form fields (`AITabInput`, Dropped), executing anything, and suggestions for sessions whose backend has no assistant.

**Tests** (fake provider, paused time, fake terminal):
- zero requests while the master switch is off, across every event above;
- debounce, the 10 s and 20 per minute limits, one in flight, cancel on keystroke, a late answer dropped;
- no request on a secret prompt, with echo off, in the alternate screen, with a paste open, unfocused, or with the vault locked;
- the sanitizer path: a password marker typed at a non-secret prompt, and a known secret, are absent from the request, and the request equals what Preview shows;
- token usage gains the background row; the indicator appears and clears, including on cancel and on an error;
- ghost text is overlay only (the terminal model is unchanged), is accepted by Right Arrow or End at the end of the line and by no other key, and inserts without Return; Tab and Esc reach the device untouched;
- the strip: chips, Dismiss, collapse, and focus never taken;
- pause per tab; the sub-switches are inert when the master is off;
- the extended architecture test.

**Gallery:** `settings-ai-background`, `terminal-ghost`, `strip-nextsteps`, `status-background-request`, `tab-menu-pause-background`.

**Acceptance:** the four gates, and the rows read `M3-done (T8)`. the three inline-autocomplete rows of `docs/00` §16.2, §16.4 and §16.13 say Dropped no more; `docs/03` §4 records the opt-in and what leaves the machine.

## M3-T9. Engineer profile, knowledge packs and quick prompts

**Rows:** §16.15.0 "AI Engineer" and "Prompts"; §16.7 "Prompts button and menu"; §16.4 "Quick Prompts (status bar menu)"; §16.13 Quick actions (show or collapse, favourite buttons, Edit quick prompts, the empty state) and the four "Quick prompts menu" rows; §16.15.3 "Quick Prompts"; §16.15.21 every row (empty state, Identity, Knowledge Packs, Expertise, Behavior, Communication Style, Custom Safety Rules, Reset Profile); §16.15.22 "Your Prompts" and "Prompt editor modal".

**Old app:**
- `agent/src/ai/profile.rs:20-246` (the profile and its compile), `agent/src/ai/knowledge_packs/*.rs`;
- `components/AIEngineerSettingsTab.tsx:181-417`;
- `components/QuickPromptsMenu.tsx:72`, `components/PromptsSettingsTab.tsx:437-576`;
- `components/AISidePanel.tsx:1404`;
- `agent/src/api.rs:8560` (quick prompts).

**Scope:**
- **Engineer profile** page: AI name, knowledge packs (a checkbox per pack with its size, the budget bar as a shared progress widget, loaded in order until the budget is full), certification perspective, environment type, verbosity, risk tolerance, troubleshooting method, experience level, syntax style, communication style, custom safety rules (a list), **Reset profile** (an alert). Saved in `ai_profile`; compiled into the system prompt by `nsn-ai` (`compile_for_chat`). Deliberate differences: the old behaviour mode and autonomy level are not carried (autonomy is Dropped, `docs/00` §8), and the profile text is sanitized with everything else (it can hold hostnames).
- **No conversational interview.** The empty state reads "No profile yet" with the form and its defaults; the old interview (`onboarding.rs`) is a second prompt path that writes the profile, which this packet does not build (owner decision, 2026-12-13: the profile form only).
- **Knowledge packs:** ten text files in `crates/nsn-ai/data/knowledge/` (core, routing, data centre, security, wireless, MPLS and the Arista, Cisco and Juniper vendor packs), source cited, selected by the pack checkboxes.
- **Quick prompts:** Settings > AI > Prompts lists them (favourite star, Edit, Delete, **New**) and the editor modal has Name, Prompt and "Add to favourites". In the popover: a **Quick prompts** button opens a searchable list popover (favourites first; loading, error with Retry and empty states; **Manage Prompts…**), and choosing one **inserts it in the composer**; a collapsible strip of up to eight favourite buttons sends the prompt on click (a user's own click). The status-line button the old app had becomes this button (`docs/00` §16.15.3), shown by the setting `Quick Prompts`.

**Out of scope:** the task prompts for topology and discovery (T12), the old Memory tab and device memory (Dropped), and per-session prompts.

**Tests:** profile round trip and the compiled prompt for every option; the pack budget (a pack that does not fit is skipped, in order); Reset; a sanitizer test on a profile with an address in a custom safety rule; quick-prompt CRUD, favourites order, search and the three list states through a fake; insert versus send; the strip's limit of eight.

**Gallery:** `settings-ai-engineer`, `settings-ai-engineer-empty`, `settings-ai-prompts`, `prompt-editor`, `quick-prompts-menu`, `assistant-quick-strip`.

**Acceptance:** the four gates, and the rows read `M3-done (T9)`.

## M3-T10. Topology files and the library

**Owner decision (2026-12-13): no topology data in the database.** "We should not handle docs in netstacks-native like the old Tauri app: it had docs in a DB and was not good UX. The topology files can just be in a dir for the application." A topology is a plain `.drawio` file in a folder under the data directory. **The file is the source of truth.**

**Rows:** §16.3 "Search hits: topology" and "Commands: Show Topology"; §16.12 Topology panel: New Topology, New Folder, Refresh, Sort toggle, Search topologies, click and double-click row, drag row or folder, Delete Selected (N), Rename, Delete; Folder: New Subfolder, Rename Folder, Expand All, Collapse All, Delete Folder; New Topology dialog: Name field. `docs/00` §2 "Tab kinds" (topology) and §10 "2D topology canvas" (the model half).

**Old app:**
- `agent/src/db/mod.rs:1338-1425,1616-1632,675-700` (the old tables; read for the shapes only, nothing is imported);
- `frontend/src/api/topology.ts:294-340` (the 15 device kinds);
- `components/TopologyPanel.tsx:994-1394`, `components/NewTopologyDialog.tsx:154`.

**Scope:**
- **The `nsn-topology` crate** (no GPUI, `forbid(unsafe_code)`, in `docs/01` §2): the model, read from and written to a `.drawio` file, and nothing else persists it.
  - `Topology { name, discovered_at, devices, links, other cells }`, with the file's own cells for anything NetStacks did not make.
  - `Device { id (ns-dev-<uuid>), name, kind, address, chassis_id, session_id, vendor, platform, first_seen, last_seen, state: Present | Vanished }` and `Link { id (ns-link-<uuid>), a: (device, interface), b: (device, interface), protocol, first_seen, last_seen, state }`.
  - `DeviceKind`: the old 15 kinds (`topology.ts:294-318`) plus Unknown.
- **Where the data sits in the file.** Every NetStacks fact is an attribute on the cell it describes (an `<object>` wrapper with `netstacks_*` attributes, T11 specifies the writer), and the topology's own facts (an id, the format version, the time of the last discovery, the ids ever written and the ids the user removed) sit on one small hidden cell `ns-meta`. T11's first test checks against a real draw.io desktop save that draw.io keeps both the `<object>` attributes and the hidden cell; if it does not, this task stops and records it.
- **Stable ids.** An id is assigned once, written in the file and never reused, even after the device vanishes. **Identity** for matching a discovered device to one in the file, in order: its saved-session link, the chassis id or system name from LLDP or CDP, the management address, then the hostname. A match keeps the id. Ambiguity (two candidates) creates a new device and records a warning rather than merging. A link is identified by its two (device, interface) ends, in either order.
- **Layout spike (first, one day).** Run `layout-rs` over a 300-node fixture and a cyclic, a disconnected and a 500-node case; read node positions without its SVG backend. Record the result in the dependency table. If it fails, try `rust-sugiyama`, then our own layered layout (about 300 lines). T11 builds on the outcome.
- **The folder.** `<data directory>/topologies/` (created 0700; the `topologies` child is added to `docs/01` §8's layout), one `.drawio` file per topology, subfolders for folders. A dot-folder `.backup/` holds the last five versions of each file (T13). The library is **the folder listing**: a name is the file name without its extension; a rename renames the file (and the diagram name inside it); a move is a rename into another folder; a delete deletes the file after the shared delete confirmation; a name that exists is refused.
- **No migration and no tables.** M3's one migration (17, the AI tables, T3) holds nothing topology. A test lists `store.db`'s tables, asserts none relates to topology, and creates, discovers into, renames and deletes a topology with a marker device name and asserts that no byte of `store.db`, its `-wal` or `-shm` holds the marker. Window state may remember an open topology's path as a target, as layouts do; it never holds the content.
- **`Backend::topology()`** for Local returns a `LocalTopology` over that folder, run on the blocking pool; capability `TOPOLOGY_EDIT` is set (for Local it means "the folder is writable"). The skeleton `TopologyService` (snapshots, views, discovery) is replaced in place by a local `TopologyLibrary` (list, read, write, create, rename, move, delete, folders) recorded in `docs/01` §3; a controller backend returns `None` (owner, 2026-12-13).
- **The library in the sidebar:** a **Topologies** section under Sessions, from the shared tree: folders and topologies, **New Topology…** (a name dialog; discovery arrives in T15, so the session checklist appears then), **New Folder**, **Refresh**, a sort toggle (folders first or topologies first), a search field over file names, Rename (inline, F2), Delete and Delete Selected, drag to move between folders, and a folder menu (New Subfolder, Rename, Expand All, Collapse All, Delete Folder). A deleted folder lists what it holds in its confirmation. The folder is also polled every 2 s (as SFTP edit polls its file) so a file saved or dropped in by hand appears.
- **Open… and Reveal.** **Open…** (the File menu, the palette and the section's header menu) opens a `.drawio` file from anywhere in a topology tab, in place: it is read, merged into and saved at that path, never copied into the folder. **Reveal in Finder, Explorer or Files** (`App::reveal_path`) on a topology and on the section.
- **Opening a topology** (double-click, Enter) opens the **topology tab** (the tab kind is registered here; until T12 it shows "No preview yet" with the name and the count of devices and links).
- **Palette:** `Show Topology` focuses the section; a topology matches in the palette's search hits and opens its tab.

**Out of scope:** the preview (T12), layout and export (T11), the merge (T13), discovery (T15), controller topology (owner, 2026-12-13), and any topology storage in SQLite.

**Tests:** the model round trip through a file; id assignment and non-reuse; identity matching in the order above, and the ambiguous case; link identity in either direction; library create, rename, move, delete, collision refusal and the folder confirmation against a temporary directory; the 2 s poll under paused time sees an outside file; Open… edits in place; palette hits; the capability on Local and `None` on a controller backend; **the no-database test above**.

**Gallery:** `sidebar-topologies`, `topology-menu`, `topology-folder-menu`, `topology-new`, `topology-tab-nopreview`.

**Acceptance:** the four gates, and the rows read `M3-done (T10)`. `docs/01` §2 lists `nsn-topology` and §8 the folder; `docs/01` §3 has "M3-T10 decisions".

**Status, 2026-12-13: built.** Where it landed: `crates/nsn-topology` (model, ids, `.drawio` reader and writer, identity matching, folder library), `Backend::topology() -> Option<&dyn TopologyLibrary>` with `LocalTopology` in `nsn-backend-local`, `TOPOLOGY_EDIT` on Local, and `docs/01` §2, §3 (**M3-T10 decisions**), §6.13 and §8. 1 655 tests pass in the full run (after the rebase onto M3-T1 to T3) (39 of them in `nsn-topology`, 4 in `crates/nsn-backend-local/tests/topology.rs`, 16 in `crates/nsn-ui/tests/topology.rs`); fmt, clippy (pedantic, `-D warnings`) and `cargo deny check` are clean.
- **Layout spike: `rust-sugiyama` 0.4.0, not `layout-rs`.** On the same graphs in a release build, 500 nodes took `layout-rs` 4.6 to 5.0 s against 14 ms (300 nodes: 0.9 s against 6 ms), and its debug build did not finish in 120 s; T11 needs 500 devices in under 2 s. Cycles, disconnected components, one node and no edges work in both; `rust-sugiyama` panics on a self-loop (T11 removes them) and returns components that T11 must pack side by side. Positions are readable from both without an SVG backend. The evidence table, and the `cargo deny` check of the new graph, are in `docs/01` §6.13. Neither crate is a dependency yet; T11 adds `rust-sugiyama`.
- **Built:** the 15 device kinds; `Device`, `Link` and `Topology` with `ns-dev-<uuid>`, `ns-link-<uuid>` and `ns-topo-<uuid>` ids, never reused (the file records every id ever written and every id the user removed); reading and writing the file as specified (`<object>` with `netstacks_*` attributes, the hidden `ns-meta` cell, other cells, other pages and unknown attributes kept; a copy pasted in draw.io becomes a plain cell); identity matching in the specified order with the ambiguous case; link identity in either direction; the folder library (create, rename with the diagram name inside, move, delete, folders, collision refusal ignoring case, listing that hides dot entries and links, delete-folder refused if it holds other files); open in place (`TopologyLocation::File`); and the refusal to overwrite a file changed on disk since it was read (`ChangedOnDisk`, also for a file deleted since). `no_topology_data_reaches_sqlite` lists `store.db`'s tables and scans `store.db`, its `-wal` and `-shm` for a marker used as a device, topology and folder name, with a control that proves the scan sees database text.
- **Deviations.** (1) The skeleton `TopologyService` and its `nsn-core` types (`TopologySnapshot`, `TopologyView`, `DiscoveryRequest` and the rest) are removed, not revised: nothing used them and the local design shares nothing with them; `BackendError` gained `AlreadyExists` and `ChangedOnDisk`. (2) `TOPOLOGY_EDIT` is always set on Local; the folder is made on first use. (3) The old app's list has 15 kinds including `unknown`, so there is no 16th "plus Unknown". (4) A device without a position has no `mxGeometry` until T11 places it. (5) The default cell styles are a plain labelled rectangle and `endArrow=none`; the shape tables are T11. (6) A compressed page is refused with its reason until T13.
- **UI built (same day, after the owner's request to finish T10):** the **Topologies** section of the sidebar (`nsn-ui::topology_tree`, `shell/topologies.rs`: tree, New Topology, New Folder, Refresh, sort, search, inline rename, delete and delete selected, drag to move, the folder menu with Expand All and Collapse All; a deleted folder lists what it holds), the 2 s folder poll, File > Open… (`OpenTopologyFile`, the system chooser, one file, opened in place), Reveal (`App::reveal_path` on the folder or the selected row), the topology tab kind with its "No preview yet" view and the device and link counts (`views::TopologyView`), the palette's topology hits (`Group::Topologies`, `ItemKey::Topology`) and **Show Topology**, the topology dialog (`dialogs::TopologyDialog`: New topology, New topology folder, Delete) and the gallery scenes `sidebar-topologies`, `topology-menu`, `topology-folder-menu`, `topology-new` and `topology-tab-nopreview`, looked at on all three skins, dark and light (Linux, Xvfb, llvmpipe). The sidebar gained `RowKind::Document` and `SidebarSection::keep_empty`; `TopologySource` (with `FolderTopologySource`, the real library answered at once, for tests and the gallery) is the UI's view of `TopologyLibrary`; 16 tests in `crates/nsn-ui/tests/topology.rs`, including the poll under paused time. `docs/00` §16 rows are `M3-done (T10)`; `docs/06` §6 and §10 describe the section, the menus and the tab.
- **Review fixes.** The topology tab uses a new neutral `TabConnectionState::Document` (file icon, `fg.muted`); its header shows the name over the file path (truncated, tooltip with the whole path) with Reveal and the palette only; its status line has no connection state or grid size; the sidebar search says "Search" while Topologies shows and "Search sessions" otherwise.
- **UI deviations.** (1) The new-topology modal asks for a name only; the device checklist and discovery are T14 and T16. (2) Dragging moves files; the list is alphabetical, so there is no reorder. (3) Expand All and Collapse All act on every section, as they do in the Sessions menu. (4) A change that the 2 s poll or Refresh finds in a file already open in a tab is not shown: the tab reads the file when it opens (T12 reloads on change).

## M3-T11. Layout and export

**Rows:** §16.12 "Toolbar: Auto-layout dropdown" (re-scoped: a **Layout direction** choice, not four algorithms), "Toolbar: Save topology", and "Toolbar: Export > Export as PNG", "Export as SVG" and "Export as JSON". New, from the owner direction: Export as draw.io. `docs/00` §10 "2D topology canvas … auto-layouts, export png/svg/json" (the export half).

**Old app:**
- `frontend/src/lib/topologyLayout.ts:12-295` (the four layouts);
- `components/TopologyToolbar.tsx:480-546,841-890`;
- the draw.io style names are taken from draw.io's own sidebar files, `Sidebar-Cisco*.js` and `Sidebar-Networking.js` in the draw.io repository (Apache-2.0), and checked against one real export (below).

**Scope:**
- **Layout** in `nsn-topology`, through `rust-sugiyama` (the T10 spike chose it over `layout-rs`; dependency table and `docs/01` §6.13: remove self-loops first, pack the returned components side by side from their own bounding boxes). Input: devices and links; output: a point per device. It runs for devices **without a position in the file only**; a device that already has one is left where it is. Direction: top to bottom or left to right. Disconnected components are placed side by side; a 500-device fixture lays out in under 2 s and is deterministic. Positions are the cells' own geometry in the file; there is no other copy.
- **`.drawio` writer** (`quick-xml`): an uncompressed `mxfile` with one `diagram` named after the topology and an `mxGraphModel`.
  - Cells `0` and `1` as draw.io writes them, and the hidden `ns-meta` cell of T10.
  - A device is an `<object>` carrying `label` (the name), `netstacks_device_id`, `netstacks_kind`, `netstacks_address`, `netstacks_chassis_id`, `netstacks_session_id`, `netstacks_platform`, `netstacks_first_seen`, `netstacks_last_seen` and `netstacks_state`, wrapping an `mxCell` with a `style` chosen by kind from a table: `shape=mxgraph.cisco.routers.router`, `mxgraph.cisco.switches.…`, `mxgraph.networks.firewall`, `mxgraph.networks.server`, `mxgraph.networks.cloud`, and the rest, with the label below the icon. Where draw.io has no Cisco shape for a kind (a load balancer, a WAN optimizer) the table says which `mxgraph.networks.*` or plain labelled rectangle is used. **The style names are not guessed:** the task reads draw.io's sidebar sources and diffs the table against a real file saved by the draw.io desktop app, which is committed as a fixture.
  - A link is an edge `<object>` with `netstacks_link_id`, the two interface names and the protocol, an `mxCell edge="1"` with `source` and `target` pointing at the device cells, a label such as `Gi0/1 — Gi0/2`, and `endArrow=none` styles; a trunk or LAG shows its member count in the label.
  - Status colouring (T14) and the vanished style (T13) are style strings applied by one function, so they are written the same way everywhere.
- **SVG writer:** one coloured SVG of the map with labels and link labels at both ends (it is also what the preview renders, T12). **PNG:** that SVG rendered by `resvg` at a chosen scale (1×, 2×). **JSON:** the devices and links with their NetStacks attributes (versioned, for scripts, and re-importable by T13). No Mermaid, D2 or GraphML (owner, 2026-12-13).
- **Export menu** on the topology tab's toolbar and the library's context menu: **Export as draw.io…** (a copy of the file), **SVG…**, **PNG…**, **JSON…**, each through `prompt_for_new_path` with the right extension.
- **Save.** A topology that discovery (T15) or traceroute (T16) produced is **unsaved** until the user saves it: it lives in memory, its tab shows "Unsaved", and **Save topology** writes `<name>.drawio` into the folder (a name dialog; a collision is refused). Closing it asks through the Discard changes modal. An unsaved topology is never written to disk, the database or a temporary file.
- **No Graphviz, no `dot`, no external process.** A test fails the build if `std::process` appears in `nsn-topology`.

**Out of scope:** reading or merging an existing `.drawio` (T13), the tab (T12), and the in-app layout editor, force-directed, circular and grid layouts: draw.io's Arrange menu has them (Rows moved).

**Tests:**
- The layout is deterministic, keeps existing positions, handles cycles, a single node, no edges, and disconnected parts.
- The `.drawio` golden file for a ten-device fixture, and a parse of that output by `roxmltree` to prove it is well-formed XML with unique ids.
- **A fixture saved by the real draw.io desktop app (committed):** our reader opens it, it keeps the `<object>` attributes and the hidden cell after draw.io saved it, and it uses the same style names as our table.
- SVG parses through `usvg`; PNG has the expected size; JSON round-trips.
- An unsaved topology is not on disk until Save, a collision is refused, and Discard removes it.
- **The canary** scans an export for a community marker (none must appear).

**Gallery:** `topology-export-menu`, `topology-unsaved`. Evidence outside the gallery: the exported SVG and a screenshot of the `.drawio` file open in draw.io, if the owner has it (T17).

**Acceptance:** the four gates, and the rows read `M3-done (T11)`. `docs/01` §6 records `rust-sugiyama`, `quick-xml` and the layout decision.

## M3-T12. The topology tab: preview, cards and menus

**Rows:**
- §16.12 canvas gestures: left-click device (select, card), double-click device, click link (card), hover device, hover link, click empty space, mouse wheel, middle-button drag, hold Space and drag, Pan by drag, zoom in, zoom level readout, zoom out, reset view, Key: Esc, Toolbar: Layers dropdown.
- §16.12 Device right-click: Edit Device, Connect, AI: Analyze Device, AI: Show Config, AI: Troubleshoot, AI: Find Path To…, Focus Terminal, Open AI Assistant; Link right-click: both AI rows; Canvas right-click: Discuss this topology with AI; Multi-selection right-click: Clear selection.
- §16.12 Device detail card: header, Open Terminal; Link detail card: header, empty state; "Topology panel: Devices list for the open topology".
- §16.15.22 "Task Prompts" (narrowed to the topology and discovery prompts).

**Old app:**
- `components/TopologyTabEditor.tsx:993-1115,2554-3019`;
- `components/TopologyCanvas.tsx:2078,2541`;
- `components/DeviceDetailCard.tsx:352-407`, `components/LinkDetailCard.tsx`, `components/DeviceTooltip.tsx`, `components/LinkTooltip.tsx`;
- `components/ContextMenu.tsx:315-403`;
- `components/TopologyPanel.tsx:1324`;
- `components/PromptsSettingsTab.tsx:451`.

**Scope:**
- **A read-only preview** of the file. The map is the NetStacks SVG (T11) rendered by `resvg` to a pixmap and painted as a GPUI image in a new shared `widgets::ZoomSurface` (pan, zoom, reset, an overlay layer). It re-renders at the zoom level when zooming settles, so text stays sharp; panning moves the image. Hit-testing uses the model's rectangles, not pixels. Selection rings, hover, status chips and the "vanished" mark are GPUI overlays on top. Cells in the file that NetStacks did not make (a user's rectangles, text, shapes) are drawn from their geometry and fill and stroke colours only, as plain labelled boxes; the preview says "Open in draw.io for the full drawing" when it shows any. (The preview does not interpret draw.io's other style keys; owner decision, 2026-12-13.) The tab reads the file when it opens and again on **Reload** (T13); it holds nothing the file does not.
- **Gestures.** Click selects a device and opens its **card** (a compact popover: name, kind, address, vendor, platform, session link, last seen; interfaces and resources arrive with T14), click again or Escape closes it; Shift, Ctrl or Cmd toggles a multi-selection; double-click **connects** to the device's saved session (opens a tab, or focuses the open one); click a link for its card (both ends, interface names, protocol, last seen); hover shows a tooltip after 200 ms; click on empty space clears; the wheel zooms about the pointer (0.25× to 4×, step 0.1), middle-drag and Space-drag and plain drag pan; the zoom buttons, the percent readout and Reset sit in the toolbar. Keyboard: arrows move the selection to the nearest device, Enter opens the card, Escape closes it or clears the selection, `+`, `-` and `0` zoom.
- **The device list.** A list popover (shared `Popover` list) of the topology's devices with a status dot, "connected" where a session is open, and **Last discovered: <time>** at its head; clicking a row selects and centres it; double-click connects. It stands in for the old docked devices list.
- **Layers** menu: Devices, Connections, Grid, Other shapes (cells from the file that NetStacks did not make). The old Annotations layer is the file's other shapes.
- **Context menus** (`widgets::ContextMenu`): on a device, **Connect**, **Focus Terminal** (when a tab for its session is open), **Edit Device…**, then the AI group; on a link, the two Ask AI items; on empty space, **Discuss this topology with AI**; on a multi-selection, **Clear selection**. The AI items open the assistant popover (T5) seeded with a prompt and the **topology text**: a compact outline of the device, its interfaces and its neighbours, with names, never credentials; it passes the sanitizer like everything else. They send nothing until the user presses Send, and show the context chip.
- **Edit Device…** (a modal; add it to `docs/06` §6's list): name, kind (the 15 kinds), address, **saved-session link** (a picker), and the SNMP credential profile (T14). It writes the cell's attributes into the file (through the T13 merge, so the user's drawing is kept). It is a metadata dialog, not a drawing tool, and is how a device NetStacks found by address is tied to a session so double-click connects. A shape the user adds in draw.io without a NetStacks id is **not** a device here; it appears as an other shape.
- **Open in draw.io** and **Reload** are T13's; the toolbar slot for them is added there.
- **Task prompts** page: the topology prompt and the discovery prompt (editable with Reset, and Copy), used by the AI items above and by T15. The old script and workspace prompts are Dropped.
- **Hidden by capability:** the tab, its menus and its AI items appear only for the Local backend; AI items also need `ASSISTANT`.

**Out of scope:** drawing, moving, deleting or annotating anything (draw.io does that; the 37 rows listed under "Rows moved"), live status colours (T14), discovery and traceroute buttons (T15, T16), and controller topology.

**Tests** (a fake `TopologyLibrary`, a fixed SVG):
- Hit-testing, selection and multi-selection, the card contents, hover timing under paused time, pan and zoom bounds, keyboard navigation.
- Double-click opens or focuses the session tab; a device with no session says so; a session link whose session was deleted shows "session missing".
- The device list and the "last discovered" line; layers.
- Menu items by target and capability; AI items seed the popover with sanitized topology text (a community marker in a device's address field never appears).
- Edit Device validation, and that it changes only the `netstacks_*` attributes in the file.
- The preview draws foreign cells from geometry and colours, and shows the hint.
- The source scan covers `ZoomSurface`.

**Gallery:** `topology-preview`, `topology-card-device`, `topology-card-link`, `topology-device-list`, `topology-menu-device`, `topology-menu-canvas`, `topology-edit-device`, `topology-foreign-shapes`, `settings-ai-task-prompts`.

**Acceptance:** the four gates, and the rows read `M3-done (T12)`. `docs/06` §6 and §7 gain Edit Device and the topology cards; `docs/02` §7 records what GPUI's image path allowed.

## M3-T13. The draw.io round trip and import

**Rows:** §16.12 "Topology panel: Import topology JSON" (now **Import…**: a NetStacks JSON written as a new `.drawio` file). `docs/00` §10 "2D topology canvas … annotations" (the file keeps the user's annotations). New, from the owner direction: Open in draw.io, merge on re-discovery, link cells to sessions.

**Old app:**
- `components/TopologyPanel.tsx:1154` (import);
- `components/TopologyToolbar.tsx` (the JSON export shape);
- draw.io's file format: `mxfile`, `diagram`, `mxGraphModel`, `mxCell`, `object` (the draw.io documentation of the file format, cited in the code).

**Scope:**
- **Files in the folder** (T10) are the only copy. Every write is atomic (a temp file in the same folder, then rename), 0600, and the previous version is first copied to `.backup/<name>.<timestamp>.drawio` (the last five are kept).
- **Never overwrite what changed on disk.** Every read records the file's size and modification time and a hash. Before a write NetStacks compares them; if the file changed since it was read, it **re-reads and merges first** (below), and a file it cannot merge is left alone with an error that names it. This is the rule for a file in the folder and for one opened with **Open…**.
- **Open in draw.io.** A toolbar button and a menu item call `App::open_with_system(path)`. The system opens the file with whatever handles `.drawio`; GPUI gives no result. So the status line says "Opened <name>.drawio with your system's app for draw.io files", and the topology tab keeps a line under the toolbar until the file is first changed: "Edit it in draw.io. If nothing opened, install the draw.io desktop app (open source, Apache-2.0, from the diagrams.net or jgraph releases) and open the file from <path>." with **Reveal in Finder, Explorer or Files** (`App::reveal_path`) and **Copy path**. The release page opens through `open_url` with the modifier-click rule. We do not detect whether a handler exists (that is platform code, `docs/05` §5, v2).
- **Watching.** The runtime polls the open file's mtime every 2 s and offers **Reload** in the tab: "The file changed in draw.io". Reload re-reads the file into the preview.
- **The merge** (`nsn-topology::drawio`), run when discovery finishes (T15, T16), on a status refresh (T14), after Edit Device, and on **Reload**. Input: the file as it is on disk and the new facts. It parses the file into an element tree (`quick-xml`) that keeps **every element and attribute it does not understand**, then:
  1. Finds the page: the `diagram` whose name is the topology's, else the first. Other pages are copied through untouched. A compressed page (base64 of raw deflate) is read; the output page is uncompressed.
  2. For each device and link, matches by `netstacks_device_id` or `netstacks_link_id`, else by the identity rules of T10. A matched cell keeps the user's **geometry, style, size, colour, label edits, waypoints and extra attributes**; only NetStacks's own `netstacks_*` attributes and, where the user has not changed it, the label text are updated. A label the user edited by hand is kept and noted in `netstacks_label_edited`.
  3. **New** devices and links are added with a free position near their already-placed neighbours (one layout step outward, no overlap with any cell in the file); a new device with no placed neighbour goes in a free band below the drawing.
  4. **Vanished** ones (in the file, not seen this run) are **never deleted**: `netstacks_state=vanished` and `netstacks_vanished_at` are set and the style gains a dashed outline and reduced opacity. They return to normal if seen again.
  5. A device the user deleted from the file stays deleted: its id is listed in `ns-meta` as removed, so discovery does not re-add it (the id was in the "ever written" list and its cell is gone); the device list marks it "Removed in draw.io" with **Restore**.
  6. **Cells with no NetStacks id** (the user's shapes, text, containers, notes) are kept exactly as they are, in the same z order.
  7. A cell with a NetStacks id this file's `ns-meta` does not list (a file from another machine) is kept and reported as foreign in the preview.
  - If the file does not parse, nothing is written and the error names the line.
- **Import…** (the library header menu): a **NetStacks JSON** (T11, the file Export JSON writes) creates a new `.drawio` file in the folder with new stable ids. The old app's JSON and database are not imported (owner, 2026-12-13). An existing `.drawio` is opened with **Open…** (T10), not imported; a file with no NetStacks cells previews as other shapes only, with the hint.
- **Settings > Topology:** the folder (read-only text with **Reveal**), **Ask before running discovery commands** (on), **Mark vanished devices** (on), **Layout direction** default, and **Watch files for changes** (on).

**Out of scope:** an in-app editor of the file, draw.io's plugins, a draw.io account or cloud, a custom draw.io shape library (the stock Cisco and network libraries are used), diagrams.net web (no network call), and a chosen location for a topology's file (the folder, or Open… for one elsewhere).

**Tests** (fixtures committed, each cited):
- **Round trip:** export, edit by hand (move a cell, restyle it, add a rectangle and a text note, delete one device), merge a re-discovery, and assert the user's geometry, style, extra shapes and the deletion survive and the new device is placed near its neighbour.
- A vanished device is marked and un-marked; a link whose ends swapped matches.
- A compressed page is read and rewritten uncompressed; a second page is untouched; an unknown element and attribute survive byte for byte.
- A real draw.io desktop export of a user-edited diagram; a file with duplicate ids is refused; a file that does not parse leaves the file unchanged.
- **A file changed on disk between read and write is merged, not overwritten** (a test edits the file between the two); the atomic write and the five backups.
- Poll detects an external edit under paused time.
- Import of the NetStacks JSON produces a new file and **no SQLite row** (the T10 test again).
- The status line and hint after Open; Reveal and Copy path through fakes.
- The canary scans the folder and `.backup/`.

**Gallery:** `topology-open-hint`, `topology-reload`, `topology-vanished`, `topology-import-menu`, `topology-removed-in-drawio`, `settings-topology`.

**Acceptance:** the four gates, and the rows read `M3-done (T13)`. `docs/00` §10 and §16.12 record the round trip; `docs/01` §3 has "M3-T13 decisions"; `docs/03` §7 lists what the files hold (no credentials, ever).

## M3-T14. SNMP client and live status

**Rows:** §16.4 "Right-click on detected token: SNMP Stats"; §16.9.9 "SNMP: Community strings"; §16.12 "Toolbar: Live toggle", "Toolbar: Layers: Status filter", "Device detail card: Resources", "Device detail card: Interfaces", "Link detail card: Source and Destination interface sections", "SNMP interface quick look"; §16.15.8 "Editor: SNMP Community Strings". `docs/00` §10 "Live SNMP overlay" and §7 "Credential profiles … SNMP communities".

**Old app:**
- `agent/src/snmp/mod.rs:315-575` (get, walk, community trial), `:576-1188` (interface stats, bulk stats, resources, system info);
- `components/InterfaceSnmpQuickLook.tsx:229-460`;
- `components/DeviceDetailCard.tsx:307-380`;
- `hooks/useTopologyLive.ts`, `lib/topologyRateCalc.ts` (rates from two samples);
- `components/ProfileEditorDialog.tsx:839-899`;
- `agent/src/snmp/dest.rs` and `snmp/cli_exec.rs` (the via-jump path: ported with the credential handling changed, below).

**Scope:**
- **The `nsn-snmp` crate** (`docs/01` §2): a small trait over the chosen client (`snmp2`; decision above): `get`, `walk` with the bounds (a deadline, a row limit, a response budget, an increasing-OID stop), and the helpers the old module had: interface table and counters (`ifTable` and `ifXTable`, 64-bit counters preferred), a **two-sample rate** calculation that handles a counter wrap and a reboot, device resources (CPU and memory from the standard and the common vendor OIDs the old code used), system info (`sysName`, `sysDescr`, `sysUpTime`, `sysObjectID`), and a **community trial** (try each stored community on `sysName.0`). v1, v2c and v3 (USM with MD5 or SHA authentication and DES or AES privacy; the credentials as `Secret`).
- **Credentials.** SNMP communities live in credential profiles as the `{profile}:snmp-communities` vault record (the importer's id; a JSON array). The profile editor gets the **SNMP community strings** field (a secret list: type and Enter or **Add**, masked rows with a remove button, saving replaces the stored set; existing ones are never shown), and an **SNMPv3 user** group (user name, auth and privacy protocol, two secret fields) stored as `{profile}:snmp-v3`. A device's SNMP profile is chosen in Edit Device (T12) or taken from its saved session's profile. All of it resolves inside the runtime; the UI never holds a community.
- **Live toggle.** In the topology tab, **Live** starts a poll every 30 s (a setting, 10 to 300) for the devices that have an address and an SNMP credential, at most four at a time, with the bounds above, and stops when the toggle is off, the tab closes or the vault locks. The result is a `TopologyEvent` of states and rates (`Backend::topology().live_events()`; capability `TOPOLOGY_LIVE`, set for Local).
- **Status** per device: Up (answered), Warning (answered, an interface with errors or a link down), Down (no answer after the retries) and Unknown (not polled), each with an icon as well as a colour (`docs/06` §8). Link colour follows utilisation bands and error counts. **Preview:** device and link overlays, and the **Status filter** (Online, Warning, Offline, Unknown). **File:** on each **refresh** (a poll cycle, or a click on **Write status to file**) the status is written into the topology's `.drawio` file as a style change on the matched cells (a coloured outline, an icon in the label), through the T13 merge so the user's own styling elsewhere is kept, and a `netstacks_status` attribute. Live status is **held in memory only** and polling alone never rewrites the file; the file is written on **Refresh status** and at the end of a discovery.
- **Cards.** The device card gains **Resources** (CPU and memory bars) and **Interfaces (n)** (a collapsible list: status icon, speed, description, rates); the link card shows each end's interface name, status, speed, errors and rates; tooltips fill with rates while live.
- **SNMP quick look** from the terminal right-click on an interface token: a popover with in and out rate (two samples), errors in and out, discards, **Refresh**, **Retry** and Escape. It needs a saved session with a profile that has communities, as the old one (`ContextMenu.tsx:1099`).
- **Direct UDP, or through a jump host when the owner switches it on** (owner decision, 2026-12-13). UDP does not tunnel through SSH, so the only way to reach a device behind a jump host is to run net-snmp there. Each saved session used as a jump host gets a switch **Poll SNMP through this jump host**, **off by default**, stored with that session. A device is polled through the jump of its own chain (the last hop) when its switch is on; with it off the card says "Not reachable directly".
  - **Before it is turned on** a dialog lists exactly what will run on the jump host: the command below with the credentials shown as `<hidden>`, the `snmpget` and `snmpwalk` binaries, the target, the OIDs' roots and the user it runs as. The switch changes only on **Enable**.
  - **Credentials never reach a command line.** `ps` shows every argument of a process, so no `-c`, `-u`, `-A` or `-X` is used. net-snmp reads defaults from `snmp.conf` (`defVersion`, `defCommunity`, `defSecurityName`, `defSecurityLevel`, `defAuthType`, `defAuthPassphrase`, `defPrivType`, `defPrivPassphrase`) from the directories in `SNMPCONFPATH`. The channel runs one exec of the form `d=100 65534 65534 65534 100 65534mktemp -d) && trap 'rm -rf ""' EXIT && cat > "/snmp.conf" && SNMPCONFPATH="" snmpwalk -v<n> <target> <oid>`: `mktemp -d` makes a 0700 directory, and the `snmp.conf` text arrives on the channel's standard input, so the secret is in no argument and in no environment of another process, and the file is removed when the command ends. `SNMPCONFPATH` also stops net-snmp reading the jump user's own `~/.snmp`. Only the non-secret directory name is in the command text. Verify on the T17 smoke with `ps` run in a loop during a poll.
  - **Never logged.** The conf text is a `Secret` built in the runtime, written to the channel and dropped; the command text, the log and the card never contain it, and a test greps the channel traffic the fake server saw for the command line.
  - **net-snmp missing.** The script first checks `command -v snmpget snmpwalk`; when absent the card says "net-snmp is not installed on <jump host>" and the device is not polled. A wrong credential, a timeout and an unsupported v3 option are told apart by net-snmp's exit text.
  - Results are parsed from `-On -Oq`-style output by the same `nsn-snmp` parsers; the walk bounds apply on the NetStacks side.

**Out of scope:** SNMP SET, traps, MIB browsing, vendor-specific tables beyond the old module's.

**Tests (jump host):** a fake jump host (the in-process `russh` server) records each exec command and its standard input: no secret is in any command string, the conf text arrives on standard input into a 0700 directory, a device with the switch off sends nothing, the Enable dialog lists the commands, "net-snmp is not installed" shows on the card, and the output parsers read recorded `snmpwalk` text.

**Tests:** the in-process UDP agent for v1, v2c and v3 (GET, GETNEXT, GETBULK, timeouts, retries, a wrong community, a non-increasing OID, a truncated walk); the rate maths with a wrap and a reboot; resources and system-info parsing; the community trial; the profile editor's secret list (masked, replace, never shown) and the v3 group; the poll under paused time with a fake source; status mapping and the filter; the file write keeps the user's style elsewhere; the quick look states; Live stops on a lock. **The canary** gains a community and a v3 key marker through a poll, an error and the `.drawio` write. `NSN_SMOKE` runs `snmpd` (T17).

**Gallery:** `topology-live`, `snmp-jump-enable`, `topology-status-filter`, `topology-card-device-snmp`, `topology-card-link-rates`, `snmp-quicklook`, `profile-form-snmp`.

**Acceptance:** the four gates, and the rows read `M3-done (T14)`. `docs/01` §6 records the SNMP client and the decision date; `docs/03` §2.3 lists the `snmp-v3` record.

## M3-T15. Neighbour discovery

**Rows:**
- §16.5 "Tab context menu: Discover Topology"; §16.6 "Split pane menu: Create Group & Discover Topology" (re-scoped: **Discover Topology…**, since groups are Dropped).
- §16.12 "Toolbar: Enrich dropdown (Lookups…)", "Enrich: Discover neighbors (1 hop)", "Layers: Discovery filter", "Device right-click: Add to Discovery", New Topology dialog: sessions checklist and Discover Topology or Cancel, and Discovery modal: header, progress bar and log, Start Discovery or Cancel, Cancel Discovery, View Topology or Close, Retry or Close.
- `docs/00` §10 "Discovery".

**Old app:**
- `agent/src/discovery/orchestrator.rs:348-603` (per target), `cli_neighbors.rs:109-500` (CDP and LLDP parsers), `snmp_neighbors.rs` (LLDP-MIB and CDP-MIB walks);
- `components/NewTopologyDialog.tsx:169-238`, `components/DiscoveryModal.tsx:277`, `components/TopologyToolbar.tsx:277-297`;
- `agent/src/discovery/nmap.rs` (not ported).

**Scope:**
- **Two sources, both optional per run.**
  - **SNMP neighbours** (T14): LLDP-MIB (`lldpRemTable`, `lldpLocPortTable`) and CISCO-CDP-MIB (`cdpCacheTable`), plus `sysName` and `sysObjectID` for the device kind.
  - **CLI neighbours:** `show cdp neighbors detail` then `show lldp neighbors detail` (Cisco, Arista and Juniper forms), parsed by ports of `parse_cdp_output` and `parse_lldp_output` in `nsn-topology`, with the old fixtures copied and cited. Two more parsers for the same text (Junos `show lldp neighbors` and NX-OS) are added only if a fixture proves them.
- **How the CLI commands run.** Discovery runs a **fixed list of read-only commands** per target over the `BulkExec` path (a separate exec channel on a connection with the target's own credential profile, jump chain and trusted host keys; it never asks the user and never types into a terminal). The modal lists the exact commands and the sessions, and **Start Discovery** is the user's confirmation. A **Don't ask again** checkbox on the modal turns the confirmation off; it is remembered as the setting **Settings > Topology > Ask before running discovery commands** (on by default), which the user can switch back on there. With it off, **Discover Topology** starts at once, and the commands still show in the progress log. Each command is checked by the T3 classifier and a command that is not read-only is a programming error caught by a test. Telnet and serial sessions are not discoverable this way; for them the tab menu offers **Parse neighbours from this terminal's output**, which reads what the user ran themselves (owner decision, 2026-12-13).
- **The New Topology dialog** (extending T10's): the name, and a **Sessions to discover** checklist (the open tabs' saved sessions first, search, n of m selected, Select All and Deselect All); with none ticked it creates an empty topology. **Discover Topology** is disabled until a name and a target exist. The tab menu **Discover Topology…** and the split-pane menu's version open it with those sessions ticked; a device's **Add to Discovery** adds it to a running or next run.
- **The Discovery modal** (shared `Modal`; a new entry in `docs/06` §6): the title and topology name, the commands it will run, a progress bar with elapsed time and a timestamped INFO, OK, WARN and ERR log per device, **Start Discovery** or **Cancel**, **Cancel Discovery** while running (closing discards the results, said in a hint), **View Topology** or **Close** on success, **Retry** or **Close** on error. The old nmap line is gone; **Ask AI help** here is T6's button.
- **Building the model.** Each result merges into the topology by the T10 identity rules, assigns ids, records interfaces on both ends of a link (a link is created once when both ends report it), device kinds from `sysObjectID` and platform text, `last_seen`, and a **managed** or **neighbour** class (a device with a session or SNMP profile is managed; one only seen as a neighbour is a neighbour). A one-hop run from a device's menu (**Enrich: Discover neighbours (1 hop)**) adds its neighbours. When it finishes, the T13 merge writes the topology's `.drawio` file (a **New Topology** run creates its file only when the run succeeds; Cancel leaves nothing on disk) and the T14 status is written with it.
- **Enrich lookups** (the old Enrich dropdown, re-scoped): **Reverse DNS** and **AS** lookups for every device with an address, through the M2 enrichment sources (the AS source only when the owner has switched it on, `docs/03` §7); results fill the device's name and platform fields. No NetBox or LibreNMS (Dropped).
- **Layers: Discovery filter** (Managed, Neighbours) in the preview.
- A discovery run is the only thing in M3 that makes this app connect to a device without a person typing, and it does so only after the confirmation above (or the user's own "Don't ask again"), with read-only commands, and never through a terminal.

**Out of scope:** nmap (an external binary, Dropped), scheduled discovery, and any use of the jump host other than the opt-in net-snmp commands above.

**Tests:** the CDP and LLDP parsers on the old fixtures (Cisco, Arista, Juniper); the MIB walks against the in-process agent; identity merging on a second run (ids stable, a vanished device marked, a new one placed); `BulkExec` with the fixed commands against the in-process `russh` server, and that **only** those commands are sent; the classifier check on the list; Cancel stops the targets; a telnet session is not offered; the dialog's enable rules; the modal states with a fake service; the lookups through a fake resolver. `NSN_SMOKE` runs it against `snmpd` and a replayed neighbour output (T17).

**Gallery:** `topology-new-discover`, `discovery-confirm`, `discovery-running`, `discovery-done`, `discovery-error`, `tab-menu-discover`, `topology-layers-discovery`.

**Acceptance:** the four gates, and the rows read `M3-done (T15)`. `docs/00` §10 "Discovery" says what was kept and dropped; `docs/03` §7 records the exec path.

## M3-T16. Traceroute diagrams

**Rows:** §16.4 "Right-click menu: Visualize Traceroute / MTR"; §16.12 "Toolbar: Discover (traceroute topologies only)", "Topology panel: Paste Traceroute / MTR", "Traceroute dialog: paste area", "Traceroute dialog: Visualize Path / Cancel", "Terminal right-click: Visualize traceroute". `docs/00` §10 "Traceroute dialog".

**Old app:**
- `frontend/src/lib/tracerouteParser.ts:1-510` (traceroute, tracert, tracepath and `mtr --report`);
- `components/TracerouteDialog.tsx:104-151`;
- `components/Terminal.tsx:3879,3943`;
- `lib/tracerouteEnrichment.ts`;
- `agent/src/discovery/orchestrator.rs:603-899` (resolving hops).

**Scope:**
- **The parser** in `nsn-topology`: Linux and macOS `traceroute`, Windows `tracert`, `tracepath` and `mtr --report`, with headers, hops, timeouts, multiple addresses per hop and IPv6; the result is `{ destination, hops, complete }`. Deliberate difference: IPv6 and per-hop multiple addresses, which the old regex missed.
- **The dialog** (shared `Modal`, `docs/06` §6): a paste area (it takes the clipboard), a live preview of **Destination**, **Hops** and **Complete or Incomplete**, a parse error inline, **Visualize Path** (disabled until it parses) and Cancel. Opened from **Paste Traceroute / MTR…** in the Topologies section and from the terminal menu **Visualize Traceroute / MTR** (shown only when the selection parses, and it uses the selection).
- **The topology** is a chain: this computer's session (the source), each hop and the destination, with the round-trip times as link labels and `*` hops as "no reply" devices. Hop addresses are the device addresses; reverse DNS and, when switched on, the AS number and name (the M2 enrichment sources) fill the names, with a hop class (private or public) in the card, as the old tooltip did. It is an **unsaved** topology (T11): **Save topology** keeps it in the library, and the preview, the export and the `.drawio` are the same as any topology's.
- **Discover** (traceroute topologies only): runs T15's neighbour discovery for each hop that has a saved session or an SNMP credential, with the same confirmation.
- **No traceroute runs from this computer** and no `traceroute` or `mtr` binary is started (`docs/00` §10): the user ran it in a terminal, on a device, and we read the text.

**Out of scope:** running traceroute locally, a live path view, and ECMP drawing beyond listing multiple addresses on a hop.

**Tests:** parser fixtures for each tool, including partial and incomplete traces, `*` hops, IPv6 and multi-address hops; the dialog's live preview and enable rules; the terminal menu item appears only for parsable selections; the chain's ids and labels; Save keeps and close discards; hop lookups through fakes; Discover asks for the confirmation.

**Gallery:** `traceroute-dialog`, `traceroute-dialog-error`, `traceroute-topology`, `terminal-menu-traceroute`.

**Acceptance:** the four gates, and the rows read `M3-done (T16)`.

## M3-T17. Exit evidence and the owner's check

- **Feature rows.** Add a table to `docs/05` §1, "M3 exit evidence", covering every row this packet built (`docs/00` §§7, 8 and 10 and the 182 §16 rows). Each gets the tests that prove it (checked with `grep -rn "fn <name>"`) or a recorded manual check.
- **§16 rows.** Every M3 row reads `M3-done (Tn)` or `Dropped (owner 2026-12-13: draw.io is the editor)` or names where it moved and why. Add `M3-done` to the Target legend, recount the summary table by script, and update `docs/00` §10 and §16.12's notes for the draw.io design.
- **Smoke runs** (headless, driven with `xdotool` as in M2, with the tools from `nix-shell` and the version of each recorded):
  - **Providers:** a fake OpenAI-compatible server on loopback (a Rust example in the repository, no script in another language) for a streamed answer, a 401 and a cut stream; **Ollama** if the host has it (`NSN_SMOKE=1`, the local model's name in the record), else recorded as owed.
  - **Assistant:** ask about a visible `show` output; Preview matches the request the fake server saw; a password marker echoed in the terminal is gone from both; a chip inserts without Return into a local shell; Paste review for a multi-line chip.
  - **Proposals, both routes:** a fake provider that answers once with a marked block and once with a `propose_command` tool call; the same Send to terminal card appears, a click types without Return, and nothing is sent back to the model.
  - **Background suggestions:** with the switch off, a counting fake provider sees zero requests during a typing and command session; with it on, ghost text and the next-step strip appear, the indicator shows, Preview matches, and a password prompt and an echo-off line send nothing.
  - **TLS:** a fake HTTPS provider with a self-signed certificate is refused; with the custom CA it works; with Verify off the warning and the indicator show.
  - **Topology files:** no topology table or marker in `store.db` after a discovery, a rename and a delete.
  - **Canary** green with the API key, community, v3 key, known-secret and device-echo markers (below).
  - **SNMP:** `snmpd` from net-snmp with a v2c community and a v3 user: the quick look, the Live toggle and the status written into the `.drawio` on refresh.
  - **SNMP through a jump host:** a user-level `sshd` as the jump and `snmpd` behind it: enable the switch, poll, and watch `ps` in a loop during the poll to confirm no community or v3 key appears in any argument; the card text with net-snmp hidden from the jump's `PATH`.
  - **Discovery:** the CDP and LLDP parsers over a replayed transcript served by a user-level `sshd` `ForceCommand` as in M2; SNMP neighbours from `snmpd` where the MIB allows, else the in-process agent only.
  - **draw.io round trip:** a topology in `<data>/topologies/`, **Open in draw.io** (the owner's app if installed; on this host the open call and the status line are recorded and the file is edited by hand), re-discover, check the user's edits survived and a vanished device is dashed.
  - **Traceroute:** `mtr --report` output pasted (and `traceroute` if installed).
- **Architecture tests** (T7) and the **corpus gate** (T1) pass and are named in the table.
- **Gallery:** every M3 scene on the three skins, dark and light, captured and looked at, labelled "Linux, Xvfb, llvmpipe".
- **Gates:** the four local gates, and CI per the ground rules' caveat.
- **Owed,** with how to check each:
  - the draw.io desktop app opening the file on macOS and Windows (and a file association check);
  - a real Anthropic and a real OpenAI key against the live services;
  - SNMP against a real switch (v2c and v3), and CDP or LLDP discovery on a real device;
  - macOS and Windows CI;
  - the owner's Mac check with `./terminal-dev.sh --pull`.
- **Stop.** M3 ends when the owner has checked it on their Mac.

## Coverage note

All 219 rows of `docs/00` §16 whose Target is M3 are assigned: the 217 the owner's count started from, plus the two inline-autocomplete rows (§16.2 "Terminal inline autocomplete: Tab accepts, Esc dismisses" and §16.13 "Inline ghost suggestion in terminal") that the 2026-12-13 background-suggestions decision moves from Dropped to M3. A row counted in the summary table twice, such as the terminal right-click AI items listed in §16.4 and §16.13, is assigned once per listing. `grep '| M3'` finds the rows of §§16.1 to 16.14 (it misses the two returned rows until `docs/00` is edited); the 35 rows of §16.15 write their Target as "AI / M3" and are found with the Target column, not that grep. The duplicates of the two returned rows in the Dropped-excluded tables of §16.3 and §16.14 are updated with them.

| Task | §16 M3 rows built |
|---|---|
| T1 Sanitizer and corpus gate | 0 (closes `docs/00` §8 rows) |
| T2 Provider clients | 0 (closes `docs/00` §8 rows) |
| T3 Assistant service | 0 (closes `docs/00` §§7, 8 rows) |
| T4 Settings > AI | 14 |
| T5 Assistant popover | 29 |
| T6 Context and terminal entry points | 21 |
| T7 Proposals and the architecture test | 2 |
| T8 Background suggestions | 6 |
| T9 Profile, packs, quick prompts | 23 |
| T10 Topology files and library | 18 |
| T11 Layout and export | 5 |
| T12 Topology tab | 34 |
| T13 draw.io round trip and import | 1 |
| T14 SNMP and live status | 9 |
| T15 Neighbour discovery | 14 |
| T16 Traceroute | 6 |
| T17 Exit evidence | 0 |
| **Built** | **182** |
| Dropped: draw.io is the editor | 37 |
| **Total** | **219** |

### Rows moved

**To Dropped (owner 2026-12-13: draw.io is the editor), 37 rows of §16.12:** Canvas: drag device, drag on empty space (marquee), drag annotation, drag shape resize handle, double-click annotation, double-click empty space (Line tool), Connect tool; Key: V, H, D, C, T, S, L; Key: Cmd/Ctrl+Z, Cmd/Ctrl+Shift+Z or Y, Delete or Backspace; Toolbar: Select (V), Pan (H), Device (D) with type dropdown, Connect (C), Text (T), Shape (S), Line (L), Undo, Redo, hint text; Device right-click: Delete Device; Link right-click: Delete link; Annotation right-click: Edit Text, Delete, Bring to Front, Bring Forward, Send Backward, Send to Back; Multi-selection right-click: Delete N devices; Annotation properties panel. Reason: drawing, moving, annotating, ordering and undo are draw.io's job; the file keeps the user's work. The in-app delete rows are replaced by deleting the cell in draw.io (the device is then marked "Removed in draw.io", T13).

**Re-scoped, not dropped:** Auto-layout dropdown (one layout direction, because draw.io's Arrange has force, circular and tree layouts), Export PNG, SVG and JSON (kept, with draw.io added), Layers (Devices, Connections, Grid and Other shapes), Enrich lookups, "Create Group & Discover Topology" (Discover Topology…, because tab groups are Dropped), "AI > AI Memory…" (Conversations…), "Toggle AI Chat Panel" and "Open Chat Tab" (merged into the one popover action), Pin or Unpin (Keep open), Collapse (Escape), "Floating chat" and "Inline popup" (the one popover, opened at the pointer; no resize), Task Prompts (the topology and discovery prompts only), the Onboarding wizard (its AI step is the Providers page), "AI settings tab, Engineer tab, Memory tab, Script generator" (providers and keys, and the Engineer page; Memory and Script generator are Dropped), "Custom provider" (OpenAI-compatible only, owner 2026-12-13).

**Returned from Dropped to M3 (owner 2026-12-13, opt-in background suggestions), T8:** §16.15.20 "AI Automation: Command Autocomplete", §16.2 "Terminal inline autocomplete", §16.4 "Inline AI suggestion" and §16.13 "Inline ghost suggestion in terminal", with their duplicates in the Dropped-excluded tables. They run only while Settings > AI "Background suggestions" is on, which is off by default; this reverses the 2026-11-30 drop for users who switch it on.

## Owner decisions

- **Topology, option "A + B" (owner, 2026-12-13, final for the free standalone app).**
  - **A.** NetStacks writes native `.drawio` files, and **Open in draw.io** hands them to the user's draw.io desktop app (open source) for all editing. Re-discovery merges into the existing file and keeps the user's positions and edits: ids are stable and vanished items are greyed, not deleted.
  - **B.** A live, read-only map inside NetStacks, laid out by an off-the-shelf pure-Rust layout library, drawn from an SVG in GPUI, coloured by SNMP status, with double-click on a device to connect.
  - **Not built:** Mermaid or D2 export, GraphML, an in-app editor, annotations, layout editing, a 3D view, NetBox push. The rows that asked for them are Dropped with the reason "owner 2026-12-13: draw.io is the editor" (37 rows, listed under "Rows moved").
  - **Out of scope:** the enterprise controller's topology (snapshots, views, ADR-0014, Cytoscape). It changes daily and this packet is for the free netstacks-native app only; nothing here aligns with it.
  - **Considered and refused:** embedding draw.io in a webview, because it breaks the no-webview rule of `CLAUDE.md`.

- **Provenance (owner, 2026-12-13).** The owner holds the copyright of both the old app and this repository, so copying its text, prompts, patterns and fixtures is approved. Each copied file still cites its source commit.
- **SNMP client (owner, 2026-12-13).** `snmp2`, behind `nsn-snmp`'s own trait, with v3 in M3.
- **Topology files, no database (owner, 2026-12-13).** Topologies are plain `.drawio` files in `<data dir>/topologies/`, one per topology, and the file is the source of truth. No topology data goes into SQLite: the old app kept documents in a database and that was poor UX. The library is the folder listing, with Open… for a file elsewhere and Reveal in Files. Live SNMP status stays in memory and is written into the file only on refresh or re-discovery. A file changed on disk since it was read is never overwritten without merging.
- **TLS per provider (owner, 2026-12-13).** A working **Verify TLS certificate** switch per custom provider, on by default. Turning it off shows a warning and a persistent indicator on that provider. It is never offered for the built-in Anthropic and OpenAI endpoints. A custom CA file field stays. This overrides the earlier recommendation of no switch; T4 records it in `docs/03`.
- **Background suggestions (owner, 2026-12-13).** Opt-in, off by default, one switch in Settings > AI that enables next-step suggestions and terminal ghost-text autocomplete. While off, nothing calls a provider without a user action. When on, the same sanitizer path, Preview, token counting, a status indicator, rate limits, and never for secret prompts or echo-off. It only suggests. This reverses the 2026-11-30 ghost-text drop for users who opt in (T8).
- **How commands are proposed (owner, 2026-12-13).** Both routes, as a per-provider setting "How commands are proposed": **Marked block in the reply** (default) or **Provider tool call**, the latter only where the provider and model support it. Both produce the same Send to terminal card the user must click. A tool call is never executed by NetStacks and its result is never returned to the model. This overrides `docs/00` §8's "no tool use" for proposal-only tool calls; T7 updates `docs/00` §8 and `docs/03`.
- **Approved (owner, 2026-12-13).** This packet is approved ("move yes") and M3 is under way. The questions below are still the owner's to answer.

- **Remaining questions answered (owner, 2026-12-13).**
  - **HTTP client.** `reqwest` in `nsn-ai` (rustls, OS roots). T2 rewrites "the one HTTP client is the optional enrichment" in `docs/05` §1 and the list of what leaves the machine in `docs/03` §7.
  - **Layout.** `layout-rs` was to be confirmed by a one-day spike at the start of T10 against a 300-node fixture, with `rust-sugiyama` as the fallback and our own layered layout as the last resort. The spike failed `layout-rs` (500 nodes took 5 s against the 2 s T11 needs), so `rust-sugiyama` ships (T10 status, `docs/01` §6.13). Only a layered layout ships.
  - **Preview fidelity.** Approximate. NetStacks cells are drawn exactly; other draw.io cells by geometry and colour only, with the hint "Open in draw.io for the full drawing".
  - **SNMP through a jump host (changed from the recommendation).** Supported, opt-in. Each jump host has a switch **Poll SNMP through this jump host**, off by default. Before it is enabled a dialog shows exactly which commands will run. net-snmp's `snmpget` and `snmpwalk` run on the jump host over an SSH exec channel, as in the old app's `snmp/cli_exec.rs`, but credentials never appear in a command line: a `snmp.conf` in a 0700 temporary directory is written from the channel's standard input and `SNMPCONFPATH` points at it (T14 has the details). Nothing secret is logged, and the card says when net-snmp is missing on the jump host.
  - **Providers.** Anthropic, OpenAI-compatible and Ollama, with API keys and custom headers. No native Gemini, Vertex AI or OAuth2.
  - **Onboarding.** The profile form only; no chat interview.
  - **CLI discovery (changed).** The modal shows the fixed read-only command list and asks for confirmation, with a **Don't ask again** option remembered as the setting **Settings > Topology > Ask before running discovery commands**, which can be switched back on. Telnet and serial sessions keep **Parse neighbours from this terminal's output**.
  - **Importer (changed).** None: "None from old Tauri". M3 adds nothing to the NetStacks Terminal importer (no AI settings, profile, quick prompts, topologies or conversations).
  - **Show Interface and Show VLAN Info.** The syntax is guessed from the shape of the name (`show interface <name>`, `show interfaces <name>` for Junos forms, `show vlan id <n>`), typed without Return.
  - **Conversations and chords.** Conversations are kept until the user deletes them, with **Delete all conversations** in Settings > AI > Data security. The chords are `⌥⌘I` and `Ctrl+Alt+I` only.
  - **Dependencies.** `pulldown-cmark` (a new shared `widgets::RichText`) and `resvg` with `tiny-skia` as direct dependencies are approved.

## Open questions

None. All were answered on 2026-12-13; the answers are under "Owner decisions".
