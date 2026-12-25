//! Where the signing key of a team is kept: in the vault, or else in a private file.

use std::fs;
use std::path::Path;

use crate::Error;
use crate::secrets::{self, Vault};
use crate::utils::write_private;

const KEY_FILE: &str = "key.pem";
/// Holds the ID of the key in the vault.
const ID_FILE: &str = "key.id";

/// `None` means that there is no key. A key that cannot be read is an error: requesting
/// a new certificate instead could revoke the one that installed apps depend on.
pub fn load(dir: &Path, vault: Option<&dyn Vault>) -> Result<Option<String>, Error> {
    let key_path = dir.join(KEY_FILE);
    if key_path.exists() {
        let pem = fs::read_to_string(&key_path)?;
        if vault.is_some() {
            save(dir, vault, &pem)?;
        }
        return Ok(Some(pem));
    }

    let Some(id) = read_id(dir)? else {
        return Ok(None);
    };
    let vault = vault.ok_or_else(|| {
        Error::Keychain("the signing key is stored there, but it is not in use".to_string())
    })?;
    match vault.get(&id)? {
        Some(pem) => String::from_utf8(pem).map(Some).map_err(|_| Error::Parse),
        None => Ok(None),
    }
}

pub fn save(dir: &Path, vault: Option<&dyn Vault>, pem: &str) -> Result<(), Error> {
    let old_id = read_id(dir)?;
    let stored = vault.and_then(|vault| {
        secrets::store(vault, pem.as_bytes())
            .inspect_err(|e| log::warn!("Keeping the signing key in a file: {e}"))
            .ok()
    });

    let (key_path, id_path) = (dir.join(KEY_FILE), dir.join(ID_FILE));
    // The new copy is in place before the old one goes.
    match &stored {
        Some(id) => {
            write_private(&id_path, id.as_bytes())?;
            remove_if_exists(&key_path)?;
        }
        None => {
            write_private(&key_path, pem.as_bytes())?;
            remove_if_exists(&id_path)?;
        }
    }
    if let (Some(vault), Some(old_id)) = (vault, old_id) {
        secrets::forget(vault, &old_id);
    }
    Ok(())
}

pub fn remove(dir: &Path, vault: Option<&dyn Vault>) -> Result<(), Error> {
    let id = read_id(dir)?;
    remove_if_exists(&dir.join(KEY_FILE))?;
    remove_if_exists(&dir.join(ID_FILE))?;
    if let (Some(vault), Some(id)) = (vault, id) {
        secrets::forget(vault, &id);
    }
    Ok(())
}

fn read_id(dir: &Path) -> Result<Option<String>, Error> {
    match fs::read_to_string(dir.join(ID_FILE)) {
        Ok(id) => Ok(Some(id.trim().to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::secrets::MemoryVault;

    fn with_dir(test: impl FnOnce(&Path)) {
        let dir = std::env::temp_dir().join(format!("plume_key_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        test(&dir);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_file_moves_into_the_vault() {
        with_dir(|dir| {
            let vault = MemoryVault::default();
            fs::write(dir.join(KEY_FILE), "pem").unwrap();

            assert_eq!(load(dir, Some(&vault)).unwrap().as_deref(), Some("pem"));
            assert!(!dir.join(KEY_FILE).exists());
            assert_eq!(load(dir, Some(&vault)).unwrap().as_deref(), Some("pem"));

            save(dir, Some(&vault), "new").unwrap();
            assert_eq!(load(dir, Some(&vault)).unwrap().as_deref(), Some("new"));
            assert_eq!(vault.secrets.lock().unwrap().len(), 1);
        });
    }

    #[test]
    fn a_locked_vault_is_an_error_and_not_a_missing_key() {
        with_dir(|dir| {
            let vault = MemoryVault::default();
            assert!(load(dir, Some(&vault)).unwrap().is_none());
            save(dir, Some(&vault), "pem").unwrap();

            vault.locked.store(true, Ordering::Relaxed);
            assert!(load(dir, Some(&vault)).is_err());
            assert!(load(dir, None).is_err());
        });
    }

    #[test]
    fn a_key_stays_in_its_file_when_the_vault_refuses_it() {
        with_dir(|dir| {
            let vault = MemoryVault::default();
            vault.locked.store(true, Ordering::Relaxed);
            save(dir, Some(&vault), "pem").unwrap();
            assert_eq!(load(dir, Some(&vault)).unwrap().as_deref(), Some("pem"));
            assert!(dir.join(KEY_FILE).exists());
        });
    }
}
