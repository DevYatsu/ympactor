//! Finds the developer disk image for a version of iOS, and keeps it for the next time.
//! The device only mounts images that Apple signed, so the mirror needs no trust.

use std::path::PathBuf;

use plume_utils::{DeveloperImage, Device};

use crate::defaults::get_data_path;

const MIRROR: &str = "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/main";
const MAX_FILE_SIZE: usize = 200 * 1024 * 1024;

/// The mirror's folder for a version of iOS, and the files in it.
fn files_for(version: (u32, u32)) -> (String, &'static [&'static str]) {
    if version.0 >= 17 {
        (
            "PersonalizedImages/Xcode_iOS_DDI_Personalized".to_string(),
            &["Image.dmg", "BuildManifest.plist", "Image.dmg.trustcache"],
        )
    } else {
        (
            format!("DeveloperDiskImages/{}.{}", version.0, version.1),
            &["DeveloperDiskImage.dmg", "DeveloperDiskImage.dmg.signature"],
        )
    }
}

fn cache_dir(folder: &str) -> PathBuf {
    get_data_path().join("developer_images").join(folder)
}

pub async fn mount(device: Device, version: (u32, u32)) -> Result<(), String> {
    let (folder, names) = files_for(version);
    let cache = cache_dir(&folder);
    let mut files = Vec::new();
    for name in names {
        files.push(load(&folder, &cache, name).await?);
    }
    let mut files = files.into_iter();
    let mut next = || files.next().unwrap_or_default();
    let image = if version.0 >= 17 {
        DeveloperImage::Personalized {
            image: next(),
            build_manifest: next(),
            trust_cache: next(),
        }
    } else {
        DeveloperImage::Signed {
            image: next(),
            signature: next(),
        }
    };
    device.mount_developer_image(image).await.map_err(|e| {
        // A newer iOS can need a newer image, so download it again next time.
        std::fs::remove_dir_all(&cache).ok();
        e.to_string()
    })
}

async fn load(folder: &str, cache: &std::path::Path, name: &str) -> Result<Vec<u8>, String> {
    let path = cache.join(name);
    if let Ok(data) = std::fs::read(&path) {
        return Ok(data);
    }
    let data = crate::http::get(&format!("{MIRROR}/{folder}/{name}"), MAX_FILE_SIZE).await?;
    // Renamed once complete, so that a crash cannot leave half a file behind.
    let partial = cache.join(format!("{name}.partial"));
    std::fs::create_dir_all(cache)
        .and_then(|()| std::fs::write(&partial, &data))
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|e| e.to_string())?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_per_version_until_ios_17() {
        assert_eq!(files_for((16, 4)).0, "DeveloperDiskImages/16.4");
        assert_eq!(files_for((17, 4)), files_for((26, 1)));
    }
}
