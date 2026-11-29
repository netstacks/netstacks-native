# spike-gpui (throwaway measurement spike)

Implements SPIKE-SPEC.md with GPUI (Zed's UI framework). One file: `src/main.rs`.

## Exact dependencies

```
gpui       = { git = "https://github.com/zed-industries/zed", rev = "9fa23a0cf0d173f29afc19998b029855ba298326" }  # main, 2026-11-29, crate version 0.2.2
gpui_linux = { git = "https://github.com/zed-industries/zed", rev = "9fa23a0cf0d173f29afc19998b029855ba298326" }  # default features: wayland, x11
```

- Features: gpui default (`font-kit`, `wayland`, `x11`, `windows-manifest`); gpui_linux default (`wayland`, `x11`).
- Renderer is wgpu 30.0.0 (gfx-rs/wgpu git rev cddb2f5d) via `gpui_wgpu`, Vulkan on Linux. AccessKit: accesskit 0.24.1,
  accesskit_unix 0.22.1, accesskit_atspi_common 0.19.1.
- crates.io `gpui` 0.2.2 was NOT used (stale, no AccessKit); the git rev's `gpui` also reports version 0.2.2.
- Dependency count: `cargo tree -p spike-gpui --edges normal | wc -l` = 1181 lines, 572 unique crates.
- Binary: 19,682,560 bytes (18.8 MiB), workspace release profile (fat LTO, strip, panic=abort).

### Three deviations from the brief, all forced

1. **No `gpui_platform`.** The README-recommended `gpui_platform` depends on `gpui_web`, which pins
   `unicode-properties = "=0.1.3"`. The shared workspace lockfile has `egui 0.37 -> epaint 0.37` needing `^0.1.4`.
   Cargo resolves target-specific dependencies for every target, so even on Linux the conflict is fatal:
   `failed to select a version for unicode-properties ... previously selected package unicode-properties v0.1.3 ... which satisfies dependency "=0.1.3" of package gpui_web`.
   Workaround: depend on `gpui` + `gpui_linux` directly and call `gpui::Application::with_platform(gpui_linux::current_platform(false))`
   (exactly what `gpui_platform::application()` does on Linux). Consequence: this spike is Linux-only as written;
   the Windows/macOS equivalents would be `gpui_windows::WindowsPlatform::new(false)` / `gpui_macos::MacPlatform::new(false)`.
2. **`taffy` downgraded in the shared `spikes/Cargo.lock`** from 0.15.1 to 0.15.0 (`cargo update -p taffy --precise 0.15.0`).
   gpui pins `taffy = "=0.15.0"` and the workspace lock had 0.15.1 (from slint/egui). The error cargo printed was misleading
   (`gpui_linux depends on gpui with feature wayland but gpui does not have that feature ... previously selected package i-slint-core`);
   a diff of a regenerated lock showed taffy was the only changed pre-existing package. Cargo.lock is shared, so this touches the other spikes' lock (one patch version of taffy).
3. **Needs a newer toolchain than the default stable (1.95.0).** At this rev gpui uses `std::mem::DropGuard`
   (`crates/gpui/src/app.rs:7`), stabilised in Rust 1.100; Zed's `rust-toolchain.toml` is 1.100.0 (bumped 2026-11-23).
   Verbatim with stable 1.95.0: `error[E0658]: use of unstable library feature drop_guard ... see issue #144426` (4 errors, gpui lib).
   Built instead with the installed `nightly-2026-11-05` (rustc 1.101.0-nightly 2d20b42b8): `cargo +nightly-2026-11-05 build --release -p spike-gpui -j 4`.
   The `rustc=1.95.0` line in results/gpui.txt is just the stable rustc that measure.sh reports; the binary was compiled by the nightly.
   Alternative not taken: a rev from 2026-05-27 (AccessKit landed, 1d029c5ff5) to 2026-08-09 (Zed bumped to 1.97) compiles with 1.95.

## Build

- First build, clean for the gpui graph (~570 crates, including wgpu, wayland/x11, zbus/atspi): **8 m 20 s** wall
  (user 18m31s), `-j 4`. That run ended in 5 trivial compile errors in my main.rs (private `Pixels.0`), after all dependencies had built.
- Second build (all deps cached, spike crate with fat LTO): **4 m 32 s** wall. Total clean build is therefore about 13 minutes at `-j 4`
  while another build was also using the machine.
- No warnings from the spike crate in the final build (earlier: deprecated `ScrollWheelEvent`/`on_scroll_wheel`, renamed `ScrollEvent`/`on_scroll`).

## Results (copy of results/gpui.txt, Xvfb + lavapipe, software Vulkan)

```
toolkit=gpui
date=2026-11-29T15:47:00Z
host=Linux 6.8.0-151-generic x86_64 cpu=8 rustc=1.95.0
renderer=Xvfb + Mesa llvmpipe/lavapipe (software)
binary_bytes=19682560
binary_mib=18.8
first_frame_ms_runs=398.1 401.2 419.4 389.5 480.8
first_frame_ms_median=401.2
idle_rss_kb_5s=150084
idle_threads_5s=35
idle_first_frame_ms=19.0
idle_rss_kb_first_frame=121452
cat_ms=6441.8
cat_frames=100
cat_mib=100
rss_kb_after_cat=203300
table_frames=998
table_ms=46512.0
table_avg_frame_ms=46.605
```

Caveats on the numbers:
- `first_frame_ms` is taken in a 1x1 `canvas()` paint closure in the root view, i.e. during the first paint, before the frame is
  presented. With `SPIKE_T0` unset (direct run) it reads about 19 ms (process-relative); with the launcher's T0 it is about 400 ms
  (this includes process creation, wgpu/Vulkan instance + lavapipe device init, X connection, font-kit).
- cat: 100 frames, about 64 ms/frame, bound by software rasterisation of about 30 lines x ~10 runs plus `TerminalModel::runs()`; GPU frame pacing
  is not the limit. Table: 998 frames at about 46.6 ms each (llvmpipe, 1200x800).
- No screenshot tool was available (no xwd/import), so I could not confirm visually that the table actually scrolls under
  `ScrollHandle::set_offset` or that glyph rendering looks right; the process runs all modes to completion and exits 0. Treat the
  table-scroll number as "frames produced", not "verified pixels".

## What was implemented (all in `src/main.rs`)

- Window 1200x800 `WindowBounds::Windowed`, title `NetStacks spike: gpui` via `TitlebarOptions`.
- Top bar: tabs (Terminal, Table), `Unknown host key…` button. `Ctrl+1/2` via a root `on_key_down`.
- Terminal: cell width from `text_system().advance(resolve_font(font("DejaVu Sans Mono")), 13px, 'M')`, fixed 18 px line height; model resized from the
  viewport each frame. Each line is a relative `div`; each run an absolutely positioned `div` with bg/fg, bold via `font_weight`, `whitespace_nowrap`.
  Cursor is an absolute filled block. `on_scroll` -> `model.scroll(+-3)`; any key -> bottom. Status line `fed N MiB, history N lines   host key: ...`.
- Table: `uniform_list` (10,000 rows, 28 px) in a `div` with a sticky header outside the list, `UniformListScrollHandle`; row click selects, Up/Down use
  `scroll_to_item(.., Nearest)`. Table mode sets `base_handle.set_offset(..)` by 20 rows per frame.
- Modal: `deferred(div().absolute().size_full().occlude().bg(rgba(0x000000aa)))` with a centered dialog; the two buttons are `track_focus` divs; focus starts on
  Cancel; the root `on_key_down` handles Enter (activates the focused button, no default), Escape (cancel), Tab/Shift+Tab (toggle between the two, never leaves the modal).
  The page behind is inert because the overlay `occlude()`s the mouse and the keyboard handler returns early while the modal is open.
- Modes via a 250 ms `cx.spawn_in` timer notify plus `window.request_animation_frame()` while feeding/scrolling; work happens in `Render::render`; `cx.quit()` at the end (exit status 0).
- Menus: `cx.set_menus([Menu::new("File").items([MenuItem::action("Quit", Quit)])])`, `cx.on_action(quit)`, `ctrl-q` binding.

## Accessibility (what was wired)

GPUI at this rev has a real AccessKit integration (`crates/gpui/src/_accessibility.rs`, `examples/a11y.rs`, landed 2026-05-27). An element is
exposed only if it has a `.id(..)` and a `.role(..)`. Wired: root `Application`; `TabList` containing two `Tab`s with `aria_selected`; open-modal `Button`;
terminal `Terminal` role with label; table `Table` with `aria_row_count/column_count`; header `Row` + `ColumnHeader`s; each visible row `Row` with
`aria_row_index`, `aria_selected`, and `Cell`s with `aria_column_index` and `aria_label` = cell text; status `Status` with the status text as label; modal `AlertDialog`
with label `Unknown host key` and `aria_description` containing host, key type, fingerprint and the sentence; `Button`s Cancel / Trust and connect.
Not available / not done: there is no `aria_modal` setter (grep of `aria_*` in `elements/div.rs`), so the dialog is not flagged modal to AT; the page behind is
not hidden from the AT tree while the modal is open (no `aria_hidden`/inert); `on_a11y_action` exists but is not needed (click handlers are used). Row/cell nodes are
only produced for the virtualised visible rows. Focus-ring is a border via `.focus(..)`.

AT-SPI dump (task item 4): under `dbus-run-session` + Xvfb the spike (`SPIKE_MODE=a11y`) ran and `accesskit_unix` activated the a11y bus:
`org.a11y.Bus` was auto-activated by the spike and `org.a11y.atspi.Registry` ("SpiRegistry daemon is running"), and `busctl --user list` showed two connections owned by the
spike-gpui pid (`:1.0`, `:1.1`) next to `org.a11y.Bus` (at-spi-bus-launcher) and at-spi2-registryd. `busctl --user tree org.a11y.atspi.Registry` fails with
`The name org.a11y.atspi.Registry was not provided by any .service files` because the registry lives on the separate AT-SPI bus, not the user bus. Reaching that bus
(`unix:path=/run/user/1000/at-spi/bus`) from the sandboxed shell failed (`busctl --address=... list`: `Operation not permitted`; `call ... GetChildren`: `Access denied`),
so I could not dump the node tree and did not disable the sandbox. The accessibility tree contents are therefore unverified here; only "AT-SPI registration happens" is confirmed.

## What GPUI cannot do natively (from reading the platform sources at this rev)

- **Native menus**: `App::set_menus` exists on all platforms. macOS (`gpui_macos/src/platform.rs:1180`) builds a real NSMenu main menu. Linux
  (`gpui_linux/src/linux/platform.rs:1050`) and Windows (`gpui_windows/src/platform.rs:959`) only store the menu description (`common.menus` / `state.menus`) and return it from
  `get_menus()`; nothing is shown (no Win32 HMENU, no DBusMenu/global menu). The app must draw its own menu bar (Zed's `title_bar/application_menu.rs` does this from
  `cx.get_menus()`). Linux `set_dock_menu` is a `todo(linux)` no-op; Windows `set_dock_menu` becomes a Jump List.
- **Window materials** (`WindowBackgroundAppearance`): variants `Opaque`, `Transparent`, `Blurred`, `MicaBackdrop`, `MicaAltBackdrop`.
  macOS `Blurred`: adds an `NSVisualEffectView` subclass (`BlurredView`) behind the content and makes the window non-opaque (`gpui_macos/src/window.rs:278,1950`).
  Windows: `Blurred` uses `SetWindowCompositionAttribute` (acrylic-style, accent state 4, `gpui_windows/src/window.rs:929`); `MicaBackdrop`/`MicaAltBackdrop` use DWM system backdrop types (Win11 only).
  Linux Wayland: `Blurred` asks the compositor via `ext-background-effect` (preferred) or `kde-blur` (wayland/window.rs:2510-2545); compositor-dependent. Linux X11: no blur at all; `Blurred`
  only selects an alpha visual (`update_transparency`), the same as `Transparent`. No Mica on Linux. Not exercised at runtime here (Xvfb has no compositor); the spike uses `Opaque`.
- Windows/macOS were not built or run; everything above for them is from source reading only.
- Fonts: system font via font-kit/fontconfig worked with `DejaVu Sans Mono` (installed); no bundled font needed on Linux.

## Crashes / warnings

- No crash or Vulkan/wgpu error output was seen in any mode (idle, cat, table, a11y) on lavapipe. Note the spike installs no logger (`log` output is invisible), so warnings
  from gpui/wgpu that go through `log` would not have been displayed; stdout/stderr were otherwise empty apart from the SPIKE lines.
- Build-time failures are listed under "Three deviations" above (gpui_web pin, taffy pin, DropGuard/toolchain).

## Update 2026-11-29 (after the per-spike workspace split)

The three deviations above were caused by the shared workspace. With each spike in its own
workspace (`[workspace]` in this Cargo.toml):

- `gpui_platform` resolves, so `main.rs` now calls `gpui_platform::application()` and the spike
  builds for macOS, Windows and Linux from the same source (`gpui_linux` is no longer named).
- No `taffy` downgrade is needed; the lockfile is this spike's own.
- Built with **stable Rust 1.100.1** (released 2026-11-25), pinned in `rust-toolchain.toml`; the
  nightly is not needed. The results in `../results/gpui.txt` are from this build (19.0 MiB).
- Orca screen-reader run: `../results/orca-gpui.log` (see `docs/02` §4).
