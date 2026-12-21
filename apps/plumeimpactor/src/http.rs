//! Downloads from sites other than Apple's: releases, app sources and disk images.

use std::time::Duration;

/// Only HTTPS is allowed, redirects included: what is downloaded ends up on a device.
pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .https_only(true)
        .user_agent("Ympactor")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| describe(&e))
}

/// The error with its causes: reqwest's own message leaves out why a request failed.
pub fn describe(error: &reqwest::Error) -> String {
    let mut message = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        message = format!("{message}: {cause}");
        source = cause.source();
    }
    message
}
