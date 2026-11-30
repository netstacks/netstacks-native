//! The master-password policy: 12 characters minimum and the common-password list.

use std::collections::HashSet;
use std::sync::OnceLock;

use zeroize::Zeroize;

use crate::error::WeakPassword;

/// Minimum master-password length in characters.
pub(crate) const MIN_CHARS: usize = 12;

/// The common passwords the controller refuses, one per line, lowercase.
///
/// Copied unchanged from the controller repository (read only):
/// `~/netstacks-enterprise/server/crates/netstacks-auth/data/common-passwords.txt`
/// (the controller's `COMMON_PASSWORDS`, `netstacks_auth::password`).
/// Derivation, recorded there in `docs/netrace/traceability/dependencies.toml`:
/// `SecLists` `xato-net-10-million-passwords-1000000.txt` at revision
/// `e6b76a2dcacb52442672399a549f44947548b30d` (MIT; licence in
/// `data/SecLists-LICENSE`), keeping only entries of 12 or more characters,
/// lowercased, deduplicated, with control-character lines dropped: 46,146
/// entries, SHA-256 `463363d6be260dec0b2bb9cbad7a808811cfadc55436afb245312f3c336528a1`.
const COMMON_PASSWORDS: &str = include_str!("../data/common-passwords.txt");

fn common() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| COMMON_PASSWORDS.lines().collect())
}

/// Apply the creation policy: length, then the common list (case-insensitive).
pub(crate) fn check(password: &str) -> Result<(), WeakPassword> {
    if password.chars().count() < MIN_CHARS {
        return Err(WeakPassword::TooShort);
    }
    let mut folded = password.to_lowercase();
    let is_common = common().contains(folded.as_str());
    folded.zeroize();
    if is_common {
        return Err(WeakPassword::Common);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_matches_the_controller_derivation() {
        assert_eq!(common().len(), 46_146);
        assert!(
            COMMON_PASSWORDS
                .lines()
                .all(|line| line.chars().count() >= MIN_CHARS)
        );
    }

    #[test]
    fn short_and_common_passwords_are_rejected_in_any_case() {
        assert_eq!(check("elevenchars"), Err(WeakPassword::TooShort));
        let sample = COMMON_PASSWORDS.lines().next().unwrap();
        assert_eq!(check(sample), Err(WeakPassword::Common));
        assert_eq!(check(&sample.to_uppercase()), Err(WeakPassword::Common));
        assert_eq!(check("correct horse battery staple 7"), Ok(()));
    }

    #[test]
    fn length_counts_characters_not_bytes() {
        assert_eq!(check("ééééééééééé"), Err(WeakPassword::TooShort));
        assert_eq!(check("éééééééééééé"), Ok(()));
    }
}
