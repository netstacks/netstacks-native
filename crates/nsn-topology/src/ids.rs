//! Stable identifiers: `ns-dev-<uuid>` and `ns-link-<uuid>`.

use std::collections::BTreeSet;

/// Prefix of a device id.
pub const DEVICE_PREFIX: &str = "ns-dev-";
/// Prefix of a link id.
pub const LINK_PREFIX: &str = "ns-link-";

/// Lower-case hexadecimal text of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// A random version-4 UUID in its canonical text form.
fn uuid_v4() -> String {
    let mut bytes = [0_u8; 16];
    // The operating system's random source does not fail on a running desktop;
    // if it somehow does, a time-seeded fallback keeps ids unique within a file
    // because `mint` still checks every id ever written.
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        bytes = nanos.to_le_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex(&bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// Make an id with `prefix` that is not in `taken`. An id once written is
/// never reused: `taken` is every id the file has ever held.
pub(crate) fn mint(prefix: &str, taken: &BTreeSet<String>) -> String {
    loop {
        let id = format!("{prefix}{}", uuid_v4());
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// Whether `id` has the shape of a `NetStacks` device id.
#[must_use]
pub fn is_device_id(id: &str) -> bool {
    id.starts_with(DEVICE_PREFIX) && id.len() > DEVICE_PREFIX.len()
}

/// Whether `id` has the shape of a `NetStacks` link id.
#[must_use]
pub fn is_link_id(id: &str) -> bool {
    id.starts_with(LINK_PREFIX) && id.len() > LINK_PREFIX.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_have_the_documented_shape() {
        let id = mint(DEVICE_PREFIX, &BTreeSet::new());
        assert!(is_device_id(&id));
        let uuid = &id[DEVICE_PREFIX.len()..];
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.as_bytes()[14], b'4');
        assert!(matches!(uuid.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        assert!(!is_link_id(&id));
    }

    #[test]
    fn minted_ids_are_distinct() {
        let mut taken = BTreeSet::new();
        for _ in 0..200 {
            assert!(taken.insert(mint(LINK_PREFIX, &taken)));
        }
    }
}
