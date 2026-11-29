# spike-slint (throwaway)

Slint 1.19.1 implementation of SPIKE-SPEC.md. Files: `Cargo.toml`, `build.rs`,
`ui/app.slint` (252 lines), `src/main.rs` (281 lines).

## Versions and features

- `slint = "1.19"` resolved to 1.19.1, `slint-build = "1.19"` 1.19.1 (default features).
- Default features in 1.19: `std`, `backend-default` (winit), `renderer-femtovg`,
  `renderer-software`, `accessibility`, `compat-1-2`, `system-tray`.
- Resolved relevant crates: winit 0.30.13, femtovg 0.28.0, accesskit 0.25.2,
  accesskit_unix 0.24.1, parley 0.12.0, rustc 1.95.0, edition 2024.
- Renderer used: femtovg (OpenGL) on Mesa llvmpipe under Xvfb. It worked, no
  fallback to the software renderer was needed. `SLINT_BACKEND` was not set.
- Style: `fluent`, chosen at compile time in `build.rs`
  (`CompilerConfiguration::with_style("fluent")`). The style is baked into the
  generated code. It cannot be switched at runtime (only via the `SLINT_STYLE`
  env var at compile time or by compiling several styles into the binary
  yourself). Fluent follows the system colour scheme for its own widgets
  (the Buttons), the rest of the UI is hard-coded dark.

## What was built

- Window 1200x800 titled `NetStacks spike: slint`; tab bar (custom `Tab`
  component, Terminal / Table), `Unknown host key...` Button, Ctrl+1 / Ctrl+2.
- Terminal: `TerminalModel` runs -> `VecModel<TermLine>`, each line a
  `VecModel<Run>` (`col`, `text`, `fg`, `bg`, `bold`). Each line is a
  `Rectangle`; each run is a `Rectangle` (background, `x = col * cell-w`) holding
  one `Text` (DejaVu Sans Mono 13px, weight 700 when bold). Cursor is one extra
  `Rectangle`. A new outer model is pushed only when the grid is dirty (fed
  bytes, scroll, resize, host-key status change).
- Cell size: a hidden `Text` of 40 "M" in the grid font; `cell-w = preferred-width / 40`
  (7.85 px, a single "M" gave 8 px because preferred size is rounded up, which
  would drift 2% across 150 columns), `cell-h = preferred-height` (16 px).
  The model is resized from the window size (`root.width`, `root.height`
  minus the 44 px bar and 24 px status line), re-checked on every frame.
  Result at 1200x800: 152 x 45 cells.
- Table: std-widgets `ListView` (instantiates only visible rows) over a
  `VecModel<RowData>` of 10,000 rows, 28 px rows, sticky header outside the
  ListView, click selects, Up/Down move selection and adjust `content-y` to keep
  it visible. Fixed column widths (70/220/180/120/200/140).
  Programmatic scroll: Rust sets a `table-y` property that is two-way bound to
  `ListView.content-y` (`viewport-y` is deprecated in 1.19).
- Modal: full-window dim `Rectangle` (`#000000b0`) with an empty `TouchArea`
  that swallows pointer events, plus a `FocusScope` for keys. Cancel gets focus in
  `init` (`cancel-btn.focus()`). Escape cancels. Tab/Backtab are handled in the
  FocusScope and toggle between the two buttons, so focus cannot leave the
  modal. The root FocusScope rejects keys while the modal is open.
  Std `Button` (fluent) activates on Space or Return **when it has focus**
  (`widgets/fluent/button.slint`: `event.text == Key.Space || Key.Return`).
  It has no default-button behaviour (`primary` is only styling), so nothing to
  avoid. Verified under Xvfb with xdotool: opening, Enter on Cancel closes with
  `host key: cancelled`; Tab, Enter gives `host key: trusted`.
- Status line text: `fed N MiB, history M lines` plus `host key: ...`.
- Exit: `slint::quit_event_loop()`; `main` returns normally (exit 0).

## Frame source

`Window::set_rendering_notifier` works with femtovg; the spike uses its
`AfterRendering` state as "a frame" (calls `probe.frame()`, feeds the model,
sets properties, `request_redraw()` in Cat/Table). A 250 ms `slint::Timer`
heartbeat calls `request_redraw()` so the Idle exit check keeps running. If the
notifier is unavailable (software renderer), the code falls back to a 4 ms
repeated Timer calling the same step function (that path was **not** exercised).
Setting properties from inside the notifier worked without problems.
The first frame is therefore the first completed render, not the first timer tick.

## Element count for the terminal grid

One element per line, two per run (background Rectangle + Text), plus the
cursor and the grid root. At 152 x 45 cells:

- Idle screen (4 KiB of generated output, mostly blank lines): 456 elements.
- After the 100 MiB cat (steady stream, ~11 runs per line): 576 elements.
- Roughly `1 + 45 + 2 * runs`; the generator's colour changes give ~5 runs/line
  (blank trailing space is merged into the last run).

Every run is also an accessible Text node (see below), so ~214 label nodes exist
for the Idle grid.

## Results (results/slint.txt, Xvfb + llvmpipe, 8 cores, shared with other jobs)

```
toolkit=slint
date=2026-11-29T16:03:33Z
host=Linux 6.8.0-151-generic x86_64 cpu=8 rustc=1.95.0
renderer=Xvfb + Mesa llvmpipe/lavapipe (software)
binary_bytes=17346696
binary_mib=16.5
first_frame_ms_runs=363.8 365.4 364.6 355.1 361.5
first_frame_ms_median=363.8
idle_rss_kb_5s=165876
idle_threads_5s=23
idle_first_frame_ms=191.9
idle_rss_kb_first_frame=146408
idle_grid_elements_idle=456
cat_ms=6942.0
cat_frames=100
cat_mib=100
rss_kb_after_cat=215152
grid_elements=576
table_frames=997
table_ms=30273.8
table_avg_frame_ms=30.365
```

Notes: the table loop was 16.5 ms/frame on an earlier, quieter run and 30 ms in
the measure.sh run (other builds were running on the box), so treat the table
number as +/- 2x. Cat: 100 frames, 69 ms per 1 MiB frame including parsing and
rebuilding the model (software GL).

## Build

- Release profile from the workspace (fat LTO, codegen-units 1, strip, panic=abort).
- **The workspace as it stands does not resolve**: `cargo build --release -p
  spike-slint` from `spikes/` fails in dependency resolution
  (`unicode-properties` is pinned `=0.1.3` by `gpui_web` and required `^0.1.4`
  by `epaint 0.37`/egui). Not touched, as instructed. I built in an
  out-of-tree workspace (copy of the workspace `Cargo.toml` with members
  `spike-common, spike-slint`, symlinked to these directories, identical
  profile, `-j 4`) and copied the binary to `spikes/target/release/spike-slint`
  so `measure.sh slint` could run. `spikes/Cargo.lock` was therefore not
  updated with slint.
- Wall time, `-j 4`, cold cache (other jobs running at the same time): about
  10.5 min to compile all dependencies up to the build script, then 4.5 min for
  the final crate plus fat LTO link; roughly 15 min total clean. Incremental
  rebuild after touching only `.slint` or `main.rs`: 4.5 min (the LTO link
  dominates).
- Binary: 16.5 MiB stripped.

## Accessibility (AT-SPI under Xvfb + dbus-run-session, SPIKE_MODE=a11y)

Slint 1.19 uses AccessKit (accesskit_unix) via winit. In a fresh
`dbus-run-session` the app itself activated `org.a11y.Bus` and
`at-spi2-registryd` (no packages installed). `busctl --user tree
org.a11y.atspi.Registry` fails ("not provided by any .service files") because
the registry lives on the separate a11y bus, not the session bus; the session
bus only lists `org.a11y.Bus` and the spike (`:1.0`, `:1.1`). On the a11y bus
(`unix:path=/run/user/1000/at-spi/bus`) the registry root has one child, the
app (`:1.0 /org/a11y/atspi/accessible/root`, name `spike-slint`). Walking it
with `GetChildren` / `Name` / `Description` / `GetRole`:

```
root "spike-slint"                         role 75 (application)
  "NetStacks spike: slint"                 role 23 (frame)
    "MMMM...(40)"                          role 29 (label)   <- my hidden measuring Text, should be accessible-role: none
    "Views"                                role 38 (page tab list)
      "Terminal"                           role 37 (page tab)  [+ label child]
      "Table"                              role 37 (page tab)  [+ label child]
      "Unknown host key..."                role 43 (push button)
    "Terminal"                             role 49 (from accessible-role tab-panel; code not decoded)
      ~214 label nodes, one per text run ("00000000", " GigabitEthernet0/0/0  up  up  ", "7919", ...)
    "Unknown host key"                     role 39 (panel; from accessible-role groupbox)
        description "core-rtr-01.example.net:22 ssh-ed25519 SHA256:... This host has not been seen before."
      "Cancel"                             role 43 (push button)
      "Trust and connect"                  role 43 (push button)
```

What was wired: `accessible-role`/`-label` on tabs (`tab`, with
`accessible-checkable/checked` and `accessible-action-default`), tab list
(`tab-list`), tab panels (`tab-panel`), the table (`table`), rows (`list-item`
with label, `accessible-item-index/count/selectable/selected`, default action
selects), buttons (std Button supplies role and label itself), modal
(`groupbox` + label + description), status line (`text`).

What Slint lacks / found:
- `AccessibleRole` has no `dialog` (list: none, button, checkbox, combobox,
  groupbox, image, list, slider, spinbox, tab, tab-list, tab-panel, text,
  table, tree, progress-indicator, text-input, switch, list-item, radio-button,
  radio-group, window-title-bar, banner, complementary, content-info, form,
  main, navigation, region, search). The modal is a `groupbox` (exposed as a
  generic panel), not a dialog; no `aria-modal` equivalent, so screen readers
  are not told the background is inert (the background nodes stay in the tree).
- Every `Text` is exposed by default, so a terminal grid becomes hundreds of
  label nodes that change every frame. A real terminal needs one text node
  (set `accessible-role: none` on run Texts and expose a single element with
  `accessible-value`).
- Hidden/opacity-0 elements are still exposed (the probe Text appeared).
- The Table tab's nodes were not dumped (the a11y mode starts on Terminal;
  not inspected). ListView virtualisation means only instantiated rows can exist.
- Not tested with Orca.

## What Slint cannot do without platform code from us

- No custom-draw canvas for the grid: the terminal is a tree of declarative
  elements rebuilt via model replacement. Fine at 576 elements; a per-cell
  approach would not scale. (Slint does have `Path`/images and a
  `set_rendering_notifier` + GL underlay for custom GL drawing, not used here.)
- OS window materials (Mica/acrylic/vibrancy): not exposed by Slint's API.
  Only reachable via the winit window handle (`WindowAdapter`/`winit`
  accessors behind the `unstable-winit-030` feature) plus our own
  platform code. Not attempted.
- Native menus: Slint has `MenuBar`/`ContextMenuArea` (rendered by Slint, with
  native macOS menu bar support in recent versions); on Linux and Windows they
  are Slint-drawn in-window, not OS menus. Not exercised here.
- Runtime style switching: no; style (fluent/material/cupertino/cosmic/qt) is
  compile-time. Light/dark follows the system for the built-in widgets
  (`Palette.color-scheme` can be forced from code).
- No `dialog` role and no modal semantics in a11y (above). `PopupWindow` exists
  but is for popups, so a full-window overlay was used.
- Clipboard, drag and drop, IME for the terminal grid: not part of the grid
  (it is not a text input).
- `#![forbid(unsafe_code)]` is impossible in the crate: the generated code
  contains `unsafe` vtable statics (`allow(unsafe_code) incompatible with
  forbid`). The spike uses `#![deny(unsafe_code)]`; our own code has no `unsafe`.

## Workarounds and problems hit

- `ListView` is not in the default scope: `import { ListView } from "std-widgets.slint"`.
- Two-way binding of layout-assigned `width`/`height` to a root property gave 0,
  and `changed width/height` on elements inside an `if` did not help. Geometry is
  derived from the window size instead (fixed bar heights).
- An element id `table` collides with the `table` role keyword (renamed `tbl`).
- Slint `length` properties are `f32` logical px in Rust.
- Under Xvfb with no window manager, xdotool keys only arrive after
  `xdotool windowfocus`.
- The first table-mode run hung (the arm for table frames never matched
  because `table-h` was 0 with the two-way binding), found with a debug print.
- No crash. Warnings: `viewport-y` deprecated (fixed with `content-y`).
  Idle first-frame is 190 ms alone vs 360 ms in measure.sh's loop (the cold-start
  runs include `xvfb-run` startup; one earlier run showed 2.8 s on a cold disk cache).

## Licence

The crate's `license` field: `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0
OR LicenseRef-Slint-Software-3.0`. For a closed-source product we would have
to choose between the Royalty-free 2.0 licence (free, requires attribution; terms not read in detail here) and the paid
commercial Software 3.0 licence; GPLv3 would force the app to be GPLv3. Verify
the exact Royalty-free terms with legal before relying on this paragraph.

## Update 2026-11-29 (after the per-spike workspace split)

Each spike is now its own workspace, so `cd spike-slint && cargo build --release` works directly.
Orca screen-reader run: `../results/orca-slint.log` (see `docs/02` §4): the modal is announced as a
"panel" (Slint has no dialog role), both buttons and Tab/Shift+Tab focus moves are spoken.
