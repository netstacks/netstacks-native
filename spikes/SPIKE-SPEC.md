# Spike specification (throwaway)

Every spike is one binary with the same behaviour so the numbers compare. The
shared crate `spike-common` provides the terminal model, the data, the modes and
the probes. Do not reimplement those.

## Window

1200 x 800 logical pixels, title `NetStacks spike: <toolkit>`.

Top bar: a tab switcher with two tabs, **Terminal** and **Table**, and a button
**Unknown host key…** that opens the modal. Keyboard: `Ctrl+1` / `Ctrl+2`
switch tabs.

## Terminal tab

- `spike_common::TerminalModel::new(cols, lines, 10_000)` sized to the available
  area from the monospace cell size (measure one glyph). Resize the model when
  the window resizes.
- Draw every visible line from `model.runs()` (one text draw per run, with its
  background rectangle) using the system monospace font at 13 px. Draw the
  cursor as a filled block.
- Mouse wheel scrolls (`model.scroll(±3)` per notch). Any key press scrolls to
  the bottom.
- A status line under the grid: `fed <MiB> MiB, history <n> lines`.

## Table tab

- `spike_common::table_rows()` (10,000 rows, 6 columns, headers from
  `TABLE_COLUMNS`), virtualized: only visible rows are built or drawn.
- Row height 28 px, header sticky, clicking a row selects it (highlight).
- Keyboard: Up/Down move selection; the view follows it.

## Modal: Unknown host key

- Title `Unknown host key`, body with `HOST_KEY_PROMPT.host`, `key_type`,
  `fingerprint`, and the sentence `This host has not been seen before.`
- Buttons: **Cancel** and **Trust and connect**. Focus starts on Cancel. Enter
  activates the focused button only; there is no default button, so Enter
  cannot trust by accident. Escape cancels. Tab cycles inside the modal only.
  The page behind is inert (clicks do nothing) and dimmed.
- Result is shown in the status line: `host key: cancelled` or
  `host key: trusted`.

## Modes (`spike_common::Mode::from_env()`)

Call `probe.frame()` once per rendered frame (it reports the first frame).

- `Idle`: after the first frame do nothing; exit the process with status 0 when
  `mode.exit_after()` has elapsed (check each frame; request a repaint at least
  every 250 ms so the check runs).
- `Cat`: starting at the first frame, each frame feed one chunk
  `generator.chunk(1 << 20)` into the model and redraw, until `bytes_fed >=
  mode.cat_bytes()`. Then `report("cat_ms", ...)`, `report("cat_frames", n)`,
  `report("cat_mib", bytes_fed >> 20)`, `report("rss_kb_after_cat", rss_kb())`
  and exit 0. Request a repaint every frame while feeding.
- `Table`: switch to the Table tab at the first frame. Each frame scroll by
  20 rows (set the scroll offset, then let the toolkit draw) from top to the
  bottom, then back to the top. Then `report("table_frames", n)`,
  `report("table_ms", total)`, `report("table_avg_frame_ms", total / n)` and
  exit 0.
- `A11y`: open with the modal shown and stay running.
- `Interactive`: nothing automatic.

Every `report` is `SPIKE key=value` on stdout, flushed (the crate does that).

## Accessibility

Give the tabs, the table, the rows, the buttons and the modal accessible roles
and names through whatever the toolkit provides (AccessKit where present). Note
in the spike's README.md exactly what was wired and what the toolkit lacks.

## Build and run

- Build only with the workspace release profile: `cargo build --release -p
  spike-<toolkit>` from `spikes/`.
- Run headless with `xvfb-run -a -s "-screen 0 1280x800x24"` and the env
  `LIBGL_ALWAYS_SOFTWARE=1 VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`.
- `measure.sh <toolkit>` runs every mode and writes `results/<toolkit>.txt`.

## README.md per spike

Record: dependency versions used (exact), features enabled, what worked, what
needed a workaround, what the toolkit cannot do without platform code from us,
build time, and any crash. Keep it factual.
