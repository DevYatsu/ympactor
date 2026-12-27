use plume_core::Error;
use plume_core::secrets::{self, Vault};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GsaAccount {
    email: String,
    first_name: String,
    adsid: String,
    /// Empty when the token is in the keychain.
    xcode_gs_token: String,
    /// The ID of the token in the keychain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token_id: Option<String>,
    #[serde(default)]
    team_id: String,
    /// The device identity that the session was opened with is gone. Signing in clears it.
    #[serde(default)]
    pub(crate) is_session_replaced: bool,
}

impl GsaAccount {
    pub fn new(
        email: String,
        first_name: String,
        adsid: String,
        xcode_gs_token: String,
        team_id: String,
    ) -> Self {
        GsaAccount {
            email,
            first_name,
            adsid,
            xcode_gs_token,
            token_id: None,
            team_id,
            is_session_replaced: false,
        }
    }
    pub fn email(&self) -> &String {
        &self.email
    }
    pub fn first_name(&self) -> &String {
        &self.first_name
    }
    pub fn adsid(&self) -> &String {
        &self.adsid
    }
    pub fn is_session_replaced(&self) -> bool {
        self.is_session_replaced
    }
    /// Reads the session token, which can show a keychain prompt.
    pub fn xcode_gs_token(&self) -> Result<String, Error> {
        self.token_from(secrets::vault())
    }

    pub(crate) fn token_from(&self, vault: Option<&dyn Vault>) -> Result<String, Error> {
        if self.is_session_replaced {
            return Err(Error::SessionReplaced(self.email.clone()));
        }
        let Some(id) = &self.token_id else {
            return Ok(self.xcode_gs_token.clone());
        };
        let vault = vault.ok_or_else(|| {
            Error::Keychain("the session is stored there, but it is not in use".to_string())
        })?;
        vault
            .get(id)?
            .and_then(|token| String::from_utf8(token).ok())
            .ok_or_else(|| Error::SessionMissing(self.email.clone()))
    }

    pub(crate) fn token_id(&self) -> Option<&str> {
        self.token_id.as_deref()
    }

    /// Moves the token into the vault. It stays in the account if that fails.
    pub(crate) fn protect(&mut self, vault: &dyn Vault) -> Result<bool, Error> {
        if self.xcode_gs_token.is_empty() {
            return Ok(false);
        }
        self.token_id = Some(secrets::store(vault, self.xcode_gs_token.as_bytes())?);
        self.xcode_gs_token.clear();
        Ok(true)
    }

    pub fn team_id(&self) -> &String {
        &self.team_id
    }
    pub fn set_team_id(&mut self, team_id: String) {
        self.team_id = team_id;
    }
}

pub async fn account_from_session(
    email: String,
    account: plume_core::auth::Account,
) -> Result<GsaAccount, plume_core::Error> {
    let first_name = account.get_name().0;
    let s = plume_core::developer::DeveloperSession::using_account(account).await?;
    let teams_response = s.qh_list_teams().await?;
    let adsid = s.adsid().clone();
    let xcode_gs_token = s.xcode_gs_token().clone();

    let team_id = if teams_response.teams.is_empty() {
        "".to_string()
    } else {
        teams_response.teams[0].team_id.clone()
    };

    Ok(GsaAccount::new(
        email,
        first_name,
        adsid,
        xcode_gs_token,
        team_id,
    ))
}
