//! An OpenSSH `known_hosts` file, read one way (`docs/03` §5.1).
//!
//! Plain `host` and `[host]:port` entries become host keys. A hashed entry
//! cannot be turned back into a host, so it is skipped and counted. Lines with
//! `@cert-authority` or `@revoked` are skipped with a warning, and so are
//! wildcard patterns. Nothing here opens a file, let alone writes one.

use std::collections::HashSet;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};

/// One host key to trust, for one host and port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownHostKey {
    /// The host, lower-cased.
    pub host: String,
    /// The SSH port: 22 unless the entry is `[host]:port`.
    pub port: u16,
    /// The key algorithm, such as `ssh-ed25519`.
    pub key_type: String,
    /// The public key in SSH wire format.
    pub public_key: Vec<u8>,
    /// The key's fingerprint as OpenSSH prints it: `SHA256:` and unpadded base64.
    pub fingerprint: String,
}

/// What a `known_hosts` file holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownHosts {
    /// The keys to trust, each host and key once.
    pub keys: Vec<KnownHostKey>,
    /// Lines whose host is hashed, which were skipped.
    pub hashed: usize,
    /// What else was skipped, one line each.
    pub warnings: Vec<String>,
}

/// Parse the text of a `known_hosts` file.
#[must_use]
pub fn parse_known_hosts(text: &str) -> KnownHosts {
    let mut result = KnownHosts::default();
    let mut seen = HashSet::new();
    let (mut markers, mut wildcards, mut malformed) = (0_usize, 0_usize, 0_usize);
    let mut revoked = 0_usize;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else {
            continue;
        };
        if let Some(marker) = first.strip_prefix('@') {
            if marker.eq_ignore_ascii_case("revoked") {
                revoked += 1;
            } else {
                markers += 1;
            }
            continue;
        }
        let (Some(key_type), Some(encoded)) = (fields.next(), fields.next()) else {
            malformed += 1;
            continue;
        };
        let Some(blob) = key_blob(key_type, encoded) else {
            malformed += 1;
            continue;
        };
        let patterns: Vec<&str> = first
            .split(',')
            .filter(|pattern| !pattern.is_empty())
            .collect();
        if patterns.iter().all(|pattern| pattern.starts_with('|')) && !patterns.is_empty() {
            result.hashed += 1;
            continue;
        }
        for pattern in patterns {
            if pattern.starts_with('|') {
                continue;
            }
            if pattern.contains(['*', '?', '!']) {
                wildcards += 1;
                continue;
            }
            let Some((host, port)) = endpoint(pattern) else {
                malformed += 1;
                continue;
            };
            if seen.insert((host.clone(), port, key_type.to_owned(), blob.clone())) {
                result.keys.push(KnownHostKey {
                    host,
                    port,
                    key_type: key_type.to_owned(),
                    fingerprint: fingerprint(&blob),
                    public_key: blob.clone(),
                });
            }
        }
    }
    let plural =
        |count: usize, what: &str| format!("{count} {what}{}", if count == 1 { "" } else { "s" });
    if markers > 0 {
        result.warnings.push(format!(
            "{} with @cert-authority {} skipped: a certificate authority is not a host key",
            plural(markers, "line"),
            if markers == 1 { "was" } else { "were" },
        ));
    }
    if revoked > 0 {
        result.warnings.push(format!(
            "{} with @revoked {} skipped: a revoked key is never trusted",
            plural(revoked, "line"),
            if revoked == 1 { "was" } else { "were" },
        ));
    }
    if wildcards > 0 {
        result.warnings.push(format!(
            "{} with wildcards or negation {} skipped",
            plural(wildcards, "host pattern"),
            if wildcards == 1 { "was" } else { "were" },
        ));
    }
    if malformed > 0 {
        result
            .warnings
            .push(format!("{} could not be read", plural(malformed, "line")));
    }
    result
}

/// Parse the host keys `NetStacks Terminal` wrote into `~/.ssh/known_hosts`
/// (`docs/11` M2-T17). It wrote `host:port key-type key` lines, which OpenSSH does
/// not read as a host and port; each is read here as `[host]:port`. Every other
/// line, whatever tool wrote it, is left out: the file is shared with other
/// tools and only the old app's own lines are its to import.
#[must_use]
pub fn parse_old_app_known_hosts(text: &str) -> KnownHosts {
    let converted = text
        .lines()
        .filter_map(old_app_line)
        .collect::<Vec<_>>()
        .join("\n");
    parse_known_hosts(&converted)
}

/// `host:port key-type key` as `[host]:port key-type key`, or none for a line of
/// any other shape.
fn old_app_line(line: &str) -> Option<String> {
    let mut fields = line.split_whitespace();
    let first = fields.next()?;
    if first.starts_with(['[', '|', '@', '#']) || first.contains([',', '*', '?', '!']) {
        return None;
    }
    let (host, port) = first.rsplit_once(':')?;
    let port: u16 = port.parse().ok().filter(|port| *port != 0)?;
    if host.is_empty() {
        return None;
    }
    let rest = fields.collect::<Vec<_>>().join(" ");
    Some(format!("[{host}]:{port} {rest}"))
}

/// `host` or `[host]:port`, as a lower-cased host and a port.
fn endpoint(pattern: &str) -> Option<(String, u16)> {
    let (host, port) = if let Some(inner) = pattern.strip_prefix('[') {
        let (host, after) = inner.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(port) => port.parse().ok().filter(|port| *port != 0)?,
            None if after.is_empty() => 22,
            None => return None,
        };
        (host, port)
    } else {
        (pattern, 22)
    };
    (!host.is_empty()).then(|| (host.to_lowercase(), port))
}

/// The key bytes in `encoded`, when they are base64 and name `key_type`.
fn key_blob(key_type: &str, encoded: &str) -> Option<Vec<u8>> {
    let blob = STANDARD.decode(encoded).ok()?;
    let length = usize::try_from(u32::from_be_bytes(blob.get(..4)?.try_into().ok()?)).ok()?;
    (blob.get(4..4_usize.checked_add(length)?)? == key_type.as_bytes()).then_some(blob)
}

fn fingerprint(blob: &[u8]) -> String {
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key blob that names `key_type`, with `body` after it.
    fn blob(key_type: &str, body: &[u8]) -> Vec<u8> {
        let mut bytes = u32::try_from(key_type.len())
            .unwrap()
            .to_be_bytes()
            .to_vec();
        bytes.extend_from_slice(key_type.as_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    fn line(hosts: &str, key_type: &str, body: &[u8]) -> String {
        format!(
            "{hosts} {key_type} {}",
            STANDARD.encode(blob(key_type, body))
        )
    }

    #[test]
    fn the_old_apps_host_port_lines_are_read_and_other_lines_are_left_alone() {
        let text = [
            line("192.0.2.9:22", "ssh-ed25519", b"one"),
            line("core.example.com:2222", "ssh-ed25519", b"two"),
            line("[switch.example.com]:2222", "ssh-ed25519", b"standard"),
            line("plain.example.com", "ssh-ed25519", b"plain"),
            line("|1|abc|def", "ssh-ed25519", b"hashed"),
            line("a.example.com:notaport", "ssh-ed25519", b"bad"),
        ]
        .join("\n");
        let parsed = parse_old_app_known_hosts(&text);
        let endpoints: Vec<(String, u16)> = parsed
            .keys
            .iter()
            .map(|key| (key.host.clone(), key.port))
            .collect();
        assert_eq!(
            endpoints,
            [
                ("192.0.2.9".to_owned(), 22),
                ("core.example.com".to_owned(), 2222)
            ]
        );
        assert_eq!(parsed.hashed, 0);
    }

    #[test]
    fn plain_and_bracketed_hosts_are_read_with_their_ports() {
        let text = [
            "# a comment".to_owned(),
            line("Router.Example.com,192.0.2.1", "ssh-ed25519", b"one"),
            line("[switch.example.com]:2222", "ecdsa-sha2-nistp256", b"two"),
            line("[::1]:22", "ssh-rsa", b"three"),
        ]
        .join("\n");
        let parsed = parse_known_hosts(&text);
        let seen = parsed
            .keys
            .iter()
            .map(|key| (key.host.as_str(), key.port, key.key_type.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            seen,
            vec![
                ("router.example.com", 22, "ssh-ed25519"),
                ("192.0.2.1", 22, "ssh-ed25519"),
                ("switch.example.com", 2222, "ecdsa-sha2-nistp256"),
                ("::1", 22, "ssh-rsa"),
            ]
        );
        assert_eq!(parsed.hashed, 0);
        assert_eq!(parsed.warnings, Vec::<String>::new());
    }

    #[test]
    fn the_fingerprint_is_the_sha256_of_the_blob_in_unpadded_base64() {
        let parsed = parse_known_hosts(&line("h", "ssh-ed25519", b"body"));
        let expected = format!(
            "SHA256:{}",
            STANDARD_NO_PAD.encode(Sha256::digest(blob("ssh-ed25519", b"body")))
        );
        assert_eq!(parsed.keys[0].fingerprint, expected);
        assert_eq!(parsed.keys[0].public_key, blob("ssh-ed25519", b"body"));
    }

    #[test]
    fn hashed_lines_are_skipped_and_counted() {
        let text = [
            line("|1|c2FsdA==|aGFzaA==", "ssh-ed25519", b"a"),
            line("|1|c2FsdDI=|aGFzaDI=", "ssh-rsa", b"b"),
            line("plain.example.com", "ssh-ed25519", b"c"),
        ]
        .join("\n");
        let parsed = parse_known_hosts(&text);
        assert_eq!(parsed.hashed, 2);
        assert_eq!(parsed.keys.len(), 1);
    }

    #[test]
    fn certificate_authority_and_revoked_lines_are_skipped_with_a_warning() {
        let text = [
            format!(
                "@cert-authority *.example.com {}",
                &line("x", "ssh-ed25519", b"ca")[2..]
            ),
            format!(
                "@revoked old.example.com {}",
                &line("x", "ssh-ed25519", b"rv")[2..]
            ),
            line("ok.example.com", "ssh-ed25519", b"ok"),
        ]
        .join("\n");
        let parsed = parse_known_hosts(&text);
        assert_eq!(parsed.keys.len(), 1);
        assert_eq!(parsed.warnings.len(), 2);
        assert!(parsed.warnings[0].contains("@cert-authority"));
        assert!(parsed.warnings[1].contains("@revoked"));
    }

    #[test]
    fn wildcards_malformed_lines_and_repeats_are_handled() {
        let text = [
            line("*.lab,!bad.lab,fixed.lab", "ssh-ed25519", b"w"),
            "short line".to_owned(),
            "h ssh-ed25519 !!!notbase64".to_owned(),
            // The text says one algorithm, the blob another.
            format!("h ssh-rsa {}", STANDARD.encode(blob("ssh-ed25519", b"x"))),
            line("fixed.lab", "ssh-ed25519", b"w"),
        ]
        .join("\n");
        let parsed = parse_known_hosts(&text);
        assert_eq!(parsed.keys.len(), 1, "fixed.lab once");
        assert_eq!(parsed.warnings.len(), 2);
        assert!(parsed.warnings[0].contains("wildcards"));
        assert!(parsed.warnings[1].contains("3 lines could not be read"));
    }

    #[test]
    fn two_keys_of_one_host_are_both_kept() {
        let text = [line("h", "ssh-ed25519", b"a"), line("h", "ssh-rsa", b"b")].join("\n");
        assert_eq!(parse_known_hosts(&text).keys.len(), 2);
    }
}
