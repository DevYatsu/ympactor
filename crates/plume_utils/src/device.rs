use std::collections::HashSet;
use std::fmt;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;

use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::installation_proxy::InstallationProxyClient;
use idevice::lockdown::LockdownClient;
use idevice::misagent::MisagentClient;
use idevice::pairing_file::PairingFile;
use idevice::provider::{IdeviceProvider, UsbmuxdProvider};
use idevice::remote_pairing::{RemotePairingClient, RpPairingFile};
use idevice::rsd::RsdHandshake;
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdDevice};
use idevice::heartbeat::HeartbeatClient;
use idevice::{Idevice, IdeviceError, IdeviceService, RemoteXpcClient, RsdService};
use plume_core::{MobileProvision, write_private};

use crate::Error;
use crate::options::SignerAppReal;
use crate::upload::{archive_in_background, upload_archive};
use crate::{Bundle, PlistInfoTrait, RemoteAddress};
use idevice::afc::AfcClient;
use idevice::afc::opcode::AfcFopenMode;
use idevice::amfi::AmfiClient;
use idevice::house_arrest::HouseArrestClient;
use idevice::usbmuxd::UsbmuxdConnection;
use plist::Value;

pub const CONNECTION_LABEL: &str = "plume_info";
pub const INSTALLATION_LABEL: &str = "plume_install";
pub const HOUSE_ARREST_LABEL: &str = "plume_house_arrest";
const STAGING_DIR: &str = "PublicStaging";
const NAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const WIFI_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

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

/// Reaches a device through usbmuxd, or directly when it has a network address.
#[derive(Debug, Clone)]
pub(crate) struct DeviceProvider {
    usbmuxd: UsbmuxdProvider,
    wifi_address: Option<IpAddr>,
}

impl IdeviceProvider for DeviceProvider {
    fn connect(
        &self,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Idevice, IdeviceError>> + Send>> {
        let Some(address) = self.wifi_address else {
            return self.usbmuxd.connect(port);
        };
        let label = self.usbmuxd.label.clone();
        Box::pin(async move {
            let stream = tokio::net::TcpStream::connect((address, port)).await?;
            Ok(Idevice::new(Box::new(stream), label))
        })
    }

    fn label(&self) -> &str {
        self.usbmuxd.label()
    }

    fn get_pairing_file(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<PairingFile, IdeviceError>> + Send>> {
        self.usbmuxd.get_pairing_file()
    }
}

#[derive(Debug, Clone)]
pub struct Device {
    pub name: String,
    pub udid: String,
    pub device_id: u32,
    pub usbmuxd_device: Option<UsbmuxdDevice>,
    /// Set for a device we found on the network ourselves, which usbmuxd cannot reach.
    pub wifi_address: Option<IpAddr>,
    /// Set for a device that is only reached from another network.
    pub remote_address: Option<RemoteAddress>,
    // On x86_64 macs, `is_mac` variable should never be true
    // since its only true if the device is added manually.
    pub is_mac: bool,
}

/// Asks a device not to fall asleep, which would close its connections over Wi-Fi. It may sleep
/// again once this is dropped.
pub struct KeepAwake(Idevice);

impl IdeviceService for KeepAwake {
    fn service_name() -> std::borrow::Cow<'static, str> {
        "com.apple.mobile.assertion_agent".into()
    }

    async fn from_stream(idevice: Idevice) -> Result<Self, IdeviceError> {
        Ok(Self(idevice))
    }
}

impl RsdService for KeepAwake {
    fn rsd_service_name() -> std::borrow::Cow<'static, str> {
        "com.apple.mobile.assertion_agent.shim.remote".into()
    }

    async fn from_stream(stream: Box<dyn idevice::ReadWrite>) -> Result<Self, IdeviceError> {
        let mut idevice = Idevice::new(stream, INSTALLATION_LABEL);
        idevice.rsd_checkin().await?;
        Ok(Self(idevice))
    }
}

impl KeepAwake {
    async fn start(&mut self) -> Result<(), IdeviceError> {
        let request = plist::Dictionary::from_iter([
            ("CommandKey", Value::from("CommandCreateAssertion")),
            ("AssertionTypeKey", "AMDPowerAssertionTypeWirelessSync".into()),
            ("AssertionNameKey", INSTALLATION_LABEL.into()),
            // In seconds, in case the device does not notice that we are gone.
            ("AssertionTimeoutKey", 1800.into()),
        ]);
        let mut message = Vec::new();
        Value::from(request).to_writer_xml(&mut message)?;
        let len = (message.len() as u32).to_be_bytes();
        self.0.send_raw(&[&len[..], &message].concat()).await?;
        let answer_len = self.0.read_raw(4).await?;
        let answer_len = answer_len.iter().fold(0, |len, byte| len << 8 | *byte as usize);
        let answer: Value = plist::from_bytes(&self.0.read_raw(answer_len).await?)?;
        // Empty when it accepts.
        match answer.as_dictionary().and_then(|answer| answer.get("ErrorKey")) {
            Some(error) => Err(IdeviceError::UnexpectedResponse(format!("{error:?}"))),
            None => Ok(()),
        }
    }
}

/// How far an install is, in percent of each phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InstallProgress {
    Sending {
        percent: i32,
        bytes_per_second: u64,
    },
    Installing(i32),
}

/// An app that a computer installed on a device.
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

/// Whether a developer signed an app, and not Apple as for the App Store and TestFlight.
fn is_sideloaded(info: &Value) -> bool {
    const DEVELOPERS: [&str; 4] = [
        "Apple Development",
        "Apple Distribution",
        "iPhone Developer",
        "iPhone Distribution",
    ];
    let signer = get_dict_string!(info, "SignerIdentity");
    DEVELOPERS.iter().any(|developer| signer.starts_with(developer))
}

async fn allow_wifi(provider: &DeviceProvider, pairing: &PairingFile) -> Result<(), Error> {
    let mut lockdown = LockdownClient::connect(provider).await?;
    lockdown.start_session(pairing).await?;
    let enabled = lockdown
        .get_value(
            Some("EnableWifiConnections"),
            Some("com.apple.mobile.wireless_lockdown"),
        )
        .await
        .ok()
        .and_then(|v| v.as_boolean())
        == Some(true);
    if !enabled {
        lockdown
            .set_value(
                "EnableWifiConnections",
                true.into(),
                Some("com.apple.mobile.wireless_lockdown"),
            )
            .await?;
    }
    Ok(())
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
            wifi_address: None,
            remote_address: None,
            is_mac: false,
        }
    }

    /// A device can only be reached over Wi-Fi by a computer that it trusts.
    pub fn is_on_wifi(&self) -> bool {
        self.remote_address.is_some()
            || self
                .usbmuxd_device
                .as_ref()
                .is_some_and(|d| matches!(d.connection_type, Connection::Network(_)))
    }

    /// Whether the user has to enter the passcode. A locked device soon falls asleep and drops
    /// its connections over Wi-Fi.
    pub async fn is_locked(&self) -> Result<bool, Error> {
        let ask = async {
            let mut lockdown = self.lockdown().await?;
            match lockdown.get_value(Some("PasswordProtected"), None).await {
                Ok(locked) => Ok(locked.as_boolean() == Some(true)),
                Err(e @ IdeviceError::Socket(_)) => Err(e.into()),
                // Not every kind of device has a passcode.
                Err(_) => Ok(false),
            }
        };
        let locked = tokio::time::timeout(WIFI_TIMEOUT, ask).await;
        locked.map_err(|_| Error::Other("The device does not answer".to_string()))?
    }

    /// Keeps a device on Wi-Fi awake while the result is held. Work goes on without it.
    pub async fn keep_awake(&self) -> Option<KeepAwake> {
        if !self.is_on_wifi() {
            return None;
        }
        let start = async {
            let mut awake: KeepAwake = self.open(INSTALLATION_LABEL).await?;
            awake.start().await?;
            Ok::<_, Error>(awake)
        };
        match tokio::time::timeout(WIFI_TIMEOUT, start).await {
            Ok(Ok(awake)) => return Some(awake),
            Ok(Err(e)) => log::warn!("Can't keep the device awake: {e}"),
            Err(_) => log::warn!("Can't keep the device awake: no answer"),
        }
        None
    }

    /// Whether a device is awake at a network address, which is cheaper to ask than to connect.
    pub async fn answers_at(address: IpAddr) -> bool {
        let connect = tokio::net::TcpStream::connect((address, LockdownClient::LOCKDOWND_PORT));
        matches!(tokio::time::timeout(PROBE_TIMEOUT, connect).await, Ok(Ok(_)))
    }

    /// Connects to the device at a network address, if it is one of `udids` and paired with
    /// this computer. It drops its connections once the heartbeat is no longer answered.
    pub async fn connect_wifi(
        address: IpAddr,
        device_id: u32,
        udids: impl IntoIterator<Item = String>,
    ) -> Option<(Self, HeartbeatClient)> {
        for udid in udids {
            let mut device = Device {
                name: String::new(),
                udid: udid.clone(),
                device_id,
                usbmuxd_device: Some(UsbmuxdDevice {
                    connection_type: Connection::Network(address),
                    udid,
                    device_id,
                }),
                wifi_address: Some(address),
                remote_address: None,
                is_mac: false,
            };
            match tokio::time::timeout(WIFI_TIMEOUT, device.open_wifi()).await {
                Ok(Ok((name, heartbeat))) => {
                    device.name = name;
                    return Some((device, heartbeat));
                }
                Ok(Err(e)) => log::debug!("No device we know at {address}: {e}"),
                Err(_) => {
                    log::debug!("{address} does not answer");
                    return None;
                }
            }
        }
        None
    }

    async fn open_wifi(&self) -> Result<(String, HeartbeatClient), Error> {
        let provider = self.provider(CONNECTION_LABEL)?;
        let pairing = provider.get_pairing_file().await?;
        let mut lockdown = LockdownClient::connect(&provider).await?;
        // Fails when the pairing is that of another device.
        lockdown.start_session(&pairing).await?;
        let values = lockdown.get_value(None, None).await?;
        let heartbeat = HeartbeatClient::connect(&provider).await?;
        Ok((get_dict_string!(values, "DeviceName"), heartbeat))
    }

    async fn get_name_from_usbmuxd_device(device: &UsbmuxdDevice) -> Result<String, Error> {
        let mut lockdown =
            LockdownClient::connect(&device.to_provider(UsbmuxdAddr::default(), CONNECTION_LABEL))
                .await?;
        let values = lockdown.get_value(None, None).await?;
        Ok(get_dict_string!(values, "DeviceName"))
    }

    pub async fn installed_apps(&self) -> Result<Vec<SignerAppReal>, Error> {
        let mut ic: InstallationProxyClient = self.open(INSTALLATION_LABEL).await?;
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

    /// The apps that don't come from the App Store, largest first.
    pub async fn list_sideloaded_apps(&self) -> Result<Vec<InstalledApp>, Error> {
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
            "SignerIdentity",
        ];
        let options = plist::Dictionary::from_iter([
            ("ApplicationType", Value::from("User")),
            (
                "ReturnAttributes",
                Value::Array(attributes.map(Value::from).to_vec()),
            ),
        ]);
        let mut ic: InstallationProxyClient = self.open(INSTALLATION_LABEL).await?;
        let mut apps: Vec<_> = ic
            .browse(Some(options.into()))
            .await?
            .iter()
            .filter(|info| is_sideloaded(info))
            .filter_map(InstalledApp::from_info)
            .collect();
        apps.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        Ok(apps)
    }

    /// Removes an app and its data.
    pub async fn uninstall_app(&self, bundle_id: &str) -> Result<(), Error> {
        let mut ic: InstallationProxyClient = self.open(INSTALLATION_LABEL).await?;
        ic.uninstall(bundle_id, None).await?;
        Ok(())
    }

    /// How the device is connected, in one word that is the same in every language.
    pub fn connection_name(&self) -> &'static str {
        match &self.usbmuxd_device {
            Some(device) => match &device.connection_type {
                Connection::Usb => "USB",
                Connection::Network(_) => "Wi-Fi",
                Connection::Unknown(_) => "?",
            },
            None if self.remote_address.is_some() => "VPN",
            None => "local",
        }
    }

    /// Opens a service of the device, wherever it is.
    async fn open<S: IdeviceService + RsdService>(&self, label: &str) -> Result<S, Error> {
        match &self.remote_address {
            Some(address) => address.open().await,
            None => Ok(S::connect(&self.provider(label)?).await?),
        }
    }

    /// Answers questions that only a trusted computer may ask.
    async fn lockdown(&self) -> Result<LockdownClient, Error> {
        if let Some(address) = &self.remote_address {
            return address.open().await;
        }
        let provider = self.provider(CONNECTION_LABEL)?;
        let pairing = provider.get_pairing_file().await?;
        let mut lockdown = LockdownClient::connect(&provider).await?;
        lockdown.start_session(&pairing).await?;
        Ok(lockdown)
    }

    pub(crate) fn provider(&self, label: &str) -> Result<DeviceProvider, Error> {
        if self.remote_address.is_some() {
            return Err(Error::Other(
                "Connect the device with USB or to the same Wi-Fi network for this".to_string(),
            ));
        }
        let device = self
            .usbmuxd_device
            .as_ref()
            .ok_or_else(|| Error::Other("Device is not connected via USB".to_string()))?;
        Ok(DeviceProvider {
            usbmuxd: device.to_provider(UsbmuxdAddr::from_env_var().unwrap_or_default(), label),
            wifi_address: self.wifi_address,
        })
    }

    pub async fn is_app_installed(&self, bundle_id: &str) -> Result<bool, Error> {
        let installed = self.installed_among(vec![bundle_id.to_string()]).await?;
        Ok(installed.contains(bundle_id))
    }

    /// Which of these apps are on the device. Fails when the device does not say.
    pub async fn installed_among(
        &self,
        bundle_ids: Vec<String>,
    ) -> Result<HashSet<String>, Error> {
        let mut ic: InstallationProxyClient = self.open(INSTALLATION_LABEL).await?;
        let apps = ic.get_apps(Some("User"), Some(bundle_ids)).await?;

        Ok(apps.into_keys().collect())
    }

    pub async fn install_profile(&self, profile: &MobileProvision) -> Result<(), Error> {
        let mut mc: MisagentClient = self.open(INSTALLATION_LABEL).await?;
        mc.install(profile.data.clone()).await?;

        Ok(())
    }

    /// Makes a USB-connected, paired device reachable over Wi-Fi so refreshes can run without a cable.
    pub async fn enable_wifi(&self) -> Result<(), Error> {
        if self.is_mac || self.is_on_wifi() {
            return Ok(());
        }
        let provider = self.provider(CONNECTION_LABEL)?;
        let mut usbmuxd = UsbmuxdConnection::default().await?;
        let pairing_file = usbmuxd.get_pair_record(&self.udid).await?;
        allow_wifi(&provider, &pairing_file).await
    }

    pub async fn pair(&self) -> Result<(), Error> {
        let provider = self.provider(INSTALLATION_LABEL)?;
        let mut usbmuxd = UsbmuxdConnection::default().await?;

        let mut lc = LockdownClient::connect(&provider).await?;
        let id = uuid::Uuid::new_v4().to_string().to_uppercase();
        let buid = usbmuxd.get_buid().await?;
        let mut pairing_file = lc.pair(id, buid, None).await?;
        pairing_file.udid = Some(self.udid.clone());

        usbmuxd
            .save_pair_record(&self.udid, pairing_file.clone().serialize()?)
            .await?;

        // So that it needs no cable from now on.
        if let Err(e) = allow_wifi(&provider, &pairing_file).await {
            log::warn!("Can't make the device reachable over Wi-Fi: {e}");
        }

        Ok(())
    }

    pub async fn install_pairing_record(
        &self,
        identifier: &String,
        path: &str,
    ) -> Result<(), Error> {
        let provider = self.provider(HOUSE_ARREST_LABEL)?;
        let mut usbmuxd = UsbmuxdConnection::default().await?;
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
        let provider = self.provider(HOUSE_ARREST_LABEL)?;

        let pairing_file = self.get_rsd_pairing_file(&provider, path_to_store).await?;

        write_app_file(&provider, identifier, path, &pairing_file.to_bytes()).await
    }

    /// Makes sure that the device can be reached at an address of another network. It has to be
    /// connected here the first time, to trust this computer there too.
    pub async fn check_remote_address(&self, host: String, folder: PathBuf) -> Result<(), Error> {
        let pairing_file = remote_pairing_path(&folder, &self.udid);
        if !pairing_file.exists() {
            let provider = self.provider(CONNECTION_LABEL)?;
            self.get_rsd_pairing_file(&provider, folder).await?;
        }
        RemoteAddress { host, pairing_file }
            .connect(&self.udid, self.device_id)
            .await
            .map(drop)
    }

    async fn get_rsd_pairing_file(
        &self,
        provider: &DeviceProvider,
        path: PathBuf,
    ) -> Result<RpPairingFile, Error> {
        let pairing_file_path = remote_pairing_path(&path, &self.udid);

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
        F: FnMut(InstallProgress) -> Fut + Send + Clone + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let archive =
            std::env::temp_dir().join(format!("plume_upload_{}.ipa", uuid::Uuid::new_v4()));
        let result = self
            .install_archived(app_path, &archive, progress_callback)
            .await;
        tokio::fs::remove_file(&archive).await.ok();
        result
    }

    /// Sends the app as one compressed file: an app can have thousands of files, and each of
    /// them costs several round trips when sent on its own.
    async fn install_archived<F, Fut>(
        &self,
        app_path: &Path,
        archive: &Path,
        progress_callback: F,
    ) -> Result<(), Error>
    where
        F: FnMut(InstallProgress) -> Fut + Send + Clone + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let bundle_id = Bundle::new(app_path)?
            .get_bundle_identifier()
            .ok_or(Error::BundleInfoPlistMissing)?;
        let app_name = app_path
            .file_name()
            .ok_or_else(|| Error::Other("Invalid app path".to_string()))?
            .to_string_lossy()
            .into_owned();

        let mut afc: AfcClient = self.open(INSTALLATION_LABEL).await?;
        afc.mk_dir(STAGING_DIR).await.ok();
        let remote = format!("{STAGING_DIR}/{app_name}.ipa");
        let mut on_sent = progress_callback.clone();
        let name = format!("Payload/{app_name}");
        let (archived, archiving) = archive_in_background(app_path.to_path_buf(), name, archive)?;
        let sent = upload_archive(&mut afc, archive, archived, &remote, |percent, bytes_per_second| {
            on_sent(InstallProgress::Sending { percent, bytes_per_second })
        })
        .await;
        let archiving = archiving.await;
        sent?;
        // What was sent is incomplete if this failed.
        archiving.map_err(|e| Error::Other(e.to_string()))??;

        let options = plist::Dictionary::from_iter([("CFBundleIdentifier", bundle_id)]);
        let callback = move |(percent, _): (u64, ())| {
            let mut cb = progress_callback.clone();
            async move { cb(InstallProgress::Installing(percent as i32)).await }
        };
        let result = self
            .open::<InstallationProxyClient>(INSTALLATION_LABEL)
            .await?
            .upgrade_with_callback(remote.as_str(), Some(options.into()), callback, ())
            .await;
        // A new connection: the first one may have been closed while the app was installed.
        if let Ok(mut afc) = self.open::<AfcClient>(INSTALLATION_LABEL).await {
            afc.remove(remote).await.ok();
        }
        Ok(result?)
    }

    /// Whether the device still refuses to open the apps we install. The switch is hidden in
    /// its settings until a computer asks for it, so this also makes it appear.
    pub async fn needs_developer_mode(&self) -> Result<bool, Error> {
        let mut lockdown = self.lockdown().await?;
        // Missing before iOS 16, which has no such mode.
        let is_on = lockdown
            .get_value(
                Some("DeveloperModeStatus"),
                Some("com.apple.security.mac.amfi"),
            )
            .await?
            .as_boolean();
        let is_off = is_on == Some(false);
        if is_off {
            self.open::<AmfiClient>(CONNECTION_LABEL)
                .await?
                .reveal_developer_mode_option_in_ui()
                .await?;
        }
        Ok(is_off)
    }
}

/// The file that lets this computer reach a device from another network.
pub fn remote_pairing_path(folder: &Path, udid: &str) -> PathBuf {
    folder.join(format!("plume_{udid}.plist"))
}

/// Writes a file into an app's documents, creating its parent directories.
async fn write_app_file(
    provider: &DeviceProvider,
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

/// One label per device: its name, then how it is connected and the end of its UDID, each only
/// where labels would be identical.
pub fn device_labels(devices: &[&Device]) -> Vec<String> {
    let add_to_duplicates = |labels: Vec<String>, detail: fn(&Device) -> &str| -> Vec<String> {
        let is_unique = |label| labels.iter().filter(|other| *other == label).count() == 1;
        labels
            .iter()
            .zip(devices)
            .map(|(label, device)| match is_unique(label) {
                true => label.clone(),
                false => format!("{label} ({})", detail(device)),
            })
            .collect()
    };
    let names = devices.iter().map(|d| d.name.clone()).collect();
    let labels = add_to_duplicates(names, Device::connection_name);
    add_to_duplicates(labels, |device| {
        let start = device.udid.char_indices().rev().nth(5).map_or(0, |(i, _)| i);
        &device.udid[start..]
    })
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.connection_name(), self.name)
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
    fn apps_of_the_app_store_are_not_sideloaded() {
        let is_sideloaded = |signer: &str| {
            let info = [("SignerIdentity", Value::from(signer))];
            super::is_sideloaded(&plist::Dictionary::from_iter(info).into())
        };
        assert!(is_sideloaded("Apple Development: sam@example.com (ABCDE12345)"));
        assert!(is_sideloaded("iPhone Distribution: Example"));
        assert!(!is_sideloaded("Apple iPhone OS Application Signing"));
        assert!(!is_sideloaded("TestFlight Beta Distribution"));
        assert!(!super::is_sideloaded(&plist::Dictionary::new().into()));
    }

    #[tokio::test]
    async fn a_device_with_an_address_is_reached_without_usbmuxd() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let device = Device {
            name: String::new(),
            udid: String::new(),
            device_id: 0,
            usbmuxd_device: Some(UsbmuxdDevice {
                connection_type: Connection::Network(address.ip()),
                udid: String::new(),
                device_id: 0,
            }),
            wifi_address: Some(address.ip()),
            remote_address: None,
            is_mac: false,
        };
        let provider = device.provider("test").unwrap();
        provider.connect(address.port()).await.unwrap();
        listener.accept().await.unwrap();
    }

    #[test]
    fn only_devices_with_the_same_name_get_a_suffix() {
        let device = |name: &str, udid: &str, connection_type| Device {
            name: name.to_string(),
            udid: udid.to_string(),
            device_id: 0,
            usbmuxd_device: Some(UsbmuxdDevice {
                connection_type,
                udid: udid.to_string(),
                device_id: 0,
            }),
            wifi_address: None,
            remote_address: None,
            is_mac: false,
        };
        let wifi = Connection::Network(IpAddr::from([127, 0, 0, 1]));
        let (a, b, c, d) = (
            device("iPhone", "00008110-AAAAAA", Connection::Usb),
            device("iPhone", "00008110-BBBBBB", Connection::Usb),
            device("iPad", "short", Connection::Usb),
            device("iPad", "short", wifi),
        );
        assert_eq!(
            device_labels(&[&a, &b, &c]),
            ["iPhone (USB) (AAAAAA)", "iPhone (USB) (BBBBBB)", "iPad"]
        );
        assert_eq!(device_labels(&[&c, &d]), ["iPad (USB)", "iPad (Wi-Fi)"]);
    }
}
