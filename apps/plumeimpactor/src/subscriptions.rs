use iced::{Subscription, window};
use idevice::usbmuxd::{UsbmuxdConnection, UsbmuxdListenEvent};
use rust_i18n::t;
use std::collections::HashSet;
use std::sync::Arc;
use tray_icon::{TrayIconEvent, menu::MenuEvent};

use crate::{
    defaults::get_data_path,
    screen::{Message, general},
};
use plume_utils::{Bundle, Device, PlistInfoTrait};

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

#[derive(Debug, Clone)]
pub(crate) enum InstallEvent {
    Step(InstallStep, i32),
    Done(InstallOutcome),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) enum InstallOutcome {
    Installed,
    Exported(std::path::PathBuf),
    ExportCancelled,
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
                                    is_mac: true,
                                }));
                            }
                        }

                        // usbmuxd may be missing at launch or restart later, so keep trying.
                        let mut known = HashSet::new();
                        loop {
                            if let Err(e) = watch_devices(&tx, &mut known).await {
                                log::debug!("Lost the usbmuxd connection: {e}");
                            }
                            for id in known.drain() {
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

/// Reports device changes until the usbmuxd connection fails. `known` holds the IDs
/// reported as connected.
async fn watch_devices(
    tx: &iced::futures::channel::mpsc::UnboundedSender<Message>,
    known: &mut HashSet<u32>,
) -> Result<(), idevice::IdeviceError> {
    use iced::futures::StreamExt;

    let mut muxer = UsbmuxdConnection::default().await?;
    for dev in muxer.get_devices().await? {
        known.insert(dev.device_id);
        let _ = tx.unbounded_send(Message::DeviceConnected(Device::new(dev).await));
    }

    let mut stream = muxer.listen().await?;
    while let Some(event) = stream.next().await {
        match event? {
            // Listening starts by replaying the devices that are already connected.
            UsbmuxdListenEvent::Connected(dev) => {
                if known.insert(dev.device_id) {
                    let _ = tx.unbounded_send(Message::DeviceConnected(Device::new(dev).await));
                }
            }
            UsbmuxdListenEvent::Disconnected(id) => {
                known.remove(&id);
                let _ = tx.unbounded_send(Message::DeviceDisconnected(id));
            }
        }
    }
    Ok(())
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
                    move || {
                        let _ = tx.unbounded_send(Message::RelaunchRequested);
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

pub(crate) async fn run_installation(
    package: &plume_utils::Package,
    device: Option<&Device>,
    options: &plume_utils::SignerOptions,
    account: Option<&plume_store::GsaAccount>,
    mut store: Option<&mut plume_store::AccountStore>,
    tx: &std::sync::mpsc::Sender<InstallEvent>,
) -> Result<InstallOutcome, String> {
    use plume_core::{AnisetteConfiguration, CertificateIdentity, developer::DeveloperSession};
    use plume_utils::{Signer, SignerInstallMode, SignerMode};

    let package_file: Bundle;
    let mut options = options.clone();
    let send_step = |step: InstallStep, percent: i32| {
        let _ = tx.send(InstallEvent::Step(step, percent));
    };

    send_step(InstallStep::Prepare, 10);

    match options.mode {
        SignerMode::Pem => {
            let Some(account) = account else {
                return Err(t!("install_error_gsa_required").to_string());
            };

            send_step(InstallStep::VerifyAccount, 20);

            let session = DeveloperSession::new(
                account.adsid().clone(),
                account.xcode_gs_token().clone(),
                AnisetteConfiguration::default()
                    .set_configuration_path(crate::defaults::get_data_path()),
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
        SignerMode::Adhoc => {
            send_step(InstallStep::Extract, 50);

            let mut signer = Signer::new(None, options.clone());

            let bundle = package.get_package_bundle().map_err(|e| e.to_string())?;

            send_step(InstallStep::Sign, 70);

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
        _ => {
            send_step(InstallStep::Extract, 50);

            let bundle = package.get_package_bundle().map_err(|e| e.to_string())?;

            package_file = bundle;
        }
    }

    let outcome: InstallOutcome;

    match options.install_mode {
        SignerInstallMode::Install => {
            if let Some(dev) = &device {
                if !dev.is_mac {
                    send_step(InstallStep::Send, 70);

                    let tx_clone = tx.clone();
                    dev.install_app(package_file.bundle_dir(), move |progress: i32| {
                        let tx = tx_clone.clone();
                        // Some libraries expect this future to be processed.
                        // We ensure it sends and resolves immediately.
                        Box::pin(async move {
                            let _ = tx.send(InstallEvent::Step(
                                InstallStep::Install,
                                70 + (progress / 5),
                            ));
                        })
                    })
                    .await
                    .map_err(|e| t!("install_error_install", error = e.to_string()).to_string())?;

                    if options.app.supports_pairing_file()
                        && let (Some(custom_identifier), Some(pairing_file_bundle_path)) = (
                            options.custom_identifier.as_ref(),
                            options.app.pairing_file_path(),
                        ) {
                            let _ = dev
                                .install_pairing_record(
                                    custom_identifier,
                                    pairing_file_bundle_path,
                                )
                                .await;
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
                    outcome = InstallOutcome::ExportCancelled;
                }
            }
        }
    }

    if options.refresh && options.mode == SignerMode::Pem {
        send_step(InstallStep::SaveForRefresh, 75);
        let path = get_data_path().join("refresh_store");
        tokio::fs::create_dir_all(&path)
            .await
            .map_err(|e| e.to_string())?;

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
        let dest_path = path.join(dest_name);

        plume_utils::copy_dir_recursively(package_file.bundle_dir(), &dest_path)
            .await
            .map_err(|e| e.to_string())?;

        if let (Some(dev), Some(account), Some(store)) = (&device, &account, store.as_mut()) {
            let embedded_prov_path = dest_path.join("embedded.mobileprovision");

            let provision_path = if embedded_prov_path.exists() {
                Some(embedded_prov_path)
            } else {
                None
            };

            if let Some(prov_path) = provision_path {
                use plume_core::MobileProvision;

                if let Ok(provision) = MobileProvision::load_with_path(&prov_path) {
                    let expiration_date = *provision.expiration_date();
                    let expires_at = expiration_date
                        .to_xml_format()
                        .parse::<chrono::DateTime<chrono::Utc>>()
                        .unwrap_or_else(|_| chrono::Utc::now() + chrono::Duration::days(4));
                    let scheduled_refresh = expires_at - chrono::Duration::days(3);

                    let refresh_app = plume_store::RefreshApp {
                        name: package_file.get_name(),
                        bundle_id: package_file.get_bundle_identifier(),
                        path: dest_path.clone(),
                        scheduled_refresh,
                        expires_at: Some(expires_at),
                        last_refreshed: None,
                        last_error: None,
                        failure_count: 0,
                        next_attempt: None,
                        enabled: true,
                    };

                    let mut refresh_device = store
                        .get_refresh_device(&dev.udid)
                        .cloned()
                        .unwrap_or_else(|| plume_store::RefreshDevice {
                            udid: dev.udid.clone(),
                            name: dev.name.clone(),
                            account: account.email().clone(),
                            apps: Vec::new(),
                            is_mac: dev.is_mac,
                        });

                    if let Some(pos) = refresh_device
                        .apps
                        .iter()
                        .position(|a| a.bundle_id == refresh_app.bundle_id)
                    {
                        let old_path = refresh_device.apps[pos].path.clone();
                        refresh_device.apps[pos] = refresh_app;
                        // The replaced copy is stale; delete it unless it is the
                        // same directory, and only inside our refresh store.
                        let refresh_store = get_data_path().join("refresh_store");
                        if old_path != refresh_device.apps[pos].path
                            && old_path.starts_with(&refresh_store)
                            && let Err(e) = tokio::fs::remove_dir_all(&old_path).await {
                                log::warn!(
                                    "Failed to delete old refresh copy at {:?}: {}",
                                    old_path,
                                    e
                                );
                            }
                    } else {
                        refresh_device.apps.push(refresh_app);
                    }

                    store
                        .add_or_update_refresh_device_sync(refresh_device)
                        .map_err(|e| e.to_string())?;
                }
            }
        }
    }

    Ok(outcome)
}

#[allow(dead_code)]
pub(crate) async fn export_certificate(
    account: plume_store::GsaAccount,
) -> Result<Option<std::path::PathBuf>, String> {
    use plume_core::{AnisetteConfiguration, CertificateIdentity, developer::DeveloperSession};

    let session = DeveloperSession::new(
        account.adsid().clone(),
        account.xcode_gs_token().clone(),
        AnisetteConfiguration::default().set_configuration_path(crate::defaults::get_data_path()),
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

    let archive_path =
        crate::defaults::get_data_path().join(format!("{}_certificate.p12", team_id));
    tokio::fs::write(&archive_path, p12_data)
        .await
        .map_err(|e| e.to_string())?;

    let file = rfd::AsyncFileDialog::new()
        .set_title(t!("install_save_certificate_as"))
        .set_file_name(
            archive_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("certificate.p12"),
        )
        .save_file()
        .await;

    if let Some(save_path) = file {
        tokio::fs::copy(&archive_path, &save_path.path())
            .await
            .map_err(|e| e.to_string())?;
        return Ok(Some(save_path.path().to_path_buf()));
    }

    Ok(None)
}

pub(crate) async fn fetch_teams(
    account: &plume_store::GsaAccount,
) -> Result<Vec<crate::screen::settings::Team>, String> {
    use plume_core::{AnisetteConfiguration, developer::DeveloperSession};

    let session = DeveloperSession::new(
        account.adsid().clone(),
        account.xcode_gs_token().clone(),
        AnisetteConfiguration::default().set_configuration_path(crate::defaults::get_data_path()),
    )
    .await
    .map_err(|e| e.to_string())?;

    let teams_response = session.qh_list_teams().await.map_err(|e| e.to_string())?;

    Ok(teams_response
        .teams
        .into_iter()
        .map(|t| crate::screen::settings::Team {
            name: t.name,
            id: t.team_id,
        })
        .collect())
}
