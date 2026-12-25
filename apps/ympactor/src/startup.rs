use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use auto_launcher::AutoLaunchBuilder;
use rust_i18n::t;

#[cfg(target_os = "linux")]
use auto_launcher::LinuxLaunchMode;
#[cfg(target_os = "macos")]
use auto_launcher::MacOSLaunchMode;
#[cfg(target_os = "windows")]
use auto_launcher::WindowsEnableMode;

pub(crate) const TRAY_ONLY_ARG: &str = "--tray";

pub(crate) fn start_in_tray_from_args() -> bool {
    std::env::args().any(|arg| arg == "--tray")
}

/// The files the system asked the app to open, such as a double-clicked IPA.
pub(crate) fn files_from_args() -> Vec<PathBuf> {
    std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        // The instance that opens it may have another working directory.
        .filter_map(|path| std::path::absolute(path).ok())
        .collect()
}

/// Deletes the packages left in the temporary folder by a run that was stopped or crashed.
/// `plumesign` uses the same names, so recent ones may still be in use.
pub(crate) fn delete_leftover_packages() {
    let day_ago = SystemTime::now() - Duration::from_secs(24 * 60 * 60);
    delete_leftovers(&std::env::temp_dir(), day_ago);
}

fn delete_leftovers(dir: &Path, before: SystemTime) {
    const PREFIXES: [&str; 4] = [
        "plume_stage_",
        "plume_upload_",
        "plume_download_",
        "plume_mac_stage_",
    ];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let is_ours = PREFIXES
            .iter()
            .any(|prefix| name.to_string_lossy().starts_with(prefix));
        let is_old = |metadata: &std::fs::Metadata| {
            metadata.modified().is_ok_and(|modified| modified < before)
        };
        let Some(metadata) = entry.metadata().ok().filter(|m| is_ours && is_old(m)) else {
            continue;
        };
        let deleted = if metadata.is_dir() {
            std::fs::remove_dir_all(entry.path())
        } else {
            std::fs::remove_file(entry.path())
        };
        if let Err(e) = deleted {
            log::warn!("Failed to delete leftover {:?}: {e}", entry.path());
        }
    }
}

/// Older versions registered themselves under this name, which the original app also uses.
const OLD_NAME: &str = "Impactor";

/// Registers the app again under its own name: the old entry starts a program that is gone.
pub(crate) fn move_old_auto_start() {
    let Ok(old) = build_auto_launcher(OLD_NAME) else {
        return;
    };
    if !old.is_enabled().unwrap_or(false) || !starts_this_app(OLD_NAME) {
        return;
    }
    let moved = if is_turned_off_by_user(OLD_NAME) {
        Ok(())
    } else {
        build_auto_launcher(crate::APP_NAME)
            .and_then(|launcher| launcher.enable().map_err(|e| e.to_string()))
    };
    if let Err(e) = moved.and_then(|()| old.disable().map_err(|e| e.to_string())) {
        log::warn!("Failed to rename the launch at login: {e}");
    }
}

#[cfg(not(target_os = "windows"))]
fn starts_this_app(name: &str) -> bool {
    let entry = entry_path(name).and_then(|path| std::fs::read_to_string(path).ok());
    let folder = resolve_app_path()
        .ok()
        .and_then(|app| Some(app.parent()?.to_path_buf()));
    entry
        .zip(folder)
        .is_some_and(|(entry, folder)| entry.contains(&*folder.to_string_lossy()))
}

/// Not checked on Windows, where the two apps could not run side by side.
#[cfg(target_os = "windows")]
fn starts_this_app(_name: &str) -> bool {
    true
}

/// Whether the system will really start the app: the user can also turn it off in the
/// system's own settings, which leaves our entry in place.
pub(crate) fn auto_start_enabled() -> bool {
    build_auto_launcher(crate::APP_NAME)
        .and_then(|launcher| launcher.is_enabled().map_err(|e| e.to_string()))
        .unwrap_or(false)
        && !is_blocked_by_system()
}

pub(crate) fn set_auto_start_enabled(enabled: bool) -> Result<(), String> {
    let launcher = build_auto_launcher(crate::APP_NAME)?;

    if !enabled {
        return launcher.disable().map_err(|e| e.to_string());
    }
    launcher.enable().map_err(|e| e.to_string())?;
    if auto_start_enabled() {
        return Ok(());
    }
    // Only the user can lift the block, so take them to the right place.
    #[cfg(target_os = "macos")]
    let _ = open::that("x-apple.systempreferences:com.apple.LoginItems-Settings.extension");
    Err(t!("auto_start_blocked").to_string())
}

#[cfg(target_os = "macos")]
fn entry_path(name: &str) -> Option<PathBuf> {
    let file = format!("Library/LaunchAgents/{name}.plist");
    Some(PathBuf::from(std::env::var_os("HOME")?).join(file))
}

/// Off in System Settings › Login Items, or left behind by a copy that was moved or deleted.
#[cfg(target_os = "macos")]
fn is_blocked_by_system() -> bool {
    let program = entry_path(crate::APP_NAME).and_then(|path| agent_program(&path));
    !program.is_some_and(|program| program.exists()) || is_turned_off_by_user(crate::APP_NAME)
}

#[cfg(target_os = "macos")]
fn is_turned_off_by_user(name: &str) -> bool {
    entry_path(name).is_some_and(|path| needs_approval(&path))
}

#[cfg(target_os = "macos")]
fn needs_approval(agent: &std::path::Path) -> bool {
    use objc2::{msg_send, rc::Retained, runtime::AnyClass};
    use objc2_foundation::{NSString, NSURL};

    #[link(name = "ServiceManagement", kind = "framework")]
    unsafe extern "C" {}
    /// `SMAppServiceStatusRequiresApproval`
    const REQUIRES_APPROVAL: isize = 2;

    // Missing before macOS 13, which has no such setting.
    let Some(service) = AnyClass::get(c"SMAppService") else {
        return false;
    };
    let url: Retained<NSURL> =
        NSURL::fileURLWithPath(&NSString::from_str(&agent.to_string_lossy()));
    // SAFETY: a class method that takes an NSURL and returns an NSInteger enum.
    let status: isize = unsafe { msg_send![service, statusForLegacyURL: &*url] };
    status == REQUIRES_APPROVAL
}

/// The program a launch agent starts.
#[cfg(target_os = "macos")]
fn agent_program(path: &std::path::Path) -> Option<PathBuf> {
    let agent = plist::Value::from_file(path).ok()?;
    let arguments = agent.as_dictionary()?.get("ProgramArguments")?.as_array()?;
    Some(arguments.first()?.as_string()?.into())
}

#[cfg(target_os = "linux")]
fn entry_path(name: &str) -> Option<PathBuf> {
    let file = format!(".config/autostart/{name}.desktop");
    Some(PathBuf::from(std::env::var_os("HOME")?).join(file))
}

#[cfg(target_os = "linux")]
fn is_blocked_by_system() -> bool {
    is_turned_off_by_user(crate::APP_NAME)
}

/// Desktops turn an autostart entry off by marking it, not by deleting it.
#[cfg(target_os = "linux")]
fn is_turned_off_by_user(name: &str) -> bool {
    entry_path(name)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .is_some_and(|entry| is_turned_off(&entry))
}

#[cfg(any(target_os = "linux", test))]
fn is_turned_off(entry: &str) -> bool {
    entry.lines().any(|line| {
        let line = line.replace(' ', "");
        line == "Hidden=true" || line == "X-GNOME-Autostart-enabled=false"
    })
}

/// The launcher library already reads the switch in Task Manager.
#[cfg(target_os = "windows")]
fn is_blocked_by_system() -> bool {
    false
}

/// `is_enabled` already says so.
#[cfg(target_os = "windows")]
fn is_turned_off_by_user(_name: &str) -> bool {
    false
}

fn build_auto_launcher(name: &str) -> Result<auto_launcher::AutoLaunch, String> {
    let app_path = resolve_app_path().map_err(|e| format!("Failed to resolve app path: {e}"))?;
    let app_path_string = app_path.to_string_lossy().to_string();

    let mut builder = AutoLaunchBuilder::new();
    builder.set_app_name(name);
    builder.set_app_path(&app_path_string);
    builder.set_args(&[TRAY_ONLY_ARG]);

    #[cfg(target_os = "macos")]
    builder.set_macos_launch_mode(MacOSLaunchMode::LaunchAgent);

    #[cfg(target_os = "windows")]
    builder.set_windows_enable_mode(WindowsEnableMode::CurrentUser);

    #[cfg(target_os = "linux")]
    builder.set_linux_launch_mode(LinuxLaunchMode::XdgAutostart);

    builder.build().map_err(|e| e.to_string())
}

fn resolve_app_path() -> Result<PathBuf, std::io::Error> {
    // An AppImage runs from a mount that is gone after a restart.
    let exe = std::env::current_exe()?;
    match (std::env::var_os("APPIMAGE"), std::env::var_os("APPDIR")) {
        // An app started from another AppImage inherits these variables from it.
        (Some(file), Some(mount)) if exe.starts_with(&mount) => Ok(file.into()),
        _ => Ok(exe),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_packages_are_leftovers() {
        let dir = std::env::temp_dir().join(format!("ympactor-leftovers-{}", std::process::id()));
        let (stage, upload) = (dir.join("plume_stage_A"), dir.join("plume_upload_B.ipa"));
        let other = dir.join("other_app");
        std::fs::create_dir_all(stage.join("Payload")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(&upload, "").unwrap();

        let hour = Duration::from_secs(60 * 60);
        delete_leftovers(&dir, SystemTime::now() - hour);
        assert!(stage.exists() && upload.exists());

        delete_leftovers(&dir, SystemTime::now() + hour);
        assert!(!stage.exists() && !upload.exists());
        assert!(other.exists());

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_desktop_entry_can_be_turned_off() {
        let entry = "[Desktop Entry]\nExec=/opt/Ympactor --tray\n";
        assert!(!is_turned_off(entry));
        assert!(is_turned_off(&format!("{entry}Hidden=true")));
        assert!(is_turned_off(&format!(
            "{entry}X-GNOME-Autostart-enabled = false\n"
        )));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_program_of_an_agent_is_its_first_argument() {
        let path = std::env::temp_dir().join(format!("ympactor-agent-{}", std::process::id()));
        std::fs::write(
            &path,
            r#"<?xml version="1.0"?><plist version="1.0"><dict><key>ProgramArguments</key>
            <array><string>/a/b c</string><string>--tray</string></array></dict></plist>"#,
        )
        .unwrap();
        let program = agent_program(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(program, Some(PathBuf::from("/a/b c")));
        assert_eq!(agent_program(&path), None);
    }
}
