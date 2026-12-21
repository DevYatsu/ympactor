//! Checks GitHub for a newer release of the app, and downloads it.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::self_update::Installation;
use crate::sources::{self, Download};
use crate::{defaults, http};

const LATEST_RELEASE: &str = "https://api.github.com/repos/DevYatsu/ympactor/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/DevYatsu/ympactor/releases";

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// `None` when this copy of the app cannot replace itself.
    pub download: Option<Download>,
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

/// The latest release when it is newer than this version.
pub async fn check() -> Result<Option<Release>, String> {
    let response = http::client()?
        .get(LATEST_RELEASE)
        .send()
        .await
        .map_err(|e| http::describe(&e))?;
    // GitHub answers 404 while nothing is published.
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let release: RawRelease = response
        .error_for_status()
        .map_err(|e| http::describe(&e))?
        .json()
        .await
        .map_err(|e| http::describe(&e))?;

    let installation = Installation::current();
    let asset_name = installation.as_ref().map(Installation::asset_name);
    let release = newer(release, env!("CARGO_PKG_VERSION"), asset_name.as_deref());
    if release.is_none() {
        // What an earlier update left behind.
        std::fs::remove_dir_all(download_dir()).ok();
        if let Some(installation) = installation {
            installation.clean_up();
        }
    }
    Ok(release)
}

fn newer(release: RawRelease, current: &str, asset_name: Option<&str>) -> Option<Release> {
    let version = release.tag_name.trim_start_matches('v').to_string();
    if parse(&version)? <= parse(current)? {
        return None;
    }
    // The link is opened in the browser, so only follow it to this project.
    let url = if release.html_url.starts_with(RELEASES_PAGE) {
        release.html_url
    } else {
        RELEASES_PAGE.to_string()
    };
    let download = release
        .assets
        .into_iter()
        .find(|asset| Some(asset.name.as_str()) == asset_name)
        .and_then(checked_download);
    Some(Release {
        version,
        url,
        download,
    })
}

/// Only a file of this project whose checksum is known is installed.
fn checked_download(asset: RawAsset) -> Option<Download> {
    let sha256 = asset.digest?.strip_prefix("sha256:")?.to_string();
    asset
        .browser_download_url
        .starts_with(&format!("{RELEASES_PAGE}/download/"))
        .then_some(Download {
            url: asset.browser_download_url,
            sha256: Some(sha256),
        })
}

fn download_dir() -> PathBuf {
    defaults::get_data_path().join("updates")
}

/// Downloads a release, unless an earlier run already did, and returns the file.
pub async fn download(release: Release) -> Result<PathBuf, String> {
    let download = release.download.ok_or("The release has no download")?;
    let name = download.url.rsplit('/').next().unwrap_or_default();
    fetch(&download, &download_dir().join(name)).await
}

async fn fetch(download: &Download, path: &Path) -> Result<PathBuf, String> {
    let is_complete = std::fs::read(path).is_ok_and(|data| {
        sources::verify_hash(&Sha256::digest(data), download.sha256.as_deref()).is_ok()
    });
    if !is_complete {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        if let Err(e) = sources::download_to(download, path, |_| true).await {
            std::fs::remove_file(path).ok();
            return Err(e);
        }
    }
    Ok(path.to_path_buf())
}

/// Puts a release in place of this app, which has to quit afterwards.
pub async fn install(release: Release) -> Result<Installation, String> {
    let installation = Installation::current().ok_or("The app cannot replace itself")?;
    // Checks the file again: it may have been there for days.
    let file = download(release).await?;
    installation.replace_with(&file)?;
    Ok(installation)
}

/// "1.2.3" as numbers. Other forms, such as pre-releases, are not offered as updates.
fn parse(version: &str) -> Option<Vec<u32>> {
    let mut parts: Vec<u32> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.resize(3.max(parts.len()), 0);
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, url: &str, assets: Vec<RawAsset>) -> RawRelease {
        RawRelease {
            tag_name: tag.to_string(),
            html_url: url.to_string(),
            assets,
        }
    }

    #[test]
    fn only_a_higher_version_is_an_update() {
        for (tag, expected) in [
            ("v1.0.1", Some("1.0.1")),
            ("1.10.0", Some("1.10.0")),
            ("v2.0", Some("2.0")),
            ("v1.0.0", None),
            ("v1.0", None),
            ("v0.9.9", None),
            ("v1.1.0-beta", None),
        ] {
            let release = release(tag, &format!("{RELEASES_PAGE}/tag/{tag}"), Vec::new());
            let found = newer(release, "1.0.0", None).map(|r| r.version);
            assert_eq!(found.as_deref(), expected, "{tag}");
        }
    }

    #[test]
    fn a_foreign_link_is_replaced_by_the_releases_page() {
        let release = release("v9.0.0", "https://example.com/evil", Vec::new());
        assert_eq!(newer(release, "1.0.0", None).unwrap().url, RELEASES_PAGE);
    }

    #[test]
    fn only_a_file_of_this_project_with_a_checksum_is_downloaded() {
        let ours = format!("{RELEASES_PAGE}/download/v2.0.0/app.dmg");
        for (name, url, digest, expected) in [
            ("app.dmg", ours.as_str(), Some("sha256:ab"), true),
            ("app.dmg", ours.as_str(), Some("md5:ab"), false),
            ("app.dmg", ours.as_str(), None, false),
            ("app.exe", ours.as_str(), Some("sha256:ab"), false),
            (
                "app.dmg",
                "https://example.com/app.dmg",
                Some("sha256:ab"),
                false,
            ),
        ] {
            let asset = || RawAsset {
                name: name.to_string(),
                browser_download_url: url.to_string(),
                digest: digest.map(str::to_string),
            };
            let find = |asset_name| {
                newer(release("v2.0.0", &ours, vec![asset()]), "1.0.0", asset_name)
                    .unwrap()
                    .download
            };
            let found = find(Some("app.dmg"));
            assert_eq!(found.is_some(), expected, "{name} {url} {digest:?}");
            assert_eq!(find(None), None);
        }
    }

    #[test]
    fn a_complete_download_is_not_repeated() {
        let path = std::env::temp_dir().join(format!("update_{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, "data").unwrap();
        let hash = Sha256::digest("data");
        let mut download = Download {
            // Refused at once, because it is not HTTPS.
            url: "http://127.0.0.1/app".to_string(),
            sha256: Some(hash.iter().map(|b| format!("{b:02x}")).collect()),
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        assert_eq!(rt.block_on(fetch(&download, &path)), Ok(path.clone()));

        download.sha256 = Some("00".to_string());
        assert!(rt.block_on(fetch(&download, &path)).is_err());
        assert!(!path.exists(), "a damaged download is deleted");
    }
}
