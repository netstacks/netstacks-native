# netstacks-native

A single pure-Rust native desktop binary: the NetStacks terminal in standalone
mode (SSH, Telnet, serial, SFTP, vault, assistant, topology) and as a thin
client to NetStacks Enterprise controllers. The design is in `docs/` and is
binding; the spikes in `spikes/` are throwaway and are not product code.

## Binding documents

- `docs/01-architecture.md`: crates, the `Backend` trait, threading, errors, state.
- `docs/02-toolkit-decision.md`: GPUI, pinned to a Zed revision; only `nsn-ui` imports it.
- `docs/03-security.md`: vault, secrets in memory and logs, sanitizer, host keys.
- `docs/06-ui.md`: tokens, skins, modal and popover rules.
- `docs/12-m3-packet.md`: the current work packet, with its stop line (`docs/08` M0, `docs/09` M1 and `docs/10` M1.5 are complete; `docs/11` M2 is built and awaits the owner's Mac check; `docs/12` M3 was approved on 2026-12-13). **The project is shelved as of 2026-12-13** (owner); see `docs/05` §1 status before starting any work.

## Hard rules

- `#![forbid(unsafe_code)]` in every crate. Dependencies may use unsafe; we never do.
- No platform code of ours in v1: no objc, AppKit, Win32, GTK calls, no shim crate. Anything that needs it is a v2 item in `docs/05` §5; say so instead of building it.
- No dead code, no placeholders, no `todo!`, `unimplemented!`, `#[allow(dead_code)]`, no stubbed features. A feature a backend cannot serve is hidden by capability.
- No Python anywhere. No JavaScript, no webview, no sidecar, no IPC, no localhost server.
- Contract types for the controller come from `netstacks-contracts` (git, pinned); never hand-write an API shape.
- Secrets are `Secret<T>`; nothing secret reaches the UI thread except user input; nothing secret reaches a log.
- Every crate ships its tests. CI runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` (pedantic on), `cargo test`, `cargo deny check`.
- Rust toolchain: `rust-toolchain.toml` (1.100.1). Edition 2024.
- UI is built only from the shared `nsn-ui::widgets` components (dialog, form building blocks, popover, button, text field). No one-off modal, popover, form layout or button styling in feature code: add or extend a shared widget instead (owner rule; `docs/06` §10).
- Update docs in place when a decision changes; do not start parallel plans.
- Commit only when asked. Commit trailer: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Working on a packet

Take tasks from `docs/12-m3-packet.md` in its order, one task per branch.
For now the owner wants no pull requests: when a task's acceptance checks
pass locally, fast-forward it into `main` and push. Stop at the packet's stop
line. If a task cannot be done as specified, merge what is done, record what
is blocked and why in the packet, and stop.
