use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{env, fs};

use plume_core::{AnisetteConfiguration, Error};

use crate::AccountStore;

const NAME: &str = "Ympactor";
/// The folder of Impactor, which Ympactor used to share.
const OLD_NAME: &str = "PlumeImpactor";

/// The folder of everything that Ympactor saves.
pub fn data_folder() -> PathBuf {
    static FOLDER: LazyLock<PathBuf> = LazyLock::new(|| {
        let base = if cfg!(windows) {
            env::var("APPDATA").unwrap()
        } else {
            env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| env::var("HOME").unwrap() + "/.config")
        };
        let base = Path::new(&base);
        let (folder, old) = (base.join(NAME), base.join(OLD_NAME));

        if !folder.exists() && old.exists() {
            // Copying needs a runtime, which the caller may already be in.
            let copied = std::thread::scope(|scope| {
                scope.spawn(|| import(&old, &folder)).join()
            });
            if !matches!(copied, Ok(Ok(()))) {
                log::error!("Failed to copy the data of {OLD_NAME}, still using it: {copied:?}");
                return old;
            }
        }
        fs::create_dir_all(&folder).ok();
        folder
    });
    FOLDER.clone()
}

/// The server that the user chose, and where the identity it makes is saved.
pub fn anisette_configuration() -> AnisetteConfiguration {
    let folder = data_folder();
    let store = AccountStore::load_sync(&Some(folder.join("accounts.json")));
    let configuration = AnisetteConfiguration::default().set_configuration_path(folder);
    match store.as_ref().ok().and_then(AccountStore::anisette_server) {
        Some(server) => configuration.set_anisette_url(server.to_string()),
        None => configuration,
    }
}

/// Ends the sessions of an identity that is about to be replaced, so that the user is told why
/// they have to sign in again. Must run before anything asks for Anisette data.
pub fn end_replaced_sessions() -> Result<(), Error> {
    if !anisette_configuration().replaces_identity() {
        return Ok(());
    }
    let path = data_folder().join("accounts.json");
    AccountStore::load_sync(&Some(path))?.mark_sessions_replaced_sync()
}

/// Copies what must outlive the change of folder. That includes the Anisette data: Apple ties a
/// session to it, so without it every account would have to sign in again.
fn import(old: &Path, folder: &Path) -> Result<(), Error> {
    // Renamed once complete, so that a copy that was cut short starts over.
    let partial = folder.with_extension("partial");
    if partial.exists() {
        fs::remove_dir_all(&partial)?;
    }
    fs::create_dir_all(&partial)?;

    let runtime = tokio::runtime::Runtime::new()?;
    for name in ["keys", "refresh_store", "developer_images"] {
        if old.join(name).exists() {
            runtime
                .block_on(plume_utils::copy_dir_recursively(
                    &old.join(name),
                    &partial.join(name),
                ))
                .map_err(|e| Error::Io(std::io::Error::other(e)))?;
        }
    }

    let anisette = old.join("state.plist");
    if anisette.exists() {
        fs::copy(&anisette, partial.join("state.plist"))?;
    }

    let accounts = old.join("accounts.json");
    if accounts.exists() {
        let copy = partial.join("accounts.json");
        fs::copy(&accounts, &copy)?;
        // One that can't be read is left to the recovery at launch.
        if let Ok(mut store) = AccountStore::load_sync(&Some(copy)) {
            store.move_refresh_apps(old, folder);
            store.save_sync()?;
        }
    }

    fs::rename(&partial, folder)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_data_is_copied_and_stays_in_place() {
        let base = env::temp_dir().join(format!("data-folder-{}", std::process::id()));
        let (old, folder) = (base.join(OLD_NAME), base.join(NAME));
        let app = old.join("refresh_store").join("A.app");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(old.join("keys")).unwrap();
        // Left by a copy that was cut short.
        fs::create_dir_all(base.join("Ympactor.partial").join("junk")).unwrap();
        fs::write(app.join("Info.plist"), "app").unwrap();
        fs::write(old.join("keys").join("key"), "key").unwrap();
        fs::write(old.join("state.plist"), "anisette").unwrap();
        let json = serde_json::json!({
            "selected_account": null,
            "accounts": {},
            "sources": ["https://example.com"],
            "refreshes": {"UDID": {
                "udid": "UDID", "name": "iPhone", "account": "a", "is_mac": false,
                "apps": [{
                    "path": app, "name": "A", "bundle_id": "a.b",
                    "scheduled_refresh": "2026-12-25T00:00:00Z",
                }],
            }},
        });
        fs::write(old.join("accounts.json"), json.to_string()).unwrap();

        import(&old, &folder).unwrap();

        let store = AccountStore::load_sync(&Some(folder.join("accounts.json"))).unwrap();
        let path = &store.refreshes()["UDID"].apps[0].path;
        assert!(path.starts_with(&folder), "{path:?}");
        assert_eq!(fs::read_to_string(path.join("Info.plist")).unwrap(), "app");
        assert_eq!(store.sources(), ["https://example.com"]);
        assert!(folder.join("keys").join("key").exists());
        assert_eq!(fs::read_to_string(folder.join("state.plist")).unwrap(), "anisette");
        assert!(!folder.join("junk").exists());
        assert!(app.exists() && old.join("state.plist").exists());
        fs::remove_dir_all(base).unwrap();
    }
}
