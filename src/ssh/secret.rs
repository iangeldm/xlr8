//! The saved passwords and passphrases of SSH profiles (SPEC 36): the OS
//! keyring, service `xlr8-ssh`, accounts `password:<profile>` and
//! `passphrase:<profile>`.
//!
//! Keyring calls can block: never call these on the UI thread.

use std::fmt;

/// Keyring service of the SSH secrets.
pub const SERVICE: &str = "xlr8-ssh";

/// Which secret of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    Password,
    Passphrase,
}

impl SecretKind {
    pub const ALL: [Self; 2] = [Self::Password, Self::Passphrase];

    pub fn account(self, profile: &str) -> String {
        let kind = match self {
            Self::Password => "password",
            Self::Passphrase => "passphrase",
        };
        format!("{kind}:{profile}")
    }
}

/// A secret: zeroed when dropped, never printed.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Overwrites the bytes with zeros.
    pub fn wipe(&mut self) {
        for byte in &mut self.0 {
            // SAFETY: a valid, aligned `u8` of the vector. Volatile so the
            // compiler does not drop the write before the free.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        self.wipe();
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

fn entry(profile: &str, kind: SecretKind) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &kind.account(profile)).map_err(|err| err.to_string())
}

/// `Ok(None)`: nothing stored. `Err`: the keyring cannot be used.
pub fn load(profile: &str, kind: SecretKind) -> Result<Option<SecretBytes>, String> {
    match entry(profile, kind)?.get_password() {
        Ok(secret) => Ok(Some(SecretBytes::new(secret.into_bytes()))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

pub fn store(profile: &str, kind: SecretKind, secret: &SecretBytes) -> Result<(), String> {
    let text = std::str::from_utf8(secret.expose()).map_err(|_| "not UTF-8".to_owned())?;
    entry(profile, kind)?
        .set_password(text)
        .map_err(|err| err.to_string())
}

/// Removing a missing secret is not an error.
pub fn delete(profile: &str, kind: SecretKind) -> Result<(), String> {
    match entry(profile, kind)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// Removes both secrets of `profile`.
pub fn delete_all(profile: &str) -> Result<(), String> {
    for kind in SecretKind::ALL {
        delete(profile, kind)?;
    }
    Ok(())
}

/// Moves the secrets of a renamed profile.
pub fn rename(old: &str, new: &str) -> Result<(), String> {
    for kind in SecretKind::ALL {
        if let Some(secret) = load(old, kind)? {
            store(new, kind, &secret)?;
            delete(old, kind)?;
        }
    }
    Ok(())
}

/// Why the keyring cannot be used (no Secret Service, WSL…); `None` if it
/// can.
pub fn unavailable() -> Option<String> {
    load("xlr8-probe", SecretKind::Password).err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_print_and_are_wiped() {
        let mut secret = SecretBytes::new(b"hunter2".to_vec());
        assert_eq!(format!("{secret:?}"), "***");
        secret.wipe();
        assert_eq!(secret.expose(), [0; 7]);
    }

    #[test]
    fn accounts_are_per_profile() {
        assert_eq!(SecretKind::Password.account("api"), "password:api");
        assert_eq!(SecretKind::Passphrase.account("api"), "passphrase:api");
    }
}
