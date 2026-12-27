use omnisette::AnisetteConfiguration;
use plist::{Dictionary, Value};
use sha2::{Digest, Sha256};
use srp::groups::G2048;

use crate::Error;

use crate::auth::account::{check_error, field, gsa_headers, parse_response};
use crate::auth::anisette_data::AnisetteData;
use crate::auth::{
    Account, ChallengeRequest, ChallengeRequestBody, GSA_ENDPOINT, InitRequest, InitRequestBody,
    LoginState, RequestHeader, TrustedPhoneNumber, TwoFactorAction, TwoFactorMethod,
    TwoFactorRequest,
};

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

        let mut response = _self.login_email_pass(&username, &password).await?;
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

        let gsa_headers = gsa_headers(&anisette)?;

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

        let res = self
            .client
            .post(GSA_ENDPOINT)
            .headers(gsa_headers.clone())
            .body(buffer)
            .send()
            .await;

        let res = parse_response(res).await?;
        let init_status = res.get("Status").and_then(|v| v.as_dictionary());
        log::debug!(
            "GSA init response: sp={:?}, i={:?}, has_s={}, has_B={}, ec={:?}, hsc={:?}",
            res.get("sp").and_then(|v| v.as_string()),
            res.get("i").and_then(|v| v.as_signed_integer()),
            res.get("s").and_then(|v| v.as_data()).is_some(),
            res.get("B").and_then(|v| v.as_data()).is_some(),
            init_status
                .and_then(|s| s.get("ec"))
                .and_then(|v| v.as_signed_integer()),
            init_status
                .and_then(|s| s.get("hsc"))
                .and_then(|v| v.as_signed_integer()),
        );
        check_error(&res)?;

        let salt = field(&res, "s", |v| v.as_data())?;
        let b_pub = field(&res, "B", |v| v.as_data())?;
        let iters = field(&res, "i", |v| v.as_signed_integer())?;
        let iters = u32::try_from(iters).map_err(|_| Error::Parse)?;
        let c = field(&res, "c", |v| v.as_string())?;
        let protocol = field(&res, "sp", |v| v.as_string())?;

        let password_buf = derive_srp_password(protocol, password, salt, iters)?;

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

        let res = self
            .client
            .post(GSA_ENDPOINT)
            .headers(gsa_headers)
            .body(buffer)
            .send()
            .await;

        let res = parse_response(res).await?;
        let complete_status = res.get("Status").and_then(|v| v.as_dictionary());
        log::debug!(
            "GSA complete response: ec={:?}, hsc={:?}, au={:?}",
            complete_status
                .and_then(|s| s.get("ec"))
                .and_then(|v| v.as_signed_integer()),
            complete_status
                .and_then(|s| s.get("hsc"))
                .and_then(|v| v.as_signed_integer()),
            complete_status
                .and_then(|s| s.get("au"))
                .and_then(|v| v.as_string()),
        );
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

    pub async fn get_anisette(&self) -> Result<AnisetteData, Error> {
        let mut locked = self.anisette.lock().await;
        if locked.needs_refresh() {
            *locked = locked.refresh().await?;
        }
        Ok(locked.clone())
    }
}

fn derive_srp_password(
    protocol: &str,
    password: &str,
    salt: &[u8],
    iters: u32,
) -> Result<[u8; 32], Error> {
    let hashed_password = Sha256::digest(password.as_bytes());
    let password_input = match protocol {
        "s2k" => hashed_password.to_vec(),
        "s2k_fo" => hex::encode(hashed_password).into_bytes(),
        other => {
            return Err(Error::AuthSrpWithMessage(
                0,
                format!("Unsupported SRP protocol: {other}"),
            ));
        }
    };

    let mut password_buf = [0u8; 32];
    pbkdf2::pbkdf2::<hmac::Hmac<Sha256>>(&password_input, salt, iters, &mut password_buf)?;
    Ok(password_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_srp_password_handles_s2k_and_s2k_fo() {
        let salt = b"0123456789abcdef";
        let iters = 100;
        let password = "password";
        let digest = Sha256::digest(password.as_bytes());

        let mut expected_s2k = [0u8; 32];
        pbkdf2::pbkdf2::<hmac::Hmac<Sha256>>(&digest, salt, iters, &mut expected_s2k).unwrap();
        let actual_s2k = derive_srp_password("s2k", password, salt, iters).unwrap();
        assert_eq!(actual_s2k, expected_s2k);

        let hex_digest = hex::encode(digest);
        let mut expected_s2k_fo = [0u8; 32];
        pbkdf2::pbkdf2::<hmac::Hmac<Sha256>>(
            hex_digest.as_bytes(),
            salt,
            iters,
            &mut expected_s2k_fo,
        )
        .unwrap();
        let actual_s2k_fo = derive_srp_password("s2k_fo", password, salt, iters).unwrap();
        assert_eq!(actual_s2k_fo, expected_s2k_fo);
        assert_ne!(actual_s2k_fo, actual_s2k);
    }

    #[test]
    fn derive_srp_password_rejects_unknown_protocol() {
        let err = derive_srp_password("unknown", "password", b"salt", 10).unwrap_err();
        assert!(matches!(err, Error::AuthSrpWithMessage(0, _)));
    }
}
