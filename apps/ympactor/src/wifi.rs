//! Finds paired devices on Wi-Fi ourselves: usbmuxd leaves some of them out on macOS, and
//! all of them on Linux.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::Duration;

use iced::Task;
use iced::futures::channel::mpsc::UnboundedSender;
use idevice::usbmuxd::{Connection, UsbmuxdConnection};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use plume_core::{Error, developer::DeveloperSession};
use plume_store::{AccountStore, GsaAccount};
use plume_utils::Device;
use tokio::sync::watch;
use tokio::time::timeout;

use crate::screen::Message;
use crate::subscriptions::run_in_background;

/// UDIDs of the devices that may be paired with this computer: one on the network does not say
/// which one it is.
static KNOWN: LazyLock<watch::Sender<HashSet<String>>> = LazyLock::new(|| {
    let saved = std::fs::read(known_devices_path()).ok();
    let known = saved.and_then(|json| serde_json::from_slice(&json).ok());
    watch::Sender::new(known.unwrap_or_default())
});

const SERVICE: &str = "_apple-mobdev2._tcp.local.";
/// The longest the search stays quiet: left alone, it waits up to an hour. A device announces
/// itself when it joins the network, but Wi-Fi may lose that message.
const SEARCH_INTERVAL: Duration = Duration::from_secs(10);
const MIN_RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
/// A device that falls asleep may still answer for a moment.
const LOST_RETRY_DELAY: Duration = Duration::from_secs(5);
const UNLOCK_CHECK_DELAY: Duration = Duration::from_secs(2);
/// Far above the IDs that usbmuxd counts up from 1.
const FIRST_DEVICE_ID: u32 = 1 << 31;

fn known_devices_path() -> std::path::PathBuf {
    crate::defaults::get_data_path().join("known_devices.json")
}

/// Adds to the known devices, and tries those on the network that are not connected again.
pub(crate) fn remember_devices(udids: impl IntoIterator<Item = String>) {
    KNOWN.send_modify(|known| {
        let count = known.len();
        known.extend(udids);
        if known.len() > count
            && let Ok(json) = serde_json::to_vec(known)
            && let Err(e) = std::fs::write(known_devices_path(), json)
        {
            log::warn!("Can't save the known devices: {e}");
        }
    });
}

pub(crate) fn knows_no_device() -> bool {
    KNOWN.borrow().is_empty()
}

/// Finds the devices of an account on Wi-Fi without a cable, if they trust this computer.
pub(crate) fn remember_team_devices(account: GsaAccount, teams: Vec<String>) -> Task<Message> {
    let work = move || async move {
        let session = DeveloperSession::new(
            account.adsid().clone(),
            account.xcode_gs_token()?,
            plume_store::anisette_configuration(),
        )
        .await?;
        let mut usbmuxd = UsbmuxdConnection::default()
            .await
            .map_err(|e| Error::Io(std::io::Error::other(e)))?;
        for team in teams {
            for device in session.qh_list_devices(&team).await?.devices {
                if usbmuxd.get_pair_record(&device.device_number).await.is_ok() {
                    remember_devices([device.device_number]);
                }
            }
        }
        Ok::<_, Error>(())
    };
    run_in_background(
        || async { work().await.map_err(|e| e.to_string()) },
        |result| {
            if let Err(e) = result {
                log::warn!("Can't look up the devices of the account: {e}");
            }
        },
    )
    .discard()
}

pub(crate) async fn watch(tx: UnboundedSender<Message>) {
    // Dropping the daemon does not stop it, so it lives as long as the app.
    let (mut events, daemon) = loop {
        match ServiceDaemon::new().and_then(|daemon| Ok((daemon.browse(SERVICE)?, daemon))) {
            Ok(search) => break search,
            // The network may not be ready yet, such as when the app starts at login.
            Err(e) => log::warn!("Can't look for devices on Wi-Fi: {e}"),
        }
        tokio::time::sleep(SEARCH_INTERVAL).await;
    };

    let mut next_id = FIRST_DEVICE_ID;
    let mut announced: HashMap<String, (IpAddr, u32, tokio::task::JoinHandle<()>)> = HashMap::new();
    loop {
        let Ok(Ok(event)) = timeout(SEARCH_INTERVAL, events.recv_async()).await else {
            // Starts over with the devices found so far.
            events = match daemon.browse(SERVICE) {
                Ok(events) => events,
                Err(e) => {
                    log::warn!("Can't look for devices on Wi-Fi: {e}");
                    tokio::time::sleep(SEARCH_INTERVAL).await;
                    continue;
                }
            };
            continue;
        };
        let (name, address) = match event {
            ServiceEvent::ServiceResolved(service) => {
                let addresses = service.get_addresses().iter().map(|ip| ip.to_ip_addr());
                let address = usable_address(addresses);
                (service.fullname, address)
            }
            ServiceEvent::ServiceRemoved(_, name) => (name, None),
            _ => continue,
        };
        // Announced again, with nothing new for us.
        if address.is_some() && announced.get(&name).map(|(known, ..)| *known) == address {
            continue;
        }
        if let Some((_, id, task)) = announced.remove(&name) {
            task.abort();
            let _ = tx.unbounded_send(Message::DeviceDisconnected(id));
        }
        if let Some(address) = address {
            let task = tokio::spawn(follow(address, next_id, tx.clone()));
            announced.insert(name, (address, next_id, task));
            next_id += 1;
        }
    }
}

/// The announced port is wrong, and a link-local address needs more than itself to be reached.
fn usable_address(addresses: impl Iterator<Item = IpAddr>) -> Option<IpAddr> {
    addresses
        .filter(|ip| match ip {
            IpAddr::V4(_) => true,
            IpAddr::V6(ip) => !ip.is_unicast_link_local(),
        })
        .min()
}

/// Reports the device at `address` as connected for as long as it answers.
async fn follow(address: IpAddr, id: u32, tx: UnboundedSender<Message>) {
    let mut changes = KNOWN.subscribe();
    let mut delay = MIN_RETRY_DELAY;
    loop {
        changes.mark_unchanged();
        if !Device::answers_at(address).await {
            // Asleep: asking is cheap, so notice at once when it wakes up.
            delay = MIN_RETRY_DELAY;
        } else if let Some((device, mut heartbeat)) =
            Device::connect_wifi(address, id, candidates().await).await
        {
            log::debug!("Connected to a device at {address}");
            // It may be known from its refreshes only, which go away with their account.
            remember_devices([device.udid.clone()]);
            changes.mark_unchanged();
            let answer = async {
                let mut interval = 15;
                loop {
                    match heartbeat.get_marco(interval + 5).await {
                        Ok(next) => interval = next,
                        Err(e) => break e,
                    }
                    if let Err(e) = heartbeat.send_polo().await {
                        break e;
                    }
                }
            };
            let error = report_during(device, answer, &tx).await;
            log::debug!("Lost the device at {address}: {error}");
            delay = LOST_RETRY_DELAY;
        }
        // Back off from a device that is not ours, until what we know changes.
        delay = match timeout(delay, changes.changed()).await {
            Ok(_) => MIN_RETRY_DELAY,
            Err(_) => (delay * 2).min(MAX_RETRY_DELAY),
        };
    }
}

/// Reports a device as connected until `connection` ends.
pub(crate) async fn report_during<T>(
    device: Device,
    connection: impl Future<Output = T>,
    tx: &UnboundedSender<Message>,
) -> T {
    let id = device.device_id;
    let report = async {
        report(device, tx).await;
        std::future::pending::<()>().await;
    };
    let end = tokio::select! {
        end = connection => end,
        () = report => unreachable!(),
    };
    let _ = tx.unbounded_send(Message::DeviceDisconnected(id));
    end
}

/// Reports a device on Wi-Fi as connected, and as locked until the user unlocks it.
pub(crate) async fn report(device: Device, tx: &UnboundedSender<Message>) {
    let mut locked = device.is_locked().await;
    if let Ok(locked) = locked {
        let _ = tx.unbounded_send(Message::DeviceLocked(device.clone(), locked));
    }
    let _ = tx.unbounded_send(Message::DeviceConnected(device.clone()));
    // Without an answer, it is as locked as it was the last time.
    while !matches!(locked, Ok(false)) {
        tokio::time::sleep(UNLOCK_CHECK_DELAY).await;
        locked = device.is_locked().await;
        if matches!(locked, Ok(false)) {
            let _ = tx.unbounded_send(Message::DeviceLocked(device.clone(), false));
        }
    }
}

/// The devices whose pairing is worth trying.
async fn candidates() -> HashSet<String> {
    let mut udids = KNOWN.borrow().clone();
    let store = Some(crate::defaults::get_data_path().join("accounts.json"));
    if let Ok(store) = AccountStore::load(&store).await {
        udids.extend(store.refreshes().keys().cloned());
    }
    // A device answers one heartbeat at a time, so we would cut off usbmuxd and it us.
    if let Ok(mut usbmuxd) = UsbmuxdConnection::default().await {
        for device in usbmuxd.get_devices().await.unwrap_or_default() {
            if matches!(device.connection_type, Connection::Network(_)) {
                udids.remove(&device.udid);
            }
        }
    }
    udids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_works_on_its_own_is_picked() {
        let pick = |list: &[&str]| usable_address(list.iter().map(|ip| ip.parse().unwrap()));
        let ip = |ip: &str| Some(ip.parse().unwrap());
        assert_eq!(
            pick(&["fe80::1", "2001:db8::1", "192.168.1.20"]),
            ip("192.168.1.20")
        );
        assert_eq!(pick(&["fe80::1", "2001:db8::1"]), ip("2001:db8::1"));
        assert_eq!(pick(&["fe80::1"]), None);
        assert_eq!(pick(&[]), None);
    }
}
