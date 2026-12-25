use std::io::Write;
use std::path::Path;

use plist::Value;
use uuid::Uuid;

mod certificate;
pub(crate) mod key_file;
#[cfg(feature = "tweaks")]
mod macho;
mod provision;

pub use certificate::CertificateIdentity;
#[cfg(feature = "tweaks")]
pub use macho::{MachO, MachOExt};
pub use provision::MobileProvision;

/// Writes a file that holds secrets: readable only by the current user, and replaced
/// atomically so a concurrent reader or a crash never sees a half-written file.
pub fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let mut temp_name = path.file_name().unwrap_or_default().to_os_string();
    temp_name.push(format!(".{}.tmp", Uuid::new_v4()));
    let temp_path = path.with_file_name(temp_name);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let result = options
        .open(&temp_path)
        .and_then(|mut file| {
            file.write_all(contents)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temp_path, path));
    if result.is_err() {
        std::fs::remove_file(&temp_path).ok();
    }
    result
}

pub const TEAM_ID_REGEX: &str = r"^[A-Z0-9]{10}\.";

pub fn merge_entitlements(
    base: &mut plist::Dictionary,
    additions: &plist::Dictionary,
    new_team_id: &Option<String>,
    new_application_id: &Option<String>,
) {
    // replaces wildcards in base entitlements with new application id
    // aggressive approach though, lets just hope this works :)
    if let Some(new_app_id) = new_application_id {
        fn replace_wildcard(value: &mut Value, new_app_id: &str) {
            match value {
                Value::String(s) => {
                    if s.contains('*') {
                        *s = s.replace('*', new_app_id);
                    }
                }
                Value::Array(arr) => {
                    for item in arr.iter_mut() {
                        replace_wildcard(item, new_app_id);
                    }
                }
                Value::Dictionary(dict) => {
                    for v in dict.values_mut() {
                        replace_wildcard(v, new_app_id);
                    }
                }
                _ => {}
            }
        }
        for value in base.values_mut() {
            replace_wildcard(value, new_app_id);
        }
    }

    if let Some(Value::Array(groups)) = additions.get("keychain-access-groups") {
        base.insert(
            "keychain-access-groups".to_string(),
            Value::Array(groups.clone()),
        );
    }

    // remove anything that does not match XXXXXXXXXX. (for example, com.apple.token)
    // only XXXXXXXXXX.* is allowed on keychain-access-groups
    if let Some(Value::Array(groups)) = base.get_mut("keychain-access-groups") {
        let re = regex::Regex::new(TEAM_ID_REGEX).unwrap();
        groups.retain(|g| matches!(g, Value::String(s) if re.is_match(s)));
    }

    if let Some(new_id) = new_team_id
        && let Some(Value::Array(groups)) = base.get_mut("keychain-access-groups") {
            for group in groups.iter_mut() {
                if let Value::String(s) = group {
                    let re = regex::Regex::new(TEAM_ID_REGEX).unwrap();
                    if re.is_match(s) {
                        *s = format!("{}.{}", new_id, &s[11..]);
                    }
                }
            }
        }
}

#[cfg(test)]
mod tests {
    use super::write_private;

    #[test]
    fn write_private_replaces_the_file_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("plume_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secret.json");
        std::fs::write(&path, "old").unwrap();

        write_private(&path, b"new").unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
