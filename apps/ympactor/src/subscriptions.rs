use iced::{Subscription, window};
use idevice::usbmuxd::{Connection, UsbmuxdConnection, UsbmuxdDevice, UsbmuxdListenEvent};
use rust_i18n::t;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use tray_icon::{TrayIconEvent, menu::MenuEvent};

use crate::{
    defaults::get_data_path,
    screen::{Message, general},
};
use plume_utils::{Bundle, Device, InstallProgress, PlistInfoTrait};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallStep {
    Prepare,
    VerifyAccount,
    RegisterDevice,
    Extract,
    Sign,
    Send,
    Install,
    Export,
    SaveForRefresh,
}

impl InstallStep {
    /// The step and the overall percentage while the app goes to the device.
    /// While it is sent, also the bytes per second.
    pub(crate) fn of(progress: InstallProgress) -> (Self, i32, Option<u64>) {
        match progress {
            InstallProgress::Sending {
                percent,
                bytes_per_second,
            } => (Self::Send, 70 + percent * 15 / 100, Some(bytes_per_second)),
            InstallProgress::Installing(percent) => (Self::Install, 85 + percent / 10, None),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum InstallEvent {
    /// The overall percentage, and the bytes per second while the app is sent.
    Step(InstallStep, i32, Option<u64>),
    Done(InstallOutcome),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) enum InstallOutcome {
    Installed,
    Exported(std::path::PathBuf),
    /// By the user, from the page or from the dialog that asks where to save.
    Cancelled,
}

/// Runs device or network work on its own thread and runtime: its futures are not `Send`
/// and must not block the window.
pub(crate) fn run_in_background<T, M, F>(
    work: impl FnOnce() -> F + Send + 'static,
    done: impl FnOnce(Result<T, String>) -> M + Send + 'static,
) -> iced::Task<M>
where
    T: Send + 'static,
    M: Send + 'static,
    F: Future<Output = Result<T, String>>,
{
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
            .and_then(|rt| rt.block_on(work()));
        let _ = tx.send(result);
    });
    iced::Task::perform(
        async move {
            rx.await
                .unwrap_or_else(|_| Err(t!("utilities_error_receive_result").to_string()))
        },
        done,
    )
}

pub(crate) fn device_listener() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(
            100,
            |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                use iced::futures::{SinkExt, StreamExt};
                let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<Message>();

                std::thread::spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();

                    rt.block_on(async move {
                        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                        {
                            if let Some(mac_udid) = plume_gestalt::get_udid() {
                                let _ = tx.unbounded_send(Message::DeviceConnected(Device {
                                    name: t!("device_this_mac").to_string(),
                                    udid: mac_udid,
                                    device_id: u32::MAX,
                                    usbmuxd_device: None,
                                    wifi_address: None,
                                    remote_address: None,
                                    is_mac: true,
                                }));
                            }
                        }

                        tokio::spawn(crate::wifi::watch(tx.clone()));
                        tokio::spawn(crate::remote::watch(tx.clone()));

                        // usbmuxd may be missing at launch or restart later, so keep trying.
                        let mut known = HashMap::new();
                        loop {
                            if let Err(e) = watch_devices(&tx, &mut known).await {
                                log::debug!("Lost the usbmuxd connection: {e}");
                            }
                            for (id, report) in known.drain() {
                                report.abort();
                                let _ = tx.unbounded_send(Message::DeviceDisconnected(id));
                            }
                            if tx.is_closed() {
                                return;
                            }
                            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        }
                    });
                });

                while let Some(message) = rx.next().await {
                    let _ = output.send(message).await;
                }
            },
        )
    })
}

/// Reports device changes until the usbmuxd connection fails. `known` holds the connected
/// devices, by ID, with the task that reports each of them.
async fn watch_devices(
    tx: &iced::futures::channel::mpsc::UnboundedSender<Message>,
    known: &mut HashMap<u32, tokio::task::JoinHandle<()>>,
) -> Result<(), idevice::IdeviceError> {
    use iced::futures::StreamExt;

    let mut muxer = UsbmuxdConnection::default().await?;
    // Listening starts by replaying the devices that are already connected.
    let mut stream = muxer.listen().await?;
    while let Some(event) = stream.next().await {
        match event? {
            // In its own task: a device that does not answer must not hide the others.
            UsbmuxdListenEvent::Connected(dev) => {
                crate::wifi::remember_devices([dev.udid.clone()]);
                known
                    .entry(dev.device_id)
                    .or_insert_with(|| tokio::spawn(report_device(dev, tx.clone())));
            }
            UsbmuxdListenEvent::Disconnected(id) => {
                if let Some(report) = known.remove(&id) {
                    report.abort();
                }
                let _ = tx.unbounded_send(Message::DeviceDisconnected(id));
                // It may have been paired since, or be ours to follow on Wi-Fi now.
                crate::wifi::remember_devices([]);
            }
        }
    }
    Ok(())
}

/// Reports a device once it answers. usbmuxd announces a phone on Wi-Fi only once, even if it
/// is asleep, so keep asking until it wakes up.
async fn report_device(
    dev: UsbmuxdDevice,
    tx: iced::futures::channel::mpsc::UnboundedSender<Message>,
) {
    let is_wifi = matches!(dev.connection_type, Connection::Network(_));
    loop {
        let device = Device::new(dev.clone()).await;
        if !is_wifi {
            let _ = tx.unbounded_send(Message::DeviceConnected(device.clone()));
            // Ensure already-paired USB devices can also be reached over Wi-Fi for refreshes.
            if let Err(e) = device.enable_wifi().await {
                log::debug!("Can't enable Wi-Fi for {}: {e}", device.udid);
            }
            return;
        }
        if !device.name.is_empty() {
            return crate::wifi::report(device, &tx).await;
        }
        log::debug!("{} is on Wi-Fi but does not answer yet", dev.udid);
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

pub(crate) fn tray_subscription() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(
            100,
            |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                use iced::futures::{SinkExt, StreamExt};
                let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<Message>();

                let menu_tx = tx.clone();
                std::thread::spawn(move || {
                    while let Ok(event) = MenuEvent::receiver().recv() {
                        if menu_tx
                            .unbounded_send(Message::TrayMenuClicked(event.id))
                            .is_err()
                        {
                            break;
                        }
                    }
                });

                // GTK has no event loop of its own here, so it needs a regular tick.
                #[cfg(target_os = "linux")]
                {
                    let gtk_tx = tx.clone();
                    std::thread::spawn(move || {
                        while gtk_tx.unbounded_send(Message::GtkTick).is_ok() {
                            std::thread::sleep(std::time::Duration::from_millis(32));
                        }
                    });
                }

                std::thread::spawn(move || {
                    while let Ok(event) = TrayIconEvent::receiver().recv() {
                        if let TrayIconEvent::DoubleClick {
                            button: tray_icon::MouseButton::Left,
                            ..
                        } = event
                            && tx.unbounded_send(Message::TrayIconClicked).is_err()
                        {
                            break;
                        }
                    }
                });

                while let Some(message) = rx.next().await {
                    let _ = output.send(message).await;
                }
            },
        )
    })
}

/// Polls for the app being reactivated (Dock, Finder, Spotlight) while it has no window.
#[cfg(target_os = "macos")]
pub(crate) fn macos_activation_subscription() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(
            1,
            |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                use iced::futures::{SinkExt, StreamExt};
                let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<Message>();

                std::thread::spawn(move || {
                    while tx.unbounded_send(Message::MacOsActivationTick).is_ok() {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                    }
                });

                while let Some(message) = rx.next().await {
                    let _ = output.send(message).await;
                }
            },
        )
    })
}

pub(crate) fn refreshes_subscription() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(
            10,
            |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                use iced::futures::SinkExt;
                let mut refreshes = crate::refresh::watch_refreshes();
                // One may have started already.
                refreshes.mark_changed();
                while refreshes.changed().await.is_ok() {
                    let list = refreshes.borrow_and_update().clone();
                    let _ = output.send(Message::RefreshesChanged(list)).await;
                }
            },
        )
    })
}

pub(crate) fn tray_menu_refresh_subscription() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(
            10,
            |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                use iced::futures::{SinkExt, StreamExt};
                let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<Message>();

                std::thread::spawn(move || {
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(30));
                        let _ = tx.unbounded_send(Message::UpdateTrayMenu);
                    }
                });

                while let Some(message) = rx.next().await {
                    let _ = output.send(message).await;
                }
            },
        )
    })
}

pub(crate) fn certificate_reset_subscription() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(
            10,
            |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                use iced::futures::{SinkExt, StreamExt};
                let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<Message>();

                std::thread::spawn(move || {
                    while let Some(request) = crate::certificate_reset::wait_for_request() {
                        let _ = tx.unbounded_send(Message::CertificateResetRequested(request));
                    }
                });

                while let Some(message) = rx.next().await {
                    let _ = output.send(message).await;
                }
            },
        )
    })
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) fn relaunch_subscription() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(
            10,
            |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                use iced::futures::{SinkExt, StreamExt};
                let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<Message>();

                if let Err(err) = crate::relaunch::start_listener({
                    let tx = tx.clone();
                    move |files| {
                        let _ = tx.unbounded_send(Message::RelaunchRequested(files));
                    }
                }) {
                    log::warn!("Failed to start relaunch listener: {err}");
                }

                while let Some(message) = rx.next().await {
                    let _ = output.send(message).await;
                }
            },
        )
    })
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub(crate) fn relaunch_subscription() -> Subscription<Message> {
    Subscription::none()
}

pub(crate) fn file_hover_subscription() -> Subscription<Message> {
    

    window::events().filter_map(|(_id, event)| match event {
        window::Event::FileHovered(_) => Some(Message::MainScreen(general::Message::FilesHovered)),
        window::Event::FilesHoveredLeft => {
            Some(Message::MainScreen(general::Message::FilesHoveredLeft))
        }
        window::Event::FileDropped(path) => {
            Some(Message::MainScreen(general::Message::FilesDropped(vec![
                path,
            ])))
        }
        _ => None,
    })
}

pub(crate) fn installation_progress_listener(
    progress_rx: Option<Arc<std::sync::Mutex<std::sync::mpsc::Receiver<InstallEvent>>>>,
) -> Subscription<InstallEvent> {
    match progress_rx {
        Some(rx) => {
            struct State {
                rx: Arc<std::sync::Mutex<std::sync::mpsc::Receiver<InstallEvent>>>,
            }

            impl std::hash::Hash for State {
                fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                    Arc::as_ptr(&self.rx).hash(state);
                }
            }

            let state = State { rx };
            Subscription::run_with(state, |state| {
                let rx = state.rx.clone();
                iced::stream::channel(
                    100,
                    move |mut output: iced::futures::channel::mpsc::Sender<InstallEvent>| async move {
                        use iced::futures::{SinkExt, StreamExt};

                        let (tx, mut rx_stream) =
                            iced::futures::channel::mpsc::unbounded::<InstallEvent>();

                        let rx_thread = rx.clone();
                        std::thread::spawn(move || {
                            let Ok(events) = rx_thread.lock() else {
                                return;
                            };
                            // Ends when the install finishes and drops its sender.
                            while let Ok(event) = events.recv() {
                                if tx.unbounded_send(event).is_err() {
                                    break;
                                }
                            }
                        });

                        while let Some(message) = rx_stream.next().await {
                            let _ = output.send(message).await;
                        }
                    },
                )
            })
        }
        None => Subscription::none(),
    }
}

/// An app that was signed but did not reach its device, which another attempt only has to send.
struct Unsent {
    request: SigningRequest,
    bundle: Bundle,
    options: plume_utils::SignerOptions,
    certificate_serial: Option<String>,
}

/// What an app is signed for.
#[derive(Clone, PartialEq)]
struct SigningRequest {
    udid: Option<String>,
    /// Email and team.
    account: Option<(String, String)>,
    options: plume_utils::SignerOptions,
}

/// By the folder of the package. Signing it for something else replaces the signed app.
static UNSENT: LazyLock<Mutex<HashMap<PathBuf, Unsent>>> = LazyLock::new(Mutex::default);

fn take_unsent(stage_dir: &Path, request: &SigningRequest) -> Option<Unsent> {
    let unsent = UNSENT.lock().ok()?.remove(stage_dir)?;
    (unsent.request == *request && unsent.bundle.bundle_dir().exists()).then_some(unsent)
}

pub(crate) fn own_certificate_dir() -> std::path::PathBuf {
    get_data_path().join("keys").join("own")
}

pub(crate) fn own_certificate_error(error: plume_core::Error) -> String {
    use plume_core::Error;
    match error {
        Error::CertificatePassword => t!("certificate_wrong_password").to_string(),
        Error::CertificateNotInProfile => t!("certificate_not_in_profile").to_string(),
        Error::CertificateExpired => t!("certificate_expired").to_string(),
        error => error.to_string(),
    }
}

/// The error is in the language of the app when the user can do something about it.
pub(crate) fn session_token(account: &plume_store::GsaAccount) -> Result<String, String> {
    account.xcode_gs_token().map_err(|e| match e {
        plume_core::Error::SessionReplaced(_) => t!("login_session_replaced").to_string(),
        e => e.to_string(),
    })
}

pub(crate) async fn run_installation(
    package: &plume_utils::Package,
    device: Option<&Device>,
    options: &plume_utils::SignerOptions,
    account: Option<&plume_store::GsaAccount>,
    tx: &std::sync::mpsc::Sender<InstallEvent>,
) -> Result<InstallOutcome, String> {
    use plume_core::{CertificateIdentity, developer::DeveloperSession, own_certificate};
    use plume_utils::{Signer, SignerInstallMode, SignerMode};

    if device.is_none() && options.install_mode == SignerInstallMode::Install {
        return Err(t!("install_error_no_device").to_string());
    }
    let request = SigningRequest {
        udid: device.map(|d| d.udid.clone()),
        account: account.map(|a| (a.email().clone(), a.team_id().clone())),
        options: options.clone(),
    };
    let unsent = take_unsent(package.stage_dir(), &request);
    let _awake = match device {
        Some(device) => device.keep_awake().await,
        None => None,
    };

    let package_file: Bundle;
    let mut certificate_serial = None;
    // Signing fills in the bundle ID; keep the options as the user chose them too.
    let requested_options = options;
    let mut options = options.clone();
    let send_step = |step: InstallStep, percent: i32| {
        let _ = tx.send(InstallEvent::Step(step, percent, None));
    };

    send_step(InstallStep::Prepare, 10);

    match (options.mode, unsent) {
        (_, Some(unsent)) => {
            log::info!("Sending the app that was signed before");
            // Shown as done.
            use InstallStep::{Extract, RegisterDevice, Sign, VerifyAccount};
            for step in [VerifyAccount, RegisterDevice, Extract, Sign] {
                send_step(step, 70);
            }
            options = unsent.options;
            certificate_serial = unsent.certificate_serial;
            package_file = unsent.bundle;
        }
        (SignerMode::Pem, None) => {
            let Some(account) = account else {
                return Err(t!("install_error_gsa_required").to_string());
            };

            send_step(InstallStep::VerifyAccount, 20);

            let session = DeveloperSession::new(
                account.adsid().clone(),
                session_token(account)?,
                plume_store::anisette_configuration(),
            )
            .await
            .map_err(|e| e.to_string())?;

            let teams_response = session.qh_list_teams().await.map_err(|e| e.to_string())?;

            if teams_response.teams.is_empty() {
                return Err(t!("install_error_no_teams").to_string());
            }

            let team_id = account.team_id();

            if !team_id.is_empty() && !teams_response.teams.iter().any(|t| &t.team_id == team_id) {
                return Err(
                    t!("install_error_team_not_found", team = team_id.to_string()).to_string(),
                );
            }

            let team_id = if team_id.is_empty() {
                &teams_response.teams[0].team_id
            } else {
                team_id
            };

            let mut on_certificate_reset = || crate::certificate_reset::confirm();
            let identity = CertificateIdentity::new_with_session(
                &session,
                crate::defaults::get_data_path(),
                None,
                team_id,
                false,
                Some(&mut on_certificate_reset),
            )
            .await
            .map_err(|e| e.to_string())?;

            send_step(InstallStep::RegisterDevice, 30);

            if let Some(dev) = &device {
                session
                    .qh_ensure_device(team_id, &dev.name, &dev.udid)
                    .await
                    .map_err(|e| e.to_string())?;
            }

            send_step(InstallStep::Extract, 50);

            certificate_serial = identity.serial_number.clone();
            let mut signer = Signer::new(Some(identity), options.clone());

            let bundle = package.get_package_bundle().map_err(|e| e.to_string())?;

            send_step(InstallStep::Sign, 70);

            signer
                .modify_bundle(&bundle, &Some(team_id.clone()))
                .await
                .map_err(|e| e.to_string())?;
            signer
                .register_bundle(&bundle, &session, team_id, false)
                .await
                .map_err(|e| e.to_string())?;
            signer
                .sign_bundle(&bundle)
                .await
                .map_err(|e| e.to_string())?;

            options = signer.options.clone();
            package_file = bundle;
        }
        (SignerMode::Adhoc | SignerMode::Certificate | SignerMode::None, None) => {
            send_step(InstallStep::Extract, 50);

            let mut signer = Signer::new(None, options.clone());
            if options.mode == SignerMode::Certificate {
                let (identity, profile) = own_certificate::load(&own_certificate_dir())
                    .map_err(own_certificate_error)?
                    .ok_or_else(|| t!("install_error_no_certificate").to_string())?;
                signer = Signer::new(Some(identity), options.clone());
                signer.provisioning_files.push(profile);
            }

            let bundle = package.get_package_bundle().map_err(|e| e.to_string())?;

            if options.mode != SignerMode::None {
                send_step(InstallStep::Sign, 70);
            }

            signer
                .modify_bundle(&bundle, &None)
                .await
                .map_err(|e| e.to_string())?;
            signer
                .sign_bundle(&bundle)
                .await
                .map_err(|e| e.to_string())?;

            options = signer.options.clone();
            package_file = bundle;
        }
    }

    let outcome: InstallOutcome;

    match options.install_mode {
        SignerInstallMode::Install => {
            if let Some(dev) = &device {
                send_step(InstallStep::Send, 70);

                if !dev.is_mac {
                    let tx_clone = tx.clone();
                    let sent = dev.install_app(package_file.bundle_dir(), move |progress| {
                        let tx = tx_clone.clone();
                        // Some libraries expect this future to be processed.
                        // We ensure it sends and resolves immediately.
                        Box::pin(async move {
                            let (step, percent, speed) = InstallStep::of(progress);
                            let _ = tx.send(InstallEvent::Step(step, percent, speed));
                        })
                    })
                    .await;
                    if let Err(e) = sent {
                        if e.is_connection_lost()
                            && let Ok(mut unsent) = UNSENT.lock()
                        {
                            let signed = Unsent {
                                request,
                                bundle: package_file,
                                options,
                                certificate_serial,
                            };
                            unsent.insert(package.stage_dir().to_path_buf(), signed);
                        }
                        return Err(t!("install_error_install", error = e.to_string()).to_string());
                    }

                    if options.app.supports_pairing_file()
                        && let (Some(custom_identifier), Some(pairing_file_bundle_path)) = (
                            options.custom_identifier.as_ref(),
                            options.app.pairing_file_path(),
                        ) {
                            if let Err(e) = dev
                                .install_pairing_record(
                                    custom_identifier,
                                    pairing_file_bundle_path,
                                )
                                .await
                            {
                                log::warn!("Failed to install the pairing file: {e}");
                            }
                        }
                } else {
                    send_step(InstallStep::Install, 90);

                    plume_utils::install_app_mac(package_file.bundle_dir())
                        .await
                        .map_err(|e| e.to_string())?;
                }
            } else {
                return Err(t!("install_error_no_device").to_string());
            }
            outcome = InstallOutcome::Installed;
        }
        SignerInstallMode::Export => {
            send_step(InstallStep::Export, 90);

            let archive_path = package
                .get_archive_based_on_path(package_file.bundle_dir())
                .map_err(|e| e.to_string())?;

            let file = rfd::AsyncFileDialog::new()
                .set_title(t!("install_save_package_as"))
                .set_file_name(
                    archive_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("package.ipa"),
                )
                .save_file()
                .await;

            match file {
                Some(save_path) => {
                    tokio::fs::copy(&archive_path, save_path.path())
                        .await
                        .map_err(|e| e.to_string())?;
                    outcome = InstallOutcome::Exported(save_path.path().to_path_buf());
                }
                None => {
                    outcome = InstallOutcome::Cancelled;
                }
            }
        }
    }

    // Exports and cancelled exports have no installed app to keep alive.
    if options.refresh
        && options.mode == SignerMode::Pem
        && matches!(outcome, InstallOutcome::Installed)
        && let (Some(dev), Some(account)) = (device, account)
    {
        send_step(InstallStep::SaveForRefresh, 95);

        let original_name = package_file
            .bundle_dir()
            .file_name()
            .unwrap()
            .to_string_lossy();
        let uuid = uuid::Uuid::new_v4();
        let dest_name = if let Some(dot_pos) = original_name.rfind('.') {
            let (name, ext) = original_name.split_at(dot_pos);
            format!("{}-{}{}", name, uuid, ext)
        } else {
            format!("{}-{}", original_name, uuid)
        };
        let copy_path = get_data_path().join("refresh_store").join(dest_name);

        let saved = save_for_refresh(
            &package_file,
            &copy_path,
            dev,
            account,
            requested_options,
            certificate_serial,
        )
        .await;
        if saved.is_err() {
            tokio::fs::remove_dir_all(&copy_path).await.ok();
        }
        saved?;
    } else if matches!(outcome, InstallOutcome::Installed)
        && let (Some(dev), Some(bundle_id)) = (device, package_file.get_bundle_identifier())
        // A refresh would put the version installed before this one back.
        && let Err(e) = crate::refresh::forget_app(&dev.udid, &bundle_id)
    {
        log::warn!("Failed to forget the previous version: {e}");
    }

    Ok(outcome)
}

/// Moves the signed app to `copy_path` and enrols it in auto-refresh.
async fn save_for_refresh(
    package_file: &Bundle,
    copy_path: &std::path::Path,
    dev: &Device,
    account: &plume_store::GsaAccount,
    options: &plume_utils::SignerOptions,
    certificate_serial: Option<String>,
) -> Result<(), String> {
    use plume_core::MobileProvision;

    let name = package_file.get_name();
    let bundle_id = package_file.get_bundle_identifier();
    plume_utils::move_dir(package_file.bundle_dir(), copy_path)
        .await
        .map_err(|e| e.to_string())?;

    let provision = MobileProvision::load_with_path(&copy_path.join("embedded.mobileprovision"))
        .map_err(|e| e.to_string())?;
    let expires_at = provision
        .expiration_date()
        .to_xml_format()
        .parse::<chrono::DateTime<chrono::Utc>>()
        .unwrap_or_else(|_| chrono::Utc::now() + chrono::Duration::days(4));

    // Load from disk now: the refresh daemon may have written during the install.
    let store_path = Some(get_data_path().join("accounts.json"));
    let mut store = plume_store::AccountStore::load(&store_path)
        .await
        .map_err(|e| e.to_string())?;

    let refresh_app = plume_store::RefreshApp {
        name,
        bundle_id,
        path: copy_path.to_path_buf(),
        scheduled_refresh: expires_at - chrono::Duration::days(store.refresh_days()),
        expires_at: Some(expires_at),
        last_refreshed: None,
        last_error: None,
        failure_count: 0,
        next_attempt: None,
        enabled: true,
        account: Some(account.email().clone()),
        single_profile: options.embedding.single_profile,
        certificate_serial,
        options: Some(options.clone()),
    };

    let mut refresh_device = store
        .get_refresh_device(&dev.udid)
        .cloned()
        .unwrap_or_else(|| plume_store::RefreshDevice {
            udid: dev.udid.clone(),
            name: dev.name.clone(),
            account: account.email().clone(),
            apps: Vec::new(),
            removed: Vec::new(),
            is_mac: dev.is_mac,
        });

    // The copies this one replaces, also when the app had been removed from the device.
    let mut replaced: Vec<_> = refresh_device
        .removed
        .extract_if(.., |a| a.bundle_id == refresh_app.bundle_id)
        .map(|a| a.path)
        .collect();
    let existing = refresh_device
        .apps
        .iter_mut()
        .find(|a| a.bundle_id == refresh_app.bundle_id);
    match existing {
        Some(app) => replaced.push(std::mem::replace(app, refresh_app).path),
        None => refresh_device.apps.push(refresh_app),
    }

    store
        .add_or_update_refresh_device_sync(refresh_device)
        .map_err(|e| e.to_string())?;

    // The replaced copies are stale; delete them, but only inside our refresh store.
    for old_path in replaced {
        if old_path.starts_with(get_data_path().join("refresh_store"))
            && let Err(e) = tokio::fs::remove_dir_all(&old_path).await
        {
            log::warn!("Failed to delete old refresh copy at {old_path:?}: {e}");
        }
    }

    // Ensure the device can be reached over Wi-Fi even if it was paired outside Ympactor.
    if let Err(e) = dev.enable_wifi().await {
        log::warn!("Can't enable Wi-Fi for {}: {e}", dev.udid);
    }

    Ok(())
}

#[allow(dead_code)]
pub(crate) async fn export_certificate(
    account: plume_store::GsaAccount,
) -> Result<Option<std::path::PathBuf>, String> {
    use plume_core::{CertificateIdentity, developer::DeveloperSession};

    let session = DeveloperSession::new(
        account.adsid().clone(),
        session_token(&account)?,
        plume_store::anisette_configuration(),
    )
    .await
    .map_err(|e| e.to_string())?;

    let teams_response = session.qh_list_teams().await.map_err(|e| e.to_string())?;

    if teams_response.teams.is_empty() {
        return Err(t!("install_error_no_teams").to_string());
    }

    let team_id = account.team_id();

    if !team_id.is_empty() && !teams_response.teams.iter().any(|t| &t.team_id == team_id) {
        return Err(t!("install_error_team_not_found", team = team_id.to_string()).to_string());
    }

    let team_id = if team_id.is_empty() {
        &teams_response.teams[0].team_id
    } else {
        team_id
    };

    let mut on_certificate_reset = crate::certificate_reset::confirm;
    let identity = CertificateIdentity::new_with_session(
        &session,
        crate::defaults::get_data_path(),
        None,
        team_id,
        true,
        Some(&mut on_certificate_reset),
    )
    .await
    .map_err(|e| e.to_string())?;

    let Some(p12_data) = identity.p12_data else {
        return Err(t!("install_error_missing_p12").to_string());
    };

    let file = rfd::AsyncFileDialog::new()
        .set_title(t!("install_save_certificate_as"))
        .set_file_name(format!("{}_certificate.p12", team_id))
        .save_file()
        .await;

    if let Some(save_path) = file {
        plume_core::write_private(save_path.path(), &p12_data)
            .map_err(|e| e.to_string())?;
        return Ok(Some(save_path.path().to_path_buf()));
    }

    Ok(None)
}

pub(crate) async fn fetch_teams(
    account: &plume_store::GsaAccount,
) -> Result<Vec<crate::screen::settings::Team>, String> {
    use plume_core::developer::DeveloperSession;

    let session = DeveloperSession::new(
        account.adsid().clone(),
        session_token(account)?,
        plume_store::anisette_configuration(),
    )
    .await
    .map_err(|e| e.to_string())?;

    let teams_response = session.qh_list_teams().await.map_err(|e| e.to_string())?;

    Ok(teams_response
        .teams
        .iter()
        .map(|t| crate::screen::settings::Team {
            name: t.name.clone(),
            id: t.team_id.clone(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_app_is_sent_again_only_for_the_same_request() {
        let stage = std::env::temp_dir().join(format!("unsent-{}", uuid::Uuid::new_v4()));
        let app = stage.join("Payload").join("Test.app");
        std::fs::create_dir_all(&app).unwrap();
        plist::Value::Dictionary(Default::default())
            .to_file_xml(app.join("Info.plist"))
            .unwrap();
        let request = |udid: &str| SigningRequest {
            udid: Some(udid.to_string()),
            account: None,
            options: Default::default(),
        };
        let keep = || {
            let unsent = Unsent {
                request: request("a"),
                bundle: Bundle::new(&app).unwrap(),
                options: Default::default(),
                certificate_serial: None,
            };
            UNSENT.lock().unwrap().insert(stage.clone(), unsent);
        };

        keep();
        assert!(take_unsent(&stage, &request("a")).is_some());
        assert!(take_unsent(&stage, &request("a")).is_none());
        // Signing for another device replaces the app, so the first one can't use it either.
        keep();
        assert!(take_unsent(&stage, &request("b")).is_none());
        assert!(take_unsent(&stage, &request("a")).is_none());
        keep();
        std::fs::remove_dir_all(&stage).unwrap();
        assert!(take_unsent(&stage, &request("a")).is_none());
    }
}
