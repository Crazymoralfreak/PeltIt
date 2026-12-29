// SPDX-License-Identifier: Apache-2.0

//! Secrets of PeltIt — the assistant's model key, keys of MCP servers — kept only in
//! the keyring of the system: Windows Credential Manager, macOS Keychain,
//! Secret Service on Linux (MY-82 rule 26). They never go to settings
//! files, logs or crash dumps.
//!
//! Code takes a [`SecretStore`], so tests use [`MemoryStore`] and never
//! touch the keyring of the machine they run on.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const SERVICE: &str = "PeltIt";

/// The secrets PeltIt keeps.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SecretId {
    /// The key of the assistant's language model, by its host: a key must
    /// not go to another server when the address changes.
    ChatKey(String),
    /// The key of an external MCP server, by its id in the settings.
    McpKey(String),
}

impl SecretId {
    fn account(&self) -> String {
        match self {
            SecretId::ChatKey(host) => format!("chat-model-key:{host}"),
            SecretId::McpKey(id) => format!("mcp-key:{id}"),
        }
    }
}

/// Why a secret could not be read or written.
#[derive(Debug)]
pub enum SecretError {
    /// The system has no keyring service, or it refused access (for
    /// example, no Secret Service on a minimal Linux desktop).
    Unavailable(String),
}

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SecretError::Unavailable(why) => write!(f, "the system keyring is unavailable: {why}"),
        }
    }
}

impl std::error::Error for SecretError {}

impl SecretError {
    /// Fluent keys of the message and of the next step for the user.
    pub fn message_keys(&self) -> (&'static str, &'static str) {
        ("secret-unavailable", "secret-unavailable-next")
    }
}

/// Where secrets are kept.
pub trait SecretStore: Send + Sync {
    /// The secret, or `None` if none is stored.
    fn get(&self, id: &SecretId) -> Result<Option<String>, SecretError>;
    fn set(&self, id: &SecretId, value: &str) -> Result<(), SecretError>;
    /// Removes the secret; removing a missing one is not an error.
    fn delete(&self, id: &SecretId) -> Result<(), SecretError>;
}

/// The keyring of the system.
#[derive(Debug, Default)]
pub struct SystemStore;

/// Connects to the keyring of this system.
fn connect() -> keyring_core::Result<()> {
    #[cfg(target_os = "windows")]
    keyring_core::set_default_store(windows_native_keyring_store::Store::new()?);
    #[cfg(target_os = "macos")]
    keyring_core::set_default_store(apple_native_keyring_store::keychain::Store::new()?);
    #[cfg(all(unix, not(target_os = "macos")))]
    keyring_core::set_default_store(zbus_secret_service_keyring_store::Store::new()?);
    Ok(())
}

impl SystemStore {
    fn entry(id: &SecretId) -> Result<keyring_core::Entry, SecretError> {
        static CONNECTED: OnceLock<Result<(), String>> = OnceLock::new();
        CONNECTED
            .get_or_init(|| connect().map_err(|e| e.to_string()))
            .clone()
            .map_err(SecretError::Unavailable)?;
        keyring_core::Entry::new(SERVICE, &id.account())
            .map_err(|e| SecretError::Unavailable(e.to_string()))
    }
}

impl SecretStore for SystemStore {
    fn get(&self, id: &SecretId) -> Result<Option<String>, SecretError> {
        match Self::entry(id)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError::Unavailable(e.to_string())),
        }
    }

    fn set(&self, id: &SecretId, value: &str) -> Result<(), SecretError> {
        Self::entry(id)?
            .set_password(value)
            .map_err(|e| SecretError::Unavailable(e.to_string()))
    }

    fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError::Unavailable(e.to_string())),
        }
    }
}

/// Secrets in memory, for tests, which must not touch the keyring.
#[derive(Debug, Default)]
pub struct MemoryStore {
    values: Mutex<HashMap<SecretId, String>>,
}

impl MemoryStore {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<SecretId, String>>, SecretError> {
        self.values
            .lock()
            .map_err(|_| SecretError::Unavailable("store poisoned".to_owned()))
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, id: &SecretId) -> Result<Option<String>, SecretError> {
        Ok(self.lock()?.get(id).cloned())
    }

    fn set(&self, id: &SecretId, value: &str) -> Result<(), SecretError> {
        self.lock()?.insert(id.clone(), value.to_owned());
        Ok(())
    }

    fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
        self.lock()?.remove(id);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip() {
        let store = MemoryStore::default();
        let id = SecretId::McpKey("blender".into());
        assert_eq!(store.get(&id).unwrap(), None);
        store.set(&id, "abc123").unwrap();
        assert_eq!(store.get(&id).unwrap().as_deref(), Some("abc123"));
        store.delete(&id).unwrap();
        store.delete(&id).unwrap();
        assert_eq!(store.get(&id).unwrap(), None);
    }

    /// The keyring opens on Windows and macOS runners. An entry is only
    /// named here, so nothing in the keyring is read or changed.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn system_keyring_opens() {
        assert!(SystemStore::entry(&SecretId::ChatKey("localhost".into())).is_ok());
    }

    #[test]
    fn accounts_are_distinct() {
        assert_ne!(
            SecretId::ChatKey("a".into()).account(),
            SecretId::McpKey("a".into()).account()
        );
    }
}
