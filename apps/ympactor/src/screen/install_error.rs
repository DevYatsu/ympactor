use iced::Element;
use iced::widget::{button, text};
use rust_i18n::t;

use crate::appearance;

/// What the app can do about an error that has a single cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    SignIn,
    ResetAnisette,
    OpenSettings,
    /// Where the terms are accepted that give an Apple ID its team.
    OpenDeveloperSite,
}

pub(crate) fn fix(error: &str) -> Option<Fix> {
    // These are ours, so they are in the language of the app.
    let is_team_missing = t!("install_error_team_not_found", team = "\0")
        .split('\0')
        .all(|part| error.contains(part));
    if is_team_missing {
        return Some(Fix::OpenSettings);
    }
    if error == t!("install_error_no_teams") || error == t!("onboarding_no_teams") {
        return Some(Fix::OpenDeveloperSite);
    }
    match classify(error) {
        InstallErrorKind::SessionExpired | InstallErrorKind::SessionReplaced => Some(Fix::SignIn),
        InstallErrorKind::IdentityRejected => Some(Fix::ResetAnisette),
        _ => None,
    }
}

/// The button that fixes `error`, if the app knows how to.
pub(crate) fn fix_button<'a, M: Clone + 'a>(
    error: &str,
    on_press: impl FnOnce(Fix) -> M,
) -> Option<Element<'a, M>> {
    let fix = fix(error)?;
    let label = match fix {
        Fix::SignIn => t!("progress_sign_in_again"),
        Fix::ResetAnisette => t!("settings_reset_adi"),
        Fix::OpenSettings => t!("nav_settings"),
        Fix::OpenDeveloperSite => "developer.apple.com \u{2197}".into(),
    };
    Some(
        button(text(label))
            .on_press(on_press(fix))
            .style(appearance::p_button)
            .into(),
    )
}

/// Whether Apple or the Anisette server refuses the saved device identity: "environment
/// mismatch", "invalid Anisette data", and the -45xxx errors of Apple's identity library.
pub(crate) fn is_identity_rejected(error: &str) -> bool {
    let error = error.to_lowercase();
    error.contains("-29004")
        || error.contains("-36607")
        || (error.contains("anisette error: unknown error") && error.contains("-45"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallErrorKind {
    SessionExpired,
    /// By Ympactor, with a new device identity.
    SessionReplaced,
    IdentityRejected,
    DeviceLocked,
    DeviceDisconnected,
    AppIdLimit,
    CertificateLimit,
    Unknown,
}

pub(crate) fn classify(error: &str) -> InstallErrorKind {
    // Ours, so it is in the language of the app.
    if error == t!("login_session_replaced") {
        return InstallErrorKind::SessionReplaced;
    }

    let lower = error.to_lowercase();

    let has = |needle: &str| lower.contains(needle);

    if is_identity_rejected(error) {
        return InstallErrorKind::IdentityRejected;
    }

    // App ID limit: "app id" together with "limit" or "maximum",
    // or the explicit "maximum number of app ids" phrase.
    if (has("app id") && (has("limit") || has("maximum"))) || has("maximum number of app ids") {
        return InstallErrorKind::AppIdLimit;
    }

    // Certificate limit: "certificate" together with "limit" or "maximum".
    if has("certificate") && (has("limit") || has("maximum")) {
        return InstallErrorKind::CertificateLimit;
    }

    if has("locked") || has("passwordprotected") || has("password protected") {
        return InstallErrorKind::DeviceLocked;
    }

    if has("disconnected")
        || has("no device")
        || has("device not found")
        || has("connection refused")
        || has("broken pipe")
        || has("device socket io failed")
    {
        return InstallErrorKind::DeviceDisconnected;
    }

    // Signing in helps neither a lost connection to the device nor an incomplete answer.
    if has("no ssl session") || has("request to developer session failed") {
        return InstallErrorKind::Unknown;
    }

    if has("session")
        || has("expired")
        || has("unauthorized")
        // Not within another code, such as Apple's 9401 for an App ID that is taken.
        || lower.split(|c: char| !c.is_ascii_digit()).any(|number| number == "401")
        || has("token")
        || has("authenticate")
    {
        return InstallErrorKind::SessionExpired;
    }

    InstallErrorKind::Unknown
}

pub(crate) fn title_and_hint(kind: InstallErrorKind) -> (String, String) {
    match kind {
        InstallErrorKind::SessionExpired => (
            t!("install_error_kind_session_expired_title").to_string(),
            t!("install_error_kind_session_expired_hint").to_string(),
        ),
        InstallErrorKind::SessionReplaced => (
            t!("progress_sign_in_again").to_string(),
            t!("login_session_replaced").to_string(),
        ),
        InstallErrorKind::IdentityRejected => (
            t!("login_trouble_anisette_failed_title").to_string(),
            t!("confirm_reset_anisette_body").to_string(),
        ),
        InstallErrorKind::DeviceLocked => (
            t!("install_error_kind_device_locked_title").to_string(),
            t!("install_error_kind_device_locked_hint").to_string(),
        ),
        InstallErrorKind::DeviceDisconnected => (
            t!("install_error_kind_device_disconnected_title").to_string(),
            t!("install_error_kind_device_disconnected_hint").to_string(),
        ),
        InstallErrorKind::AppIdLimit => (
            t!("install_error_kind_app_id_limit_title").to_string(),
            t!("install_error_kind_app_id_limit_hint").to_string(),
        ),
        InstallErrorKind::CertificateLimit => (
            t!("install_error_kind_certificate_limit_title").to_string(),
            t!("install_error_kind_certificate_limit_hint").to_string(),
        ),
        InstallErrorKind::Unknown => (
            t!("install_error_kind_unknown_title").to_string(),
            t!("install_error_kind_unknown_hint").to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_session_expired() {
        assert_eq!(
            classify("Session expired, please sign in again"),
            InstallErrorKind::SessionExpired
        );
        assert_eq!(
            classify("Error: unauthorized"),
            InstallErrorKind::SessionExpired
        );
        assert_eq!(
            classify("HTTP 401 Unauthorized"),
            InstallErrorKind::SessionExpired
        );
        assert_eq!(
            classify("token is invalid"),
            InstallErrorKind::SessionExpired
        );
        assert_eq!(
            classify("failed to authenticate"),
            InstallErrorKind::SessionExpired
        );
    }

    #[test]
    fn a_replaced_session_says_why_and_offers_to_sign_in() {
        let error = t!("login_session_replaced");
        assert_eq!(classify(&error), InstallErrorKind::SessionReplaced);
        assert_eq!(fix(&error), Some(Fix::SignIn));
    }

    #[test]
    fn a_taken_app_id_is_not_an_expired_session() {
        assert_eq!(
            classify(
                "Developer API error 9401 (HTTP Some(200)): An App ID with Identifier 'a.b' is \
                 not available. Please enter a different string."
            ),
            InstallErrorKind::Unknown
        );
    }

    #[test]
    fn a_fix_is_offered_only_for_a_single_cause() {
        assert_eq!(
            fix("Developer API error 1100: Your session has expired. Please log in."),
            Some(Fix::SignIn)
        );
        assert_eq!(
            fix("Authentication SRP error -29004: Environment Mismatch"),
            Some(Fix::ResetAnisette)
        );
        assert_eq!(
            fix("Anisette error: Unknown error ADI error -45054"),
            Some(Fix::ResetAnisette)
        );
        assert_eq!(
            fix(&t!("install_error_team_not_found", team = "ABC")),
            Some(Fix::OpenSettings)
        );
        assert_eq!(fix(&t!("onboarding_no_teams")), Some(Fix::OpenDeveloperSite));
        // The server may be down, or the computer offline.
        assert_eq!(fix("Anisette error: Request Error error sending request"), None);
        assert_eq!(fix("no SSL session is active"), None);
        assert_eq!(fix("Request to developer session failed"), None);
        assert_eq!(fix("Device is locked"), None);
        assert_eq!(fix(""), None);
    }

    #[test]
    fn classify_device_locked() {
        assert_eq!(classify("Device is locked"), InstallErrorKind::DeviceLocked);
        assert_eq!(
            classify("passwordprotected device"),
            InstallErrorKind::DeviceLocked
        );
        assert_eq!(
            classify("Password Protected"),
            InstallErrorKind::DeviceLocked
        );
    }

    #[test]
    fn classify_device_disconnected() {
        assert_eq!(
            classify("Device disconnected"),
            InstallErrorKind::DeviceDisconnected
        );
        assert_eq!(
            classify("No device connected"),
            InstallErrorKind::DeviceDisconnected
        );
        assert_eq!(
            classify("device not found"),
            InstallErrorKind::DeviceDisconnected
        );
        assert_eq!(
            classify("connection refused"),
            InstallErrorKind::DeviceDisconnected
        );
        assert_eq!(
            classify("broken pipe"),
            InstallErrorKind::DeviceDisconnected
        );
        assert_eq!(
            classify("Install error: Idevice error: device socket io failed"),
            InstallErrorKind::DeviceDisconnected
        );
    }

    #[test]
    fn classify_app_id_limit() {
        assert_eq!(
            classify("App ID limit reached"),
            InstallErrorKind::AppIdLimit
        );
        assert_eq!(
            classify("Maximum app id count exceeded"),
            InstallErrorKind::AppIdLimit
        );
        assert_eq!(
            classify("maximum number of app ids reached"),
            InstallErrorKind::AppIdLimit
        );
    }

    #[test]
    fn classify_certificate_limit() {
        assert_eq!(
            classify("Certificate limit reached"),
            InstallErrorKind::CertificateLimit
        );
        assert_eq!(
            classify("Maximum certificates exceeded"),
            InstallErrorKind::CertificateLimit
        );
    }

    #[test]
    fn classify_unknown() {
        assert_eq!(
            classify("something weird happened"),
            InstallErrorKind::Unknown
        );
        assert_eq!(classify(""), InstallErrorKind::Unknown);
    }

    #[test]
    fn title_and_hint_returns_non_empty_for_all_kinds() {
        let kinds = [
            InstallErrorKind::SessionExpired,
            InstallErrorKind::SessionReplaced,
            InstallErrorKind::IdentityRejected,
            InstallErrorKind::DeviceLocked,
            InstallErrorKind::DeviceDisconnected,
            InstallErrorKind::AppIdLimit,
            InstallErrorKind::CertificateLimit,
            InstallErrorKind::Unknown,
        ];
        for kind in kinds {
            let (title, hint) = title_and_hint(kind);
            assert!(!title.is_empty(), "title empty for {:?}", kind);
            assert!(!hint.is_empty(), "hint empty for {:?}", kind);
        }
    }
}
