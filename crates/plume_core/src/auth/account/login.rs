use std::time::Duration;

use omnisette::AnisetteConfiguration;
use plist::{Dictionary, Value};
use reqwest::header::{HeaderMap, HeaderValue};
use sha2::{Digest, Sha256};
use srp::groups::G2048;

use crate::Error;

use crate::auth::account::{check_error, field, parse_response};
use crate::auth::anisette_data::AnisetteData;
use crate::auth::{
    Account, ChallengeRequest, ChallengeRequestBody, GSA_ENDPOINT, InitRequest, InitRequestBody,
    LoginState, RequestHeader, TrustedPhoneNumber, TwoFactorAction, TwoFactorMethod,
    TwoFactorRequest, header_value,
};

/// Apple rejects some newly provisioned anisette identities with SRP error
/// -29004 ("possible environment mismatch"). Retrying with the same identity
/// keeps failing, so sign-in rotates to a fresh identity up to this many times.
const REFUSED_IDENTITY_ERROR_CODE: i64 = -29004;
const MAX_REFUSED_IDENTITY_RETRIES: u32 = 3;
/// Transient edge statuses from gsa.apple.com that succeed on retry.
const MAX_GSA_TRANSIENT_RETRIES: u32 = 4;

fn is_refused_identity_error(err: &Error) -> bool {
    matches!(err, Error::AuthSrpWithMessage(REFUSED_IDENTITY_ERROR_CODE, _))
}

fn is_retryable_gsa_error(err: &Error) -> bool {
    matches!(
        err,
        Error::GeneralHttpError {
            status: 502 | 503 | 504,
            ..
        }
    )
}

impl Account {
    pub async fn login(
        appleid_closure: impl Fn() -> Result<(String, String), String>,
        tfa_closure: impl Fn(TwoFactorRequest) -> Result<TwoFactorAction, String>,
        config: AnisetteConfiguration,
    ) -> Result<Account, Error> {
        let anisette = AnisetteData::new(config).await?;
        Account::login_with_anisette(appleid_closure, tfa_closure, anisette).await
    }

    pub async fn login_with_anisette<
        F: Fn() -> Result<(String, String), String>,
        G: Fn(TwoFactorRequest) -> Result<TwoFactorAction, String>,
    >(
        appleid_closure: F,
        tfa_closure: G,
        anisette: AnisetteData,
    ) -> Result<Account, Error> {
        let mut _self = Account::new_with_anisette(anisette)?;
        let (username, password) = appleid_closure().map_err(|e| {
            Error::AuthSrpWithMessage(0, format!("Failed to get Apple ID credentials: {}", e))
        })?;

        let mut identity_resets: u32 = 0;
        let mut response = loop {
            match _self.login_email_pass(&username, &password).await {
                Ok(state) => break state,
                Err(err)
                    if is_refused_identity_error(&err)
                        && identity_resets < MAX_REFUSED_IDENTITY_RETRIES =>
                {
                    identity_resets += 1;
                    log::warn!(
                        "Apple refused the anisette identity (-29004); provisioning a new one ({identity_resets}/{MAX_REFUSED_IDENTITY_RETRIES})"
                    );
                    _self.reset_anisette().await?;
                }
                Err(err) => return Err(err),
            }
        };
        // Cached so the caller can be offered an SMS fallback even when a trusted
        // device handled the push. Fetched lazily the first time 2FA is needed.
        let mut trusted_phone_numbers: Vec<TrustedPhoneNumber> = Vec::new();
        // A mistyped code re-prompts instead of aborting the whole sign-in.
        const MAX_CODE_ATTEMPTS: u32 = 5;
        let mut rejected_codes: u32 = 0;
        let mut code_rejected = false;

        loop {
            log::info!("2FA: login state {response:?}");
            match response {
                LoginState::NeedsDevice2FA => {
                    response = _self.send_2fa_to_devices().await?;
                    if trusted_phone_numbers.is_empty()
                        && let Ok(extras) = _self.get_auth_extras().await {
                            trusted_phone_numbers = extras.trusted_phone_numbers;
                        }
                }
                LoginState::Needs2FAVerification => {
                    if trusted_phone_numbers.is_empty()
                        && let Ok(extras) = _self.get_auth_extras().await {
                            trusted_phone_numbers = extras.trusted_phone_numbers;
                        }
                    let request = TwoFactorRequest {
                        method: TwoFactorMethod::Device,
                        trusted_phone_numbers: trusted_phone_numbers.clone(),
                        previous_code_rejected: std::mem::take(&mut code_rejected),
                    };
                    match tfa_closure(request).map_err(|e| {
                        Error::AuthSrpWithMessage(0, format!("Failed to get 2FA code: {}", e))
                    })? {
                        TwoFactorAction::SubmitCode(code) => match _self.verify_2fa(code).await {
                            Ok(next) => response = next,
                            // -21669: incorrect verification code.
                            Err(Error::AuthSrpWithMessage(-21669, _) | Error::Bad2faCode)
                                if rejected_codes + 1 < MAX_CODE_ATTEMPTS =>
                            {
                                rejected_codes += 1;
                                code_rejected = true;
                                response = LoginState::Needs2FAVerification;
                            }
                            Err(e) => return Err(e),
                        },
                        TwoFactorAction::SendSms(id) => {
                            response = _self.send_sms_2fa_to_devices(id).await?
                        }
                    }
                }
                LoginState::NeedsSMS2FA => {
                    if trusted_phone_numbers.is_empty()
                        && let Ok(extras) = _self.get_auth_extras().await {
                            trusted_phone_numbers = extras.trusted_phone_numbers;
                            // HTTP 201 from /auth means Apple already texted a code. Asking
                            // for another would invalidate it and leave the user with two
                            // codes, only the second of which works.
                            if let Some(state) = extras.new_state {
                                response = state;
                                continue;
                            }
                        }
                    let id = trusted_phone_numbers.first().map(|p| p.id).unwrap_or(1);
                    response = _self.send_sms_2fa_to_devices(id).await?;
                }
                LoginState::NeedsSMS2FAVerification(body) => {
                    let request = TwoFactorRequest {
                        method: TwoFactorMethod::Sms,
                        trusted_phone_numbers: trusted_phone_numbers.clone(),
                        previous_code_rejected: std::mem::take(&mut code_rejected),
                    };
                    match tfa_closure(request).map_err(|e| {
                        Error::AuthSrpWithMessage(0, format!("Failed to get SMS 2FA code: {}", e))
                    })? {
                        TwoFactorAction::SubmitCode(code) => {
                            match _self.verify_sms_2fa(code, body.clone()).await {
                                Ok(next) => response = next,
                                Err(Error::Bad2faCode)
                                    if rejected_codes + 1 < MAX_CODE_ATTEMPTS =>
                                {
                                    rejected_codes += 1;
                                    code_rejected = true;
                                    response = LoginState::NeedsSMS2FAVerification(body);
                                }
                                Err(e) => return Err(e),
                            }
                        }
                        TwoFactorAction::SendSms(id) => {
                            response = _self.send_sms_2fa_to_devices(id).await?
                        }
                    }
                }
                LoginState::NeedsLogin => {
                    response = _self.login_email_pass(&username, &password).await?
                }
                LoginState::LoggedIn => return Ok(_self),
                LoginState::NeedsExtraStep(step) => {
                    if _self.get_pet().is_some() {
                        return Ok(_self);
                    } else {
                        return Err(Error::ExtraStep(step));
                    }
                }
            }
        }
    }

    pub async fn login_email_pass(
        &mut self,
        username: &str,
        password: &str,
    ) -> Result<LoginState, Error> {
        let username_for_spd = username.to_string().to_lowercase();
        let srp_client = srp::Client::<G2048, Sha256>::new_with_options(false);
        let a: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
        let a_pub = srp_client.compute_public_ephemeral(&a);

        let anisette = self.get_anisette().await?;

        let mut gsa_headers = HeaderMap::new();
        gsa_headers.insert(
            "Content-Type",
            HeaderValue::from_str("text/x-xml-plist").unwrap(),
        );
        gsa_headers.insert("Accept", HeaderValue::from_str("*/*").unwrap());
        gsa_headers.insert(
            "User-Agent",
            header_value(&anisette.user_agent)?,
        );
        gsa_headers.insert(
            "X-MMe-Client-Info",
            header_value(&anisette.get_header("x-mme-client-info")?)?,
        );

        let header = RequestHeader {
            version: "1.0.1".to_string(),
        };
        let init_body = InitRequestBody {
            a_pub: plist::Value::Data(a_pub),
            cpd: anisette.to_plist(true, false, false),
            operation: "init".to_string(),
            ps: vec!["s2k".to_string(), "s2k_fo".to_string()],
            username: username_for_spd.clone(),
        };

        let init_packet = InitRequest {
            header: header.clone(),
            request: init_body,
        };

        let mut buffer = Vec::new();
        plist::to_writer_xml(&mut buffer, &init_packet)?;

        let res = self.post_gsa_with_retry(&gsa_headers, &buffer).await?;
        check_error(&res)?;

        let salt = field(&res, "s", |v| v.as_data())?;
        let b_pub = field(&res, "B", |v| v.as_data())?;
        let iters = field(&res, "i", |v| v.as_signed_integer())?;
        let c = field(&res, "c", |v| v.as_string())?;

        let hashed_password = Sha256::digest(password.as_bytes());

        let mut password_buf = [0u8; 32];
        pbkdf2::pbkdf2::<hmac::Hmac<Sha256>>(
            &hashed_password,
            salt,
            iters as u32,
            &mut password_buf,
        )?;

        let verifier = srp_client
            .process_reply(&a, username_for_spd.as_bytes(), &password_buf, salt, b_pub)
            .map_err(|e| Error::AuthSrpWithMessage(0, format!("Invalid server reply: {e}")))?;

        let challenge_body = ChallengeRequestBody {
            m: plist::Value::Data(verifier.proof().to_vec()),
            c: c.to_string(),
            cpd: anisette.to_plist(true, false, false),
            operation: "complete".to_string(),
            username: username_for_spd.clone(),
        };

        let challenge_packet = ChallengeRequest {
            header,
            request: challenge_body,
        };

        let mut buffer = Vec::new();
        plist::to_writer_xml(&mut buffer, &challenge_packet)?;

        gsa_headers.insert("Connection", HeaderValue::from_static("close"));

        let res = self.post_gsa_with_retry(&gsa_headers, &buffer).await?;
        check_error(&res)?;

        let m2 = field(&res, "M2", |v| v.as_data())?;
        verifier
            .verify_server(m2)
            .map_err(|e| Error::AuthSrpWithMessage(0, format!("Invalid server proof: {e}")))?;

        let spd_encrypted = field(&res, "spd", |v| v.as_data())?;
        let spd_decrypted = super::decrypt_cbc(&verifier, spd_encrypted)?;
        let mut spd: Dictionary = plist::from_bytes(&spd_decrypted)?;

        if !spd.contains_key("appleId") {
            spd.insert(
                "appleId".to_string(),
                plist::Value::String(username_for_spd),
            );
        }

        self.spd = Some(spd);

        let status = field(&res, "Status", |v| v.as_dictionary())?;
        if let Some(Value::String(auth_type)) = status.get("au") {
            log::info!("2FA: GSA auth type {auth_type:?}");
            return match auth_type.as_str() {
                "trustedDeviceSecondaryAuth" => Ok(LoginState::NeedsDevice2FA),
                "secondaryAuth" => Ok(LoginState::NeedsSMS2FA),
                other => Ok(LoginState::NeedsExtraStep(other.to_string())),
            };
        }

        if status.get("hsc").and_then(|v| v.as_signed_integer()) == Some(409) {
            return Ok(LoginState::Needs2FAVerification);
        }

        Ok(LoginState::LoggedIn)
    }

    pub fn get_pet(&self) -> Option<String> {
        let tokens = self.spd.as_ref()?.get("t")?.as_dictionary()?;
        let pet = tokens.get("com.apple.gs.idms.pet")?.as_dictionary()?;

        Some(pet.get("token")?.as_string()?.to_string())
    }

    pub fn get_name(&self) -> (String, String) {
        // Only used for display, and Apple leaves these out for some accounts.
        let name = |key: &str| {
            self.spd
                .as_ref()
                .and_then(|spd| spd.get(key))
                .and_then(|v| v.as_string())
                .unwrap_or_default()
                .to_string()
        };
        (name("fn"), name("ln"))
    }

    async fn post_gsa_with_retry(
        &self,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<Dictionary, Error> {
        let mut attempt: u32 = 0;
        loop {
            let res = self
                .client
                .post(GSA_ENDPOINT)
                .headers(headers.clone())
                .body(body.to_vec())
                .send()
                .await;
            match parse_response(res).await {
                Ok(dict) => return Ok(dict),
                Err(err)
                    if is_retryable_gsa_error(&err) && attempt < MAX_GSA_TRANSIENT_RETRIES =>
                {
                    attempt += 1;
                    let delay = Duration::from_millis(500 * (1u64 << (attempt - 1)));
                    log::warn!(
                        "Transient GrandSlam error ({err}); retrying attempt {attempt}/{MAX_GSA_TRANSIENT_RETRIES} in {delay:?}"
                    );
                    tokio::time::sleep(delay).await;
                }
                Err(err) => return Err(err),
            }
        }
    }

    pub async fn get_anisette(&self) -> Result<AnisetteData, Error> {
        let mut locked = self.anisette.lock().await;
        if locked.needs_refresh() {
            *locked = locked.refresh().await?;
        }
        Ok(locked.clone())
    }

    async fn reset_anisette(&self) -> Result<AnisetteData, Error> {
        let mut locked = self.anisette.lock().await;
        *locked = locked.reset_and_refresh().await?;
        Ok(locked.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_identity_only_matches_29004() {
        assert!(is_refused_identity_error(&Error::AuthSrpWithMessage(
            -29004,
            "This action could not be completed due to possible environment mismatch.".into(),
        )));
        assert!(!is_refused_identity_error(&Error::AuthSrpWithMessage(
            -22406,
            "Incorrect password".into(),
        )));
        assert!(!is_refused_identity_error(&Error::AuthSrpWithMessage(
            -1,
            "Unexpected response".into(),
        )));
        assert!(!is_refused_identity_error(&Error::Bad2faCode));
    }

    #[test]
    fn retryable_gsa_matches_502_503_504_only() {
        for status in [502, 503, 504] {
            assert!(is_retryable_gsa_error(&Error::GeneralHttpError {
                url: GSA_ENDPOINT.into(),
                status,
            }));
        }
        for status in [400, 403, 429, 500] {
            assert!(!is_retryable_gsa_error(&Error::GeneralHttpError {
                url: GSA_ENDPOINT.into(),
                status,
            }));
        }
        assert!(!is_retryable_gsa_error(&Error::Bad2faCode));
    }
}
