//! Throwaway egui/eframe 0.37 spike. See ../SPIKE-SPEC.md. No unsafe.
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui::{Align2, Color32, FontId, Key, Modifiers, Sense, Role, WidgetInfo};
use egui_extras::{Column, TableBuilder};
use spike_common::{
    DEFAULT_BG, HOST_KEY_PROMPT, Mode, OutputGenerator, Probe, TABLE_COLUMNS, TableRow, TerminalModel, report,
    rss_kb, table_rows,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Terminal,
    Table,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum TablePhase {
    Down,
    Up,
    Done,
}

struct App {
    mode: Mode,
    probe: Probe,
    tab: Tab,
    model: TerminalModel,
    generator: OutputGenerator,
    rows: Vec<TableRow>,
    selected: Option<usize>,
    scroll_to_selected: bool,
    modal_open: bool,
    modal_just_opened: bool,
    host_key: &'static str,
    cell: Option<(f32, f32)>,
    wheel_accum: f32,
    // cat
    cat_started: Option<Instant>,
    cat_frames: u64,
    cat_done: bool,
    // table
    table_started: Option<Instant>,
    table_frames: u64,
    table_offset: f32,
    table_phase: TablePhase,
    first_seen: bool,
}

impl App {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            probe: Probe::new(),
            tab: Tab::Terminal,
            model: TerminalModel::new(80, 24, 10_000),
            generator: OutputGenerator::new(),
            rows: table_rows(),
            selected: None,
            scroll_to_selected: false,
            modal_open: mode == Mode::A11y,
            modal_just_opened: mode == Mode::A11y,
            host_key: "",
            cell: None,
            wheel_accum: 0.0,
            cat_started: None,
            cat_frames: 0,
            cat_done: false,
            table_started: None,
            table_frames: 0,
            table_offset: 0.0,
            table_phase: TablePhase::Down,
            first_seen: false,
        }
    }

    fn mono() -> FontId {
        FontId::monospace(13.0)
    }

    fn open_modal(&mut self) {
        self.modal_open = true;
        self.modal_just_opened = true;
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.selectable_label(self.tab == Tab::Terminal, "Terminal").clicked() {
                self.tab = Tab::Terminal;
            }
            if ui.selectable_label(self.tab == Tab::Table, "Table").clicked() {
                self.tab = Tab::Table;
            }
            ui.separator();
            if ui.button("Unknown host key…").clicked() {
                self.open_modal();
            }
        });
    }

    fn status_text(&self) -> String {
        let mut s = match self.tab {
            Tab::Terminal => format!(
                "fed {} MiB, history {} lines",
                self.model.bytes_fed >> 20,
                self.model.history_lines()
            ),
            Tab::Table => match self.selected {
                Some(i) => format!("selected row {i}"),
                None => "no selection".to_string(),
            },
        };
        if !self.host_key.is_empty() {
            s.push_str("  |  host key: ");
            s.push_str(self.host_key);
        }
        s
    }

    fn terminal_ui(&mut self, ui: &mut egui::Ui) {
        let font = Self::mono();
        let (cw, ch) = *self.cell.get_or_insert_with(|| {
            ui.ctx().fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)))
        });
        let avail = ui.available_size();
        let size = egui::vec2(avail.x, (avail.y).max(ch * 2.0));
        let (rect, resp) = ui.allocate_exact_size(size, Sense::focusable_noninteractive());
        let cols = (rect.width() / cw).floor().max(2.0) as usize;
        let lines = (rect.height() / ch).floor().max(2.0) as usize;
        self.model.resize(cols, lines);

        let runs = self.model.runs();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(DEFAULT_BG[0], DEFAULT_BG[1], DEFAULT_BG[2]));
        for (li, line) in runs.iter().enumerate() {
            let y = rect.min.y + li as f32 * ch;
            for run in line {
                let x = rect.min.x + run.col as f32 * cw;
                if run.bg != DEFAULT_BG {
                    let w = run.text.chars().count() as f32 * cw;
                    painter.rect_filled(
                        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, ch)),
                        0.0,
                        Color32::from_rgb(run.bg[0], run.bg[1], run.bg[2]),
                    );
                }
                painter.text(
                    egui::pos2(x, y),
                    Align2::LEFT_TOP,
                    &run.text,
                    font.clone(),
                    Color32::from_rgb(run.fg[0], run.fg[1], run.fg[2]),
                );
            }
        }
        if self.model.display_offset() == 0 {
            if let Some((c, l)) = self.model.cursor() {
                let r = egui::Rect::from_min_size(
                    egui::pos2(rect.min.x + c as f32 * cw, rect.min.y + l as f32 * ch),
                    egui::vec2(cw, ch),
                );
                painter.rect_filled(r, 0.0, Color32::from_rgb(0xe6, 0xed, 0xf3));
            }
        }
        // Accessibility: the painted grid is one focusable node with role Label (closest AccessKit
        // role egui exposes for static text) whose label is the visible text, lines joined by \n.
        resp.widget_info(|| {
            let text: Vec<String> = runs
                .iter()
                .map(|l| l.iter().map(|r| r.text.as_str()).collect::<String>().trim_end().to_string())
                .collect();
            WidgetInfo::labeled(Role::Label, true, format!("Terminal: {}", text.join("\n")))
        });
    }

    fn table_ui(&mut self, ui: &mut egui::Ui) {
        let mut table = TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .columns(Column::remainder().at_least(60.0), TABLE_COLUMNS.len())
            .min_scrolled_height(0.0)
            .max_scroll_height(f32::INFINITY);
        let auto = self.mode == Mode::Table && self.table_phase != TablePhase::Done;
        if auto {
            table = table.vertical_scroll_offset(self.table_offset);
        } else if self.scroll_to_selected {
            if let Some(s) = self.selected {
                table = table.scroll_to_row(s, None);
            }
            self.scroll_to_selected = false;
        }
        let rows = &self.rows;
        let selected = &mut self.selected;
        let out = table
            .header(28.0, |mut header| {
                for name in TABLE_COLUMNS {
                    header.col(|ui| {
                        ui.strong(name);
                    });
                }
            })
            .body(|body| {
                body.rows(28.0, rows.len(), |mut row| {
                    let i = row.index();
                    let r = &rows[i];
                    let sel = *selected == Some(i);
                    let cells = [
                        r.id.to_string(),
                        r.hostname.clone(),
                        r.address.clone(),
                        r.site.to_string(),
                        r.platform.to_string(),
                        r.state.to_string(),
                    ];
                    for c in cells {
                        row.col(|ui| {
                            if ui.selectable_label(sel, c).clicked() {
                                *selected = Some(i);
                            }
                        });
                    }
                });
            });
        if auto {
            let max = (out.content_size.y - out.inner_rect.height()).max(0.0);
            let step = 20.0 * (28.0 + ui_item_spacing_y(out.inner_rect));
            self.table_frames += 1;
            match self.table_phase {
                TablePhase::Down => {
                    self.table_offset += step;
                    if self.table_offset >= max {
                        self.table_offset = max;
                        self.table_phase = TablePhase::Up;
                    }
                }
                TablePhase::Up => {
                    self.table_offset -= step;
                    if self.table_offset <= 0.0 {
                        self.table_offset = 0.0;
                        self.table_phase = TablePhase::Done;
                    }
                }
                TablePhase::Done => {}
            }
        }
    }

    fn modal_ui(&mut self, ctx: &egui::Context) {
        let focus_cancel = std::mem::take(&mut self.modal_just_opened);
        let mut result: Option<&'static str> = None;
        let resp = egui::Modal::new(egui::Id::unique("host_key_modal")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Unknown host key");
            ui.add_space(8.0);
            ui.label(format!("Host: {}", HOST_KEY_PROMPT.host));
            ui.label(format!("Key type: {}", HOST_KEY_PROMPT.key_type));
            ui.label(format!("Fingerprint: {}", HOST_KEY_PROMPT.fingerprint));
            ui.add_space(8.0);
            ui.label("This host has not been seen before.");
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel");
                if focus_cancel {
                    cancel.request_focus();
                }
                if cancel.clicked() {
                    result = Some("cancelled");
                }
                if ui.button("Trust and connect").clicked() {
                    result = Some("trusted");
                }
            });
        });
        if result.is_none() && resp.is_top_modal && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            result = Some("cancelled");
        }
        if let Some(r) = result {
            self.host_key = r;
            self.modal_open = false;
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        if self.modal_open {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Num1)) {
            self.tab = Tab::Terminal;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Num2)) {
            self.tab = Tab::Table;
        }
        match self.tab {
            Tab::Terminal => {
                let (wheel, key) = ctx.input(|i| {
                    (
                        i.smooth_scroll_delta.y,
                        i.events.iter().any(|e| {
                            matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::Text(_))
                        }),
                    )
                });
                if key {
                    self.model.scroll_to_bottom();
                }
                self.wheel_accum += wheel;
                // one notch is ~50 points in egui's winit backend
                let notches = (self.wheel_accum / 50.0).trunc();
                if notches != 0.0 {
                    self.wheel_accum -= notches * 50.0;
                    self.model.scroll(notches as i32 * 3);
                }
            }
            Tab::Table => {
                let n = self.rows.len();
                let down = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
                let up = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
                if down {
                    self.selected = Some(self.selected.map_or(0, |s| (s + 1).min(n - 1)));
                    self.scroll_to_selected = true;
                }
                if up {
                    self.selected = Some(self.selected.map_or(0, |s| s.saturating_sub(1)));
                    self.scroll_to_selected = true;
                }
            }
        }
    }
}

fn ui_item_spacing_y(_r: egui::Rect) -> f32 {
    // default egui item_spacing.y; table rows are 28 + spacing
    3.0
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let first = self.probe.frame();
        if first {
            self.first_seen = true;
            match self.mode {
                Mode::Cat => self.cat_started = Some(Instant::now()),
                Mode::Table => {
                    self.tab = Tab::Table;
                    self.table_started = Some(Instant::now());
                }
                _ => {}
            }
        }

        // Mode drivers
        match self.mode {
            Mode::Idle => {
                if let Some(d) = self.mode.exit_after() {
                    if self.probe.elapsed() >= d {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(250));
            }
            Mode::Cat => {
                if !self.cat_done {
                    if self.model.bytes_fed >= self.mode.cat_bytes() {
                        let ms = self.cat_started.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1e3);
                        report("cat_ms", format!("{ms:.1}"));
                        report("cat_frames", self.cat_frames);
                        report("cat_mib", self.model.bytes_fed >> 20);
                        report("rss_kb_after_cat", rss_kb());
                        self.cat_done = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        let chunk = self.generator.chunk(1 << 20);
                        self.model.feed(&chunk);
                        self.cat_frames += 1;
                        ctx.request_repaint();
                    }
                }
            }
            Mode::Table => {
                if self.table_phase == TablePhase::Done && self.table_started.is_some() {
                    let total = self.table_started.take().unwrap().elapsed().as_secs_f64() * 1e3;
                    report("table_frames", self.table_frames);
                    report("table_ms", format!("{total:.1}"));
                    report("table_avg_frame_ms", format!("{:.3}", total / self.table_frames.max(1) as f64));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    ctx.request_repaint();
                }
            }
            Mode::A11y | Mode::Interactive => {}
        }

        self.handle_input(&ctx);

        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.label(self.status_text());
        });
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Terminal => self.terminal_ui(ui),
            Tab::Table => self.table_ui(ui),
        });

        if self.modal_open {
            self.modal_ui(&ctx);
        }
    }
}

fn main() -> eframe::Result {
    let mode = Mode::from_env();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
            .with_title("NetStacks spike: egui"),
        ..Default::default()
    };
    let r = eframe::run_native(
        "NetStacks spike: egui",
        options,
        Box::new(move |_cc| Ok(Box::new(App::new(mode)))),
    );
    r
}
