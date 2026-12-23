//! Sends a file to a device.

use std::path::Path;

use idevice::IdeviceError;
use idevice::afc::opcode::{AfcFopenMode, AfcOpcode};
use idevice::afc::packet::{AfcPacket, AfcPacketHeader};
use idevice::afc::{AfcClient, MAGIC};
use tokio::io::AsyncReadExt;

const CHUNK_SIZE: usize = 1024 * 1024;
/// Chunks sent before the device confirms the first one. Waiting for each of them would leave
/// the connection idle for a round trip every time.
const CHUNKS_IN_FLIGHT: u64 = 8;

/// `on_progress` gets the percentage that the device confirmed.
pub(crate) async fn upload_file<Fut: Future<Output = ()>>(
    afc: &mut AfcClient,
    local: &Path,
    remote: &str,
    mut on_progress: impl FnMut(i32) -> Fut,
) -> Result<(), IdeviceError> {
    let mut file = tokio::fs::File::open(local).await?;
    let chunks = file.metadata().await?.len().div_ceil(CHUNK_SIZE as u64);
    // Not with `AfcClient::open`: its handle closes the file as soon as it is dropped.
    let mut open = (AfcFopenMode::WrOnly as u64).to_le_bytes().to_vec();
    open.extend(remote.as_bytes());
    afc.send(packet(AfcOpcode::FileOpen, open, 0, Vec::new()))
        .await?;
    let handle = afc.read().await?.header_payload;

    let (mut sent, mut confirmed) = (0, 0);
    while confirmed < chunks {
        if sent < chunks && sent - confirmed < CHUNKS_IN_FLIGHT {
            let mut chunk = Vec::with_capacity(CHUNK_SIZE);
            (&mut file)
                .take(CHUNK_SIZE as u64)
                .read_to_end(&mut chunk)
                .await?;
            afc.send(packet(AfcOpcode::Write, handle.clone(), sent + 1, chunk))
                .await?;
            sent += 1;
        } else {
            afc.read().await?;
            confirmed += 1;
            on_progress((confirmed * 100 / chunks) as i32).await;
        }
    }
    let close = packet(AfcOpcode::FileClose, handle, sent + 1, Vec::new());
    afc.send(close).await?;
    afc.read().await?;
    Ok(())
}

fn packet(
    operation: AfcOpcode,
    header_payload: Vec<u8>,
    packet_num: u64,
    payload: Vec<u8>,
) -> AfcPacket {
    let header_payload_len = AfcPacketHeader::LEN + header_payload.len() as u64;
    AfcPacket {
        header: AfcPacketHeader {
            magic: MAGIC,
            entire_len: header_payload_len + payload.len() as u64,
            header_payload_len,
            packet_num,
            operation,
        },
        header_payload,
        payload,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use idevice::Idevice;

    /// Stores what is written, and answers like a device.
    async fn fake_device(stream: tokio::io::DuplexStream) -> Vec<u8> {
        let mut device = Idevice::new(Box::new(stream), "test");
        let mut stored = Vec::new();
        loop {
            let request = AfcPacket::read(&mut device).await.unwrap();
            let operation = match request.header.operation {
                AfcOpcode::FileOpen => AfcOpcode::FileOpenRes,
                _ => AfcOpcode::Status,
            };
            stored.extend(request.payload);
            // The handle of the file, or the status 0 for success.
            let value = u64::from(operation == AfcOpcode::FileOpenRes) * 7;
            let value = value.to_le_bytes().to_vec();
            let answer = packet(operation, value, request.header.packet_num, Vec::new());
            device.send_raw(&answer.serialize()).await.unwrap();
            if request.header.operation == AfcOpcode::FileClose {
                return stored;
            }
        }
    }

    // Several threads, like the app: the library acts differently on one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_arrives_whole_whatever_its_size() {
        // More chunks than are sent ahead, a partial one, a single full one, and none.
        for size in [CHUNK_SIZE * 11 + 5, CHUNK_SIZE, 3, 0] {
            let contents: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let path = std::env::temp_dir().join(format!("plume_test_{}", uuid::Uuid::new_v4()));
            std::fs::write(&path, &contents).unwrap();

            let (ours, theirs) = tokio::io::duplex(64 * 1024);
            let device = tokio::spawn(fake_device(theirs));
            let mut afc = AfcClient::new(Idevice::new(Box::new(ours), "test"));
            let mut last = 0;
            let result = upload_file(&mut afc, &path, "app.ipa", |percent| {
                assert!(percent >= last);
                last = percent;
                async {}
            })
            .await;

            std::fs::remove_file(&path).unwrap();
            result.unwrap();
            assert!(device.await.unwrap() == contents);
            assert_eq!(last, if size == 0 { 0 } else { 100 });
        }
    }
}
