//! Session log writing (`docs/11` M2-T11).
//!
//! Every open session registers with the [`SessionLogHub`] and holds a
//! [`SessionLogLink`]. Starting a log puts a [`LogWriter`] in the session's
//! slot; the session task hands it every chunk of device output, stamped as
//! it happens. The writer runs on the blocking pool and writes plain text,
//! raw bytes or one HTML document to a uniquely named file in the logs
//! directory. It ends when the log is stopped or the session closes.
//!
//! All three formats pass every complete line through the credentials-only
//! scrubber (`docs/03` §3) before it is written; a partial line is written
//! once it has waited [`PARTIAL_LINE_AFTER`] (as [`crate::cast`] does),
//! stamped with the time its last bytes arrived. The writer takes the time of
//! every call from its caller, so the store uses the clock and the
//! golden-file tests use fixed instants and stamps.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use nsn_ai::scrub_credentials;
use nsn_backend::SessionLogStore;
use nsn_core::{BackendError, LogFile, LogRequest, SessionId, SessionLog, SessionLogFormat};
use nsn_log::warn;
use nsn_term::{Attr, Color, Handler, NamedColor, Processor, Rgb, TerminalTheme};
use tokio::sync::oneshot;

use crate::cast::{PARTIAL_LINE_AFTER, incomplete_utf8_tail};
use crate::db::Db;

/// How often a quiet writer looks for a partial line that has waited long
/// enough.
const TICK: Duration = Duration::from_millis(100);

/// What starting a log gives its writer.
pub(crate) struct LogConfig {
    title: String,
    format: SessionLogFormat,
    timestamps: bool,
    theme: TerminalTheme,
    /// When writing began; the stamps count from here.
    started: Instant,
    /// The wall clock when writing began; the stamps read from here.
    wall: SystemTime,
}

impl LogConfig {
    /// A configuration for `format` over `title`, from the clock.
    pub(crate) fn new(title: String, format: SessionLogFormat, timestamps: bool) -> Self {
        Self {
            title,
            format,
            timestamps,
            theme: TerminalTheme::default(),
            started: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// The session's theme, for the HTML format.
    pub(crate) fn with_theme(mut self, theme: TerminalTheme) -> Self {
        self.theme = theme;
        self
    }
}

/// Writes the session's output in one of the three formats, scrubbing every
/// complete line.
pub(crate) struct LogWriter<W: Write> {
    output: W,
    format: SessionLogFormat,
    timestamps: bool,
    /// The session's terminal colours, which the HTML format resolves the
    /// palette colours against.
    theme: TerminalTheme,
    /// The VT parser, for the formats that strip escape sequences.
    parser: Option<Processor>,
    /// Stamps a line's start; the store's writes local time, the tests fix it.
    stamp: Box<dyn Fn(Instant) -> String>,
    /// Bytes not yet written: the start of a line without its newline.
    partial: Vec<u8>,
    /// When the oldest byte of `partial` arrived.
    partial_since: Option<Instant>,
    /// When the newest byte of `partial` arrived.
    partial_last: Instant,
    /// Whether the open line has already had its stamp written: a flushed
    /// partial line and its continuation share one stamp, because the old
    /// app's per-chunk stamps are designed out (`docs/11` M2-T11).
    stamp_written: bool,
}

impl<W: Write> LogWriter<W> {
    /// Open the log in `format` over `output`; the HTML format writes its
    /// document's head at once.
    pub(crate) fn new(mut output: W, config: &LogConfig) -> io::Result<Self> {
        if config.format == SessionLogFormat::Html {
            output.write_all(html_head(&config.title, &config.theme).as_bytes())?;
        }
        let (started, wall) = (config.started, config.wall);
        Ok(Self {
            output,
            format: config.format,
            timestamps: config.timestamps,
            theme: config.theme.clone(),
            parser: (config.format != SessionLogFormat::Raw).then(Processor::new),
            stamp: Box::new(move |at| {
                let elapsed = at.saturating_duration_since(started);
                let moment = wall.checked_add(elapsed).unwrap_or(wall);
                format_local(moment)
            }),
            partial: Vec::new(),
            partial_since: None,
            partial_last: Instant::now(),
            stamp_written: false,
        })
    }

    /// Fix the stamps for the golden-file tests.
    #[cfg(test)]
    pub(crate) fn set_stamp(&mut self, stamp: Box<dyn Fn(Instant) -> String>) {
        self.stamp = stamp;
    }

    /// The bytes held but not yet written, for the tests.
    #[cfg(test)]
    pub(crate) fn buffered(&self) -> &[u8] {
        &self.partial
    }

    /// Add device output that arrived `at`. Complete lines are written at
    /// once; the rest waits for its newline or for [`Self::tick`].
    pub(crate) fn output(&mut self, bytes: &[u8], at: Instant) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if self.partial_since.is_none() {
            self.partial_since = Some(at);
        }
        self.partial_last = at;
        self.partial.extend_from_slice(bytes);
        while let Some(position) = self.partial.iter().position(|byte| *byte == b'\n') {
            // Take the line's bytes with their newline and drop the newline:
            // `write_line` ends the line itself.
            let mut line: Vec<u8> = self.partial.drain(..=position).collect();
            line.pop();
            self.write_line(&line, at, true)?;
        }
        self.partial_since = (!self.partial.is_empty()).then_some(at);
        Ok(())
    }

    /// Write a partial line that has waited [`PARTIAL_LINE_AFTER`] by `now`.
    pub(crate) fn tick(&mut self, now: Instant) -> io::Result<()> {
        if self
            .partial_since
            .is_some_and(|since| now.saturating_duration_since(since) >= PARTIAL_LINE_AFTER)
        {
            self.flush_partial()?;
            self.output.flush()?;
        }
        Ok(())
    }

    /// Write what is held and flush; the HTML format closes its document.
    pub(crate) fn finish(&mut self) -> io::Result<()> {
        self.flush_partial()?;
        if self.format == SessionLogFormat::Html {
            self.output.write_all(b"</pre>\n</body>\n</html>\n")?;
        }
        self.output.flush()
    }

    /// The underlying writer, once [`Self::finish`] has run.
    pub(crate) fn into_inner(self) -> W {
        self.output
    }

    /// Write the whole held partial line, except an incomplete UTF-8 sequence
    /// at its end, which waits for the rest of its bytes.
    fn flush_partial(&mut self) -> io::Result<()> {
        if self.partial.is_empty() {
            self.partial_since = None;
            return Ok(());
        }
        let keep = incomplete_utf8_tail(&self.partial);
        let rest = self.partial.split_off(self.partial.len() - keep);
        let held = std::mem::replace(&mut self.partial, rest);
        self.partial_since = (!self.partial.is_empty()).then_some(self.partial_last);
        if held.is_empty() {
            return Ok(());
        }
        let at = self.partial_last;
        self.write_line(&held, at, false)
    }

    /// Write one line, `ended` saying whether it arrived with its newline.
    ///
    /// Every format carries the optional stamp at the start of the line; a
    /// flushed partial line and its continuation share one stamp, so
    /// `stamp_written` says whether the line already has one.
    fn write_line(&mut self, line: &[u8], at: Instant, ended: bool) -> io::Result<()> {
        let stamp = if self.timestamps && !self.stamp_written {
            let raw = (self.stamp)(at);
            if self.format == SessionLogFormat::Html {
                escape_html(&raw)
            } else {
                raw
            }
        } else {
            String::new()
        };
        // A complete line ends the open one; a flushed partial keeps it open.
        self.stamp_written = !ended;
        match self.format {
            SessionLogFormat::Raw => {
                let text = scrub_credentials(&String::from_utf8_lossy(line)).text;
                write!(self.output, "{stamp}{text}")?;
                if ended {
                    self.output.write_all(b"\n")?;
                }
                Ok(())
            }
            SessionLogFormat::Plain => {
                let text = self.collected(line);
                let scrubbed = scrub_credentials(&text);
                write!(self.output, "{stamp}{}", scrubbed.text)?;
                if ended {
                    self.output.write_all(b"\n")?;
                }
                Ok(())
            }
            SessionLogFormat::Html => {
                let chunks = self.collected_chunks(line);
                let plain: String = chunks
                    .iter()
                    .map(|(_, text)| text.as_str())
                    .collect::<String>();
                let scrubbed = scrub_credentials(&plain);
                // A redacted line is written without its colours: the
                // replacement text has no span boundaries of its own, and a
                // line whose styles cannot be mapped back is safer plain.
                let body = if scrubbed.redactions > 0 {
                    escape_html(&scrubbed.text)
                } else {
                    render_chunks(&chunks)
                };
                write!(self.output, "{stamp}{body}")?;
                if ended {
                    self.output.write_all(b"\n")?;
                }
                Ok(())
            }
        }
    }

    /// The line's printable text, escape sequences removed with the VT parser.
    fn collected(&mut self, line: &[u8]) -> String {
        self.collected_chunks(line)
            .iter()
            .map(|(_, text)| text.as_str())
            .collect()
    }

    /// The line's printable text as styled chunks, one per style run.
    fn collected_chunks(&mut self, line: &[u8]) -> Vec<(Style, String)> {
        let mut chunks = Vec::new();
        if let Some(parser) = &mut self.parser {
            let mut collector = LineCollector {
                chunks: &mut chunks,
                style: Style::default(),
                current: String::new(),
                theme: &self.theme,
                held_space: false,
            };
            parser.advance(&mut collector, line);
            collector.restore_held_space();
            collector.flush();
        }
        chunks
    }
}

/// The text attributes an HTML log carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Independent SGR attributes, one flag each.
struct Style {
    /// The foreground colour, or the theme's default.
    foreground: Option<Rgb>,
    /// The background colour, or the theme's default.
    background: Option<Rgb>,
    /// Bold text.
    bold: bool,
    /// Italic text.
    italic: bool,
    /// Underlined text.
    underline: bool,
    /// Struck-through text.
    strike: bool,
    /// Swapped foreground and background.
    inverse: bool,
}

/// Collects one log line's printable text and the styles around it. The VT
/// parser drives it; control functions inside a line (carriage returns,
/// cursor moves, erases) change nothing that is written, and the line's own
/// newline was removed before the line arrived.
struct LineCollector<'a> {
    /// The styled chunks in arrival order.
    chunks: &'a mut Vec<(Style, String)>,
    /// The style open now.
    style: Style,
    /// The text under the open style.
    current: String,
    /// The session's theme, which resolves the palette colours.
    theme: &'a TerminalTheme,
    /// A space taken off the end of the text by a carriage return. A shell
    /// that wraps a long line writes the last character, a space and a carriage
    /// return to push the cursor onto the next row; the space is no text. It
    /// is put back when nothing follows on the line.
    held_space: bool,
}

impl LineCollector<'_> {
    /// Take the space that ends the text so far off it, when there is one.
    fn take_trailing_space(&mut self) -> bool {
        if self.current.is_empty()
            && let Some((_, last)) = self.chunks.last_mut()
            && last.ends_with(' ')
        {
            last.pop();
            return true;
        }
        if self.current.ends_with(' ') {
            self.current.pop();
            return true;
        }
        false
    }

    /// Put back a held space that nothing followed.
    fn restore_held_space(&mut self) {
        if std::mem::take(&mut self.held_space) {
            self.current.push(' ');
        }
    }

    /// Close the style open now, if it holds text.
    fn flush(&mut self) {
        if !self.current.is_empty() {
            self.chunks
                .push((self.style, std::mem::take(&mut self.current)));
        }
    }

    /// The theme's colour an SGR colour names.
    fn resolve(&self, color: Color) -> Option<Rgb> {
        match color {
            Color::Named(named) => match named {
                NamedColor::Black => Some(self.theme.palette[0]),
                NamedColor::Red => Some(self.theme.palette[1]),
                NamedColor::Green => Some(self.theme.palette[2]),
                NamedColor::Yellow => Some(self.theme.palette[3]),
                NamedColor::Blue => Some(self.theme.palette[4]),
                NamedColor::Magenta => Some(self.theme.palette[5]),
                NamedColor::Cyan => Some(self.theme.palette[6]),
                NamedColor::White => Some(self.theme.palette[7]),
                NamedColor::BrightBlack => Some(self.theme.palette[8]),
                NamedColor::BrightRed => Some(self.theme.palette[9]),
                NamedColor::BrightGreen => Some(self.theme.palette[10]),
                NamedColor::BrightYellow => Some(self.theme.palette[11]),
                NamedColor::BrightBlue => Some(self.theme.palette[12]),
                NamedColor::BrightMagenta => Some(self.theme.palette[13]),
                NamedColor::BrightCyan => Some(self.theme.palette[14]),
                NamedColor::BrightWhite => Some(self.theme.palette[15]),
                // Everything else — the default foreground and background, and
                // anything vte may add later — keeps the document's own colour.
                _ => None,
            },
            Color::Spec(rgb) => Some(rgb),
            Color::Indexed(index) => Some(palette_256(self.theme, index)),
        }
    }
}

impl Handler for LineCollector<'_> {
    fn input(&mut self, c: char) {
        // A carriage return is a cursor control, not text: the log's lines
        // end at the newline, so a CRLF writes one line ending, and Raw —
        // which does not pass through the parser — keeps its own bytes.
        if c != '\r' {
            self.held_space = false;
            self.current.push(c);
        }
    }

    fn carriage_return(&mut self) {
        if self.take_trailing_space() {
            self.held_space = true;
        }
    }

    fn terminal_attribute(&mut self, attr: Attr) {
        // Every change closes the run it ends, so each chunk carries one style.
        self.flush();
        match attr {
            Attr::Reset => self.style = Style::default(),
            Attr::Bold => self.style.bold = true,
            Attr::CancelBold | Attr::CancelBoldDim => self.style.bold = false,
            Attr::Italic => self.style.italic = true,
            Attr::CancelItalic => self.style.italic = false,
            Attr::Underline
            | Attr::DoubleUnderline
            | Attr::DottedUnderline
            | Attr::DashedUnderline
            | Attr::Undercurl => self.style.underline = true,
            Attr::CancelUnderline => self.style.underline = false,
            Attr::Strike => self.style.strike = true,
            Attr::CancelStrike => self.style.strike = false,
            Attr::Reverse => self.style.inverse = true,
            Attr::CancelReverse => self.style.inverse = false,
            Attr::Foreground(color) => self.style.foreground = self.resolve(color),
            Attr::Background(color) => self.style.background = self.resolve(color),
            // Dim, blink, hidden and the underline colour carry nothing a log
            // needs; the document reads the same without them.
            Attr::Dim
            | Attr::BlinkSlow
            | Attr::BlinkFast
            | Attr::CancelBlink
            | Attr::Hidden
            | Attr::CancelHidden
            | Attr::UnderlineColor(_) => {}
        }
    }
}

/// The theme's colour at an xterm-256 index.
fn palette_256(theme: &TerminalTheme, index: u8) -> Rgb {
    match index {
        0..=15 => theme.palette[usize::from(index)],
        16..=231 => {
            const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let index = usize::from(index) - 16;
            Rgb {
                r: STEPS[index / 36],
                g: STEPS[(index % 36) / 6],
                b: STEPS[index % 6],
            }
        }
        _ => {
            let level = 8 + 10 * usize::from(index.saturating_sub(232));
            let level = u8::try_from(level).unwrap_or(u8::MAX);
            Rgb {
                r: level,
                g: level,
                b: level,
            }
        }
    }
}

/// The HTML document's head, in the session theme's colours.
fn html_head(title: &str, theme: &TerminalTheme) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<title>{}</title>\n<style>\nbody {{ background: {}; color: {}; }}\n\
pre {{ font-family: ui-monospace, Menlo, Consolas, monospace; font-size: 13px; \
line-height: 1.4; margin: 0; padding: 12px; white-space: pre-wrap; }}\n\
</style>\n</head>\n<body>\n<pre>\n",
        escape_html(title),
        hex6(theme.background),
        hex6(theme.foreground),
    )
}

/// `#rrggbb` for a theme colour.
fn hex6(color: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// The chunks as HTML: escaped text, one `<span>` per styled run.
fn render_chunks(chunks: &[(Style, String)]) -> String {
    let mut out = String::new();
    for (style, text) in chunks {
        if text.is_empty() {
            continue;
        }
        let attributes = style_attributes(*style);
        if attributes.is_empty() {
            out.push_str(&escape_html(text));
        } else {
            out.push_str("<span style=\"");
            out.push_str(&attributes);
            out.push_str("\">");
            out.push_str(&escape_html(text));
            out.push_str("</span>");
        }
    }
    out
}

/// The CSS for a style's difference from the theme's defaults.
fn style_attributes(style: Style) -> String {
    let mut parts: Vec<String> = Vec::new();
    let (mut foreground, mut background) = (style.foreground, style.background);
    if style.inverse {
        std::mem::swap(&mut foreground, &mut background);
    }
    if let Some(color) = foreground {
        parts.push(format!("color:{}", hex6(color)));
    }
    if let Some(color) = background {
        parts.push(format!("background-color:{}", hex6(color)));
    }
    let mut decoration: Vec<&'static str> = Vec::new();
    if style.underline {
        decoration.push("underline");
    }
    if style.strike {
        decoration.push("line-through");
    }
    if !decoration.is_empty() {
        parts.push(format!("text-decoration:{}", decoration.join(" ")));
    }
    if style.bold {
        parts.push("font-weight:bold".to_owned());
    }
    if style.italic {
        parts.push("font-style:italic".to_owned());
    }
    parts.join("; ")
}

/// Escape the HTML document's special characters.
fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The local wall clock a `SystemTime` reads as, via the machine's zone.
fn local(moment: SystemTime) -> time::OffsetDateTime {
    let epoch = moment.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = i64::try_from(epoch.as_secs()).unwrap_or(i64::MAX);
    let utc = time::OffsetDateTime::from_unix_timestamp(seconds)
        .map_or(time::OffsetDateTime::UNIX_EPOCH, |at| {
            at + time::Duration::nanoseconds(i64::from(epoch.subsec_nanos()))
        });
    let offset = time::UtcOffset::local_offset_at(utc).unwrap_or(time::UtcOffset::UTC);
    utc.to_offset(offset)
}

/// `[YYYY-MM-DD HH:MM:SS.mmm]` for `moment`, in the machine's local time.
fn format_local(moment: SystemTime) -> String {
    let at = local(moment);
    format!(
        "[{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}] ",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        at.nanosecond() / 1_000_000,
    )
}

/// `YYYYmmdd-HHMMSS` for `moment`, in the machine's local time; the file
/// names carry it.
fn file_stamp(moment: SystemTime) -> String {
    let at = local(moment);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
    )
}

/// The stem a file name may carry: letters, digits, `.`, `_` and `-`;
/// everything else becomes `_`, and an empty stem becomes `session`.
fn sanitise(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(['.', '_']).to_owned();
    if cleaned.is_empty() {
        "session".to_owned()
    } else {
        cleaned.chars().take(80).collect()
    }
}

/// What a session hands its log's writer.
enum LogCommand {
    Output(Vec<u8>, Instant),
}

/// One running log: the writer's queue and the file it finishes.
struct ActiveLogger {
    /// The file's row, whose size is final once the writer ends.
    log: SessionLog,
    commands: mpsc::Sender<LogCommand>,
    /// The finished file, once the writer has ended.
    done: oneshot::Receiver<Option<SessionLog>>,
}

/// One open session's log slot.
struct Slot {
    /// The saved session the live session was opened from, if any.
    saved_session: Option<String>,
    logger: Mutex<Option<ActiveLogger>>,
}

impl Slot {
    fn logger(&self) -> std::sync::MutexGuard<'_, Option<ActiveLogger>> {
        self.logger.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The open sessions of one backend, by live-session id, for starting and
/// stopping their logs.
#[derive(Default)]
pub(crate) struct SessionLogHub {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
}

impl SessionLogHub {
    /// Register an opening session. The returned link stops any log of it
    /// when the session task drops it.
    pub(crate) fn register(
        self: &Arc<Self>,
        session: &SessionId,
        saved_session: Option<String>,
    ) -> SessionLogLink {
        let slot = Arc::new(Slot {
            saved_session,
            logger: Mutex::new(None),
        });
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session.as_str().to_owned(), Arc::clone(&slot));
        SessionLogLink {
            hub: Arc::clone(self),
            session: session.as_str().to_owned(),
            slot,
        }
    }

    fn slot(&self, session: &str) -> Option<Arc<Slot>> {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(session)
            .cloned()
    }

    /// Whether the log file `name` is being written now.
    fn is_writing(&self, name: &str) -> bool {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|slot| {
                slot.logger()
                    .as_ref()
                    .is_some_and(|logger| logger.log.name == name)
            })
    }
}

/// A session's link to its log. The session task feeds it; dropping it with
/// the task ends a running log.
pub(crate) struct SessionLogLink {
    hub: Arc<SessionLogHub>,
    session: String,
    slot: Arc<Slot>,
}

impl SessionLogLink {
    /// Device output that just arrived.
    pub(crate) fn output(&self, bytes: &[u8]) {
        if let Some(logger) = self.slot.logger().as_ref() {
            // A writer that failed has gone; its file is already finished.
            let _ = logger
                .commands
                .send(LogCommand::Output(bytes.to_vec(), Instant::now()));
        }
    }
}

impl Drop for SessionLogLink {
    fn drop(&mut self) {
        self.hub
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.session);
        // Dropping the queue ends the writer, which finishes the file.
        drop(self.slot.logger().take());
    }
}

/// The writer: output in, then the final flush once the queue closes.
fn write_log(
    file: File,
    config: &LogConfig,
    commands: &mpsc::Receiver<LogCommand>,
) -> io::Result<()> {
    let mut writer = LogWriter::new(BufWriter::new(file), config)?;
    loop {
        match commands.recv_timeout(TICK) {
            Ok(LogCommand::Output(bytes, at)) => writer.output(&bytes, at)?,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        writer.tick(Instant::now())?;
    }
    writer.finish()?;
    writer
        .into_inner()
        .into_inner()
        .map_err(io::IntoInnerError::into_error)?
        .sync_all()
}

/// The local session logs: the writers each session feeds and the files on
/// disk. There is no catalogue; the folder is the list.
pub(crate) struct LocalSessionLogs {
    db: Db,
    hub: Arc<SessionLogHub>,
    directory: PathBuf,
}

impl LocalSessionLogs {
    /// Logs over `db`, writing under `directory` by default, for the sessions
    /// in `hub`.
    pub(crate) fn new(db: Db, hub: Arc<SessionLogHub>, directory: PathBuf) -> Self {
        Self { db, hub, directory }
    }

    /// The directory a request names, or the backend's default.
    fn resolve(&self, directory: Option<&str>) -> PathBuf {
        directory
            .map(str::trim)
            .filter(|dir| !dir.is_empty())
            .map_or_else(|| self.directory.clone(), PathBuf::from)
    }

    /// The session's terminal theme, for the HTML format: the saved
    /// session's theme when it has one, the default theme otherwise.
    async fn theme_for(&self, saved_session: Option<&str>) -> TerminalTheme {
        let Some(id) = saved_session else {
            return TerminalTheme::default();
        };
        let id = id.to_owned();
        let theme_id = self
            .db
            .run("reading the session's theme", move |store| {
                store.saved_sessions().get(&id)
            })
            .await
            .ok()
            .flatten()
            .and_then(|session| session.terminal_theme_id);
        theme_id
            .as_deref()
            .and_then(TerminalTheme::builtin)
            .unwrap_or_default()
    }
}

/// Create the directory and a uniquely named file for a new log: the stem,
/// the local stamp and the format's extension, with `-2`, `-3` and so on when
/// the name is taken. An existing name is never overwritten.
fn create_log_file(
    directory: &Path,
    stem: &str,
    format: SessionLogFormat,
) -> io::Result<(PathBuf, File)> {
    std::fs::create_dir_all(directory)?;
    let base = format!("{}-{}", sanitise(stem), file_stamp(SystemTime::now()));
    for attempt in 0.. {
        let name = if attempt == 0 {
            format!("{}.{}", base, format.extension())
        } else {
            // The second and later files carry their count, starting at 2:
            // a "-1" would read as part of the timestamp.
            format!("{}-{}.{}", base, attempt + 1, format.extension())
        };
        let path = directory.join(&name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::StorageFull,
        "no free log file name",
    ))
}

/// The file's name from its path.
fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// A plain file name: no separators, not `.`, not `..`.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

#[async_trait]
impl SessionLogStore for LocalSessionLogs {
    async fn files(&self, directory: Option<&str>) -> Result<Vec<LogFile>, BackendError> {
        let directory = self.resolve(directory);
        tokio::task::spawn_blocking(move || {
            let entries = match std::fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(error) => {
                    warn!(error = %error, "the logs directory could not be read");
                    return Err(failed("reading the logs directory"));
                }
            };
            let mut files = Vec::new();
            for entry in entries.flatten() {
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|moment| {
                        moment
                            .duration_since(UNIX_EPOCH)
                            .ok()
                            .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
                    })
                    .unwrap_or_default();
                let path = entry.path();
                files.push(LogFile {
                    name: file_name(&path),
                    path: path.to_string_lossy().into_owned(),
                    size_bytes: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
                    modified_at: modified,
                });
            }
            files.sort_by(|a, b| {
                b.modified_at
                    .cmp(&a.modified_at)
                    .then_with(|| a.name.cmp(&b.name))
            });
            Ok(files)
        })
        .await
        .map_err(|_| failed("reading the logs directory"))?
    }

    async fn start(
        &self,
        session: &SessionId,
        request: LogRequest,
    ) -> Result<SessionLog, BackendError> {
        let slot = self
            .hub
            .slot(session.as_str())
            .ok_or_else(|| not_found("The session"))?;
        let theme = self.theme_for(slot.saved_session.as_deref()).await;
        let directory = self.resolve(request.directory.as_deref());
        let (path, file) = match create_log_file(&directory, &request.name, request.format) {
            Ok(created) => created,
            Err(error) => {
                warn!(error = %error, "the log file could not be created");
                return Err(failed("creating the log file"));
            }
        };
        let (commands, queue) = mpsc::channel();
        let (finished, done) = oneshot::channel();
        let log = SessionLog {
            name: file_name(&path),
            path: path.to_string_lossy().into_owned(),
            format: request.format,
            timestamps: request.timestamps,
            started_at: now_seconds(),
            size_bytes: 0,
        };
        // Claim the slot, so two starts cannot both log the session. Output
        // arriving while the writer starts waits in the queue.
        {
            let mut logger = slot.logger();
            if logger.is_some() {
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Err(BackendError::Unavailable {
                    service: "A second log of this session".to_owned(),
                });
            }
            *logger = Some(ActiveLogger {
                log: log.clone(),
                commands,
                done,
            });
        }
        let config =
            LogConfig::new(file_name(&path), request.format, request.timestamps).with_theme(theme);
        let row_base = log.clone();
        tokio::spawn(async move {
            let written = tokio::task::spawn_blocking(move || {
                let outcome = write_log(file, &config, &queue);
                let size = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
                (outcome, size)
            })
            .await;
            let row = match written {
                Ok((Ok(()), size)) => Some(SessionLog {
                    size_bytes: i64::try_from(size).unwrap_or(i64::MAX),
                    ..row_base
                }),
                Ok((Err(error), _)) => {
                    warn!(error = %error, "a session log stopped writing");
                    None
                }
                Err(_) => None,
            };
            // Nobody waits when the session closed rather than being stopped.
            let _ = finished.send(row);
        });
        Ok(log)
    }

    async fn stop(&self, session: &SessionId) -> Result<Option<SessionLog>, BackendError> {
        let Some(logger) = self
            .hub
            .slot(session.as_str())
            .and_then(|slot| slot.logger().take())
        else {
            return Ok(None);
        };
        drop(logger.commands);
        let ActiveLogger { log, done, .. } = logger;
        if let Ok(Some(stopped)) = done.await {
            return Ok(Some(stopped));
        }
        // The writer ended without reporting; the file is still there.
        let size = std::fs::metadata(&log.path).map_or(0, |metadata| metadata.len());
        Ok(Some(SessionLog {
            size_bytes: i64::try_from(size).unwrap_or(i64::MAX),
            ..log
        }))
    }

    async fn delete(&self, directory: Option<&str>, name: &str) -> Result<(), BackendError> {
        if !plain_name(name) {
            return Err(BackendError::InvalidInput {
                field: "the log file's name".to_owned(),
            });
        }
        if self.hub.is_writing(name) {
            return Err(BackendError::InUse {
                resource: format!("Log {name}"),
                users: vec!["a session that is still writing it".to_owned()],
            });
        }
        let path = self.resolve(directory).join(name);
        tokio::task::spawn_blocking(move || std::fs::remove_file(path))
            .await
            .map_err(|_| failed("deleting the log"))?
            .map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    not_found(&format!("Log {name}"))
                } else {
                    warn!(error = %error, "a log file could not be removed");
                    failed("deleting the log")
                }
            })?;
        Ok(())
    }

    async fn export(
        &self,
        directory: Option<&str>,
        name: &str,
        destination: &Path,
    ) -> Result<(), BackendError> {
        if !plain_name(name) {
            return Err(BackendError::InvalidInput {
                field: "the log file's name".to_owned(),
            });
        }
        let from = self.resolve(directory).join(name);
        let to = destination.to_path_buf();
        tokio::task::spawn_blocking(move || std::fs::copy(from, to))
            .await
            .map_err(|_| failed("exporting the log"))?
            .map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    not_found(&format!("Log {name}"))
                } else {
                    warn!(error = %error, "a log could not be exported");
                    failed("exporting the log")
                }
            })?;
        Ok(())
    }
}

fn not_found(resource: &str) -> BackendError {
    BackendError::NotFound {
        resource: resource.to_owned(),
    }
}

fn failed(operation: &str) -> BackendError {
    BackendError::Unavailable {
        service: operation.to_owned(),
    }
}

/// Seconds since the Unix epoch, now.
fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use nsn_core::NewSavedSession;
    use nsn_store::Store;

    use super::*;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    /// A writer over a `Vec<u8>` with fixed stamps, for the golden tests.
    fn golden_writer(format: SessionLogFormat, title: &str) -> (LogWriter<Vec<u8>>, Instant) {
        let start = Instant::now();
        let mut writer =
            LogWriter::new(Vec::new(), &LogConfig::new(title.to_owned(), format, true))
                .expect("writer");
        let stamp_start = start;
        writer.set_stamp(Box::new(move |at| {
            format!(
                "[T+{}ms] ",
                at.saturating_duration_since(stamp_start).as_millis()
            )
        }));
        (writer, start)
    }

    /// The same output every golden test feeds: a command, a secret, a
    /// community string, a styled line, and a held partial line that is
    /// flushed and then continued.
    fn golden_feed(writer: &mut LogWriter<Vec<u8>>, start: Instant) {
        writer
            .output(b"core-rtr-01#show running-config\r\n", after(start, 250))
            .unwrap();
        writer
            .output(
                b"enable secret 5 $1$mERr$hx5rV7rPNoS4wqbXKX7m0\r\nsnmp-server community",
                after(start, 1_000),
            )
            .unwrap();
        writer
            .output(
                b" n3tw0rk-RO RO\r\nend\r\ncore-rtr-01#\r\n",
                after(start, 1_500),
            )
            .unwrap();
        writer
            .output(b"\x1b[1;32mOK\x1b[0m\x1b[K\r\n", after(start, 2_000))
            .unwrap();
        writer.output(b"held prompt", after(start, 2_500)).unwrap();
        writer.tick(after(start, 4_600)).unwrap();
        writer.output(b"#", after(start, 4_700)).unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn a_space_that_forces_a_wrap_is_not_part_of_the_word() {
        let (mut writer, start) = golden_writer(SessionLogFormat::Plain, "wrap");
        // A shell wrapping a long line: the last column's character, then a
        // space and a carriage return, then the rest of the word.
        writer
            .output(b"interface GigabitE \rthernet0/1\r\n", after(start, 10))
            .unwrap();
        // A space before a carriage return that ends the line is kept.
        writer.output(b"trailing \r\n", after(start, 20)).unwrap();
        writer.finish().unwrap();
        let written = String::from_utf8(writer.into_inner()).expect("UTF-8");
        assert!(
            written.contains("interface GigabitEthernet0/1\n"),
            "{written:?}"
        );
        assert!(written.contains("trailing \n"), "{written:?}");
    }

    #[test]
    fn the_plain_format_writes_the_golden_file() {
        let (mut writer, start) = golden_writer(SessionLogFormat::Plain, "golden");
        golden_feed(&mut writer, start);
        let written = String::from_utf8(writer.into_inner()).expect("UTF-8");
        assert_eq!(
            written,
            include_str!("../tests/data/golden-plain.log"),
            "the golden file"
        );
    }

    #[test]
    fn the_raw_format_writes_the_golden_file() {
        let (mut writer, start) = golden_writer(SessionLogFormat::Raw, "golden");
        golden_feed(&mut writer, start);
        let written = String::from_utf8(writer.into_inner()).expect("UTF-8");
        assert_eq!(
            written,
            include_str!("../tests/data/golden-raw.ansi.log"),
            "the golden file"
        );
    }

    #[test]
    fn the_html_format_writes_the_golden_file() {
        let (mut writer, start) = golden_writer(SessionLogFormat::Html, "golden.html");
        golden_feed(&mut writer, start);
        let written = String::from_utf8(writer.into_inner()).expect("UTF-8");
        assert_eq!(
            written,
            include_str!("../tests/data/golden-html.html"),
            "the golden file"
        );
    }

    #[tokio::test]
    async fn start_stop_files_export_and_delete_round_trip() {
        let rig = Rig::new();
        let session = SessionId::from("s-1");
        let link = rig.hub.register(&session, None);
        let started = rig
            .logs
            .start(
                &session,
                LogRequest {
                    name: "core-rtr".to_owned(),
                    format: SessionLogFormat::Plain,
                    timestamps: false,
                    directory: None,
                },
            )
            .await
            .expect("start");
        assert!(Path::new(&started.path).starts_with(&rig.directory));
        assert_eq!(started.format, SessionLogFormat::Plain);
        assert!(!started.timestamps);
        assert_eq!(started.size_bytes, 0);

        link.output(b"core-rtr-01#\r\n");
        let stopped = rig
            .logs
            .stop(&session)
            .await
            .expect("stop")
            .expect("the log");
        let written = std::fs::read_to_string(&stopped.path).expect("file");
        assert_eq!(written, "core-rtr-01#\n");
        assert_eq!(
            stopped.size_bytes,
            i64::try_from(written.len()).unwrap(),
            "the size is final"
        );

        let files = rig.logs.files(None).await.expect("files");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, stopped.name);

        // The export goes beside the logs directory: a copy inside it would
        // itself be listed as a log file.
        let export = rig.directory.with_file_name("exported.log");
        rig.logs
            .export(None, &stopped.name, &export)
            .await
            .expect("export");
        assert_eq!(std::fs::read_to_string(&export).expect("copy"), written);
        let _ = std::fs::remove_file(&export);

        rig.logs.delete(None, &stopped.name).await.expect("delete");
        let remaining = rig.logs.files(None).await.expect("files");
        assert!(
            remaining.is_empty(),
            "the directory still lists {remaining:?}"
        );
    }

    #[tokio::test]
    async fn delete_is_refused_while_a_session_is_writing() {
        let rig = Rig::new();
        let session = SessionId::from("s-2");
        let _link = rig.hub.register(&session, None);
        let started = rig
            .logs
            .start(
                &session,
                LogRequest {
                    name: "busy".to_owned(),
                    format: SessionLogFormat::Plain,
                    timestamps: false,
                    directory: None,
                },
            )
            .await
            .expect("start");
        let busy = rig
            .logs
            .delete(None, &started.name)
            .await
            .expect_err("still writing");
        assert!(matches!(busy, BackendError::InUse { .. }));
        rig.logs.stop(&session).await.expect("stop");
        rig.logs
            .delete(None, &started.name)
            .await
            .expect("delete after stop");
    }

    #[tokio::test]
    async fn a_second_log_of_a_session_is_refused_and_leaves_no_file() {
        let rig = Rig::new();
        let session = SessionId::from("s-3");
        let _link = rig.hub.register(&session, None);
        let request = || LogRequest {
            name: "once".to_owned(),
            format: SessionLogFormat::Plain,
            timestamps: false,
            directory: None,
        };
        rig.logs.start(&session, request()).await.expect("first");
        let second = rig
            .logs
            .start(&session, request())
            .await
            .expect_err("second");
        assert!(matches!(second, BackendError::Unavailable { .. }));
        assert_eq!(
            rig.logs.files(None).await.expect("files").len(),
            1,
            "the refused start left no file"
        );
    }

    #[tokio::test]
    async fn starts_are_refused_for_sessions_the_hub_does_not_know() {
        let rig = Rig::new();
        let missing = rig
            .logs
            .start(
                &SessionId::from("s-nowhere"),
                LogRequest {
                    name: "x".to_owned(),
                    format: SessionLogFormat::Plain,
                    timestamps: false,
                    directory: None,
                },
            )
            .await
            .expect_err("no such session");
        assert!(matches!(missing, BackendError::NotFound { .. }));
    }

    #[tokio::test]
    async fn a_log_stops_when_the_session_link_drops() {
        let rig = Rig::new();
        let session = SessionId::from("s-4");
        let link = rig.hub.register(&session, None);
        let started = rig
            .logs
            .start(
                &session,
                LogRequest {
                    name: "dropping".to_owned(),
                    format: SessionLogFormat::Plain,
                    timestamps: false,
                    directory: None,
                },
            )
            .await
            .expect("start");
        link.output(b"last words\r\n");
        drop(link);
        // The writer finishes on its own thread; wait for the file to settle.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let size = std::fs::metadata(&started.path).map_or(0, |m| m.len());
            if size > 0 || Instant::now() > deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let written = std::fs::read_to_string(&started.path).expect("file");
        assert_eq!(written, "last words\n", "held output is written");
        assert!(rig.hub.slot("s-4").is_none(), "the session left the hub");
        assert!(
            rig.logs.stop(&session).await.expect("stop").is_none(),
            "there is no log to stop"
        );
    }

    #[tokio::test]
    async fn the_html_log_uses_the_saved_sessions_theme() {
        let rig = Rig::new();
        // The saved session's theme id is a foreign key, so the theme row
        // goes in first.
        rig.logs
            .db
            .run("seeding", |store| {
                store
                    .terminal_themes()
                    .create(&nsn_store::NewTerminalTheme {
                        id: "netstacks-light".to_owned(),
                        name: "NetStacks Light".to_owned(),
                        definition: "{}".to_owned(),
                        is_builtin: true,
                        created_at: 1,
                        updated_at: 1,
                    })
                    .and_then(|()| store.saved_sessions().create(&saved_session("saved-1")))
            })
            .await
            .expect("a saved session");
        let session = SessionId::from("s-5");
        let _link = rig.hub.register(&session, Some("saved-1".to_owned()));
        let started = rig
            .logs
            .start(
                &session,
                LogRequest {
                    name: "themed".to_owned(),
                    format: SessionLogFormat::Html,
                    timestamps: false,
                    directory: None,
                },
            )
            .await
            .expect("start");
        rig.logs.stop(&session).await.expect("stop");
        let written = std::fs::read_to_string(&started.path).expect("file");
        assert!(
            written.contains("background: #d5dce4"),
            "the saved theme's background"
        );
        assert!(
            written.contains("color: #22272e"),
            "the saved theme's foreground"
        );
    }

    #[tokio::test]
    async fn a_missing_directory_lists_no_files() {
        let rig = Rig::new();
        let files = rig
            .logs
            .files(Some("/definitely/not/a/log/directory"))
            .await
            .expect("files");
        assert!(
            files.is_empty(),
            "a missing directory lists nothing, found {files:?}"
        );
    }

    #[tokio::test]
    async fn path_traversal_and_separators_are_refused() {
        let rig = Rig::new();
        for name in ["../escape.log", "a/b.log", "", "..", "."] {
            let error = rig.logs.delete(None, name).await.expect_err("refused");
            assert!(matches!(error, BackendError::InvalidInput { .. }), "{name}");
        }
    }

    #[test]
    fn names_are_sanitised_and_unique_within_a_directory() {
        let directory = std::env::temp_dir().join(format!(
            "nsn-log-names-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let (first, _) =
            create_log_file(&directory, "core rtr/01", SessionLogFormat::Plain).expect("first");
        let (second, _) =
            create_log_file(&directory, "core rtr/01", SessionLogFormat::Plain).expect("second");
        let first_name = first.file_name().unwrap().to_string_lossy().into_owned();
        let second_name = second.file_name().unwrap().to_string_lossy().into_owned();
        let first_ext = std::path::Path::new(&first_name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("log"));
        assert!(
            first_name.starts_with("core_rtr_01-") && first_ext,
            "{first_name}"
        );
        assert!(
            second_name.starts_with("core_rtr_01-") && second_name.contains("-2."),
            "{second_name}"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn an_empty_or_dot_only_stem_falls_back_to_session() {
        assert_eq!(sanitise(""), "session");
        assert_eq!(sanitise("..."), "session");
        assert_eq!(sanitise("  "), "session");
        assert_eq!(sanitise("a/b"), "a_b");
    }

    #[test]
    fn a_partial_line_waits_then_flushes_with_one_stamp() {
        let start = Instant::now();
        let mut writer = LogWriter::new(
            Vec::new(),
            &LogConfig::new("t".to_owned(), SessionLogFormat::Plain, true),
        )
        .unwrap();
        let stamp_start = start;
        writer.set_stamp(Box::new(move |at| {
            format!(
                "[T+{}ms] ",
                at.saturating_duration_since(stamp_start).as_millis()
            )
        }));
        writer.output(b"held prompt", after(start, 2_500)).unwrap();
        // Not yet two seconds: the line is still held.
        writer.tick(after(start, 3_000)).unwrap();
        assert_eq!(writer.buffered(), b"held prompt");
        // Two seconds after the last byte: the partial line is written, and
        // its continuation shares the one stamp.
        writer.tick(after(start, 4_600)).unwrap();
        writer.output(b"#", after(start, 4_700)).unwrap();
        writer.finish().unwrap();
        assert_eq!(
            String::from_utf8(writer.into_inner()).unwrap(),
            "[T+2500ms] held prompt#"
        );
    }

    #[test]
    fn an_incomplete_utf8_tail_waits_for_its_rest() {
        let start = Instant::now();
        let mut writer = LogWriter::new(
            Vec::new(),
            &LogConfig::new("t".to_owned(), SessionLogFormat::Raw, false),
        )
        .unwrap();
        writer.output(b"caf\xc3", after(start, 0)).unwrap();
        writer.tick(after(start, 5_000)).unwrap();
        // The complete bytes are written; the incomplete two-byte sequence
        // is held, not written as U+FFFD.
        assert_eq!(writer.buffered(), b"\xc3");
        writer.output(b"\xa9\r\n", after(start, 5_100)).unwrap();
        writer.finish().unwrap();
        assert_eq!(
            String::from_utf8(writer.into_inner()).unwrap(),
            "caf\u{e9}\r\n",
            "the character is whole"
        );
    }

    #[test]
    fn html_escapes_the_documents_special_characters() {
        let start = Instant::now();
        let mut writer = LogWriter::new(
            Vec::new(),
            &LogConfig::new("t".to_owned(), SessionLogFormat::Html, false),
        )
        .unwrap();
        writer
            .output(b"<script>&\"x\"</script>\r\n", after(start, 0))
            .unwrap();
        writer.finish().unwrap();
        let written = String::from_utf8(writer.into_inner()).unwrap();
        assert!(
            written.contains("&lt;script&gt;&amp;&quot;x&quot;&lt;/script&gt;"),
            "{written}"
        );
        assert!(!written.contains("<script>"), "no live tag");
    }

    /// A saved session with a known built-in theme, for the theme test.
    fn saved_session(id: &str) -> NewSavedSession {
        NewSavedSession {
            id: id.to_owned(),
            name: "core-rtr-01".to_owned(),
            folder_id: None,
            position: 0,
            protocol: nsn_core::SessionProtocol::Ssh,
            host: Some("192.0.2.1".to_owned()),
            port: Some(22),
            credential_profile_id: None,
            credential_override_id: None,
            jump_host_id: None,
            jump_session_id: None,
            jump_direct: false,
            cli_flavour: None,
            sftp_start_path: None,
            terminal_theme_id: Some("netstacks-light".to_owned()),
            font_family: None,
            font_size: None,
            scrollback_lines: None,
            local_echo: false,
            auto_reconnect: false,
            reconnect_delay: None,
            console_host: None,
            console_port: None,
            console_wake_delay_ms: None,
            console_protocol: None,
            console_profile_id: None,
            console_legacy_algorithms: false,
            telnet_auto_login: false,
            serial_device: None,
            serial_baud_rate: None,
            serial_data_bits: None,
            serial_parity: None,
            serial_stop_bits: None,
            serial_flow_control: None,
            legacy_algorithms: false,
            keepalive_seconds: None,
            auto_commands: None,
            osc52_policy: nsn_core::Osc52Policy::Disabled,
            log_to_file: false,
            record: true,
            agent_forwarding: false,
            created_at: 1,
            updated_at: 1,
        }
    }

    /// A logs service over an in-memory store and a fresh folder that is
    /// removed when the rig goes.
    struct Rig {
        logs: LocalSessionLogs,
        hub: Arc<SessionLogHub>,
        directory: PathBuf,
    }

    impl Rig {
        fn new() -> Self {
            let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
            let hub = Arc::new(SessionLogHub::default());
            let directory = std::env::temp_dir().join(format!(
                "nsn-session-logs-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let logs = LocalSessionLogs::new(Db::new(store), Arc::clone(&hub), directory.clone());
            Self {
                logs,
                hub,
                directory,
            }
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
}
