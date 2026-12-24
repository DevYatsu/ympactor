//! Finds paired devices on Wi-Fi ourselves: usbmuxd leaves some of them out on macOS, and
//! all of them on Linux.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::futures::channel::mpsc::UnboundedSender;
use idevice::usbmuxd::{Connection, UsbmuxdConnection};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use plume_store::AccountStore;
use plume_utils::Device;

use crate::screen::Message;

/// UDIDs of the devices that usbmuxd reported since launch.
pub(crate) type SeenDevices = Arc<Mutex<HashSet<String>>>;

const SERVICE: &str = "_apple-mobdev2._tcp.local.";
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// Far above the IDs that usbmuxd counts up from 1.
const FIRST_DEVICE_ID: u32 = 1 << 31;

pub(crate) async fn watch(seen: SeenDevices, tx: UnboundedSender<Message>) {
    // Dropping the daemon does not stop it, so it lives as long as the app.
    let events = ServiceDaemon::new().and_then(|daemon| daemon.browse(SERVICE));
    let events = match events {
        Ok(events) => events,
        Err(e) => return log::warn!("Can't look for devices on Wi-Fi: {e}"),
    };

    let mut next_id = FIRST_DEVICE_ID;
    let mut announced: HashMap<String, (IpAddr, u32, tokio::task::JoinHandle<()>)> = HashMap::new();
    while let Ok(event) = events.recv_async().await {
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
            let task = tokio::spawn(follow(address, next_id, seen.clone(), tx.clone()));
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
async fn follow(address: IpAddr, id: u32, seen: SeenDevices, tx: UnboundedSender<Message>) {
    loop {
        if let Some((device, mut heartbeat)) =
            Device::connect_wifi(address, id, known_devices(&seen).await).await
        {
            let _ = tx.unbounded_send(Message::DeviceConnected(device));
            let mut interval = 15;
            let error = loop {
                match heartbeat.get_marco(interval + 5).await {
                    Ok(next) => interval = next,
                    Err(e) => break e,
                }
                if let Err(e) = heartbeat.send_polo().await {
                    break e;
                }
            };
            log::debug!("Lost the device at {address}: {error}");
            let _ = tx.unbounded_send(Message::DeviceDisconnected(id));
        }
        tokio::time::sleep(RETRY_DELAY).await;
    }
}

/// The devices whose pairing is worth trying: a device on the network does not say which one
/// it is.
async fn known_devices(seen: &SeenDevices) -> HashSet<String> {
    let mut udids = seen.lock().map(|seen| seen.clone()).unwrap_or_default();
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
