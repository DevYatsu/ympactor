use std::fmt;
use std::path::{Component, Path, PathBuf};

use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::installation_proxy::InstallationProxyClient;
use idevice::lockdown::LockdownClient;
use idevice::misagent::MisagentClient;
use idevice::provider::UsbmuxdProvider;
use idevice::remote_pairing::{RemotePairingClient, RpPairingFile};
use idevice::rsd::RsdHandshake;
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdDevice};
use idevice::utils::installation;
use idevice::{IdeviceService, RemoteXpcClient};
use plume_core::{MobileProvision, write_private};

use crate::Error;
use crate::options::SignerAppReal;
use idevice::afc::opcode::AfcFopenMode;
use idevice::house_arrest::HouseArrestClient;
use idevice::usbmuxd::UsbmuxdConnection;
use plist::Value;

pub const CONNECTION_LABEL: &str = "plume_info";
pub const INSTALLATION_LABEL: &str = "plume_install";
pub const HOUSE_ARREST_LABEL: &str = "plume_house_arrest";
const NAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

macro_rules! get_dict_string {
    ($dict:expr, $key:expr) => {
        $dict
            .as_dictionary()
            .and_then(|dict| dict.get($key))
            .and_then(|v| v.as_string())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "".to_string())
    };
}

#[derive(Debug, Clone)]
pub struct Device {
    pub name: String,
    pub udid: String,
    pub device_id: u32,
    pub usbmuxd_device: Option<UsbmuxdDevice>,
    // On x86_64 macs, `is_mac` variable should never be true
    // since its only true if the device is added manually.
    pub is_mac: bool,
}

/// An app the user installed on a device.
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledApp {
    pub bundle_id: String,
    pub name: String,
    pub version: Option<String>,
    /// The app and its data, in bytes.
    pub size: Option<u64>,
    /// Signed for development, so a debugger may attach to it.
    pub debuggable: bool,
}

impl InstalledApp {
    fn from_info(info: &Value) -> Option<Self> {
        let dict = info.as_dictionary()?;
        let string = |key| dict.get(key).and_then(Value::as_string).map(str::to_string);
        let bytes = |key| dict.get(key).and_then(Value::as_unsigned_integer);
        let bundle_id = string("CFBundleIdentifier")?;
        let size = match (bytes("StaticDiskUsage"), bytes("DynamicDiskUsage")) {
            (None, None) => None,
            (app, data) => Some(app.unwrap_or(0) + data.unwrap_or(0)),
        };
        Some(Self {
            name: get_app_name_from_info(info).unwrap_or_else(|| bundle_id.clone()),
            version: string("CFBundleShortVersionString"),
            size,
            debuggable: dict
                .get("Entitlements")
                .and_then(Value::as_dictionary)
                .and_then(|entitlements| entitlements.get("get-task-allow"))
                .and_then(Value::as_boolean)
                .unwrap_or(false),
            bundle_id,
        })
    }
}

impl Device {
    pub async fn new(usbmuxd_device: UsbmuxdDevice) -> Self {
        // A device that sleeps on Wi-Fi may never answer.
        let name = tokio::time::timeout(
            NAME_TIMEOUT,
            Self::get_name_from_usbmuxd_device(&usbmuxd_device),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();

        Device {
            name,
            udid: usbmuxd_device.udid.clone(),
            device_id: usbmuxd_device.device_id,
            usbmuxd_device: Some(usbmuxd_device),
            is_mac: false,
        }
    }

    async fn get_name_from_usbmuxd_device(device: &UsbmuxdDevice) -> Result<String, Error> {
        let mut lockdown =
            LockdownClient::connect(&device.to_provider(UsbmuxdAddr::default(), CONNECTION_LABEL))
                .await?;
        let values = lockdown.get_value(None, None).await?;
        Ok(get_dict_string!(values, "DeviceName"))
    }

    pub async fn installed_apps(&self) -> Result<Vec<SignerAppReal>, Error> {
        let device = match &self.usbmuxd_device {
            Some(dev) => dev,
            None => return Err(Error::Other("Device is not connected via USB".to_string())),
        };

        let provider = device.to_provider(
            UsbmuxdAddr::from_env_var().unwrap_or_default(),
            INSTALLATION_LABEL,
        );

        let mut ic = InstallationProxyClient::connect(&provider).await?;
        let apps = ic.get_apps(Some("User"), None).await?;

        let mut found_apps = Vec::new();

        for (bundle_id, info) in apps {
            let app_name = get_app_name_from_info(&info);
            let signer_app = SignerAppReal::from_bundle_identifier_and_name(
                Some(bundle_id.as_str()),
                app_name.as_deref(),
            );

            if signer_app.app.supports_pairing_file_alt()
                && !found_apps
                    .iter()
                    .any(|a: &SignerAppReal| a.bundle_id == signer_app.bundle_id)
            {
                found_apps.push(signer_app);
            }
        }

        Ok(found_apps)
    }

    /// Every app the user installed, largest first.
    pub async fn list_apps(&self) -> Result<Vec<InstalledApp>, Error> {
        // The device only computes sizes when they are asked for by name.
        let attributes = [
            "CFBundleIdentifier",
            "CFBundleDisplayName",
            "CFBundleName",
            "CFBundleExecutable",
            "CFBundleShortVersionString",
            "StaticDiskUsage",
            "DynamicDiskUsage",
            "Entitlements",
        ];
        let options = plist::Dictionary::from_iter([
            ("ApplicationType", Value::from("User")),
            (
                "ReturnAttributes",
                Value::Array(attributes.map(Value::from).to_vec()),
            ),
        ]);
        let provider = self.provider(INSTALLATION_LABEL)?;
        let mut ic = InstallationProxyClient::connect(&provider).await?;
        let mut apps: Vec<_> = ic
            .browse(Some(options.into()))
            .await?
            .iter()
            .filter_map(InstalledApp::from_info)
            .collect();
        apps.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        Ok(apps)
    }

    /// Removes an app and its data.
    pub async fn uninstall_app(&self, bundle_id: &str) -> Result<(), Error> {
        let provider = self.provider(INSTALLATION_LABEL)?;
        let mut ic = InstallationProxyClient::connect(&provider).await?;
        ic.uninstall(bundle_id, None).await?;
        Ok(())
    }

    pub(crate) fn provider(&self, label: &str) -> Result<UsbmuxdProvider, Error> {
        let device = self
            .usbmuxd_device
            .as_ref()
            .ok_or_else(|| Error::Other("Device is not connected via USB".to_string()))?;
        Ok(device.to_provider(UsbmuxdAddr::from_env_var().unwrap_or_default(), label))
    }

    pub async fn is_app_installed(&self, bundle_id: &str) -> Result<bool, Error> {
        let device = match &self.usbmuxd_device {
            Some(dev) => dev,
            None => return Err(Error::Other("Device is not connected via USB".to_string())),
        };

        let provider = device.to_provider(
            UsbmuxdAddr::from_env_var().unwrap_or_default(),
            INSTALLATION_LABEL,
        );

        let mut ic = InstallationProxyClient::connect(&provider).await?;
        let apps = ic
            .get_apps(Some("User"), Some(vec![bundle_id.to_string()]))
            .await?;

        Ok(apps.contains_key(bundle_id))
    }

    pub async fn install_profile(&self, profile: &MobileProvision) -> Result<(), Error> {
        if self.usbmuxd_device.is_none() {
            return Err(Error::Other("Device is not connected via USB".to_string()));
        }

        let provider = self.usbmuxd_device.clone().unwrap().to_provider(
            UsbmuxdAddr::from_env_var().unwrap_or_default(),
            INSTALLATION_LABEL,
        );

        let mut mc = MisagentClient::connect(&provider).await?;
        mc.install(profile.data.clone()).await?;

        Ok(())
    }

    pub async fn pair(&self) -> Result<(), Error> {
        if self.usbmuxd_device.is_none() {
            return Err(Error::Other("Device is not connected via USB".to_string()));
        }

        let mut usbmuxd = UsbmuxdConnection::default().await?;

        let provider = self.usbmuxd_device.clone().unwrap().to_provider(
            UsbmuxdAddr::from_env_var().unwrap_or_default(),
            INSTALLATION_LABEL,
        );

        let mut lc = LockdownClient::connect(&provider).await?;
        let id = uuid::Uuid::new_v4().to_string().to_uppercase();
        let buid = usbmuxd.get_buid().await?;
        let mut pairing_file = lc.pair(id, buid, None).await?;
        pairing_file.udid = Some(self.udid.clone());
        let pairing_file = pairing_file.serialize()?;

        usbmuxd.save_pair_record(&self.udid, pairing_file).await?;

        Ok(())
    }

    pub async fn install_pairing_record(
        &self,
        identifier: &String,
        path: &str,
    ) -> Result<(), Error> {
        if self.usbmuxd_device.is_none() {
            return Err(Error::Other("Device is not connected via USB".to_string()));
        }

        let mut usbmuxd = UsbmuxdConnection::default().await?;
        let provider = self
            .usbmuxd_device
            .clone()
            .unwrap()
            .to_provider(UsbmuxdAddr::default(), HOUSE_ARREST_LABEL);
        let mut pairing_file = usbmuxd.get_pair_record(&self.udid).await?;

        // saving pairing record requires enabling wifi debugging
        // since operations are done over wifi
        let mut lc = LockdownClient::connect(&provider).await?;
        lc.start_session(&pairing_file).await.ok();
        lc.set_value(
            "EnableWifiDebugging",
            true.into(),
            Some("com.apple.mobile.wireless_lockdown"),
        )
        .await
        .ok();

        pairing_file.udid = Some(self.udid.clone());

        write_app_file(&provider, identifier, path, &pairing_file.serialize()?).await
    }

    pub async fn install_remote_pairing_record(
        &self,
        identifier: &String,
        path: &str,
        path_to_store: PathBuf,
    ) -> Result<(), Error> {
        if self.usbmuxd_device.is_none() {
            return Err(Error::Other("Device is not connected via USB".to_string()));
        }

        let provider = self
            .usbmuxd_device
            .clone()
            .unwrap()
            .to_provider(UsbmuxdAddr::default(), HOUSE_ARREST_LABEL);

        let pairing_file = self.get_rsd_pairing_file(&provider, path_to_store).await?;

        write_app_file(&provider, identifier, path, &pairing_file.to_bytes()).await
    }

    async fn get_rsd_pairing_file(
        &self,
        provider: &UsbmuxdProvider,
        path: PathBuf,
    ) -> Result<RpPairingFile, Error> {
        let pairing_file_path = path.join(format!("plume_{}.plist", self.udid));

        if pairing_file_path.exists() {
            Ok(RpPairingFile::read_from_file(pairing_file_path).await?)
        } else {
            let cdp = CoreDeviceProxy::connect(provider).await?;
            let cdp_port = cdp.tunnel_info().server_rsd_port;
            let cdp_adapter = cdp.create_software_tunnel()?;
            let mut cdp_adapter = cdp_adapter.to_async_handle();

            let cdp_stream = cdp_adapter.connect(cdp_port).await?;
            let cdp_handshake = RsdHandshake::new(cdp_stream).await?;

            let tunnel_service = cdp_handshake
                .services
                .get("com.apple.internal.dt.coredevice.untrusted.tunnelservice")
                .ok_or_else(|| Error::Other("Tunnel service not found".to_string()))?;

            let tunnel_service_stream = cdp_adapter.connect(tunnel_service.port).await?;
            let mut remote_xpc = RemoteXpcClient::new(tunnel_service_stream).await?;
            remote_xpc.do_handshake().await?;
            let _ = remote_xpc.recv_root().await;

            let suffix: String = uuid::Uuid::new_v4()
                .simple()
                .to_string()
                .chars()
                .take(6)
                .collect();

            let hostname = format!("plume-{}", suffix);

            let mut pairing_file = RpPairingFile::generate(&hostname);
            let mut pairing_client =
                RemotePairingClient::new(remote_xpc, &hostname, &mut pairing_file);
            pairing_client
                .connect(async |_| "000000".to_string(), ())
                .await?;

            let tunnel_service_stream = cdp_adapter.connect(tunnel_service.port).await?;
            let mut remote_xpc = RemoteXpcClient::new(tunnel_service_stream).await?;
            remote_xpc.do_handshake().await?;
            let _ = remote_xpc.recv_root().await;
            let mut pairing_client =
                RemotePairingClient::new(remote_xpc, &hostname, &mut pairing_file);
            pairing_client
                .connect(async |_| "000000".to_string(), ())
                .await?;

            let pairing_file_bytes = pairing_file.to_bytes();

            write_private(&pairing_file_path, &pairing_file_bytes)?;

            Ok(pairing_file)
        }
    }

    pub async fn install_app<F, Fut>(
        &self,
        app_path: &PathBuf,
        progress_callback: F,
    ) -> Result<(), Error>
    where
        F: FnMut(i32) -> Fut + Send + Clone + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        if self.usbmuxd_device.is_none() {
            return Err(Error::Other("Device is not connected via USB".to_string()));
        }

        let provider = self.usbmuxd_device.clone().unwrap().to_provider(
            UsbmuxdAddr::from_env_var().unwrap_or_default(),
            INSTALLATION_LABEL,
        );

        let callback = move |(progress, _): (u64, ())| {
            let mut cb = progress_callback.clone();
            async move {
                cb(progress as i32).await;
            }
        };

        let state = ();

        installation::install_package_with_callback(&provider, app_path, None, callback, state)
            .await?;

        Ok(())
    }
}

/// Writes a file into an app's documents, creating its parent directories.
async fn write_app_file(
    provider: &UsbmuxdProvider,
    identifier: &str,
    path: &str,
    contents: &[u8],
) -> Result<(), Error> {
    let hc = HouseArrestClient::connect(provider).await?;
    let mut ac = hc.vend_documents(identifier.to_string()).await?;
    if let Some(parent) = Path::new(path).parent() {
        let mut current = String::new();
        let has_root = parent.has_root();

        for component in parent.components() {
            if let Component::Normal(dir) = component {
                if has_root && current.is_empty() {
                    current.push('/');
                } else if !current.is_empty() && !current.ends_with('/') {
                    current.push('/');
                }

                current.push_str(&dir.to_string_lossy());
                ac.mk_dir(&current).await?;
            }
        }
    }

    let mut f = ac.open(path, AfcFopenMode::Wr).await?;
    f.write_entire(contents).await?;
    f.close().await?;

    Ok(())
}

fn get_app_name_from_info(info: &Value) -> Option<String> {
    let dict = info.as_dictionary()?;
    dict.get("CFBundleDisplayName")
        .and_then(|value| value.as_string())
        .or_else(|| dict.get("CFBundleName").and_then(|value| value.as_string()))
        .or_else(|| {
            dict.get("CFBundleExecutable")
                .and_then(|value| value.as_string())
        })
        .map(|value| value.to_string())
}

/// One label per device, with the end of the UDID added where labels would be identical.
pub fn device_labels(devices: &[&Device]) -> Vec<String> {
    let names: Vec<String> = devices.iter().map(|d| d.to_string()).collect();
    names
        .iter()
        .zip(devices)
        .map(|(name, device)| {
            if names.iter().filter(|other| *other == name).count() == 1 {
                return name.clone();
            }
            let start = device.udid.char_indices().rev().nth(5).map_or(0, |(i, _)| i);
            format!("{name} ({})", &device.udid[start..])
        })
        .collect()
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {}",
            match &self.usbmuxd_device {
                Some(device) => match &device.connection_type {
                    Connection::Usb => "USB",
                    Connection::Network(_) => "WiFi",
                    Connection::Unknown(_) => "Unknown",
                },
                None => "LOCAL",
            },
            self.name
        )
    }
}

/// Finds a connected device by its usbmuxd ID or its UDID.
pub async fn get_device_for_id(device_id: &str) -> Result<Device, Error> {
    let mut usbmuxd = UsbmuxdConnection::default().await?;
    let usbmuxd_device = usbmuxd
        .get_devices()
        .await?
        .into_iter()
        .find(|d| d.device_id.to_string() == device_id || d.udid.eq_ignore_ascii_case(device_id))
        .ok_or_else(|| Error::Other(format!("Device ID {device_id} not found")))?;

    Ok(Device::new(usbmuxd_device).await)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub async fn install_app_mac(app_path: &PathBuf) -> Result<(), Error> {
    use std::env;
    use uuid::Uuid;

    let stage_dir = env::temp_dir().join(format!(
        "plume_mac_stage_{}",
        Uuid::new_v4().to_string().to_uppercase()
    ));
    let result = install_app_mac_from_stage(app_path, &stage_dir).await;
    tokio::fs::remove_dir_all(&stage_dir).await.ok();
    result
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
async fn install_app_mac_from_stage(app_path: &PathBuf, stage_dir: &Path) -> Result<(), Error> {
    use crate::copy_dir_recursively;
    use tokio::fs;

    let app_name = app_path
        .file_name()
        .ok_or(Error::Other("Invalid app path".to_string()))?;

    // iOS Apps on macOS need to be wrapped in a special structure, more specifically
    // ```
    // LiveContainer.app
    // ├── WrappedBundle -> Wrapper/LiveContainer.app
    // └── Wrapper
    //     └── LiveContainer.app
    // ```
    // Then install to /Applications/...

    let outer_app_dir = stage_dir.join(app_name);
    let wrapper_dir = outer_app_dir.join("Wrapper");

    fs::create_dir_all(&wrapper_dir).await?;

    copy_dir_recursively(app_path, &wrapper_dir.join(app_name)).await?;

    let wrapped_bundle_path = outer_app_dir.join("WrappedBundle");
    fs::symlink(
        PathBuf::from("Wrapper").join(app_name),
        &wrapped_bundle_path,
    )
    .await?;

    let applications_dir = PathBuf::from("/Applications/iOS");
    fs::create_dir_all(&applications_dir).await?;

    let applications_dir = applications_dir.join(app_name);

    fs::remove_dir_all(&applications_dir).await.ok();

    fs::rename(&outer_app_dir, &applications_dir)
        .await
        .map_err(|_| Error::BundleFailedToCopy(applications_dir.to_string_lossy().into_owned()))?;

    Ok(())
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
pub async fn install_app_mac(_app_path: &PathBuf) -> Result<(), Error> {
    Err(Error::Other(
        "Installing to this computer requires an Apple silicon Mac".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_app_sizes_add_the_app_and_its_data() {
        let parse = |entries: &[(&str, Value)]| {
            let info = plist::Dictionary::from_iter(entries.iter().cloned());
            InstalledApp::from_info(&info.into())
        };
        let app = parse(&[
            ("CFBundleIdentifier", "com.example.app".into()),
            ("CFBundleName", "Example".into()),
            ("StaticDiskUsage", 1000.into()),
            ("DynamicDiskUsage", 24.into()),
        ])
        .unwrap();
        assert_eq!((app.name.as_str(), app.size), ("Example", Some(1024)));

        let app = parse(&[("CFBundleIdentifier", "a.b".into())]).unwrap();
        assert_eq!((app.name.as_str(), app.size), ("a.b", None));
        assert_eq!(parse(&[]), None);
    }

    #[test]
    fn only_devices_with_the_same_name_get_a_udid_suffix() {
        let device = |name: &str, udid: &str| Device {
            name: name.to_string(),
            udid: udid.to_string(),
            device_id: 0,
            usbmuxd_device: None,
            is_mac: false,
        };
        let (a, b, c) = (
            device("iPhone", "00008110-AAAAAA"),
            device("iPhone", "00008110-BBBBBB"),
            device("iPad", "short"),
        );
        assert_eq!(
            device_labels(&[&a, &b, &c]),
            ["[LOCAL] iPhone (AAAAAA)", "[LOCAL] iPhone (BBBBBB)", "[LOCAL] iPad"]
        );
    }
}
