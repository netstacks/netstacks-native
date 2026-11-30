//! OpenSSH "randomart" for a host key, drawn exactly as `ssh-keygen -lv` draws it.

use nsn_core::HostKeyFingerprint;
use russh::keys::ssh_key::{Algorithm, EcdsaCurve, Fingerprint, PublicKey, public::KeyData};

/// The randomart box for a presented host key, or `None` when the fingerprint is not a
/// `SHA256:` fingerprint.
///
/// The picture is derived from the fingerprint text the modal also shows, so the two
/// can never disagree. `key_type` and `public_key` (the SSH wire encoding) only
/// supply the header, such as `[ED25519 256]`; a key that does not parse gets its
/// algorithm name there instead.
#[must_use]
pub fn randomart(
    fingerprint: &HostKeyFingerprint,
    key_type: &str,
    public_key: &[u8],
) -> Option<String> {
    let digest = fingerprint.as_str().parse::<Fingerprint>().ok()?;
    if !digest.is_sha256() {
        return None;
    }
    let header = PublicKey::from_bytes(public_key)
        .ok()
        .and_then(|key| header_for(&key))
        .unwrap_or_else(|| format!("[{}]", key_type.to_uppercase()));
    Some(digest.to_randomart(&header))
}

/// The `[TYPE BITS]` header OpenSSH prints, for the key types it sizes.
fn header_for(key: &PublicKey) -> Option<String> {
    let (name, bits) = match (key.algorithm(), key.key_data()) {
        (Algorithm::Ed25519, _) => ("ED25519", 256),
        (Algorithm::Ecdsa { curve }, _) => (
            "ECDSA",
            match curve {
                EcdsaCurve::NistP256 => 256,
                EcdsaCurve::NistP384 => 384,
                EcdsaCurve::NistP521 => 521,
            },
        ),
        (Algorithm::Rsa { .. }, KeyData::Rsa(rsa)) => {
            let modulus = rsa.n().as_positive_bytes()?;
            let first = *modulus.first()?;
            let bits = modulus.len() * 8 - usize::try_from(first.leading_zeros()).ok()?;
            ("RSA", bits)
        }
        _ => return None,
    };
    Some(format!("[{name} {bits}]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode standard base64 without padding, enough for the fixtures below.
    fn blob(base64: &str) -> Vec<u8> {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        let mut buffer = 0_u32;
        let mut bits = 0;
        for byte in base64.bytes().filter(|byte| *byte != b'=') {
            let value = ALPHABET
                .iter()
                .position(|candidate| *candidate == byte)
                .expect("base64 alphabet");
            buffer = (buffer << 6) | u32::try_from(value).expect("six bits");
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(u8::try_from((buffer >> bits) & 0xff).expect("a byte"));
            }
        }
        out
    }

    const ED25519_ART: &str = "\
+--[ED25519 256]--+
|         +**+o.  |
|        . o=O=   |
|          o+**.  |
|         o.+o..  |
|        Sooo     |
|       .o.*      |
|      .* O .     |
|     .E O * .    |
|     oo*.+ o     |
+----[SHA256]-----+";

    const ECDSA_ART: &str = "\
+---[ECDSA 256]---+
| .E=o*oo         |
|..=o* O          |
|.ooo.@ .         |
|. +oO.o          |
| o Bo=.oS        |
|..=.o +..        |
|+. + o .         |
|.o  = .          |
|  oo o.          |
+----[SHA256]-----+";

    const RSA_ART: &str = "\
+---[RSA 2048]----+
|        *+E      |
|       +.*..     |
|      = o.+      |
|     . = =.      |
|      o S  .  .  |
|       + =..o  o |
|        o+=..o. .|
|       oo+++oo+. |
|     .o.o++o+*=o.|
+----[SHA256]-----+";

    #[test]
    fn ed25519_matches_ssh_keygen() {
        let key = blob("AAAAC3NzaC1lZDI1NTE5AAAAIIsfoHGGvNfLgsWJdbSVF3pKaaCrtkfFbfYGq7u6Ruei");
        let fingerprint =
            HostKeyFingerprint::new("SHA256:x3HBUFkKwT163DAjWN8Ct6Lq5nOdgtPY5hN/QsZ46YI");
        assert_eq!(
            randomart(&fingerprint, "ssh-ed25519", &key).as_deref(),
            Some(ED25519_ART)
        );
    }

    #[test]
    fn ecdsa_matches_ssh_keygen() {
        let key = blob(
            "AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBP1fcG9iiVxSKU9vOJ3ul3V9mIjCMA8dLfqVzzQGTTrBep7mVIoWK6xMxQgKjYACmTtx8P1gcXT3VMsWsnfaEh8=",
        );
        let fingerprint =
            HostKeyFingerprint::new("SHA256:gkY4FXw8ZpGEh5sy9Jo2nwopf+1CzdPAkuYBrgHdg2E");
        assert_eq!(
            randomart(&fingerprint, "ecdsa-sha2-nistp256", &key).as_deref(),
            Some(ECDSA_ART)
        );
    }

    #[test]
    fn rsa_matches_ssh_keygen_including_the_key_size() {
        let key = blob(
            "AAAAB3NzaC1yc2EAAAADAQABAAABAQDH9o7JOeMr4ze5GMDsh0F3pxpMFFxyzlkdFD3ssX8vyNhaX96AWR2c3om2UTEVur86YMhrQZYqI5bKdh2TFWJxdFADRnuFVmTk/dV8lqr6u5/1s0wEBqJft7ANhc0CWQyjr+CCVJGRByODythaOv1q4R0U9CCrdcw1PpwIGDw8iawqWsTZfw6HaHkRJmcLhPkbvDnTC8bKuCIdIMDiw1DYFGV+L2c2DRftyfvcjWLz7/yzvVpjMk89qUopo6rUq/34Vwetf1of7u4I5FzXhpk4GHoYsndyWKVtpf3Qb5l1Ob+XK+/ejX91ErJmGBKGvSbjhwypoa8Ii2dLFMbKvcjh",
        );
        let fingerprint =
            HostKeyFingerprint::new("SHA256:QpM/D1kypI/Prt7d/QTrYyBuzpJ976aEbG8BhDExTx4");
        assert_eq!(
            randomart(&fingerprint, "ssh-rsa", &key).as_deref(),
            Some(RSA_ART)
        );
    }

    #[test]
    fn an_unparsable_key_still_draws_with_the_algorithm_name() {
        let fingerprint =
            HostKeyFingerprint::new("SHA256:x3HBUFkKwT163DAjWN8Ct6Lq5nOdgtPY5hN/QsZ46YI");
        let art = randomart(&fingerprint, "ssh-ed25519", &[1, 2, 3]).expect("art");
        assert!(art.starts_with("+--[SSH-ED25519]--+"), "{art}");
        assert_eq!(art.lines().count(), 11);
    }

    #[test]
    fn a_fingerprint_that_is_not_sha256_has_no_art() {
        let fingerprint = HostKeyFingerprint::new("not a fingerprint");
        assert_eq!(randomart(&fingerprint, "ssh-ed25519", &[]), None);
    }
}
