//! Local-shell PTY access, isolated here from the byte-fed terminal model.
//!
//! Alacritty's safe public `tty` wrappers own all operating-system interaction.
//! This module deliberately does not call `tty::setup_env`, which mutates global
//! process environment. Callers can instead put terminal variables in the
//! per-child [`tty::Options::env`] map returned by [`LocalShell::options`].

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::thread;
use std::time::Duration;

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite};

/// An owned local-shell pseudoterminal.
///
/// Dropping this value closes the PTY through Alacritty's wrapper.
pub struct LocalShell {
    pty: tty::Pty,
}

impl LocalShell {
    /// Build per-child options with terminal capabilities and no global environment changes.
    #[must_use]
    pub fn options(shell: Option<tty::Shell>) -> tty::Options {
        tty::Options {
            shell,
            env: HashMap::from([
                ("TERM".to_owned(), "xterm-256color".to_owned()),
                ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ]),
            drain_on_exit: true,
            ..tty::Options::default()
        }
    }

    /// Spawn a local shell through Alacritty's safe public PTY constructor.
    ///
    /// The safe API inherits the parent environment except for entries replaced
    /// in `options.env`; it does not expose `Command::env_clear`.
    ///
    /// # Errors
    /// Returns the underlying PTY or shell-spawn error.
    pub fn spawn(options: &tty::Options, size: WindowSize, window_id: u64) -> io::Result<Self> {
        tty::new(options, size, window_id).map(|pty| Self { pty })
    }

    /// Read available PTY bytes into `buffer`.
    ///
    /// # Errors
    /// Returns the underlying PTY read error.
    pub fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.pty.reader().read(buffer)
    }

    /// Read PTY bytes, waiting for output instead of returning [`io::ErrorKind::WouldBlock`].
    ///
    /// This method is intended for a dedicated reader thread. It sleeps for at most one
    /// millisecond between non-blocking reads while idle and never creates a thread or global
    /// state itself. Callers on latency-sensitive threads must use [`LocalShell::read`] instead.
    ///
    /// # Errors
    /// Returns the underlying PTY read error other than `WouldBlock` or `Interrupted`.
    pub fn read_blocking(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.read(buffer) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => return result,
            }
        }
    }

    /// Write user input to the PTY.
    ///
    /// # Errors
    /// Returns the underlying PTY write error.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pty.writer().write(bytes)
    }

    /// Flush buffered PTY input.
    ///
    /// # Errors
    /// Returns the underlying PTY flush error.
    pub fn flush(&mut self) -> io::Result<()> {
        self.pty.writer().flush()
    }

    /// Propagate terminal dimensions to the child PTY.
    pub fn resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }

    /// Poll for child process exit.
    pub fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_set_child_terminal_environment() {
        let options = LocalShell::options(None);
        assert_eq!(
            options.env.get("TERM").map(String::as_str),
            Some("xterm-256color")
        );
        assert_eq!(
            options.env.get("COLORTERM").map(String::as_str),
            Some("truecolor")
        );
        assert!(options.drain_on_exit);
        assert!(options.shell.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn blocking_read_receives_local_shell_output() {
        let options = LocalShell::options(Some(tty::Shell::new(
            "/bin/sh".to_owned(),
            vec!["-c".to_owned(), "echo hi".to_owned()],
        )));
        let size = WindowSize {
            num_lines: 24,
            num_cols: 80,
            cell_width: 8,
            cell_height: 16,
        };
        let mut shell = LocalShell::spawn(&options, size, 0).expect("spawn local shell");
        let mut output = Vec::new();
        let mut buffer = [0; 64];
        for _ in 0..8 {
            let count = shell.read_blocking(&mut buffer).expect("read local shell");
            if count == 0 {
                break;
            }
            output.extend_from_slice(&buffer[..count]);
            if output.windows(2).any(|window| window == b"hi") {
                break;
            }
        }
        assert!(String::from_utf8_lossy(&output).contains("hi"));
    }
}
