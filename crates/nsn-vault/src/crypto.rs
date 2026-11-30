//! Primitives: key type, random bytes, AEAD sealing, HKDF and Argon2id.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize;

use crate::error::{Result, VaultError};

/// Key, nonce and tag sizes in bytes.
pub(crate) const KEY_LEN: usize = 32;
pub(crate) const NONCE_LEN: usize = 24;
pub(crate) const TAG_LEN: usize = 16;

/// AAD for both password and device wraps of the VDK.
pub(crate) const WRAP_AAD: &[u8] = b"vdk-wrap/v1";
/// AAD for the `check` value.
pub(crate) const CHECK_AAD: &[u8] = b"vault-check/v1";
/// The constant sealed in `check`.
pub(crate) const CHECK_PLAINTEXT: &[u8] = b"netstacks-native vault v1";

/// A 32-byte key that zeroizes on drop. It has no `Debug` and no `Display`.
pub(crate) struct Key([u8; KEY_LEN]);

impl Key {
    pub(crate) fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    pub(crate) fn random() -> Result<Self> {
        Ok(Self(random()?))
    }

    pub(crate) fn from_vec(mut bytes: Vec<u8>) -> Result<Self> {
        let key = <[u8; KEY_LEN]>::try_from(bytes.as_slice()).map_err(|_| VaultError::Corrupt);
        bytes.zeroize();
        key.map(Self)
    }

    pub(crate) fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    pub(crate) fn duplicate(&self) -> Self {
        Self(self.0)
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Fill an array from the OS random number generator.
pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes).map_err(|_| VaultError::Internal)?;
    Ok(bytes)
}

/// Encrypt under a fresh random 24-byte nonce.
pub(crate) fn seal(key: &Key, aad: &[u8], plaintext: &[u8]) -> Result<([u8; NONCE_LEN], Vec<u8>)> {
    let nonce = random::<NONCE_LEN>()?;
    let ciphertext = XChaCha20Poly1305::new_from_slice(key.as_bytes())
        .map_err(|_| VaultError::Internal)?
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| VaultError::Internal)?;
    Ok((nonce, ciphertext))
}

/// Decrypt and authenticate. Any failure is `None`; callers choose the error.
pub(crate) fn open(key: &Key, aad: &[u8], nonce: &[u8], ciphertext: &[u8]) -> Option<Vec<u8>> {
    let nonce = <[u8; NONCE_LEN]>::try_from(nonce).ok()?;
    XChaCha20Poly1305::new_from_slice(key.as_bytes())
        .ok()?
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .ok()
}

/// The per-record key: `HKDF-SHA256(VDK, info = len(kind) || kind || len(record_id) || record_id)`.
///
/// Each field carries a 4-byte big-endian length, so no two `(kind, id)` pairs encode alike.
pub(crate) fn record_key(vdk: &Key, kind: &str, id: &str) -> Result<Key> {
    let mut info = Vec::with_capacity(kind.len() + id.len() + 8);
    push_field(&mut info, kind.as_bytes());
    push_field(&mut info, id.as_bytes());
    let mut output = [0_u8; KEY_LEN];
    Hkdf::<Sha256>::new(None, vdk.as_bytes())
        .expand(&info, &mut output)
        .map_err(|_| VaultError::Internal)?;
    Ok(Key(output))
}

/// The record AAD: `len(kind) || kind || len(record_id) || record_id || revision`, with 4-byte
/// big-endian lengths and the revision as 8 big-endian bytes.
pub(crate) fn record_aad(kind: &str, id: &str, revision: i64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(kind.len() + id.len() + 16);
    push_field(&mut aad, kind.as_bytes());
    push_field(&mut aad, id.as_bytes());
    aad.extend_from_slice(&revision.to_be_bytes());
    aad
}

/// Append a field as its 4-byte big-endian length followed by its bytes.
fn push_field(buffer: &mut Vec<u8>, field: &[u8]) {
    let length = u32::try_from(field.len()).unwrap_or(u32::MAX);
    buffer.extend_from_slice(&length.to_be_bytes());
    buffer.extend_from_slice(field);
}

/// Argon2id cost parameters, stored with the envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Iterations.
    pub t: u32,
    /// Parallel lanes.
    pub p: u32,
}

impl KdfParams {
    /// The product default: 128 MiB, 3 passes, 1 lane (`docs/03` §2.2).
    pub const DEFAULT: Self = Self {
        m_kib: 128 * 1024,
        t: 3,
        p: 1,
    };

    /// Upper bounds accepted from a stored envelope, so a damaged or hostile
    /// file cannot demand unbounded memory or time.
    const MAX_M_KIB: u32 = 1024 * 1024;
    const MAX_T: u32 = 64;
    const MAX_P: u32 = 16;

    pub(crate) fn within_limits(self) -> bool {
        self.m_kib <= Self::MAX_M_KIB && self.t <= Self::MAX_T && self.p <= Self::MAX_P
    }
}

/// Derive `KEK_pw`. This blocks for the duration of the Argon2 run.
pub(crate) fn derive_kek(password: &[u8], salt: &[u8], params: KdfParams) -> Result<Key> {
    if !params.within_limits() {
        return Err(VaultError::Corrupt);
    }
    let argon_params = Params::new(params.m_kib, params.t, params.p, Some(KEY_LEN))
        .map_err(|_| VaultError::Corrupt)?;
    let mut output = [0_u8; KEY_LEN];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params)
        .hash_password_into(password, salt, &mut output)
        .map_err(|_| VaultError::Corrupt)?;
    Ok(Key(output))
}

#[cfg(test)]
impl Key {
    pub(crate) fn raw(&self) -> [u8; KEY_LEN] {
        self.0
    }
}

#[cfg(test)]
mod field_encoding_tests {
    use super::{Key, record_aad, record_key};

    #[test]
    fn shifting_bytes_between_kind_and_id_changes_aad_and_key() {
        assert_ne!(record_aad("ab", "c", 1), record_aad("a", "bc", 1));
        let vdk = Key([7_u8; 32]);
        let left = record_key(&vdk, "ab", "c").unwrap();
        let right = record_key(&vdk, "a", "bc").unwrap();
        assert_ne!(left.as_bytes(), right.as_bytes());
    }
}
