use std::collections::HashMap;
use std::time::SystemTime;

use omnisette::{AnisetteConfiguration, AnisetteHeaders};

use crate::Error;

const DEFAULT_USER_AGENT: &str = "akd/1.0 CFNetwork/978.0.7 Darwin/18.7.0";

#[derive(Debug, Clone)]
pub struct AnisetteData {
    pub base_headers: HashMap<String, String>,
    pub user_agent: String,
    pub generated_at: SystemTime,
    pub config: AnisetteConfiguration,
}

impl AnisetteData {
    pub async fn new(config: AnisetteConfiguration) -> Result<Self, Error> {
        let mut b = AnisetteHeaders::get_anisette_headers_provider(config.clone())?;
        let mut base_headers = b.provider.get_authentication_headers().await?;
        let user_agent = base_headers
            .remove("User-Agent")
            .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string());

        Ok(AnisetteData {
            base_headers,
            user_agent,
            generated_at: SystemTime::now(),
            config,
        })
    }

    pub fn needs_refresh(&self) -> bool {
        // An error means the clock moved backwards; the data can't be trusted either.
        self.generated_at
            .elapsed()
            .map_or(true, |elapsed| elapsed.as_secs() > 60)
    }

    pub fn is_valid(&self) -> bool {
        self.generated_at
            .elapsed()
            .is_ok_and(|elapsed| elapsed.as_secs() < 90)
    }

    pub async fn refresh(&self) -> Result<Self, crate::Error> {
        Self::new(self.config.clone()).await
    }

    pub fn generate_headers(
        &self,
        cpd: bool,
        client_info: bool,
        app_info: bool,
    ) -> HashMap<String, String> {
        if !self.is_valid() {
            // Can happen when a request is slow; Apple rejects stale data with a normal error.
            log::warn!("Generating headers from stale anisette data");
        }

        let mut headers = self.base_headers.clone();
        let old_client_info = headers.remove("X-Mme-Client-Info");

        if client_info {
            let client_info = match old_client_info {
                Some(v) => {
                    let agent = v.split('<').nth(3).and_then(|s| s.split('>').next());
                    match agent {
                        Some(agent) if !agent.is_empty() => {
                            v.replace(agent, "com.apple.AuthKit/1 (com.apple.akd/1.0)")
                        }
                        _ => v,
                    }
                }
                None => {
                    return headers;
                }
            };
            headers.insert("X-Mme-Client-Info".to_owned(), client_info.to_owned());
        }

        if app_info {
            headers.insert(
                "X-Apple-App-Info".to_owned(),
                "com.apple.gs.xcode.auth".to_owned(),
            );
            headers.insert(
                "X-Apple-Client-App-Name".to_owned(),
                "Xcode".to_owned(),
            );
            headers.insert(
                "X-Apple-I-Client-Bundle-Id".to_owned(),
                "com.apple.dt.Xcode".to_owned(),
            );
            headers.insert("X-Xcode-Version".to_owned(), "27.0 (27A5218g)".to_owned());
        }

        if cpd {
            headers.insert("bootstrap".to_owned(), "true".to_owned());
            headers.insert("capp".to_owned(), "Xcode".to_owned());
            headers.insert("icscrec".to_owned(), "true".to_owned());
            headers.insert("loc".to_owned(), "en_US".to_owned());
            headers.insert("pbe".to_owned(), "false".to_owned());
            headers.insert("prkgen".to_owned(), "true".to_owned());
            headers.insert("svct".to_owned(), "iCloud".to_owned());
        }

        headers
    }

    pub fn to_plist(&self, cpd: bool, client_info: bool, app_info: bool) -> plist::Dictionary {
        let mut plist = plist::Dictionary::new();
        for (key, value) in self.generate_headers(cpd, client_info, app_info).iter() {
            plist.insert(key.to_owned(), plist::Value::String(value.to_owned()));
        }

        plist
    }

    pub fn get_header(&self, header: &str) -> Result<String, Error> {
        self.generate_headers(true, true, true)
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(header))
            .map(|(_, value)| value)
            .ok_or(Error::DeveloperSessionRequestFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_anisette() -> AnisetteData {
        let mut base_headers = HashMap::new();
        base_headers.insert(
            "X-Mme-Client-Info".to_owned(),
            "<MacBookPro17,1> <Mac OS X;27.2.1;26B131> <com.apple.AuthKit/1 (com.apple.akd/1.0)>"
                .to_owned(),
        );
        AnisetteData {
            base_headers,
            user_agent: DEFAULT_USER_AGENT.to_owned(),
            generated_at: SystemTime::now(),
            config: AnisetteConfiguration::new(),
        }
    }

    #[test]
    fn generate_headers_includes_xcode_cpd_and_app_info() {
        let anisette = sample_anisette();

        let cpd = anisette.generate_headers(true, false, false);
        assert_eq!(cpd.get("capp").map(String::as_str), Some("Xcode"));
        assert_eq!(cpd.get("loc").map(String::as_str), Some("en_US"));

        let app = anisette.generate_headers(false, true, true);
        assert_eq!(
            app.get("X-Apple-Client-App-Name").map(String::as_str),
            Some("Xcode")
        );
        assert_eq!(
            app.get("X-Apple-I-Client-Bundle-Id").map(String::as_str),
            Some("com.apple.dt.Xcode")
        );
        assert_eq!(
            app.get("X-Xcode-Version").map(String::as_str),
            Some("27.0 (27A5218g)")
        );
    }
}
