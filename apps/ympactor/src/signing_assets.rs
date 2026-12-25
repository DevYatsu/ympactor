//! The App IDs and certificates of a developer team, and the actions to free them.

use chrono::{DateTime, Utc};
use plume_core::developer::{
    DeveloperSession,
    qh::{app_ids::AppIDsResponse, certs::Cert},
};
use plume_store::GsaAccount;
use rust_i18n::t;

#[derive(Debug, Clone)]
pub struct SigningAssets {
    /// Email of the account the lists were loaded with; actions must use the same one.
    pub email: String,
    pub team_id: String,
    pub team_name: String,
    pub is_free: bool,
    pub app_ids: Vec<AppIdInfo>,
    /// App IDs that can still be registered, and the most the team can have.
    pub quota: Option<(i64, i64)>,
    pub certificates: Vec<CertificateInfo>,
}

impl SigningAssets {
    pub fn belong_to(&self, account: &GsaAccount) -> bool {
        let team_id = account.team_id();
        self.email == *account.email() && (team_id.is_empty() || self.team_id == *team_id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppIdInfo {
    pub id: String,
    pub name: String,
    pub identifier: String,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CertificateInfo {
    pub serial_number: String,
    pub name: String,
    pub machine_name: Option<String>,
    pub expires_at: DateTime<Utc>,
}

/// What to remove from the team. Neither can be undone.
#[derive(Debug, Clone)]
pub enum Removal {
    AppId { id: String, identifier: String },
    Certificate { serial_number: String, name: String },
}

fn to_utc(date: plist::Date) -> DateTime<Utc> {
    std::time::SystemTime::from(date).into()
}

fn app_id_infos(response: AppIDsResponse) -> (Vec<AppIdInfo>, Option<(i64, i64)>) {
    let quota = response
        .quota
        .available_quantity
        .and_then(|n| n.as_signed())
        .zip(response.quota.max_quantity.and_then(|n| n.as_signed()));
    let mut app_ids: Vec<_> = response
        .app_ids
        .into_iter()
        .map(|app| AppIdInfo {
            id: app.app_id_id,
            name: app.name,
            identifier: app.identifier,
            expires_at: app.expiration_date.map(to_utc),
        })
        .collect();
    // The next one to be freed comes first; paid teams have no expiry dates.
    app_ids.sort_by(|a, b| {
        (a.expires_at, &a.identifier).cmp(&(b.expires_at, &b.identifier))
    });
    (app_ids, quota)
}

/// Each app with its extensions, whose identifiers start with the one of their app.
pub fn by_app(app_ids: &[AppIdInfo]) -> Vec<(&AppIdInfo, Vec<&AppIdInfo>)> {
    let is_inside = |app: &AppIdInfo, other: &AppIdInfo| {
        let rest = app.identifier.strip_prefix(&other.identifier);
        rest.is_some_and(|rest| rest.starts_with('.'))
    };
    app_ids
        .iter()
        .filter(|app| !app_ids.iter().any(|other| is_inside(app, other)))
        .map(|app| (app, app_ids.iter().filter(|other| is_inside(other, app)).collect()))
        .collect()
}

fn certificate_info(cert: Cert) -> CertificateInfo {
    CertificateInfo {
        serial_number: cert.serial_number,
        name: cert.name,
        machine_name: cert.machine_name,
        expires_at: to_utc(cert.expiration_date),
    }
}

async fn open_session(account: &GsaAccount) -> Result<DeveloperSession, String> {
    DeveloperSession::new(
        account.adsid().clone(),
        account.xcode_gs_token().map_err(|e| e.to_string())?,
        plume_store::anisette_configuration(),
    )
    .await
    .map_err(|e| e.to_string())
}

pub async fn load(account: GsaAccount) -> Result<SigningAssets, String> {
    let session = open_session(&account).await?;
    let teams = &session
        .qh_list_teams()
        .await
        .map_err(|e| e.to_string())?
        .teams;
    let wanted = account.team_id();
    let team = if wanted.is_empty() {
        teams.first()
    } else {
        teams.iter().find(|team| team.team_id == *wanted)
    }
    .ok_or_else(|| t!("install_error_no_teams").to_string())?;

    let (app_ids, quota) = app_id_infos(
        session
            .qh_list_app_ids(&team.team_id)
            .await
            .map_err(|e| e.to_string())?,
    );
    let certificates = session
        .qh_list_certs(&team.team_id)
        .await
        .map_err(|e| e.to_string())?
        .certificates;

    Ok(SigningAssets {
        email: account.email().clone(),
        team_id: team.team_id.clone(),
        team_name: team.name.clone(),
        is_free: team.xcode_free_only,
        app_ids,
        quota,
        certificates: certificates.into_iter().map(certificate_info).collect(),
    })
}

/// Removes one item from `team_id`, then loads what is left.
pub async fn remove(
    account: GsaAccount,
    team_id: String,
    removal: Removal,
) -> Result<SigningAssets, String> {
    let session = open_session(&account).await?;
    match &removal {
        Removal::AppId { id, .. } => session.qh_delete_app_id(&team_id, id).await,
        Removal::Certificate { serial_number, .. } => {
            session.qh_revoke_cert(&team_id, serial_number).await
        }
    }
    .map_err(|e| e.to_string())?;
    load(account).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_id(identifier: &str, expiry: &str) -> String {
        format!(
            "<dict><key>appIdId</key><string>{identifier}</string>\
             <key>name</key><string>App</string><key>appIdPlatform</key><string>ios</string>\
             <key>prefix</key><string>P</string><key>identifier</key><string>{identifier}</string>\
             <key>isWildCard</key><false/><key>isDuplicate</key><false/>\
             <key>features</key><dict><key>push</key><false/><key>iCloud</key><false/>\
             <key>inAppPurchase</key><true/><key>gameCenter</key><true/><key>passbook</key><false/>\
             <key>dataProtection</key><string></string><key>homeKit</key><false/>\
             <key>cloudKitVersion</key><integer>1</integer></dict>\
             <key>isDevPushEnabled</key><false/><key>isProdPushEnabled</key><false/>{expiry}</dict>"
        )
    }

    fn response(app_ids: &str, extra: &str) -> AppIDsResponse {
        plist::from_bytes(
            format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
                 <key>appIds</key><array>{app_ids}</array>{extra}\
                 <key>creationTimestamp</key><string>x</string><key>resultCode</key><integer>0</integer>\
                 <key>userLocale</key><string>en</string><key>protocolVersion</key><string>QH</string>\
                 <key>responseId</key><string>r</string></dict></plist>"
            )
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn free_team_app_ids_have_a_quota_and_the_first_to_expire_comes_first() {
        let expiry = |day| {
            format!("<key>expirationDate</key><date>2030-01-0{day}T00:00:00Z</date>")
        };
        let (app_ids, quota) = app_id_infos(response(
            &(app_id("late", &expiry(5)) + &app_id("soon", &expiry(2))),
            "<key>availableQuantity</key><integer>8</integer>\
             <key>maxQuantity</key><integer>10</integer>",
        ));
        assert_eq!(quota, Some((8, 10)));
        assert_eq!(app_ids[0].identifier, "soon");
        assert_eq!(
            app_ids[0].expires_at.unwrap().format("%F").to_string(),
            "2030-01-02"
        );
    }

    #[test]
    fn paid_team_app_ids_have_neither_quota_nor_expiry() {
        let (app_ids, quota) = app_id_infos(response(&app_id("a", ""), ""));
        assert_eq!(quota, None);
        assert_eq!(app_ids[0].expires_at, None);
    }

    #[test]
    fn extensions_are_listed_under_their_app() {
        let ids = ["a.b.T.widget", "a.b.T", "a.b.Tool", "a.b.T.widget.more", "gone.T.share"];
        let app_ids = ids.map(|identifier| AppIdInfo {
            id: identifier.to_string(),
            name: String::new(),
            identifier: identifier.to_string(),
            expires_at: None,
        });
        let grouped: Vec<(&str, Vec<&str>)> = by_app(&app_ids)
            .into_iter()
            .map(|(app, extensions)| {
                let extensions = extensions.iter().map(|app| app.identifier.as_str());
                (app.identifier.as_str(), extensions.collect())
            })
            .collect();
        assert_eq!(
            grouped,
            [
                ("a.b.T", vec!["a.b.T.widget", "a.b.T.widget.more"]),
                ("a.b.Tool", vec![]),
                // Its app is no longer registered: it still has to be shown.
                ("gone.T.share", vec![]),
            ]
        );
    }

    #[test]
    fn assets_belong_to_the_team_they_were_loaded_for() {
        let account = |email: &str, team: &str| {
            GsaAccount::new(email.into(), "".into(), "".into(), "".into(), team.into())
        };
        let assets = SigningAssets {
            email: "a@example.com".to_string(),
            team_id: "T1".to_string(),
            team_name: String::new(),
            is_free: true,
            app_ids: Vec::new(),
            quota: None,
            certificates: Vec::new(),
        };
        assert!(assets.belong_to(&account("a@example.com", "T1")));
        // No team chosen yet: the first one is loaded.
        assert!(assets.belong_to(&account("a@example.com", "")));
        assert!(!assets.belong_to(&account("a@example.com", "T2")));
        assert!(!assets.belong_to(&account("b@example.com", "T1")));
    }
}
