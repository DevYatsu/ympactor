//! AltStore-style app sources, and packages downloaded from the web.

use std::io::Write;

use plume_utils::Package;
use rust_i18n::t;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::http;

const SOURCE_LIMIT: usize = 32 * 1024 * 1024;
const PACKAGE_LIMIT: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub name: String,
    pub apps: Vec<SourceApp>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceApp {
    pub name: String,
    pub developer: Option<String>,
    pub version: Option<String>,
    pub size: Option<u64>,
    pub download: Download,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub url: String,
    pub sha256: Option<String>,
}

#[derive(Deserialize)]
struct RawSource {
    name: Option<String>,
    apps: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawApp {
    name: String,
    developer_name: Option<String>,
    #[serde(default)]
    versions: Vec<RawVersion>,
    // Older sources describe their only version on the app itself.
    #[serde(flatten)]
    latest: RawVersion,
}

#[derive(Deserialize)]
struct RawVersion {
    version: Option<String>,
    #[serde(rename = "downloadURL")]
    download_url: Option<String>,
    size: Option<Value>,
    sha256: Option<String>,
}

pub async fn fetch(url: &str) -> Result<Source, String> {
    parse(url, &http::get(url, SOURCE_LIMIT).await?)
}

fn parse(url: &str, data: &[u8]) -> Result<Source, String> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let raw: RawSource = serde_json::from_slice(data)
        .map_err(|e| t!("sources_not_a_source", error = e.to_string()).to_string())?;
    Ok(Source {
        name: raw.name.unwrap_or_else(|| url.to_string()),
        // One broken entry must not hide the rest of the source.
        apps: raw.apps.into_iter().filter_map(parse_app).collect(),
    })
}

fn parse_app(value: Value) -> Option<SourceApp> {
    let app: RawApp = serde_json::from_value(value).ok()?;
    // The format lists the newest version first.
    let latest = app
        .versions
        .into_iter()
        .find(|v| v.download_url.is_some())
        .unwrap_or(app.latest);
    Some(SourceApp {
        name: app.name,
        developer: app.developer_name,
        version: latest.version,
        size: latest.size.and_then(|size| size.as_u64()),
        download: Download {
            url: latest.download_url?,
            sha256: latest.sha256.filter(|hash| !hash.is_empty()),
        },
    })
}

/// Turns what the user typed into an HTTPS address.
pub fn normalize_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    let url = if input.contains("://") {
        input.to_string()
    } else {
        format!("https://{input}")
    };
    match reqwest::Url::parse(&url) {
        Ok(url) if url.scheme() == "https" && url.has_host() => Ok(url.into()),
        _ => Err(t!("sources_invalid_url").to_string()),
    }
}

/// Downloads and opens a package. `on_progress` gets a percentage when the size is known,
/// and stops the download by returning false.
pub async fn download(
    download: Download,
    on_progress: impl FnMut(Option<u8>) -> bool,
) -> Result<Package, String> {
    let path = std::env::temp_dir().join(format!("plume_download_{}.ipa", uuid::Uuid::new_v4()));
    let result = download_to(&download, &path, on_progress)
        .await
        .and_then(|()| Package::new(path.clone()).map_err(|e| e.to_string()));
    // The package keeps its own copy.
    std::fs::remove_file(path).ok();
    result
}

pub async fn download_to(
    download: &Download,
    path: &std::path::Path,
    mut on_progress: impl FnMut(Option<u8>) -> bool,
) -> Result<(), String> {
    let mut response = http::client()?
        .get(&download.url)
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|e| http::describe(&e))?;
    let total = response.content_length().filter(|total| *total > 0);

    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut received = 0;
    let mut last_percent = None;
    while let Some(chunk) = response.chunk().await.map_err(|e| http::describe(&e))? {
        received += chunk.len() as u64;
        if received > PACKAGE_LIMIT {
            return Err(t!("sources_too_large").to_string());
        }
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        hasher.update(&chunk);

        let percent = total.map(|total| (received * 100 / total).min(100) as u8);
        if (percent != last_percent || percent.is_none()) && !on_progress(percent) {
            return Err(t!("login_error_cancelled").to_string());
        }
        last_percent = percent;
    }

    verify_hash(&hasher.finalize(), download.sha256.as_deref())
}

pub fn verify_hash(actual: &[u8], expected: Option<&str>) -> Result<(), String> {
    let actual: String = actual.iter().map(|byte| format!("{byte:02x}")).collect();
    match expected {
        Some(expected) if !expected.eq_ignore_ascii_case(&actual) => {
            Err(t!("sources_bad_hash").to_string())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_new_and_old_entries_and_skips_broken_ones() {
        let source = parse(
            "https://example.com",
            br#"{"name": "Test", "apps": [
                {"name": "New", "developerName": "Dev", "versions": [
                    {"version": "2.0", "downloadURL": "https://a/2.ipa", "size": 5, "sha256": "ab"},
                    {"version": "1.0", "downloadURL": "https://a/1.ipa"}]},
                {"name": "Old", "version": "1.1", "downloadURL": "https://a/old.ipa", "size": "?"},
                {"name": "No download"},
                {"bundleIdentifier": "no.name"}
            ]}"#,
        )
        .unwrap();
        let summary: Vec<_> = source
            .apps
            .iter()
            .map(|app| {
                (
                    app.name.as_str(),
                    app.version.as_deref(),
                    app.size,
                    app.download.url.as_str(),
                    app.download.sha256.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("New", Some("2.0"), Some(5), "https://a/2.ipa", Some("ab")),
                ("Old", Some("1.1"), None, "https://a/old.ipa", None),
            ]
        );
    }

    #[test]
    fn a_web_page_is_not_a_source() {
        assert!(parse("https://example.com", b"<html></html>").is_err());
    }

    #[test]
    fn addresses_must_be_https() {
        assert_eq!(
            normalize_url(" apps.altstore.io ").unwrap(),
            "https://apps.altstore.io/"
        );
        for bad in ["http://example.com", "file:///etc/passwd", "", "https://"] {
            assert!(normalize_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_wrong_hash_is_refused() {
        let hash = Sha256::digest(b"data");
        let hex: String = hash.iter().map(|b| format!("{b:02X}")).collect();
        assert!(verify_hash(&hash, None).is_ok());
        assert!(verify_hash(&hash, Some(&hex)).is_ok());
        assert!(verify_hash(&hash, Some("00")).is_err());
    }
}
