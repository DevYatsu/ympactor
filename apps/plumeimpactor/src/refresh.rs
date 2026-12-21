use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use plume_core::{
    AnisetteConfiguration, CertificateIdentity, MobileProvision, developer::DeveloperSession,
};
use plume_store::{AccountStore, RefreshDevice, refresh_backoff};
use plume_utils::{Bundle, Device, Signer, SignerMode, SignerOptions};

use crate::defaults::get_data_path;

pub type ConnectedDevices = Arc<Mutex<HashMap<String, Device>>>;

struct RefreshGuard {
    udid: String,
    tasks: Arc<Mutex<HashSet<String>>>,
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.remove(&self.udid);
            log::debug!("Released lock for device {}", self.udid);
        }
    }
}

pub struct RefreshDaemon {
    store_path: std::path::PathBuf,
    connected_devices: ConnectedDevices,
    active_tasks: Arc<Mutex<HashSet<String>>>,
    tick_interval: Duration,
    full_check_interval: Duration,
    last_full_check: Mutex<Instant>,
    seen_udids: Mutex<HashSet<String>>,
    expiry_warnings: Mutex<HashMap<(String, PathBuf), DateTime<Utc>>>,
}

impl RefreshDaemon {
    pub fn new() -> Self {
        Self {
            store_path: get_data_path().join("accounts.json"),
            connected_devices: Arc::new(Mutex::new(HashMap::new())),
            active_tasks: Arc::new(Mutex::new(HashSet::new())),
            tick_interval: Duration::from_secs(5),
            full_check_interval: Duration::from_secs(60 * 3), // Full check every 3 minutes
            // Run a full check on the first tick, like the old 3-minute loop did.
            last_full_check: Mutex::new(Instant::now() - Duration::from_secs(60 * 3)),
            seen_udids: Mutex::new(HashSet::new()),
            expiry_warnings: Mutex::new(HashMap::new()),
        }
    }

    pub fn connected_devices(&self) -> ConnectedDevices {
        self.connected_devices.clone()
    }

    pub fn spawn(self) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();

            loop {
                if let Err(e) = rt.block_on(self.tick()) {
                    log::error!("Refresh daemon error: {}", e);
                    notify_rust::Notification::new()
                        .summary("Ympactor")
                        .body(&format!("Failed to refresh: {}", e))
                        .show()
                        .ok();
                }

                thread::sleep(self.tick_interval);
            }
        })
    }

    /// One daemon tick. Wakes every few seconds; runs a full check when 3 minutes
    /// have passed since the last one, or when a newly connected device has an
    /// app due for refresh.
    async fn tick(&self) -> Result<(), String> {
        let connected: HashSet<String> = self
            .connected_devices
            .lock()
            .map(|devices| devices.keys().cloned().collect())
            .unwrap_or_default();

        let newly_connected: HashSet<String> = {
            let mut seen = self
                .seen_udids
                .lock()
                .map_err(|_| "Failed to lock seen devices".to_string())?;
            let new: HashSet<String> = connected.difference(&seen).cloned().collect();
            *seen = connected;
            new
        };

        let mut device_became_due = false;
        if !newly_connected.is_empty() {
            let store = AccountStore::load(&Some(self.store_path.clone()))
                .await
                .map_err(|e| format!("Failed to load account store: {}", e))?;
            let now = Utc::now();
            device_became_due = newly_connected.iter().any(|udid| {
                store
                    .get_refresh_device(udid)
                    .is_some_and(|device| device.apps.iter().any(|app| is_due(app, now)))
            });
        }

        let full_check_due = {
            let mut last = self
                .last_full_check
                .lock()
                .map_err(|_| "Failed to lock check timer".to_string())?;
            if last.elapsed() >= self.full_check_interval || device_became_due {
                *last = Instant::now();
                true
            } else {
                false
            }
        };

        if full_check_due {
            self.check_and_refresh().await?;
        }

        Ok(())
    }

    async fn check_and_refresh(&self) -> Result<(), String> {
        let mut store = AccountStore::load(&Some(self.store_path.clone()))
            .await
            .map_err(|e| format!("Failed to load account store: {}", e))?;

        // Older versions kept refreshes after their account was removed.
        let orphaned: Vec<String> = store
            .refreshes()
            .iter()
            .filter(|(_, device)| store.get_account(&device.account).is_none())
            .map(|(udid, _)| udid.clone())
            .collect();
        for udid in orphaned {
            log::info!("Dropping refreshes for {udid}: their account was removed");
            store
                .remove_refresh_device(&udid)
                .await
                .map_err(|e| format!("Failed to update account store: {}", e))?;
        }

        let now = Utc::now();
        let connected: HashSet<String> = self
            .connected_devices
            .lock()
            .map(|devices| devices.keys().cloned().collect())
            .unwrap_or_default();

        for (udid, refresh_device) in store.refreshes() {
            // Warn once a day when an enabled app is about to expire while its
            // device is disconnected, so the user can connect it in time.
            if !connected.contains(udid) {
                self.maybe_warn_expiry(udid, refresh_device, now);
            }

            for app in &refresh_device.apps {
                if !is_due(app, now) {
                    continue;
                }

                // We check for active tasks here to prevent the background loop
                // from even starting a wait if a manual refresh is already running.
                if self.is_busy(udid) {
                    log::info!(
                        "Device {} is already being processed. Skipping this app for now.",
                        udid
                    );
                    continue;
                }

                log::info!("App at {:?} needs refresh for device {}", app.path, udid);

                let device = self
                    .connected_devices
                    .lock()
                    .ok()
                    .and_then(|devices| devices.get(udid).cloned());

                let Some(device) = device else {
                    log::debug!(
                        "App at {:?} is due for refresh on {}, but no matching connected device was found. Retrying on the next check.",
                        app.path,
                        udid,
                    );
                    continue;
                };

                if let Err(e) = self.refresh_app(&store, refresh_device, app, &device).await {
                    log::error!("Error refreshing app: {}", e);
                    self.record_refresh_failure(refresh_device, app, &e).await;
                }
            }
        }

        Ok(())
    }

    /// Sends at most one expiry warning per app per 24 hours.
    fn maybe_warn_expiry(&self, udid: &str, refresh_device: &RefreshDevice, now: DateTime<Utc>) {
        let Ok(mut warnings) = self.expiry_warnings.lock() else {
            return;
        };
        for app in &refresh_device.apps {
            if !app.enabled {
                continue;
            }
            let Some(expires_at) = app.expires_at else {
                continue;
            };
            // Only apps expiring within the next 24 hours.
            if expires_at <= now || expires_at > now + chrono::Duration::hours(24) {
                continue;
            }
            let key = (udid.to_string(), app.path.clone());
            if warnings
                .get(&key)
                .is_some_and(|last| now - *last < chrono::Duration::hours(24))
            {
                continue;
            }
            warnings.insert(key, now);
            notify_rust::Notification::new()
                .summary("Ympactor")
                .body(&format!(
                    "Connect {} to refresh {} before it expires",
                    refresh_device.name,
                    app.name.as_deref().unwrap_or("your app")
                ))
                .show()
                .ok();
        }
    }

    /// Records a failed refresh attempt with backoff. Reloads the store from disk
    /// first so the write is never based on a stale copy.
    async fn record_refresh_failure(
        &self,
        refresh_device: &RefreshDevice,
        app: &plume_store::RefreshApp,
        error: &str,
    ) {
        let Ok(mut store) = AccountStore::load(&Some(self.store_path.clone())).await else {
            log::error!("Failed to reload account store after a refresh failure");
            return;
        };
        let now = Utc::now();
        let mut failure_count = 0;
        let updated = store
            .update_refresh_app_sync(&refresh_device.udid, &app.path, |a| {
                a.last_error = Some(error.to_string());
                a.failure_count += 1;
                failure_count = a.failure_count;
                a.next_attempt = Some(now + refresh_backoff(a.failure_count));
            })
            .unwrap_or(false);
        if !updated {
            log::warn!("Refresh app at {:?} not found in store", app.path);
            return;
        }
        if failure_count == 1 {
            // Only the first failure of a streak notifies; retries stay quiet.
            notify_rust::Notification::new()
                .summary("Ympactor")
                .body(&format!(
                    "Failed to refresh {} for {}: {}",
                    app.name.as_deref().unwrap_or("???"),
                    refresh_device.name,
                    error
                ))
                .show()
                .ok();
        }
    }

    fn is_busy(&self, udid: &str) -> bool {
        self.active_tasks
            .lock()
            .map(|t| t.contains(udid))
            .unwrap_or(false)
    }

    pub async fn refresh_app(
        &self,
        store: &AccountStore,
        refresh_device: &RefreshDevice,
        app: &plume_store::RefreshApp,
        device: &Device,
    ) -> Result<(), String> {
        // Try to acquire the lock for this UDID.
        {
            let mut tasks = self
                .active_tasks
                .lock()
                .map_err(|_| "Failed to lock task registry")?;
            if tasks.contains(&device.udid) {
                log::warn!(
                    "Refresh already in progress for {}. Aborting duplicate.",
                    device.udid
                );
                return Ok(());
            }
            tasks.insert(device.udid.clone());
        }

        // lock is released when this function returns
        let _guard = RefreshGuard {
            udid: device.udid.clone(),
            tasks: self.active_tasks.clone(),
        };

        log::info!("Starting refresh for app at {:?}", app.path);

        if app.failure_count == 0 {
            // Quiet on retries: a failing app should not spam notifications.
            notify_rust::Notification::new()
                .summary("Ympactor")
                .body(&format!(
                    "Started refreshing {} for {}",
                    app.name.as_deref().unwrap_or("???"),
                    &refresh_device.name
                ))
                .show()
                .ok();
        }

        let account = store
            .get_account(&refresh_device.account)
            .ok_or_else(|| format!("Account {} not found", refresh_device.account))?;

        let session = DeveloperSession::new(
            account.adsid().clone(),
            account.xcode_gs_token().clone(),
            AnisetteConfiguration::default().set_configuration_path(get_data_path()),
        )
        .await
        .map_err(|e| format!("Failed to create session: {}", e))?;

        let teams_response = session
            .qh_list_teams()
            .await
            .map_err(|e| format!("Failed to list teams: {}", e))?;

        if teams_response.teams.is_empty() {
            return Err("No teams available for this account".to_string());
        }

        let team_id = if account.team_id().is_empty() {
            &teams_response.teams[0].team_id
        } else {
            account.team_id()
        };

        let identity_is_new = {
            let mut on_certificate_reset = crate::certificate_reset::confirm;
            let identity = CertificateIdentity::new_with_session(
                &session,
                get_data_path(),
                None,
                team_id,
                false,
                Some(&mut on_certificate_reset),
            )
            .await
            .map_err(|e| format!("Failed to create identity: {}", e))?;
            identity.new
        };

        let is_installed = if let Some(bundle_id) = app.bundle_id.as_deref() {
            device
                .is_app_installed(bundle_id)
                .await
                .map_err(|e| format!("Failed to check if app is installed: {}", e))?
        } else {
            false
        };

        // Determine if we need to reinstall:
        // - Mac devices always need reinstalling
        // - If the identity is new, we need to reinstall
        // - If the app is not installed, we need to reinstall
        // - If the app is installed and identity is not new, we can just update profiles
        let needs_reinstall = device.is_mac || identity_is_new || !is_installed;

        if needs_reinstall {
            self.resign_and_reinstall(app, device, &session, team_id)
                .await?;
        } else {
            log::info!(
                "Certificate exists and app is installed, updating provisioning profiles..."
            );
            self.update_provisioning_profiles(app, device, &session, team_id)
                .await?;
        }

        self.update_refresh_schedule(refresh_device, app)
            .await?;

        log::info!("Successfully refreshed app at {:?}", app.path);

        notify_rust::Notification::new()
            .summary("Ympactor")
            .body(&format!(
                "Successfully refreshed {} for {}",
                app.name.as_deref().unwrap_or("???"),
                &refresh_device.name
            ))
            .show()
            .ok();

        Ok(())
    }

    async fn resign_and_reinstall(
        &self,
        app: &plume_store::RefreshApp,
        device: &Device,
        session: &DeveloperSession,
        team_id: &str,
    ) -> Result<(), String> {
        let team_id_string = team_id.to_string();
        session
            .qh_ensure_device(&team_id_string, &device.name, &device.udid)
            .await
            .map_err(|e| format!("Failed to ensure device: {}", e))?;

        let bundle =
            Bundle::new(app.path.clone()).map_err(|e| format!("Failed to create bundle: {}", e))?;

        let options = SignerOptions {
            mode: SignerMode::Pem,
            ..Default::default()
        };

        let team_id_string = team_id.to_string();
        let mut on_certificate_reset = crate::certificate_reset::confirm;
        let signing_identity = CertificateIdentity::new_with_session(
            session,
            get_data_path(),
            None,
            &team_id_string,
            false,
            Some(&mut on_certificate_reset),
        )
        .await
        .map_err(|e| format!("Failed to create signing identity: {}", e))?;

        let mut signer = Signer::new(Some(signing_identity), options);

        signer
            .register_bundle(&bundle, session, &team_id.to_string(), true)
            .await
            .map_err(|e| format!("Failed to register bundle: {}", e))?;

        signer
            .sign_bundle(&bundle)
            .await
            .map_err(|e| format!("Failed to sign bundle: {}", e))?;

        if !device.is_mac {
            device
                .install_app(&app.path, |_| async {})
                .await
                .map_err(|e| format!("Failed to install app: {}", e))?;
        } else {
            plume_utils::install_app_mac(&app.path)
                .await
                .map_err(|e| format!("Failed to install app on Mac: {}", e))?;
        }

        Ok(())
    }

    async fn update_provisioning_profiles(
        &self,
        app: &plume_store::RefreshApp,
        device: &Device,
        session: &DeveloperSession,
        team_id: &str,
    ) -> Result<(), String> {
        let bundle =
            Bundle::new(app.path.clone()).map_err(|e| format!("Failed to create bundle: {}", e))?;

        let options = SignerOptions {
            mode: SignerMode::Pem,
            ..Default::default()
        };

        let mut signer = Signer::new(None, options);

        signer
            .register_bundle(&bundle, session, &team_id.to_string(), true)
            .await
            .map_err(|e| format!("Failed to register bundle: {}", e))?;

        for provision in &signer.provisioning_files {
            device
                .install_profile(provision)
                .await
                .map_err(|e| format!("Failed to install profile: {}", e))?;
        }

        Ok(())
    }

    async fn update_refresh_schedule(
        &self,
        refresh_device: &RefreshDevice,
        app: &plume_store::RefreshApp,
    ) -> Result<(), String> {
        let embedded_prov_path = app.path.join("embedded.mobileprovision");
        if !embedded_prov_path.exists() {
            return Err("embedded.mobileprovision not found".to_string());
        }

        let provision = MobileProvision::load_with_path(&embedded_prov_path)
            .map_err(|e| format!("Failed to load mobile provision: {}", e))?;

        let expiration_date = provision.expiration_date().clone();
        let expires_at = expiration_date
            .to_xml_format()
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap_or_else(|_| Utc::now() + chrono::Duration::days(4));
        let scheduled_refresh = expires_at - chrono::Duration::days(3);

        // Reload from disk: the store loaded at the start of the cycle is stale
        // by now, and saving it would overwrite the schedules of other apps
        // refreshed in the same cycle.
        let mut store = AccountStore::load(&Some(self.store_path.clone()))
            .await
            .map_err(|e| format!("Failed to load account store: {}", e))?;

        let now = Utc::now();
        let updated = store
            .update_refresh_app_sync(&refresh_device.udid, &app.path, |a| {
                a.scheduled_refresh = scheduled_refresh;
                a.expires_at = Some(expires_at);
                a.last_refreshed = Some(now);
                a.last_error = None;
                a.failure_count = 0;
                a.next_attempt = None;
            })
            .map_err(|e| format!("Failed to update refresh schedule: {}", e))?;

        if !updated {
            return Err("Refresh app not found in store".to_string());
        }

        log::info!("Next refresh scheduled for: {}", scheduled_refresh);

        Ok(())
    }
}

/// An app is due when it is enabled, its scheduled refresh time has passed,
/// and any backoff from a previous failure has elapsed.
fn is_due(app: &plume_store::RefreshApp, now: DateTime<Utc>) -> bool {
    app.enabled
        && app.scheduled_refresh <= now
        && app.next_attempt.map_or(true, |t| t <= now)
}

pub fn spawn_refresh_daemon() -> (thread::JoinHandle<()>, ConnectedDevices) {
    let daemon = RefreshDaemon::new();
    let devices = daemon.connected_devices();
    let handle = daemon.spawn();
    (handle, devices)
}
