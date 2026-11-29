# spike-egui

Throwaway egui spike for the toolkit decision. Behaviour per `../SPIKE-SPEC.md`.

## Versions (exact, from Cargo.lock)

- eframe 0.37.0, egui 0.37.0, egui-wgpu 0.37.0, egui_extras 0.37.0 (TableBuilder)
- wgpu 30.0.2, winit 0.30.13, accesskit 0.25.2, accesskit_unix 0.24.1
- rustc 1.95.0, edition 2024, workspace release profile (fat LTO, 1 CGU, strip, panic=abort)
- Features: defaults for eframe (wgpu renderer, accesskit, default fonts, x11 + wayland) and egui_extras. No extra features.
- `#![forbid(unsafe_code)]` in the spike.

## What was built

One file, `src/main.rs`. Top `Panel` with two `selectable_label` tabs (Terminal, Table) and an
`Unknown host key…` button; `CentralPanel`; bottom `Panel` status line. Ctrl+1/Ctrl+2 switch tabs.

- Terminal: `TerminalModel` resized from the measured cell (`fonts_mut(|f| (glyph_width(mono13,'M'), row_height))`);
  one `rect_filled` per non-default-bg run and one `painter.text` per run; cursor is a filled block.
  Wheel (`smooth_scroll_delta`, 50 pt per notch) scrolls +-3 lines per notch; any key/text event scrolls to bottom.
  Bold is not rendered (egui has no bold monospace face by default; the spec did not require it).
- Table: `egui_extras::TableBuilder`, sticky header, `body.rows(28.0, 10_000, ..)`, every cell is a
  `selectable_label` (click selects), Up/Down move selection and `scroll_to_row` follows it.
  Table mode drives `vertical_scroll_offset` by 20 rows per frame, then reverses.
- Modal: `egui::Modal` (dimmed backdrop, page behind inert). Focus is requested on Cancel when it opens.
  Enter activates only the focused button (egui Button behaviour). Escape cancels (consumed manually; backdrop click does NOT close).
  Tab stays inside the modal (egui limits focus to the top modal layer). Result shown in the status line.
- Modes: Idle uses `request_repaint_after(250ms)` and `ViewportCommand::Close` after the timeout; Cat and Table call `request_repaint()` each frame. Exit status 0 in all runs (no `process::exit` needed).

`first_frame_ms` is taken at the first `App::ui` call, i.e. before the first frame has been presented/swapped.

## Accessibility (AccessKit)

egui builds an AccessKit tree automatically; wired:
- Tabs: `selectable_label` ("Terminal", "Table"). Buttons: "Cancel", "Trust and connect", "Unknown host key…" (automatic labels).
- Table rows: every cell is a `selectable_label`, so each exposes its text and selected state.
- Modal: heading "Unknown host key" plus the host, key type, fingerprint and sentence labels.
- Terminal grid: painted pixels have no semantics, so the grid rect is allocated with
  `Sense::focusable_noninteractive()` and `response.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Terminal: <visible lines joined by \n>"))`.
  Lines are rebuilt only when the closure runs (AccessKit active).

Tree dump under Xvfb with a private D-Bus session (see results below): the app does NOT appear on the AT-SPI bus
unless the session reports accessibility enabled. With the exact command from the task (nothing sets
`org.a11y.Status IsEnabled`), `busctl --user tree org.a11y.atspi.Registry` fails with "The name org.a11y.atspi.Registry was not provided by any .service files"
(the registry lives on the separate a11y bus, not the session bus); `busctl --user list | grep -i a11y` shows only `:1.0 spike-egui` and
`org.a11y.Bus` (auto-activated by the app, so accesskit_unix did probe it). The app is not registered with the registry in that case.
After `busctl --user set-property org.a11y.Bus /org/a11y/bus org.a11y.Status IsEnabled b true` before launch, and querying the a11y bus
(`busctl --address=$(busctl --user call org.a11y.Bus /org/a11y/bus org.a11y.Bus GetAddress ...)`), the Registry root has one child
`:1.0 /org/a11y/atspi/accessible/root` (name "spike-egui") with 17 child nodes. Names read back via the `Name` property:
"Terminal" (tab), "Table" (tab), "Unknown host key…" (button), "Cancel", "Trust and connect", "Unknown host key" (heading),
"Host: core-rtr-01.example.net:22", "Key type: ssh-ed25519", "Fingerprint: SHA256:...", "This host has not been seen before.",
"fed 0 MiB, history 0 lines" (status), "Terminal: \n\n..." (grid, empty because nothing was fed in a11y mode), and a few unnamed container nodes.
Not verified: roles (I only read names), real screen reader behaviour (no Orca here). Observation: the page behind the modal
(tabs, grid) is still present in the AT tree, i.e. egui does not mark it inert for assistive tech, only for pointer/keyboard input.

## What egui cannot do natively

- No native menu bar (macOS NSMenu, GTK/Win32 menus): egui has `egui::MenuBar` drawn inside the window only. A real OS menu bar needs platform code (e.g. `muda` crate) from us.
- No window materials (vibrancy/Mica/acrylic): the surface is an opaque wgpu swapchain; transparency is possible (`with_transparent`) but blur/materials need platform code.
- No native widgets or native text input behaviours (IME is supported through winit, but spell check, native context menus, etc. are not).
- Native-looking modal sheets, system file dialogs: not provided (rfd would be needed).
- Terminal rendering is immediate-mode: the whole grid is re-tessellated every frame in Cat mode.

## Workarounds / deviations

- **Workspace dependency conflict (important).** At the time of the build `../Cargo.toml` contained spike-gpui, whose
  `gpui_web` pins `unicode-properties = "=0.1.3"` while `epaint 0.37.0` (egui) requires `^0.1.4`. `cargo build --release -p spike-egui`
  from `spikes/` therefore fails at resolution ("failed to select a version for `unicode-properties`"). I may not edit the workspace, so I built from a
  scratch workspace containing only spike-common and spike-egui (same `[workspace.package]`, same `[profile.release]`, copy of Cargo.lock; sources symlinked),
  with `CARGO_TARGET_DIR=spikes/target-egui`, and copied the resulting binary to `spikes/target/release/spike-egui` so `measure.sh egui` could run unmodified.
  The profile is identical so the binary is comparable. Fixing it for real means one of: drop `=0.1.3` upstream/patch it in gpui, or give each spike its own workspace.
- wgpu worked under Xvfb with `LIBGL_ALWAYS_SOFTWARE=1 VK_ICD_FILENAMES=.../lvp_icd.x86_64.json` (lavapipe); no `WGPU_BACKEND` override needed.
- egui 0.37 API changes met: `App::ui(&mut self, ui, frame)` replaces `update`; `Panel::top/bottom(...).show(ui, ..)`; `fonts_mut` needed for `glyph_width`;
  `WidgetType` renamed `Role`; `Id::new` deprecated in favour of `Id::unique`; `raw_scroll_delta` removed (used `smooth_scroll_delta`).
- Cell height from `row_height` (font line height), not a fixed 13 px.

## Build time

- Clean release build (`-j 4`, fat LTO, machine shared with other builds): 4m47s for the first attempt that failed on my own typos at the very end (deps compiled), 9m50s for the first full attempt with other builds running concurrently, 5m39s for the clean-ish build in the scratch workspace after a lockfile change.
  Best figure for a clean build of all dependencies plus the final LTO link: about 5.5 to 10 minutes depending on machine load.
- `touch src/main.rs` then rebuild: 4m56s (fat LTO and 1 CGU re-run over the whole dependency graph; nothing but the spike crate recompiled).
- Binary: 15,292,248 bytes (14.6 MiB), stripped.

## Measurements (`results/egui.txt`)

```
toolkit=egui
date=2026-11-29T15:32:31Z
host=Linux 6.8.0-151-generic x86_64 cpu=8 rustc=1.95.0
renderer=Xvfb + Mesa llvmpipe/lavapipe (software)
binary_bytes=15292248
binary_mib=14.6
first_frame_ms_runs=276.6 261.9 261.3 269.7 353.7
first_frame_ms_median=269.7
idle_rss_kb_5s=135320
idle_threads_5s=22
idle_first_frame_ms=13.6
idle_rss_kb_first_frame=111308
cat_ms=6676.6
cat_frames=100
cat_mib=100
rss_kb_after_cat=180376
table_frames=998
table_ms=49363.4
table_avg_frame_ms=49.462
```

Notes: software rendering (llvmpipe/lavapipe) at 1200x800 dominates `table_avg_frame_ms` (49 ms) and `cat_ms`; compare toolkits only against each other under the same renderer.
`table_frames=998` is 500 frames down and 500 up at 20 rows per frame (plus rounding at the ends). Cold start median 270 ms includes process creation, Xvfb attach, wgpu adapter and device init.
Idle thread count at 5 s: 22.

## Crashes and warnings

- No crashes. No compiler warnings in the final build.
- During the a11y run the app activates `org.a11y.Bus` on the session bus; no stderr output from egui/eframe in any mode (stderr was discarded by measure.sh for the measured runs).
- One earlier 8 s wall time for a 2 s idle run was machine load from concurrent builds; re-run was 1.4 s.

## Update 2026-11-29 (after the per-spike workspace split)

Each spike is now its own workspace, so `cd spike-egui && cargo build --release` works directly;
the scratch-workspace workaround above is no longer needed. Rebuilt and re-measured on a quieter
machine: see `../results/egui.txt` (the earlier 49 ms table frames were load, not egui).
