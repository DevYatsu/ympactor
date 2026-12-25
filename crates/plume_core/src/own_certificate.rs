//! A certificate the user got elsewhere, with the provisioning profile it signs with. The profile
//! has the certificate too, so only the key is kept beside it.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use pem_rfc7468::{LineEnding, encode_string};

use crate::utils::{key_file, write_private};
use crate::{CertificateIdentity, Error, MobileProvision, secrets};

const PROFILE_FILE: &str = "profile.mobileprovision";

/// Checks the two files and keeps what signing needs. The password is not kept.
pub fn import(dir: &Path, p12: &[u8], password: &str, profile: &[u8]) -> Result<(), Error> {
    let keystore = p12_keystore::KeyStore::from_pkcs12(p12, password).map_err(|e| match e {
        // Without a checksum, a wrong password only shows once the content is decrypted.
        p12_keystore::error::Error::MacError(_) | p12_keystore::error::Error::UnpadError => {
            Error::CertificatePassword
        }
        e => Error::Certificate(e.to_string()),
    })?;
    let (_, chain) = keystore
        .private_key_chain()
        .ok_or(Error::CertificatePemMissing)?;
    let key = encode_string("PRIVATE KEY", LineEnding::LF, chain.key())
        .map_err(|e| Error::Certificate(e.to_string()))?;
    identity(&key, &MobileProvision::load_with_bytes(profile.to_vec())?)?;

    fs::create_dir_all(dir)?;
    key_file::save(dir, secrets::vault(), &key)?;
    write_private(&dir.join(PROFILE_FILE), profile)?;
    Ok(())
}

/// `None` when no certificate was imported.
pub fn load(dir: &Path) -> Result<Option<(CertificateIdentity, MobileProvision)>, Error> {
    let Some(profile) = profile(dir) else {
        return Ok(None);
    };
    let Some(key) = key_file::load(dir, secrets::vault())? else {
        return Ok(None);
    };
    Ok(Some((identity(&key, &profile)?, profile)))
}

/// The imported profile, to show it without asking for the key.
pub fn profile(dir: &Path) -> Option<MobileProvision> {
    MobileProvision::load_with_path(dir.join(PROFILE_FILE)).ok()
}

pub fn remove(dir: &Path) -> Result<(), Error> {
    key_file::remove(dir, secrets::vault())?;
    match fs::remove_file(dir.join(PROFILE_FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

fn identity(key: &str, profile: &MobileProvision) -> Result<CertificateIdentity, Error> {
    if SystemTime::from(*profile.expiration_date()) < SystemTime::now() {
        return Err(Error::CertificateExpired);
    }
    CertificateIdentity::new_with_key(key, profile.certificates())
}

#[cfg(test)]
mod tests {
    use p12_keystore::{Certificate, KeyStore, KeyStoreEntry, PrivateKeyChain};
    use plist::{Date, Dictionary, Value};
    use std::time::Duration;

    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    /// A certificate as DER, and the .p12 file that holds it.
    fn certificate(password: &str) -> (Vec<u8>, Vec<u8>) {
        let cert = rcgen::generate_simple_self_signed(vec!["test".to_string()]).unwrap();
        let der = cert.serialize_der().unwrap();
        let chain = PrivateKeyChain::new(
            cert.serialize_private_key_der(),
            [1],
            vec![Certificate::from_der(&der).unwrap()],
        );
        let mut keystore = KeyStore::new();
        keystore.add_entry("test", KeyStoreEntry::PrivateKeyChain(chain));
        (der, keystore.writer(password).write().unwrap())
    }

    fn profile_with(certificate: &[u8], expires: SystemTime) -> Vec<u8> {
        let mut plist = Dictionary::new();
        plist.insert("Name".into(), "My profile".into());
        plist.insert("Entitlements".into(), Dictionary::new().into());
        plist.insert("ExpirationDate".into(), Date::from(expires).into());
        let certificates = vec![Value::Data(vec![0]), Value::Data(certificate.to_vec())];
        plist.insert("DeveloperCertificates".into(), certificates.into());
        let mut data = b"signed".to_vec();
        Value::from(plist).to_writer_xml(&mut data).unwrap();
        data
    }

    #[test]
    fn a_certificate_is_kept_only_with_a_profile_that_allows_it() {
        let dir = std::env::temp_dir().join(format!("plume_own_{}", uuid::Uuid::new_v4()));
        let (der, p12) = certificate("secret");
        let (other_der, _) = certificate("secret");
        let later = SystemTime::now() + DAY;
        let valid = profile_with(&der, later);

        let wrong_password = import(&dir, &p12, "wrong", &valid);
        assert!(matches!(wrong_password, Err(Error::CertificatePassword)));
        let not_allowed = import(&dir, &p12, "secret", &profile_with(&other_der, later));
        assert!(matches!(not_allowed, Err(Error::CertificateNotInProfile)));
        let expired = import(&dir, &p12, "secret", &profile_with(&der, later - 2 * DAY));
        assert!(matches!(expired, Err(Error::CertificateExpired)));
        assert!(load(&dir).unwrap().is_none());

        import(&dir, &p12, "secret", &valid).unwrap();
        let (identity, profile) = load(&dir).unwrap().unwrap();
        assert_eq!(identity.cert.unwrap().constructed_data(), der);
        assert_eq!(profile.name(), "My profile");

        remove(&dir).unwrap();
        assert!(load(&dir).unwrap().is_none());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
