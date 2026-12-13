//! The old `NetStacks Terminal` vault format, read one way (`docs/03` §2.6).
//!
//! The old app kept no vault file: its blobs sit in `netstacks.db`. Each blob is
//! `salt[32] || nonce[12] || AES-256-GCM(ciphertext || tag[16])` with no AAD. The
//! key is Argon2id (version 0x13, m = 19456 KiB, t = 2, p = 1, 32-byte output)
//! over the raw password bytes and that blob's salt. The parameters are stated
//! here, not taken from a library default. Nothing is ever written in this
//! format.

use std::collections::HashMap;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use nsn_core::Secret;
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

/// Salt, nonce and tag sizes of a blob, and the key size, in bytes.
const SALT_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const KEY_LEN: usize = 32;

/// The old app's Argon2id cost: 19 MiB, two passes, one lane.
const M_KIB: u32 = 19_456;
const T: u32 = 2;
const P: u32 = 1;

/// What `vault_config.verification_data` decrypts to.
const VERIFICATION: &[u8] = b"COCKPIT_VAULT_OK";

/// Why an old blob could not be read. No variant carries secret material.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum OldVaultError {
    /// The blob is shorter than a salt, a nonce and a tag.
    #[error("the old vault blob is malformed")]
    Malformed,
    /// The master password does not open the vault.
    #[error("the old master password is wrong")]
    PasswordWrong,
    /// The blob did not authenticate under the key of a password that opened the vault.
    #[error("an old vault blob could not be decrypted")]
    Undecryptable,
}

/// The old master password and the keys derived from it, one per salt.
///
/// Argon2 is slow and the old app used one salt for everything, so the key of a
/// salt is derived once. It blocks the calling thread: run it on a blocking
/// pool. The keys and the password zeroize on drop.
pub struct OldVault {
    password: Zeroizing<Vec<u8>>,
    keys: HashMap<[u8; SALT_LEN], Zeroizing<[u8; KEY_LEN]>>,
}

impl OldVault {
    /// A reader for the old master `password`.
    #[must_use]
    pub fn new(password: &Secret<String>) -> Self {
        Self {
            password: Zeroizing::new(password.expose_secret().as_bytes().to_vec()),
            keys: HashMap::new(),
        }
    }

    /// Check the password against `vault_config.verification_data`.
    ///
    /// # Errors
    /// [`OldVaultError::PasswordWrong`] when it does not open the blob (a wrong
    /// password and a damaged blob look the same), [`OldVaultError::Malformed`]
    /// when the blob is too short to be one.
    pub fn verify(&mut self, verification_data: &[u8]) -> Result<(), OldVaultError> {
        let plain = self.open(verification_data).map_err(|error| match error {
            OldVaultError::Undecryptable => OldVaultError::PasswordWrong,
            other => other,
        })?;
        if plain.as_slice() == VERIFICATION {
            Ok(())
        } else {
            Err(OldVaultError::PasswordWrong)
        }
    }

    /// Decrypt one blob.
    ///
    /// # Errors
    /// [`OldVaultError::Malformed`] for a blob too short to be one,
    /// [`OldVaultError::Undecryptable`] when it does not authenticate.
    pub fn decrypt(&mut self, blob: &[u8]) -> Result<Secret<Vec<u8>>, OldVaultError> {
        self.open(blob)
            .map(|mut plain| Secret::new(std::mem::take(&mut *plain)))
    }

    /// Decrypt one blob that holds UTF-8 text.
    ///
    /// # Errors
    /// As [`OldVault::decrypt`]; text that is not UTF-8 is
    /// [`OldVaultError::Undecryptable`].
    pub fn decrypt_text(&mut self, blob: &[u8]) -> Result<Secret<String>, OldVaultError> {
        let mut plain = self.open(blob)?;
        String::from_utf8(std::mem::take(&mut *plain))
            .map(Secret::new)
            .map_err(|error| {
                let mut rejected = error.into_bytes();
                rejected.zeroize();
                OldVaultError::Undecryptable
            })
    }

    fn open(&mut self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, OldVaultError> {
        if blob.len() < SALT_LEN + NONCE_LEN + TAG_LEN {
            return Err(OldVaultError::Malformed);
        }
        let (salt, rest) = blob.split_at(SALT_LEN);
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        let mut salt_bytes = [0_u8; SALT_LEN];
        salt_bytes.copy_from_slice(salt);
        let key = self.key_for(salt_bytes)?;
        let cipher =
            Aes256Gcm::new_from_slice(key.as_slice()).map_err(|_| OldVaultError::Undecryptable)?;
        let plain = cipher
            .decrypt(
                &Nonce::try_from(nonce).map_err(|_| OldVaultError::Malformed)?,
                sealed,
            )
            .map_err(|_| OldVaultError::Undecryptable)?;
        Ok(Zeroizing::new(plain))
    }

    fn key_for(
        &mut self,
        salt: [u8; SALT_LEN],
    ) -> Result<&Zeroizing<[u8; KEY_LEN]>, OldVaultError> {
        if !self.keys.contains_key(&salt) {
            let params = Params::new(M_KIB, T, P, Some(KEY_LEN))
                .map_err(|_| OldVaultError::Undecryptable)?;
            let mut key = Zeroizing::new([0_u8; KEY_LEN]);
            Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
                .hash_password_into(&self.password, &salt, key.as_mut_slice())
                .map_err(|_| OldVaultError::Undecryptable)?;
            self.keys.insert(salt, key);
        }
        self.keys.get(&salt).ok_or(OldVaultError::Undecryptable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "old-master-password-2026";

    /// Seal `plain` the way the old app did, with the parameters spelled out.
    fn seal(password: &str, salt: [u8; SALT_LEN], nonce: [u8; NONCE_LEN], plain: &[u8]) -> Vec<u8> {
        let mut key = [0_u8; KEY_LEN];
        Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(19_456, 2, 1, Some(32)).unwrap(),
        )
        .hash_password_into(password.as_bytes(), &salt, &mut key)
        .unwrap();
        let sealed = Aes256Gcm::new_from_slice(&key)
            .unwrap()
            .encrypt(&Nonce::from(nonce), plain)
            .unwrap();
        [salt.as_slice(), nonce.as_slice(), sealed.as_slice()].concat()
    }

    fn secret(text: &str) -> Secret<String> {
        Secret::new(text.to_owned())
    }

    #[test]
    fn a_blob_sealed_the_old_way_opens_and_the_verification_value_checks() {
        let mut vault = OldVault::new(&secret(PASSWORD));
        let blob = seal(PASSWORD, [7; 32], [1; 12], b"OLDSECRET-test");
        assert_eq!(
            vault.decrypt(&blob).unwrap().expose_secret().as_slice(),
            b"OLDSECRET-test"
        );
        assert_eq!(
            vault.decrypt_text(&blob).unwrap().expose_secret(),
            "OLDSECRET-test"
        );
        let verification = seal(PASSWORD, [7; 32], [2; 12], b"COCKPIT_VAULT_OK");
        assert_eq!(vault.verify(&verification), Ok(()));
    }

    #[test]
    fn each_blob_uses_its_own_salt() {
        let mut vault = OldVault::new(&secret(PASSWORD));
        let first = seal(PASSWORD, [1; 32], [3; 12], b"one");
        let second = seal(PASSWORD, [2; 32], [4; 12], b"two");
        assert_eq!(
            vault.decrypt(&first).unwrap().expose_secret().as_slice(),
            b"one"
        );
        assert_eq!(
            vault.decrypt(&second).unwrap().expose_secret().as_slice(),
            b"two"
        );
        assert_eq!(vault.keys.len(), 2);
    }

    #[test]
    fn a_wrong_password_fails_verification_and_decryption() {
        let verification = seal(PASSWORD, [7; 32], [2; 12], b"COCKPIT_VAULT_OK");
        let mut vault = OldVault::new(&secret("not-the-old-password"));
        assert_eq!(
            vault.verify(&verification),
            Err(OldVaultError::PasswordWrong)
        );
        assert_eq!(
            vault.decrypt(&verification).err(),
            Some(OldVaultError::Undecryptable)
        );
    }

    #[test]
    fn a_value_that_is_not_the_verification_string_is_a_wrong_password() {
        let other = seal(PASSWORD, [7; 32], [2; 12], b"something else");
        let mut vault = OldVault::new(&secret(PASSWORD));
        assert_eq!(vault.verify(&other), Err(OldVaultError::PasswordWrong));
    }

    #[test]
    fn short_damaged_and_non_text_blobs_are_refused() {
        let mut vault = OldVault::new(&secret(PASSWORD));
        assert_eq!(
            vault.decrypt(&[0; 59]).err(),
            Some(OldVaultError::Malformed)
        );
        let mut damaged = seal(PASSWORD, [7; 32], [2; 12], b"payload");
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        assert_eq!(
            vault.decrypt(&damaged).err(),
            Some(OldVaultError::Undecryptable)
        );
        let binary = seal(PASSWORD, [7; 32], [5; 12], &[0xff, 0xfe]);
        assert_eq!(
            vault.decrypt_text(&binary).err(),
            Some(OldVaultError::Undecryptable)
        );
    }

    #[test]
    fn errors_never_show_the_password() {
        for error in [
            OldVaultError::Malformed,
            OldVaultError::PasswordWrong,
            OldVaultError::Undecryptable,
        ] {
            assert!(!format!("{error} {error:?}").contains(PASSWORD));
        }
    }
}
