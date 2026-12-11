//! Telnet option negotiation on Tokio streams.
//!
//! The codec keeps parser and negotiation state across reads, so an IAC command
//! split over two TCP segments is handled as one. Options follow the RFC 1143
//! "Q method": a request is not repeated while it is outstanding, and a peer's
//! reply settles the state without starting a negotiation loop.

#![forbid(unsafe_code)]

use nsn_core::TermSize;

/// Interpret As Command.
const IAC: u8 = 255;
/// Refuse to perform an option.
const DONT: u8 = 254;
/// Request that the peer perform an option.
const DO: u8 = 253;
/// Refuse to perform a peer's option.
const WONT: u8 = 252;
/// Offer to perform an option.
const WILL: u8 = 251;
/// Begin a subnegotiation.
const SB: u8 = 250;
/// End a subnegotiation.
const SE: u8 = 240;
/// Telnet break command (RFC 854).
const BRK: u8 = 243;
/// End of subnegotiation for terminal type.
const TTYPE_IS: u8 = 0;
/// Request for the terminal type.
const TTYPE_SEND: u8 = 1;

/// Binary transmission (RFC 856).
const OPT_BINARY: u8 = 0;
/// Echo (RFC 857).
const OPT_ECHO: u8 = 1;
/// Suppress Go Ahead (RFC 858).
const OPT_SGA: u8 = 3;
/// Terminal type (RFC 1091).
const OPT_TTYPE: u8 = 24;
/// Negotiate About Window Size (RFC 1073).
const OPT_NAWS: u8 = 31;

/// Terminal type reported to devices, matching the SSH session's `TERM`.
pub const TERMINAL_TYPE: &str = "xterm-256color";

/// RFC 1143 negotiation state for one direction of one option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QState {
    No,
    Yes,
    WantNo,
    WantYes,
}

/// A negotiation command received from the peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Negotiation {
    Will,
    Wont,
    Do,
    Dont,
}

/// Parser position, kept between calls so split commands work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Parser {
    Data,
    Iac,
    Negotiate(Negotiation),
    Sub,
    SubIac,
}

/// Clean device bytes and the negotiation replies produced while decoding them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    /// Bytes destined for the terminal model, with IAC commands removed.
    pub data: Vec<u8>,
    /// Negotiation bytes that must be written back to the device.
    pub replies: Vec<u8>,
}

/// A Telnet codec with per-option RFC 1143 state.
#[derive(Debug)]
pub struct TelnetCodec {
    local: [QState; 256],
    remote: [QState; 256],
    parser: Parser,
    subnegotiation: Vec<u8>,
    size: TermSize,
}

impl TelnetCodec {
    /// Create a codec for a terminal of `size`.
    #[must_use]
    pub fn new(size: TermSize) -> Self {
        Self {
            local: [QState::No; 256],
            remote: [QState::No; 256],
            parser: Parser::Data,
            subnegotiation: Vec::new(),
            size,
        }
    }

    /// The initial negotiation: offer our terminal type, window size, suppress
    /// go-ahead and binary, and ask the peer for echo, suppress go-ahead and binary.
    #[must_use]
    pub fn start(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        self.ask_local(OPT_TTYPE, true, &mut out);
        self.ask_local(OPT_NAWS, true, &mut out);
        self.ask_local(OPT_SGA, true, &mut out);
        self.ask_remote(OPT_ECHO, true, &mut out);
        self.ask_remote(OPT_SGA, true, &mut out);
        self.ask_local(OPT_BINARY, true, &mut out);
        self.ask_remote(OPT_BINARY, true, &mut out);
        out
    }

    /// Decode one chunk from the peer.
    ///
    /// State carries across calls, so a command split by TCP segmentation is
    /// still recognized. Clean bytes go to [`Decoded::data`] and the replies
    /// this chunk requires go to [`Decoded::replies`].
    #[must_use]
    pub fn receive(&mut self, input: &[u8]) -> Decoded {
        let mut decoded = Decoded::default();
        for &byte in input {
            self.step(byte, &mut decoded);
        }
        decoded
    }

    /// Encode typed or pasted bytes for the peer.
    ///
    /// IAC is always doubled. Outside binary mode a CR LF and a lone CR at the
    /// end of the write (Enter) become CR LF, a bare CR becomes CR NUL, and a
    /// bare LF becomes CR LF.
    #[must_use]
    pub fn encode(&mut self, input: &[u8]) -> Vec<u8> {
        if self.local_enabled(OPT_BINARY) {
            return encode_binary(input);
        }
        let mut out = Vec::with_capacity(input.len() + 8);
        let mut bytes = input.iter().copied().peekable();
        while let Some(byte) = bytes.next() {
            match byte {
                IAC => out.extend([IAC, IAC]),
                b'\r' if bytes.peek() == Some(&b'\n') => {
                    let _ = bytes.next();
                    out.extend(*b"\r\n");
                }
                b'\r' if bytes.peek().is_none() => out.extend(*b"\r\n"),
                b'\r' => out.extend([b'\r', 0]),
                b'\n' => out.extend(*b"\r\n"),
                _ => out.push(byte),
            }
        }
        out
    }

    /// Report a new window size.
    ///
    /// Returns the NAWS subnegotiation once the peer has agreed to it, and
    /// `None` before then or after the option was disabled.
    pub fn resize(&mut self, size: TermSize) -> Option<Vec<u8>> {
        self.size = size;
        self.local_enabled(OPT_NAWS).then(|| self.naws())
    }

    /// The Telnet break command; the peer asserts a break on the serial line.
    #[must_use]
    pub const fn break_signal() -> [u8; 2] {
        [IAC, BRK]
    }

    fn state(&self, option: u8) -> QState {
        self.local[usize::from(option)]
    }

    fn remote_state(&self, option: u8) -> QState {
        self.remote[usize::from(option)]
    }

    fn local_enabled(&self, option: u8) -> bool {
        self.state(option) == QState::Yes
    }

    fn step(&mut self, byte: u8, decoded: &mut Decoded) {
        match self.parser {
            Parser::Data => {
                if byte == IAC {
                    self.parser = Parser::Iac;
                } else {
                    decoded.data.push(byte);
                }
            }
            Parser::Iac => match byte {
                IAC => {
                    decoded.data.push(IAC);
                    self.parser = Parser::Data;
                }
                WILL => self.parser = Parser::Negotiate(Negotiation::Will),
                WONT => self.parser = Parser::Negotiate(Negotiation::Wont),
                DO => self.parser = Parser::Negotiate(Negotiation::Do),
                DONT => self.parser = Parser::Negotiate(Negotiation::Dont),
                SB => {
                    self.subnegotiation.clear();
                    self.parser = Parser::Sub;
                }
                _ => self.parser = Parser::Data,
            },
            Parser::Negotiate(kind) => {
                self.negotiate(kind, byte, decoded);
                self.parser = Parser::Data;
            }
            Parser::Sub => {
                if byte == IAC {
                    self.parser = Parser::SubIac;
                } else {
                    self.subnegotiation.push(byte);
                }
            }
            Parser::SubIac => match byte {
                SE => {
                    self.subnegotiate(decoded);
                    self.parser = Parser::Data;
                }
                IAC => {
                    self.subnegotiation.push(IAC);
                    self.parser = Parser::Sub;
                }
                _ => self.parser = Parser::Sub,
            },
        }
    }

    fn negotiate(&mut self, kind: Negotiation, option: u8, decoded: &mut Decoded) {
        let replies = match kind {
            Negotiation::Will => self.received_will(option),
            Negotiation::Wont => self.received_wont(option),
            Negotiation::Do => self.received_do(option),
            Negotiation::Dont => self.received_dont(option),
        };
        decoded.replies.extend(replies);
    }

    fn subnegotiate(&mut self, decoded: &mut Decoded) {
        let Some((&option, rest)) = self.subnegotiation.split_first() else {
            return;
        };
        if option == OPT_TTYPE && rest.first() == Some(&TTYPE_SEND) {
            let mut reply = vec![IAC, SB, OPT_TTYPE, TTYPE_IS];
            reply.extend_from_slice(TERMINAL_TYPE.as_bytes());
            reply.extend([IAC, SE]);
            decoded.replies.extend(reply);
        }
    }

    fn set(&mut self, option: u8, state: QState) {
        self.local[usize::from(option)] = state;
    }

    fn set_remote(&mut self, option: u8, state: QState) {
        self.remote[usize::from(option)] = state;
    }

    /// Ask the peer to enable or disable an option on its side.
    fn ask_remote(&mut self, option: u8, enable: bool, out: &mut Vec<u8>) {
        match (self.remote_state(option), enable) {
            (QState::No, true) => {
                self.set_remote(option, QState::WantYes);
                out.extend([IAC, DO, option]);
            }
            (QState::Yes, false) => {
                self.set_remote(option, QState::WantNo);
                out.extend([IAC, DONT, option]);
            }
            (QState::WantNo, true) => self.set_remote(option, QState::WantYes),
            (QState::WantYes, false) => self.set_remote(option, QState::WantNo),
            (QState::No | QState::WantNo, false) | (QState::Yes | QState::WantYes, true) => {}
        }
    }

    /// Offer or withdraw an option on our side.
    fn ask_local(&mut self, option: u8, enable: bool, out: &mut Vec<u8>) {
        match (self.state(option), enable) {
            (QState::No, true) => {
                self.set(option, QState::WantYes);
                out.extend([IAC, WILL, option]);
            }
            (QState::Yes, false) => {
                self.set(option, QState::WantNo);
                out.extend([IAC, WONT, option]);
            }
            (QState::WantNo, true) => self.set(option, QState::WantYes),
            (QState::WantYes, false) => self.set(option, QState::WantNo),
            (QState::No | QState::WantNo, false) | (QState::Yes | QState::WantYes, true) => {}
        }
    }

    fn received_will(&mut self, option: u8) -> Vec<u8> {
        let mut out = Vec::new();
        match self.remote_state(option) {
            QState::No if remote_willing(option) => {
                self.set_remote(option, QState::Yes);
                out.extend([IAC, DO, option]);
            }
            QState::No => out.extend([IAC, DONT, option]),
            QState::Yes | QState::WantNo => {}
            QState::WantYes => self.set_remote(option, QState::Yes),
        }
        out
    }

    fn received_wont(&mut self, option: u8) -> Vec<u8> {
        match self.remote_state(option) {
            QState::No => {}
            QState::Yes | QState::WantNo | QState::WantYes => {
                self.set_remote(option, QState::No);
            }
        }
        Vec::new()
    }

    fn received_do(&mut self, option: u8) -> Vec<u8> {
        let mut out = Vec::new();
        match self.state(option) {
            QState::No if local_willing(option) => {
                self.set(option, QState::Yes);
                out.extend([IAC, WILL, option]);
                self.after_local_enabled(option, &mut out);
            }
            QState::No => out.extend([IAC, WONT, option]),
            QState::Yes => {}
            QState::WantNo => self.set(option, QState::No),
            QState::WantYes => {
                self.set(option, QState::Yes);
                self.after_local_enabled(option, &mut out);
            }
        }
        out
    }

    fn received_dont(&mut self, option: u8) -> Vec<u8> {
        let mut out = Vec::new();
        match self.state(option) {
            QState::No => {}
            QState::Yes => {
                self.set(option, QState::No);
                out.extend([IAC, WONT, option]);
            }
            QState::WantNo | QState::WantYes => self.set(option, QState::No),
        }
        out
    }

    fn after_local_enabled(&mut self, option: u8, out: &mut Vec<u8>) {
        if option == OPT_NAWS {
            out.extend(self.naws());
        }
    }

    fn naws(&self) -> Vec<u8> {
        let mut out = vec![IAC, SB, OPT_NAWS];
        push_subnegotiation(&mut out, &self.size.columns.to_be_bytes());
        push_subnegotiation(&mut out, &self.size.rows.to_be_bytes());
        out.extend([IAC, SE]);
        out
    }
}

/// Doubling is required inside a subnegotiation too.
fn push_subnegotiation(out: &mut Vec<u8>, bytes: &[u8]) {
    for &byte in bytes {
        if byte == IAC {
            out.extend([IAC, IAC]);
        } else {
            out.push(byte);
        }
    }
}

fn encode_binary(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + 4);
    for &byte in input {
        if byte == IAC {
            out.extend([IAC, IAC]);
        } else {
            out.push(byte);
        }
    }
    out
}

/// Options we perform ourselves when the peer asks.
const fn local_willing(option: u8) -> bool {
    matches!(option, OPT_SGA | OPT_TTYPE | OPT_NAWS | OPT_BINARY)
}

/// Options we accept the peer performing.
const fn remote_willing(option: u8) -> bool {
    matches!(option, OPT_ECHO | OPT_SGA | OPT_BINARY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size() -> TermSize {
        TermSize {
            columns: 80,
            rows: 24,
        }
    }

    #[test]
    fn a_split_iac_command_is_one_command() {
        let mut codec = TelnetCodec::new(size());
        assert_eq!(codec.receive(&[IAC]), Decoded::default());
        let decoded = codec.receive(&[WILL, OPT_ECHO]);
        assert_eq!(decoded.data, []);
        assert_eq!(decoded.replies, [IAC, DO, OPT_ECHO]);
    }

    #[test]
    fn a_split_subnegotiation_is_one_command() {
        let mut codec = TelnetCodec::new(size());
        let _ = codec.receive(&[IAC, SB, OPT_TTYPE]);
        let pending = codec.receive(&[TTYPE_SEND, IAC]);
        assert_eq!(pending.replies, []);
        let last = codec.receive(&[SE]);
        let mut expected = vec![IAC, SB, OPT_TTYPE, TTYPE_IS];
        expected.extend_from_slice(TERMINAL_TYPE.as_bytes());
        expected.extend([IAC, SE]);
        assert_eq!(last.replies, expected);
        assert_eq!(last.data, []);
    }

    #[test]
    fn doubled_iac_is_one_literal_byte() {
        let mut codec = TelnetCodec::new(size());
        let decoded = codec.receive(&[b'a', IAC, IAC, b'b']);
        assert_eq!(decoded.data, b"a\xffb");
        assert_eq!(decoded.replies, []);
    }

    #[test]
    fn nvt_newline_and_bare_carriage_return() {
        let mut codec = TelnetCodec::new(size());
        assert_eq!(codec.encode(b"\r"), b"\r\n");
        assert_eq!(codec.encode(b"\r\n"), b"\r\n");
        assert_eq!(codec.encode(b"a\nb"), b"a\r\nb");
        assert_eq!(codec.encode(b"a\rb"), b"a\r\0b");
        assert_eq!(codec.encode(&[0xff]), [0xff, 0xff]);
    }

    #[test]
    fn binary_turns_off_newline_translation() {
        let mut codec = TelnetCodec::new(size());
        let _ = codec.receive(&[IAC, DO, OPT_BINARY]);
        assert_eq!(codec.encode(b"\r"), b"\r");
        assert_eq!(codec.encode(&[0xff]), [0xff, 0xff]);
    }

    #[test]
    fn naws_is_sent_after_agreement_and_on_resize() {
        let mut codec = TelnetCodec::new(size());
        assert!(codec.resize(size()).is_none());
        let start = codec.start();
        assert!(
            start
                .windows(3)
                .any(|window| window == [IAC, WILL, OPT_NAWS])
        );
        let decoded = codec.receive(&[IAC, DO, OPT_NAWS]);
        assert_eq!(decoded.replies, [IAC, SB, OPT_NAWS, 0, 80, 0, 24, IAC, SE]);
        let resized = codec
            .resize(TermSize {
                columns: 120,
                rows: 40,
            })
            .expect("NAWS is enabled");
        assert_eq!(resized, [IAC, SB, OPT_NAWS, 0, 120, 0, 40, IAC, SE]);
    }

    #[test]
    fn the_q_method_never_loops() {
        let mut codec = TelnetCodec::new(size());
        let start = codec.start();
        assert!(
            start
                .windows(3)
                .any(|window| window == [IAC, WILL, OPT_NAWS])
        );
        // DO answers our outstanding WILL without repeating it.
        assert!(
            codec
                .receive(&[IAC, DO, OPT_NAWS])
                .replies
                .starts_with(&[IAC, SB])
        );
        assert_eq!(codec.receive(&[IAC, DO, OPT_NAWS]).replies, []);
        // The peer disables it; our WONT is the answer, and a second DONT is silent.
        assert_eq!(
            codec.receive(&[IAC, DONT, OPT_NAWS]).replies,
            [IAC, WONT, OPT_NAWS]
        );
        assert_eq!(codec.receive(&[IAC, DONT, OPT_NAWS]).replies, []);
        // The same holds for an option we did not offer.
        assert_eq!(codec.receive(&[IAC, DO, 99]).replies, [IAC, WONT, 99]);
        assert_eq!(codec.receive(&[IAC, WILL, 99]).replies, [IAC, DONT, 99]);
    }

    #[test]
    fn an_accepted_peer_option_is_not_answered_twice() {
        let mut codec = TelnetCodec::new(size());
        assert_eq!(
            codec.receive(&[IAC, WILL, OPT_ECHO]).replies,
            [IAC, DO, OPT_ECHO]
        );
        assert_eq!(codec.receive(&[IAC, WILL, OPT_ECHO]).replies, []);
        assert_eq!(codec.receive(&[IAC, WONT, OPT_ECHO]).replies, []);
        assert_eq!(
            codec.receive(&[IAC, WILL, OPT_ECHO]).replies,
            [IAC, DO, OPT_ECHO]
        );
    }

    #[test]
    fn break_is_iac_brk() {
        assert_eq!(TelnetCodec::break_signal(), [IAC, BRK]);
    }
}
