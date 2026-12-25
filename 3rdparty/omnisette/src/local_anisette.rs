//! The identity of this Mac, which its own system makes. No other system has one that Apple
//! accepts: it refuses the data of its Android library since October 2026.

use std::collections::HashMap;
use std::ffi::CStr;

use async_trait::async_trait;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyClass;
use objc2::{msg_send, sel};
use objc2_foundation::{NSDictionary, NSString, ns_string};

use crate::AnisetteError;
use crate::anisette_headers_provider::AnisetteHeadersProvider;
use crate::remote_anisette_v3::AnisetteData;

/// Stands for this Mac where the address of a server is expected.
pub const LOCAL_ANISETTE: &str = "local";

const FRAMEWORK: &CStr = c"/System/Library/PrivateFrameworks/AOSKit.framework/AOSKit";

pub struct LocalAnisetteProvider {
    pub serial: String,
}

#[async_trait]
impl AnisetteHeadersProvider for LocalAnisetteProvider {
    async fn get_anisette_headers(
        &mut self,
        _skip_provisioning: bool,
    ) -> Result<HashMap<String, String>, AnisetteError> {
        // No server takes over: the user chose not to depend on one.
        let data = system_identity()
            .ok_or_else(|| anyhow::anyhow!("macOS gave no Anisette data, choose a server"))?;
        Ok(data.get_headers(self.serial.clone()))
    }
}

/// `None` when this version of macOS has no such thing.
fn system_identity() -> Option<AnisetteData> {
    autoreleasepool(|_| {
        // SAFETY: a framework of the system, and methods that are checked to exist. One returns
        // a string, the other takes a string and returns a dictionary of strings.
        let (device_id, headers) = unsafe {
            if libc::dlopen(FRAMEWORK.as_ptr(), libc::RTLD_NOW).is_null() {
                return None;
            }
            let utilities = AnyClass::get(c"AOSUtilities")?;
            utilities.class_method(sel!(machineUDID))?;
            utilities.class_method(sel!(retrieveOTPHeadersForDSID:))?;
            // Apple refuses the data with the ID of another device.
            let device_id: Option<Retained<NSString>> = msg_send![utilities, machineUDID];
            // -2 stands for the Mac itself, instead of an account.
            let headers: Option<Retained<NSDictionary<NSString, NSString>>> =
                msg_send![utilities, retrieveOTPHeadersForDSID: ns_string!("-2")];
            (device_id?, headers?)
        };
        Some(AnisetteData::of_this_mac(
            device_id.to_string(),
            headers.objectForKey(ns_string!("X-Apple-MD-M"))?.to_string(),
            headers.objectForKey(ns_string!("X-Apple-MD"))?.to_string(),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Named like the others that CI skips: its Macs are virtual, and may have no identity.
    #[tokio::test]
    async fn fetch_anisette_local() {
        let mut provider = LocalAnisetteProvider { serial: "0".to_string() };
        let first = provider.get_authentication_headers().await.unwrap();
        let again = provider.get_authentication_headers().await.unwrap();
        for header in ["X-Apple-I-MD-M", "X-Mme-Device-Id", "X-Apple-I-MD-LU"] {
            assert!(!first[header].is_empty());
            // Not `assert_eq`, which would print the identity of the Mac.
            assert!(first[header] == again[header], "{header} changed");
        }
        assert!(!first["X-Apple-I-MD"].is_empty());
    }
}
