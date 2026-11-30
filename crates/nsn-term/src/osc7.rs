//! OSC 7, the shell's report of its working directory.
//!
//! A shell prints `ESC ] 7 ; file://host/path BEL` (or ending in `ESC \`) after
//! each prompt. The VT engine ignores it, so the model scans the bytes it is fed
//! for it. The scan keeps its state between feeds, because a report can be split
//! across two reads, and keeps at most [`MAX_PAYLOAD`] bytes of one report.

/// The longest report kept; a longer one is dropped.
const MAX_PAYLOAD: usize = 4096;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// The 8-bit string terminator.
const ST: u8 = 0x9c;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum State {
    /// Outside any escape.
    #[default]
    Ground,
    /// After `ESC`.
    Escape,
    /// After `ESC ]`.
    Osc,
    /// After `ESC ] 7`.
    Seven,
    /// Inside the report, after `ESC ] 7 ;`.
    Payload,
    /// After `ESC` inside the report: `\` ends it.
    PayloadEscape,
}

/// Finds OSC 7 reports in a byte stream.
#[derive(Clone, Debug, Default)]
pub(crate) struct Osc7Scanner {
    state: State,
    payload: Vec<u8>,
    overflow: bool,
}

impl Osc7Scanner {
    /// Scan `bytes` and return the last complete report in them, as text.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Option<String> {
        let mut found = None;
        for &byte in bytes {
            if let Some(report) = self.step(byte) {
                found = Some(report);
            }
        }
        found
    }

    fn step(&mut self, byte: u8) -> Option<String> {
        self.state = match (self.state, byte) {
            (State::Payload, BEL | ST) | (State::PayloadEscape, b'\\') => {
                self.state = State::Ground;
                return self.finish();
            }
            (State::Payload, ESC) => State::PayloadEscape,
            (State::Payload, _) => {
                if self.payload.len() < MAX_PAYLOAD {
                    self.payload.push(byte);
                } else {
                    self.overflow = true;
                }
                State::Payload
            }
            (_, ESC) => State::Escape,
            (State::Escape, b']') => State::Osc,
            (State::Osc, b'7') => State::Seven,
            (State::Seven, b';') => {
                self.payload.clear();
                self.overflow = false;
                State::Payload
            }
            _ => State::Ground,
        };
        None
    }

    fn finish(&mut self) -> Option<String> {
        let payload = std::mem::take(&mut self.payload);
        let overflow = std::mem::replace(&mut self.overflow, false);
        if overflow {
            return None;
        }
        String::from_utf8(payload)
            .ok()
            .filter(|report| !report.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_ends_with_bel_or_st() {
        let mut scanner = Osc7Scanner::default();
        assert_eq!(
            scanner.feed(b"prompt\x1b]7;file://mac/Users/me\x07$ "),
            Some("file://mac/Users/me".to_owned())
        );
        assert_eq!(
            scanner.feed(b"\x1b]7;file://mac/tmp\x1b\\"),
            Some("file://mac/tmp".to_owned())
        );
    }

    #[test]
    fn a_report_split_across_feeds_is_found() {
        let mut scanner = Osc7Scanner::default();
        assert_eq!(scanner.feed(b"\x1b]7;file://h/ho"), None);
        assert_eq!(
            scanner.feed(b"me/me\x07"),
            Some("file://h/home/me".to_owned())
        );
    }

    #[test]
    fn other_sequences_are_not_reports() {
        let mut scanner = Osc7Scanner::default();
        assert_eq!(
            scanner.feed(b"\x1b]0;title\x07\x1b]77;x\x07\x1b[7m7;"),
            None
        );
        assert_eq!(
            scanner.feed(b"\x1b]7;\x07"),
            None,
            "an empty report is ignored"
        );
    }

    #[test]
    fn an_oversized_report_is_dropped() {
        let mut scanner = Osc7Scanner::default();
        let mut bytes = b"\x1b]7;".to_vec();
        bytes.extend(std::iter::repeat_n(b'a', MAX_PAYLOAD + 1));
        bytes.push(BEL);
        assert_eq!(scanner.feed(&bytes), None);
        assert_eq!(
            scanner.feed(b"\x1b]7;file://h/x\x07"),
            Some("file://h/x".to_owned())
        );
    }
}
