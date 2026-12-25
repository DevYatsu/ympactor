use rust_i18n::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallErrorKind {
    SessionExpired,
    DeviceLocked,
    DeviceDisconnected,
    AppIdLimit,
    CertificateLimit,
    Unknown,
}

pub(crate) fn classify(error: &str) -> InstallErrorKind {
    let lower = error.to_lowercase();

    let has = |needle: &str| lower.contains(needle);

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
    {
        return InstallErrorKind::DeviceDisconnected;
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
