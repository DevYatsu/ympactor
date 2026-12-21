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

/// Downloads a small file, and fails once it is larger than `limit` bytes.
pub async fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let mut response = client()?
        .get(url)
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|e| describe(&e))?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| describe(&e))? {
        if data.len() + chunk.len() > limit {
            return Err(format!("{url} is larger than {limit} bytes"));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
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
