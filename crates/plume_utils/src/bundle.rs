use super::PlistInfoTrait;
use crate::Error;
use goblin::mach::{
    fat::FAT_MAGIC,
    header::{MH_MAGIC, MH_MAGIC_64},
};
use plist::Value;
use std::{fs, path::PathBuf};

#[derive(Debug, Clone)]
pub struct Bundle {
    bundle_dir: PathBuf,
    bundle_type: BundleType,
    info_plist_path: PathBuf,
}

impl Bundle {
    pub fn new<P: Into<PathBuf>>(bundle_path: P) -> Result<Self, Error> {
        let path = bundle_path.into();
        let info_plist_path = path.join("Info.plist");

        if !info_plist_path.exists() {
            return Err(Error::BundleInfoPlistMissing);
        }

        let bundle_type = path
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(BundleType::from_extension)
            .unwrap_or(BundleType::Unknown);

        Ok(Self {
            bundle_dir: path,
            bundle_type,
            info_plist_path,
        })
    }

    pub fn bundle_dir(&self) -> &PathBuf {
        &self.bundle_dir
    }

    pub fn bundle_type(&self) -> &BundleType {
        &self.bundle_type
    }

    pub fn collect_nested_bundles(&self) -> Result<Vec<Bundle>, Error> {
        collect_embeded_bundles_from_dir(&self.bundle_dir)
    }

    pub fn collect_bundles_sorted(&self) -> Result<Vec<Bundle>, Error> {
        let mut bundles = self.collect_nested_bundles()?;
        bundles.push(self.clone());
        bundles.sort_by_key(|b| b.bundle_dir().components().count());
        bundles.reverse();

        Ok(bundles)
    }
}

impl Bundle {
    pub fn set_info_plist_key<V: Into<Value>>(&self, key: &str, value: V) -> Result<(), Error> {
        let mut plist = Value::from_file(&self.info_plist_path)?;
        if let Some(dict) = plist.as_dictionary_mut() {
            dict.insert(key.to_string(), value.into());
        }
        plist.to_file_xml(&self.info_plist_path)?;

        Ok(())
    }

    pub fn remove_info_plist_key(&self, key: &str) -> Result<(), Error> {
        let mut plist = Value::from_file(&self.info_plist_path)?;
        if let Some(dict) = plist.as_dictionary_mut()
            && dict.remove(key).is_some()
        {
            plist.to_file_xml(&self.info_plist_path)?;
        }

        Ok(())
    }

    /// Removes the app's own extensions. Those of an embedded watch app stay: it needs them.
    pub fn remove_extensions(&self) -> Result<(), Error> {
        for dir in ["PlugIns", "Extensions"] {
            let Ok(entries) = fs::read_dir(self.bundle_dir.join(dir)) else {
                continue;
            };
            for entry in entries {
                let path = entry?.path();
                if path.extension().is_some_and(|ext| ext == "appex") {
                    fs::remove_dir_all(path)?;
                }
            }
        }

        Ok(())
    }

    /// Drops the translated app names, which iOS prefers over the ones in Info.plist.
    fn remove_localized_names(&self) -> Result<(), Error> {
        for entry in fs::read_dir(&self.bundle_dir)? {
            let path = entry?.path();
            let strings = if path.extension().is_some_and(|ext| ext == "lproj") {
                path.join("InfoPlist.strings")
            } else if path.file_name().is_some_and(|n| n == "InfoPlist.loctable") {
                path
            } else {
                continue;
            };
            if strings.is_file() {
                remove_names_from_strings(&strings)?;
            }
        }

        Ok(())
    }

    pub fn set_name(&self, new_name: &str) -> Result<(), Error> {
        self.remove_localized_names()?;
        self.set_info_plist_key("CFBundleDisplayName", new_name)?;
        self.set_info_plist_key("CFBundleName", new_name)
    }

    pub fn set_version(&self, new_version: &str) -> Result<(), Error> {
        self.set_info_plist_key("CFBundleShortVersionString", new_version)?;
        self.set_info_plist_key("CFBundleVersion", new_version)
    }

    pub fn set_bundle_identifier(&self, new_identifier: &str) -> Result<(), Error> {
        self.set_info_plist_key("CFBundleIdentifier", new_identifier)
    }

    pub fn set_matching_identifier(
        &self,
        old_identifier: &str,
        new_identifier: &str,
    ) -> Result<(), Error> {
        let mut did_change = false;
        let mut plist = Value::from_file(&self.info_plist_path)?;

        // CFBundleIdentifier
        if let Some(dict) = plist.as_dictionary_mut() {
            if let Some(Value::String(old_value)) = dict.get("CFBundleIdentifier") {
                let new_value = old_value.replace(old_identifier, new_identifier);
                if old_value != &new_value {
                    dict.insert("CFBundleIdentifier".to_string(), Value::String(new_value));
                    did_change = true;
                }
            }

            // WKCompanionAppBundleIdentifier
            if let Some(Value::String(old_value)) = dict.get("WKCompanionAppBundleIdentifier") {
                let new_value = old_value.replace(old_identifier, new_identifier);
                if old_value != &new_value {
                    dict.insert(
                        "WKCompanionAppBundleIdentifier".to_string(),
                        Value::String(new_value),
                    );
                    did_change = true;
                }
            }

            // NSExtension → NSExtensionAttributes → WKAppBundleIdentifier
            if let Some(Value::Dictionary(extension_dict)) = dict.get_mut("NSExtension")
                && let Some(Value::Dictionary(attributes)) =
                    extension_dict.get_mut("NSExtensionAttributes")
                    && let Some(Value::String(old_value)) = attributes.get("WKAppBundleIdentifier")
                    {
                        let new_value = old_value.replace(old_identifier, new_identifier);
                        if old_value != &new_value {
                            attributes.insert(
                                "WKAppBundleIdentifier".to_string(),
                                Value::String(new_value),
                            );
                            did_change = true;
                        }
                    }
        }

        if did_change {
            plist.to_file_xml(&self.info_plist_path)?;
        }

        Ok(())
    }
}

macro_rules! get_plist_string {
    ($self:ident, $key:expr) => {{
        let plist = Value::from_file(&$self.info_plist_path).ok()?;
        plist
            .as_dictionary()
            .and_then(|dict| dict.get($key))
            .and_then(|v| v.as_string())
            .map(|s| s.to_string())
    }};
}

impl PlistInfoTrait for Bundle {
    fn get_name(&self) -> Option<String> {
        get_plist_string!(self, "CFBundleDisplayName")
            .or_else(|| get_plist_string!(self, "CFBundleName"))
            .or_else(|| self.get_executable())
    }

    fn get_executable(&self) -> Option<String> {
        get_plist_string!(self, "CFBundleExecutable")
    }

    fn get_bundle_identifier(&self) -> Option<String> {
        get_plist_string!(self, "CFBundleIdentifier")
    }

    fn get_bundle_name(&self) -> Option<String> {
        get_plist_string!(self, "CFBundleName")
    }

    fn get_version(&self) -> Option<String> {
        get_plist_string!(self, "CFBundleShortVersionString")
    }

    fn get_build_version(&self) -> Option<String> {
        get_plist_string!(self, "CFBundleVersion")
    }
}

const NAME_KEYS: [&str; 2] = ["CFBundleDisplayName", "CFBundleName"];

fn remove_names_from_strings(path: &std::path::Path) -> Result<(), Error> {
    let data = fs::read(path)?;

    // Xcode compiles these files to plists; a .loctable holds one dictionary per language.
    if let Ok(mut plist) = plist::from_bytes::<Value>(&data)
        && let Some(dict) = plist.as_dictionary_mut()
    {
        for key in NAME_KEYS {
            dict.remove(key);
            for (_, language) in dict.iter_mut() {
                if let Some(language) = language.as_dictionary_mut() {
                    language.remove(key);
                }
            }
        }
        plist.to_file_binary(path)?;
        return Ok(());
    }

    let text = match data.as_slice() {
        [0xff, 0xfe, rest @ ..] => decode_utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => decode_utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(&data).into_owned(),
    };
    fs::write(path, remove_name_entries(&text))?;

    Ok(())
}

fn decode_utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().copied().map(read).collect();
    String::from_utf16_lossy(&units)
}

/// Removes the `CFBundleName = "...";` lines of an uncompiled strings file.
fn remove_name_entries(text: &str) -> String {
    text.lines()
        .filter(|line| {
            let key = line.split('=').next().unwrap_or_default();
            !NAME_KEYS.contains(&key.trim().trim_matches('"'))
        })
        .flat_map(|line| [line, "\n"])
        .collect()
}

fn collect_embeded_bundles_from_dir(dir: &PathBuf) -> Result<Vec<Bundle>, Error> {
    let mut bundles = Vec::new();

    fn is_bundle_dir(name: &str) -> bool {
        if let Some((_, ext)) = name.rsplit_once('.') {
            BundleType::from_extension(ext).is_some()
        } else {
            false
        }
    }

    fn is_library_file(name: &str) -> bool {
        name.ends_with(".dylib") || name.ends_with(".so")
    }

    for entry in fs::read_dir(dir)? {
        let entry = entry.map_err(Error::Io)?;
        let path = entry.path();

        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            // Handle library files as bundles (even though they don't have Info.plist)
            if path.is_file()
                && is_library_file(name)
                && !path.is_symlink()
                && is_macho_dylib(&path)
            {
                // Create a pseudo-bundle for dylib files
                bundles.push(Bundle {
                    bundle_dir: path,
                    bundle_type: BundleType::Dylib,
                    info_plist_path: PathBuf::new(), // Empty for dylibs
                });
                continue;
            }

            if is_bundle_dir(name)
                && let Ok(bundle) = Bundle::new(&path) {
                    bundles.push(bundle.clone());

                    if let Ok(embedded) = bundle.collect_nested_bundles() {
                        bundles.extend(embedded);
                    }
                    continue;
                }
        }

        if path.is_dir()
            && let Ok(mut sub_bundles) = collect_embeded_bundles_from_dir(&path) {
                bundles.append(&mut sub_bundles);
            }
    }

    Ok(bundles)
}

fn is_macho_dylib(path: &std::path::Path) -> bool {
    use std::fs::File;
    use std::io::Read;

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };

    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_err() {
        return false;
    }

    let be = u32::from_be_bytes(magic);
    let le = u32::from_le_bytes(magic);

    matches!(be, MH_MAGIC | MH_MAGIC_64 | FAT_MAGIC)
        || matches!(le, MH_MAGIC | MH_MAGIC_64 | FAT_MAGIC)
}

#[derive(Debug, Clone, PartialEq)]
pub enum BundleType {
    App,
    AppExtension,
    Framework,
    Dylib,
    Unknown,
}

impl BundleType {
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext {
            "app" => Some(BundleType::App),
            "appex" => Some(BundleType::AppExtension),
            "framework" => Some(BundleType::Framework),
            "dylib" => Some(BundleType::Dylib),
            _ => Some(BundleType::Unknown),
        }
    }

    /// Returns true if this bundle type should be signed with entitlements
    pub fn should_have_entitlements(&self) -> bool {
        matches!(self, BundleType::App | BundleType::AppExtension)
    }

    /// Returns true if this bundle type should be code signed
    pub fn should_be_signed(&self) -> bool {
        !matches!(self, BundleType::Unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renaming_an_app_drops_its_localized_names() {
        let app = std::env::temp_dir().join(format!("plume_names_{}.app", uuid::Uuid::new_v4()));
        let dict = |entries: &[(&str, Value)]| {
            Value::Dictionary(
                entries
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            )
        };
        for lang in ["fr", "de", "ja"] {
            fs::create_dir_all(app.join(format!("{lang}.lproj"))).unwrap();
        }
        dict(&[("CFBundleName", "Old".into())])
            .to_file_xml(app.join("Info.plist"))
            .unwrap();
        let names = dict(&[("CFBundleDisplayName", "Vieux".into()), ("Other", "x".into())]);
        names
            .to_file_binary(app.join("fr.lproj/InfoPlist.strings"))
            .unwrap();
        dict(&[("es", names.clone())])
            .to_file_binary(app.join("InfoPlist.loctable"))
            .unwrap();
        let text = "/* c */\nCFBundleName = \"Alt\";\n\"CFBundleDisplayName\" = \"Alt\";\n\"Other\" = \"x\";\n";
        fs::write(app.join("de.lproj/InfoPlist.strings"), text).unwrap();
        let utf16: Vec<u8> = [0xfeff]
            .into_iter()
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(app.join("ja.lproj/InfoPlist.strings"), utf16).unwrap();

        let bundle = Bundle::new(&app).unwrap();
        bundle.set_name("New").unwrap();

        assert_eq!(bundle.get_name().as_deref(), Some("New"));
        let expected = dict(&[("Other", "x".into())]);
        assert_eq!(
            Value::from_file(app.join("fr.lproj/InfoPlist.strings")).unwrap(),
            expected
        );
        assert_eq!(
            Value::from_file(app.join("InfoPlist.loctable")).unwrap(),
            dict(&[("es", expected)])
        );
        for lang in ["de", "ja"] {
            let path = app.join(format!("{lang}.lproj/InfoPlist.strings"));
            assert_eq!(
                fs::read_to_string(path).unwrap(),
                "/* c */\n\"Other\" = \"x\";\n"
            );
        }

        fs::remove_dir_all(app).unwrap();
    }

    #[test]
    fn removing_extensions_keeps_those_of_the_watch_app() {
        let app = std::env::temp_dir().join(format!("plume_appex_{}.app", uuid::Uuid::new_v4()));
        let widget = app.join("PlugIns/Widget.appex");
        let watch = app.join("Watch/Watch.app/PlugIns/Watch.appex");
        for dir in [&widget, &watch] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(app.join("Info.plist"), "").unwrap();

        Bundle::new(&app).unwrap().remove_extensions().unwrap();
        assert!(!widget.exists());
        assert!(watch.exists());

        fs::remove_dir_all(app).unwrap();
    }

    #[test]
    fn collects_extensions_inside_an_embedded_app_deepest_first() {
        let root = std::env::temp_dir().join(format!("plume_bundle_{}", uuid::Uuid::new_v4()));
        let app = root.join("Main.app");
        let watch = app.join("Watch/Watch.app");
        let extension = watch.join("PlugIns/Watch.appex");
        fs::create_dir_all(&extension).unwrap();
        for dir in [&app, &watch, &extension] {
            Value::Dictionary(Default::default())
                .to_file_xml(dir.join("Info.plist"))
                .unwrap();
        }

        let bundles = Bundle::new(&app).unwrap().collect_bundles_sorted().unwrap();
        let dirs: Vec<_> = bundles.iter().map(Bundle::bundle_dir).collect();
        // Signing must go from the inside out.
        assert_eq!(dirs, [&extension, &watch, &app]);

        fs::remove_dir_all(root).unwrap();
    }
}
