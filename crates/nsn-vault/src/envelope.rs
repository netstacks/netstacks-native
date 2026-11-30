//! The `vault_meta` CBOR envelope and the `vault_records` binary envelope.

use serde::{Deserialize, Serialize};

use crate::crypto::{KdfParams, NONCE_LEN, TAG_LEN};
use crate::error::{Result, VaultError};

/// The only envelope version this crate writes and reads.
pub(crate) const VERSION: u8 = 1;
/// Algorithm id for XChaCha20-Poly1305 in record envelopes.
const ALG_XCHACHA20POLY1305: u8 = 1;
/// Length of the Argon2 salt in bytes.
pub(crate) const SALT_LEN: usize = 16;
/// Length of the keychain item identifier in bytes.
pub(crate) const KEYCHAIN_ID_LEN: usize = 16;

mod bytes {
    use std::fmt;

    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(value: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(value)
    }

    struct BytesVisitor;

    impl Visitor<'_> for BytesVisitor {
        type Value = Vec<u8>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a byte string")
        }

        fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<Vec<u8>, E> {
            Ok(value.to_vec())
        }

        fn visit_byte_buf<E: de::Error>(self, value: Vec<u8>) -> Result<Vec<u8>, E> {
            Ok(value)
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        deserializer.deserialize_bytes(BytesVisitor)
    }
}

/// `{nonce, ct}`: an AEAD output.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Sealed {
    #[serde(with = "bytes")]
    pub(crate) nonce: Vec<u8>,
    #[serde(with = "bytes")]
    pub(crate) ct: Vec<u8>,
}

/// The stored KDF description.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Kdf {
    pub(crate) alg: String,
    pub(crate) m_kib: u32,
    pub(crate) t: u32,
    pub(crate) p: u32,
    #[serde(with = "bytes")]
    pub(crate) salt: Vec<u8>,
}

impl Kdf {
    pub(crate) fn new(params: KdfParams, salt: [u8; SALT_LEN]) -> Self {
        Self {
            alg: "argon2id".into(),
            m_kib: params.m_kib,
            t: params.t,
            p: params.p,
            salt: salt.to_vec(),
        }
    }

    pub(crate) fn params(&self) -> KdfParams {
        KdfParams {
            m_kib: self.m_kib,
            t: self.t,
            p: self.p,
        }
    }
}

/// One wrapped copy of the VDK.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Wrap {
    pub(crate) by: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub(crate) keychain_id: Option<String>,
    #[serde(with = "bytes")]
    pub(crate) nonce: Vec<u8>,
    #[serde(with = "bytes")]
    pub(crate) ct: Vec<u8>,
}

/// `vault_meta.envelope`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Meta {
    pub(crate) v: u64,
    pub(crate) kdf: Kdf,
    pub(crate) wraps: Vec<Wrap>,
    pub(crate) check: Sealed,
}

impl Meta {
    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        ciborium::into_writer(self, &mut out).map_err(|_| VaultError::Internal)?;
        Ok(out)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        let meta: Self = ciborium::from_reader(bytes).map_err(|_| VaultError::Corrupt)?;
        if meta.v != u64::from(VERSION) {
            return Err(VaultError::UnsupportedVersion { found: meta.v });
        }
        if meta.kdf.alg != "argon2id" {
            return Err(VaultError::Corrupt);
        }
        Ok(meta)
    }

    pub(crate) fn wrap(&self, by: &str) -> Option<&Wrap> {
        self.wraps.iter().find(|wrap| wrap.by == by)
    }
}

/// `u8 version=1 | u8 alg=1 | [u8;24] nonce | ciphertext || tag`.
pub(crate) fn encode_record(nonce: &[u8; NONCE_LEN], ciphertext: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + NONCE_LEN + ciphertext.len());
    out.push(VERSION);
    out.push(ALG_XCHACHA20POLY1305);
    out.extend_from_slice(nonce);
    out.extend_from_slice(ciphertext);
    out
}

/// Split a record envelope into its nonce and ciphertext.
pub(crate) fn decode_record(envelope: &[u8]) -> Result<(&[u8], &[u8])> {
    let [version, alg, rest @ ..] = envelope else {
        return Err(VaultError::Corrupt);
    };
    if *version != VERSION {
        return Err(VaultError::UnsupportedVersion {
            found: u64::from(*version),
        });
    }
    if *alg != ALG_XCHACHA20POLY1305 || rest.len() < NONCE_LEN + TAG_LEN {
        return Err(VaultError::Corrupt);
    }
    Ok(rest.split_at(NONCE_LEN))
}
