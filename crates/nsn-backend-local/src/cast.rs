//! asciicast v2 writing and reading (`docs/11` M2-T8).
//!
//! A recording is a JSON header line followed by one JSON array per event,
//! `[seconds, code, data]`, where `seconds` is a float from the start.
//! Recordings hold output (`o`) and resize (`r`) events only: typed input is
//! never written (`docs/03` §3). Output passes the credentials-only scrubber one
//! complete line at a time; a partial line is written once it has waited
//! [`PARTIAL_LINE_AFTER`], stamped with the time its last bytes arrived.
//!
//! The writer takes the time of every call from its caller, so the recorder
//! uses the clock and the golden-file tests use fixed instants.

use std::io::{self, Write};
use std::time::{Duration, Instant};

use nsn_ai::scrub_credentials;
use serde::{Deserialize, Serialize};

/// How long a partial line waits for more output before it is written.
pub(crate) const PARTIAL_LINE_AFTER: Duration = Duration::from_secs(2);

/// The header of an asciicast v2 file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Header {
    /// Format version; only 2 is written and read.
    pub(crate) version: u8,
    /// Terminal width in columns.
    pub(crate) width: u16,
    /// Terminal height in rows.
    pub(crate) height: u16,
    /// Unix timestamp at the start of the recording.
    #[serde(default)]
    pub(crate) timestamp: i64,
    /// Display title.
    #[serde(default)]
    pub(crate) title: String,
    /// Environment values; the writer stores `TERM`.
    #[serde(default)]
    pub(crate) env: Env,
}

/// The environment values a v2 header carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Env {
    /// The terminal type the device saw.
    #[serde(rename = "TERM", default)]
    pub(crate) term: String,
}

/// One timed event read from a recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// Output written to the terminal.
    Output {
        /// Milliseconds from the start.
        elapsed_ms: u64,
        /// The text.
        text: String,
    },
    /// The terminal grid changed size.
    Resize {
        /// Milliseconds from the start.
        elapsed_ms: u64,
        /// New width in columns.
        columns: u16,
        /// New height in rows.
        rows: u16,
    },
}

/// Writes v2 events after a header, scrubbing output line by line.
pub(crate) struct CastWriter<W: Write> {
    output: W,
    started: Instant,
    /// Output not yet written: the start of a line without its newline.
    partial: Vec<u8>,
    /// When the oldest byte of `partial` arrived.
    partial_since: Option<Instant>,
    /// When the newest byte of `partial` arrived.
    partial_last: Instant,
    /// The time of the last event written; events never go back in time.
    last_event: Duration,
    columns: u16,
    rows: u16,
}

impl<W: Write> CastWriter<W> {
    /// Write `header` to `output` and return the writer; times count from
    /// `started`.
    pub(crate) fn new(mut output: W, header: &Header, started: Instant) -> io::Result<Self> {
        serde_json::to_writer(&mut output, header)?;
        output.write_all(b"\n")?;
        Ok(Self {
            output,
            started,
            partial: Vec::new(),
            partial_since: None,
            partial_last: started,
            last_event: Duration::ZERO,
            columns: header.width,
            rows: header.height,
        })
    }

    /// Add device output that arrived `at`. Complete lines are written at once;
    /// the rest waits for its newline or for [`Self::tick`].
    pub(crate) fn output(&mut self, bytes: &[u8], at: Instant) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if self.partial_since.is_none() {
            self.partial_since = Some(at);
        }
        self.partial_last = at;
        self.partial.extend_from_slice(bytes);
        if let Some(last_newline) = self.partial.iter().rposition(|byte| *byte == b'\n') {
            let rest = self.partial.split_off(last_newline + 1);
            let lines = std::mem::replace(&mut self.partial, rest);
            let text = lines
                .split_inclusive(|byte| *byte == b'\n')
                .map(|line| scrub_credentials(&String::from_utf8_lossy(line)).text)
                .collect::<String>();
            self.write_event(at, "o", &text)?;
            self.partial_since = (!self.partial.is_empty()).then_some(at);
        }
        Ok(())
    }

    /// Add a resize that happened `at`. Output that arrived before it is
    /// written first, so playback keeps the order.
    pub(crate) fn resize(&mut self, columns: u16, rows: u16, at: Instant) -> io::Result<()> {
        self.flush_partial()?;
        self.columns = columns;
        self.rows = rows;
        self.write_event(at, "r", &format!("{columns}x{rows}"))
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

    /// Write what is held, flush, and report the recording's length (to `at`)
    /// and its final size.
    pub(crate) fn finish(&mut self, at: Instant) -> io::Result<Finished> {
        self.flush_partial()?;
        self.output.flush()?;
        let length = at
            .saturating_duration_since(self.started)
            .max(self.last_event);
        Ok(Finished {
            duration_ms: u64::try_from(length.as_millis()).unwrap_or(u64::MAX),
            columns: self.columns,
            rows: self.rows,
        })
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
        let text = scrub_credentials(&String::from_utf8_lossy(&held)).text;
        self.write_event(self.partial_last, "o", &text)
    }

    fn write_event(&mut self, at: Instant, code: &str, data: &str) -> io::Result<()> {
        let elapsed = at
            .saturating_duration_since(self.started)
            .max(self.last_event);
        self.last_event = elapsed;
        let data = serde_json::to_string(data)?;
        writeln!(
            self.output,
            "[{}.{:06}, \"{code}\", {data}]",
            elapsed.as_secs(),
            elapsed.subsec_micros()
        )
    }
}

/// How many bytes at the end of `bytes` start a UTF-8 character that is not
/// complete yet (0 to 3).
pub(crate) fn incomplete_utf8_tail(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Ok(_) => 0,
        Err(error) if error.error_len().is_none() => bytes.len() - error.valid_up_to(),
        Err(_) => {
            // Invalid bytes elsewhere: look only at the last few bytes.
            let start = bytes.len().saturating_sub(3);
            (start..bytes.len())
                .find(|index| {
                    let tail = &bytes[*index..];
                    matches!(std::str::from_utf8(tail), Err(error)
                        if error.valid_up_to() == 0 && error.error_len().is_none())
                })
                .map_or(0, |index| bytes.len() - index)
        }
    }
}

/// What [`CastWriter::finish`] wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Finished {
    /// The recording's length.
    pub(crate) duration_ms: u64,
    /// Final terminal width.
    pub(crate) columns: u16,
    /// Final terminal height.
    pub(crate) rows: u16,
}

/// A parsed recording: its header and timed events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cast {
    /// The v2 header.
    pub(crate) header: Header,
    /// Output and resize events in file order.
    pub(crate) events: Vec<Event>,
}

/// Parse a v2 recording, as the old player did (`RecordingPlayer.tsx:49-51`):
/// any other version is refused. Input (`i`) and marker (`m`) events change
/// nothing on screen and are skipped.
pub(crate) fn parse(text: &str) -> Result<Cast, String> {
    let mut lines = text.lines();
    let header_line = lines.next().ok_or_else(|| "the file is empty".to_owned())?;
    let version = serde_json::from_str::<serde_json::Value>(header_line)
        .ok()
        .and_then(|header| header.get("version").and_then(serde_json::Value::as_u64))
        .ok_or_else(|| "the file is not an asciicast recording".to_owned())?;
    if version != 2 {
        return Err(format!(
            "the recording is asciicast version {version}; only version 2 plays"
        ));
    }
    let header: Header = serde_json::from_str(header_line)
        .map_err(|_| "the recording's header is not asciicast version 2".to_owned())?;
    let mut events = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let number = index + 2;
        let bad = || format!("line {number} is not an asciicast event");
        let (seconds, code, data): (f64, String, String) =
            serde_json::from_str(line).map_err(|_| bad())?;
        let elapsed_ms = Duration::try_from_secs_f64(seconds)
            .ok()
            .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
            .ok_or_else(bad)?;
        match code.as_str() {
            "o" => events.push(Event::Output {
                elapsed_ms,
                text: data,
            }),
            "r" => {
                let (columns, rows) = data
                    .split_once('x')
                    .and_then(|(columns, rows)| Some((columns.parse().ok()?, rows.parse().ok()?)))
                    .ok_or_else(bad)?;
                events.push(Event::Resize {
                    elapsed_ms,
                    columns,
                    rows,
                });
            }
            "i" | "m" => {}
            _ => return Err(bad()),
        }
    }
    Ok(Cast { header, events })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Header {
        Header {
            version: 2,
            width: 80,
            height: 24,
            timestamp: 1_700_000_000,
            title: "core-rtr-01".to_owned(),
            env: Env {
                term: "xterm-256color".to_owned(),
            },
        }
    }

    fn written(writer: CastWriter<Vec<u8>>) -> String {
        String::from_utf8(writer.into_inner()).expect("UTF-8")
    }

    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    /// A session's output, a held prompt, a resize and the end, at fixed
    /// times, give exactly the golden file.
    #[test]
    fn the_writer_writes_the_golden_file() {
        let start = Instant::now();
        let mut writer = CastWriter::new(Vec::new(), &header(), start).unwrap();
        writer
            .output(b"core-rtr-01#show running-config\r\n", after(start, 250))
            .unwrap();
        writer
            .output(
                b"enable secret 5 $1$mERr$hx5rVt7rPNoS4wqbXKX7m0\r\nsnmp-server community",
                after(start, 1_000),
            )
            .unwrap();
        writer
            .output(
                b" n3tw0rk-RO RO\r\nend\r\ncore-rtr-01#",
                after(start, 1_500),
            )
            .unwrap();
        // The prompt waits; it is written once it has waited 2 s, at the time
        // it arrived.
        writer.tick(after(start, 3_000)).unwrap();
        writer.tick(after(start, 3_600)).unwrap();
        writer.resize(132, 43, after(start, 4_000)).unwrap();
        writer
            .output("caf\u{e9}\r\n".as_bytes(), after(start, 4_200))
            .unwrap();
        let finished = writer.finish(after(start, 5_000)).unwrap();
        assert_eq!(
            finished,
            Finished {
                duration_ms: 5_000,
                columns: 132,
                rows: 43
            }
        );
        assert_eq!(
            written(writer),
            include_str!("../tests/data/golden.cast"),
            "the golden file"
        );
    }

    #[test]
    fn the_golden_file_reads_back() {
        let cast = parse(include_str!("../tests/data/golden.cast")).unwrap();
        assert_eq!(cast.header, header());
        assert_eq!(
            cast.events.first(),
            Some(&Event::Output {
                elapsed_ms: 250,
                text: "core-rtr-01#show running-config\r\n".to_owned()
            })
        );
        assert!(cast.events.contains(&Event::Resize {
            elapsed_ms: 4_000,
            columns: 132,
            rows: 43
        }));
        assert_eq!(cast.events.len(), 6);
    }

    /// A credential split over two reads is still one line to the scrubber.
    #[test]
    fn a_secret_split_across_reads_is_scrubbed() {
        let start = Instant::now();
        let mut writer = CastWriter::new(Vec::new(), &header(), start).unwrap();
        writer.output(b"username admin pass", start).unwrap();
        writer.output(b"word 0 s3cr3t-", after(start, 10)).unwrap();
        writer
            .output(b"value\r\nRouter#", after(start, 20))
            .unwrap();
        writer.finish(after(start, 30)).unwrap();
        let text = written(writer);
        assert!(!text.contains("s3cr3t"), "{text}");
        assert!(text.contains("username admin"), "{text}");
    }

    /// The writer has no input method, and what it writes has no `i` event.
    #[test]
    fn no_input_event_is_written() {
        let start = Instant::now();
        let mut writer = CastWriter::new(Vec::new(), &header(), start).unwrap();
        writer.output(b"Password: ", start).unwrap();
        writer.output(b"\r\nRouter#", after(start, 3_000)).unwrap();
        writer.resize(100, 30, after(start, 3_100)).unwrap();
        writer.finish(after(start, 3_200)).unwrap();
        let text = written(writer);
        for line in text.lines().skip(1) {
            let (_, code, _): (f64, String, String) = serde_json::from_str(line).unwrap();
            assert!(code == "o" || code == "r", "{line}");
        }
    }

    /// A partial line that waited is written without breaking a character.
    #[test]
    fn a_held_line_keeps_a_split_character_whole() {
        let start = Instant::now();
        let mut writer = CastWriter::new(Vec::new(), &header(), start).unwrap();
        let bytes = "caf\u{e9}".as_bytes();
        writer.output(&bytes[..4], start).unwrap();
        writer.tick(after(start, 2_500)).unwrap();
        writer.output(&bytes[4..], after(start, 2_600)).unwrap();
        writer.finish(after(start, 2_700)).unwrap();
        let cast = parse(&written(writer)).unwrap();
        let text = cast
            .events
            .iter()
            .map(|event| match event {
                Event::Output { text, .. } => text.as_str(),
                Event::Resize { .. } => "",
            })
            .collect::<String>();
        assert_eq!(text, "caf\u{e9}");
    }

    #[test]
    fn other_versions_and_bad_events_are_refused_and_input_is_skipped() {
        assert!(
            parse("{\"version\":1,\"width\":80,\"height\":24}\n")
                .unwrap_err()
                .contains("version 1")
        );
        assert!(
            parse("{\"version\":3,\"term\":{\"cols\":80,\"rows\":24}}\n")
                .unwrap_err()
                .contains("version 3")
        );
        assert!(parse("").is_err());
        assert!(parse("not json\n").is_err());
        let head = serde_json::to_string(&header()).unwrap();
        assert!(parse(&format!("{head}\n[0.5, \"x\", \"?\"]\n")).is_err());
        assert!(parse(&format!("{head}\n[-1, \"o\", \"?\"]\n")).is_err());
        let cast = parse(&format!(
            "{head}\n[0.1, \"i\", \"typed\"]\n[0.2, \"m\", \"\"]\n[0.3, \"o\", \"shown\"]\n"
        ))
        .unwrap();
        assert_eq!(
            cast.events,
            vec![Event::Output {
                elapsed_ms: 300,
                text: "shown".to_owned()
            }]
        );
    }
}
