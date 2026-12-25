use rust_i18n::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginErrorKind {
    WrongCredentials,
    AccountLocked,
    WrongCode,
    AccountNeedsAttention,
    AppleUnavailable,
    RateLimited,
    AnisetteFailed,
    Network,
    Unknown,
}

/// Parse the 3-digit HTTP status code from an error string like
/// "HTTP request error 503 Service Unavailable attempting to connect to ...".
pub(crate) fn http_status(error: &str) -> Option<u16> {
    let lower = error.to_lowercase();
    let needle = "http request error 5";
    let pos = lower.find(needle)?;
    let after = &lower[pos + needle.len()..];
    let mut chars = after.chars();
    let d1 = chars.next()?;
    let d2 = chars.next()?;
    if !d1.is_ascii_digit() || !d2.is_ascii_digit() {
        return None;
    }
    format!("5{d1}{d2}").parse::<u16>().ok()
}

pub(crate) fn classify(error: &str) -> LoginErrorKind {
    let lower = error.to_lowercase();
    let has = |needle: &str| lower.contains(needle);

    // 1. Wrong verification code
    if has("bad 2fa code") || has("-21669") {
        return LoginErrorKind::WrongCode;
    }

    // 2. Wrong credentials (SRP errors)
    if has("-22406") || has("-20101") || has("incorrect") {
        return LoginErrorKind::WrongCredentials;
    }

    // 3. Account locked or disabled
    if has("-20209") || has("-20283") || has("locked") || has("disabled") {
        return LoginErrorKind::AccountLocked;
    }

    // 4. Apple requires an extra online step
    if has("extra step required") {
        return LoginErrorKind::AccountNeedsAttention;
    }

    // 5. Rate limited by Apple
    if has("429") || has("too many") {
        return LoginErrorKind::RateLimited;
    }

    // 6. Apple server error (5xx). Must come before Network: the 503 text contains "connect".
    if let Some(code) = http_status(&lower)
        && (500..=599).contains(&code) {
            return LoginErrorKind::AppleUnavailable;
        }

    // 7. Anisette / device identity failure
    if super::install_error::is_identity_rejected(error) || has("anisette") || has("provisioning") {
        return LoginErrorKind::AnisetteFailed;
    }

    // 8. Network connectivity problem
    if has("reqwest error")
        || has("error sending request")
        || has("dns")
        || has("timed out")
        || has("connection refused")
        || has("network")
    {
        return LoginErrorKind::Network;
    }

    LoginErrorKind::Unknown
}

pub(crate) struct Troubleshooting {
    pub title: String,
    pub summary: String,
    pub steps: Vec<String>,
    pub offer_reset_anisette: bool,
    /// The password may be wrong too, which neither the title nor Apple's answer rules out.
    pub suspect_password: bool,
    pub link: Option<(String, &'static str)>,
    /// Index of the step the link belongs to; the link is drawn right under that step.
    pub link_step: Option<usize>,
}

pub(crate) fn troubleshooting(kind: LoginErrorKind, error: &str) -> Troubleshooting {
    let suspect_password = !matches!(
        kind,
        // Says so already.
        LoginErrorKind::WrongCredentials
            // Apple only gets this far with the right password.
            | LoginErrorKind::WrongCode
            | LoginErrorKind::AccountNeedsAttention
    );
    match kind {
        LoginErrorKind::AppleUnavailable => {
            let code = http_status(error)
                .map(|c| c.to_string())
                .unwrap_or_else(|| "an error".to_string());
            Troubleshooting {
                title: t!("login_trouble_apple_unavailable_title").to_string(),
                summary: t!("login_trouble_apple_unavailable_summary", code = code).to_string(),
                steps: vec![
                    t!("login_trouble_apple_unavailable_step1").to_string(),
                    t!("login_trouble_apple_unavailable_step2").to_string(),
                    t!("login_trouble_apple_unavailable_step3").to_string(),
                    t!("login_trouble_apple_unavailable_step4").to_string(),
                ],
                offer_reset_anisette: true,
                suspect_password,
                link: Some((
                    t!("login_trouble_apple_unavailable_link").to_string(),
                    "https://www.apple.com/support/systemstatus/",
                )),
                link_step: Some(3),
            }
        }
        LoginErrorKind::RateLimited => Troubleshooting {
            title: t!("login_trouble_rate_limited_title").to_string(),
            summary: t!("login_trouble_rate_limited_summary").to_string(),
            steps: vec![
                t!("login_trouble_rate_limited_step1").to_string(),
                t!("login_trouble_rate_limited_step2").to_string(),
            ],
            offer_reset_anisette: true,
            suspect_password,
            link: None,
            link_step: None,
        },
        LoginErrorKind::AnisetteFailed => Troubleshooting {
            title: t!("login_trouble_anisette_failed_title").to_string(),
            summary: t!("login_trouble_anisette_failed_summary").to_string(),
            steps: vec![
                t!("login_trouble_anisette_failed_step1").to_string(),
                t!("login_trouble_anisette_failed_step2").to_string(),
                t!("login_trouble_anisette_failed_step3").to_string(),
            ],
            offer_reset_anisette: true,
            suspect_password,
            link: None,
            link_step: None,
        },
        LoginErrorKind::WrongCredentials => Troubleshooting {
            title: t!("login_trouble_wrong_credentials_title").to_string(),
            summary: t!("login_trouble_wrong_credentials_summary").to_string(),
            steps: vec![
                t!("login_trouble_wrong_credentials_step1").to_string(),
                t!("login_trouble_wrong_credentials_step2").to_string(),
                t!("login_trouble_wrong_credentials_step3").to_string(),
                t!("login_trouble_wrong_credentials_step4").to_string(),
            ],
            offer_reset_anisette: false,
            suspect_password,
            link: Some((
                t!("login_trouble_wrong_credentials_link").to_string(),
                "https://iforgot.apple.com",
            )),
            link_step: Some(3),
        },
        LoginErrorKind::AccountLocked => Troubleshooting {
            title: t!("login_trouble_account_locked_title").to_string(),
            summary: t!("login_trouble_account_locked_summary").to_string(),
            steps: vec![
                t!("login_trouble_account_locked_step1").to_string(),
                t!("login_trouble_account_locked_step2").to_string(),
            ],
            offer_reset_anisette: false,
            suspect_password,
            link: Some((
                t!("login_trouble_account_locked_link").to_string(),
                "https://iforgot.apple.com",
            )),
            link_step: Some(0),
        },
        LoginErrorKind::WrongCode => Troubleshooting {
            title: t!("login_trouble_wrong_code_title").to_string(),
            summary: t!("login_trouble_wrong_code_summary").to_string(),
            steps: vec![
                t!("login_trouble_wrong_code_step1").to_string(),
                t!("login_trouble_wrong_code_step2").to_string(),
                t!("login_trouble_wrong_code_step3").to_string(),
            ],
            offer_reset_anisette: false,
            suspect_password,
            link: None,
            link_step: None,
        },
        LoginErrorKind::AccountNeedsAttention => Troubleshooting {
            title: t!("login_trouble_account_needs_attention_title").to_string(),
            summary: t!("login_trouble_account_needs_attention_summary").to_string(),
            steps: vec![
                t!("login_trouble_account_needs_attention_step1").to_string(),
                t!("login_trouble_account_needs_attention_step2").to_string(),
                t!("login_trouble_account_needs_attention_step3").to_string(),
            ],
            offer_reset_anisette: false,
            suspect_password,
            link: Some((
                t!("login_trouble_account_needs_attention_link").to_string(),
                "https://appleid.apple.com",
            )),
            link_step: Some(0),
        },
        LoginErrorKind::Network => Troubleshooting {
            title: t!("login_trouble_network_title").to_string(),
            summary: t!("login_trouble_network_summary").to_string(),
            steps: vec![
                t!("login_trouble_network_step1").to_string(),
                t!("login_trouble_network_step2").to_string(),
                t!("login_trouble_network_step3").to_string(),
            ],
            offer_reset_anisette: false,
            suspect_password,
            link: None,
            link_step: None,
        },
        LoginErrorKind::Unknown => Troubleshooting {
            title: t!("login_trouble_unknown_title").to_string(),
            summary: t!("login_trouble_unknown_summary").to_string(),
            steps: vec![
                t!("login_trouble_unknown_step1").to_string(),
                t!("login_trouble_unknown_step2").to_string(),
                t!("login_trouble_unknown_step3").to_string(),
            ],
            offer_reset_anisette: true,
            suspect_password,
            link: Some((
                t!("login_trouble_unknown_link").to_string(),
                "https://github.com/DevYatsu/ympactor/issues",
            )),
            link_step: Some(2),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_wrong_code() {
        assert_eq!(classify("Bad 2FA code"), LoginErrorKind::WrongCode);
        assert_eq!(
            classify("Authentication error -21669"),
            LoginErrorKind::WrongCode
        );
    }

    #[test]
    fn classify_wrong_credentials() {
        assert_eq!(
            classify(
                "Authentication SRP error -22406: Your Apple ID or password was entered incorrectly."
            ),
            LoginErrorKind::WrongCredentials
        );
        assert_eq!(
            classify("Authentication SRP error -20101"),
            LoginErrorKind::WrongCredentials
        );
        assert_eq!(
            classify("incorrect password"),
            LoginErrorKind::WrongCredentials
        );
    }

    #[test]
    fn classify_account_locked() {
        assert_eq!(
            classify("Authentication error -20209"),
            LoginErrorKind::AccountLocked
        );
        assert_eq!(
            classify("Authentication error -20283"),
            LoginErrorKind::AccountLocked
        );
        assert_eq!(classify("account is locked"), LoginErrorKind::AccountLocked);
        assert_eq!(classify("account disabled"), LoginErrorKind::AccountLocked);
    }

    #[test]
    fn classify_account_needs_attention() {
        assert_eq!(
            classify("Authentication extra step required: verify your identity"),
            LoginErrorKind::AccountNeedsAttention
        );
    }

    #[test]
    fn classify_rate_limited() {
        assert_eq!(
            classify("HTTP request error 429 Too Many Requests"),
            LoginErrorKind::RateLimited
        );
        assert_eq!(classify("too many attempts"), LoginErrorKind::RateLimited);
    }

    #[test]
    fn classify_apple_unavailable_503() {
        assert_eq!(
            classify(
                "HTTP request error 503 Service Unavailable attempting to connect to https://gsa.apple.com/grandslam/GsService2"
            ),
            LoginErrorKind::AppleUnavailable
        );
    }

    #[test]
    fn classify_apple_unavailable_502() {
        assert_eq!(
            classify(
                "HTTP request error 502 Bad Gateway attempting to connect to https://gsa.apple.com/grandslam/GsService2"
            ),
            LoginErrorKind::AppleUnavailable
        );
    }

    #[test]
    fn classify_anisette_failed() {
        assert_eq!(
            classify("Anisette error: provisioning failed"),
            LoginErrorKind::AnisetteFailed
        );
        assert_eq!(
            classify("Anisette error -36607"),
            LoginErrorKind::AnisetteFailed
        );
        assert_eq!(
            classify("Authentication SRP error -29004: Environment Mismatch"),
            LoginErrorKind::AnisetteFailed
        );
        assert_eq!(
            classify("provisioning server busy"),
            LoginErrorKind::AnisetteFailed
        );
    }

    #[test]
    fn classify_network() {
        assert_eq!(
            classify("Reqwest error: error sending request"),
            LoginErrorKind::Network
        );
        assert_eq!(classify("DNS resolution failed"), LoginErrorKind::Network);
        assert_eq!(classify("connection timed out"), LoginErrorKind::Network);
        assert_eq!(classify("connection refused"), LoginErrorKind::Network);
    }

    #[test]
    fn classify_unknown() {
        assert_eq!(
            classify("something weird happened"),
            LoginErrorKind::Unknown
        );
        assert_eq!(classify(""), LoginErrorKind::Unknown);
    }

    #[test]
    fn minus_22406_beats_network() {
        // The SRP error text contains "incorrectly" but must not fall through to Network.
        assert_eq!(
            classify(
                "Authentication SRP error -22406: Your Apple ID or password was entered incorrectly."
            ),
            LoginErrorKind::WrongCredentials
        );
    }

    #[test]
    fn http_status_parses_503() {
        assert_eq!(
            http_status(
                "HTTP request error 503 Service Unavailable attempting to connect to https://gsa.apple.com/grandslam/GsService2"
            ),
            Some(503)
        );
    }

    #[test]
    fn http_status_parses_502() {
        assert_eq!(http_status("HTTP request error 502 Bad Gateway"), Some(502));
    }

    #[test]
    fn http_status_none_for_non_5xx() {
        assert_eq!(
            http_status("HTTP request error 429 Too Many Requests"),
            None
        );
        assert_eq!(http_status("no status here"), None);
    }

    #[test]
    fn troubleshooting_returns_non_empty_for_all_kinds() {
        let kinds = [
            LoginErrorKind::WrongCredentials,
            LoginErrorKind::AccountLocked,
            LoginErrorKind::WrongCode,
            LoginErrorKind::AccountNeedsAttention,
            LoginErrorKind::AppleUnavailable,
            LoginErrorKind::RateLimited,
            LoginErrorKind::AnisetteFailed,
            LoginErrorKind::Network,
            LoginErrorKind::Unknown,
        ];
        for kind in kinds {
            let t = troubleshooting(kind, "test error");
            assert!(!t.title.is_empty(), "title empty for {:?}", kind);
            assert!(!t.summary.is_empty(), "summary empty for {:?}", kind);
            assert!(!t.steps.is_empty(), "steps empty for {:?}", kind);
            // Every link must be anchored to a real step, else it would never be drawn.
            assert_eq!(
                t.link.is_some(),
                t.link_step.is_some(),
                "link/link_step mismatch for {:?}",
                kind
            );
            if let Some(i) = t.link_step {
                assert!(i < t.steps.len(), "link_step out of range for {:?}", kind);
            }
        }
    }

    #[test]
    fn the_password_is_suspected_unless_apple_accepted_it() {
        let suspected = |kind| troubleshooting(kind, "").suspect_password;
        assert!(suspected(LoginErrorKind::Unknown));
        assert!(suspected(LoginErrorKind::AppleUnavailable));
        assert!(!suspected(LoginErrorKind::WrongCode));
        assert!(!suspected(LoginErrorKind::AccountNeedsAttention));
    }

    #[test]
    fn troubleshooting_apple_unavailable_uses_code() {
        let t = troubleshooting(
            LoginErrorKind::AppleUnavailable,
            "HTTP request error 503 Service Unavailable attempting to connect to https://gsa.apple.com/grandslam/GsService2",
        );
        assert!(
            t.summary.contains("503"),
            "summary should contain 503: {}",
            t.summary
        );
        assert!(t.offer_reset_anisette);
        assert!(t.link.is_some());
    }

    #[test]
    fn troubleshooting_apple_unavailable_without_code() {
        let t = troubleshooting(LoginErrorKind::AppleUnavailable, "some 5xx error");
        assert!(
            t.summary.contains("an error"),
            "summary should contain 'an error': {}",
            t.summary
        );
    }
}
