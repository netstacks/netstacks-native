//! What every importer produces: sessions to choose from, and the rows chosen.

use std::collections::HashSet;
use std::fmt;

/// Why a source could not be read at all. A row that cannot be used is a
/// warning on the [`Preview`], not an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportError(pub String);

impl fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}

/// Serial parity, as far as a saved session keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parity {
    /// No parity bit.
    None,
    /// Odd parity.
    Odd,
    /// Even parity.
    Even,
}

impl Parity {
    /// The spelling a sessions file uses.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Odd => "odd",
            Self::Even => "even",
        }
    }
}

/// Serial stop bits, as far as a saved session keeps them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopBits {
    /// One stop bit.
    One,
    /// Two stop bits.
    Two,
}

impl StopBits {
    /// How many stop bits.
    #[must_use]
    pub const fn count(self) -> i64 {
        match self {
            Self::One => 1,
            Self::Two => 2,
        }
    }
}

/// The line settings of a serial session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialLine {
    /// The device: `COM3` or `/dev/ttyUSB0`.
    pub device: String,
    /// Bits per second.
    pub baud: u32,
    /// Data bits, 5 to 8.
    pub data_bits: u8,
    /// Parity.
    pub parity: Parity,
    /// Stop bits.
    pub stop_bits: StopBits,
    /// Flow control: `none`, `software` or `hardware`.
    pub flow_control: &'static str,
}

/// Where a session connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// SSH to a host and port.
    Ssh {
        /// Host name or address.
        host: String,
        /// TCP port.
        port: u16,
    },
    /// Telnet to a host and port.
    Telnet {
        /// Host name or address.
        host: String,
        /// TCP port.
        port: u16,
    },
    /// A serial line.
    Serial(SerialLine),
}

impl Target {
    /// A short description for the preview: `host:port`, or the device.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Ssh { host, port } => format!("ssh {host}:{port}"),
            Self::Telnet { host, port } => format!("telnet {host}:{port}"),
            Self::Serial(line) => format!("serial {} at {}", line.device, line.baud),
        }
    }
}

/// One session found in a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSession {
    /// The session's name.
    pub name: String,
    /// The folders it sits in, outermost first; empty at the root.
    pub folder: Vec<String>,
    /// Where it connects.
    pub target: Target,
    /// The session (an index into [`Preview::sessions`]) that this one is
    /// reached through: its jump session.
    pub jump: Option<usize>,
    /// Values of this session that were not imported, one line each.
    pub warnings: Vec<String>,
}

/// What a source holds: the sessions to choose from and what was left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    /// The sessions, in source order.
    pub sessions: Vec<ImportSession>,
    /// What was left out of the source as a whole, one line each.
    pub warnings: Vec<String>,
}

/// A session to create, with its jump session named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRow {
    /// The session's name.
    pub name: String,
    /// The folders it goes in, outermost first.
    pub folder: Vec<String>,
    /// Where it connects.
    pub target: Target,
    /// The name of the session it is reached through; that session is created
    /// in an earlier row.
    pub jump: Option<String>,
    /// Values of this session that were not imported.
    pub warnings: Vec<String>,
}

impl Preview {
    /// The sessions at `chosen` (indexes into [`Preview::sessions`]) as rows,
    /// each jump session before the sessions that go through it. A chosen
    /// session's jump sessions come along even when they were not chosen,
    /// because it cannot be reached without them.
    #[must_use]
    pub fn rows(&self, chosen: &[usize]) -> Vec<ImportRow> {
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        for &index in chosen {
            self.push_row(index, &mut seen, &mut rows);
        }
        rows
    }

    /// How many rows [`Preview::rows`] gives for `chosen`.
    #[must_use]
    pub fn row_count(&self, chosen: &[usize]) -> usize {
        self.rows(chosen).len()
    }

    fn push_row(&self, index: usize, seen: &mut HashSet<usize>, rows: &mut Vec<ImportRow>) {
        let Some(session) = self.sessions.get(index) else {
            return;
        };
        if !seen.insert(index) {
            return;
        }
        let jump = session.jump.and_then(|at| {
            let name = self.sessions.get(at)?.name.clone();
            self.push_row(at, seen, rows);
            Some(name)
        });
        rows.push(ImportRow {
            name: session.name.clone(),
            folder: session.folder.clone(),
            target: session.target.clone(),
            jump,
            warnings: session.warnings.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str, jump: Option<usize>) -> ImportSession {
        ImportSession {
            name: name.to_owned(),
            folder: Vec::new(),
            target: Target::Ssh {
                host: name.to_owned(),
                port: 22,
            },
            jump,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn a_jump_session_comes_first_and_comes_along_when_not_chosen() {
        let preview = Preview {
            sessions: vec![
                session("target", Some(1)),
                session("hop2", Some(2)),
                session("hop1", None),
                session("other", None),
            ],
            warnings: Vec::new(),
        };
        let names = |chosen: &[usize]| {
            preview
                .rows(chosen)
                .into_iter()
                .map(|row| (row.name, row.jump))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&[0]),
            vec![
                ("hop1".to_owned(), None),
                ("hop2".to_owned(), Some("hop1".to_owned())),
                ("target".to_owned(), Some("hop2".to_owned())),
            ]
        );
        assert_eq!(preview.row_count(&[0, 1, 3]), 4);
        assert_eq!(preview.rows(&[]), vec![]);
        assert_eq!(preview.rows(&[9]), vec![]);
    }

    #[test]
    fn a_cycle_of_jump_sessions_ends() {
        let preview = Preview {
            sessions: vec![session("a", Some(1)), session("b", Some(0))],
            warnings: Vec::new(),
        };
        assert_eq!(preview.row_count(&[0]), 2);
    }
}
