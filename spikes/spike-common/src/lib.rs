//! Shared pieces for the toolkit spikes so every spike measures the same work:
//! one terminal model (alacritty_terminal fed from bytes, no PTY), one output
//! generator, one 10k-row table data set, and the same timing and memory probes.
#![forbid(unsafe_code)]

use std::io::Write as _;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, Rgb};

/// One cell as the renderer needs it: a glyph and resolved colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderCell {
    pub c: char,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub bold: bool,
    pub inverse: bool,
}

/// A run of consecutive cells on one line sharing fg, bg and bold.
#[derive(Clone, Debug)]
pub struct RenderRun {
    pub col: usize,
    pub text: String,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub bold: bool,
}

struct Sink;
impl EventListener for Sink {
    fn send_event(&self, _event: Event) {}
}

#[derive(Clone, Copy)]
struct Size {
    cols: usize,
    lines: usize,
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// The 16 ANSI colours and default fg/bg used by every spike (same palette, so
/// the pixels are comparable too).
pub const PALETTE: [[u8; 3]; 16] = [
    [0x1b, 0x24, 0x30],
    [0xd0, 0x3a, 0x3a],
    [0x2e, 0x9e, 0x5b],
    [0xc9, 0x8a, 0x1a],
    [0x1f, 0x5f, 0xbf],
    [0x8a, 0x4b, 0xd6],
    [0x1a, 0x9c, 0xa8],
    [0xd5, 0xdb, 0xe3],
    [0x5b, 0x66, 0x75],
    [0xf0, 0x5a, 0x5a],
    [0x45, 0xc1, 0x7a],
    [0xe8, 0xb3, 0x3c],
    [0x4f, 0x8c, 0xe8],
    [0xaa, 0x7b, 0xf0],
    [0x3c, 0xc4, 0xd0],
    [0xff, 0xff, 0xff],
];
pub const DEFAULT_FG: [u8; 3] = [0xe6, 0xed, 0xf3];
pub const DEFAULT_BG: [u8; 3] = [0x0d, 0x11, 0x17];

fn resolve(color: Color, default: [u8; 3]) -> [u8; 3] {
    match color {
        Color::Spec(Rgb { r, g, b }) => [r, g, b],
        Color::Indexed(i) if (i as usize) < PALETTE.len() => PALETTE[i as usize],
        Color::Indexed(i) if i >= 232 => {
            let v = 8 + (i - 232) * 10;
            [v, v, v]
        }
        Color::Indexed(i) => {
            let i = i - 16;
            let step = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
            [step(i / 36), step((i % 36) / 6), step(i % 6)]
        }
        Color::Named(n) => match n {
            NamedColor::Foreground | NamedColor::BrightForeground => DEFAULT_FG,
            NamedColor::Background => DEFAULT_BG,
            NamedColor::Cursor => DEFAULT_FG,
            NamedColor::DimForeground => PALETTE[7],
            other => {
                let idx = other as usize;
                if idx < 16 { PALETTE[idx] } else if idx < 24 { PALETTE[idx - 16] } else { default }
            }
        },
    }
}

/// A terminal fed from bytes. No PTY, no threads: the caller feeds it.
pub struct TerminalModel {
    term: Term<Sink>,
    parser: Processor,
    size: Size,
    pub bytes_fed: u64,
}

impl TerminalModel {
    pub fn new(cols: usize, lines: usize, scrollback: usize) -> Self {
        let size = Size { cols, lines };
        let config = Config { scrolling_history: scrollback, ..Config::default() };
        Self { term: Term::new(config, &size, Sink), parser: Processor::new(), size, bytes_fed: 0 }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
        self.bytes_fed += bytes.len() as u64;
    }

    pub fn resize(&mut self, cols: usize, lines: usize) {
        if cols == self.size.cols && lines == self.size.lines || cols < 2 || lines < 2 {
            return;
        }
        self.size = Size { cols, lines };
        self.term.resize(self.size);
    }

    pub fn cols(&self) -> usize {
        self.size.cols
    }
    pub fn lines(&self) -> usize {
        self.size.lines
    }

    /// Scroll the viewport: positive is up (into history).
    pub fn scroll(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
    }
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }
    pub fn history_lines(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Cursor position in the viewport (column, line), or None when scrolled away.
    pub fn cursor(&self) -> Option<(usize, usize)> {
        let content = self.term.renderable_content();
        let p = content.cursor.point;
        (p.line.0 >= 0).then(|| (p.column.0, p.line.0 as usize))
    }

    /// The visible grid as runs per line, coalescing cells with equal attributes.
    pub fn runs(&self) -> Vec<Vec<RenderRun>> {
        let mut lines: Vec<Vec<RenderRun>> = (0..self.size.lines).map(|_| Vec::new()).collect();
        let content = self.term.renderable_content();
        for cell in content.display_iter {
            let line = cell.point.line.0;
            if line < 0 || line as usize >= self.size.lines {
                continue;
            }
            let flags = cell.cell.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let mut fg = resolve(cell.cell.fg, DEFAULT_FG);
            let mut bg = resolve(cell.cell.bg, DEFAULT_BG);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let bold = flags.contains(Flags::BOLD);
            let c = if cell.cell.c == '\0' { ' ' } else { cell.cell.c };
            let runs = &mut lines[line as usize];
            match runs.last_mut() {
                Some(run)
                    if run.fg == fg
                        && run.bg == bg
                        && run.bold == bold
                        && run.col + run.text.chars().count() == cell.point.column.0 =>
                {
                    run.text.push(c);
                }
                _ => runs.push(RenderRun { col: cell.point.column.0, text: c.to_string(), fg, bg, bold }),
            }
        }
        lines
    }

    /// The visible grid cell by cell (for renderers that draw per cell).
    pub fn cells(&self) -> Vec<Vec<RenderCell>> {
        let blank = RenderCell { c: ' ', fg: DEFAULT_FG, bg: DEFAULT_BG, bold: false, inverse: false };
        let mut grid = vec![vec![blank; self.size.cols]; self.size.lines];
        let content = self.term.renderable_content();
        for cell in content.display_iter {
            let (line, col) = (cell.point.line.0, cell.point.column.0);
            if line < 0 || line as usize >= self.size.lines || col >= self.size.cols {
                continue;
            }
            let flags = cell.cell.flags;
            grid[line as usize][col] = RenderCell {
                c: if cell.cell.c == '\0' { ' ' } else { cell.cell.c },
                fg: resolve(cell.cell.fg, DEFAULT_FG),
                bg: resolve(cell.cell.bg, DEFAULT_BG),
                bold: flags.contains(Flags::BOLD),
                inverse: flags.contains(Flags::INVERSE),
            };
        }
        grid
    }

    pub fn point(col: usize, line: usize) -> (Column, Line) {
        (Column(col), Line(line as i32))
    }
}

/// Deterministic coloured output resembling `show` command output and a big `cat`.
pub struct OutputGenerator {
    line_no: u64,
}

impl Default for OutputGenerator {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputGenerator {
    pub fn new() -> Self {
        Self { line_no: 0 }
    }

    /// Produce at least `bytes` of output, whole lines, with SGR colour changes.
    pub fn chunk(&mut self, bytes: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes + 160);
        while out.len() < bytes {
            let n = self.line_no;
            self.line_no += 1;
            let color = 31 + (n % 7) as u8;
            let iface = n % 48;
            let _ = write!(
                out,
                "\x1b[{color}m{n:08}\x1b[0m GigabitEthernet0/0/{iface}  up  up  \x1b[1m{bytes}\x1b[0m in \x1b[3{c2}m{pkts}\x1b[0m pkts  mtu 1500  bw 1000000 Kbit/sec  dly 10 usec\r\n",
                bytes = n.wrapping_mul(7919) % 1_000_000_007,
                c2 = (n % 6) + 1,
                pkts = n.wrapping_mul(104_729) % 99_991,
            );
        }
        out
    }
}

/// One row of the 10k-row table (a device inventory).
#[derive(Clone, Debug)]
pub struct TableRow {
    pub id: u32,
    pub hostname: String,
    pub address: String,
    pub site: &'static str,
    pub platform: &'static str,
    pub state: &'static str,
}

pub const TABLE_COLUMNS: [&str; 6] = ["ID", "Hostname", "Address", "Site", "Platform", "State"];
pub const TABLE_ROWS: usize = 10_000;

pub fn table_rows() -> Vec<TableRow> {
    const SITES: [&str; 6] = ["ams1", "fra2", "lhr1", "iad3", "sjc1", "sin2"];
    const PLATFORMS: [&str; 4] = ["Cisco IOS XE", "Cisco IOS XR", "Juniper Junos", "Arista EOS"];
    const STATES: [&str; 3] = ["active", "stale", "unreachable"];
    (0..TABLE_ROWS as u32)
        .map(|i| TableRow {
            id: i,
            hostname: format!("{}-core-{:04}", SITES[(i % 6) as usize], i),
            address: format!("10.{}.{}.{}", (i / 65536) % 256, (i / 256) % 256, i % 256),
            site: SITES[(i % 6) as usize],
            platform: PLATFORMS[(i % 4) as usize],
            state: STATES[(i % 11 % 3) as usize],
        })
        .collect()
}

/// What the spike does after it opens, chosen by `SPIKE_MODE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Report first frame, idle, exit after `SPIKE_EXIT_AFTER_SECS` (default 8).
    Idle,
    /// Feed `SPIKE_CAT_MB` (default 100) MiB through the terminal, 1 MiB per frame, then exit.
    Cat,
    /// Scroll the 10k-row table top to bottom and back, 20 rows per frame, then exit.
    Table,
    /// Open with the host-key modal showing and stay for screen-reader inspection.
    A11y,
    /// Normal interactive use (no automation, no exit).
    Interactive,
}

impl Mode {
    pub fn from_env() -> Self {
        match std::env::var("SPIKE_MODE").as_deref() {
            Ok("idle") => Mode::Idle,
            Ok("cat") => Mode::Cat,
            Ok("table") => Mode::Table,
            Ok("a11y") => Mode::A11y,
            _ => Mode::Interactive,
        }
    }
    pub fn exit_after(self) -> Option<Duration> {
        match self {
            Mode::Idle => Some(Duration::from_secs(env_u64("SPIKE_EXIT_AFTER_SECS", 8))),
            _ => None,
        }
    }
    pub fn cat_bytes(self) -> u64 {
        env_u64("SPIKE_CAT_MB", 100) * 1024 * 1024
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Timing probes. The launcher sets `SPIKE_T0` to nanoseconds since the Unix
/// epoch just before exec, so cold start includes process creation and loading.
pub struct Probe {
    started: Instant,
    first_frame_reported: bool,
}

impl Default for Probe {
    fn default() -> Self {
        Self::new()
    }
}

impl Probe {
    pub fn new() -> Self {
        Self { started: Instant::now(), first_frame_reported: false }
    }

    /// Milliseconds since the launcher's `SPIKE_T0`, or since `main` when unset.
    pub fn since_launch_ms(&self) -> f64 {
        if let Some(t0) = std::env::var("SPIKE_T0").ok().and_then(|v| v.parse::<u128>().ok()) {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            return now.saturating_sub(t0) as f64 / 1e6;
        }
        self.started.elapsed().as_secs_f64() * 1e3
    }

    /// Call once per frame; the first call prints the cold-start line.
    pub fn frame(&mut self) -> bool {
        if self.first_frame_reported {
            return false;
        }
        self.first_frame_reported = true;
        report("first_frame_ms", format!("{:.1}", self.since_launch_ms()));
        report("rss_kb_first_frame", rss_kb().to_string());
        true
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

/// Resident set size in KiB from /proc (Linux); 0 elsewhere.
pub fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

/// Peak resident set size in KiB from /proc (Linux); 0 elsewhere.
pub fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

/// Print one `SPIKE key=value` line, flushed, for the measurement script.
pub fn report(key: &str, value: impl std::fmt::Display) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "SPIKE {key}={value}");
    let _ = out.flush();
}

/// The modal every spike shows. Enter must never accept it by accident, so the
/// default focus is Cancel and only an explicit activation of Trust accepts.
pub struct HostKeyPrompt {
    pub host: &'static str,
    pub key_type: &'static str,
    pub fingerprint: &'static str,
}

pub const HOST_KEY_PROMPT: HostKeyPrompt = HostKeyPrompt {
    host: "core-rtr-01.example.net:22",
    key_type: "ssh-ed25519",
    fingerprint: "SHA256:u9k0z7fQyNq2lJp6Yw1dQ4bVxH0eRgT3sKm8nZaPcLw",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_and_renders_runs() {
        let mut t = TerminalModel::new(40, 5, 100);
        t.feed(b"\x1b[31mred\x1b[0m plain\r\n");
        let runs = t.runs();
        assert_eq!(runs[0][0].text, "red");
        assert_eq!(runs[0][0].fg, PALETTE[1]);
        assert!(runs[0][1].text.starts_with(" plain"));
    }

    #[test]
    fn generator_makes_whole_lines() {
        let mut g = OutputGenerator::new();
        let c = g.chunk(4096);
        assert!(c.len() >= 4096);
        assert!(c.ends_with(b"\r\n"));
    }

    #[test]
    fn table_has_ten_thousand_rows() {
        assert_eq!(table_rows().len(), TABLE_ROWS);
    }
}
