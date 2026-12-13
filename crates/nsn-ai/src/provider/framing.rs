//! Incremental SSE and NDJSON framers. Neither knows what is inside a frame,
//! and neither depends on where the network split the bytes.

use super::error::ProviderError;

/// The most one unfinished line or event may hold.
const MAX_PENDING: usize = 4 * 1024 * 1024;

/// One decoded frame: an SSE event or an NDJSON line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Frame {
    /// The SSE `event:` name, when there was one.
    pub(crate) event: Option<String>,
    /// The `data:` lines joined by a newline, or the NDJSON line.
    pub(crate) data: String,
}

/// Server-sent events (WHATWG HTML §9.2): LF, CRLF and CR line ends, comment
/// lines, `data:` lines joined, and a blank line dispatching the event. An
/// event the stream ends in the middle of is never dispatched.
#[derive(Default)]
pub(crate) struct SseParser {
    line: Vec<u8>,
    last_was_cr: bool,
    started: bool,
    data: Vec<String>,
    has_data: bool,
    event: Option<String>,
    pending_bytes: usize,
}

impl SseParser {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, ProviderError> {
        let mut frames = Vec::new();
        for &byte in bytes {
            match byte {
                b'\n' if self.last_was_cr => self.last_was_cr = false,
                b'\n' | b'\r' => {
                    self.last_was_cr = byte == b'\r';
                    let line = std::mem::take(&mut self.line);
                    self.end_line(&line, &mut frames);
                }
                other => {
                    self.last_was_cr = false;
                    self.line.push(other);
                    self.pending_bytes += 1;
                    if self.pending_bytes > MAX_PENDING {
                        return Err(ProviderError::malformed("an event was too large"));
                    }
                }
            }
        }
        Ok(frames)
    }

    /// Whether the stream stopped inside an event.
    pub(crate) fn has_partial_event(&self) -> bool {
        !self.line.is_empty() || self.has_data
    }

    fn end_line(&mut self, raw: &[u8], frames: &mut Vec<Frame>) {
        let mut line = String::from_utf8_lossy(raw).into_owned();
        if !self.started {
            self.started = true;
            if let Some(rest) = line.strip_prefix('\u{feff}') {
                line = rest.to_owned();
            }
        }
        if line.is_empty() {
            if self.has_data {
                frames.push(Frame {
                    event: self.event.take(),
                    data: self.data.join("\n"),
                });
            }
            self.data.clear();
            self.has_data = false;
            self.event = None;
            self.pending_bytes = 0;
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (name, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match name {
            "data" => {
                self.data.push(value.to_owned());
                self.has_data = true;
            }
            "event" => self.event = Some(value.to_owned()),
            _ => {}
        }
    }
}

/// Newline-delimited JSON: one frame per non-blank line; a final line with no
/// newline is a frame when the stream ends.
#[derive(Default)]
pub(crate) struct NdjsonParser {
    line: Vec<u8>,
}

impl NdjsonParser {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, ProviderError> {
        let mut frames = Vec::new();
        for &byte in bytes {
            if byte == b'\n' {
                let line = std::mem::take(&mut self.line);
                Self::emit(&line, &mut frames);
            } else {
                self.line.push(byte);
                if self.line.len() > MAX_PENDING {
                    return Err(ProviderError::malformed("a line was too large"));
                }
            }
        }
        Ok(frames)
    }

    pub(crate) fn finish(&mut self) -> Vec<Frame> {
        let mut frames = Vec::new();
        let line = std::mem::take(&mut self.line);
        Self::emit(&line, &mut frames);
        frames
    }

    fn emit(raw: &[u8], frames: &mut Vec<Frame>) {
        let text = String::from_utf8_lossy(raw);
        let text = text.trim();
        if !text.is_empty() {
            frames.push(Frame {
                event: None,
                data: text.to_owned(),
            });
        }
    }
}

/// The framer a wire format uses.
pub(crate) enum Framer {
    /// Server-sent events.
    Sse(SseParser),
    /// Newline-delimited JSON.
    Ndjson(NdjsonParser),
}

impl Framer {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, ProviderError> {
        match self {
            Self::Sse(parser) => parser.push(bytes),
            Self::Ndjson(parser) => parser.push(bytes),
        }
    }

    /// Whether the stream stopped inside an SSE event.
    pub(crate) fn has_partial_event(&self) -> bool {
        matches!(self, Self::Sse(parser) if parser.has_partial_event())
    }

    /// The frames the end of the stream completes.
    pub(crate) fn finish(&mut self) -> Vec<Frame> {
        match self {
            Self::Sse(_) => Vec::new(),
            Self::Ndjson(parser) => parser.finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sse_frames(input: &[u8], chunk: usize) -> Vec<Frame> {
        let mut parser = SseParser::default();
        let mut out = Vec::new();
        for piece in input.chunks(chunk) {
            out.extend(parser.push(piece).expect("push"));
        }
        out
    }

    const SSE: &[u8] = b"\xef\xbb\xbf: comment\r\nevent: a\r\ndata: {\"x\":1}\r\n\r\n\
data: l1\ndata: l2\n\ndata:no-space\r\r:c\n\nevent: only\n\nid: 7\ndata: \xc3\xa9\n\n";

    fn expected_sse() -> Vec<Frame> {
        vec![
            Frame {
                event: Some("a".into()),
                data: "{\"x\":1}".into(),
            },
            Frame {
                event: None,
                data: "l1\nl2".into(),
            },
            Frame {
                event: None,
                data: "no-space".into(),
            },
            Frame {
                event: None,
                data: "\u{e9}".into(),
            },
        ]
    }

    #[test]
    fn sse_is_the_same_for_every_chunk_size() {
        for size in 1..=SSE.len() {
            assert_eq!(sse_frames(SSE, size), expected_sse(), "chunk size {size}");
        }
    }

    #[test]
    fn sse_crlf_split_between_reads_is_one_line_end() {
        let mut parser = SseParser::default();
        let mut frames = parser.push(b"data: a\r").unwrap();
        frames.extend(parser.push(b"\n\r").unwrap());
        frames.extend(parser.push(b"\ndata: b\n\n").unwrap());
        let data: Vec<_> = frames.iter().map(|f| f.data.as_str()).collect();
        assert_eq!(data, ["a", "b"]);
    }

    #[test]
    fn sse_reports_an_unfinished_event() {
        let mut parser = SseParser::default();
        assert_eq!(parser.push(b"data: a\n\n").unwrap().len(), 1);
        assert!(!parser.has_partial_event());
        assert_eq!(parser.push(b"data: b\n").unwrap().len(), 0);
        assert!(parser.has_partial_event());
    }

    #[test]
    fn sse_refuses_an_endless_line() {
        let mut parser = SseParser::default();
        let big = vec![b'a'; MAX_PENDING + 1];
        assert!(parser.push(&big).is_err());
    }

    #[test]
    fn ndjson_is_the_same_for_every_chunk_size() {
        let input = b"{\"a\":1}\n\n{\"b\":\"\xc3\xa9\"}\r\n{\"c\":3}";
        for size in 1..=input.len() {
            let mut parser = NdjsonParser::default();
            let mut out = Vec::new();
            for piece in input.chunks(size) {
                out.extend(parser.push(piece).unwrap());
            }
            out.extend(parser.finish());
            let data: Vec<_> = out.iter().map(|f| f.data.as_str()).collect();
            assert_eq!(
                data,
                ["{\"a\":1}", "{\"b\":\"\u{e9}\"}", "{\"c\":3}"],
                "size {size}"
            );
        }
    }
}
