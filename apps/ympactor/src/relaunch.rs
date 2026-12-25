#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use std::io::{Read, Write};
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use std::net::{Ipv4Addr, TcpListener, TcpStream};
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use std::path::PathBuf;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use std::time::Duration;

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const RELAUNCH_SIGNAL: &[u8] = b"show";
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
/// Enough for the paths of many files.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const MAX_MESSAGE_SIZE: u64 = 1024 * 1024;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const RELAUNCH_PORT_FILE: &str = "relaunch.port";
#[cfg(target_os = "macos")]
const SINGLE_INSTANCE_FILE: &str = "single-instance.lock";

/// What the user opened while another version was running. A file rather than a message, as any
/// user of the computer can send one, and this names a program to start.
const OPENED_VERSION_FILE: &str = "relaunch.version";

/// Held while this is the only instance of the app.
static INSTANCE: std::sync::Mutex<Option<single_instance::SingleInstance>> =
    std::sync::Mutex::new(None);

pub(crate) fn hold(instance: single_instance::SingleInstance) {
    *INSTANCE.lock().unwrap() = Some(instance);
}

/// Lets another instance take over. On Linux a program started from this one would
/// otherwise inherit the lock, and mistake itself for the running instance.
pub(crate) fn release() {
    INSTANCE.lock().unwrap().take();
}

/// Another version of the app than the one that is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OtherVersion {
    pub version: String,
    pub program: PathBuf,
}

fn encode_version(version: &str, program: &std::path::Path) -> String {
    format!("{version}\n{}", program.display())
}

fn decode_version(contents: &str) -> Option<OtherVersion> {
    let (version, program) = contents.split_once('\n')?;
    Some(OtherVersion {
        version: version.to_string(),
        program: program.into(),
    })
}

fn opened_version_path() -> PathBuf {
    crate::defaults::get_data_path().join(OPENED_VERSION_FILE)
}

/// Tells the running instance which version this is, before this one exits.
pub(crate) fn leave_version() {
    if let Some(program) = crate::self_update::running_program() {
        let contents = encode_version(env!("CARGO_PKG_VERSION"), &program);
        if let Err(e) = std::fs::write(opened_version_path(), contents) {
            log::warn!("Failed to say which version was opened: {e}");
        }
    }
}

pub(crate) fn forget_opened_version() {
    std::fs::remove_file(opened_version_path()).ok();
}

/// The other version that the user just opened, if that is why this one was called.
pub(crate) fn take_other_version() -> Option<OtherVersion> {
    let opened = std::fs::read_to_string(opened_version_path()).ok();
    forget_opened_version();
    opened
        .and_then(|contents| decode_version(&contents))
        // macOS only brings this instance back when the app was replaced where it was.
        .or_else(crate::self_update::version_on_disk)
        .filter(|other| other.version != env!("CARGO_PKG_VERSION"))
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn relaunch_port_path() -> std::path::PathBuf {
    crate::defaults::get_data_path().join(RELAUNCH_PORT_FILE)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn single_instance_key() -> String {
    crate::APP_NAME.to_string()
}

#[cfg(target_os = "macos")]
pub(crate) fn single_instance_key() -> String {
    crate::defaults::get_data_path()
        .join(SINGLE_INSTANCE_FILE)
        .to_string_lossy()
        .into_owned()
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) fn notify_running_instance(files: &[PathBuf]) -> Result<(), String> {
    const ATTEMPTS: u32 = 10;

    let message = encode_message(files);
    let mut attempt = 1;
    loop {
        match send_message(&message) {
            // Opening several files at once starts one process for each, and the first
            // may still be starting up.
            Err(_) if attempt < ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(300));
            }
            result => return result,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn send_message(message: &[u8]) -> Result<(), String> {
    let port_contents =
        std::fs::read_to_string(relaunch_port_path()).map_err(|e| format!("read port: {e}"))?;
    let port: u16 = port_contents
        .trim()
        .parse()
        .map_err(|e| format!("parse port: {e}"))?;

    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|e| format!("connect: {e}"))?;
    stream
        .write_all(message)
        .map_err(|e| format!("send signal: {e}"))
}

/// The signal, then each path after a NUL, which no path contains.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn encode_message(files: &[PathBuf]) -> Vec<u8> {
    let mut message = RELAUNCH_SIGNAL.to_vec();
    for file in files {
        message.push(0);
        message.extend_from_slice(file.to_string_lossy().as_bytes());
    }
    message
}

/// `None` when the message is not from another instance of the app.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn decode_message(message: &[u8]) -> Option<Vec<PathBuf>> {
    let message = std::str::from_utf8(message).ok()?;
    let mut parts = message.split('\0');
    (parts.next()?.as_bytes() == RELAUNCH_SIGNAL).then(|| parts.map(PathBuf::from).collect())
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) fn start_listener<F>(on_relaunch: F) -> Result<(), String>
where
    F: Fn(Vec<PathBuf>) + Send + Sync + 'static,
{
    let listener =
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| format!("bind listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("resolve listener addr: {e}"))?
        .port();

    std::fs::write(relaunch_port_path(), port.to_string())
        .map_err(|e| format!("write port: {e}"))?;

    let on_relaunch = std::sync::Arc::new(on_relaunch);
    std::thread::spawn(move || {
        for incoming in listener.incoming() {
            match incoming {
                Ok(stream) => {
                    // A client that never closes must not block the next one.
                    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
                    let mut message = Vec::new();
                    match stream.take(MAX_MESSAGE_SIZE).read_to_end(&mut message) {
                        Ok(_) => {
                            if let Some(files) = decode_message(&message) {
                                on_relaunch(files);
                            }
                        }
                        Err(err) => log::warn!("Failed to read relaunch signal: {err}"),
                    }
                }
                Err(err) => {
                    log::warn!("Relaunch listener stopped: {err}");
                    break;
                }
            }
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_opened_version_is_read_back() {
        let program = PathBuf::from("/Volumes/My disk/Ympactor.app/Contents/MacOS/Ympactor");
        assert_eq!(
            decode_version(&encode_version("9.0.0", &program)),
            Some(OtherVersion { version: "9.0.0".to_string(), program })
        );
        assert_eq!(decode_version(""), None);
    }

    #[test]
    fn messages_carry_the_files_to_open() {
        let files = vec![PathBuf::from("/tmp/My app.ipa"), PathBuf::from("/tmp/b.ipa")];
        assert_eq!(decode_message(&encode_message(&files)), Some(files));
        assert_eq!(decode_message(&encode_message(&[])), Some(Vec::new()));
        assert_eq!(decode_message(b"GET / HTTP/1.1"), None);
    }
}
