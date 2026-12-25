use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use plume_utils::SignerOptions;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RefreshDevice {
    pub udid: String,          // Device UDID
    pub name: String,          // Device name
    pub account: String,       // Email
    pub apps: Vec<RefreshApp>, // Device apps to refresh
    /// Apps the user removed from the device: not refreshed, but ready to be installed again.
    #[serde(default)]
    pub removed: Vec<RefreshApp>,
    pub is_mac: bool, // m1 sideloading
}

impl RefreshDevice {
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty() && self.removed.is_empty()
    }

    /// The apps on the device, then those that were removed from it.
    pub fn all_apps(&self) -> impl Iterator<Item = &RefreshApp> {
        self.apps.iter().chain(&self.removed)
    }

    pub fn app(&self, path: &Path) -> Option<&RefreshApp> {
        self.all_apps().find(|app| app.path == path)
    }

    pub fn is_removed(&self, app: &RefreshApp) -> bool {
        self.removed.iter().any(|removed| removed.path == app.path)
    }

    /// Email of the account that signs `app`.
    pub fn account_for<'a>(&'a self, app: &'a RefreshApp) -> &'a str {
        app.account.as_deref().unwrap_or(&self.account)
    }
}

fn default_true() -> bool {
    true
}

// Backoff between refresh attempts after failures: 5min, 15min, 1h, 3h, 6h, then 6h forever.
pub fn refresh_backoff(failure_count: u32) -> chrono::Duration {
    const SECONDS: [i64; 5] = [5 * 60, 15 * 60, 3600, 3 * 3600, 6 * 3600];
    let index = failure_count.saturating_sub(1).min(4) as usize;
    chrono::Duration::seconds(SECONDS[index])
}

// custom entitlements not supported
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RefreshApp {
    pub path: PathBuf,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub bundle_id: Option<String>,
    pub scheduled_refresh: DateTime<Utc>, // the scheduled refresh time will happen a day before expiration
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_refreshed: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub failure_count: u32,
    #[serde(default)]
    pub next_attempt: Option<DateTime<Utc>>,
    // Defaults to true so accounts.json files written before auto-refresh
    // existed keep refreshing their apps.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Email of the account that signed this app; None falls back to the device's.
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub single_profile: bool,
    /// Certificate the stored copy was signed with; a different one needs a reinstall.
    #[serde(default)]
    pub certificate_serial: Option<String>,
    /// What the app was installed with, to install a newer version the same way.
    #[serde(default)]
    pub options: Option<SignerOptions>,
}

impl RefreshApp {
    /// When the next automatic attempt happens: a failed refresh waits for its backoff.
    pub fn next_refresh(&self) -> DateTime<Utc> {
        self.next_attempt
            .map_or(self.scheduled_refresh, |t| t.max(self.scheduled_refresh))
    }

    pub fn display_name(&self) -> &str {
        self.name
            .as_deref()
            .or(self.bundle_id.as_deref())
            .unwrap_or("???")
    }
}

/// One finished refresh attempt.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct RefreshRecord {
    pub app: String,
    pub device: String,
    pub at: DateTime<Utc>,
    /// None when the refresh succeeded.
    #[serde(default)]
    pub error: Option<String>,
}

// to support autorefreshing of apps we need to store a modified copy of the app first
// MISAGENT:
//   for this, we can just reregister the bundle and collect the provisioning profiles,
//
// MANUAL (CERTIFICATE REVOKED):
//   we have a modified copy of the app already, we can just resign and register the bundle and attempt to install it

// TODO: replace substrate with ellekit
// TODO: maybe some 26.0 macho fixes.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_json_without_new_fields_deserializes() {
        // accounts.json entries written before the auto-refresh fields existed.
        let json = r#"{
            "path": "/tmp/Payload/app.app",
            "scheduled_refresh": "2030-01-01T00:00:00Z"
        }"#;
        let app: RefreshApp = serde_json::from_str(json).unwrap();
        assert!(app.enabled);
        assert_eq!(app.failure_count, 0);
        assert!(app.expires_at.is_none());
        assert!(app.last_refreshed.is_none());
        assert!(app.last_error.is_none());
        assert!(app.next_attempt.is_none());
        assert!(app.account.is_none());
        assert!(!app.single_profile);
        assert!(app.certificate_serial.is_none());
        assert!(app.options.is_none());
    }

    #[test]
    fn backoff_caps_at_six_hours() {
        assert_eq!(refresh_backoff(1), chrono::Duration::minutes(5));
        assert_eq!(refresh_backoff(2), chrono::Duration::minutes(15));
        assert_eq!(refresh_backoff(5), chrono::Duration::hours(6));
        assert_eq!(refresh_backoff(9), chrono::Duration::hours(6));
    }
}
