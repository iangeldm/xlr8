//! Saved PostgreSQL passwords (SPEC 37): the OS keyring, service `xlr8-sql`,
//! account `password:<connection id>`.
//!
//! Keyring calls can block: never call these on the UI thread.

pub use crate::ssh::secret::SecretBytes;

pub const SERVICE: &str = "xlr8-sql";

pub fn account(id: &str) -> String {
    format!("password:{id}")
}

fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &account(id)).map_err(|err| err.to_string())
}

/// `Ok(None)`: nothing stored. `Err`: the keyring cannot be used.
pub fn load(id: &str) -> Result<Option<SecretBytes>, String> {
    match entry(id)?.get_password() {
        Ok(secret) => Ok(Some(SecretBytes::new(secret.into_bytes()))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

pub fn store(id: &str, secret: &SecretBytes) -> Result<(), String> {
    let text = std::str::from_utf8(secret.expose()).map_err(|_| "not UTF-8".to_owned())?;
    entry(id)?.set_password(text).map_err(|err| err.to_string())
}

/// Removing a missing secret is not an error.
pub fn delete(id: &str) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_follow_the_id_not_the_name() {
        assert_eq!(account("0123456789abcdef"), "password:0123456789abcdef");
    }
}
