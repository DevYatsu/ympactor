//! Follows the devices that the user gave an address on another network, such as a VPN.

use std::collections::HashMap;
use std::time::Duration;

use iced::futures::channel::mpsc::UnboundedSender;
use plume_store::AccountStore;
use plume_utils::{RemoteAddress, remote_pairing_path};
use tokio::task::JoinHandle;
use tokio::time::sleep;

use crate::defaults::get_data_path;
use crate::screen::{Message, is_nearby};
use crate::wifi::report_during;

const CHECK_INTERVAL: Duration = Duration::from_secs(15);
/// Between the IDs of usbmuxd and those of the devices on Wi-Fi.
const FIRST_DEVICE_ID: u32 = 1 << 30;

pub(crate) async fn watch(tx: UnboundedSender<Message>) {
    let mut next_id = FIRST_DEVICE_ID;
    let mut followed: HashMap<(String, String), (u32, JoinHandle<()>)> = HashMap::new();
    loop {
        // First, because a device that is nearby is better reached there.
        sleep(CHECK_INTERVAL).await;
        let path = Some(get_data_path().join("accounts.json"));
        let addresses = match AccountStore::load(&path).await {
            Ok(store) => store.remote_addresses().clone(),
            // Read while it is written: it is read again soon.
            Err(_) => continue,
        };
        followed.retain(|(udid, host), (id, task)| {
            let is_kept = addresses.get(udid) == Some(host);
            if !is_kept {
                task.abort();
                let _ = tx.unbounded_send(Message::DeviceDisconnected(*id));
            }
            is_kept
        });
        for (udid, host) in addresses {
            followed
                .entry((udid, host))
                .or_insert_with_key(|(udid, host)| {
                    let address = RemoteAddress {
                        host: host.clone(),
                        pairing_file: remote_pairing_path(&get_data_path(), udid),
                    };
                    let id = next_id;
                    next_id += 1;
                    (
                        id,
                        tokio::spawn(follow(address, udid.clone(), id, tx.clone())),
                    )
                });
        }
    }
}

/// Reports the device as connected for as long as it answers, unless it is nearby.
async fn follow(address: RemoteAddress, udid: String, id: u32, tx: UnboundedSender<Message>) {
    loop {
        if !is_nearby(&udid) && address.answers().await {
            match address.clone().connect(&udid, id).await {
                Ok(device) => {
                    log::debug!("Connected to a device at {}", address.host);
                    let connection = async {
                        while !is_nearby(&udid)
                            && (address.answers().await || address.answers().await)
                        {
                            sleep(CHECK_INTERVAL).await;
                        }
                    };
                    report_during(device, connection, &tx).await;
                    log::debug!("Left the device at {}", address.host);
                }
                Err(e) => log::debug!("Can't connect to {}: {e}", address.host),
            }
        }
        sleep(CHECK_INTERVAL).await;
    }
}
