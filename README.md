# netstacks-native

Design repository for the native NetStacks terminal: a single pure-Rust desktop
binary that runs standalone (SSH/Telnet/SFTP, vault, AI assistant, topology) or
as a thin client to one or more NetStacks Enterprise controllers.

- `docs/` holds the design documents (00 to 06) and the ADR proposals.
- `spikes/` holds throwaway measurement spikes for the toolkit decision. Nothing
  in `spikes/` is product code.

## Run the app

```
./terminal-dev.sh            # build and run (only what changed rebuilds)
./terminal-dev.sh --pull     # pull the latest main first
./terminal-dev.sh --clean    # start fresh: deletes local data (asks first)
./terminal-dev.sh --logs     # print the newest log
./terminal-dev.sh --help     # everything else
```

Needs Rust (https://rustup.rs; the pinned toolchain installs itself) and, on
macOS, the Xcode command-line tools (`xcode-select --install`). The first
build takes 10 to 20 minutes. Unsigned macOS test builds come from the
"Test build" workflow in GitHub Actions.
