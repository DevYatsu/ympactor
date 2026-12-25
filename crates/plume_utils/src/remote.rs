//! Reaches a device from another network, such as over a VPN: its other services only answer on
//! the network that it is on.

use std::path::PathBuf;
use std::time::Duration;

use idevice::lockdown::LockdownClient;
use idevice::remote_pairing::{
    RemotePairingClient, RpPairingFile, RpPairingSocket, connect_tls_psk_tunnel_native,
};
use idevice::rsd::RsdHandshake;
use idevice::tcp::adapter::Adapter;
use idevice::{IdeviceError, RsdService};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::{Device, Error};

const REMOTE_PAIRING_PORT: u16 = 49152;
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Where a device is on another network, and the file that proves that it trusts this computer.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteAddress {
    /// An IP address or a host name.
    pub host: String,
    pub pairing_file: PathBuf,
}

impl RemoteAddress {
    /// Whether something answers there, which is cheaper to ask than to connect.
    pub async fn answers(&self) -> bool {
        let connect = TcpStream::connect((self.host.as_str(), REMOTE_PAIRING_PORT));
        matches!(timeout(PROBE_TIMEOUT, connect).await, Ok(Ok(_)))
    }

    /// Opens a service in a tunnel of its own, which closes with it. An open tunnel wakes up
    /// this computer all the time, so none stays open without a need.
    pub(crate) async fn open<S: RsdService>(&self) -> Result<S, Error> {
        timeout(CONNECT_TIMEOUT, self.open_tunnel())
            .await
            .map_err(|_| Error::Other(format!("{} does not answer", self.host)))?
    }

    async fn open_tunnel<S: RsdService>(&self) -> Result<S, Error> {
        let mut pairing_file = RpPairingFile::read_from_file(&self.pairing_file).await?;
        let stream = TcpStream::connect((self.host.as_str(), REMOTE_PAIRING_PORT)).await?;
        let address = stream.peer_addr()?.ip();
        let socket = RpPairingSocket::new(stream);
        // Only a new pairing uses the name.
        let mut client = RemotePairingClient::new(socket, "", &mut pairing_file);
        client.attempt_pair_verify().await?;
        client.validate_pairing().await?;

        let port = client.create_tcp_listener().await?;
        let stream = TcpStream::connect((address, port)).await?;
        let tunnel =
            connect_tls_psk_tunnel_native(Box::new(stream), client.encryption_key()).await?;
        let info = tunnel.info.clone();
        let parse = |address: &str| {
            address
                .parse()
                .map_err(|_| Error::Other(format!("Invalid tunnel address: {address}")))
        };
        let mut adapter = Adapter::new(
            Box::new(tunnel.into_inner()),
            parse(&info.client_address)?,
            parse(&info.server_address)?,
        );
        // shortcut: it sends one packet per round trip, under 0.5 MB/s, use several connections at
        // once if installs over a VPN have to be faster
        adapter.set_mss(usize::from(info.mtu).saturating_sub(60));
        let mut adapter = adapter.to_async_handle();
        let mut services = RsdHandshake::new(adapter.connect(info.server_rsd_port).await?).await?;
        Ok(S::connect_rsd(&mut adapter, &mut services).await?)
    }

    /// The device at this address, if it is the one with this UDID.
    pub async fn connect(self, udid: &str, device_id: u32) -> Result<Device, Error> {
        let mut lockdown: LockdownClient = self.open().await?;
        let mut text = async |key| {
            let value = lockdown.get_value(Some(key), None).await?;
            Ok::<_, IdeviceError>(value.as_string().unwrap_or_default().to_string())
        };
        if text("UniqueDeviceID").await? != udid {
            return Err(Error::Other(format!("Another device is at {}", self.host)));
        }
        Ok(Device {
            name: text("DeviceName").await?,
            udid: udid.to_string(),
            device_id,
            usbmuxd_device: None,
            wifi_address: None,
            remote_address: Some(self),
            is_mac: false,
        })
    }
}
