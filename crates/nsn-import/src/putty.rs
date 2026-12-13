//! `PuTTY` sessions: the files of `~/.putty/sessions` and a `.reg` export of
//! `HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions`.
//!
//! Both hold the same named settings. A session's name is URL-encoded. Its login
//! (`UserName`) and key file (`PublicKeyFile`) are not imported, because a saved
//! session's login comes from its credential profile; each is a warning.

use std::collections::HashMap;

use crate::model::{ImportError, ImportSession, Parity, Preview, SerialLine, StopBits, Target};

/// `PuTTY`'s own defaults entry, which is not a session.
const DEFAULT_SETTINGS: &str = "Default Settings";

/// The registry path every session key sits under, lower-cased.
const REG_SESSIONS: &str = "\\software\\simontatham\\putty\\sessions\\";

type Settings = HashMap<String, String>;

/// Parse the files of a `PuTTY` sessions directory, as (file name, contents).
#[must_use]
pub fn parse_putty_files(files: &[(String, String)]) -> Preview {
    let mut preview = Preview::default();
    for (file, text) in files {
        let mut settings = Settings::new();
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=') {
                settings.insert(
                    key.trim().to_owned(),
                    value.trim_end_matches('\r').to_owned(),
                );
            }
        }
        session(&url_decode(file), &settings, &mut preview);
    }
    preview
}

/// Parse a `.reg` export. It may be UTF-16 with a byte-order mark (what
/// `regedit` writes), UTF-8 or plain 8-bit text.
///
/// # Errors
///
/// The file has no `PuTTY` sessions key.
pub fn parse_putty_reg(bytes: &[u8]) -> Result<Preview, ImportError> {
    let text = decode(bytes);
    let mut preview = Preview::default();
    let mut found = false;
    let mut current: Option<(String, Settings)> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(header) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            if let Some((name, settings)) = current.take() {
                session(&name, &settings, &mut preview);
            }
            let lowered = header.to_lowercase();
            if let Some(at) = lowered.find(REG_SESSIONS) {
                found = true;
                let name = &header[at + REG_SESSIONS.len()..];
                current = Some((url_decode(name), Settings::new()));
            }
        } else if let Some((_, settings)) = current.as_mut()
            && let Some((key, value)) = reg_value(line)
        {
            settings.insert(key, value);
        }
    }
    if let Some((name, settings)) = current {
        session(&name, &settings, &mut preview);
    }
    if found {
        Ok(preview)
    } else {
        Err(ImportError(
            "not a PuTTY export: it has no ...\\SimonTatham\\PuTTY\\Sessions key (export it from regedit)"
                .to_owned(),
        ))
    }
}

fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], big: bool| {
        let units = rest.as_chunks::<2>().0.iter().map(|pair| {
            if big {
                u16::from_be_bytes(*pair)
            } else {
                u16::from_le_bytes(*pair)
            }
        });
        char::decode_utf16(units)
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, false),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, true),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        other => String::from_utf8_lossy(other).into_owned(),
    }
}

/// `"Name"="text"` or `"Name"=dword:0000000a`, as the name and the value; a
/// number is written in decimal.
fn reg_value(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('"')?;
    let (name, rest) = unquote(rest)?;
    let rest = rest.strip_prefix('=')?;
    if let Some(number) = rest.strip_prefix("dword:") {
        let value = u32::from_str_radix(number.trim(), 16).ok()?;
        return Some((name, value.to_string()));
    }
    let (value, _) = unquote(rest.strip_prefix('"')?)?;
    Some((name, value))
}

/// The text up to the closing quote, with `\\` and `\"` undone, and what follows.
fn unquote(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '"' => return Some((value, &text[at + 1..])),
            '\\' => value.push(characters.next()?.1),
            other => value.push(other),
        }
    }
    None
}

/// `%20` and the like undone; bytes that are not UTF-8 become U+FFFD.
fn url_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |digit: u8| {
            char::from(digit)
                .to_digit(16)
                .and_then(|d| u8::try_from(d).ok())
        };
        if bytes[at] == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(at + 1).copied().and_then(hex),
                bytes.get(at + 2).copied().and_then(hex),
            )
        {
            out.push(high * 16 + low);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn number(settings: &Settings, key: &str) -> Option<u32> {
    settings.get(key).and_then(|text| text.trim().parse().ok())
}

fn session(name: &str, settings: &Settings, preview: &mut Preview) {
    if name == DEFAULT_SETTINGS || name.is_empty() {
        return;
    }
    let protocol = settings
        .get("Protocol")
        .map_or("ssh", |protocol| protocol.trim());
    let mut warnings = Vec::new();
    let target = match protocol.to_lowercase().as_str() {
        "ssh" => {
            network(name, settings, 22, preview).map(|(host, port)| Target::Ssh { host, port })
        }
        "telnet" => {
            network(name, settings, 23, preview).map(|(host, port)| Target::Telnet { host, port })
        }
        "serial" => serial(name, settings, &mut warnings, preview).map(Target::Serial),
        other => {
            preview.warnings.push(format!(
                "Session \"{name}\" was skipped: its protocol \"{other}\" is not ssh, telnet or serial"
            ));
            None
        }
    };
    let Some(target) = target else {
        return;
    };
    for (key, what) in [("UserName", "login"), ("PublicKeyFile", "key file")] {
        if let Some(value) = settings.get(key).filter(|value| !value.is_empty()) {
            warnings.push(format!(
                "its {what} \"{value}\" was not imported: the login comes from the credential profile"
            ));
        }
    }
    preview.sessions.push(ImportSession {
        name: name.to_owned(),
        folder: Vec::new(),
        target,
        jump: None,
        warnings,
    });
}

fn network(
    name: &str,
    settings: &Settings,
    default: u16,
    preview: &mut Preview,
) -> Option<(String, u16)> {
    let Some(host) = settings
        .get("HostName")
        .map(|host| host.trim())
        .filter(|host| !host.is_empty())
    else {
        preview.warnings.push(format!(
            "Session \"{name}\" was skipped: it has no host name"
        ));
        return None;
    };
    let port = number(settings, "PortNumber")
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
        .unwrap_or(default);
    Some((host.to_owned(), port))
}

fn serial(
    name: &str,
    settings: &Settings,
    warnings: &mut Vec<String>,
    preview: &mut Preview,
) -> Option<SerialLine> {
    let Some(device) = settings
        .get("SerialLine")
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
    else {
        preview.warnings.push(format!(
            "Session \"{name}\" was skipped: it has no serial line"
        ));
        return None;
    };
    let parity = match number(settings, "SerialParity").unwrap_or(0) {
        0 => Parity::None,
        1 => Parity::Odd,
        2 => Parity::Even,
        other => {
            warnings.push(format!(
                "its parity ({}) is not kept, so none was used",
                if other == 3 { "mark" } else { "space" }
            ));
            Parity::None
        }
    };
    // The half-bit counts: 2 is one stop bit, 3 one and a half, 4 two.
    let stop_bits = match number(settings, "SerialStopHalfbits").unwrap_or(2) {
        4 => StopBits::Two,
        3 => {
            warnings.push("its 1.5 stop bits are not kept, so 1 was used".to_owned());
            StopBits::One
        }
        _ => StopBits::One,
    };
    let flow_control = match number(settings, "SerialFlowControl").unwrap_or(1) {
        0 => "none",
        1 => "software",
        2 => "hardware",
        _ => {
            warnings.push("its DSR/DTR flow control is not kept, so none was used".to_owned());
            "none"
        }
    };
    let data_bits = number(settings, "SerialDataBits")
        .and_then(|bits| u8::try_from(bits).ok())
        .filter(|bits| (5..=8).contains(bits))
        .unwrap_or(8);
    Some(SerialLine {
        device: device.to_owned(),
        baud: number(settings, "SerialSpeed")
            .filter(|baud| *baud > 0)
            .unwrap_or(9600),
        data_bits,
        parity,
        stop_bits,
        flow_control,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
            .collect()
    }

    #[test]
    fn session_files_give_hosts_ports_and_protocols() {
        let preview = parse_putty_files(&files(&[
            (
                "Core%20Router",
                "HostName=10.1.1.1\nPortNumber=2222\nProtocol=ssh\nUserName=admin\nPublicKeyFile=C%3A%5Ckey.ppk\n",
            ),
            ("old-switch", "HostName=10.1.1.2\r\nProtocol=telnet\r\n"),
            ("Default%20Settings", "HostName=ignored\n"),
            ("no-host", "Protocol=ssh\n"),
            ("rawthing", "HostName=h\nProtocol=raw\n"),
        ]));
        let described = preview
            .sessions
            .iter()
            .map(|session| (session.name.as_str(), session.target.describe()))
            .collect::<Vec<_>>();
        assert_eq!(
            described,
            vec![
                ("Core Router", "ssh 10.1.1.1:2222".to_owned()),
                ("old-switch", "telnet 10.1.1.2:23".to_owned()),
            ]
        );
        assert_eq!(preview.sessions[0].warnings.len(), 2);
        assert!(preview.sessions[0].warnings[0].contains("admin"));
        assert_eq!(preview.warnings.len(), 2);
    }

    #[test]
    fn a_serial_session_keeps_its_line_settings() {
        let preview = parse_putty_files(&files(&[(
            "console",
            "Protocol=serial\nSerialLine=/dev/ttyUSB0\nSerialSpeed=115200\nSerialDataBits=7\nSerialStopHalfbits=4\nSerialParity=2\nSerialFlowControl=2\n",
        )]));
        let Target::Serial(line) = &preview.sessions[0].target else {
            panic!("not serial");
        };
        assert_eq!(line.device, "/dev/ttyUSB0");
        assert_eq!(line.baud, 115_200);
        assert_eq!(line.data_bits, 7);
        assert_eq!(line.parity, Parity::Even);
        assert_eq!(line.stop_bits, StopBits::Two);
        assert_eq!(line.flow_control, "hardware");
        assert_eq!(preview.sessions[0].warnings, Vec::<String>::new());
    }

    #[test]
    fn serial_values_that_are_not_kept_are_said() {
        let preview = parse_putty_files(&files(&[(
            "odd",
            "Protocol=serial\nSerialLine=COM3\nSerialParity=3\nSerialStopHalfbits=3\nSerialFlowControl=3\n",
        )]));
        assert_eq!(preview.sessions[0].warnings.len(), 3);
        let Target::Serial(line) = &preview.sessions[0].target else {
            panic!("not serial");
        };
        assert_eq!((line.baud, line.data_bits), (9600, 8));
    }

    const REG: &str = "Windows Registry Editor Version 5.00\r\n\r\n\
[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\SshHostKeys]\r\n\
\"rsa2@22:host\"=\"0x1,0x2\"\r\n\r\n\
[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Lab%20Switch]\r\n\
\"HostName\"=\"10.2.2.2\"\r\n\
\"PortNumber\"=dword:00000016\r\n\
\"Protocol\"=\"ssh\"\r\n\
\"UserName\"=\"ad\\\\min\"\r\n\r\n\
[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Default%20Settings]\r\n\
\"HostName\"=\"\"\r\n";

    #[test]
    fn a_reg_export_in_utf8_is_read() {
        let preview = parse_putty_reg(REG.as_bytes()).expect("parses");
        assert_eq!(preview.sessions.len(), 1);
        assert_eq!(preview.sessions[0].name, "Lab Switch");
        assert_eq!(preview.sessions[0].target.describe(), "ssh 10.2.2.2:22");
        assert!(preview.sessions[0].warnings[0].contains("ad\\min"));
    }

    #[test]
    fn a_reg_export_in_utf16le_with_a_byte_order_mark_is_read() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in REG.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            parse_putty_reg(&bytes).expect("parses"),
            parse_putty_reg(REG.as_bytes()).expect("parses")
        );
    }

    #[test]
    fn a_reg_file_without_sessions_is_an_error() {
        assert!(parse_putty_reg(b"Windows Registry Editor Version 5.00\r\n").is_err());
    }

    #[test]
    fn url_encoded_names_decode() {
        assert_eq!(url_decode("a%20b%2Fc%zz"), "a b/c%zz");
        assert_eq!(url_decode("%C3%A9"), "\u{e9}");
    }
}
