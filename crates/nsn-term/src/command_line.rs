//! The line about to be sent: what the user has typed since the last Enter,
//! read back from the device's own echo.
//!
//! The command warning (in the UI) and Guard (in the session task) both ask
//! the same question at Enter: what is on the command line? The device is the
//! line editor, so its echo on the cursor row after the prompt is the answer;
//! tab completion, history and Ctrl-U all happen there and are never
//! reconstructed here. When the echo has not caught up within a second, the
//! keystrokes since the last Enter stand in, as the old app's
//! `commandSafetyEngine` did (`docs/11` M2-T2).

use std::time::Duration;

use crate::guard::context::prompt_prefix_end;
use crate::model::TerminalModel;

/// Output silence after Enter that counts as "the echo is complete" when
/// editing keys (tab, arrows, backspace) made the byte count meaningless.
pub const ECHO_QUIET: Duration = Duration::from_millis(75);
/// Output silence that counts as complete when plain characters were typed
/// but the echo is still short: a device that does not echo at all.
pub const ECHO_QUIET_NO_ECHO: Duration = Duration::from_millis(300);
/// An Enter is never withheld longer than this; whatever echoed is evaluated.
pub const ECHO_MAX_WAIT: Duration = Duration::from_millis(1000);
/// How often a waiting Enter is re-examined.
pub const ECHO_TICK: Duration = Duration::from_millis(25);

/// Where the prompt ends on `row`, the text of a cursor row: a network
/// prompt (`sw-01(config-if)#`), else the first `#`, `>`, `$` or `%` that is
/// followed by a space or ends the row (`user@host:~$ `, `FGT # `).
#[must_use]
pub fn prompt_end(row: &str) -> Option<usize> {
    if let Some(end) = prompt_prefix_end(row) {
        return Some(end);
    }
    let mut chars = row.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        if matches!(character, '#' | '>' | '$' | '%')
            && chars.peek().is_none_or(|(_, next)| next.is_whitespace())
        {
            return Some(index + character.len_utf8());
        }
    }
    None
}

/// The text the device has echoed after its prompt on the cursor row, if a
/// prompt is on the row. `None` means no prompt is known (a password prompt, a
/// banner, a pager, a full-screen program), so there is no line to read.
#[must_use]
pub fn echoed_command(model: &TerminalModel) -> Option<String> {
    let row = model.cursor_line_text()?;
    let end = prompt_end(&row)?;
    Some(row[end..].to_owned())
}

/// What the keyboard has sent since the last Enter.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Keystrokes {
    typed: Vec<u8>,
    /// Printable characters sent, whether or not later edited away.
    sent: usize,
    /// An editing key (tab, an arrow, backspace) was sent, so counts no longer correspond.
    edited: bool,
    escape: Escape,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Escape {
    #[default]
    None,
    /// After ESC.
    Started,
    /// Inside a CSI or SS3 sequence, until its final byte.
    Sequence,
}

impl Keystrokes {
    /// Record input bytes sent to the device. A carriage return or line feed
    /// ends the line, so the buffer starts again after it.
    pub fn note(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match self.escape {
                Escape::Started => {
                    self.escape = if matches!(byte, b'[' | b'O') {
                        Escape::Sequence
                    } else {
                        Escape::None
                    };
                    continue;
                }
                Escape::Sequence => {
                    if (0x40..=0x7e).contains(&byte) {
                        self.escape = Escape::None;
                    }
                    continue;
                }
                Escape::None => {}
            }
            match byte {
                0x1b => {
                    self.edited = true;
                    self.escape = Escape::Started;
                }
                b'\r' | b'\n' | 0x03 | 0x15 => self.clear(),
                0x08 | 0x7f => {
                    self.edited = true;
                    // One character, not one byte.
                    while let Some(last) = self.typed.pop() {
                        if last & 0xc0 != 0x80 {
                            break;
                        }
                    }
                }
                b'\t' => self.edited = true,
                byte if byte >= 0x20 => {
                    if byte & 0xc0 != 0x80 {
                        self.sent += 1;
                    }
                    self.typed.push(byte);
                }
                _ => self.edited = true,
            }
        }
    }

    /// Start a new line.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// What was typed, edits applied. Only a fallback for lines the device
    /// never echoed.
    #[must_use]
    pub fn typed(&self) -> String {
        String::from_utf8_lossy(&self.typed).into_owned()
    }
}

/// How long an Enter has been withheld, for deciding whether the echo has settled.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EchoWait {
    waited: Duration,
    quiet: Duration,
}

impl EchoWait {
    /// An Enter that has just arrived.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            waited: Duration::ZERO,
            quiet: Duration::ZERO,
        }
    }

    /// Time passed with no output from the device.
    pub fn tick(&mut self, elapsed: Duration) {
        self.waited = self.waited.saturating_add(elapsed);
        self.quiet = self.quiet.saturating_add(elapsed);
    }

    /// The device printed something: the quiet period starts again.
    pub fn output(&mut self) {
        self.quiet = Duration::ZERO;
    }

    /// How long the Enter has been withheld.
    #[must_use]
    pub const fn waited(&self) -> Duration {
        self.waited
    }
}

/// What reading the line at an Enter found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reading {
    /// The echo has not settled; look again after the next output or tick.
    Wait,
    /// No prompt is known, so there is no line to check.
    NoPrompt,
    /// The line about to be sent, trimmed. Empty for a bare Enter.
    Line(String),
}

/// Whether the echo can be trusted as the whole command.
///
/// - `echoed` and `sent` are the characters after the prompt and the
///   printable characters sent since the line began;
/// - editing keys make the counts meaningless, so only silence settles it;
/// - plain characters that did not echo settle after a longer silence, and
///   nothing is withheld past [`ECHO_MAX_WAIT`].
#[must_use]
pub fn echo_settled(echoed: usize, keys: &Keystrokes, wait: &EchoWait) -> bool {
    if wait.waited >= ECHO_MAX_WAIT {
        return true;
    }
    if !keys.edited && echoed >= keys.sent {
        return true;
    }
    wait.quiet
        >= if keys.edited {
            ECHO_QUIET
        } else {
            ECHO_QUIET_NO_ECHO
        }
}

/// Read the line at an Enter from the device's `echoed` text after its
/// prompt (`None` when no prompt is on the cursor row), the keystrokes sent
/// and how long the Enter has waited.
///
/// This is the one function the command warning and Guard share.
#[must_use]
pub fn read_line(echoed: Option<&str>, keys: &Keystrokes, wait: &EchoWait) -> Reading {
    let Some(echoed) = echoed else {
        return Reading::NoPrompt;
    };
    if !echo_settled(echoed.chars().count(), keys, wait) {
        return Reading::Wait;
    }
    let echoed = echoed.trim();
    let typed = keys.typed();
    let typed = typed.trim();
    // A device that echoed nothing, or less than was typed, by the time the
    // wait ran out: the keystrokes are what will be sent.
    if wait.waited >= ECHO_MAX_WAIT
        && !keys.edited
        && !typed.is_empty()
        && (echoed.is_empty() || typed.starts_with(echoed))
    {
        return Reading::Line(typed.to_owned());
    }
    if echoed.is_empty() && !typed.is_empty() && !keys.edited {
        // Settled by silence with nothing echoed: a device that does not echo.
        return Reading::Line(typed.to_owned());
    }
    Reading::Line(echoed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Keystrokes {
        let mut keys = Keystrokes::default();
        keys.note(text.as_bytes());
        keys
    }

    fn waited(ms: u64) -> EchoWait {
        let mut wait = EchoWait::new();
        wait.tick(Duration::from_millis(ms));
        wait
    }

    #[test]
    fn prompts_end_where_the_command_begins() {
        assert_eq!(prompt_end("sw-01(config-if)#shut"), Some(17));
        assert_eq!(prompt_end("sw-01#reload"), Some(6));
        assert_eq!(prompt_end("user@host:~$ ls -l"), Some(12));
        assert_eq!(prompt_end("root@fw:/# rm x"), Some(10));
        assert_eq!(prompt_end("FGT # config sys"), Some(5));
        assert_eq!(prompt_end("admin@PA-VM> show"), Some(12));
        assert_eq!(prompt_end("user@host:~$"), Some(12));
        assert_eq!(prompt_end("Password: "), None);
        assert_eq!(prompt_end("a$b"), None);
        assert_eq!(prompt_end(""), None);
    }

    #[test]
    fn the_cursor_row_after_the_prompt_is_the_echo() {
        let mut model = TerminalModel::new(80, 6, 0);
        model.feed(b"sw-01#reload in 5");
        assert_eq!(echoed_command(&model).as_deref(), Some("reload in 5"));
        // A password prompt has no prompt on its row.
        let mut model = TerminalModel::new(80, 6, 0);
        model.feed(b"Password: ");
        assert_eq!(echoed_command(&model), None);
        // A long line wrapped over two rows is one line.
        let mut model = TerminalModel::new(20, 6, 0);
        model.feed(b"sw#conf t this is a long line");
        assert_eq!(
            echoed_command(&model).as_deref(),
            Some("conf t this is a long line")
        );
        // A full-screen program has no command line.
        let mut model = TerminalModel::new(80, 6, 0);
        model.feed(b"\x1b[?1049hvim$ x");
        assert_eq!(echoed_command(&model), None);
    }

    #[test]
    fn keystrokes_track_the_typed_line() {
        assert_eq!(keys("reload").typed(), "reload");
        assert_eq!(keys("relx\x7foad").typed(), "reload");
        assert_eq!(keys("abc\x15xyz").typed(), "xyz");
        assert_eq!(keys("abc\x03").typed(), "");
        assert_eq!(keys("abc\r").typed(), "");
        // Arrow keys are not text.
        assert_eq!(keys("ab\x1b[Acd\x1bOB").typed(), "abcd");
    }

    #[test]
    fn an_echo_that_kept_up_settles_at_once() {
        let typed = keys("reload");
        assert!(echo_settled(6, &typed, &EchoWait::new()));
        assert!(!echo_settled(2, &typed, &EchoWait::new()));
    }

    #[test]
    fn a_short_echo_settles_by_silence_and_editing_needs_less_of_it() {
        let typed = keys("reload");
        assert!(!echo_settled(2, &typed, &waited(100)));
        assert!(echo_settled(2, &typed, &waited(300)));
        let edited = keys("rel\x7foad");
        assert!(!echo_settled(0, &edited, &waited(50)));
        assert!(echo_settled(0, &edited, &waited(75)));
        let mut wait = waited(200);
        wait.output();
        assert!(!echo_settled(2, &typed, &wait));
    }

    #[test]
    fn nothing_is_withheld_past_a_second() {
        let typed = keys("reload");
        let mut wait = EchoWait::new();
        for _ in 0..40 {
            wait.output();
            wait.tick(ECHO_TICK);
        }
        assert_eq!(wait.waited(), ECHO_MAX_WAIT);
        assert!(echo_settled(0, &typed, &wait));
    }

    #[test]
    fn the_echo_is_the_line_and_a_missing_prompt_is_no_line() {
        let typed = keys("relo\tad");
        assert_eq!(
            read_line(Some(" reload in 5 "), &typed, &waited(100)),
            Reading::Line("reload in 5".to_owned())
        );
        assert_eq!(read_line(None, &typed, &waited(0)), Reading::NoPrompt);
        assert_eq!(
            read_line(Some(""), &Keystrokes::default(), &EchoWait::new()),
            Reading::Line(String::new())
        );
    }

    #[test]
    fn a_device_that_never_echoes_is_read_from_the_keystrokes() {
        let typed = keys("reload");
        assert_eq!(read_line(Some(""), &typed, &EchoWait::new()), Reading::Wait);
        assert_eq!(
            read_line(Some(""), &typed, &waited(300)),
            Reading::Line("reload".to_owned())
        );
        // A stale partial echo at the end of the wait loses to what was typed.
        assert_eq!(
            read_line(Some("rel"), &typed, &waited(1000)),
            Reading::Line("reload".to_owned())
        );
    }

    #[test]
    fn an_echo_that_differs_from_the_keystrokes_wins() {
        // History recall: the user pressed Up, the device printed the line.
        let typed = keys("\x1b[A");
        assert_eq!(
            read_line(Some("reload"), &typed, &waited(100)),
            Reading::Line("reload".to_owned())
        );
    }
}
