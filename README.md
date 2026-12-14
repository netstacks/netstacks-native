# netstacks-native

> **Shelved, 2026-12-13.** M2 is complete and M3 stopped part-way. The reasons, and what to decide before resuming, are in `docs/05-plan.md` §1 (status).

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

Needs Rust (https://rustup.rs; the pinned toolchain installs itself). On macOS
it also needs the Xcode command-line tools (`xcode-select --install`). On
Windows run the script from Git Bash (part of Git for Windows) or MSYS2; it
needs Visual Studio Build Tools with the "Desktop development with C++"
workload. The first build takes 10 to 20 minutes. Unsigned macOS test builds
come from the "Test build" workflow in GitHub Actions.

On Linux the build links system libraries. The script checks for them and
names what is missing:

```sh
# Debian/Ubuntu
sudo apt install build-essential pkg-config clang cmake libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev libfontconfig1-dev libfreetype-dev libx11-xcb-dev libvulkan1 \
  mesa-vulkan-drivers libgl1-mesa-dev libegl1-mesa-dev
# Fedora
sudo dnf install gcc gcc-c++ clang cmake pkgconf libxkbcommon-devel libxkbcommon-x11-devel \
  wayland-devel fontconfig-devel freetype-devel libxcb-devel vulkan-loader \
  mesa-libGL-devel mesa-libEGL-devel
```

On NixOS (TorqOS included) nothing is installed system-wide: `shell.nix`
provides the libraries, and `./terminal-dev.sh` enters that shell by itself.
Running `nix-shell` by hand gives the same environment for plain `cargo`
commands.

On Linux, to put NetStacks in the application menu with its icon until there is an installer:

```sh
cp assets/icons/netstacks-native.desktop ~/.local/share/applications/
mkdir -p ~/.local/share/icons/hicolor/512x512/apps
cp assets/icons/netstacks.png ~/.local/share/icons/hicolor/512x512/apps/netstacks-native.png
```

The entry runs `netstacks-native` from your `PATH`.
