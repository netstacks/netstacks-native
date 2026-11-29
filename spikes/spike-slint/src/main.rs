//! Slint spike. Frame source: `set_rendering_notifier` (AfterRendering) when the
//! renderer supports it, else a 4 ms `slint::Timer` fallback.
// Slint-generated code contains `unsafe` (vtable statics), so `forbid` is impossible; `deny` keeps our own code safe.
#![deny(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{Color, ComponentHandle, ModelRc, RenderingState, SharedString, Timer, TimerMode, VecModel};
use spike_common::{
    HOST_KEY_PROMPT, Mode, OutputGenerator, Probe, TerminalModel, report, rss_kb, table_rows,
};

slint::include_modules!();

struct State {
    mode: Mode,
    probe: Probe,
    term: TerminalModel,
    gener: OutputGenerator,
    dirty: bool,
    host_key: Option<&'static str>,
    first_done: bool,
    start: Option<Instant>,
    frames: u64,
    table_off: i64,
    table_dir: i64,
    table_total: Duration,
    finished: bool,
    reported_elems: bool,
}

fn rgb(c: [u8; 3]) -> Color {
    Color::from_rgb_u8(c[0], c[1], c[2])
}

/// Rebuild the grid model; returns the number of Slint elements it instantiates.
fn push_grid(ui: &AppWindow, st: &mut State) -> usize {
    let lines = st.term.runs();
    let mut elems = 0usize;
    let model: Vec<TermLine> = lines
        .into_iter()
        .map(|runs| {
            elems += 1 + runs.len() * 2; // line Rectangle + per run (Rectangle + Text)
            let rs: Vec<Run> = runs
                .into_iter()
                .map(|r| Run {
                    col: r.col as i32,
                    text: SharedString::from(r.text),
                    fg: rgb(r.fg),
                    bg: rgb(r.bg),
                    bold: r.bold,
                })
                .collect();
            TermLine { runs: ModelRc::new(VecModel::from(rs)) }
        })
        .collect();
    ui.set_lines(ModelRc::new(VecModel::from(model)));
    match st.term.cursor() {
        Some((c, l)) if st.term.display_offset() == 0 => {
            ui.set_cursor_col(c as i32);
            ui.set_cursor_line(l as i32);
        }
        _ => ui.set_cursor_col(-1),
    }
    let mib = st.term.bytes_fed >> 20;
    let mut s = format!("fed {} MiB, history {} lines", mib, st.term.history_lines());
    if let Some(h) = st.host_key {
        s.push_str(&format!("    host key: {h}"));
    }
    ui.set_status(SharedString::from(s));
    elems + 1
}

fn step(ui: &AppWindow, st: &mut State) {
    if st.finished {
        return;
    }
    st.frames += 1;
    if st.probe.frame() {
        st.first_done = true;
        st.start = Some(Instant::now());
        if st.mode == Mode::Table {
            ui.set_current_tab(1);
        }
    }
    if let Some(d) = st.mode.exit_after() {
        if st.probe.elapsed() >= d && st.mode == Mode::Idle {
            st.finished = true;
            let _ = slint::quit_event_loop();
            return;
        }
    }
    if std::env::var_os("SPIKE_DEBUG").is_some() && st.frames % 50 == 1 {
        eprintln!(
            "dbg frames={} tab={} cell={}x{} grid={}x{} table_h={} table_y={} model={}x{}",
            st.frames, ui.get_current_tab(), ui.get_cell_w(), ui.get_cell_h(), ui.get_grid_w(), ui.get_grid_h(),
            ui.get_table_h(), ui.get_table_y(), st.term.cols(), st.term.lines()
        );
    }
    // Resize the model to the measured grid area.
    let (cw, ch) = (ui.get_cell_w(), ui.get_cell_h());
    let (gw, gh) = (ui.get_grid_w(), ui.get_grid_h());
    if cw > 1.0 && ch > 1.0 && gw > 1.0 && gh > 1.0 {
        let (cols, rows) = ((gw / cw).floor() as usize, (gh / ch).floor() as usize);
        if (cols, rows) != (st.term.cols(), st.term.lines()) && cols >= 2 && rows >= 2 {
            st.term.resize(cols, rows);
            st.dirty = true;
        }
    }
    match st.mode {
        Mode::Cat if st.first_done => {
            let chunk = st.gener.chunk(1 << 20);
            st.term.feed(&chunk);
            st.term.scroll_to_bottom();
            st.dirty = true;
            if st.term.bytes_fed >= st.mode.cat_bytes() {
                let ms = st.start.unwrap().elapsed().as_secs_f64() * 1e3;
                let elems = push_grid(ui, st);
                st.dirty = false;
                report("cat_ms", format!("{ms:.1}"));
                report("cat_frames", st.frames);
                report("cat_mib", st.term.bytes_fed >> 20);
                report("rss_kb_after_cat", rss_kb());
                report("grid_elements", elems);
                st.finished = true;
                let _ = slint::quit_event_loop();
                return;
            }
        }
        Mode::Table if st.first_done && ui.get_current_tab() == 1 && ui.get_table_h() > 1.0 => {
            let max_off = ((10_000.0 * 28.0 - ui.get_table_h()) / 28.0).ceil() as i64;
            if st.table_dir == 0 {
                st.table_dir = 1;
                st.start = Some(Instant::now());
                st.frames = 0;
            }
            st.table_off += 20 * st.table_dir;
            if st.table_off >= max_off {
                st.table_off = max_off;
                st.table_dir = -1;
            }
            if st.table_off <= 0 && st.table_dir == -1 {
                st.table_off = 0;
                let total = st.start.unwrap().elapsed();
                let ms = total.as_secs_f64() * 1e3;
                report("table_frames", st.frames);
                report("table_ms", format!("{ms:.1}"));
                report("table_avg_frame_ms", format!("{:.3}", ms / st.frames as f64));
                st.table_total = total;
                st.finished = true;
                let _ = slint::quit_event_loop();
                return;
            }
            ui.set_table_y(-(st.table_off as f32) * 28.0);
        }
        _ => {}
    }
    if st.dirty {
        let elems = push_grid(ui, st);
        st.dirty = false;
        if !st.reported_elems && st.mode == Mode::Idle {
            st.reported_elems = true;
            report("grid_elements_idle", elems);
        }
    }
    if st.mode == Mode::Cat || st.mode == Mode::Table {
        ui.window().request_redraw();
    }
}

fn main() {
    let mode = Mode::from_env();
    let ui = AppWindow::new().expect("window");
    let rows: Vec<RowData> = table_rows()
        .into_iter()
        .map(|r| RowData {
            id: r.id.to_string().into(),
            hostname: r.hostname.into(),
            address: r.address.into(),
            site: r.site.into(),
            platform: r.platform.into(),
            state: r.state.into(),
        })
        .collect();
    ui.set_rows(ModelRc::new(VecModel::from(rows)));

    let mut term = TerminalModel::new(100, 30, 10_000);
    // Seed the idle/interactive screen with a little output.
    let mut g = OutputGenerator::new();
    term.feed(&g.chunk(4096));
    let st = Rc::new(RefCell::new(State {
        mode,
        probe: Probe::new(),
        term,
        gener: OutputGenerator::new(),
        dirty: true,
        host_key: None,
        first_done: false,
        start: None,
        frames: 0,
        table_off: 0,
        table_dir: 0,
        table_total: Duration::ZERO,
        finished: false,
        reported_elems: false,
    }));
    if mode == Mode::A11y {
        ui.set_modal_open(true);
    }

    {
        let (st, w) = (st.clone(), ui.as_weak());
        ui.on_scrolled(move |d| {
            let mut s = st.borrow_mut();
            s.term.scroll(d);
            s.dirty = true;
            if let Some(ui) = w.upgrade() {
                push_grid(&ui, &mut s);
                s.dirty = false;
            }
        });
    }
    {
        let (st, w) = (st.clone(), ui.as_weak());
        ui.on_terminal_key(move || {
            let mut s = st.borrow_mut();
            s.term.scroll_to_bottom();
            if let Some(ui) = w.upgrade() {
                push_grid(&ui, &mut s);
            }
        });
    }
    {
        let (st, w) = (st.clone(), ui.as_weak());
        ui.on_host_key_result(move |trusted| {
            let mut s = st.borrow_mut();
            s.host_key = Some(if trusted { "trusted" } else { "cancelled" });
            if let Some(ui) = w.upgrade() {
                push_grid(&ui, &mut s);
            }
        });
    }
    let _ = HOST_KEY_PROMPT; // text is duplicated in ui/app.slint (Slint cannot import Rust consts)

    // Preferred frame source: the rendering notifier (needs a GL/Skia renderer).
    let notifier_ok = {
        let (st, w) = (st.clone(), ui.as_weak());
        ui.window()
            .set_rendering_notifier(move |state, _api| {
                if let RenderingState::AfterRendering = state {
                    if let (Some(ui), Ok(mut s)) = (w.upgrade(), st.try_borrow_mut()) {
                        step(&ui, &mut s);
                    }
                }
            })
            .is_ok()
    };
    eprintln!("frame source: {}", if notifier_ok { "rendering-notifier" } else { "timer-fallback" });

    // Timer: 4 ms driver when the notifier is unavailable, otherwise a 250 ms
    // heartbeat that keeps the Idle exit check and redraw running.
    let timer = Timer::default();
    {
        let (st, w) = (st.clone(), ui.as_weak());
        let period = if notifier_ok { Duration::from_millis(250) } else { Duration::from_millis(4) };
        timer.start(TimerMode::Repeated, period, move || {
            if let Some(ui) = w.upgrade() {
                if notifier_ok {
                    ui.window().request_redraw();
                } else if let Ok(mut s) = st.try_borrow_mut() {
                    step(&ui, &mut s);
                }
            }
        });
    }

    ui.run().expect("run");
    drop(timer);
}
