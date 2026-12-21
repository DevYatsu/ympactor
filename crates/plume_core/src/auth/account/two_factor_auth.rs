use crate::Error;
use base64::{Engine, engine::general_purpose};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use crate::auth::account::field;
use crate::auth::{
    Account, AuthenticationExtras, LoginState, PhoneNumber, VerifyBody, VerifyCode, header_value,
};

impl Account {
    pub async fn send_2fa_to_devices(&self) -> Result<LoginState, Error> {
        let headers = self.build_2fa_headers(false).await?;

        let res = self
            .client
            .get("https://gsa.apple.com/auth/verify/trusteddevice")
            .headers(headers)
            .send()
            .await?;

        let status_code = res.status();
        log::info!("2FA: push to trusted devices -> HTTP {status_code}");

        if !status_code.is_success() {
            return Err(Error::AuthSrpWithMessage(
                status_code.as_u16() as i64,
                "Failed to send 2FA to devices".to_string(),
            ));
        }

        Ok(LoginState::Needs2FAVerification)
    }

    pub async fn send_sms_2fa_to_devices(&self, phone_id: u32) -> Result<LoginState, Error> {
        let headers = self.build_2fa_headers(true).await?;

        let body = VerifyBody {
            phone_number: PhoneNumber { id: phone_id },
            mode: "sms".to_string(),
            security_code: None,
        };

        let res = self
            .client
            .put("https://gsa.apple.com/auth/verify/phone")
            .headers(headers)
            .json(&body)
            .send()
            .await?;

        let status_code = res.status();
        log::info!("2FA: request SMS to phone id {phone_id} -> HTTP {status_code}");

        if !status_code.is_success() {
            return Err(Error::AuthSrpWithMessage(
                status_code.as_u16() as i64,
                "Failed to send SMS 2FA to devices".to_string(),
            ));
        }

        Ok(LoginState::NeedsSMS2FAVerification(body))
    }

    pub async fn get_auth_extras(&self) -> Result<AuthenticationExtras, Error> {
        let headers = self.build_2fa_headers(true).await?;

        let req = self
            .client
            .get("https://gsa.apple.com/auth")
            .headers(headers)
            .header("Accept", "application/json")
            .send()
            .await?;
        let status = req.status().as_u16();
        log::info!("2FA: GET /auth (trusted phones) -> HTTP {status}");
        let mut new_state = req.json::<AuthenticationExtras>().await?;
        if status == 201
            && let Some(id) = new_state.trusted_phone_numbers.first().map(|p| p.id)
        {
            new_state.new_state = Some(LoginState::NeedsSMS2FAVerification(VerifyBody {
                phone_number: PhoneNumber { id },
                mode: "sms".to_string(),
                security_code: None,
            }));
        }

        Ok(new_state)
    }

    pub async fn verify_2fa(&self, code: String) -> Result<LoginState, Error> {
        // The code is typed by the user, so it may hold characters a header can't carry.
        let code = HeaderValue::from_str(&code).map_err(|_| Error::Bad2faCode)?;
        let headers = self.build_2fa_headers(false).await?;
        let res = self
            .client
            .get("https://gsa.apple.com/grandslam/GsService2/validate")
            .headers(headers)
            .header(
                HeaderName::from_static("security-code"),
                code,
            )
            .send()
            .await?;

        let res: plist::Dictionary = plist::from_bytes(res.text().await?.as_bytes())?;
        let status = res
            .get("Status")
            .and_then(|s| s.as_dictionary())
            .unwrap_or(&res);
        log::info!(
            "2FA: verify device code -> ec {:?}, em {:?}",
            status.get("ec").and_then(|v| v.as_signed_integer()),
            status.get("em").and_then(|v| v.as_string())
        );

        super::check_error(&res)?;

        Ok(LoginState::NeedsLogin)
    }

    pub async fn verify_sms_2fa(
        &self,
        code: String,
        mut body: VerifyBody,
    ) -> Result<LoginState, Error> {
        let headers = self.build_2fa_headers(true).await?;
        body.security_code = Some(VerifyCode { code });
        let res = self
            .client
            .post("https://gsa.apple.com/auth/verify/phone/securitycode")
            .headers(headers)
            .json(&body)
            .send()
            .await?;

        let status_code = res.status();
        if !status_code.is_success() {
            // Apple's error body explains why (wrong code, expired, locked); no secrets in it.
            let body = res.text().await.unwrap_or_default();
            log::info!(
                "2FA: verify SMS code -> HTTP {status_code}: {}",
                body.chars().take(400).collect::<String>()
            );
            return Err(Error::Bad2faCode);
        }
        log::info!("2FA: verify SMS code -> HTTP {status_code}");

        // TODO: 423 http code may occur, in this case we to ask for sending
        // last code sent (unlikely it would even work), or try again later
        if !status_code.is_success() {
            return Err(Error::Bad2faCode);
        }

        Ok(LoginState::NeedsLogin)
    }

    async fn build_2fa_headers(&self, sms: bool) -> Result<HeaderMap, Error> {
        let spd = self.spd.as_ref().ok_or(Error::Parse)?;
        let dsid = field(spd, "adsid", |v| v.as_string())?;
        let token = field(spd, "GsIdmsToken", |v| v.as_string())?;

        let identity_token = general_purpose::STANDARD.encode(format!("{}:{}", dsid, token));

        let mut headers = HeaderMap::new();
        let valid_anisette = self.get_anisette().await?;
        for (k, v) in valid_anisette.generate_headers(false, true, true) {
            headers.insert(
                HeaderName::from_bytes(k.as_bytes()).map_err(|_| Error::Parse)?,
                header_value(&v)?,
            );
        }
        if !sms {
            headers.insert("Content-Type", HeaderValue::from_static("text/x-xml-plist"));
            headers.insert("Accept", HeaderValue::from_static("text/x-xml-plist"));
        } else {
            headers.insert("Content-Type", HeaderValue::from_static("application/json"));
            headers.insert("Accept", HeaderValue::from_static("application/json"));
        }
        headers.insert(
            "User-Agent",
            header_value(&valid_anisette.user_agent)?,
        );
        headers.insert("Accept-Language", HeaderValue::from_static("en-us"));
        headers.append(
            "X-Apple-Identity-Token",
            header_value(&identity_token)?,
        );

        if let Ok(locale) = valid_anisette.get_header("x-apple-locale") {
            headers.insert("Loc", header_value(&locale)?);
        }

        Ok(headers)
    }
}
