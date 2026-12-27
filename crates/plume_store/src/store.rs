use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use plume_core::secrets::{self, Vault};
use plume_core::{Error, write_private};
use plume_utils::SignerOptions;

use crate::{GsaAccount, RefreshApp, RefreshDevice, RefreshRecord};

const DEFAULT_REFRESH_DAYS: i64 = 3;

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
    #[serde(default)]
    is_dark: Option<bool>, // None = theme of the system
    #[serde(default)]
    anisette_server: Option<String>, // Its address. None = the default one
    #[serde(default)]
    refresh_days: Option<i64>, // None = DEFAULT_REFRESH_DAYS
    #[serde(default)]
    remote_addresses: HashMap<String, String>, // UDID -> address on another network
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

    /// Follows the copies of the installed apps from one data folder to another.
    pub(crate) fn move_refresh_apps(&mut self, from: &Path, to: &Path) {
        let devices = self.refreshes.values_mut();
        for app in devices.flat_map(|device| device.apps.iter_mut().chain(&mut device.removed)) {
            if let Ok(path) = app.path.strip_prefix(from) {
                app.path = to.join(path);
            }
        }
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
        let old_token = self.insert_account(account, secrets::vault());
        self.save().await?;
        forget_token(old_token, secrets::vault());
        Ok(())
    }

    pub fn accounts_add_sync(&mut self, account: GsaAccount) -> Result<(), Error> {
        let old_token = self.insert_account(account, secrets::vault());
        self.save_sync()?;
        forget_token(old_token, secrets::vault());
        Ok(())
    }

    /// Selects a new account, and returns the ID of the token it replaces.
    fn insert_account(
        &mut self,
        mut account: GsaAccount,
        vault: Option<&dyn Vault>,
    ) -> Option<String> {
        if let Some(vault) = vault
            && let Err(e) = account.protect(vault)
        {
            log::warn!("Keeping the session in the account store: {e}");
        }
        let email = account.email().clone();
        self.selected_account = Some(email.clone());
        self.accounts.insert(email, account).and_then(token_id)
    }

    /// Moves tokens that are still in the file into the keychain.
    pub fn protect_accounts_sync(&mut self) -> Result<(), Error> {
        match secrets::vault() {
            Some(vault) => self.protect_accounts_with(vault),
            None => Ok(()),
        }
    }

    fn protect_accounts_with(&mut self, vault: &dyn Vault) -> Result<(), Error> {
        let mut result = Ok(());
        let mut changed = false;
        for account in self.accounts.values_mut() {
            match account.protect(vault) {
                Ok(moved) => changed |= moved,
                // The next ones would fail too, each after a timeout.
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        if changed {
            self.save_sync()?;
        }
        result
    }

    /// Every account has to sign in again.
    pub(crate) fn mark_sessions_replaced_sync(&mut self) -> Result<(), Error> {
        if self.accounts.values().all(GsaAccount::is_session_replaced) {
            return Ok(());
        }
        for account in self.accounts.values_mut() {
            account.is_session_replaced = true;
        }
        self.save_sync()
    }

    /// An account that has to sign in again, the selected one first.
    pub fn account_to_sign_in_again(&self) -> Option<&GsaAccount> {
        self.selected_account()
            .into_iter()
            .chain(self.accounts.values())
            .find(|account| account.is_session_replaced())
    }

    pub async fn accounts_remove(&mut self, email: &str) -> Result<(), Error> {
        let old_token = self.accounts.remove(email).and_then(token_id);
        if self.selected_account.as_ref() == Some(&email.to_string()) {
            self.selected_account = None;
        }
        self.remove_account_refreshes(email);
        self.save().await?;
        forget_token(old_token, secrets::vault());
        Ok(())
    }

    pub fn accounts_remove_sync(&mut self, email: &str) -> Result<(), Error> {
        let old_token = self.accounts.remove(email).and_then(token_id);
        if self.selected_account.as_ref() == Some(&email.to_string()) {
            self.selected_account = None;
        }
        self.remove_account_refreshes(email);
        self.save_sync()?;
        forget_token(old_token, secrets::vault());
        Ok(())
    }

    /// Refreshes need the account that signed them; without it they fail forever.
    fn remove_account_refreshes(&mut self, email: &str) {
        for device in self.refreshes.values_mut() {
            let mut apps = std::mem::take(&mut device.apps);
            let mut removed = std::mem::take(&mut device.removed);
            apps.retain(|app| device.account_for(app) != email);
            removed.retain(|app| device.account_for(app) != email);
            device.apps = apps;
            device.removed = removed;
        }
        self.refreshes.retain(|_, device| !device.is_empty());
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

    pub fn is_dark(&self) -> Option<bool> {
        self.is_dark
    }

    pub fn set_is_dark_sync(&mut self, is_dark: Option<bool>) -> Result<(), Error> {
        self.is_dark = is_dark;
        self.save_sync()
    }

    pub fn anisette_server(&self) -> Option<&str> {
        self.anisette_server.as_deref()
    }

    pub fn set_anisette_server_sync(&mut self, server: Option<String>) -> Result<(), Error> {
        self.anisette_server = server;
        self.save_sync()
    }

    /// Where devices are on another network, by UDID.
    pub fn remote_addresses(&self) -> &HashMap<String, String> {
        &self.remote_addresses
    }

    pub fn set_remote_address_sync(
        &mut self,
        udid: &str,
        address: Option<String>,
    ) -> Result<(), Error> {
        match address {
            Some(address) => self.remote_addresses.insert(udid.to_string(), address),
            None => self.remote_addresses.remove(udid),
        };
        self.save_sync()
    }

    /// How many days before it expires an app is refreshed.
    pub fn refresh_days(&self) -> i64 {
        self.refresh_days.unwrap_or(DEFAULT_REFRESH_DAYS)
    }

    /// Also moves the next refresh of the apps that are already installed.
    pub fn set_refresh_days_sync(&mut self, days: i64) -> Result<(), Error> {
        self.refresh_days = Some(days);
        let devices = self.refreshes.values_mut();
        for app in devices.flat_map(|device| device.apps.iter_mut().chain(&mut device.removed)) {
            if let Some(expires_at) = app.expires_at {
                app.scheduled_refresh = expires_at - chrono::Duration::days(days);
            }
        }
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

    /// Forgets an app, whether or not it was removed, and returns the paths of its stored copies.
    pub fn remove_refresh_app_sync(
        &mut self,
        udid: &str,
        bundle_id: &str,
    ) -> Result<Vec<PathBuf>, Error> {
        let Some(device) = self.refreshes.get_mut(udid) else {
            return Ok(Vec::new());
        };
        let is_it = |app: &mut RefreshApp| app.bundle_id.as_deref() == Some(bundle_id);
        let copies: Vec<PathBuf> = device
            .apps
            .extract_if(.., is_it)
            .chain(device.removed.extract_if(.., is_it))
            .map(|app| app.path)
            .collect();
        if copies.is_empty() {
            return Ok(copies);
        }
        if device.is_empty() {
            self.refreshes.remove(udid);
        }
        self.save_sync()?;
        Ok(copies)
    }

    /// Sets an app aside when it is gone from the device, or takes it back when it returned.
    pub fn set_refresh_app_installed_sync(
        &mut self,
        udid: &str,
        path: &Path,
        is_installed: bool,
    ) -> Result<(), Error> {
        let Some(device) = self.refreshes.get_mut(udid) else {
            return Ok(());
        };
        let (from, to) = if is_installed {
            (&mut device.removed, &mut device.apps)
        } else {
            (&mut device.apps, &mut device.removed)
        };
        to.extend(from.extract_if(.., |app| app.path == path));
        self.save_sync()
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
            .and_then(|device| {
                let mut apps = device.apps.iter_mut().chain(&mut device.removed);
                apps.find(|a| a.path == path)
            })
        else {
            return false;
        };
        f(app);
        true
    }
}

fn token_id(account: GsaAccount) -> Option<String> {
    account.token_id().map(str::to_string)
}

/// Runs after saving, so the file never refers to a token that is gone.
fn forget_token(id: Option<String>, vault: Option<&dyn Vault>) {
    if let (Some(id), Some(vault)) = (id, vault) {
        secrets::forget(vault, &id);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use plume_core::secrets::MemoryVault;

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

    fn account_with_token(token: &str) -> GsaAccount {
        GsaAccount::new(
            "a@test".to_string(),
            String::new(),
            String::new(),
            token.to_string(),
            String::new(),
        )
    }

    #[test]
    fn a_replaced_session_is_refused_until_the_account_signs_in_again() {
        let dir = TestDir::new("replaced");
        let path = Some(dir.0.join("accounts.json"));
        let mut store = AccountStore::load_sync(&path).unwrap();
        store.accounts_add_sync(account("b@test")).unwrap();
        store.accounts_add_sync(account_with_token("old")).unwrap();
        assert!(store.account_to_sign_in_again().is_none());

        store.mark_sessions_replaced_sync().unwrap();
        let mut store = AccountStore::load_sync(&path).unwrap();
        let replaced = store.account_to_sign_in_again().unwrap();
        assert_eq!(replaced.email(), "a@test");
        let error = replaced.token_from(None).unwrap_err();
        assert!(matches!(error, Error::SessionReplaced(_)));

        store.accounts_add_sync(account_with_token("new")).unwrap();
        let signed_in = store.selected_account().unwrap();
        assert_eq!(signed_in.token_from(None).unwrap(), "new");
        assert_eq!(store.account_to_sign_in_again().unwrap().email(), "b@test");
    }

    #[test]
    fn tokens_move_from_the_file_into_the_vault() {
        let dir = TestDir::new("vault");
        let path = Some(dir.0.join("accounts.json"));
        let vault = MemoryVault::default();
        let read = || std::fs::read_to_string(dir.0.join("accounts.json")).unwrap();
        let mut store = AccountStore::load_sync(&path).unwrap();
        store.accounts_add_sync(account_with_token("s3cret")).unwrap();
        assert!(read().contains("s3cret"));

        store.protect_accounts_with(&vault).unwrap();
        assert!(!read().contains("s3cret"));
        let loaded = AccountStore::load_sync(&path).unwrap();
        let account = loaded.selected_account().unwrap();
        assert_eq!(account.token_from(Some(&vault)).unwrap(), "s3cret");

        // Locked is not the same as signed out.
        vault.locked.store(true, Ordering::Relaxed);
        let error = account.token_from(Some(&vault)).unwrap_err();
        assert!(matches!(error, Error::Keychain(_)));
        vault.locked.store(false, Ordering::Relaxed);

        let old = store.insert_account(account_with_token("newer"), Some(&vault));
        forget_token(old, Some(&vault));
        assert_eq!(vault.secrets.lock().unwrap().len(), 1);
        let account = store.selected_account().unwrap();
        assert_eq!(account.token_from(Some(&vault)).unwrap(), "newer");
    }

    #[test]
    fn a_token_stays_in_the_file_when_the_vault_refuses_it() {
        let vault = MemoryVault::default();
        vault.locked.store(true, Ordering::Relaxed);
        let mut store = AccountStore::default();
        store.insert_account(account_with_token("s3cret"), Some(&vault));
        assert!(store.protect_accounts_with(&vault).is_err());
        let account = store.selected_account().unwrap();
        assert_eq!(account.token_from(Some(&vault)).unwrap(), "s3cret");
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
    fn changing_the_refresh_days_moves_the_next_refresh() {
        let mut store = AccountStore::default();
        assert_eq!(store.refresh_days(), 3);
        let expires_at = chrono::Utc::now();
        let mut dated = app("/dated", None);
        dated.expires_at = Some(expires_at);
        let undated = app("/undated", None);
        let kept = undated.scheduled_refresh;
        store.refreshes.insert(
            "udid".to_string(),
            RefreshDevice {
                udid: "udid".to_string(),
                name: String::new(),
                account: String::new(),
                apps: vec![dated, undated],
                removed: Vec::new(),
                is_mac: false,
            },
        );

        store.set_refresh_days_sync(5).unwrap();
        assert_eq!(store.refresh_days(), 5);
        let apps = &store.get_refresh_device("udid").unwrap().apps;
        assert_eq!(apps[0].scheduled_refresh, expires_at - chrono::Duration::days(5));
        assert_eq!(apps[1].scheduled_refresh, kept);
    }

    #[test]
    fn a_removed_app_is_kept_aside_until_it_returns() {
        let dir = TestDir::new("removed_app");
        let path = Some(dir.0.join("accounts.json"));
        let mut store = AccountStore::load_sync(&path).unwrap();
        let mut youtube = app("/youtube", None);
        youtube.bundle_id = Some("youtube".to_string());
        store
            .add_or_update_refresh_device_sync(RefreshDevice {
                udid: "udid".to_string(),
                name: String::new(),
                account: "a@test".to_string(),
                apps: vec![youtube],
                removed: Vec::new(),
                is_mac: false,
            })
            .unwrap();
        let counts = || {
            let store = AccountStore::load_sync(&path).unwrap();
            let device = store.get_refresh_device("udid").unwrap();
            (device.apps.len(), device.removed.len())
        };

        let copy = Path::new("/youtube");
        store.set_refresh_app_installed_sync("udid", copy, false).unwrap();
        assert_eq!(counts(), (0, 1));
        // A reinstall that fails has to say why.
        let fail = |app: &mut RefreshApp| app.last_error = Some("offline".to_string());
        assert!(store.update_refresh_app_sync("udid", copy, fail).unwrap());
        assert!(store.get_refresh_device("udid").unwrap().app(copy).is_some());
        store.set_refresh_app_installed_sync("udid", copy, true).unwrap();
        assert_eq!(counts(), (1, 0));

        store.set_refresh_app_installed_sync("udid", copy, false).unwrap();
        let copies = store.remove_refresh_app_sync("udid", "youtube").unwrap();
        assert_eq!(copies, [copy]);
        assert!(store.refreshes().is_empty());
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
                removed: Vec::new(),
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
