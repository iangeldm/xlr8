//! The OpenRouter API key (SPEC 17): kept in the OS keyring (Windows
//! Credential Manager, macOS Keychain, Secret Service on Linux through the
//! pure-Rust `zbus`, no libdbus), service `xlr8`, account `openrouter`.
//! Without a key there, `OPENROUTER_API_KEY` is used.
//!
//! The key is never written to `config.json`, logs or settings exports:
//! [`ApiKey`] prints as `ApiKey(***)`. Keyring calls can block (D-Bus,
//! the OS's credential service), so they run on a worker thread, never on
//! the UI thread.

use std::fmt;

/// Keyring service name.
pub const SERVICE: &str = "xlr8";
/// Keyring account name.
pub const ACCOUNT: &str = "openrouter";
/// The environment fallback.
pub const ENV_VAR: &str = "OPENROUTER_API_KEY";

/// An API key; its `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// `None` for an empty (or blank) key.
    pub fn new(key: &str) -> Option<Self> {
        let key = key.trim();
        (!key.is_empty()).then(|| Self(key.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

/// Where the key in use comes from (Settings shows it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Keyring,
    Environment,
}

impl KeySource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keyring => "Keyring",
            Self::Environment => "Environment",
        }
    }
}

/// What Settings knows about the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyStatus {
    /// A key, and where it comes from.
    Set(KeySource),
    /// No key anywhere.
    Missing,
    /// No usable keyring (no Secret Service, WSL…): only the environment
    /// variable works. `env`: it is set.
    NoKeyring { env: bool },
}

/// Somewhere a key is kept (the OS keyring; a fake one in tests).
pub trait SecretStore {
    /// `Ok(None)`: nothing stored. `Err`: the store cannot be used.
    fn get(&self) -> Result<Option<ApiKey>, String>;
    fn set(&self, key: &ApiKey) -> Result<(), String>;
    /// Removing a missing key is not an error.
    fn delete(&self) -> Result<(), String>;
}

/// The OS keyring.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

impl SecretStore for KeyringStore {
    fn get(&self) -> Result<Option<ApiKey>, String> {
        Ok(crate::vault::get(SERVICE, ACCOUNT)?.and_then(|key| ApiKey::new(&key)))
    }

    fn set(&self, key: &ApiKey) -> Result<(), String> {
        crate::vault::set(SERVICE, ACCOUNT, key.expose())
    }

    fn delete(&self) -> Result<(), String> {
        crate::vault::delete(SERVICE, ACCOUNT)
    }
}

/// The key to use: the keyring's, else `env` (the value of
/// [`ENV_VAR`]); with where it comes from. A keyring that cannot be read
/// falls back to the environment (logged).
pub fn resolve(store: &dyn SecretStore, env: Option<&str>) -> Option<(ApiKey, KeySource)> {
    match store.get() {
        Ok(Some(key)) => return Some((key, KeySource::Keyring)),
        Ok(None) => {}
        Err(err) => log::info!("ai: keyring unavailable ({err}); trying {ENV_VAR}"),
    }
    env.and_then(ApiKey::new)
        .map(|key| (key, KeySource::Environment))
}

/// What Settings shows about the key.
pub fn status(store: &dyn SecretStore, env: Option<&str>) -> KeyStatus {
    let env_set = env.and_then(ApiKey::new).is_some();
    match store.get() {
        Ok(Some(_)) => KeyStatus::Set(KeySource::Keyring),
        Ok(None) if env_set => KeyStatus::Set(KeySource::Environment),
        Ok(None) => KeyStatus::Missing,
        Err(_) => KeyStatus::NoKeyring { env: env_set },
    }
}

/// The environment fallback now.
pub fn env_key() -> Option<String> {
    std::env::var(ENV_VAR).ok()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A store in memory; `broken` fails like a missing Secret Service.
    #[derive(Default)]
    struct FakeStore {
        key: RefCell<Option<ApiKey>>,
        broken: bool,
    }

    impl SecretStore for FakeStore {
        fn get(&self) -> Result<Option<ApiKey>, String> {
            if self.broken {
                return Err("no secret service".to_owned());
            }
            Ok(self.key.borrow().clone())
        }
        fn set(&self, key: &ApiKey) -> Result<(), String> {
            if self.broken {
                return Err("no secret service".to_owned());
            }
            *self.key.borrow_mut() = Some(key.clone());
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            *self.key.borrow_mut() = None;
            Ok(())
        }
    }

    #[test]
    fn keyring_first_then_environment() {
        let store = FakeStore::default();
        assert_eq!(resolve(&store, None), None);
        assert_eq!(status(&store, None), KeyStatus::Missing);

        let (key, source) = resolve(&store, Some(" sk-env ")).expect("env");
        assert_eq!((key.expose(), source), ("sk-env", KeySource::Environment));
        assert_eq!(
            status(&store, Some("sk-env")),
            KeyStatus::Set(KeySource::Environment)
        );

        store
            .set(&ApiKey::new("sk-saved").expect("key"))
            .expect("set");
        let (key, source) = resolve(&store, Some("sk-env")).expect("keyring");
        assert_eq!((key.expose(), source), ("sk-saved", KeySource::Keyring));
        assert_eq!(status(&store, None), KeyStatus::Set(KeySource::Keyring));

        store.delete().expect("delete");
        store.delete().expect("deleting twice is fine");
        assert_eq!(
            resolve(&store, Some("")),
            None,
            "a blank variable is no key"
        );
    }

    #[test]
    fn a_broken_keyring_falls_back_to_the_environment() {
        let store = FakeStore {
            broken: true,
            ..FakeStore::default()
        };
        assert_eq!(status(&store, None), KeyStatus::NoKeyring { env: false });
        assert_eq!(
            status(&store, Some("sk")),
            KeyStatus::NoKeyring { env: true }
        );
        assert_eq!(
            resolve(&store, Some("sk")).map(|(_, s)| s),
            Some(KeySource::Environment)
        );
        assert!(store.set(&ApiKey::new("x").expect("key")).is_err());
    }

    #[test]
    fn the_key_never_prints() {
        let key = ApiKey::new("sk-or-v1-secret").expect("key");
        assert_eq!(format!("{key:?}"), "ApiKey(***)");
        assert!(!format!("{:?}", Some((key, KeySource::Keyring))).contains("secret"));
        assert_eq!(ApiKey::new("   "), None);
        assert_eq!(KeySource::Environment.label(), "Environment");
    }
}
