mod login;
mod token;
mod two_factor_auth;

use aes::cipher::BlockModeDecrypt;
use cbc::cipher::{KeyIvInit, block_padding::Pkcs7};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::Response;
use reqwest::header::{HeaderMap, HeaderValue};
use sha2::Sha256;
use srp::ClientVerifier;

use crate::Error;
use crate::auth::anisette_data::AnisetteData;
use crate::auth::header_value;

pub(super) fn gsa_headers(anisette: &AnisetteData) -> Result<HeaderMap, Error> {
    let mut headers = HeaderMap::new();
    headers.insert("Content-Type", HeaderValue::from_static("text/x-xml-plist"));
    headers.insert("Accept", HeaderValue::from_static("text/x-xml-plist"));
    headers.insert("User-Agent", header_value(&anisette.user_agent)?);
    headers.insert(
        "X-Mme-Client-Info",
        header_value(&anisette.get_header("x-mme-client-info")?)?,
    );
    headers.insert("X-Apple-Client-App-Name", HeaderValue::from_static("Xcode"));
    headers.insert(
        "X-Apple-I-Client-Bundle-Id",
        HeaderValue::from_static("com.apple.dt.Xcode"),
    );
    headers.insert("X-Xcode-Version", HeaderValue::from_static("27.0 (27A5218g)"));
    headers.insert(
        "X-Apple-App-Info",
        HeaderValue::from_static("com.apple.gs.xcode.auth"),
    );
    headers.insert("X-Apple-I-SRL-NO", HeaderValue::from_static("C02000000000"));
    headers.insert("Connection", HeaderValue::from_static("close"));
    Ok(headers)
}

pub async fn parse_response(
    res: Result<Response, reqwest::Error>,
) -> Result<plist::Dictionary, Error> {
    let res = res?;
    let status = res.status();

    if !status.is_success() {
        return Err(Error::GeneralHttpError {
            url: res.url().to_string(),
            status: status.as_u16(),
            // body: res.text().await?,
        });
    }

    let text = res.text().await?;
    let res: plist::Dictionary = plist::from_bytes(text.as_bytes())?;
    res.get("Response")
        .and_then(|response| response.as_dictionary())
        .cloned()
        .ok_or(Error::Parse)
}

pub fn check_error(res: &plist::Dictionary) -> Result<(), Error> {
    let res = match res.get("Status") {
        Some(plist::Value::Dictionary(d)) => d,
        _ => res,
    };

    let code = res
        .get("ec")
        .and_then(|v| v.as_signed_integer())
        .ok_or(Error::Parse)?;
    if code != 0 {
        let message = res
            .get("em")
            .and_then(|v| v.as_string())
            .unwrap_or("Unknown error");
        return Err(Error::AuthSrpWithMessage(code, message.to_owned()));
    }

    Ok(())
}

pub fn decrypt_cbc(usr: &ClientVerifier<Sha256>, data: &[u8]) -> Result<Vec<u8>, Error> {
    let extra_data_key = create_session_key(usr, "extra data key:");
    let extra_data_iv = create_session_key(usr, "extra data iv:");
    let extra_data_iv = &extra_data_iv[..16];

    cbc::Decryptor::<aes::Aes256>::new_from_slices(&extra_data_key, extra_data_iv)
        .unwrap()
        .decrypt_padded_vec::<Pkcs7>(data)
        .map_err(|_| Error::Parse)
}

/// Reads a required field of an Apple response, which is an error rather than a crash
/// when Apple changes or omits it.
pub(super) fn field<'a, T>(
    dict: &'a plist::Dictionary,
    key: &str,
    convert: impl FnOnce(&'a plist::Value) -> Option<T>,
) -> Result<T, Error> {
    dict.get(key).and_then(convert).ok_or_else(|| {
        log::error!("Apple response has no usable {key:?} field");
        Error::Parse
    })
}

pub fn create_session_key(usr: &ClientVerifier<Sha256>, name: &str) -> Vec<u8> {
    Hmac::<Sha256>::new_from_slice(usr.key())
        .unwrap()
        .chain_update(name.as_bytes())
        .finalize()
        .into_bytes()
        .to_vec()
}
