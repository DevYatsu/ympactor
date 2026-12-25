//! Replaces the running app with a downloaded version of itself.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::relaunch::OtherVersion;

/// How this copy of the app was installed, which decides what can replace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installation {
    /// A macOS app bundle, replaced by the one in the disk image.
    Bundle(PathBuf),
    AppImage(PathBuf),
    /// Installed on Windows by the setup program, which also does the update.
    Setup,
}

impl Installation {
    /// `None` when the app cannot replace itself: a build from source, a copy started from
    /// the disk image, a bare Windows executable, or a folder the user cannot write to.
    pub fn current() -> Option<Self> {
        let app_image = std::env::var_os("APPIMAGE").zip(std::env::var_os("APPDIR"));
        Self::detect(
            std::env::consts::OS,
            &std::env::current_exe().ok()?,
            app_image.map(|(file, mount)| (file.into(), mount.into())),
        )
        .filter(Self::is_writable)
    }

    fn detect(os: &str, exe: &Path, app_image: Option<(PathBuf, PathBuf)>) -> Option<Self> {
        match os {
            "macos" => {
                let app = exe.ancestors().nth(3)?;
                (app.extension()? == "app").then(|| Self::Bundle(app.to_path_buf()))
            }
            // An app started from another AppImage inherits these variables from it.
            "linux" => app_image
                .filter(|(_, mount)| exe.starts_with(mount))
                .map(|(file, _)| Self::AppImage(file)),
            "windows" if exe.with_file_name("Uninstall.exe").exists() => Some(Self::Setup),
            _ => None,
        }
    }

    fn is_writable(&self) -> bool {
        let Some(target) = self.target() else {
            return true;
        };
        let probe = sibling(target, "probe");
        let result = std::fs::File::create(&probe);
        std::fs::remove_file(probe).ok();
        result.is_ok()
    }

    /// What is replaced on disk, unless the setup program takes care of it.
    fn target(&self) -> Option<&Path> {
        match self {
            Self::Bundle(path) | Self::AppImage(path) => Some(path),
            Self::Setup => None,
        }
    }

    /// The file of a release that updates this installation. Named by `release.yml`.
    pub fn asset_name(&self) -> String {
        let arch = std::env::consts::ARCH;
        let arm64 = if arch == "aarch64" { "arm64" } else { arch };
        match self {
            Self::Bundle(_) => format!("Ympactor-macos-{arm64}.dmg"),
            Self::AppImage(_) => format!("Ympactor-linux-{arch}.appimage"),
            Self::Setup => format!("Ympactor-windows-{arm64}-setup.exe"),
        }
    }

    /// Puts the downloaded version in place. The app has to quit afterwards.
    pub fn replace_with(&self, download: &Path) -> Result<(), String> {
        let Some(target) = self.target() else {
            return run_setup(download).map_err(|e| e.to_string());
        };
        let new = sibling(target, "new");
        remove(&new);
        let result = match self {
            Self::Bundle(_) => copy_from_disk_image(download, &new),
            _ => copy_program(download, &new, target).map_err(|e| e.to_string()),
        }
        .and_then(|()| swap(target, &new).map_err(|e| e.to_string()));
        if result.is_err() {
            remove(&new);
        }
        result
    }

    /// Starts the new version. The setup program does this itself, once it is done.
    pub fn launch(&self) -> io::Result<()> {
        match self {
            // Through Launch Services, so that the app does not depend on this process.
            Self::Bundle(app) => Command::new("/usr/bin/open").arg("-n").arg(app).spawn(),
            Self::AppImage(file) => Command::new(file).spawn(),
            Self::Setup => return Ok(()),
        }
        .map(drop)
    }

    /// Deletes the replaced version, if that failed during the update.
    pub fn clean_up(&self) {
        if let Some(target) = self.target() {
            remove(&sibling(target, "old"));
        }
    }
}

/// The file that starts this copy of the app.
pub fn running_program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app_image = std::env::var_os("APPIMAGE").zip(std::env::var_os("APPDIR"));
    Some(match app_image {
        // An app started from another AppImage inherits these variables from it.
        Some((file, mount)) if exe.starts_with(&mount) => file.into(),
        _ => exe,
    })
}

/// Starts a copy of the app from the file given by [`running_program`].
pub fn launch_program(program: &Path) -> io::Result<()> {
    match Installation::detect(std::env::consts::OS, program, None) {
        Some(bundle @ Installation::Bundle(_)) => bundle.launch(),
        _ => Command::new(program).spawn().map(drop),
    }
}

/// The app that is now where this one was started from, which the user may have replaced.
pub fn version_on_disk() -> Option<OtherVersion> {
    let program = std::env::current_exe().ok()?;
    let Installation::Bundle(app) = Installation::detect(std::env::consts::OS, &program, None)?
    else {
        return None;
    };
    Some(OtherVersion {
        version: bundle_version(&app)?,
        program,
    })
}

fn bundle_version(app: &Path) -> Option<String> {
    let info: plist::Dictionary = plist::from_file(app.join("Contents/Info.plist")).ok()?;
    Some(info.get("CFBundleShortVersionString")?.as_string()?.to_string())
}

/// A hidden name in the same folder, so that moving it into place cannot be interrupted.
fn sibling(target: &Path, suffix: &str) -> PathBuf {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(format!(".{name}.{suffix}"))
}

fn remove(path: &Path) {
    if path.is_dir() {
        std::fs::remove_dir_all(path).ok();
    } else {
        std::fs::remove_file(path).ok();
    }
}

/// Puts `new` in the place of `target`, and `target` back if that fails.
fn swap(target: &Path, new: &Path) -> io::Result<()> {
    let old = sibling(target, "old");
    remove(&old);
    std::fs::rename(target, &old)?;
    if let Err(e) = std::fs::rename(new, target) {
        std::fs::rename(&old, target).ok();
        return Err(e);
    }
    remove(&old);
    Ok(())
}

fn copy_program(download: &Path, new: &Path, target: &Path) -> io::Result<()> {
    std::fs::copy(download, new)?;
    std::fs::set_permissions(new, std::fs::metadata(target)?.permissions())
}

fn copy_from_disk_image(image: &Path, new: &Path) -> Result<(), String> {
    let mount = std::env::temp_dir().join(format!("ympactor_update_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&mount).map_err(|e| e.to_string())?;
    let result = run(Command::new("/usr/bin/hdiutil")
        .args([
            "attach",
            "-nobrowse",
            "-readonly",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(image))
    .and_then(|()| {
        let result = run(Command::new("/usr/bin/ditto")
            .arg(mount.join("Ympactor.app"))
            .arg(new));
        if let Err(e) = run(Command::new("/usr/bin/hdiutil")
            .args(["detach", "-force"])
            .arg(&mount))
        {
            log::warn!("Failed to eject the update: {e}");
        }
        result
    });
    std::fs::remove_dir(mount).ok();
    result
}

fn run(command: &mut Command) -> Result<(), String> {
    let output = command.output().map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
}

/// Starts the setup program as administrator. Fails when the user refuses that.
#[cfg(windows)]
fn run_setup(setup: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_HIDE};

    let wide = |text: &std::ffi::OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let verb = wide("runas".as_ref());
    let file = wide(setup.as_os_str());
    // /UPDATE makes it wait until this app has quit, and start the new version.
    let parameters = wide("/S /UPDATE".as_ref());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            SW_HIDE,
        )
    };
    // Values up to 32 are errors.
    if result as usize > 32 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn run_setup(_setup: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("self_update_{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn the_version_of_a_bundle_is_read_from_the_disk() {
        let dir = TestDir::new();
        assert_eq!(bundle_version(&dir.0), None);
        std::fs::create_dir(dir.0.join("Contents")).unwrap();
        let info = plist::Dictionary::from_iter([("CFBundleShortVersionString", "9.0.0")]);
        plist::to_file_xml(dir.0.join("Contents/Info.plist"), &info).unwrap();
        assert_eq!(bundle_version(&dir.0).as_deref(), Some("9.0.0"));
    }

    #[test]
    fn only_packaged_copies_can_be_replaced() {
        let detect = |os: &str, exe: &str, image: Option<(&str, &str)>| {
            Installation::detect(
                os,
                Path::new(exe),
                image.map(|(file, mount)| (file.into(), mount.into())),
            )
        };
        assert_eq!(
            detect(
                "macos",
                "/Applications/Ympactor.app/Contents/MacOS/Ympactor",
                None
            ),
            Some(Installation::Bundle("/Applications/Ympactor.app".into()))
        );
        assert_eq!(
            detect("macos", "/src/target/debug/ympactor", None),
            None
        );

        let image = Some(("/home/a/Ympactor.appimage", "/tmp/.mount_a"));
        assert_eq!(
            detect("linux", "/tmp/.mount_a/usr/bin/ympactor", image),
            Some(Installation::AppImage("/home/a/Ympactor.appimage".into()))
        );
        // Started from a terminal that is itself an AppImage.
        assert_eq!(detect("linux", "/usr/bin/ympactor", image), None);
        assert_eq!(detect("linux", "/usr/bin/ympactor", None), None);
    }

    #[test]
    fn windows_copies_need_the_setup_program() {
        let dir = TestDir::new();
        let detect = |name: &str| Installation::detect("windows", &dir.0.join(name), None);
        assert_eq!(detect("ympactor.exe"), None);
        std::fs::write(dir.0.join("Uninstall.exe"), "").unwrap();
        assert_eq!(detect("ympactor.exe"), Some(Installation::Setup));
    }

    #[test]
    fn a_program_is_replaced_and_leaves_nothing_behind() {
        let dir = TestDir::new();
        let target = dir.0.join("My Ympactor.appimage");
        let download = dir.0.join("download");
        std::fs::write(&target, "old").unwrap();
        std::fs::write(&download, "new").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, PermissionsExt::from_mode(0o755)).unwrap();
        }
        let permissions = std::fs::metadata(&target).unwrap().permissions();

        Installation::AppImage(target.clone())
            .replace_with(&download)
            .unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions(),
            permissions
        );
        assert_eq!(dir.names(), ["My Ympactor.appimage", "download"]);
    }

    #[test]
    fn a_failed_update_keeps_the_app() {
        let dir = TestDir::new();
        let target = dir.0.join("Ympactor");
        std::fs::write(&target, "old").unwrap();

        assert!(swap(&target, &dir.0.join("missing")).is_err());
        let missing = dir.0.join("missing");
        for installation in [
            Installation::AppImage(target.clone()),
            Installation::Bundle(target.clone()),
        ] {
            assert!(installation.replace_with(&missing).is_err());
        }
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(dir.names(), ["Ympactor"]);
    }
}
