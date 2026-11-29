//! GPUI spike (throwaway). See ../SPIKE-SPEC.md.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, KeyBinding, KeyDownEvent, Menu, MenuItem,
    Rgba, Role, ScrollStrategy, ScrollEvent, SharedString, TitlebarOptions,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions, actions, canvas, deferred, div,
    font, point, prelude::*, px, rgb, rgba, size, uniform_list,
};
use spike_common::{
    HOST_KEY_PROMPT, Mode, OutputGenerator, Probe, TABLE_COLUMNS, TABLE_ROWS, TableRow,
    TerminalModel, DEFAULT_BG, DEFAULT_FG, report, rss_kb, table_rows,
};

actions!(spike, [Quit]);

const MONO: &str = "DejaVu Sans Mono";
const FONT_PX: f32 = 13.0;
const LINE_H: f32 = 18.0;
const TOP_H: f32 = 40.0;
const STATUS_H: f32 = 24.0;
const ROW_H: f32 = 28.0;
const COL_W: [f32; 6] = [70.0, 180.0, 140.0, 80.0, 140.0, 110.0];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Terminal,
    Table,
}

struct TableScroll {
    row: usize,
    down: bool,
    frames: u64,
    started: Option<Instant>,
    done: bool,
}

struct Spike {
    probe: Rc<RefCell<Probe>>,
    mode: Mode,
    model: TerminalModel,
    generator: OutputGenerator,
    rows: Rc<Vec<TableRow>>,
    tab: Tab,
    selected: usize,
    scroll: UniformListScrollHandle,
    modal: bool,
    host_result: Option<&'static str>,
    root_focus: FocusHandle,
    cancel_focus: FocusHandle,
    trust_focus: FocusHandle,
    cell_w: Option<f32>,
    cat_started: Option<Instant>,
    cat_frames: u64,
    cat_done: bool,
    table: TableScroll,
}

fn col(c: [u8; 3]) -> Rgba {
    rgb(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32)
}

impl Spike {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mode = Mode::from_env();
        let root_focus = cx.focus_handle();
        let cancel_focus = cx.focus_handle();
        let trust_focus = cx.focus_handle();
        let modal = mode == Mode::A11y;
        if modal {
            window.focus(&cancel_focus, cx);
        } else {
            window.focus(&root_focus, cx);
        }
        // Wake the window at least every 250 ms so the idle-exit check runs.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            probe: Rc::new(RefCell::new(Probe::new())),
            mode,
            model: TerminalModel::new(100, 30, 10_000),
            generator: OutputGenerator::new(),
            rows: Rc::new(table_rows()),
            tab: Tab::Terminal,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            modal,
            host_result: None,
            root_focus,
            cancel_focus,
            trust_focus,
            cell_w: None,
            cat_started: None,
            cat_frames: 0,
            cat_done: false,
            table: TableScroll { row: 0, down: true, frames: 0, started: None, done: false },
        }
    }

    fn open_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = true;
        window.focus(&self.cancel_focus, cx);
        cx.notify();
    }

    fn close_modal(&mut self, trusted: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = false;
        self.host_result = Some(if trusted { "trusted" } else { "cancelled" });
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if self.modal {
            match key {
                "escape" => self.close_modal(false, window, cx),
                "enter" => {
                    if self.trust_focus.is_focused(window) {
                        self.close_modal(true, window, cx);
                    } else {
                        self.close_modal(false, window, cx);
                    }
                }
                "tab" => {
                    // Two focusable controls: Tab and Shift+Tab both just toggle.
                    if self.cancel_focus.is_focused(window) {
                        window.focus(&self.trust_focus, cx);
                    } else {
                        window.focus(&self.cancel_focus, cx);
                    }
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if ev.keystroke.modifiers.control && key == "1" {
            self.tab = Tab::Terminal;
        } else if ev.keystroke.modifiers.control && key == "2" {
            self.tab = Tab::Table;
        } else if self.tab == Tab::Terminal {
            self.model.scroll_to_bottom();
        } else if key == "down" {
            self.selected = (self.selected + 1).min(TABLE_ROWS - 1);
            self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        } else if key == "up" {
            self.selected = self.selected.saturating_sub(1);
            self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn drive_modes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Idle => {
                if let Some(after) = self.mode.exit_after() {
                    if self.probe.borrow().elapsed() >= after {
                        cx.quit();
                    }
                }
            }
            Mode::Cat if !self.cat_done => {
                let started = *self.cat_started.get_or_insert_with(Instant::now);
                let chunk = self.generator.chunk(1 << 20);
                self.model.feed(&chunk);
                self.cat_frames += 1;
                if self.model.bytes_fed >= self.mode.cat_bytes() {
                    self.cat_done = true;
                    report("cat_ms", format!("{:.1}", started.elapsed().as_secs_f64() * 1e3));
                    report("cat_frames", self.cat_frames);
                    report("cat_mib", self.model.bytes_fed >> 20);
                    report("rss_kb_after_cat", rss_kb());
                    cx.quit();
                } else {
                    window.request_animation_frame();
                }
            }
            Mode::Table if !self.table.done => {
                if self.tab != Tab::Table {
                    self.tab = Tab::Table;
                    window.request_animation_frame();
                    return;
                }
                let t = &mut self.table;
                let started = *t.started.get_or_insert_with(Instant::now);
                let vh = window.viewport_size().height.as_f32() - TOP_H - STATUS_H - ROW_H;
                let max_row = TABLE_ROWS.saturating_sub((vh / ROW_H) as usize);
                self.scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.), px(-(t.row as f32 * ROW_H))));
                t.frames += 1;
                if t.down {
                    t.row += 20;
                    if t.row >= max_row {
                        t.row = max_row;
                        t.down = false;
                    }
                } else if t.row <= 20 {
                    t.done = true;
                    let total = started.elapsed().as_secs_f64() * 1e3;
                    report("table_frames", t.frames);
                    report("table_ms", format!("{total:.1}"));
                    report("table_avg_frame_ms", format!("{:.3}", total / t.frames as f64));
                    cx.quit();
                    return;
                } else {
                    t.row -= 20;
                }
                window.request_animation_frame();
            }
            _ => {}
        }
    }

    fn render_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cw = *self.cell_w.get_or_insert_with(|| {
            let ts = window.text_system();
            let id = ts.resolve_font(&font(MONO));
            ts.advance(id, px(FONT_PX), 'M').map(|s| s.width.as_f32()).unwrap_or(8.0)
        });
        let vp = window.viewport_size();
        let cols = (vp.width.as_f32() / cw).floor() as usize;
        let lines = ((vp.height.as_f32() - TOP_H - STATUS_H) / LINE_H).floor() as usize;
        self.model.resize(cols, lines);
        let cursor = self.model.cursor();
        let grid = self.model.runs().into_iter().map(|line| {
            div().relative().w_full().h(px(LINE_H)).children(line.into_iter().map(|r| {
                let n = r.text.chars().count() as f32;
                div()
                    .absolute()
                    .left(px(r.col as f32 * cw))
                    .w(px(n * cw))
                    .h(px(LINE_H))
                    .bg(col(r.bg))
                    .text_color(col(r.fg))
                    .when(r.bold, |d| d.font_weight(FontWeight::BOLD))
                    .whitespace_nowrap()
                    .child(r.text)
            }))
        });
        div()
            .id("terminal")
            .role(Role::Terminal)
            .aria_label("Terminal output")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(col(DEFAULT_BG))
            .text_color(col(DEFAULT_FG))
            .font_family(MONO)
            .text_size(px(FONT_PX))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let dy = ev.delta.pixel_delta(px(1.)).y.as_f32();
                if dy > 0.0 {
                    this.model.scroll(3);
                } else if dy < 0.0 {
                    this.model.scroll(-3);
                }
                cx.notify();
            }))
            .children(grid)
            .when_some(cursor, |d, (c, l)| {
                d.child(
                    div()
                        .absolute()
                        .left(px(c as f32 * cw))
                        .top(px(l as f32 * LINE_H))
                        .w(px(cw))
                        .h(px(LINE_H))
                        .bg(col(DEFAULT_FG)),
                )
            })
    }

    fn render_table(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let header = div()
            .id("table-header")
            .role(Role::Row)
            .flex()
            .flex_row()
            .h(px(ROW_H))
            .flex_none()
            .bg(rgb(0x222b38))
            .text_color(rgb(0xe6edf3))
            .font_weight(FontWeight::BOLD)
            .children(TABLE_COLUMNS.iter().enumerate().map(|(i, name)| {
                div()
                    .id(("th", i))
                    .role(Role::ColumnHeader)
                    .aria_label(*name)
                    .w(px(COL_W[i]))
                    .px_2()
                    .child(*name)
            }));
        let rows = self.rows.clone();
        let list = uniform_list(
            "rows",
            TABLE_ROWS,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let r = &rows[ix];
                        let cells = [
                            r.id.to_string(),
                            r.hostname.clone(),
                            r.address.clone(),
                            r.site.to_string(),
                            r.platform.to_string(),
                            r.state.to_string(),
                        ];
                        let selected = this.selected == ix;
                        div()
                            .id(("row", ix))
                            .role(Role::Row)
                            .aria_row_index(ix + 2)
                            .aria_selected(selected)
                            .flex()
                            .flex_row()
                            .h(px(ROW_H))
                            .w_full()
                            .text_color(rgb(0xe6edf3))
                            .bg(if selected {
                                rgb(0x1f5fbf)
                            } else if ix % 2 == 0 {
                                rgb(0x0d1117)
                            } else {
                                rgb(0x121820)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = ix;
                                cx.notify();
                            }))
                            .children(cells.into_iter().enumerate().map(|(c, text)| {
                                div()
                                    .id(("cell", ix * 6 + c))
                                    .role(Role::Cell)
                                    .aria_column_index(c + 1)
                                    .aria_label(SharedString::from(text.clone()))
                                    .w(px(COL_W[c]))
                                    .px_2()
                                    .child(text)
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .id("table")
            .role(Role::Table)
            .aria_label("Device inventory")
            .aria_row_count(TABLE_ROWS + 1)
            .aria_column_count(6)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x0d1117))
            .child(header)
            .child(div().flex_1().min_h_0().child(list))
    }

    fn render_modal(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let focused_ring = |on: bool| if on { rgb(0x4f8ce8) } else { rgb(0x5b6675) };
        deferred(
            div()
                .id("modal-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(rgba(0x000000aa))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("modal")
                        .role(Role::AlertDialog)
                        .aria_label("Unknown host key")
                        .aria_description(format!(
                            "{} {} {} This host has not been seen before.",
                            HOST_KEY_PROMPT.host,
                            HOST_KEY_PROMPT.key_type,
                            HOST_KEY_PROMPT.fingerprint
                        ))
                        .w(px(520.))
                        .p_4()
                        .gap_2()
                        .flex()
                        .flex_col()
                        .bg(rgb(0x1b2430))
                        .border_1()
                        .border_color(rgb(0x5b6675))
                        .rounded_md()
                        .text_color(rgb(0xe6edf3))
                        .child(div().font_weight(FontWeight::BOLD).text_lg().child("Unknown host key"))
                        .child(div().child(format!("Host: {}", HOST_KEY_PROMPT.host)))
                        .child(div().child(format!("Key type: {}", HOST_KEY_PROMPT.key_type)))
                        .child(div().child(format!("Fingerprint: {}", HOST_KEY_PROMPT.fingerprint)))
                        .child(div().child("This host has not been seen before."))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_2()
                                .justify_end()
                                .mt_2()
                                .child(
                                    div()
                                        .id("btn-cancel")
                                        .role(Role::Button)
                                        .aria_label("Cancel")
                                        .track_focus(&self.cancel_focus)
                                        .px_3()
                                        .py_1()
                                        .border_2()
                                        .border_color(focused_ring(false))
                                        .focus(|s| s.border_color(rgb(0x4f8ce8)))
                                        .bg(rgb(0x2a3544))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, w, cx| this.close_modal(false, w, cx)))
                                        .child("Cancel"),
                                )
                                .child(
                                    div()
                                        .id("btn-trust")
                                        .role(Role::Button)
                                        .aria_label("Trust and connect")
                                        .track_focus(&self.trust_focus)
                                        .px_3()
                                        .py_1()
                                        .border_2()
                                        .border_color(focused_ring(false))
                                        .focus(|s| s.border_color(rgb(0x4f8ce8)))
                                        .bg(rgb(0x2a3544))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, w, cx| this.close_modal(true, w, cx)))
                                        .child("Trust and connect"),
                                ),
                        ),
                ),
        )
    }
}

impl Render for Spike {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drive_modes(window, cx);
        let probe = self.probe.clone();
        let tab = self.tab;
        let tab_btn = |id: &'static str, label: &'static str, t: Tab, cx: &mut Context<Self>| {
            div()
                .id(id)
                .role(Role::Tab)
                .aria_label(label)
                .aria_selected(tab == t)
                .px_3()
                .py_1()
                .cursor_pointer()
                .bg(if tab == t { rgb(0x1f5fbf) } else { rgb(0x2a3544) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = t;
                    cx.notify();
                }))
                .child(label)
        };
        let status = format!(
            "fed {} MiB, history {} lines{}",
            self.model.bytes_fed >> 20,
            self.model.history_lines(),
            self.host_result.map(|r| format!("   host key: {r}")).unwrap_or_default()
        );
        let content = match self.tab {
            Tab::Terminal => self.render_terminal(window, cx).into_any_element(),
            Tab::Table => self.render_table(cx).into_any_element(),
        };
        div()
            .id("root")
            .role(Role::Application)
            .aria_label("NetStacks spike: gpui")
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| this.on_key(ev, w, cx)))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(col(DEFAULT_BG))
            .text_color(rgb(0xe6edf3))
            .text_size(px(14.))
            .child(canvas(
                |_, _, _| (),
                move |_, _, _, _| {
                    probe.borrow_mut().frame();
                },
            ).absolute().size(px(1.)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(TOP_H))
                    .flex_none()
                    .bg(rgb(0x161d27))
                    .child(
                        div()
                            .id("tabs")
                            .role(Role::TabList)
                            .aria_label("Views")
                            .flex()
                            .flex_row()
                            .gap_1()
                            .child(tab_btn("tab-terminal", "Terminal", Tab::Terminal, cx))
                            .child(tab_btn("tab-table", "Table", Tab::Table, cx)),
                    )
                    .child(
                        div()
                            .id("open-modal")
                            .role(Role::Button)
                            .aria_label("Unknown host key…")
                            .px_3()
                            .py_1()
                            .bg(rgb(0x2a3544))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, w, cx| this.open_modal(w, cx)))
                            .child("Unknown host key…"),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(content))
            .child(
                div()
                    .id("status")
                    .role(Role::Status)
                    .aria_label(SharedString::from(status.clone()))
                    .h(px(STATUS_H))
                    .flex_none()
                    .px_2()
                    .bg(rgb(0x161d27))
                    .text_size(px(12.))
                    .child(status),
            )
            .when(self.modal, |d| d.child(self.render_modal(cx)))
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
        cx.set_menus([Menu::new("File").items([MenuItem::action("Quit", Quit)])]);
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("NetStacks spike: gpui".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Spike::new(window, cx)),
        )
        .unwrap();
        cx.activate(true);
    });
}
