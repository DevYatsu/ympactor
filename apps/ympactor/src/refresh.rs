use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use plume_core::{
    CertificateIdentity, MobileProvision, developer::DeveloperSession,
};
use plume_store::{AccountStore, RefreshApp, RefreshDevice, RefreshRecord, refresh_backoff};
use rust_i18n::t;
use plume_utils::{Bundle, Device, Signer, SignerEmbedding, SignerMode, SignerOptions};
use tokio::sync::watch;

use crate::defaults::get_data_path;
use crate::subscriptions::InstallStep;

pub type ConnectedDevices = Arc<Mutex<HashMap<String, Device>>>;

/// UDIDs being refreshed. Process-wide: a manual refresh builds its own `RefreshDaemon`
/// and must not run alongside the background one.
static ACTIVE_TASKS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

pub(crate) fn is_refreshing() -> bool {
    ACTIVE_TASKS.lock().is_ok_and(|tasks| !tasks.is_empty())
}

/// An app that is being refreshed, or waits for its turn.
#[derive(Debug, Clone, PartialEq)]
pub struct Refreshing {
    pub udid: String,
    pub path: PathBuf,
    pub app: String,
    pub device: String,
    /// `None` while it waits for its device or for another refresh.
    pub step: Option<InstallStep>,
    pub percent: i32,
    /// In bytes per second, while the app is sent.
    pub speed: Option<u64>,
}

impl Refreshing {
    fn is(&self, udid: &str, path: &Path) -> bool {
        self.udid == udid && self.path == path
    }
}

/// What the window and the tray show, for manual and automatic refreshes alike.
static REFRESHES: LazyLock<watch::Sender<Vec<Refreshing>>> =
    LazyLock::new(|| watch::Sender::new(Vec::new()));

pub(crate) fn watch_refreshes() -> watch::Receiver<Vec<Refreshing>> {
    REFRESHES.subscribe()
}

fn report(udid: &str, path: &Path, step: InstallStep, percent: i32) {
    report_speed(udid, path, step, percent, None);
}

fn report_speed(udid: &str, path: &Path, step: InstallStep, percent: i32, speed: Option<u64>) {
    REFRESHES.send_modify(|list| {
        if let Some(entry) = list.iter_mut().find(|entry| entry.is(udid, path)) {
            entry.step = Some(step);
            entry.percent = percent;
            entry.speed = speed;
        }
    });
}

/// Keeps an app listed in [`REFRESHES`] until its refresh ends.
pub struct QueuedRefresh {
    udid: String,
    path: PathBuf,
}

impl QueuedRefresh {
    /// `None` when the app is listed already: refreshing it twice is useless.
    pub fn new(device: &RefreshDevice, app: &RefreshApp) -> Option<Self> {
        let is_new = REFRESHES.send_if_modified(|list| {
            let is_new = !list.iter().any(|entry| entry.is(&device.udid, &app.path));
            if is_new {
                list.push(Refreshing {
                    udid: device.udid.clone(),
                    path: app.path.clone(),
                    app: app.display_name().to_string(),
                    device: device.name.clone(),
                    step: None,
                    percent: 0,
                    speed: None,
                });
            }
            is_new
        });
        is_new.then(|| Self {
            udid: device.udid.clone(),
            path: app.path.clone(),
        })
    }
}

impl Drop for QueuedRefresh {
    fn drop(&mut self) {
        REFRESHES.send_modify(|list| list.retain(|entry| !entry.is(&self.udid, &self.path)));
    }
}

struct RefreshGuard {
    udid: String,
}

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        if let Ok(mut tasks) = ACTIVE_TASKS.lock() {
            tasks.remove(&self.udid);
            log::debug!("Released lock for device {}", self.udid);
        }
    }
}

/// How long an app that was removed from a connected device may stay listed.
const REMOVAL_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// A device on Wi-Fi may fall asleep before it answers.
const REMOVAL_CHECK_TIMEOUT: Duration = Duration::from_secs(15);

pub struct RefreshDaemon {
    store_path: std::path::PathBuf,
    connected_devices: ConnectedDevices,
    tick_interval: Duration,
    full_check_interval: Duration,
    last_full_check: Mutex<Option<Instant>>,
    last_removal_check: Mutex<Option<Instant>>,
    seen_udids: Mutex<HashSet<String>>,
    expiry_warnings: Mutex<HashMap<(String, PathBuf), DateTime<Utc>>>,
}

pub(crate) fn notify(body: &str) {
    notify_rust::Notification::new()
        .summary(crate::APP_NAME)
        .body(body)
        .show()
        .ok();
}

impl RefreshDaemon {
    pub fn new() -> Self {
        Self {
            store_path: get_data_path().join("accounts.json"),
            connected_devices: Arc::new(Mutex::new(HashMap::new())),
            tick_interval: Duration::from_secs(5),
            full_check_interval: Duration::from_secs(60 * 3), // Full check every 3 minutes
            // Run a full check on the first tick, like the old 3-minute loop did.
            last_full_check: Mutex::new(None),
            last_removal_check: Mutex::new(None),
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

            let mut is_failing = false;
            loop {
                let result = rt.block_on(self.tick());
                if let Err(e) = &result {
                    log::error!("Refresh daemon error: {}", e);
                    // Not again every few seconds, until it works.
                    if !is_failing {
                        notify(&t!("notify_refresh_stopped", error = e));
                    }
                }
                is_failing = result.is_err();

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

        // Before the refreshes, which have nothing to do for an app that is gone.
        let removal_check_due = {
            let mut last = self
                .last_removal_check
                .lock()
                .map_err(|_| "Failed to lock check timer".to_string())?;
            let is_due = !newly_connected.is_empty()
                || last.is_none_or(|t| t.elapsed() >= REMOVAL_CHECK_INTERVAL);
            if is_due {
                *last = Some(Instant::now());
            }
            is_due
        };
        if removal_check_due {
            self.check_installed_apps().await?;
        }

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
            if last.is_none_or(|t| t.elapsed() >= self.full_check_interval) || device_became_due {
                *last = Some(Instant::now());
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

    /// Sets aside the apps that the user removed from a connected device, and takes back
    /// those that returned.
    async fn check_installed_apps(&self) -> Result<(), String> {
        let store = AccountStore::load(&Some(self.store_path.clone()))
            .await
            .map_err(|e| format!("Failed to load account store: {}", e))?;
        let devices = self
            .connected_devices
            .lock()
            .map(|devices| devices.clone())
            .unwrap_or_default();

        for (udid, refresh_device) in store.refreshes() {
            let Some(device) = devices.get(udid).filter(|device| !device.is_mac) else {
                continue;
            };
            let bundle_ids: Vec<String> = refresh_device
                .all_apps()
                .filter_map(|app| app.bundle_id.clone())
                .collect();
            if bundle_ids.is_empty() || self.is_busy(udid) {
                continue;
            }
            let installed = match tokio::time::timeout(
                REMOVAL_CHECK_TIMEOUT,
                device.installed_among(bundle_ids),
            )
            .await
            {
                Ok(Ok(installed)) => installed,
                Ok(Err(e)) => {
                    log::debug!("{udid} does not say which apps it has: {e}");
                    continue;
                }
                Err(_) => continue,
            };
            // A refresh that started since may be putting an app back.
            if self.is_busy(udid) {
                continue;
            }
            for (app, is_installed) in changed_apps(refresh_device, &installed) {
                set_installed(refresh_device, app, is_installed)?;
            }
        }
        Ok(())
    }

    async fn check_and_refresh(&self) -> Result<(), String> {
        let mut store = AccountStore::load(&Some(self.store_path.clone()))
            .await
            .map_err(|e| format!("Failed to load account store: {}", e))?;

        // Older versions kept refreshes after their account was removed.
        let orphaned: HashSet<String> = store
            .refreshes()
            .values()
            .flat_map(|device| device.apps.iter().map(|app| device.account_for(app)))
            .filter(|email| store.get_account(email).is_none())
            .map(str::to_string)
            .collect();
        for email in orphaned {
            log::info!("Dropping refreshes whose account was removed");
            remove_account(&mut store, &email)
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

            let apps = apps_to_refresh(refresh_device, now);
            if apps.is_empty() {
                continue;
            }

            // We check for active tasks here to prevent the background loop
            // from even starting a wait if a manual refresh is already running.
            if self.is_busy(udid) {
                log::info!(
                    "Device {} is already being processed. Skipping for now.",
                    udid
                );
                continue;
            }

            if !connected.contains(udid) {
                log::debug!(
                    "{} app(s) due for refresh on {}, but no matching connected device was found. Retrying on the next check.",
                    apps.len(),
                    udid,
                );
                continue;
            }

            // Queue the whole batch up front so the UI and tray show every app waiting.
            let queue: Vec<_> = apps
                .into_iter()
                .filter_map(|app| Some((app, QueuedRefresh::new(refresh_device, app)?)))
                .collect();

            for (app, _queued) in queue {
                let device = self
                    .connected_devices
                    .lock()
                    .ok()
                    .and_then(|devices| devices.get(udid).cloned());
                let Some(device) = device else {
                    log::debug!(
                        "Device {} disconnected before refreshing {:?}. Retrying on the next check.",
                        udid,
                        app.path,
                    );
                    break;
                };

                log::info!("App at {:?} needs refresh for device {}", app.path, udid);
                if let Err(e) = self.refresh_app(&store, refresh_device, app, &device).await {
                    log::error!("Error refreshing app: {}", e);
                    self.record_refresh_failure(refresh_device, app, &e, false)
                        .await;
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
            notify(&t!(
                "notify_expiring",
                app = app.display_name(),
                device = refresh_device.name.clone()
            ));
        }
    }

    /// Records a failed refresh attempt with backoff. Reloads the store from disk
    /// first so the write is never based on a stale copy.
    async fn record_refresh_failure(
        &self,
        refresh_device: &RefreshDevice,
        app: &plume_store::RefreshApp,
        error: &str,
        is_manual: bool,
    ) {
        let Ok(mut store) = AccountStore::load(&Some(self.store_path.clone())).await else {
            log::error!("Failed to reload account store after a refresh failure");
            return;
        };
        let now = Utc::now();
        let mut failure_count = 0;
        store.push_refresh_record(RefreshRecord {
            app: app.display_name().to_string(),
            device: refresh_device.name.clone(),
            at: now,
            error: Some(error.to_string()),
        });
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
        // Only the first failure of a streak notifies, unless the user is waiting for it.
        if failure_count == 1 || is_manual {
            notify(&t!(
                "notify_refresh_failed",
                app = app.display_name(),
                device = refresh_device.name.clone(),
                error = error
            ));
        }
    }

    fn is_busy(&self, udid: &str) -> bool {
        ACTIVE_TASKS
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
            let mut tasks = ACTIVE_TASKS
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
        };

        let is_installed = if let Some(bundle_id) = app.bundle_id.as_deref() {
            device
                .is_app_installed(bundle_id)
                .await
                .map_err(|e| format!("Failed to check if app is installed: {}", e))?
        } else {
            false
        };
        // Only the user asks for an app that was removed: it is installed again.
        let was_removed = refresh_device.is_removed(app);
        if !device.is_mac && app.bundle_id.is_some() && !is_installed && !was_removed {
            return set_installed(refresh_device, app, false);
        }

        log::info!("Starting refresh for app at {:?}", app.path);
        let _awake = device.keep_awake().await;

        let udid = refresh_device.udid.as_str();
        report(udid, &app.path, InstallStep::VerifyAccount, 10);

        let account = store
            .get_account(refresh_device.account_for(app))
            .ok_or_else(|| format!("Account {} not found", refresh_device.account_for(app)))?;

        let session = DeveloperSession::new(
            account.adsid().clone(),
            crate::subscriptions::session_token(account)?,
            plume_store::anisette_configuration(),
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
        let certificate_serial = identity.serial_number.clone();

        // Determine if we need to reinstall:
        // - Mac devices always need reinstalling
        // - If the certificate changed since the app was signed, we need to reinstall:
        //   a new profile does not cover a signature made with a revoked certificate
        // - If we can't tell whether the app is installed, we need to reinstall
        // - If the app is installed and the certificate is the same, we can just update profiles
        let needs_reinstall = device.is_mac
            || identity.new
            || app.certificate_serial != certificate_serial
            || !is_installed;

        report(udid, &app.path, InstallStep::RegisterDevice, 30);

        if needs_reinstall {
            self.resign_and_reinstall(app, device, &session, team_id, identity)
                .await?;
        } else {
            log::info!(
                "Certificate exists and app is installed, updating provisioning profiles..."
            );
            self.update_provisioning_profiles(app, device, &session, team_id)
                .await?;
        }

        report(udid, &app.path, InstallStep::SaveForRefresh, 95);
        if was_removed {
            set_installed(refresh_device, app, true)?;
        }
        self.update_refresh_schedule(refresh_device, app, certificate_serial)
            .await?;

        log::info!("Successfully refreshed app at {:?}", app.path);

        Ok(())
    }

    async fn resign_and_reinstall(
        &self,
        app: &plume_store::RefreshApp,
        device: &Device,
        session: &DeveloperSession,
        team_id: &str,
        signing_identity: CertificateIdentity,
    ) -> Result<(), String> {
        let team_id_string = team_id.to_string();
        session
            .qh_ensure_device(&team_id_string, &device.name, &device.udid)
            .await
            .map_err(|e| format!("Failed to ensure device: {}", e))?;

        let bundle =
            Bundle::new(app.path.clone()).map_err(|e| format!("Failed to create bundle: {}", e))?;

        let mut signer = Signer::new(Some(signing_identity), signer_options(app));
        report(&device.udid, &app.path, InstallStep::Sign, 40);

        signer
            .register_bundle(&bundle, session, &team_id.to_string(), true)
            .await
            .map_err(|e| format!("Failed to register bundle: {}", e))?;

        signer
            .sign_bundle(&bundle)
            .await
            .map_err(|e| format!("Failed to sign bundle: {}", e))?;

        report(&device.udid, &app.path, InstallStep::Send, 70);

        if !device.is_mac {
            let (udid, path) = (device.udid.clone(), app.path.clone());
            device
                .install_app(&app.path, move |progress| {
                    let (step, percent, speed) = InstallStep::of(progress);
                    report_speed(&udid, &path, step, percent, speed);
                    async {}
                })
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

        let mut signer = Signer::new(None, signer_options(app));
        report(&device.udid, &app.path, InstallStep::Sign, 40);

        signer
            .register_bundle(&bundle, session, &team_id.to_string(), true)
            .await
            .map_err(|e| format!("Failed to register bundle: {}", e))?;

        report(&device.udid, &app.path, InstallStep::Send, 80);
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
        certificate_serial: Option<String>,
    ) -> Result<(), String> {
        let embedded_prov_path = app.path.join("embedded.mobileprovision");
        if !embedded_prov_path.exists() {
            return Err("embedded.mobileprovision not found".to_string());
        }

        let provision = MobileProvision::load_with_path(&embedded_prov_path)
            .map_err(|e| format!("Failed to load mobile provision: {}", e))?;

        let expiration_date = *provision.expiration_date();
        let expires_at = expiration_date
            .to_xml_format()
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap_or_else(|_| Utc::now() + chrono::Duration::days(4));
        // Reload from disk: the store loaded at the start of the cycle is stale
        // by now, and saving it would overwrite the schedules of other apps
        // refreshed in the same cycle.
        let mut store = AccountStore::load(&Some(self.store_path.clone()))
            .await
            .map_err(|e| format!("Failed to load account store: {}", e))?;

        let scheduled_refresh = expires_at - chrono::Duration::days(store.refresh_days());

        let now = Utc::now();
        store.push_refresh_record(RefreshRecord {
            app: app.display_name().to_string(),
            device: refresh_device.name.clone(),
            at: now,
            error: None,
        });
        let updated = store
            .update_refresh_app_sync(&refresh_device.udid, &app.path, |a| {
                a.scheduled_refresh = scheduled_refresh;
                a.expires_at = Some(expires_at);
                a.certificate_serial = certificate_serial;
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

/// An app to refresh, by device UDID and stored path.
pub type RefreshTarget = (String, PathBuf);

/// Every app that is not paused, on the devices in `connected`.
pub fn refreshable_apps(store: &AccountStore, connected: &HashSet<String>) -> Vec<RefreshTarget> {
    store
        .refreshes()
        .iter()
        .filter(|(udid, _)| connected.contains(*udid))
        .flat_map(|(udid, device)| {
            let enabled = device.apps.iter().filter(|app| app.enabled);
            enabled.map(move |app| (udid.clone(), app.path.clone()))
        })
        .collect()
}

/// Refreshes the apps one after the other, whatever their schedule, and returns how many
/// failed. Each failure is recorded and notified.
pub async fn refresh_now(devices: ConnectedDevices, queue: Vec<QueuedRefresh>) -> usize {
    const DEVICE_TIMEOUT: Duration = Duration::from_secs(60);

    let daemon = RefreshDaemon::new();
    let mut failed = 0;
    for queued in queue {
        let (udid, path) = (&queued.udid, &queued.path);
        // The background daemon may be refreshing this device.
        while daemon.is_busy(udid) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        // Reload each time: the previous refresh changed the store.
        let Ok(store) = AccountStore::load(&Some(daemon.store_path.clone())).await else {
            failed += 1;
            continue;
        };
        let Some((refresh_device, app)) = store.get_refresh_device(udid).and_then(|device| {
            let app = device.app(path)?;
            Some((device, app))
        }) else {
            continue;
        };

        let start = Instant::now();
        let device = loop {
            let device = devices.lock().ok().and_then(|d| d.get(udid).cloned());
            if device.is_some() || start.elapsed() > DEVICE_TIMEOUT {
                break device;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        let result = match device {
            Some(device) => {
                daemon
                    .refresh_app(&store, refresh_device, app, &device)
                    .await
            }
            None => Err(t!("install_error_no_device").to_string()),
        };
        if let Err(e) = result {
            log::error!("Failed to refresh app at {path:?} on device {udid}: {e}");
            failed += 1;
            daemon
                .record_refresh_failure(refresh_device, app, &e, true)
                .await;
        }
    }
    failed
}

/// The options an app must be re-signed with to match how it was first installed.
fn signer_options(app: &plume_store::RefreshApp) -> SignerOptions {
    SignerOptions {
        mode: SignerMode::Pem,
        embedding: SignerEmbedding {
            single_profile: app.single_profile,
        },
        ..Default::default()
    }
}

/// The apps that left the device or came back since the last check, and whether they are
/// installed now. One without a bundle ID can't be looked up.
fn changed_apps<'a>(
    device: &'a RefreshDevice,
    installed: &HashSet<String>,
) -> Vec<(&'a RefreshApp, bool)> {
    let is_installed = |app: &RefreshApp| Some(installed.contains(app.bundle_id.as_ref()?));
    let gone = device.apps.iter().filter(|app| is_installed(app) == Some(false));
    let back = device.removed.iter().filter(|app| is_installed(app) == Some(true));
    gone.map(|app| (app, false)).chain(back.map(|app| (app, true))).collect()
}

/// Stops refreshing an app that the user removed from the device, and says so, or starts again
/// once it is back. Its copy and its App ID are kept for that: free accounts can only register
/// a few.
fn set_installed(
    device: &RefreshDevice,
    app: &RefreshApp,
    is_installed: bool,
) -> Result<(), String> {
    // By path: the app may have been installed again since, which made another copy.
    AccountStore::load_sync(&Some(get_data_path().join("accounts.json")))
        .and_then(|mut store| {
            store.set_refresh_app_installed_sync(&device.udid, &app.path, is_installed)
        })
        .map_err(|e| format!("Failed to update account store: {}", e))?;
    log::info!("{} is installed: {is_installed}", app.display_name());
    if !is_installed {
        notify(&t!(
            "notify_app_removed",
            app = app.display_name(),
            device = device.name.clone()
        ));
    }
    Ok(())
}

/// Forgets an app that was uninstalled from Ympactor or replaced, and deletes its copies.
pub fn forget_app(udid: &str, bundle_id: &str) -> Result<(), plume_core::Error> {
    let mut store = AccountStore::load_sync(&Some(get_data_path().join("accounts.json")))?;
    for copy in store.remove_refresh_app_sync(udid, bundle_id)? {
        if copy.starts_with(get_data_path().join("refresh_store")) {
            std::fs::remove_dir_all(copy).ok();
        }
    }
    Ok(())
}

/// Removes an account, the refreshes it signed, and their stored app copies.
pub fn remove_account(store: &mut AccountStore, email: &str) -> Result<(), plume_core::Error> {
    let refresh_store = get_data_path().join("refresh_store");
    let copies: Vec<PathBuf> = store
        .refreshes()
        .values()
        .flat_map(|device| device.all_apps().map(move |app| (device, app)))
        .filter(|(device, app)| device.account_for(app) == email)
        .map(|(_, app)| app.path.clone())
        .filter(|path| path.starts_with(&refresh_store))
        .collect();

    store.accounts_remove_sync(email)?;
    for copy in copies {
        // Ignore errors: the store entries are already gone.
        std::fs::remove_dir_all(copy).ok();
    }
    Ok(())
}

/// An app is due when it is enabled, its scheduled refresh time has passed,
/// and any backoff from a previous failure has elapsed.
fn is_due(app: &plume_store::RefreshApp, now: DateTime<Utc>) -> bool {
    app.enabled && app.scheduled_refresh <= now && app.next_attempt.is_none_or(|t| t <= now)
}

/// Apps on `device` to refresh in this cycle, due ones first.
///
/// Once any app on the device is due, every other enabled app on the same device
/// that is not in failure backoff and was not refreshed in the last hour is
/// refreshed in the same pass, so apps installed or refreshed moments apart stay
/// in sync instead of leaving the others behind.
fn apps_to_refresh<'a>(device: &'a RefreshDevice, now: DateTime<Utc>) -> Vec<&'a RefreshApp> {
    if !device.apps.iter().any(|app| is_due(app, now)) {
        return Vec::new();
    }
    let recently_refreshed = |app: &RefreshApp| {
        app.last_refreshed
            .is_some_and(|t| now - t < chrono::Duration::hours(1))
    };
    let due = device.apps.iter().filter(|app| is_due(app, now));
    let others = device.apps.iter().filter(|app| {
        app.enabled
            && !is_due(app, now)
            && app.next_attempt.is_none_or(|t| t <= now)
            && !recently_refreshed(app)
    });
    due.chain(others).collect()
}

pub fn spawn_refresh_daemon() -> (thread::JoinHandle<()>, ConnectedDevices) {
    let daemon = RefreshDaemon::new();
    let devices = daemon.connected_devices();
    let handle = daemon.spawn();
    (handle, devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_that_left_or_came_back_are_noticed() {
        let app = |name: &str, bundle_id: Option<&str>| {
            serde_json::json!({
                "path": format!("/tmp/{name}.app"),
                "name": name,
                "bundle_id": bundle_id,
                "scheduled_refresh": Utc::now(),
            })
        };
        let device: RefreshDevice = serde_json::from_value(serde_json::json!({
            "udid": "", "name": "", "account": "", "is_mac": false,
            "apps": [app("kept", Some("a.kept")), app("gone", Some("a.gone")), app("old", None)],
            "removed": [app("back", Some("a.back")), app("away", Some("a.away"))],
        }))
        .unwrap();
        let installed = HashSet::from(["a.kept".to_string(), "a.back".to_string()]);
        let changed: Vec<_> = changed_apps(&device, &installed)
            .into_iter()
            .map(|(app, is_installed)| (app.display_name(), is_installed))
            .collect();
        assert_eq!(changed, [("gone", false), ("back", true)]);
    }

    #[test]
    fn an_app_is_listed_once_until_its_refresh_ends() {
        let app: RefreshApp = serde_json::from_value(serde_json::json!({
            "path": "/tmp/listed-once.app",
            "name": "Demo",
            "scheduled_refresh": Utc::now(),
        }))
        .unwrap();
        let device: RefreshDevice = serde_json::from_value(serde_json::json!({
            "udid": "listed-once",
            "name": "Phone",
            "account": "",
            "apps": [],
            "is_mac": false,
        }))
        .unwrap();
        let listed = || {
            let list = watch_refreshes().borrow().clone();
            list.into_iter().find(|entry| entry.udid == "listed-once")
        };

        let queued = QueuedRefresh::new(&device, &app).unwrap();
        assert!(QueuedRefresh::new(&device, &app).is_none());
        assert_eq!(listed().unwrap().step, None);

        report(&device.udid, &app.path, InstallStep::Sign, 40);
        let entry = listed().unwrap();
        assert_eq!((entry.step, entry.percent), (Some(InstallStep::Sign), 40));

        drop(queued);
        assert!(listed().is_none());
    }

    #[test]
    fn due_device_refreshes_all_eligible_apps_together() {
        let now = Utc::now();
        let make_app = |name: &str, scheduled: DateTime<Utc>, enabled: bool, next_attempt: Option<DateTime<Utc>>, last_refreshed: Option<DateTime<Utc>>| {
            serde_json::json!({
                "path": format!("/tmp/{name}.app"),
                "name": name,
                "scheduled_refresh": scheduled,
                "enabled": enabled,
                "next_attempt": next_attempt,
                "last_refreshed": last_refreshed,
            })
        };

        let none_due: RefreshDevice = serde_json::from_value(serde_json::json!({
            "udid": "u", "name": "Phone", "account": "", "is_mac": false,
            "apps": [
                make_app("a", now + chrono::Duration::minutes(1), true, None, None),
                make_app("b", now + chrono::Duration::minutes(2), true, None, None),
            ],
        }))
        .unwrap();
        assert!(apps_to_refresh(&none_due, now).is_empty());

        let device: RefreshDevice = serde_json::from_value(serde_json::json!({
            "udid": "u", "name": "Phone", "account": "", "is_mac": false,
            "apps": [
                make_app("later", now + chrono::Duration::minutes(5), true, None, None),
                make_app("due", now - chrono::Duration::seconds(1), true, None, None),
                make_app("paused", now + chrono::Duration::minutes(5), false, None, None),
                make_app("backoff", now + chrono::Duration::minutes(5), true, Some(now + chrono::Duration::minutes(3)), None),
                make_app("recent", now + chrono::Duration::days(4), true, None, Some(now - chrono::Duration::minutes(10))),
                make_app("old_refresh", now + chrono::Duration::days(1), true, None, Some(now - chrono::Duration::hours(2))),
            ],
        }))
        .unwrap();
        let names: Vec<_> = apps_to_refresh(&device, now)
            .into_iter()
            .map(RefreshApp::display_name)
            .collect();
        assert_eq!(names, ["due", "later", "old_refresh"]);
    }
}
