//! Toolkit-neutral mouse reporting and paste encoding.

use alacritty_terminal::term::TermMode;

/// Zero-based cell coordinates for a mouse event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MousePoint {
    /// Zero-based terminal column.
    pub column: usize,
    /// Zero-based terminal row in the current viewport.
    pub line: usize,
}

/// Mouse buttons understood by VT mouse protocols.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    /// Primary button.
    Left,
    /// Middle button or wheel click.
    Middle,
    /// Secondary button.
    Right,
}

impl MouseButton {
    const fn code(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
        }
    }

    const fn motion_code(self) -> u8 {
        self.code() + 32
    }
}

/// Modifier keys held during a mouse event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseModifiers {
    /// Shift was held.
    pub shift: bool,
    /// Alt or Option was held.
    pub alt: bool,
    /// Control was held.
    pub control: bool,
}

impl MouseModifiers {
    fn bits(self) -> u8 {
        u8::from(self.shift) * 4 + u8::from(self.alt) * 8 + u8::from(self.control) * 16
    }
}

/// Wheel direction for a mouse report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseWheel {
    /// Scroll towards scrollback.
    Up,
    /// Scroll towards the prompt.
    Down,
}

/// Encoding selected by the device through DEC private modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseEncoding {
    /// Original X10 byte encoding.
    Normal,
    /// X10 encoding with UTF-8 coordinates (mode 1005).
    Utf8,
    /// SGR encoding (mode 1006).
    Sgr,
}

/// Select the active mouse encoding, preferring SGR over UTF-8.
#[must_use]
pub fn mouse_encoding(mode: TermMode) -> MouseEncoding {
    if mode.contains(TermMode::SGR_MOUSE) {
        MouseEncoding::Sgr
    } else if mode.contains(TermMode::UTF8_MOUSE) {
        MouseEncoding::Utf8
    } else {
        MouseEncoding::Normal
    }
}

/// Encode a button press or release when the device requested mouse reporting.
#[must_use]
pub fn mouse_button_report(
    mode: TermMode,
    point: MousePoint,
    button: MouseButton,
    pressed: bool,
    modifiers: MouseModifiers,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let code = button.code() + modifiers.bits();
    mouse_report(mouse_encoding(mode), point, code, pressed)
}

/// Encode motion or dragging according to the device's motion mode.
#[must_use]
pub fn mouse_motion_report(
    mode: TermMode,
    point: MousePoint,
    button: Option<MouseButton>,
    modifiers: MouseModifiers,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MOTION | TermMode::MOUSE_DRAG) {
        return None;
    }
    if button.is_none() && !mode.contains(TermMode::MOUSE_MOTION) {
        return None;
    }
    let code = button.map_or(35, MouseButton::motion_code) + modifiers.bits();
    mouse_report(mouse_encoding(mode), point, code, true)
}

/// Encode one wheel event when any mouse reporting mode is active.
#[must_use]
pub fn mouse_scroll_report(
    mode: TermMode,
    point: MousePoint,
    wheel: MouseWheel,
    modifiers: MouseModifiers,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let base = match wheel {
        MouseWheel::Up => 64,
        MouseWheel::Down => 65,
    };
    mouse_report(mouse_encoding(mode), point, base + modifiers.bits(), true)
}

fn mouse_report(
    encoding: MouseEncoding,
    point: MousePoint,
    code: u8,
    pressed: bool,
) -> Option<Vec<u8>> {
    match encoding {
        MouseEncoding::Sgr => {
            let suffix = if pressed { 'M' } else { 'm' };
            Some(
                format!(
                    "\x1b[<{code};{};{}{suffix}",
                    point.column + 1,
                    point.line + 1
                )
                .into_bytes(),
            )
        }
        MouseEncoding::Normal | MouseEncoding::Utf8 => {
            let utf8 = encoding == MouseEncoding::Utf8;
            normal_mouse_report(
                point,
                if pressed {
                    code
                } else {
                    3 + modifiers_for_release(code)
                },
                utf8,
            )
        }
    }
}

// A release keeps only modifier bits; button and motion bits are replaced by 3.
const fn modifiers_for_release(code: u8) -> u8 {
    code & 0b1_1100
}

fn normal_mouse_report(point: MousePoint, code: u8, utf8: bool) -> Option<Vec<u8>> {
    let max_coordinate = if utf8 { 2015 } else { 223 };
    if point.line >= max_coordinate || point.column >= max_coordinate {
        return None;
    }

    let mut message = vec![b'\x1b', b'[', b'M', 32 + code];
    push_position(&mut message, point.column, utf8)?;
    push_position(&mut message, point.line, utf8)?;
    Some(message)
}

fn push_position(message: &mut Vec<u8>, position: usize, utf8: bool) -> Option<()> {
    let encoded = position.checked_add(33)?;
    if utf8 && position >= 95 {
        let first = 0xc0 + encoded / 64;
        let second = 0x80 + (encoded & 63);
        message.push(u8::try_from(first).ok()?);
        message.push(u8::try_from(second).ok()?);
    } else {
        message.push(u8::try_from(encoded).ok()?);
    }
    Some(())
}

/// Encode user paste text, optionally protecting it with bracketed-paste markers.
///
/// Non-bracketed payloads convert CRLF and LF to CR and strip C0 controls other
/// than CR and TAB. Escape characters are removed from bracketed payloads so
/// pasted text cannot terminate the bracket early or inject another control sequence.
#[must_use]
pub fn encode_paste(text: &str, bracketed: bool) -> String {
    if !bracketed {
        let mut encoded = String::with_capacity(text.len());
        let mut characters = text.chars().peekable();
        while let Some(character) = characters.next() {
            match character {
                '\r' => {
                    if characters.peek() == Some(&'\n') {
                        let _ = characters.next();
                    }
                    encoded.push('\r');
                }
                '\n' => encoded.push('\r'),
                '\t' => encoded.push('\t'),
                '\0'..='\u{1f}' => {}
                _ => encoded.push(character),
            }
        }
        return encoded;
    }
    let mut encoded = String::with_capacity(text.len() + 12);
    encoded.push_str("\x1b[200~");
    encoded.extend(text.chars().filter(|character| *character != '\x1b'));
    encoded.push_str("\x1b[201~");
    encoded
}

/// Whether pasting `text` needs the paste-review modal (`docs/03` §7).
///
/// Any line break counts: a break is what makes a shell run the pasted line, so a
/// single line with a trailing newline is reviewed as well.
#[must_use]
pub fn paste_needs_review(text: &str) -> bool {
    text.contains(['\n', '\r'])
}

/// Number of lines the review modal reports for `text`, counting `\n`, `\r` and
/// `\r\n` as one break each and ignoring one trailing break.
#[must_use]
pub fn paste_line_count(text: &str) -> usize {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.strip_suffix('\n').unwrap_or(&normalized);
    if trimmed.is_empty() && normalized.is_empty() {
        0
    } else {
        trimmed.split('\n').count()
    }
}

/// The paste-hygiene presets that exist today (`docs/03` §7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PasteHygiene {
    /// Remove spaces and tabs at the end of every line.
    pub trim: bool,
    /// Remove line breaks at the very end so the last line is not run at once.
    pub strip_trailing_newline: bool,
}

impl PasteHygiene {
    /// Apply the enabled presets to `text`. Line breaks are kept as they came.
    #[must_use]
    pub fn apply(self, text: &str) -> String {
        let mut cleaned = if self.trim {
            let mut out = String::with_capacity(text.len());
            let mut pending = String::new();
            for character in text.chars() {
                match character {
                    ' ' | '\t' => pending.push(character),
                    '\n' | '\r' => {
                        pending.clear();
                        out.push(character);
                    }
                    _ => {
                        out.push_str(&pending);
                        pending.clear();
                        out.push(character);
                    }
                }
            }
            out
        } else {
            text.to_owned()
        };
        if self.strip_trailing_newline {
            while cleaned.ends_with(['\n', '\r']) {
                cleaned.pop();
            }
        }
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINT: MousePoint = MousePoint { column: 4, line: 2 };

    #[test]
    fn reports_only_when_requested() {
        assert_eq!(
            mouse_button_report(
                TermMode::NONE,
                POINT,
                MouseButton::Left,
                true,
                MouseModifiers::default()
            ),
            None
        );
        let report = mouse_button_report(
            TermMode::MOUSE_REPORT_CLICK,
            POINT,
            MouseButton::Left,
            true,
            MouseModifiers::default(),
        );
        assert_eq!(report, Some(b"\x1b[M\x20\x25\x23".to_vec()));
    }

    #[test]
    fn sgr_reports_buttons_modifiers_and_release() {
        let modifiers = MouseModifiers {
            shift: true,
            alt: false,
            control: true,
        };
        let pressed = mouse_button_report(
            TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE,
            POINT,
            MouseButton::Right,
            true,
            modifiers,
        );
        let released = mouse_button_report(
            TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE,
            POINT,
            MouseButton::Right,
            false,
            modifiers,
        );
        assert_eq!(pressed, Some(b"\x1b[<22;5;3M".to_vec()));
        assert_eq!(released, Some(b"\x1b[<22;5;3m".to_vec()));
    }

    #[test]
    fn utf8_coordinates_cover_large_screens() {
        let report = mouse_button_report(
            TermMode::MOUSE_REPORT_CLICK | TermMode::UTF8_MOUSE,
            MousePoint {
                column: 94,
                line: 95,
            },
            MouseButton::Left,
            true,
            MouseModifiers::default(),
        );
        assert_eq!(report, Some(vec![0x1b, b'[', b'M', 0x20, 0x7f, 0xc2, 0x80]));
    }

    #[test]
    fn normal_coordinates_refuse_overflow() {
        let report = mouse_button_report(
            TermMode::MOUSE_REPORT_CLICK,
            MousePoint {
                column: 223,
                line: 0,
            },
            MouseButton::Left,
            true,
            MouseModifiers::default(),
        );
        assert_eq!(report, None);
    }

    #[test]
    fn drag_and_any_motion_modes_differ() {
        assert_eq!(
            mouse_motion_report(TermMode::MOUSE_DRAG, POINT, None, MouseModifiers::default()),
            None
        );
        let drag = mouse_motion_report(
            TermMode::MOUSE_DRAG,
            POINT,
            Some(MouseButton::Left),
            MouseModifiers::default(),
        );
        assert_eq!(drag, Some(b"\x1b[M\x40\x25\x23".to_vec()));
        assert!(
            mouse_motion_report(
                TermMode::MOUSE_MOTION,
                POINT,
                None,
                MouseModifiers::default()
            )
            .is_some()
        );
    }

    #[test]
    fn wheel_uses_button_bits() {
        let report = mouse_scroll_report(
            TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE,
            POINT,
            MouseWheel::Up,
            MouseModifiers::default(),
        );
        assert_eq!(report, Some(b"\x1b[<64;5;3M".to_vec()));
    }

    #[test]
    fn bracketed_paste_cannot_escape_its_payload() {
        let pasted = encode_paste("one\x1b[201~two\nthree\x1b[2J", true);
        assert_eq!(pasted, "\x1b[200~one[201~two\nthree[2J\x1b[201~");
        assert_eq!(pasted.matches("\x1b[201~").count(), 1);
    }

    #[test]
    fn review_threshold_and_line_count() {
        assert!(!paste_needs_review("ls -la"));
        assert!(paste_needs_review("a\nb"));
        assert!(paste_needs_review("ls\n"));
        assert_eq!(paste_line_count(""), 0);
        assert_eq!(paste_line_count("one"), 1);
        assert_eq!(paste_line_count("a\nb"), 2);
        assert_eq!(paste_line_count("a\r\nb\r\n"), 2);
        assert_eq!(paste_line_count("a\rb\rc"), 3);
    }

    #[test]
    fn hygiene_presets_trim_and_strip() {
        let text = "a  \t\nb \n\n";
        let none = PasteHygiene::default();
        assert_eq!(none.apply(text), text);
        let trim = PasteHygiene {
            trim: true,
            strip_trailing_newline: false,
        };
        assert_eq!(trim.apply(text), "a\nb\n\n");
        let strip = PasteHygiene {
            trim: false,
            strip_trailing_newline: true,
        };
        assert_eq!(strip.apply(text), "a  \t\nb ");
        let both = PasteHygiene {
            trim: true,
            strip_trailing_newline: true,
        };
        assert_eq!(both.apply(text), "a\nb");
        assert_eq!(both.apply("  keep leading  "), "  keep leading");
    }

    #[test]
    fn non_bracketed_paste_normalizes_newlines_and_strips_c0_controls() {
        let pasted = encode_paste("a\r\nb\nc\x03d\x1b[2Je\tf\0g", false);
        assert_eq!(pasted, "a\rb\rcd[2Je\tfg");
    }
}
