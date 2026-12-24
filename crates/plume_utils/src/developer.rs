//! Developer features of a device: disk image, JIT, screenshots and logs.

use std::cell::RefCell;
use std::pin::pin;
use std::time::Duration;

use futures::future::{Either, select};
use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::debug_proxy::DebugProxyClient;
use idevice::dvt::process_control::ProcessControlClient;
use idevice::dvt::remote_server::RemoteServerClient;
use idevice::dvt::screenshot::ScreenshotClient;
use idevice::lockdown::LockdownClient;
use idevice::mobile_image_mounter::ImageMounter;
use idevice::provider::IdeviceProvider;
use idevice::rsd::RsdHandshake;
use idevice::screenshotr::ScreenshotService;
use idevice::syslog_relay::SyslogRelayClient;
use idevice::tcp::handle::AdapterHandle;
use idevice::{Idevice, IdeviceError, IdeviceService, ReadWrite, RsdService};

use crate::device::DeviceProvider;
use crate::{Device, Error};

const DEVELOPER_LABEL: &str = "plume_developer";

#[derive(Debug, Clone, PartialEq)]
pub struct DeveloperStatus {
    /// Major and minor iOS version.
    pub version: (u32, u32),
    /// `None` before iOS 16, which has no such setting.
    pub developer_mode: Option<bool>,
    pub image_mounted: bool,
}

/// Apple's image with the services that screenshots and JIT rely on.
pub enum DeveloperImage {
    /// Up to iOS 16.
    Signed { image: Vec<u8>, signature: Vec<u8> },
    /// From iOS 17, signed by Apple for one device when it is mounted.
    Personalized {
        image: Vec<u8>,
        build_manifest: Vec<u8>,
        trust_cache: Vec<u8>,
    },
}

/// `debugserver` over lockdown, up to iOS 16.
struct LegacyDebugServer(DebugProxyClient<Box<dyn ReadWrite>>);

impl IdeviceService for LegacyDebugServer {
    fn service_name() -> std::borrow::Cow<'static, str> {
        "com.apple.debugserver.DVTSecureSocketProxy".into()
    }

    async fn from_stream(idevice: Idevice) -> Result<Self, IdeviceError> {
        let socket = idevice
            .get_socket()
            .ok_or(IdeviceError::NoEstablishedConnection)?;
        Ok(Self(DebugProxyClient::new(socket)))
    }
}

impl Device {
    pub async fn developer_status(&self) -> Result<DeveloperStatus, Error> {
        let provider = self.provider(DEVELOPER_LABEL)?;
        let version = ios_version(&provider).await?;
        let mut mounter = ImageMounter::connect(&provider).await?;
        let image_mounted = match mounter.lookup_image(image_type(version)).await {
            Ok(_) => true,
            Err(IdeviceError::NotFound) => false,
            Err(e) => return Err(e.into()),
        };
        let developer_mode = if version.0 >= 16 {
            Some(mounter.query_developer_mode_status().await?)
        } else {
            None
        };
        Ok(DeveloperStatus {
            version,
            developer_mode,
            image_mounted,
        })
    }

    pub async fn mount_developer_image(&self, image: DeveloperImage) -> Result<(), Error> {
        let provider = self.provider(DEVELOPER_LABEL)?;
        let mut mounter = ImageMounter::connect(&provider).await?;
        match image {
            DeveloperImage::Signed { image, signature } => {
                mounter.mount_developer(&image, signature).await?;
            }
            DeveloperImage::Personalized {
                image,
                build_manifest,
                trust_cache,
            } => {
                let mut lockdown = LockdownClient::connect(&provider).await?;
                lockdown
                    .start_session(&provider.get_pairing_file().await?)
                    .await?;
                let chip_id = lockdown
                    .get_value(Some("UniqueChipID"), None)
                    .await?
                    .as_unsigned_integer()
                    .ok_or_else(|| Error::Other("The device has no chip ID".to_string()))?;
                mounter
                    .mount_personalized(
                        &provider,
                        image,
                        trust_cache,
                        &build_manifest,
                        None,
                        chip_id,
                    )
                    .await?;
            }
        }
        Ok(())
    }

    /// A PNG, or a TIFF from older versions of iOS.
    pub async fn screenshot(&self) -> Result<Vec<u8>, Error> {
        let provider = self.provider(DEVELOPER_LABEL)?;
        if ios_version(&provider).await?.0 < 17 {
            let mut service = ScreenshotService::connect(&provider).await?;
            return Ok(service.take_screenshot().await?);
        }
        let (mut adapter, mut handshake) = open_tunnel(&provider).await?;
        let mut server = RemoteServerClient::connect_rsd(&mut adapter, &mut handshake).await?;
        server.read_message(0).await?;
        let mut client = ScreenshotClient::new(&mut server).await?;
        Ok(client.take_screenshot().await?)
    }

    /// Starts an app with a debugger attached for a moment, which lets it run generated code
    /// until it quits. The app must be signed for development.
    pub async fn enable_jit(&self, bundle_id: &str) -> Result<(), Error> {
        let provider = self.provider(DEVELOPER_LABEL)?;
        if ios_version(&provider).await?.0 < 17 {
            let mut server = RemoteServerClient::connect(&provider).await?;
            let mut debugger = LegacyDebugServer::connect(&provider).await?.0;
            return launch_with_debugger(&mut server, &mut debugger, bundle_id).await;
        }
        let (mut adapter, mut handshake) = open_tunnel(&provider).await?;
        let mut server = RemoteServerClient::connect_rsd(&mut adapter, &mut handshake).await?;
        let mut debugger = DebugProxyClient::connect_rsd(&mut adapter, &mut handshake).await?;
        launch_with_debugger(&mut server, &mut debugger, bundle_id).await
    }

    /// Passes on the device's log in batches, until `on_lines` returns false.
    /// It is also called without lines, so that it can stop while the device is quiet.
    pub async fn stream_logs(
        &self,
        mut on_lines: impl FnMut(Vec<String>) -> bool,
    ) -> Result<(), Error> {
        let provider = self.provider(DEVELOPER_LABEL)?;
        let mut client = SyslogRelayClient::connect(&provider).await?;
        let pending = RefCell::new(Vec::new());
        // Two loops, because a read that is cancelled halfway loses part of a line.
        let read = pin!(async {
            loop {
                match client.next().await {
                    Ok(line) => pending.borrow_mut().push(clean_log_line(&line)),
                    Err(e) => return Error::from(e),
                }
            }
        });
        let send = pin!(async {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if !on_lines(pending.take()) {
                    return;
                }
            }
        });
        match select(read, send).await {
            Either::Left((error, _)) => Err(error),
            Either::Right(_) => Ok(()),
        }
    }
}

async fn ios_version(provider: &DeviceProvider) -> Result<(u32, u32), Error> {
    let mut lockdown = LockdownClient::connect(provider).await?;
    let version = lockdown.get_value(Some("ProductVersion"), None).await?;
    version
        .as_string()
        .and_then(parse_version)
        .ok_or_else(|| Error::Other("The device has no iOS version".to_string()))
}

fn parse_version(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.').map(|part| part.parse().ok());
    Some((parts.next()??, parts.next().flatten().unwrap_or(0)))
}

fn image_type(version: (u32, u32)) -> &'static str {
    if version.0 < 17 {
        "Developer"
    } else {
        "Personalized"
    }
}

/// From iOS 17 the developer services are only reachable through a tunnel.
async fn open_tunnel(
    provider: &DeviceProvider,
) -> Result<(AdapterHandle, RsdHandshake), Error> {
    let proxy = CoreDeviceProxy::connect(provider)
        .await
        .map_err(|e| match e {
            IdeviceError::UnknownErrorType(kind) if kind == "InvalidService" => {
                Error::Other("iOS 17.0 to 17.3 is not supported, iOS 17.4 or later is".to_string())
            }
            e => e.into(),
        })?;
    let port = proxy.tunnel_info().server_rsd_port;
    let mut adapter = proxy.create_software_tunnel()?.to_async_handle();
    let stream = adapter.connect(port).await?;
    let handshake = RsdHandshake::new(stream).await?;
    Ok((adapter, handshake))
}

async fn launch_with_debugger(
    server: &mut RemoteServerClient<Box<dyn ReadWrite>>,
    debugger: &mut DebugProxyClient<Box<dyn ReadWrite>>,
    bundle_id: &str,
) -> Result<(), Error> {
    server.read_message(0).await?;
    let mut processes = ProcessControlClient::new(server).await?;
    let pid = processes
        .launch_app(bundle_id, None, None, true, true)
        .await?;
    let result = attach_and_detach(debugger, pid).await;
    if result.is_err() {
        // It would otherwise stay suspended on a blank screen.
        processes.kill_app(pid).await.ok();
    }
    result
}

async fn attach_and_detach(
    debugger: &mut DebugProxyClient<Box<dyn ReadWrite>>,
    pid: u64,
) -> Result<(), Error> {
    let reply = debugger
        .send_command(format!("vAttach;{pid:x}").into())
        .await?;
    // A stop reply; anything else means that the process was not attached.
    if !reply.as_deref().is_some_and(|r| r.starts_with(['T', 'S'])) {
        return Err(Error::Other(format!(
            "The debugger could not attach: {}",
            reply.unwrap_or_default()
        )));
    }
    // The debug server may hang up as soon as it has detached, so a lost connection is fine.
    match debugger.send_command("D".into()).await {
        Ok(Some(reply)) if reply != "OK" => Err(Error::Other(format!(
            "The debugger could not detach: {reply}"
        ))),
        _ => Ok(()),
    }
}

fn clean_log_line(line: &str) -> String {
    line.trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn versions_may_lack_a_minor_part() {
        assert_eq!(parse_version("16.7.2"), Some((16, 7)));
        assert_eq!(parse_version("26"), Some((26, 0)));
        assert_eq!(parse_version("beta"), None);
    }

    #[test]
    fn log_lines_lose_their_terminators() {
        assert_eq!(clean_log_line("\0Dec 1 app: hi\n\0"), "Dec 1 app: hi");
    }

    /// Runs the attach sequence against a debugserver that gives these replies.
    /// With `hangs_up`, it closes the connection right after its last reply.
    fn attach(
        replies: &'static [&'static str],
        hangs_up: bool,
    ) -> (Result<(), Error>, String) {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (client, mut server) = tokio::io::duplex(4096);
            let server = tokio::spawn(async move {
                let mut received = String::new();
                for reply in replies {
                    let mut buffer = [0; 256];
                    // The previous reply's acknowledgement may arrive on its own.
                    while !received.ends_with(|c: char| c.is_ascii_hexdigit())
                        || !received.contains('$')
                    {
                        let n = server.read(&mut buffer).await.unwrap();
                        received.push_str(std::str::from_utf8(&buffer[..n]).unwrap());
                    }
                    received.push('|');
                    server
                        .write_all(format!("+${reply}#00").as_bytes())
                        .await
                        .unwrap();
                }
                if !hangs_up {
                    // Reads until the client leaves.
                    server.read_to_string(&mut received).await.unwrap();
                }
                received
            });
            let mut debugger = DebugProxyClient::new(Box::new(client) as Box<dyn ReadWrite>);
            let result = attach_and_detach(&mut debugger, 0x1f4).await;
            drop(debugger);
            (result, server.await.unwrap())
        })
    }

    #[test]
    fn jit_attaches_then_detaches() {
        let (result, received) = attach(&["T11thread:1;", "OK"], false);
        result.unwrap();
        assert!(received.starts_with("$vAttach;1f4#"), "{received}");
        assert!(received.contains("$D#44"), "{received}");
    }

    #[test]
    fn jit_survives_a_server_that_hangs_up_after_detaching() {
        let (result, _) = attach(&["T11thread:1;", "OK"], true);
        result.unwrap();
    }

    #[test]
    fn jit_reports_a_refused_attach() {
        let (result, _) = attach(&["E01"], false);
        assert!(result.unwrap_err().to_string().contains("E01"));
    }
}
