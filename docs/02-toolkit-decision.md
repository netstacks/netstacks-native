# 02. Toolkit decision

> Status: decided 2026-11-29. The macOS VoiceOver check is a follow-up at M4 (§9), not a gate: the owner chose not to block on it. Seven pure-Rust toolkits were checked against their repositories, crates.io and docs on 2026-11-29 (not from memory), and the top three were built into identical spikes (`spikes/`) and measured. Every number in this document was measured on **Linux x86_64 (Ubuntu 24.04, 8 cores), headless, Xvfb, Mesa llvmpipe/lavapipe software rendering**, with the same release profile (opt-level 3, fat LTO, 1 codegen unit, stripped, panic=abort). No macOS or Windows measurement exists yet; `spikes/README.md` says how to take them on the owner's laptops.

## 1. Decision

**GPUI** (Zed's UI framework), pinned to a git revision of Zed's `main`, is the toolkit for the native client. It is the only candidate that meets the native-chrome criteria of the agreed UI direction (a real macOS menu bar, traffic-light placement, and blurred or Mica window backgrounds) as toolkit options with no platform code from us, it renders a terminal in production today (Zed's terminal is `alacritty_terminal` drawn by GPUI), and its accessibility tree was verified here with Orca.

Its costs are real and recorded: no usable crates.io release, a single vendor whose monorepo moves daily, a toolchain that tracks the newest stable Rust (1.100 as of this revision), and macOS VoiceOver focus bugs open upstream. The decision is not gated: the owner chose on 2026-11-29 not to block on VoiceOver now. The macOS screen-reader check (`spikes/README.md` §4) is repeated at each GPUI revision bump and must pass before the M4 release; **egui** remains the named fallback (with the macOS menu bar and window materials moved to v2) if GPUI accessibility on macOS has not stabilised by then.

## 2. Candidates and why four were eliminated before the spike

| Toolkit | State on 2026-11-29 | Eliminated by |
|---|---|---|
| **iced** 0.14.0 (2025-12-07), MIT | One release in 12 months; `master` very active but authored almost entirely by one maintainer. No accessibility in the released crate (pinned issue #552 open since 2020; the a11y work lives in System76's fork). No native menu API. No virtualized list (`table` builds every row). | Accessibility and native menus fail without code from us. |
| **Floem** 0.2.0 (2024-11-14), MIT | No release in 12 months; `main` depends on git forks (`floem-winit`, personal `understory_*` crates), so it cannot be a crates.io dependency. No AccessKit dependency in the workspace. Menus via `muda` (GTK on Linux). | Maturity and accessibility. |
| **Xilem / Masonry** 0.4.0 (2025-10-29), Apache-2.0 | README: "alpha state"; `main` needs Rust 1.100 and a git `imaging` dependency; no native menus; popups and sub-windows being reworked in November 2026; no virtualized list confirmed. AccessKit present. | Maturity. |
| **Makepad** `makepad-widgets` 1.0.0 (2025-05-13), MIT/Apache-2.0 | Zero crates.io releases in 12 months; 2.0 is in-repo only, nothing resolves from crates.io, no committed lockfile; own accessibility tree with a Linux AT-SPI adapter but no macOS or Windows adapter found; menus are drawn in-canvas; effectively one maintainer. | Maturity, accessibility on macOS and Windows, native menus. |

The remaining three, with the facts that mattered:

| | **GPUI** | **egui / eframe** | **Slint** |
|---|---|---|---|
| Version used | git `9fa23a0c` (Zed `main`, 2026-11-29); crate reports 0.2.2 | 0.37.0 (2026-10-15) | 1.19.1 (2026-11-24) |
| Release cadence | crates.io: 3 releases in Oct 2025, none since (and 0.2.2 lacks AccessKit); `main` daily | 4 minors, 7 patches in 12 months | ~10 releases in 12 months |
| Licence | Apache-2.0 | MIT or Apache-2.0 | GPL-3.0 **or** Royalty-free 2.0 (attribution: an `AboutSlint` dialog or a "Made with Slint" badge) **or** commercial |
| Maintainers | Zed Industries staff; "GPUI is tied to Zed" | emilk and a broad contributor base, Rerun-backed | SixtyFPS GmbH |
| MSRV | 1.100 at this revision (`std::mem::DropGuard`); 1.95 builds revisions from 2026-05-27 to 2026-08-09 | 1.95 | 1.95 |
| `forbid(unsafe_code)` in our crate | yes | yes | **no**: Slint's generated code contains `unsafe`, so the spike had to use `deny` |

## 3. Spike results

All three spikes implement `spikes/SPIKE-SPEC.md`: a terminal tab fed from `spike-common`'s `alacritty_terminal` model, a 10,000-row virtualized table, and the unknown-host-key modal with Cancel focused and no default button. Numbers from `spikes/results/*.txt`, final run 2026-11-29 16:21 UTC with the three spikes measured back to back on a quiet machine (load average 3; an earlier run under load average 20 gave table frames of 47 to 49 ms for all three, which was the load, so only this run is used).

| Measure (Linux, Xvfb, software GL/Vulkan) | GPUI | egui | Slint |
|---|---|---|---|
| Binary, stripped, x86_64 | **19.0 MiB** | **14.6 MiB** | **16.5 MiB** |
| Cold start to first frame, median of 5, process creation included | 314 ms | 257 ms | 348 ms |
| First frame, process-relative (no exec cost) | 18 ms | 9 ms | 182 ms |
| Idle RSS at 5 s | 151 MB | 136 MB | 166 MB |
| Threads at idle | 36 | 22 | 23 |
| 100 MiB coloured `cat`, 1 MiB per frame, 100 frames | 4.9 s | 4.0 s | 6.2 s |
| RSS after the `cat` | 203 MB | 181 MB | 216 MB |
| 10k-row table, 998 frames of 20-row scroll, average frame | **47.5 ms** | 14.6 ms | 20.3 ms |
| Clean release build, `-j 3` or `-j 4`, shared machine | ~9 to 13 min | ~6 to 10 min | ~9 to 15 min |
| Unique crates (`cargo tree -e normal`, Linux) | 431 | 290 | 355 |

Reading the numbers honestly:

- Every binary is far under the 60 MB budget; nothing is flagged. Per-architecture macOS and Windows sizes are expected within a few MiB of these (same dependency graph; GPUI's macOS path swaps blade/wgpu for Metal).
- Cold start includes Xvfb attach and software Vulkan or GL device creation, which a GPU laptop does not pay the same way. The process-relative first-frame row shows the toolkits' own cost: GPUI and egui draw within 20 ms of `main`; Slint takes 180 ms (building its runtime item tree).
- **The table row is the one place GPUI trails in the spike.** Under llvmpipe every frame is a full-window redraw, and GPUI's pipeline (every quad and glyph through its SDF shaders, no damage regions) costs the CPU rasterizer three times what egui's does. On a GPU this work is trivial (Zed scrolls large lists at the display rate), but it is not proven here: the laptop runs in §9 must confirm table frames under 4 ms on real hardware before M0 closes.
- The `cat` figure is parse plus layout plus raster of about 30 lines of ~10 runs per frame; all three keep up with 1 MiB per frame (100 MiB in 4 to 6 s) while staying responsive.
- Slint's terminal grid is built from elements (one `Rectangle` per line, two per run: 456 elements idle, 576 after the `cat`); a real terminal at 200 columns would multiply that, and each run is exposed as its own accessibility node (214 nodes for an idle grid). GPUI and egui draw the grid directly and expose one labelled node.
## 4. Accessibility, tested with a real screen reader

`spikes/orca-test.sh` runs a spike under Xvfb with openbox, enables AT-SPI, starts **Orca 46.1**, drives the window with xdotool (Tab, Shift+Tab, Escape, Ctrl+2, Down), and records what Orca spoke from its debug log (`spikes/results/orca-*.log`). The speech synthesizer is speech-dispatcher's dummy module because the server has no audio device; the spoken strings are the real ones.

| Step | GPUI | egui | Slint |
|---|---|---|---|
| Window opens with the modal | "NetStacks spike: gpui frame" then "**alert** Unknown host key. core-rtr-01.example.net:22 ssh-ed25519 SHA256:… This host has not been seen before. **Cancel push button**." | "**dialog** Unknown host key Host: … Fingerprint: … This host has not been seen before." then "**Cancel push button**." | "Unknown host key **panel**. Key type: ssh-ed25519 This host has not been seen before. **Cancel push button**." |
| Tab | "Trust and connect push button." (with the alert re-announced) | "Trust and connect push button." | "Trust and connect push button." |
| Shift+Tab | "Cancel push button." | "Cancel push button." | "Cancel push button." |
| Escape | "NetStacks spike: gpui embedded." (focus to the root) | "frame." | "NetStacks spike: slint frame." |
| Ctrl+2 (Table tab) | "**Table page tab**." | silent (the tab changed without a focus event) | silent |
| Down ×3 in the table | silent (focus stayed on the tab strip) | silent | silent |
| Modal role | `AlertDialog` (no `aria_modal` setter; page behind stays in the tree) | `Dialog`; page behind stays in the tree | no dialog role in Slint; exposed as a group/panel; page behind stays in the tree |

Conclusions (Linux, Orca): all three register with AT-SPI and announce the modal, both buttons and focus movement, which is the behaviour the unknown-host-key design depends on. None of the spikes marked the page behind a modal inert for assistive technology. GPUI has no high-level `aria_hidden` builder at the pinned revision, but T7 verified that `A11ySubtreeBuilder::parent_node` exposes AccessKit's supported `set_hidden`, `set_modal` and `push_controlled` methods; the widget uses those rather than leaving the page exposed. A supported public accessor for an ordinary element's AccessKit `NodeId` is still missing (the GPUI method is crate-private), so the popover's controls relationship uses the pinned `GlobalElementId::hash` representation and should move to a public accessor if upstream adds one. Table rows were not reached by keyboard in any spike because focus stayed on the tab strip; the real table widget will move focus into the grid. Platform status beyond Linux, from upstream issue trackers: GPUI's macOS adapter has open "VoiceOver does not follow focus" bugs (zed #66691, #67087, November 2026) and Zed itself ships with adapters disabled; egui's AccessKit integration has been on by default on all three platforms since 0.34 with one open focus-stability issue (#8917); Slint's is a default feature with recent macOS and text fixes in 1.18 and 1.19. The macOS check is a §9 follow-up.

## 5. Native chrome: criteria each toolkit fails without platform code from us

Verified by reading each toolkit's platform sources at the versions above (not run: Xvfb has no menu bar, compositor or DWM).

| Criterion | GPUI | egui | Slint |
|---|---|---|---|
| Native menu bar, macOS | **pass**: `App::set_menus` builds an NSMenu | **fail**: no API; needs `muda` (platform code) | **pass**: `MenuBar` element is native on macOS |
| Native menu bar, Windows | fail: `set_menus` stores the description; the app draws its own bar (as Zed does). Our Windows 11 skin has no menu bar by design (command row), so this does not block v1 | fail (drawn `MenuBar` widget only) | drawn by Slint (toolkit-provided, not native); acceptable for our skin |
| Native menu bar, Linux | fail (stored only); GNOME skin uses a header-bar menu button, so not needed | fail | drawn by Slint |
| Multi-window | pass | pass (viewports) | pass |
| Custom title bar with window controls kept (Windows tabs-in-title-bar) | pass: Zed's title bar does this through `WindowOptions` | partial: `with_decorations(false)` plus our drawn caption buttons; OS snap layouts lost | partial: `no-frame` plus `WindowMoveArea` |
| Traffic-light placement (macOS floating sidebar) | pass: `TitlebarOptions::traffic_light_position` | pass: `set_traffic_lights_position` (0.37) | fail: not exposed |
| Window materials as a window option | **pass**: `WindowBackgroundAppearance::{Blurred, MicaBackdrop, MicaAltBackdrop}`: NSVisualEffectView on macOS, acrylic or Mica on Windows, compositor blur on Wayland, none on X11 | **fail**: none; transparency only | **fail**: none; only an in-scene `backdrop-blur` on a rectangle (which is "blurring our own content", excluded) |
| Virtualized 10k-row table | pass (`uniform_list`; gpui-kit `DataTable` for columns) | pass (`egui_extras::TableBuilder`, `egui_table`) | pass (`ListView`, `StandardTableView`) |
| Modal and popover | pass (`deferred` overlay, `anchored`; gpui-kit `Dialog`, `Popover`) | pass (`Modal`, `Popup`) | pass (`PopupWindow`, overlay) |
| IME | pass (NSTextInputClient on macOS, Win32 IME, XIM and Wayland text-input on Linux; apps implement `InputHandler` in safe Rust) | pass (winit; improved in 0.34–0.37; open issues on complex-script line breaking) | pass (winit; `input-method-hints` in 1.18) |
| Text shaping, ligatures, CJK fallback | pass: CoreText on macOS, DirectWrite on Windows, cosmic-text (rustybuzz) with fontconfig fallback on Linux | pass with caveats: harfrust shaping since 0.35, system fonts via fontique since 0.37; UAX#14 breaking for Thai and Japanese open (#8826), mark clipping in `TextEdit` (#8811) | partial: FemtoVG text "sometimes sub-optimal", software renderer "limited to western scripts"; Skia renderer needed for full shaping (heavy build) |
| One token set driving three skins | pass (Tailwind-style builder; all colours from our `Theme`) | pass (`Style`, `Visuals`, per-widget style) | pass for our own widgets; the std-widget style is compile-time |
| `forbid(unsafe_code)` in the UI crate | pass | pass | **fail** (generated code) |

Only GPUI passes every criterion that the agreed macOS skin needs (menu bar, traffic lights, blurred sidebar background). egui would ship a macOS app with no menu bar in v1, which is not native-feeling, and the owner's rule says a shim from us is a failure rather than a plan.

## 6. Supply chain and maturity

| | GPUI | egui | Slint |
|---|---|---|---|
| How we depend on it | `git` dependency on `zed-industries/zed` at a pinned revision (`gpui` + `gpui_platform`); Longbridge's `gpui-pre` crates.io snapshots are an alternative pin | crates.io | crates.io |
| Breaking changes | constant ("pre-1.0, often breaking"); pins on exact `taffy` versions | per minor release, documented | rare in 1.x; MSRV climbs quickly |
| Toolchain | newest stable (Zed moved to 1.100 on 2026-11-23); we pin 1.100.1 in `rust-toolchain.toml` | 1.95 | 1.95 |
| Bus factor | one company; the framework exists for Zed | many contributors, two companies' staff among them | one company |
| Terminal precedent | Zed's terminal: alacritty_terminal + GPUI, in production since 2023 | `egui_term` (third-party, not in the 0.37 ecosystem list) | none |
| Component ecosystem | gpui-kit 0.11 (2026-11-23): DataTable, Dialog, Popover, Menu, TitleBar, themes | egui_extras, egui_table, many third-party crates | std-widgets, four built-in styles |

Mitigations adopted for GPUI (also in `docs/05` §6): `nsn-ui` is the only crate that imports it; the pin is bumped monthly on purpose with Zed's changelog; the Longbridge snapshot series is the fallback pin if a Zed revision stops building; the widget contract (`nsn-ui::widgets`) is kept toolkit-agnostic enough that an egui implementation of the same contract is a bounded job.

## 7. How the UI direction maps onto GPUI (for the implementer; `docs/06` is the behaviour)

- Window: `WindowOptions { titlebar: Some(TitlebarOptions { appears_transparent: true, traffic_light_position: Some(point(px(12.), px(12.))), .. }), window_background: WindowBackgroundAppearance::Opaque, window_decorations: Client on Wayland for our own GNOME-style header bar, .. }`. The three skins are three `WindowOptions` builders plus token overrides. v1 is opaque on every skin (M1-T8c, `docs/06` §9); `Blurred` (macOS) and `MicaBackdrop` (Windows) stay available for a later glass pass.
- Menus: `cx.set_menus(..)` with the full tree on every platform; macOS shows it natively; the Windows skin reads `cx.get_menus()` into the command row's overflow menu and the GNOME skin into the header-bar menu button.
- Terminal: a custom `Element` (as Zed's `TerminalElement`) that paints background quads then shaped text runs per line from `nsn-term` snapshots, with `window.text_system()` shaping; damage-driven `cx.notify()`.
- Table: `uniform_list` for the sidebar and `gpui-kit` `DataTable` (row and column virtualization) for 10k-row inventories; cursor-paged data source.
- Modal and popover: `deferred` overlays and `deferred(anchored(..))`; focus handles with `track_focus`; the `Modal` widget sets `occlude()`, dims, and traps Tab. `Modal::inert_page` and the dialog node use `A11ySubtreeBuilder::parent_node` for AccessKit `set_hidden` and `set_modal`; the popover anchor uses `aria_expanded` and AccessKit `push_controlled`. There are no fluent `aria_hidden`, `aria_modal`, or `aria_controls` builders at this revision. `GlobalElementId::accesskit_node_id` is crate-private, so `Popover` recovers the same pinned path hash through the public `Hash` implementation for its controls target; replace that bridge if GPUI exposes the node ID publicly. `anchored` flips a dropdown above rather than beside its anchor, so `Popover` selects below-versus-beside attachment before GPUI performs edge flipping and snapping.
- Accessibility: every interactive `div` gets `.id()`, `.role()`, `aria_label`; the terminal gets `Role::Terminal` with a per-frame text label; status to a live region once GPUI merges `aria_live` (zed #67481 open). The stock `#[gpui::test]` window does not activate AccessKit, and `debug_a11y_tree_json` omits modal, hidden and controls properties, so widget tests assert the state projections and raw AccessKit writes separately from focus and pointer behaviour.
- **T8 implementation facts and limits at this pin:** all three `WindowOptions` builders compile on every host. Only the target-relevant fields affect the native window: macOS uses transparent titlebar + traffic-light position, Windows uses transparent titlebar and `WindowControlArea::{Min, Max, Close}`, and GNOME uses `WindowDecorations::Client`; all three are `Opaque` since M1-T8c (they were `Blurred` and `MicaBackdrop` before). On Linux, custom header controls call `Window::{minimize_window, zoom_window, remove_window, start_window_move}` and follow `App::button_layout`; X11 does not provide the blur or Mica materials. GPUI has no native menu bar on Windows/Linux, so `set_menus` stores the tree and the skin renders the same tree with `PopoverKind::Menu`.
- **T8 dispatch and worker wake-ups:** `Context::on_action` reaches `Window::on_action`, which at this pin is paint-only; shell action handlers therefore use the root element's `.on_action(...)` during `Render`, not view construction. There is no GPUI adapter that turns `std::sync::mpsc::Receiver` into a nonblocking future. The local-shell bridge uses a small standard-library waker around `try_recv` and wakes the `spawn_in` UI task directly; using `background_executor().spawn` with blocking `recv` would occupy an executor thread and prevent the deterministic test scheduler from parking.

- **M1-T8 windows and panes:** `App::open_window` opens a native window for a tab moved out of another (the **Move Tab to New Window** menu item); the tab's terminal, find bar and running session move with it, and the session's events are routed to whichever window shows the pane. **Limitation: dragging a tab out of the strip to make a window is not offered.** GPUI's `on_drag` and `on_drop` work only inside a window: there is no drop target outside it and no event that says a drag ended over empty desktop, so a drag-out would need platform code (`docs/05` §5). The menu action, the Windows command row and the GNOME menu are the ways to pop a tab out. Panes are laid out with flex boxes at fixed halves; dragging a divider to resize panes is not built (the packet asks for the four layouts and keyboard focus movement only). `on_focus_in` listeners fire only while the window is active, so a headless test activates its window before it relies on one (`Window::activate_window`).
- **M1-T8b components, skins and responsive layout:** the window minimum is `WindowOptions::window_min_size` (640 × 420 for every skin). Modals and popovers move with GPUI's drag API: the header registers `on_drag` with an empty `DragGhost` view (the panel itself follows the pointer) and the panel listens with `on_drag_move`, which GPUI calls for every pointer move of that drag type wherever the pointer is; the header's `on_mouse_down` records the grab offset and calls `Window::prevent_default` so pressing the handle does not move keyboard focus to the panel. A detached popover is placed with `anchored().position(..)` in window coordinates. Clamping uses the panel's last-frame bounds from a tracked `ScrollHandle`. The tab strip measures its own width with a `canvas` prepaint callback and re-renders when a different number of tabs fits. `Window::set_traffic_light_position` exists only under `#[cfg(target_os = "macos")]` at this pin, so the shell's call is gated the same way; on other hosts the macOS skin (in the `skin_gallery` example) simply has no traffic lights. Limits found: GPUI has no UI-zoom setting of its own, so 200 % zoom is tested as the equivalent 720 × 450 logical window; Xvfb under X11 draws neither the Blurred material nor the traffic lights, so the macOS visual check on Linux showed black gutters (painted `bg.app` since M1-T8c) and an empty sidebar header, and the owner's Mac run is the check for the traffic lights.
- **M1-T8c icons, states and focus:** icons are SVG files compiled into the binary (`include_bytes!`) and served by `nsn_ui::widgets::Assets`, an `AssetSource` installed with `Application::with_assets`; `svg().path("icons/<name>.svg")` draws one. GPUI renders an SVG as a one-colour mask and paints it in the element's own `text_color` (it does not inherit the parent's), so `widgets::Icon` always sets a colour. `Svg::data(bytes)` would bypass the asset source; it is not used, so there is one way icons load. Interaction states use `hover`, `active` (pressed) and `focus_visible` style refinements; `focus_visible` shows the ring only when the window's last input was the keyboard, so a mouse click does not leave a ring. The tab strip tracks the hovered tab with `on_hover` and closes a tab on `on_mouse_up(MouseButton::Middle)`. `Context::observe_window_activation` tells the shell when its window becomes active again, and `Window::is_window_active` decides the filled or hollow cursor. **Limit found:** a `cx.notify()` made from a `canvas` prepaint callback during a frame does not schedule another frame, so the tab strip's capacity change was drawn only on the next unrelated event (the narrow window showed too many tabs and no overflow menu); the strip now also calls `Window::defer(.., Window::refresh)` when the capacity changes. In tests, `InteractiveElement::debug_selector` (a no-op outside test builds) lets `VisualTestContext::debug_bounds` find a drawn button by its accessible name, and `simulate_mouse_move` and `simulate_mouse_down/up` with `MouseButton::Middle` drive hover and middle-click.

- **M1.5-T1 context menus and the menu bar's enabled state:** **no native popup menu on macOS at this pin.** GPUI's only popup path is `WindowKind::AnchoredPopup` (a parent-anchored popup window), and `gpui_macos`'s `open_window` refuses it with `PopupNotSupportedError` ("Native popups are not implemented on macOS yet"); there is no `NSMenu` popup (`popUpMenuPositioningItem`) API, and calling AppKit ourselves would be platform code (`docs/05` §5). So every context menu is the drawn `widgets::ContextMenu` on every skin (`docs/06` §7); a native NSMenu popup is a v2 item, to adopt if GPUI gains one. The drawn menu is a `deferred` overlay at priority 4 (above modals at 2 and popovers at 3) with one `anchored()` panel per level: the menu attaches to a zero-size box at the pointer (or to its control) and a submenu to its row's height on the parent panel's edge, so GPUI's `attach` flips it to the other side where the window has no room, and `snap_to_window_with_margin` clamps it. Row bounds come from the panel's tracked `ScrollHandle` (`bounds_for_item` plus the scroll offset), last frame's layout. A right-click reaches the shell's root after the clicked element's own focus-on-mouse-down listener, which calls `prevent_default`; the root therefore reads `default_prevented()` to tell a focusable surface from bare chrome, and calls `prevent_default` itself so its own focus listener does not take the keyboard from the menu. On macOS the native menu bar enables items through `validateMenuItem`, which GPUI answers with `is_action_available` on the focused element (an `NSMenu` auto-enables its items by default and GPUI does not turn that off, so `MenuItem::Action { disabled }` alone has no effect there); the shell registers a handler (`on_boxed_action`) only for an enabled action, so the native and drawn menus agree. `Window::dispatch_keystroke` may draw a frame, so a caller that holds the root view (`WindowHandle::<V>::update`) panics if a key updates it; the gallery dispatches keys through the untyped `AnyWindowHandle`.

## 8. Native code in the dependency graph (for the licence and unsafe review)

GPUI's graph includes platform bindings (objc2 and core-foundation on macOS, windows-rs on Windows, wayland-client, x11rb and xkbcommon on Linux), `blade-graphics` or `wgpu` with `ash` (Vulkan) and Metal/DirectX bindings, `font-kit` (CoreText, DirectWrite, fontconfig via dlopen), `cosmic-text`, `zbus` and the AccessKit adapters. All of that is inside dependencies; our crates stay `forbid(unsafe_code)`. Linux build prerequisites are listed in `spikes/README.md`.

## 9. Gate and follow-ups

1. **VoiceOver on macOS, by M4:** run `spike-gpui` (later the real client) with VoiceOver per `spikes/README.md` §4. Pass: it reads the dialog and both buttons and follows Tab into the table. Fail at M4: switch to egui per D-NAT-02's fallback and record the macOS menu bar and materials as v2 items. The owner chose not to block M0 on this (2026-11-29). All three spikes build and run on macOS (owner, 2026-11-29; gpui screenshot in `spikes/results`).
2. Take `measure-desktop.sh` numbers on the Mac and the Linux laptop and append them to §3: the GPUI table frame time on a real GPU is the number that must come in under 4 ms.
3. Re-run `orca-test.sh` on each pinned-revision bump of GPUI.
4. Windows: build the spike with MSVC when a Windows machine is available; measure and run Narrator.
5. Screenshots of all three spikes under Xvfb (modal, terminal mid-`cat`, table) are in `spikes/results/shot-*.png`; they show rendering, not platform chrome.
