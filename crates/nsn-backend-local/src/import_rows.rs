//! Rows from another tool's sessions (`docs/11` M2-T16) as a sessions file, so
//! they are created by the same importer, with the same checks, as a file.

use nsn_import::{ImportRow, Target};

use crate::session_files::{FileSession, SessionsFile, join_path};

/// The sessions file that creates `rows`, each with the credential profile
/// named `profile`.
pub(crate) fn file_for(rows: &[ImportRow], profile: Option<&str>) -> SessionsFile {
    SessionsFile {
        sessions: rows.iter().map(|row| session(row, profile)).collect(),
        ..SessionsFile::default()
    }
}

fn session(row: &ImportRow, profile: Option<&str>) -> FileSession {
    let mut session = FileSession::new(row.name.clone());
    session.folder_path = (!row.folder.is_empty()).then(|| join_path(&row.folder));
    session.profile = profile.map(str::to_owned);
    session.jump_session.clone_from(&row.jump);
    match &row.target {
        Target::Ssh { host, port } => {
            session.protocol = Some("ssh".to_owned());
            session.host = Some(host.clone());
            session.port = Some(i64::from(*port));
        }
        Target::Telnet { host, port } => {
            session.protocol = Some("telnet".to_owned());
            session.host = Some(host.clone());
            session.port = Some(i64::from(*port));
        }
        Target::Serial(line) => {
            session.protocol = Some("serial".to_owned());
            session.serial_device = Some(line.device.clone());
            session.serial_baud_rate = Some(i64::from(line.baud));
            session.serial_data_bits = Some(i64::from(line.data_bits));
            session.serial_parity = Some(line.parity.as_str().to_owned());
            session.serial_stop_bits = Some(line.stop_bits.count());
            session.serial_flow_control = Some(line.flow_control.to_owned());
        }
    }
    session
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsn_import::{Parity, SerialLine, StopBits};

    #[test]
    fn rows_become_sessions_with_their_folder_jump_and_profile() {
        let rows = [
            ImportRow {
                name: "a/b".to_owned(),
                folder: vec!["Lab".to_owned(), "x/y".to_owned()],
                target: Target::Telnet {
                    host: "h".to_owned(),
                    port: 23,
                },
                jump: Some("hop".to_owned()),
                warnings: Vec::new(),
            },
            ImportRow {
                name: "tty".to_owned(),
                folder: Vec::new(),
                target: Target::Serial(SerialLine {
                    device: "/dev/ttyS0".to_owned(),
                    baud: 9600,
                    data_bits: 8,
                    parity: Parity::Even,
                    stop_bits: StopBits::Two,
                    flow_control: "hardware",
                }),
                jump: None,
                warnings: Vec::new(),
            },
        ];
        let file = file_for(&rows, Some("Ops"));
        assert_eq!(file.sessions[0].folder_path.as_deref(), Some("Lab/x\\/y"));
        assert_eq!(file.sessions[0].protocol.as_deref(), Some("telnet"));
        assert_eq!(file.sessions[0].jump_session.as_deref(), Some("hop"));
        assert_eq!(file.sessions[0].profile.as_deref(), Some("Ops"));
        assert!(file.sessions[0].auto_reconnect);
        assert_eq!(file.sessions[1].folder_path, None);
        assert_eq!(file.sessions[1].serial_parity.as_deref(), Some("even"));
        assert_eq!(file.sessions[1].serial_stop_bits, Some(2));
        assert_eq!(
            file.sessions[1].serial_flow_control.as_deref(),
            Some("hardware")
        );
    }
}
