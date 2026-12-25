#![allow(clippy::all)]

mod bundle;
mod cgbi;
mod developer;
mod device;
mod options;
mod package;
mod remote;
mod signer;
mod tweak;
mod upload;

use std::path::Path;

pub use bundle::{Bundle, BundleType}; // Bundle helper
pub use developer::{DeveloperImage, DeveloperStatus}; // Developer tools
pub use device::{Device, InstallProgress, InstalledApp, device_labels, get_device_for_id, install_app_mac, remote_pairing_path}; // Device helper
pub use options::{
    SignerApp, // Supported app types
    SignerAppReal,
    SignerEmbedding,   // Embedding options
    SignerFeatures,    // Feature support options
    SignerInstallMode, // Installation mode
    SignerMode,        // Signing mode
    SignerOptions,     // Main
};
pub use package::{Package, bundle_icon_png, delete_after_finished}; // Package helper
pub use remote::RemoteAddress; // Devices on another network
pub use signer::Signer; // Signer
pub use tweak::Tweak; // Tweak helper

use thiserror::Error as ThisError;
#[derive(Debug, ThisError)]
pub enum Error {
    #[error("Info.plist not found")]
    BundleInfoPlistMissing,
    // Device
    #[error("Bundle failed to rename, make sure its available: {0}")]
    BundleFailedToCopy(String),
    // Tweak
    #[error("Invalid tweak file path")]
    TweakInvalidPath,
    #[error("Tweak extraction failed: {0}")]
    TweakExtractionFailed(String),
    #[error("Unsupported file type: {0}")]
    UnsupportedFileType(String),

    #[error("Zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("Info.plist not found")]
    PackageInfoPlistMissing,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Plist error: {0}")]
    Plist(#[from] plist::Error),
    #[error("Core error: {0}")]
    Core(#[from] plume_core::Error),
    #[error("Idevice error: {0}")]
    Idevice(#[from] idevice::IdeviceError),
    #[error("Codesign error: {0}")]
    Codesign(#[from] plume_core::AppleCodesignError),
    #[error("Other error: {0}")]
    Other(String),
    #[error("Image error: {0}")]
    Image(#[from] image::ImageError),
}

impl Error {
    /// The device went away, so nothing is wrong with what it was sent.
    pub fn is_connection_lost(&self) -> bool {
        matches!(self, Error::Idevice(idevice::IdeviceError::Socket(_)))
    }
}

pub trait PlistInfoTrait {
    fn get_name(&self) -> Option<String>;
    fn get_executable(&self) -> Option<String>;
    fn get_bundle_identifier(&self) -> Option<String>;
    fn get_bundle_name(&self) -> Option<String>;
    fn get_version(&self) -> Option<String>;
    fn get_build_version(&self) -> Option<String>;
}

/// Moves a folder, or copies it when it can't be moved, such as to another disk.
pub async fn move_dir(src: &Path, dst: &Path) -> Result<(), Error> {
    if let Some(parent) = dst.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    if tokio::fs::rename(src, dst).await.is_err() {
        copy_dir_recursively(src, dst).await?;
    }
    Ok(())
}

pub async fn copy_dir_recursively(src: &Path, dst: &Path) -> Result<(), Error> {
    use tokio::fs;

    fs::create_dir_all(dst).await?;
    let mut entries = fs::read_dir(src).await?;

    while let Some(entry) = entries.next_entry().await? {
        let file_type = entry.file_type().await?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());

        if file_type.is_symlink() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::symlink;
                let target = fs::read_link(&src_path).await?;
                symlink(&target, &dst_path)?;
            }
        } else if file_type.is_dir() {
            Box::pin(copy_dir_recursively(&src_path, &dst_path)).await?;
        } else if file_type.is_file() {
            fs::copy(&src_path, &dst_path).await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_folder_that_cannot_be_moved_is_copied() {
        let root = std::env::temp_dir().join(format!("plume_move_{}", uuid::Uuid::new_v4()));
        let make_app = |name: &str| {
            let app = root.join(name);
            std::fs::create_dir_all(app.join("Frameworks")).unwrap();
            std::fs::write(app.join("Frameworks/lib"), name).unwrap();
            app
        };
        let read = |app: &Path| std::fs::read_to_string(app.join("Frameworks/lib")).unwrap();

        let moved = root.join("store/moved.app");
        let app = make_app("one");
        move_dir(&app, &moved).await.unwrap();
        assert_eq!(read(&moved), "one");
        assert!(!app.exists());

        // A folder can't replace one that has files, so this one has to be copied.
        let app = make_app("two");
        move_dir(&app, &moved).await.unwrap();
        assert_eq!(read(&moved), "two");
        assert!(app.exists());

        std::fs::remove_dir_all(root).unwrap();
    }
}
