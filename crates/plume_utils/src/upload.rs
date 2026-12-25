//! Compresses an app and sends it to a device at the same time.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use idevice::IdeviceError;
use idevice::afc::opcode::{AfcFopenMode, AfcOpcode};
use idevice::afc::packet::{AfcPacket, AfcPacketHeader};
use idevice::afc::{AfcClient, MAGIC};
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::Error;
use crate::package::{dir_size, zip_dir};

const CHUNK_SIZE: u64 = 1024 * 1024;
/// Chunks sent before the device confirms the first one. Waiting for each of them would leave
/// the connection idle for a round trip every time.
const CHUNKS_IN_FLIGHT: usize = 8;
/// Nearly as small as the default level, in two thirds of the time.
const ARCHIVE_LEVEL: i64 = 2;

/// The start of the archive that does not change anymore.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Archived {
    len: u64,
    /// How much of the app it holds, from 0 to 1.
    share: f64,
}

/// Reports what is final. The size of a compressed file is only known at its end, so the
/// archiver then goes back to write it in front of the file. A stream archive needs no going
/// back, but iOS 27 could not extract the one we tried.
struct ArchiveWriter {
    file: File,
    position: u64,
    end: u64,
    read: Arc<AtomicU64>,
    total: u64,
    archived: watch::Sender<Archived>,
}

impl ArchiveWriter {
    fn report(&self) -> io::Result<()> {
        let read = self.read.load(Ordering::Relaxed);
        let archived = Archived {
            len: self.end,
            share: read as f64 / self.total.max(1) as f64,
        };
        // Nobody listens once the upload failed.
        let result = self.archived.send(archived);
        result.map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

impl Write for ArchiveWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = self.file.write(buf)?;
        self.position += len as u64;
        self.end = self.end.max(self.position);
        Ok(len)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for ArchiveWriter {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let from = self.position;
        self.position = self.file.seek(to)?;
        if from < self.end && self.position == self.end {
            self.report()?;
        }
        Ok(self.position)
    }
}

/// Archives a directory under the name it gets in the archive. The archive is only complete if
/// the task succeeds.
pub(crate) fn archive_in_background(
    dir: PathBuf,
    name: String,
    archive: &Path,
) -> io::Result<(watch::Receiver<Archived>, JoinHandle<Result<(), Error>>)> {
    let file = File::create(archive)?;
    let (archived, receiver) = watch::channel(Archived::default());
    let archiving = tokio::task::spawn_blocking(move || {
        let read = Arc::new(AtomicU64::new(0));
        let writer = ArchiveWriter {
            file,
            position: 0,
            end: 0,
            read: read.clone(),
            total: dir_size(&dir)?,
            archived,
        };
        zip_dir(&dir, &name, writer, Some(ARCHIVE_LEVEL), &read)?.report()?;
        Ok(())
    });
    Ok((receiver, archiving))
}

/// How fast the device confirms what it gets, over the last few seconds.
// shortcut: the last speed stays while nothing arrives, add a timer if transfers stall for long
struct Speed(VecDeque<(Instant, u64)>);

impl Speed {
    const WINDOW: Duration = Duration::from_secs(5);

    /// Takes how much is confirmed by now, and returns the bytes per second.
    fn update(&mut self, now: Instant, confirmed: u64) -> u64 {
        self.0.push_back((now, confirmed));
        while self.0.len() > 2 && now - self.0[0].0 > Self::WINDOW {
            self.0.pop_front();
        }
        let (start, before) = self.0[0];
        let seconds = (now - start).as_secs_f64().max(0.001);
        ((confirmed - before) as f64 / seconds) as u64
    }
}

/// Sends an archive while it is written. `on_progress` gets the percentage that the device
/// confirmed, an estimate until the archive is complete, and the bytes per second.
pub(crate) async fn upload_archive<Fut: Future<Output = ()>>(
    afc: &mut AfcClient,
    archive: &Path,
    mut archived: watch::Receiver<Archived>,
    remote: &str,
    mut on_progress: impl FnMut(i32, u64) -> Fut,
) -> Result<(), IdeviceError> {
    let mut file = tokio::fs::File::open(archive).await?;
    // Not with `AfcClient::open`: its handle closes the file as soon as it is dropped.
    let mut open = (AfcFopenMode::WrOnly as u64).to_le_bytes().to_vec();
    open.extend(remote.as_bytes());
    afc.send(packet(AfcOpcode::FileOpen, open, 0, Vec::new()))
        .await?;
    let handle = afc.read().await?.header_payload;

    let (mut packets, mut sent, mut confirmed) = (0, 0, 0);
    let mut unconfirmed = VecDeque::new();
    let (mut percent, mut ended) = (0, false);
    let mut speed = Speed(VecDeque::from([(Instant::now(), 0)]));
    loop {
        let ready = *archived.borrow_and_update();
        let len = (ready.len - sent).min(CHUNK_SIZE);
        let is_chunk = len == CHUNK_SIZE || (ended && len > 0);
        if is_chunk && unconfirmed.len() < CHUNKS_IN_FLIGHT {
            let mut chunk = Vec::with_capacity(len as usize);
            (&mut file).take(len).read_to_end(&mut chunk).await?;
            packets += 1;
            afc.send(packet(AfcOpcode::Write, handle.clone(), packets, chunk))
                .await?;
            sent += len;
            unconfirmed.push_back(len);
        } else if let Some(len) = unconfirmed.pop_front() {
            afc.read().await?;
            confirmed += len;
            let share = confirmed as f64 / ready.len as f64 * ready.share;
            // The estimate may go down when the next files compress less.
            percent = percent.max((share * 100.0) as i32);
            on_progress(percent, speed.update(Instant::now(), confirmed)).await;
        } else if ended {
            break;
        } else {
            ended = archived.changed().await.is_err();
        }
    }
    let close = packet(AfcOpcode::FileClose, handle, packets + 1, Vec::new());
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

    fn test_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plume_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("Frameworks/Empty")).unwrap();
        dir
    }

    #[test]
    fn the_speed_is_that_of_the_last_seconds() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut speed = Speed(VecDeque::from([(start, 0)]));
        assert_eq!(speed.update(at(1), 100), 100);
        assert_eq!(speed.update(at(2), 300), 150);
        // The slow start does not count anymore.
        assert_eq!(speed.update(at(6), 1500), 280);
        assert_eq!(speed.update(at(7), 1800), 300);
    }

    // Several threads, like the app: the library acts differently on one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_app_arrives_whole_whatever_its_size() {
        // More chunks than are sent ahead, about one, and an empty file.
        for size in [CHUNK_SIZE as usize * 20 + 5, CHUNK_SIZE as usize, 0] {
            // Noise, so that the archive is as large as the file.
            let mut seed = 1u32;
            let contents: Vec<u8> = std::iter::repeat_with(|| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .take(size)
            .collect();
            let dir = test_dir();
            std::fs::write(dir.join("App"), &contents).unwrap();
            std::fs::write(dir.join("Frameworks/small"), "small").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::{PermissionsExt, symlink};
                let executable = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(dir.join("App"), executable).unwrap();
                symlink("App", dir.join("link")).unwrap();
            }

            let (ours, theirs) = tokio::io::duplex(64 * 1024);
            let device = tokio::spawn(fake_device(theirs));
            let mut afc = AfcClient::new(Idevice::new(Box::new(ours), "test"));
            let mut last = 0;
            let archive = dir.with_extension("ipa");
            let name = "Payload/Test.app".to_string();
            let (archived, archiving) = archive_in_background(dir.clone(), name, &archive).unwrap();
            let sent = upload_archive(&mut afc, &archive, archived, "app.ipa", |percent, _| {
                assert!(percent >= last);
                last = percent;
                async {}
            })
            .await;
            let archived = archiving.await.unwrap();
            let local = std::fs::read(&archive).unwrap();
            std::fs::remove_file(&archive).unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            sent.unwrap();
            archived.unwrap();
            assert_eq!(last, 100);

            // A part sent too early differs: its sizes were still missing.
            let stored = device.await.unwrap();
            assert!(stored == local);
            let mut zip = zip::ZipArchive::new(io::Cursor::new(stored)).unwrap();
            let mut get = |name: &str| {
                let mut file = zip.by_name(&format!("Payload/Test.app/{name}")).unwrap();
                let mut data = Vec::new();
                io::Read::read_to_end(&mut file, &mut data).unwrap();
                (data, file.unix_mode())
            };
            let (app, _mode) = get("App");
            assert!(app == contents);
            assert_eq!(get("Frameworks/small").0, b"small");
            assert!(get("Frameworks/Empty/").0.is_empty());
            #[cfg(unix)]
            {
                assert_eq!(_mode, Some(0o100755));
                let (target, mode) = get("link");
                assert_eq!(target, b"App");
                assert_eq!(mode.map(|mode| mode & 0o170000), Some(0o120000));
            }
        }
    }

    #[test]
    fn a_failure_on_either_side_ends_the_archive() {
        // One thread for the archives, so that the test can hold back the second one.
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.max_blocking_threads(1).build().unwrap();
        runtime.block_on(fail_on_either_side());
    }

    async fn fail_on_either_side() {
        let dir = test_dir();
        let archive = dir.with_extension("ipa");
        std::fs::write(dir.join("App"), "app").unwrap();
        let start = |dir: PathBuf| archive_in_background(dir, "Payload".into(), &archive).unwrap();

        let (mut archived, archiving) = start(dir.join("missing"));
        assert!(archived.changed().await.is_err());
        assert!(archiving.await.unwrap().is_err());

        // The device went away. An app this small could be archived before that.
        let (release, held) = std::sync::mpsc::channel::<()>();
        tokio::task::spawn_blocking(move || held.recv());
        let (archived, archiving) = start(dir.clone());
        drop(archived);
        drop(release);
        let result = archiving.await.unwrap();
        std::fs::remove_file(&archive).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(result.is_err());
    }
}
