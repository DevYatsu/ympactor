use super::{Bundle, PlistInfoTrait};
use crate::{Error, SignerApp, SignerOptions, cgbi};
use plist::Dictionary;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    env, fs,
    io::{Read, Seek, Write},
};
use uuid::Uuid;
use zip::ZipArchive;
use zip::write::FileOptions;

#[derive(Debug, Clone)]
pub struct Package {
    package_file: PathBuf,
    stage_dir: PathBuf,
    stage_payload_dir: PathBuf,
    info_plist_dictionary: Dictionary,
    archive_entries: Vec<String>,
    pub app_icon_data: Option<Vec<u8>>,
}

impl Package {
    pub fn new(package_file: PathBuf) -> Result<Self, Error> {
        let stage_dir = env::temp_dir().join(format!(
            "plume_stage_{:08}",
            Uuid::new_v4().to_string().to_uppercase()
        ));

        let package = Self::load_into_stage(&package_file, &stage_dir);
        if package.is_err() {
            fs::remove_dir_all(&stage_dir).ok();
        }
        package
    }

    fn load_into_stage(package_file: &PathBuf, stage_dir: &PathBuf) -> Result<Self, Error> {
        let out_package_file = stage_dir.join("stage.ipa");

        fs::create_dir_all(stage_dir)?;
        fs::copy(package_file, &out_package_file)?;

        let file = fs::File::open(&out_package_file)?;
        let mut archive = ZipArchive::new(file)?;
        let archive_entries = archive
            .file_names()
            .map(str::to_string)
            .collect::<Vec<_>>();

        let info_plist_dictionary =
            Self::get_info_plist_from_archive(&mut archive, &archive_entries)?;

        let app_icon_data = Self::extract_icon_from_archive(
            &mut archive,
            &archive_entries,
            &info_plist_dictionary,
        );

        Ok(Self {
            package_file: out_package_file,
            stage_dir: stage_dir.clone(),
            stage_payload_dir: stage_dir.join("Payload"),
            info_plist_dictionary,
            archive_entries,
            app_icon_data,
        })
    }

    pub fn package_file(&self) -> &PathBuf {
        &self.package_file
    }

    fn get_info_plist_from_archive(
        archive: &mut ZipArchive<fs::File>,
        archive_entries: &[String],
    ) -> Result<Dictionary, Error> {
        let info_plist_path = archive_entries
            .iter()
            .find(|entry| {
                entry.starts_with("Payload/")
                    && entry.ends_with("/Info.plist")
                    && entry.matches('/').count() == 2
            })
            .ok_or(Error::PackageInfoPlistMissing)?;

        let mut plist_file = archive.by_name(info_plist_path)?;
        let mut plist_data = Vec::new();
        plist_file.read_to_end(&mut plist_data)?;

        Ok(plist::from_bytes(&plist_data)?)
    }

    fn extract_icon_from_archive(
        archive: &mut ZipArchive<fs::File>,
        archive_entries: &[String],
        plist: &Dictionary,
    ) -> Option<Vec<u8>> {
        let icon_names = icon_names_from_plist(plist);

        if icon_names.is_empty() {
            return None;
        }

        let app_prefix = archive_entries
            .iter()
            .find(|e| {
                e.starts_with("Payload/")
                    && e.ends_with("/Info.plist")
                    && e.matches('/').count() == 2
            })?
            .trim_end_matches("/Info.plist");

        let suffixes = ["@3x.png", "@2x.png", "@1x.png", ".png"];

        for name in &icon_names {
            for suffix in &suffixes {
                let candidate = format!("{app_prefix}/{name}{suffix}");
                if let Ok(mut entry) = archive.by_name(&candidate) {
                    let mut data = Vec::new();
                    if entry.read_to_end(&mut data).is_ok() && !data.is_empty() {
                        return Some(cgbi::normalize(data));
                    }
                }
            }
        }

        None
    }

    pub fn get_package_bundle(&self) -> Result<Bundle, Error> {
        let file = fs::File::open(&self.package_file)?;
        let mut archive = ZipArchive::new(file)?;
        // A retry or another device must not start from an already modified app.
        if self.stage_payload_dir.exists() {
            fs::remove_dir_all(&self.stage_payload_dir)?;
        }
        archive.extract(&self.stage_dir)?;

        let app_dir = fs::read_dir(&self.stage_payload_dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.is_dir() && p.extension().and_then(|e| e.to_str()) == Some("app"))
            .ok_or_else(|| Error::PackageInfoPlistMissing)?;

        Bundle::new(app_dir)
    }

    pub fn get_archive_based_on_path(&self, path: &PathBuf) -> Result<PathBuf, Error> {
        if path.is_dir() {
            self.clone().archive_package_bundle()
        } else {
            Ok(self.package_file.clone())
        }
    }

    fn archive_package_bundle(self) -> Result<PathBuf, Error> {
        let zip_file_path = self.stage_dir.join("resigned.ipa");
        let file = fs::File::create(&zip_file_path)?;
        let read = AtomicU64::new(0);
        zip_dir(&self.stage_payload_dir, "Payload", file, None, &read)?;
        Ok(zip_file_path)
    }

    /// The folder of this package alone, which also gets its signed app.
    pub fn stage_dir(&self) -> &Path {
        &self.stage_dir
    }

    pub fn remove_package_stage(self) {
        fs::remove_dir_all(&self.stage_dir).ok();
    }
}

/// Archives a directory under the name it gets in the archive. `None` is the default level.
/// Adds the size of each file to `read` once it is archived.
pub(crate) fn zip_dir<W: Write + Seek>(
    dir: &Path,
    name: &str,
    archive: W,
    compression_level: Option<i64>,
    read: &AtomicU64,
) -> Result<W, Error> {
    let mut zip = zip::ZipWriter::new(archive);
    let options = FileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(compression_level);
    add_dir_to_zip(&mut zip, dir, name, &options, read)?;
    Ok(zip.finish()?)
}

/// The size of all the files that `zip_dir` archives.
pub(crate) fn dir_size(dir: &Path) -> std::io::Result<u64> {
    let mut size = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            size += dir_size(&entry.path())?;
        } else if metadata.is_file() {
            size += metadata.len();
        }
    }
    Ok(size)
}

fn add_dir_to_zip<W: Write + Seek>(
    zip: &mut zip::ZipWriter<W>,
    dir: &Path,
    dir_name: &str,
    options: &FileOptions<'_, zip::write::ExtendedFileOptions>,
    read: &AtomicU64,
) -> Result<(), Error> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    // The largest file last: an upload sends what is already archived while it compresses.
    entries.sort_by_cached_key(|entry| {
        let metadata = entry.metadata().ok().filter(|m| m.is_file());
        metadata.map_or(0, |m| m.len())
    });
    for entry in entries {
        let entry_path = entry.path();
        let name = format!("{dir_name}/{}", entry.file_name().to_string_lossy());

        let metadata = fs::symlink_metadata(&entry_path)?;
        // Keep the executable bits: an exported IPA without them does not launch
        // when installed by tools that trust the archive's modes.
        #[cfg(unix)]
        let options = {
            use std::os::unix::fs::PermissionsExt;
            &options
                .clone()
                .unix_permissions(metadata.permissions().mode() & 0o777)
        };

        if metadata.is_symlink() {
            let target = fs::read_link(&entry_path)?;
            zip.add_symlink(&name, target.to_string_lossy(), options.clone())?;
        } else if entry_path.is_file() {
            zip.start_file(&name, options.clone())?;
            let mut f = fs::File::open(&entry_path)?;
            let len = std::io::copy(&mut f, zip)?;
            read.fetch_add(len, Ordering::Relaxed);
        } else if entry_path.is_dir() {
            zip.add_directory(&name, options.clone())?;
            add_dir_to_zip(zip, &entry_path, &name, options, read)?;
        }
    }
    Ok(())
}

/// Whether temporary package files are deleted once they are no longer needed. They are,
/// unless `PLUME_DELETE_AFTER_FINISHED` is set to 0, false, no or off.
pub fn delete_after_finished() -> bool {
    is_enabled(env::var("PLUME_DELETE_AFTER_FINISHED").ok().as_deref())
}

fn is_enabled(value: Option<&str>) -> bool {
    !value.is_some_and(|value| {
        ["0", "false", "no", "off"]
            .iter()
            .any(|off| value.trim().eq_ignore_ascii_case(off))
    })
}

// TODO: make bundle and package share a common trait for plist info access
macro_rules! get_plist_dict_value {
    ($self:ident, $key:expr) => {{
        $self
            .info_plist_dictionary
            .get($key)
            .and_then(|v| v.as_string())
            .map(|s| s.to_string())
    }};
}

impl PlistInfoTrait for Package {
    fn get_name(&self) -> Option<String> {
        get_plist_dict_value!(self, "CFBundleDisplayName")
            .or_else(|| get_plist_dict_value!(self, "CFBundleName"))
            .or_else(|| self.get_executable())
    }

    fn get_executable(&self) -> Option<String> {
        get_plist_dict_value!(self, "CFBundleExecutable")
    }

    fn get_bundle_identifier(&self) -> Option<String> {
        get_plist_dict_value!(self, "CFBundleIdentifier")
    }

    fn get_bundle_name(&self) -> Option<String> {
        get_plist_dict_value!(self, "CFBundleName")
    }

    fn get_version(&self) -> Option<String> {
        get_plist_dict_value!(self, "CFBundleShortVersionString")
    }

    fn get_build_version(&self) -> Option<String> {
        get_plist_dict_value!(self, "CFBundleVersion")
    }
}

impl Package {
    pub fn load_into_signer_options<'settings, 'slf: 'settings>(
        &'slf self,
        settings: &'settings mut SignerOptions,
    ) {
        let app = if self
            .archive_entries
            .iter()
            .any(|entry| entry.contains("SideStoreApp.framework"))
        {
            SignerApp::LiveContainerAndSideStore
        } else {
            SignerApp::from_bundle_identifier(self.get_bundle_identifier().as_deref())
        };

        let new_settings = SignerOptions::new_for_app(app);
        *settings = new_settings;
    }
}

/// Collects all candidate icon base names from an Info.plist dictionary, in
/// order of preference: CFBundleIcons (iPhone) takes priority, fall back to
/// CFBundleIcons~ipad, then top-level CFBundleIconFiles.
fn icon_names_from_plist(plist: &Dictionary) -> Vec<String> {
    let mut icon_names: Vec<String> = Vec::new();

    let primary_from = |d: &Dictionary| -> Vec<String> {
        d.get("CFBundlePrimaryIcon")
            .and_then(|v| v.as_dictionary())
            .and_then(|d| d.get("CFBundleIconFiles"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_string())
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };

    if let Some(d) = plist.get("CFBundleIcons").and_then(|v| v.as_dictionary()) {
        icon_names.extend(primary_from(d));
    }
    if let Some(d) = plist
        .get("CFBundleIcons~ipad")
        .and_then(|v| v.as_dictionary())
    {
        for n in primary_from(d) {
            if !icon_names.contains(&n) {
                icon_names.push(n);
            }
        }
    }
    if let Some(arr) = plist.get("CFBundleIconFiles").and_then(|v| v.as_array()) {
        for n in arr
            .iter()
            .filter_map(|v| v.as_string())
            .map(|s| s.to_string())
        {
            if !icon_names.contains(&n) {
                icon_names.push(n);
            }
        }
    }

    icon_names
}

/// Reads the app icon PNG from an extracted .app bundle directory.
///
/// Icon file names come from the bundle's Info.plist (see
/// [`icon_names_from_plist`]); the largest PNG in the bundle whose file name
/// starts with one of those names wins. CgBI-optimized PNGs are normalized so
/// standard decoders can read them. Returns `None` when no icon can be found.
pub fn bundle_icon_png(bundle_dir: &std::path::Path) -> Option<Vec<u8>> {
    let plist = plist::Value::from_file(bundle_dir.join("Info.plist")).ok()?;
    let icon_names = icon_names_from_plist(plist.as_dictionary()?);
    if icon_names.is_empty() {
        return None;
    }

    let mut best: Option<(u64, PathBuf)> = None;
    for entry in fs::read_dir(bundle_dir).ok()? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !file_name.to_lowercase().ends_with(".png") {
            continue;
        }
        if !icon_names.iter().any(|name| file_name.starts_with(name)) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(best_len, _)| metadata.len() > *best_len)
        {
            best = Some((metadata.len(), path));
        }
    }

    let (_, path) = best?;
    let data = fs::read(path).ok()?;
    if data.is_empty() {
        return None;
    }
    Some(crate::cgbi::normalize(data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_file(name: &str) -> PathBuf {
        env::temp_dir().join(format!("plume_test_{}_{name}", Uuid::new_v4()))
    }

    fn write_ipa(path: &PathBuf) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("Payload/Test.app/Info.plist", options)
            .unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
            <key>CFBundleName</key><string>Test</string>
            <key>CFBundleExecutable</key><string>Test</string></dict></plist>"#,
        )
        .unwrap();
        zip.start_file("Payload/Test.app/Test", options.unix_permissions(0o755))
            .unwrap();
        zip.write_all(b"binary").unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn repackaged_ipa_keeps_modes_and_symlinks() {
        let ipa = temp_file("app.ipa");
        write_ipa(&ipa);
        let package = Package::new(ipa.clone()).unwrap();
        assert_eq!(package.get_name().as_deref(), Some("Test"));

        let bundle = package.get_package_bundle().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("Test", bundle.bundle_dir().join("Link")).unwrap();

        let output = package
            .get_archive_based_on_path(bundle.bundle_dir())
            .unwrap();
        let mut archive = ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
        let binary = archive.by_name("Payload/Test.app/Test").unwrap();
        #[cfg(unix)]
        assert_eq!(binary.unix_mode().unwrap() & 0o777, 0o755);
        drop(binary);
        #[cfg(unix)]
        assert!(
            archive
                .by_name("Payload/Test.app/Link")
                .unwrap()
                .is_symlink()
        );

        let bundle = package.get_package_bundle().unwrap();
        assert!(fs::symlink_metadata(bundle.bundle_dir().join("Link")).is_err());

        package.remove_package_stage();
        fs::remove_file(ipa).unwrap();
    }

    #[test]
    fn temporary_files_are_kept_only_when_deletion_is_turned_off() {
        for (value, expected) in [
            (None, true),
            (Some("1"), true),
            (Some("true"), true),
            (Some("0"), false),
            (Some("False"), false),
        ] {
            assert_eq!(is_enabled(value), expected, "{value:?}");
        }
    }

    #[test]
    fn invalid_package_leaves_no_stage() {
        let file = temp_file("bad.ipa");
        fs::write(&file, "not a zip").unwrap();
        let stage = temp_file("stage");

        assert!(Package::load_into_stage(&file, &stage).is_err());
        assert!(Package::new(file.clone()).is_err());

        fs::remove_dir_all(stage).unwrap();
        fs::remove_file(file).unwrap();
    }
}
