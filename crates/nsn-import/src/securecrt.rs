//! The `SecureCRT` (`VanDyke`) XML export: the `Sessions` key holds folders and
//! sessions as nested `<key>` elements.
//!
//! A session is a key with `Is Session` = 1. Its `Hostname`, `Protocol Name` and
//! the hex `[SSH2] Port` or `[Telnet] Port` are read. Nothing else is: a
//! password in the file is never looked at.

use roxmltree::{Document, Node};

use crate::model::{ImportError, ImportSession, Preview, Target};

/// Parse the XML text of a `SecureCRT` export.
///
/// # Errors
///
/// The text is not XML, or has no `Sessions` key.
pub fn parse_securecrt(text: &str) -> Result<Preview, ImportError> {
    let document = Document::parse(text)
        .map_err(|error| ImportError(format!("not a SecureCRT export: {error}")))?;
    let root = document
        .descendants()
        .find(|node| is_key(*node) && node.attribute("name") == Some("Sessions"))
        .ok_or_else(|| {
            ImportError(
                "not a SecureCRT export: it has no \"Sessions\" key (use Export in SecureCRT's Session Manager)"
                    .to_owned(),
            )
        })?;
    let mut preview = Preview::default();
    walk(root, &mut Vec::new(), &mut preview);
    Ok(preview)
}

fn is_key(node: Node<'_, '_>) -> bool {
    node.is_element() && node.tag_name().name() == "key"
}

/// The text of the child `<kind name="name">`.
fn value<'a>(node: Node<'a, '_>, kind: &str, name: &str) -> Option<&'a str> {
    node.children()
        .find(|child| {
            child.is_element()
                && child.tag_name().name() == kind
                && child.attribute("name") == Some(name)
        })
        .and_then(|child| child.text())
        .map(str::trim)
}

fn dword(node: Node<'_, '_>, name: &str) -> Option<u32> {
    value(node, "dword", name).and_then(|text| u32::from_str_radix(text, 16).ok())
}

fn walk(parent: Node<'_, '_>, path: &mut Vec<String>, preview: &mut Preview) {
    for child in parent.children().filter(|child| is_key(*child)) {
        let Some(name) = child.attribute("name").filter(|name| !name.is_empty()) else {
            continue;
        };
        if dword(child, "Is Session") == Some(1) {
            session(child, name, path, preview);
        } else if child.children().any(is_key) {
            path.push(name.to_owned());
            walk(child, path, preview);
            path.pop();
        }
        // A key that is neither is one of SecureCRT's own settings keys.
    }
}

fn session(node: Node<'_, '_>, name: &str, path: &[String], preview: &mut Preview) {
    let label = path
        .iter()
        .map(String::as_str)
        .chain([name])
        .collect::<Vec<_>>()
        .join("/");
    let Some(host) = value(node, "string", "Hostname").filter(|host| !host.is_empty()) else {
        preview.warnings.push(format!(
            "Session \"{label}\" was skipped: it has no hostname"
        ));
        return;
    };
    let protocol = value(node, "string", "Protocol Name").unwrap_or("SSH2");
    let lowered = protocol.to_lowercase();
    let (telnet, port_name, default_port) = if lowered.contains("telnet") {
        (true, "[Telnet] Port", 23)
    } else if lowered.contains("ssh") {
        (false, "[SSH2] Port", 22)
    } else {
        preview.warnings.push(format!(
            "Session \"{label}\" was skipped: its protocol \"{protocol}\" is not SSH or Telnet"
        ));
        return;
    };
    let mut warnings = Vec::new();
    let port = match dword(node, port_name) {
        None => default_port,
        Some(port) => u16::try_from(port)
            .ok()
            .filter(|port| *port != 0)
            .unwrap_or_else(|| {
                warnings.push(format!(
                    "the port {port} is not 1 to 65535, so {default_port} was used"
                ));
                default_port
            }),
    };
    let host = host.to_owned();
    preview.sessions.push(ImportSession {
        name: name.to_owned(),
        folder: path.to_vec(),
        target: if telnet {
            Target::Telnet { host, port }
        } else {
            Target::Ssh { host, port }
        },
        jump: None,
        warnings,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<VanDyke version="3.0">
  <key name="Sessions">
    <key name="Lab">
      <key name="Core">
        <key name="core1">
          <dword name="Is Session">00000001</dword>
          <string name="Hostname">10.0.0.1</string>
          <string name="Protocol Name">SSH2</string>
          <dword name="[SSH2] Port">000008ae</dword>
          <string name="Password V2">02:never-read</string>
        </key>
        <key name="core2">
          <dword name="Is Session">1</dword>
          <string name="Hostname">10.0.0.2</string>
          <string name="Protocol Name">Telnet</string>
          <dword name="[Telnet] Port">00000017</dword>
        </key>
      </key>
      <key name="no-host">
        <dword name="Is Session">00000001</dword>
        <string name="Protocol Name">SSH2</string>
      </key>
    </key>
    <key name="root-session">
      <dword name="Is Session">00000001</dword>
      <string name="Hostname">192.0.2.9</string>
      <string name="Protocol Name">SSH2</string>
    </key>
    <key name="serial-thing">
      <dword name="Is Session">00000001</dword>
      <string name="Hostname">x</string>
      <string name="Protocol Name">Serial</string>
    </key>
    <key name="Default"><string name="Color Scheme">Traditional</string></key>
  </key>
</VanDyke>"#;

    #[test]
    fn nested_folders_ports_and_protocols_are_read() {
        let preview = parse_securecrt(EXPORT).expect("parses");
        let described = preview
            .sessions
            .iter()
            .map(|session| {
                (
                    session.folder.join("/"),
                    session.name.clone(),
                    session.target.describe(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            described,
            vec![
                (
                    "Lab/Core".to_owned(),
                    "core1".to_owned(),
                    "ssh 10.0.0.1:2222".to_owned()
                ),
                (
                    "Lab/Core".to_owned(),
                    "core2".to_owned(),
                    "telnet 10.0.0.2:23".to_owned()
                ),
                (
                    String::new(),
                    "root-session".to_owned(),
                    "ssh 192.0.2.9:22".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_session_without_a_hostname_or_with_another_protocol_is_a_warning() {
        let preview = parse_securecrt(EXPORT).expect("parses");
        assert_eq!(preview.warnings.len(), 2);
        assert!(preview.warnings[0].contains("Lab/no-host"));
        assert!(preview.warnings[0].contains("no hostname"));
        assert!(preview.warnings[1].contains("Serial"));
    }

    #[test]
    fn a_password_is_never_in_the_preview() {
        let preview = parse_securecrt(EXPORT).expect("parses");
        assert!(!format!("{preview:?}").contains("never-read"));
    }

    #[test]
    fn a_port_out_of_range_falls_back_with_a_warning() {
        let xml = r#"<VanDyke><key name="Sessions"><key name="a">
            <dword name="Is Session">1</dword><string name="Hostname">h</string>
            <dword name="[SSH2] Port">00010000</dword></key></key></VanDyke>"#;
        let preview = parse_securecrt(xml).expect("parses");
        assert_eq!(preview.sessions[0].target.describe(), "ssh h:22");
        assert_eq!(preview.sessions[0].warnings.len(), 1);
    }

    #[test]
    fn text_that_is_not_an_export_is_an_error() {
        assert!(parse_securecrt("not xml").is_err());
        assert!(
            parse_securecrt("<VanDyke><key name=\"Other\"/></VanDyke>")
                .unwrap_err()
                .0
                .contains("Sessions")
        );
    }
}
