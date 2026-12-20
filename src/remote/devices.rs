//! Paired devices (`<data_dir>/remote/devices.json`, SPEC 29). The file holds
//! public keys only. It is written atomically, never on the UI thread, and an
//! invalid file is never overwritten.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use serde::{Deserialize, Serialize};

pub const FORMAT: u32 = 1;
pub const MAX_DEVICES: usize = 10;
pub const MAX_NAME_CHARS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Full,
    ReadOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockCredential {
    pub id: String,
    /// base64, uncompressed P-256 point.
    pub public_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// base64, uncompressed P-256 point.
    pub public_key: String,
    pub permission: Permission,
    pub created_unix: i64,
    #[serde(default)]
    pub last_seen_unix: Option<i64>,
    #[serde(default)]
    pub lock: Option<LockCredential>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceStore {
    pub format: u32,
    #[serde(default)]
    pub devices: Vec<Device>,
    /// `https_port` of the Serve route xlr8 created.
    #[serde(default)]
    pub route: Option<u16>,
    /// Local ports shared to the tailnet (SPEC 33), to remove them.
    #[serde(default)]
    pub shares: Vec<u16>,
}

impl Default for DeviceStore {
    fn default() -> Self {
        Self {
            format: FORMAT,
            devices: Vec::new(),
            route: None,
            shares: Vec::new(),
        }
    }
}

impl DeviceStore {
    pub fn from_json(text: &str) -> Result<Self, String> {
        let store: Self = serde_json::from_str(text).map_err(|err| err.to_string())?;
        if store.format != FORMAT {
            return Err(format!("unsupported format {}", store.format));
        }
        if store.devices.len() > MAX_DEVICES {
            return Err(format!("more than {MAX_DEVICES} devices"));
        }
        Ok(store)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| d.id == id)
    }

    /// Adds `device`, unless the list is full.
    pub fn add(&mut self, device: Device) -> Result<(), String> {
        if self.devices.len() >= MAX_DEVICES {
            return Err(format!(
                "{MAX_DEVICES} devices are already paired; revoke one first"
            ));
        }
        self.devices.push(device);
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.devices.len();
        self.devices.retain(|d| d.id != id);
        self.devices.len() != before
    }
}

/// A device name as stored: no control characters, at most
/// [`MAX_NAME_CHARS`], never empty.
pub fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    if cleaned.is_empty() {
        "Phone".to_owned()
    } else {
        cleaned
    }
}

/// The store shared between the UI thread and the connection threads.
#[derive(Clone)]
pub struct DeviceBook {
    inner: Arc<Inner>,
}

struct Inner {
    /// `None` in tests and in the bench: nothing is written.
    path: Option<PathBuf>,
    store: Mutex<DeviceStore>,
    /// Serializes writers, so an older state never lands last.
    file: Mutex<()>,
}

impl DeviceBook {
    pub fn in_memory() -> Self {
        Self::with(None, DeviceStore::default())
    }

    fn with(path: Option<PathBuf>, store: DeviceStore) -> Self {
        Self {
            inner: Arc::new(Inner {
                path,
                store: Mutex::new(store),
                file: Mutex::new(()),
            }),
        }
    }

    /// Reads `path`; a missing file is an empty store. An invalid one is an
    /// error: Remote does not start and the file is left as it is.
    pub fn load(path: &Path) -> Result<Self, String> {
        let store = match std::fs::read_to_string(path) {
            Ok(text) => {
                DeviceStore::from_json(&text).map_err(|err| format!("{}: {err}", path.display()))?
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => DeviceStore::default(),
            Err(err) => return Err(format!("{}: {err}", path.display())),
        };
        Ok(Self::with(Some(path.to_path_buf()), store))
    }

    pub fn read<R>(&self, f: impl FnOnce(&DeviceStore) -> R) -> R {
        f(&self
            .inner
            .store
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
    }

    /// Changes the store and saves it on a short-lived thread.
    pub fn update<R>(&self, f: impl FnOnce(&mut DeviceStore) -> R) -> R {
        let (result, changed) = {
            let mut store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let before = store.clone();
            let result = f(&mut store);
            (result, *store != before)
        };
        if changed && self.inner.path.is_some() {
            let inner = Arc::clone(&self.inner);
            let spawned = thread::Builder::new()
                .name("remote-save".into())
                .spawn(move || inner.save());
            if let Err(err) = spawned {
                log::warn!("remote: cannot save the device list: {err}");
            }
        }
        result
    }
}

impl Inner {
    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let _file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let text = self
            .store
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to_json();
        if let Some(dir) = path.parent()
            && let Err(err) = std::fs::create_dir_all(dir)
        {
            log::warn!("remote: cannot create {}: {err}", dir.display());
            return;
        }
        if let Err(err) = crate::config::init::write_atomic(path, text.as_bytes()) {
            log::warn!("remote: cannot write {}: {err}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(n: usize) -> Device {
        Device {
            id: format!("d_{n:032x}"),
            name: format!("Phone {n}"),
            public_key: "BA==".to_owned(),
            permission: Permission::ReadOnly,
            created_unix: 1,
            last_seen_unix: None,
            lock: None,
        }
    }

    #[test]
    fn round_trips() {
        let mut store = DeviceStore::default();
        store.add(device(1)).unwrap();
        store.route = Some(8443);
        assert_eq!(DeviceStore::from_json(&store.to_json()), Ok(store));
    }

    #[test]
    fn holds_at_most_ten() {
        let mut store = DeviceStore::default();
        for n in 0..MAX_DEVICES {
            store.add(device(n)).unwrap();
        }
        assert!(store.add(device(11)).is_err());
        assert_eq!(store.devices.len(), MAX_DEVICES);
    }

    #[test]
    fn an_invalid_file_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("xlr8-devices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("devices.json");
        std::fs::write(&path, "{ nope").unwrap();
        assert!(DeviceBook::load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ nope");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  iPh\x1bone\n "), "iPhone");
        assert_eq!(clean_name(&"x".repeat(80)).chars().count(), MAX_NAME_CHARS);
        assert_eq!(clean_name("\x07"), "Phone");
    }
}
