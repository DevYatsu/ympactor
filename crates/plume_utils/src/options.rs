use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Settings for the signer process. Saved ones describe how to sign an app again, so they
/// leave out what depends on the package or on a single install.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignerOptions {
    /// Custom app name override.
    pub custom_name: Option<String>,
    /// Custom bundle identifier override.
    pub custom_identifier: Option<String>,
    /// Custom version override.
    pub custom_version: Option<String>,
    pub custom_icon: Option<PathBuf>,
    /// Custom entitlements plist to embed (only used when single_profile is set).
    pub custom_entitlements: Option<PathBuf>,
    /// Feature support options.
    pub features: SignerFeatures,
    /// Embedding options.
    pub embedding: SignerEmbedding,
    /// Mode.
    pub mode: SignerMode,
    /// Installation mode.
    #[serde(skip)]
    pub install_mode: SignerInstallMode,
    /// Tweaks to apply before signing.
    pub tweaks: Option<Vec<PathBuf>>,
    /// App type.
    #[serde(skip, default = "default_app")]
    pub app: SignerApp,
    /// Apply autorefresh
    pub refresh: bool,
}

fn default_app() -> SignerApp {
    SignerApp::Default
}

impl Default for SignerOptions {
    fn default() -> Self {
        SignerOptions {
            custom_name: None,
            custom_identifier: None,
            custom_version: None,
            custom_icon: None,
            custom_entitlements: None,
            features: SignerFeatures::default(),
            embedding: SignerEmbedding::default(),
            mode: SignerMode::default(),
            install_mode: SignerInstallMode::default(),
            tweaks: None,
            app: SignerApp::Default,
            refresh: false,
        }
    }
}

impl SignerOptions {
    /// Without signing, an installed app must stay as it is: a change breaks its signature.
    /// An export gets the changes, to be signed later.
    pub fn keeps_app(&self) -> bool {
        self.mode == SignerMode::None && self.install_mode == SignerInstallMode::Install
    }

    pub fn new_for_app(app: SignerApp) -> Self {
        let mut settings = Self {
            app,
            ..Self::default()
        };

        match app {
            SignerApp::LiveContainer | SignerApp::LiveContainerAndSideStore => {
                settings.embedding.single_profile = true;
            }
            _ => {}
        }

        settings
    }

    /// Takes over saved options, except the files that are gone, which are returned.
    pub fn restore(&mut self, saved: &SignerOptions) -> Vec<PathBuf> {
        *self = SignerOptions {
            app: self.app,
            install_mode: self.install_mode,
            ..saved.clone()
        };

        let mut missing = Vec::new();
        for file in [&mut self.custom_icon, &mut self.custom_entitlements] {
            missing.extend(file.take_if(|path| !path.exists()));
        }
        if let Some(tweaks) = &mut self.tweaks {
            missing.extend(tweaks.extract_if(.., |path| !path.exists()));
        }
        missing
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignerFeatures {
    pub support_minimum_os_version: bool,
    pub support_file_sharing: bool,
    pub support_ipad_fullscreen: bool,
    pub support_game_mode: bool,
    pub support_pro_motion: bool,
    pub support_liquid_glass: bool,
    pub support_ellekit: bool,
    pub remove_url_schemes: bool,
    /// Removes the app's extensions (widgets, share sheets, keyboards).
    pub remove_extensions: bool,
}

/// Embedding options.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignerEmbedding {
    pub single_profile: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub enum SignerInstallMode {
    #[default]
    Install,
    Export,
}


impl std::fmt::Display for SignerInstallMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignerInstallMode::Install => write!(f, "Install"),
            SignerInstallMode::Export => write!(f, "Export"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum SignerMode {
    #[default]
    Pem,
    Adhoc,
    /// The certificate the user imported.
    Certificate,
    None,
}


impl std::fmt::Display for SignerMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignerMode::Pem => write!(f, "Apple ID"),
            SignerMode::Adhoc => write!(f, "Adhoc"),
            SignerMode::Certificate => write!(f, "Certificate"),
            SignerMode::None => write!(f, "No Modify"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignerAppReal {
    pub app: SignerApp,
    pub bundle_id: Option<String>,
}

impl SignerAppReal {
    pub fn from_bundle_identifier(identifier: Option<&str>) -> Self {
        let app = SignerApp::from_bundle_identifier(identifier);
        Self {
            app,
            bundle_id: identifier.map(|s| s.to_string()),
        }
    }

    pub fn from_bundle_identifier_and_name(identifier: Option<&str>, name: Option<&str>) -> Self {
        let app = SignerApp::from_bundle_identifier_or_name(identifier, name);
        Self {
            app,
            bundle_id: identifier.map(|s| s.to_string()),
        }
    }
}

/// Supported app types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignerApp {
    Default,
    Antrag,
    Feather,
    Protokolle,
    AltStore,
    SideStore,
    LiveContainer,
    LiveContainerAndSideStore,
    StikDebug,
    SparseBox,
    EnsWilde,
    ByeTunes,
    StikStore,
    Reynard,
    Ksign,
    AutoCapture,
}

impl std::fmt::Display for SignerApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use SignerApp::*;
        let name = match self {
            Default => "Default",
            Antrag => "Antrag",
            Feather => "Feather",
            Protokolle => "Protokolle",
            AltStore => "AltStore",
            SideStore => "SideStore",
            LiveContainer | LiveContainerAndSideStore => "LiveContainer",
            StikDebug => "StikDebug",
            SparseBox => "SparseBox",
            EnsWilde => "EnsWilde",
            ByeTunes => "ByeTunes",
            StikStore => "StikStore",
            Reynard => "Reynard",
            Ksign => "Ksign",
            AutoCapture => "Dev Auto Capture",
        };
        write!(f, "{}", name)
    }
}

impl SignerApp {
    pub fn from_bundle_identifier(identifier: Option<impl AsRef<str>>) -> Self {
        let id = match identifier {
            Some(id) => id.as_ref().to_owned(),
            None => return SignerApp::Default,
        };

        const KNOWN_APPS: &[(&str, SignerApp)] = &[
            ("com.kdt.livecontainer", SignerApp::LiveContainer),
            ("thewonderofyou.syslog", SignerApp::Protokolle),
            ("thewonderofyou.antrag2", SignerApp::Antrag),
            ("thewonderofyou.Feather", SignerApp::Feather),
            ("com.SideStore.SideStore", SignerApp::SideStore),
            ("com.rileytestut.AltStore", SignerApp::AltStore),
            ("com.stik.sj", SignerApp::StikDebug),
            ("com.kdt.SparseBox", SignerApp::SparseBox),
            ("com.yangjiii.EnsWilde", SignerApp::EnsWilde),
            ("com.EduAlexxis.MusicManager", SignerApp::ByeTunes),
            ("me.stik.store", SignerApp::StikStore),
            ("app.stik.store", SignerApp::StikStore),
            ("com.minh-ton.Reynard", SignerApp::Reynard),
            ("nya.asami.ksign", SignerApp::Ksign),
            ("com.halfeatentoast.devcapture", SignerApp::AutoCapture),
        ];

        for &(known_id, app) in KNOWN_APPS {
            if id.contains(known_id) {
                return app;
            }
        }

        SignerApp::Default
    }

    pub fn from_bundle_identifier_or_name(
        identifier: Option<impl AsRef<str>>,
        name: Option<impl AsRef<str>>,
    ) -> Self {
        let app = Self::from_bundle_identifier(identifier);
        if app != SignerApp::Default {
            return app;
        }

        let name = match name {
            Some(name) => name.as_ref().to_owned(),
            None => return SignerApp::Default,
        };

        let normalized = name
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>();

        const KNOWN_APP_NAMES: &[(&str, SignerApp)] = &[
            ("livecontainer", SignerApp::LiveContainer),
            ("sidestore", SignerApp::SideStore),
            ("altstore", SignerApp::AltStore),
            ("feather", SignerApp::Feather),
            ("antrag", SignerApp::Antrag),
            ("protokolle", SignerApp::Protokolle),
            ("stikdebug", SignerApp::StikDebug),
            ("sparsebox", SignerApp::SparseBox),
            ("enswilde", SignerApp::EnsWilde),
            ("byetunes", SignerApp::ByeTunes),
            ("stikstore", SignerApp::StikStore),
            ("reynard", SignerApp::Reynard),
            ("ksign", SignerApp::Ksign),
            ("devautocapture", SignerApp::AutoCapture),
        ];

        for &(needle, app) in KNOWN_APP_NAMES {
            if normalized.contains(needle) {
                return app;
            }
        }

        SignerApp::Default
    }

    pub fn supports_pairing_file(&self) -> bool {
        use SignerApp::*;
        !matches!(self, Default | LiveContainer | AltStore)
    }

    pub fn supports_pairing_file_alt(&self) -> bool {
        use SignerApp::*;
        !matches!(self, Default | AltStore)
    }

    pub fn pairing_file_path(&self) -> Option<&'static str> {
        use SignerApp::*;
        match self {
            Antrag | Feather | Protokolle | StikDebug | SparseBox | EnsWilde | StikStore
            | Reynard | Ksign => Some("/Documents/pairingFile.plist"),
            SideStore => Some("/Documents/ALTPairingFile.mobiledevicepairing"),
            LiveContainerAndSideStore | LiveContainer => {
                Some("/Documents/SideStore/Documents/ALTPairingFile.mobiledevicepairing")
            }
            ByeTunes => Some("/Documents/pairing file/pairingFile.plist"),
            AutoCapture => Some("/Documents/rpPairingFile.plist"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_options_come_back_without_the_files_that_are_gone() {
        let kept = std::env::temp_dir();
        let gone = kept.join("plume_missing_tweak.dylib");
        let mut saved = SignerOptions {
            custom_name: Some("Name".into()),
            custom_icon: Some(gone.clone()),
            tweaks: Some(vec![kept.clone(), gone.clone()]),
            app: SignerApp::Feather,
            install_mode: SignerInstallMode::Export,
            ..Default::default()
        };
        saved.features.remove_extensions = true;
        let json = serde_json::to_string(&saved).unwrap();

        let mut options = SignerOptions::new_for_app(SignerApp::SideStore);
        let missing = options.restore(&serde_json::from_str(&json).unwrap());

        assert_eq!(missing, [gone.clone(), gone]);
        assert_eq!(options.tweaks, Some(vec![kept]));
        assert_eq!(options.custom_icon, None);
        assert_eq!(options.custom_name.as_deref(), Some("Name"));
        assert!(options.features.remove_extensions);
        // These belong to the package and the install, not to the saved options.
        assert_eq!(options.app, SignerApp::SideStore);
        assert_eq!(options.install_mode, SignerInstallMode::Install);
    }

    #[test]
    fn known_app_names_match_after_normalization() {
        for (name, app) in [
            ("Dev Auto Capture", SignerApp::AutoCapture),
            ("Live Container", SignerApp::LiveContainer),
            ("Something Else", SignerApp::Default),
        ] {
            assert_eq!(
                SignerApp::from_bundle_identifier_or_name(None::<&str>, Some(name)),
                app
            );
        }
    }
}
