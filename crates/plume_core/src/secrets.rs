//! Keeps tokens and signing keys in the system's keychain instead of in files.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::Duration;

use crate::Error;

const SERVICE: &str = "Ympactor";
/// Reading can show a password prompt, so leave time to answer it.
const TIMEOUT: Duration = Duration::from_secs(60);

pub trait Vault: Sync {
    fn put(&self, id: &str, secret: &[u8]) -> Result<(), Error>;
    /// `None` only when the vault answered that it has no such secret.
    fn get(&self, id: &str) -> Result<Option<Vec<u8>>, Error>;
    fn delete(&self, id: &str) -> Result<(), Error>;
}

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Called once by each program. Without it, as in tests, secrets stay in files.
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

/// The system's keychain, if this program uses it.
pub fn vault() -> Option<&'static dyn Vault> {
    ENABLED
        .load(Ordering::Relaxed)
        .then_some(&SystemKeychain as &dyn Vault)
}

/// Stores a secret and returns its new ID, once it is certain that it can be read back.
pub fn store(vault: &dyn Vault, secret: &[u8]) -> Result<String, Error> {
    let id = uuid::Uuid::new_v4().to_string();
    vault.put(&id, secret)?;
    match vault.get(&id) {
        Ok(Some(stored)) if stored == secret => Ok(id),
        result => {
            forget(vault, &id);
            Err(result
                .err()
                .unwrap_or_else(|| Error::Keychain("the secret was not stored".to_string())))
        }
    }
}

/// Deletes a secret that nothing refers to any more, so a failure is harmless.
pub fn forget(vault: &dyn Vault, id: &str) {
    if let Err(e) = vault.delete(id) {
        log::warn!("Failed to delete an unused secret: {e}");
    }
}

struct SystemKeychain;

/// Secrets never change under an ID, so each is read once per run.
static CACHE: LazyLock<Mutex<HashMap<String, Vec<u8>>>> = LazyLock::new(Mutex::default);

/// Runs on its own thread: the Linux backend cannot block inside an async runtime.
fn with_entry<T: Send + 'static>(
    id: &str,
    work: impl FnOnce(keyring::Entry) -> keyring::Result<T> + Send + 'static,
) -> Result<T, Error> {
    let id = id.to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(keyring::Entry::new(SERVICE, &id).and_then(work));
    });
    rx.recv_timeout(TIMEOUT)
        .map_err(|_| Error::Keychain("it did not answer in time".to_string()))?
        .map_err(|e| Error::Keychain(e.to_string()))
}

impl Vault for SystemKeychain {
    fn put(&self, id: &str, secret: &[u8]) -> Result<(), Error> {
        let secret = secret.to_vec();
        with_entry(id, move |entry| entry.set_secret(&secret))
    }

    fn get(&self, id: &str) -> Result<Option<Vec<u8>>, Error> {
        // Held while asking: tasks that need a secret at the same time would each show a prompt.
        let mut cache = CACHE.lock().unwrap();
        if let Some(secret) = cache.get(id) {
            return Ok(Some(secret.clone()));
        }
        let secret = with_entry(id, |entry| match entry.get_secret() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e),
        })?;
        if let Some(secret) = &secret {
            cache.insert(id.to_string(), secret.clone());
        }
        Ok(secret)
    }

    fn delete(&self, id: &str) -> Result<(), Error> {
        CACHE.lock().unwrap().remove(id);
        with_entry(id, |entry| match entry.delete_credential() {
            Err(keyring::Error::NoEntry) => Ok(()),
            result => result,
        })
    }
}

/// A vault for tests, which can also act like a locked keychain.
#[doc(hidden)]
#[derive(Default)]
pub struct MemoryVault {
    pub secrets: Mutex<HashMap<String, Vec<u8>>>,
    pub locked: AtomicBool,
}

impl MemoryVault {
    fn open(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, Vec<u8>>>, Error> {
        if self.locked.load(Ordering::Relaxed) {
            return Err(Error::Keychain("locked".to_string()));
        }
        Ok(self.secrets.lock().unwrap())
    }
}

impl Vault for MemoryVault {
    fn put(&self, id: &str, secret: &[u8]) -> Result<(), Error> {
        self.open()?.insert(id.to_string(), secret.to_vec());
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.open()?.get(id).cloned())
    }

    fn delete(&self, id: &str) -> Result<(), Error> {
        self.open()?.remove(id);
        Ok(())
    }
}
