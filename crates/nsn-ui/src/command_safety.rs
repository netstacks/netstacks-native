//! The command warning's keyboard side: what a terminal tab has typed since the
//! last Enter, and what to do with an Enter.
//!
//! At Enter the line is read back from the device's echo by the same function
//! Session Guard uses ([`nsn_term::command_line::read_line`]). If the echo has
//! not caught up, the Enter waits for it, at most one second, and then the
//! keystrokes stand in. A line the table flags is withheld until the user
//! decides; every other Enter goes through at once.

use nsn_term::command_line::{ECHO_TICK, EchoWait, Keystrokes, Reading, read_line};
use nsn_term::safety::{Analysis, Level};

/// The Enter key, as the terminal view encodes it.
const ENTER: &[u8] = b"\r";

/// What the shell does with what was typed.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Typed {
    /// Write these bytes to the session now.
    Send(Vec<u8>),
    /// An Enter is waiting for the echo; look again after [`ECHO_TICK`].
    Wait,
    /// The line is flagged. Nothing was sent: ask the user.
    Warn(Analysis),
}

/// An Enter withheld until the device's echo settles.
struct PendingEnter {
    wait: EchoWait,
    /// Typed meanwhile; sent after the Enter.
    queued: Vec<u8>,
}

/// One terminal tab's typing.
#[derive(Default)]
pub(crate) struct CommandWatch {
    keys: Keystrokes,
    pending: Option<PendingEnter>,
    /// The line the badge was last worked out for, and what it found.
    shown: Option<(String, Level)>,
}

impl CommandWatch {
    /// The user typed `bytes`. `echoed` is the device's echo after its prompt on
    /// the cursor row, and `check` the table for this session's flavour and name.
    pub(crate) fn typed(
        &mut self,
        bytes: &[u8],
        echoed: Option<&str>,
        check: &dyn Fn(&str) -> Analysis,
    ) -> Typed {
        if let Some(pending) = &mut self.pending {
            pending.queued.extend_from_slice(bytes);
            return Typed::Wait;
        }
        if bytes != ENTER {
            self.keys.note(bytes);
            return Typed::Send(bytes.to_vec());
        }
        self.pending = Some(PendingEnter {
            wait: EchoWait::new(),
            queued: Vec::new(),
        });
        self.resolve(echoed, check)
    }

    /// Time passed while an Enter waited. `None` when none does.
    pub(crate) fn tick(
        &mut self,
        echoed: Option<&str>,
        check: &dyn Fn(&str) -> Analysis,
    ) -> Option<Typed> {
        self.pending.as_mut()?.wait.tick(ECHO_TICK);
        Some(self.resolve(echoed, check))
    }

    /// The device printed something: a waiting Enter's quiet period starts again.
    pub(crate) fn output(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.wait.output();
        }
    }

    /// The echo may have settled: look again at the waiting Enter.
    pub(crate) fn recheck(
        &mut self,
        echoed: Option<&str>,
        check: &dyn Fn(&str) -> Analysis,
    ) -> Option<Typed> {
        self.pending.as_ref()?;
        Some(self.resolve(echoed, check))
    }

    fn resolve(&mut self, echoed: Option<&str>, check: &dyn Fn(&str) -> Analysis) -> Typed {
        let Some(pending) = &self.pending else {
            return Typed::Wait;
        };
        let line = match read_line(echoed, &self.keys, &pending.wait) {
            Reading::Wait => return Typed::Wait,
            Reading::NoPrompt => String::new(),
            Reading::Line(line) => line,
        };
        let Some(pending) = self.pending.take() else {
            return Typed::Wait;
        };
        let analysis = check(&line);
        if analysis.flagged() {
            // What was typed during the wait goes nowhere: the line is the user's
            // to settle first.
            return Typed::Warn(analysis);
        }
        self.keys.clear();
        let mut bytes = ENTER.to_vec();
        self.keys.note(&pending.queued);
        bytes.extend(pending.queued);
        Typed::Send(bytes)
    }

    /// The user went ahead with the flagged line: send its Enter.
    pub(crate) fn proceeded(&mut self) -> Vec<u8> {
        self.keys.clear();
        ENTER.to_vec()
    }

    /// The user cancelled, or chose another command: the device's line is wiped
    /// (Ctrl-U) and, for an alternative, `instead` typed without Return.
    pub(crate) fn replaced(&mut self, instead: Option<&str>) -> Vec<u8> {
        self.keys.clear();
        let mut bytes = vec![0x15];
        if let Some(text) = instead {
            self.keys.note(text.as_bytes());
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes
    }

    /// The level to show for the line now on the command line, and whether it
    /// changed since the badge was last worked out.
    pub(crate) fn badge(
        &mut self,
        echoed: Option<&str>,
        check: &dyn Fn(&str) -> Analysis,
    ) -> (Option<Level>, bool) {
        let line = echoed.map_or("", str::trim);
        if let Some((last, level)) = &self.shown
            && last == line
        {
            return (Some(*level).filter(|level| *level != Level::Safe), false);
        }
        let level = if line.is_empty() {
            Level::Safe
        } else {
            check(line).level
        };
        let before = self
            .shown
            .as_ref()
            .map(|(_, level)| *level)
            .filter(|level| *level != Level::Safe);
        self.shown = Some((line.to_owned(), level));
        let now = Some(level).filter(|level| *level != Level::Safe);
        (now, now != before)
    }

    /// The level the badge shows now.
    pub(crate) fn flagged(&self) -> Option<Level> {
        self.shown
            .as_ref()
            .map(|(_, level)| *level)
            .filter(|level| *level != Level::Safe)
    }
}

#[cfg(test)]
mod tests {
    use nsn_term::CliFlavour;
    use nsn_term::safety::analyse;

    use super::*;

    fn check(line: &str) -> Analysis {
        analyse(line, CliFlavour::Auto, None)
    }

    fn type_line(watch: &mut CommandWatch, text: &str) {
        assert_eq!(
            watch.typed(text.as_bytes(), Some(text), &check),
            Typed::Send(text.as_bytes().to_vec())
        );
    }

    #[test]
    fn a_harmless_enter_goes_through_at_once() {
        let mut watch = CommandWatch::default();
        type_line(&mut watch, "show version");
        assert_eq!(
            watch.typed(b"\r", Some("show version"), &check),
            Typed::Send(b"\r".to_vec())
        );
    }

    #[test]
    fn a_flagged_enter_is_withheld_and_proceeding_sends_it() {
        let mut watch = CommandWatch::default();
        type_line(&mut watch, "reload");
        let Typed::Warn(analysis) = watch.typed(b"\r", Some("reload"), &check) else {
            panic!("the line is flagged");
        };
        assert_eq!(analysis.command, "reload");
        assert_eq!(watch.proceeded(), b"\r");
    }

    #[test]
    fn cancel_wipes_the_line_and_an_alternative_is_typed_without_return() {
        let mut watch = CommandWatch::default();
        assert_eq!(watch.replaced(None), [0x15]);
        assert_eq!(
            watch.replaced(Some("show running-config")),
            [&[0x15][..], b"show running-config"].concat()
        );
        // The alternative is on the line now, so the keystroke buffer knows it.
        assert_eq!(
            watch.typed(b"\r", Some("show running-config"), &check),
            Typed::Send(b"\r".to_vec())
        );
    }

    #[test]
    fn the_echo_is_the_line_even_when_the_keys_say_otherwise() {
        let mut watch = CommandWatch::default();
        // The user pressed Up and the device recalled a dangerous line.
        type_line(&mut watch, "\x1b[A");
        let mut waited = 0;
        let mut step = watch.typed(b"\r", Some("reload"), &check);
        while step == Typed::Wait {
            waited += 1;
            assert!(waited < 40);
            step = watch.tick(Some("reload"), &check).expect("an Enter waits");
        }
        assert!(matches!(step, Typed::Warn(_)));
    }

    #[test]
    fn a_slow_echo_is_waited_for_and_input_in_the_meantime_follows_the_enter() {
        let mut watch = CommandWatch::default();
        type_line(&mut watch, "show clock");
        // Only `sh` has echoed.
        assert_eq!(watch.typed(b"\r", Some("sh"), &check), Typed::Wait);
        assert_eq!(watch.typed(b"x", Some("sh"), &check), Typed::Wait);
        assert_eq!(
            watch.recheck(Some("show clock"), &check),
            Some(Typed::Send(b"\rx".to_vec()))
        );
    }

    #[test]
    fn a_device_that_never_echoes_is_read_from_the_keystrokes() {
        let mut watch = CommandWatch::default();
        assert_eq!(
            watch.typed(b"reload", Some(""), &check),
            Typed::Send(b"reload".to_vec())
        );
        assert_eq!(watch.typed(b"\r", Some(""), &check), Typed::Wait);
        let mut step = Typed::Wait;
        for _ in 0..40 {
            step = watch.tick(Some(""), &check).expect("an Enter waits");
            if step != Typed::Wait {
                break;
            }
        }
        assert!(matches!(step, Typed::Warn(analysis) if analysis.command == "reload"));
    }

    #[test]
    fn an_enter_with_no_prompt_passes() {
        let mut watch = CommandWatch::default();
        assert_eq!(
            watch.typed(b"\r", None, &check),
            Typed::Send(b"\r".to_vec())
        );
    }

    #[test]
    fn the_badge_follows_the_line_and_says_when_it_changed() {
        let mut watch = CommandWatch::default();
        assert_eq!(watch.badge(Some("show ver"), &check), (None, false));
        assert_eq!(
            watch.badge(Some("reload"), &check),
            (Some(Level::Dangerous), true)
        );
        assert_eq!(
            watch.badge(Some("reload"), &check),
            (Some(Level::Dangerous), false)
        );
        assert_eq!(
            watch.badge(Some("reload in"), &check),
            (Some(Level::Dangerous), false)
        );
        assert_eq!(watch.flagged(), Some(Level::Dangerous));
        assert_eq!(
            watch.badge(Some("conf t"), &check),
            (Some(Level::Warn), true)
        );
        assert_eq!(watch.badge(None, &check), (None, true));
        assert_eq!(watch.flagged(), None);
    }
}
