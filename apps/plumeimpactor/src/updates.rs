//! Checks GitHub for a newer release of the app.

use serde::Deserialize;

use crate::http;

const LATEST_RELEASE: &str = "https://api.github.com/repos/DevYatsu/ympactor/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/DevYatsu/ympactor/releases";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Release {
    #[serde(rename = "tag_name")]
    pub version: String,
    #[serde(rename = "html_url")]
    pub url: String,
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
    let release: Release = response
        .error_for_status()
        .map_err(|e| http::describe(&e))?
        .json()
        .await
        .map_err(|e| http::describe(&e))?;
    Ok(newer(release, env!("CARGO_PKG_VERSION")))
}

fn newer(mut release: Release, current: &str) -> Option<Release> {
    let version = release.version.trim_start_matches('v').to_string();
    if parse(&version)? <= parse(current)? {
        return None;
    }
    release.version = version;
    // The link is opened in the browser, so only follow it to this project.
    if !release.url.starts_with(RELEASES_PAGE) {
        release.url = RELEASES_PAGE.to_string();
    }
    Some(release)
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
            let release = Release {
                version: tag.to_string(),
                url: format!("{RELEASES_PAGE}/tag/{tag}"),
            };
            let found = newer(release, "1.0.0").map(|r| r.version);
            assert_eq!(found.as_deref(), expected, "{tag}");
        }
    }

    #[test]
    fn a_foreign_link_is_replaced_by_the_releases_page() {
        let release = Release {
            version: "v9.0.0".to_string(),
            url: "https://example.com/evil".to_string(),
        };
        assert_eq!(newer(release, "1.0.0").unwrap().url, RELEASES_PAGE);
    }
}
