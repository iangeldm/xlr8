//! Secrets (SPEC 28): the OS keyring, service `xlr8`, accounts
//! `api/<project>/<scope>/<name>`. Without a keyring they are kept only in
//! memory until xlr8 closes; they are never written to a file. Keyring calls
//! can block, so callers are worker threads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::model::{ApiProject, Auth, Item};
use super::vars::{PROJECT_SCOPE, env_scope, variable_account};
use crate::ai::secret::SERVICE;

/// The toast when a secret could not be stored.
pub const NO_KEYRING: &str = "Keyring unavailable: the secret will be lost when xlr8 closes";

/// Somewhere secrets are kept; a fake one in tests.
pub trait Vault: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    /// Removing a missing secret is not an error.
    fn delete(&self, account: &str) -> Result<(), String>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Keyring;

impl Keyring {
    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, account).map_err(|err| err.to_string())
    }
}

impl Vault for Keyring {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match Self::entry(account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        Self::entry(account)?
            .set_password(secret)
            .map_err(|err| err.to_string())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

/// Secrets the keyring refused. They outlive the client's state: closing the
/// API panel must not lose them.
static SESSION: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn session<T>(f: impl FnOnce(&mut HashMap<String, String>) -> T) -> T {
    let mut slot = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    f(slot.get_or_insert_with(HashMap::new))
}

#[derive(Clone)]
pub struct Secrets(Arc<dyn Vault>);

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets")
    }
}

impl Default for Secrets {
    fn default() -> Self {
        Self::new(Keyring)
    }
}

impl Secrets {
    pub fn new(vault: impl Vault + 'static) -> Self {
        Self(Arc::new(vault))
    }

    pub fn get(&self, account: &str) -> Option<String> {
        if let Some(secret) = session(|m| m.get(account).cloned()) {
            return Some(secret);
        }
        self.0.get(account).unwrap_or_else(|err| {
            log::warn!("api: keyring unavailable: {err}");
            None
        })
    }

    /// `false`: kept in memory only.
    pub fn set(&self, account: &str, secret: &str) -> bool {
        match self.0.set(account, secret) {
            Ok(()) => {
                session(|m| m.remove(account));
                true
            }
            Err(err) => {
                log::warn!("api: cannot store a secret: {err}");
                session(|m| m.insert(account.to_owned(), secret.to_owned()));
                false
            }
        }
    }

    pub fn delete(&self, account: &str) {
        session(|m| m.remove(account));
        if let Err(err) = self.0.delete(account) {
            log::warn!("api: cannot delete a secret: {err}");
        }
    }
}

pub fn auth_account(project: &str, owner: &str, field: &str) -> String {
    format!("api/{project}/auth:{owner}/{field}")
}

pub fn proxy_account(project: &str) -> String {
    format!("api/{project}/proxy/password")
}

/// Every account a project can own, to delete them with it.
pub fn accounts(project: &ApiProject) -> Vec<String> {
    fn auth(out: &mut Vec<String>, project: &str, owner: &str, auth: &Auth) {
        if let Some(field) = auth.secret_field() {
            out.push(auth_account(project, owner, field));
        }
    }
    fn walk(out: &mut Vec<String>, project: &str, items: &[Item]) {
        for item in items {
            match item {
                Item::Folder {
                    id,
                    auth: own,
                    items,
                    ..
                } => {
                    auth(out, project, id, own);
                    walk(out, project, items);
                }
                Item::Endpoint(e) => auth(out, project, &e.id, &e.auth),
            }
        }
    }
    let id = &project.id;
    let mut out = Vec::new();
    auth(&mut out, id, id, &project.auth);
    walk(&mut out, id, &project.items);
    let scopes = project
        .environments
        .iter()
        .map(|e| (env_scope(&e.id), &e.variables))
        .chain([(PROJECT_SCOPE.to_owned(), &project.variables)]);
    for (scope, variables) in scopes {
        for v in variables.iter().filter(|v| v.secret) {
            out.push(variable_account(id, &scope, &v.name));
        }
    }
    if project.proxy.as_ref().is_some_and(|p| p.username.is_some()) {
        out.push(proxy_account(id));
    }
    out
}

/// A vault in memory; `broken` fails like a missing Secret Service.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct FakeVault {
    pub entries: Mutex<HashMap<String, String>>,
    pub broken: bool,
}

#[cfg(test)]
impl Vault for FakeVault {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        if self.broken {
            return Err("no secret service".to_owned());
        }
        Ok(self.entries.lock().expect("lock").get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        if self.broken {
            return Err("no secret service".to_owned());
        }
        self.entries
            .lock()
            .expect("lock")
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.entries.lock().expect("lock").remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::model::{Endpoint, Environment, Variable};

    #[test]
    fn a_broken_keyring_keeps_the_secret_in_memory() {
        let secrets = Secrets::new(FakeVault {
            broken: true,
            ..FakeVault::default()
        });
        assert!(!secrets.set("api/test-broken/x", "s"));
        assert_eq!(secrets.get("api/test-broken/x").as_deref(), Some("s"));
        secrets.delete("api/test-broken/x");
        assert_eq!(secrets.get("api/test-broken/x"), None);
    }

    #[test]
    fn a_project_lists_its_accounts() {
        let mut p = ApiProject::new("x");
        p.auth = Auth::Bearer;
        let mut e = Endpoint::new("e");
        e.auth = Auth::Basic {
            username: "u".to_owned(),
        };
        p.items.push(Item::Endpoint(Box::new(e.clone())));
        p.environments.push(Environment {
            id: "env_1".to_owned(),
            name: "local".to_owned(),
            variables: vec![Variable {
                name: "t".to_owned(),
                value: None,
                secret: true,
            }],
        });
        let found = accounts(&p);
        assert_eq!(
            found,
            [
                auth_account(&p.id, &p.id, "token"),
                auth_account(&p.id, &e.id, "password"),
                variable_account(&p.id, "env:env_1", "t"),
            ]
        );
    }
}
