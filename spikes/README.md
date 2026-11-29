# Spikes: how to run them on your own laptop

These are throwaway measurement apps for `docs/02-toolkit-decision.md`. Each is
its own Cargo workspace (so their conflicting dependency pins never meet):

- `spike-egui/` egui 0.37 + eframe (crates.io)
- `spike-gpui/` GPUI from Zed's `main` at a pinned revision (git); needs Rust 1.100
- `spike-slint/` Slint 1.19 (crates.io)
- `spike-common/` the shared terminal model, data and probes (not a workspace member; a path dependency of each)

The numbers in `results/*.txt` recorded here were taken on a headless Linux
server under Xvfb with Mesa software rendering. Your laptop runs with a real
GPU and a real window manager, so your numbers and your eyes answer what the
server could not: menus, materials, window chrome, VoiceOver.

## 1. Set up (once per machine)

macOS (Apple silicon or Intel):

```sh
xcode-select --install            # Command Line Tools, if not present
curl https://sh.rustup.rs -sSf | sh   # if you have no rustup; else: rustup update
rustup toolchain install 1.100.1
git clone <this repository> netstacks-native && cd netstacks-native/spikes
```

Linux laptop (Ubuntu or Fedora, Wayland or X11):

```sh
# Ubuntu/Debian
sudo apt install build-essential pkg-config clang cmake libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev libfontconfig1-dev libfreetype-dev libasound2-dev libx11-xcb-dev libvulkan1 \
  mesa-vulkan-drivers vulkan-tools libgl1-mesa-dev libegl1-mesa-dev orca
# Fedora
sudo dnf install gcc gcc-c++ clang cmake pkgconf libxkbcommon-devel libxkbcommon-x11-devel \
  wayland-devel fontconfig-devel freetype-devel alsa-lib-devel libxcb-devel vulkan-loader \
  vulkan-tools mesa-libGL-devel mesa-libEGL-devel orca
rustup toolchain install 1.100.1
git clone <this repository> netstacks-native && cd netstacks-native/spikes
```

The first build of each spike takes 5 to 15 minutes (fat LTO). Later builds
of the same spike reuse the dependencies.

## 2. Build and run interactively

```sh
cd spike-egui   && cargo build --release && ./target/release/spike-egui
cd ../spike-gpui  && cargo build --release && ./target/release/spike-gpui    # uses rust-toolchain.toml (1.100.1)
cd ../spike-slint && cargo build --release && ./target/release/spike-slint
```

What to try in each (same behaviour in all three; `Ctrl` is `⌘` on macOS only
where noted):

1. **Terminal tab**: scroll with the wheel; press any key to jump to the
   bottom. Nothing is fed in interactive mode; run `SPIKE_MODE=cat
   ./target/release/spike-<x>` to watch 100 MB of coloured output stream in and
   note whether the window stays responsive while it does.
2. **Table tab** (`Ctrl+2` / `⌘2`): wheel-scroll through 10,000 rows; click a
   row; use Up and Down. Look for tearing, lag or blank rows.
3. **Unknown host key…** button: the modal opens with **Cancel** focused.
   Press **Enter** immediately: the status line must say `host key:
   cancelled`, never `trusted`. Press **Tab**, then **Enter**: now it says
   `trusted`. Reopen, press **Escape**: cancelled. While the modal is open,
   click the table behind it: nothing should happen.
4. **Menus and chrome** (what headless could not show): on macOS, does a menu
   bar appear with a File menu (gpui: yes, a real one; egui: no; Slint: a
   drawn-or-native MenuBar)? Does the window look like an app of this
   platform? Note the title bar, the shadow and the resize behaviour.
5. **IME**: if you have a CJK input method, open the modal and type into a
   field (the spikes have none; this check belongs to the next round, where
   a text field exists).

## 3. Measure

From `spikes/` (the script needs a display; on Linux run it from your desktop
session, not over SSH without `DISPLAY`):

```sh
./measure-desktop.sh egui
./measure-desktop.sh gpui
./measure-desktop.sh slint
```

Each writes `results/<toolkit>-<hostname>-<os>-<arch>.txt`. Please send those
files (or paste them). The fields match the server's `results/<toolkit>.txt`:
binary size, cold start to first frame (median of five, process creation
included), idle RSS at 5 s, 100 MB `cat` time and frames, 10k-row scroll
frames and average frame time.

## 4. Screen readers

### macOS, VoiceOver (the decisive check for `docs/02` and D-NAT-02)

1. Build and run `spike-gpui` and `spike-egui` (one at a time).
2. `⌘F5` turns VoiceOver on. With the spike window frontmost:
   - `VO+→` (Control+Option+Right) moves through the window: you should hear
     the two tabs ("Terminal, tab", "Table, tab"), the "Unknown host key…"
     button, and the status text.
   - Press the button (`VO+Space`). You should hear a dialog or alert named
     "Unknown host key" and "Cancel, button". `Tab`: "Trust and connect,
     button". `Escape`: back to the window.
   - `⌘2`, then `VO+→` into the table: do you hear rows or cells with their
     text ("ams1-core-0001", "10.0.0.1", …)?
3. Write down, per spike: what was spoken for each step, what was silent,
   and whether VoiceOver's cursor followed keyboard focus (gpui has open
   upstream bugs about focus not following; this is exactly what decides the
   gate in D-NAT-02).
4. `⌘F5` turns VoiceOver off.

### Linux, Orca

1. Run the spike from your desktop session with accessibility enabled
   (GNOME: Settings → Accessibility → Screen Reader, or `Super+Alt+S`).
2. Same steps as VoiceOver, using `Tab`/`Shift+Tab` and the arrow keys. Orca
   announces focus changes; the server's run already shows egui and gpui
   announcing the dialog, both buttons and the tabs (`results/orca-*.log`).
   What the server could not test is a GNOME session with a real compositor,
   so note anything different.

### Windows, Narrator (if a Windows machine is at hand later)

`Ctrl+Win+Enter` toggles Narrator; `Tab` through the window; the same four
steps. gpui on Windows needs the MSVC toolchain and Visual Studio C++ tools.

## 5. What to send back

- `results/*-<hostname>-*.txt` from §3.
- A few lines per spike from §2 items 3 and 4 and from §4 (spoken text,
  silence, focus following).
- A screenshot of each spike on macOS with the modal open, so the chrome and
  menu bar are on record.

## 6. Screenshots taken on the server

`screenshot.sh <toolkit>` captures three PNGs per spike under Xvfb (software rendering, openbox
window manager, so the title bar is openbox's, not the platform's):

- `results/shot-<toolkit>-modal.png`: the unknown-host-key modal as it opens (Cancel focused)
- `results/shot-<toolkit>-terminal.png`: the terminal tab while 100 MiB streams in
- `results/shot-<toolkit>-table.png`: the 10,000-row table

They show rendering, colours and layout only. Platform chrome (menu bar, materials, traffic
lights) can only be seen on a real desktop.
