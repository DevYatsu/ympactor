use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use plume_core::{Error, write_private};
use plume_utils::SignerOptions;

use crate::{GsaAccount, RefreshApp, RefreshDevice, RefreshRecord};

/// Older refresh attempts are dropped beyond this many.
const REFRESH_HISTORY_LIMIT: usize = 50;

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct AccountStore {
    selected_account: Option<String>,      // Email
    accounts: HashMap<String, GsaAccount>, // Email -> GsaAccount
    #[serde(default)]
    refreshes: HashMap<String, RefreshDevice>, // UDID -> RefreshDevice (apps?)
    #[serde(default)]
    refresh_history: Vec<RefreshRecord>, // Newest first
    #[serde(default)]
    presets: HashMap<String, SignerOptions>, // Original bundle ID -> last used options
    #[serde(default)]
    sources: Vec<String>, // Addresses of app sources
    #[serde(default)]
    locale: Option<String>, // None = system locale
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl AccountStore {
    pub async fn load(path: &Option<PathBuf>) -> Result<Self, Error> {
        if let Some(path) = path {
            let mut settings = if !path.exists() {
                Self::default()
            } else {
                let contents = tokio::fs::read_to_string(path).await?;
                serde_json::from_str(&contents)?
            };
            settings.path = Some(path.clone());
            Ok(settings)
        } else {
            Ok(Self::default())
        }
    }

    pub fn load_sync(path: &Option<PathBuf>) -> Result<Self, Error> {
        if let Some(path) = path {
            let mut settings = if !path.exists() {
                Self::default()
            } else {
                let contents = std::fs::read_to_string(path)?;
                serde_json::from_str(&contents)?
            };
            settings.path = Some(path.clone());
            Ok(settings)
        } else {
            Ok(Self::default())
        }
    }

    /// Like `load_sync`, but a file that cannot be parsed is moved aside so the app can
    /// start with an empty store without destroying what was there.
    pub fn load_or_recover_sync(path: &Path) -> Result<Self, Error> {
        let path_option = Some(path.to_path_buf());
        match Self::load_sync(&path_option) {
            Err(Error::SerdeJson(_)) => {
                std::fs::rename(path, path.with_extension("json.corrupt"))?;
                Self::load_sync(&path_option)
            }
            result => result,
        }
    }

    pub async fn save(&self) -> Result<(), Error> {
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }

            write_private(path, serde_json::to_string_pretty(self)?.as_bytes())?;
        }
        Ok(())
    }

    pub fn save_sync(&self) -> Result<(), Error> {
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }

            write_private(path, serde_json::to_string_pretty(self)?.as_bytes())?;
        }
        Ok(())
    }

    pub fn accounts(&self) -> &HashMap<String, GsaAccount> {
        &self.accounts
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    pub fn get_account(&self, email: &str) -> Option<&GsaAccount> {
        self.accounts.get(email)
    }

    pub async fn accounts_add(&mut self, account: GsaAccount) -> Result<(), Error> {
        let email = account.email().clone();
        self.accounts.insert(email.clone(), account);
        self.selected_account = Some(email);
        self.save().await
    }

    pub fn accounts_add_sync(&mut self, account: GsaAccount) -> Result<(), Error> {
        let email = account.email().clone();
        self.accounts.insert(email.clone(), account);
        self.selected_account = Some(email);
        self.save_sync()
    }

    pub async fn accounts_remove(&mut self, email: &str) -> Result<(), Error> {
        self.accounts.remove(email);
        if self.selected_account.as_ref() == Some(&email.to_string()) {
            self.selected_account = None;
        }
        self.remove_account_refreshes(email);
        self.save().await
    }

    pub fn accounts_remove_sync(&mut self, email: &str) -> Result<(), Error> {
        self.accounts.remove(email);
        if self.selected_account.as_ref() == Some(&email.to_string()) {
            self.selected_account = None;
        }
        self.remove_account_refreshes(email);
        self.save_sync()
    }

    /// Refreshes need the account that signed them; without it they fail forever.
    fn remove_account_refreshes(&mut self, email: &str) {
        for device in self.refreshes.values_mut() {
            let mut apps = std::mem::take(&mut device.apps);
            apps.retain(|app| device.account_for(app) != email);
            device.apps = apps;
        }
        self.refreshes.retain(|_, device| !device.apps.is_empty());
    }

    pub async fn account_select(&mut self, email: &str) -> Result<(), Error> {
        if self.accounts.contains_key(email) {
            self.selected_account = Some(email.to_string());
            self.save().await
        } else {
            Err(Error::Parse) // we need better errors
        }
    }

    pub fn account_select_sync(&mut self, email: &str) -> Result<(), Error> {
        if self.accounts.contains_key(email) {
            self.selected_account = Some(email.to_string());
            self.save_sync()
        } else {
            Err(Error::Parse) // we need better errors
        }
    }

    pub fn selected_account(&self) -> Option<&GsaAccount> {
        if let Some(email) = &self.selected_account {
            self.accounts.get(email)
        } else {
            None
        }
    }

    pub fn locale(&self) -> Option<&str> {
        self.locale.as_deref()
    }

    pub fn set_locale_sync(&mut self, locale: Option<String>) -> Result<(), Error> {
        self.locale = locale;
        self.save_sync()
    }

    pub async fn accounts_add_from_session(
        &mut self,
        email: String,
        account: plume_core::auth::Account,
    ) -> Result<(), Error> {
        let first_name = account.get_name().0;
        let s = plume_core::developer::DeveloperSession::using_account(account).await?;
        let teams_response = s.qh_list_teams().await?;
        let adsid = s.adsid().clone();
        let xcode_gs_token = s.xcode_gs_token().clone();

        let team_id = if teams_response.teams.is_empty() {
            "".to_string()
        } else {
            teams_response.teams[0].team_id.clone()
        };

        let account = GsaAccount::new(email, first_name, adsid, xcode_gs_token, team_id);

        self.accounts_add(account).await?;

        Ok(())
    }

    pub async fn update_account_team(&mut self, email: &str, team_id: String) -> Result<(), Error> {
        if let Some(account) = self.accounts.get_mut(email) {
            account.set_team_id(team_id);
            self.save().await
        } else {
            Err(Error::Parse)
        }
    }

    pub fn update_account_team_sync(&mut self, email: &str, team_id: String) -> Result<(), Error> {
        if let Some(account) = self.accounts.get_mut(email) {
            account.set_team_id(team_id);
            self.save_sync()
        } else {
            Err(Error::Parse)
        }
    }

    pub fn refreshes(&self) -> &HashMap<String, RefreshDevice> {
        &self.refreshes
    }

    /// The options an app was last installed with, by the bundle ID in its package.
    pub fn preset(&self, bundle_id: &str) -> Option<&SignerOptions> {
        self.presets.get(bundle_id)
    }

    /// Remembers the options of an app, or forgets them when `options` is None.
    pub fn set_preset_sync(
        &mut self,
        bundle_id: &str,
        options: Option<SignerOptions>,
    ) -> Result<(), Error> {
        match options {
            Some(options) => self.presets.insert(bundle_id.to_string(), options),
            None => self.presets.remove(bundle_id),
        };
        self.save_sync()
    }

    /// Stops refreshing an app, and returns the path of its stored copy.
    pub fn remove_refresh_app_sync(
        &mut self,
        udid: &str,
        bundle_id: &str,
    ) -> Result<Option<PathBuf>, Error> {
        let Some(device) = self.refreshes.get_mut(udid) else {
            return Ok(None);
        };
        let Some(index) = device
            .apps
            .iter()
            .position(|app| app.bundle_id.as_deref() == Some(bundle_id))
        else {
            return Ok(None);
        };
        let path = device.apps.remove(index).path;
        if device.apps.is_empty() {
            self.refreshes.remove(udid);
        }
        self.save_sync()?;
        Ok(Some(path))
    }

    pub fn sources(&self) -> &[String] {
        &self.sources
    }

    pub fn add_source_sync(&mut self, url: String) -> Result<(), Error> {
        if !self.sources.contains(&url) {
            self.sources.push(url);
        }
        self.save_sync()
    }

    pub fn remove_source_sync(&mut self, url: &str) -> Result<(), Error> {
        self.sources.retain(|source| source != url);
        self.save_sync()
    }

    /// Past refresh attempts, newest first.
    pub fn refresh_history(&self) -> &[RefreshRecord] {
        &self.refresh_history
    }

    /// Adds an attempt without saving: it goes with the refresh app update that follows.
    pub fn push_refresh_record(&mut self, record: RefreshRecord) {
        self.refresh_history.insert(0, record);
        self.refresh_history.truncate(REFRESH_HISTORY_LIMIT);
    }

    pub fn get_refresh_device(&self, udid: &str) -> Option<&RefreshDevice> {
        self.refreshes.get(udid)
    }

    pub async fn add_or_update_refresh_device(
        &mut self,
        device: RefreshDevice,
    ) -> Result<(), Error> {
        self.refreshes.insert(device.udid.clone(), device);
        self.save().await
    }

    pub fn add_or_update_refresh_device_sync(
        &mut self,
        device: RefreshDevice,
    ) -> Result<(), Error> {
        self.refreshes.insert(device.udid.clone(), device);
        self.save_sync()
    }

    pub async fn remove_refresh_device(&mut self, udid: &str) -> Result<(), Error> {
        self.refreshes.remove(udid);
        self.save().await
    }

    pub fn remove_refresh_device_sync(&mut self, udid: &str) -> Result<(), Error> {
        self.refreshes.remove(udid);
        self.save_sync()
    }

    /// Mutates one refresh app, identified by device UDID and app path, and saves.
    /// Returns false when no such app is stored.
    pub async fn update_refresh_app(
        &mut self,
        udid: &str,
        path: &Path,
        f: impl FnOnce(&mut RefreshApp),
    ) -> Result<bool, Error> {
        let updated = self.update_refresh_app_mut(udid, path, f);
        if updated {
            self.save().await?;
        }
        Ok(updated)
    }

    pub fn update_refresh_app_sync(
        &mut self,
        udid: &str,
        path: &Path,
        f: impl FnOnce(&mut RefreshApp),
    ) -> Result<bool, Error> {
        let updated = self.update_refresh_app_mut(udid, path, f);
        if updated {
            self.save_sync()?;
        }
        Ok(updated)
    }

    fn update_refresh_app_mut(
        &mut self,
        udid: &str,
        path: &Path,
        f: impl FnOnce(&mut RefreshApp),
    ) -> bool {
        let Some(app) = self
            .refreshes
            .get_mut(udid)
            .and_then(|device| device.apps.iter_mut().find(|a| a.path == path))
        else {
            return false;
        };
        f(app);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("plume_store_{name}_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn account(email: &str) -> GsaAccount {
        GsaAccount::new(
            email.to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        )
    }

    fn app(path: &str, account: Option<&str>) -> RefreshApp {
        let mut app: RefreshApp = serde_json::from_str(&format!(
            r#"{{"path": "{path}", "scheduled_refresh": "2030-01-01T00:00:00Z"}}"#
        ))
        .unwrap();
        app.account = account.map(str::to_string);
        app
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = TestDir::new("round_trip");
        let path = Some(dir.0.join("accounts.json"));
        let mut store = AccountStore::load_sync(&path).unwrap();
        store.accounts_add_sync(account("a@test")).unwrap();

        let loaded = AccountStore::load_sync(&path).unwrap();
        assert_eq!(loaded.selected_account().unwrap().email(), "a@test");
    }

    #[test]
    fn corrupt_store_is_moved_aside() {
        let dir = TestDir::new("corrupt");
        let path = dir.0.join("accounts.json");
        std::fs::write(&path, "{\"accounts\":").unwrap();

        let mut store = AccountStore::load_or_recover_sync(&path).unwrap();
        assert!(store.accounts().is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.0.join("accounts.json.corrupt")).unwrap(),
            "{\"accounts\":"
        );

        // The recovered store must still save to the original path.
        store.accounts_add_sync(account("a@test")).unwrap();
        assert!(AccountStore::load_sync(&Some(path)).is_ok());
    }

    #[test]
    fn refresh_history_keeps_the_newest_records_first() {
        let mut store = AccountStore::default();
        for i in 0..REFRESH_HISTORY_LIMIT + 5 {
            store.push_refresh_record(RefreshRecord {
                app: i.to_string(),
                device: String::new(),
                at: chrono::DateTime::UNIX_EPOCH,
                error: None,
            });
        }
        assert_eq!(store.refresh_history().len(), REFRESH_HISTORY_LIMIT);
        assert_eq!(store.refresh_history()[0].app, "54");
    }

    #[test]
    fn removing_an_account_keeps_apps_signed_by_others() {
        let mut store = AccountStore::default();
        store.accounts_add_sync(account("a@test")).unwrap();
        store.accounts_add_sync(account("b@test")).unwrap();
        store
            .add_or_update_refresh_device_sync(RefreshDevice {
                udid: "udid".to_string(),
                name: String::new(),
                account: "a@test".to_string(),
                apps: vec![app("/legacy", None), app("/b", Some("b@test"))],
                is_mac: false,
            })
            .unwrap();

        store.accounts_remove_sync("a@test").unwrap();
        let apps = &store.get_refresh_device("udid").unwrap().apps;
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].path, Path::new("/b"));

        store.accounts_remove_sync("b@test").unwrap();
        assert!(store.refreshes().is_empty());
    }
}
