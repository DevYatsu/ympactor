use iced::widget::{button, column, container, row, text, text_input, toggler};
use iced::{Alignment, Element, Fill, Task};
use rust_i18n::t;

use crate::appearance;
use crate::defaults::get_data_path;
use crate::screen::components;
use crate::screen::developer::{self, DeveloperTools};
use crate::screen::sensitive_text::{Mask, sensitive_text};
use crate::subscriptions::run_in_background;
use plume_store::AccountStore;
use plume_utils::{Device, InstalledApp, SignerAppReal};
use std::collections::HashMap;

#[derive(Debug, Clone)]
struct StatusMessage {
    text: String,
    is_error: bool,
}

impl StatusMessage {
    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
        }
    }
}

#[allow(unused)]
#[derive(Debug, Clone)]
pub enum Message {
    RefreshApps(bool),
    AppsLoaded(Result<Vec<SignerAppReal>, String>),
    InstallPairingFile(SignerAppReal),
    Trust,
    PairResult(Result<(), String>),
    InstallPairingResult(String, Result<(), String>),
    ToggleRPPairing(bool),
    CopyUdid(String),
    /// The apps of the device with this UDID.
    AllAppsLoaded(String, Result<Vec<InstalledApp>, String>),
    ShowAllApps,
    EditAddress(String),
    /// Where the device is on another network, or `None` to forget it.
    SaveAddress(Option<String>),
    /// For the device with this UDID.
    AddressChecked(String, Result<String, String>),
    /// The root asks for confirmation first.
    Uninstall(Device, InstalledApp),
    /// For the device with this UDID.
    Developer(String, developer::Message),
}

/// The largest apps, which leaves the other tools in sight.
const APPS_SHOWN: usize = 5;

#[derive(Debug, Clone)]
pub struct UtilitiesScreen {
    device: Option<Device>,
    installed_apps: Vec<SignerAppReal>,
    /// `None` while loading.
    all_apps: Option<Result<Vec<InstalledApp>, String>>,
    shows_all_apps: bool,
    status_message: Option<StatusMessage>,
    app_statuses: HashMap<String, StatusMessage>,
    developer: Option<DeveloperTools>,
    loading: bool,
    trust_loading: bool,
    pub rppairing_enabled: bool,
    address_input: String,
    saved_address: Option<String>,
    checks_address: bool,
    address_status: Option<StatusMessage>,
}

impl UtilitiesScreen {
    pub fn new(device: Option<Device>) -> Self {
        let saved_address = device.as_ref().and_then(|d| {
            let store = open_store().ok()?;
            store.remote_addresses().get(&d.udid).cloned()
        });
        let mut screen = Self {
            address_input: saved_address.clone().unwrap_or_default(),
            saved_address,
            checks_address: false,
            address_status: None,
            developer: device
                .clone()
                .filter(|d| !d.is_mac)
                .map(DeveloperTools::new),
            device,
            installed_apps: Vec::new(),
            all_apps: None,
            shows_all_apps: false,
            status_message: None,
            app_statuses: HashMap::new(),
            loading: false,
            trust_loading: false,
            rppairing_enabled: false,
        };

        if screen.device.as_ref().map(|d| d.is_mac).unwrap_or(false) {
            screen.status_message = Some(StatusMessage::error(t!(
                "utilities_mac_devices_not_supported"
            )));
        }

        screen
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::RefreshApps(_) => {
                if self.device.as_ref().is_some_and(|d| d.is_mac) {
                    return Task::none();
                }
                self.loading = true;
                // Pairing triggers a reload; its success message must survive it.
                self.status_message.take_if(|status| status.is_error);
                self.app_statuses.clear();
                if let Some(device) = &self.device {
                    let device = device.clone();
                    let (tx, rx) = std::sync::mpsc::sync_channel(1);

                    std::thread::spawn(move || {
                        let rt = tokio::runtime::Runtime::new().unwrap();
                        let result = rt.block_on(async move {
                            device.installed_apps().await.map_err(|e| {
                                t!("utilities_error_load_apps", error = e.to_string()).to_string()
                            })
                        });
                        let _ = tx.send(result);
                    });

                    let supported = Task::perform(
                        async move {
                            std::thread::spawn(move || {
                                rx.recv().unwrap_or_else(|_| {
                                    Err(t!("utilities_error_receive_result").to_string())
                                })
                            })
                            .join()
                            .unwrap()
                        },
                        Message::AppsLoaded,
                    );
                    Task::batch([
                        supported,
                        self.load_all_apps(),
                        self.load_developer_status(),
                    ])
                } else {
                    Task::done(Message::AppsLoaded(Err(
                        t!("utilities_no_device").to_string()
                    )))
                }
            }
            Message::AppsLoaded(result) => {
                self.loading = false;
                match result {
                    Ok(apps) => {
                        self.installed_apps = apps;
                        self.status_message.take_if(|status| status.is_error);
                    }
                    Err(e) => {
                        self.status_message = Some(StatusMessage::error(e));
                        self.installed_apps.clear();
                    }
                }
                Task::none()
            }
            Message::InstallPairingFile(app) => {
                if let Some(device) = &self.device {
                    let device = device.clone();
                    let bundle_id = app.bundle_id.clone().unwrap_or_default();
                    let pairing_path = app.app.pairing_file_path().unwrap_or_default();
                    let app_key = Self::app_key(&app);
                    let (tx, rx) = std::sync::mpsc::sync_channel(1);

                    let rppairing_enabled = self.rppairing_enabled;

                    std::thread::spawn(move || {
                        let rt = tokio::runtime::Runtime::new().unwrap();
                        let result = rt.block_on(async move {
                            if rppairing_enabled {
                                device
                                    .install_remote_pairing_record(
                                        &bundle_id,
                                        pairing_path,
                                        get_data_path(),
                                    )
                                    .await
                                    .map_err(|e| {
                                        t!(
                                            "utilities_error_install_remote_pairing",
                                            error = e.to_string()
                                        )
                                        .to_string()
                                    })
                            } else {
                                device
                                    .install_pairing_record(&bundle_id, pairing_path)
                                    .await
                                    .map_err(|e| {
                                        t!("utilities_error_install_pairing", error = e.to_string())
                                            .to_string()
                                    })
                            }
                        });
                        let _ = tx.send(result);
                    });

                    Task::perform(
                        async move {
                            std::thread::spawn(move || {
                                rx.recv().unwrap_or_else(|_| {
                                    Err(t!("utilities_error_receive_result").to_string())
                                })
                            })
                            .join()
                            .unwrap()
                        },
                        move |result| Message::InstallPairingResult(app_key, result),
                    )
                } else {
                    Task::none()
                }
            }
            Message::Trust => {
                self.trust_loading = self.device.is_some();
                self.status_message = None;
                if let Some(device) = &self.device {
                    let device = device.clone();
                    let (tx, rx) = std::sync::mpsc::sync_channel(1);

                    std::thread::spawn(move || {
                        let rt = tokio::runtime::Runtime::new().unwrap();
                        let result = rt.block_on(async move {
                            device.pair().await.map_err(|e| {
                                t!("utilities_error_pair", error = e.to_string()).to_string()
                            })
                        });
                        let _ = tx.send(result);
                    });

                    Task::perform(
                        async move {
                            std::thread::spawn(move || {
                                rx.recv().unwrap_or_else(|_| {
                                    Err(t!("utilities_error_receive_result").to_string())
                                })
                            })
                            .join()
                            .unwrap()
                        },
                        Message::PairResult,
                    )
                } else {
                    Task::none()
                }
            }
            Message::PairResult(result) => {
                self.trust_loading = false;
                match result {
                    Ok(_) => {
                        self.status_message =
                            Some(StatusMessage::success(t!("utilities_paired_success")));
                        // Listing apps fails on an untrusted device, so try again now.
                        return Task::done(Message::RefreshApps(self.rppairing_enabled));
                    }
                    Err(e) => {
                        self.status_message = Some(StatusMessage::error(e));
                    }
                }
                Task::none()
            }
            Message::InstallPairingResult(app_key, result) => {
                let status = match result {
                    Ok(_) => StatusMessage::success(t!("utilities_device_paired_success")),
                    Err(e) => StatusMessage::error(e),
                };
                self.app_statuses.insert(app_key, status);
                Task::none()
            }
            Message::ToggleRPPairing(enabled) => {
                self.rppairing_enabled = enabled;
                Task::perform(async move { Message::RefreshApps(enabled) }, |msg| msg)
            }
            Message::CopyUdid(udid) => iced::clipboard::write(udid).discard(),
            Message::AllAppsLoaded(udid, result) => {
                // The user may have picked another device in the meantime.
                if self.device.as_ref().is_some_and(|d| d.udid == udid) {
                    self.all_apps = Some(result);
                }
                Task::none()
            }
            Message::ShowAllApps => {
                self.shows_all_apps = true;
                Task::none()
            }
            Message::EditAddress(input) => {
                self.address_input = input;
                Task::none()
            }
            Message::SaveAddress(Some(address)) => {
                let Some(device) = self.device.clone() else {
                    return Task::none();
                };
                self.checks_address = true;
                self.address_status = None;
                let udid = device.udid.clone();
                run_in_background(
                    move || async move {
                        device
                            .check_remote_address(address.clone(), get_data_path())
                            .await
                            .map(|()| address)
                            .map_err(|e| e.to_string())
                    },
                    move |result| Message::AddressChecked(udid, result),
                )
            }
            Message::SaveAddress(None) => {
                if let Some(device) = &self.device {
                    match save_address(&device.udid, None) {
                        Ok(()) => {
                            self.saved_address = None;
                            self.address_input.clear();
                            self.address_status = None;
                        }
                        Err(e) => self.address_status = Some(StatusMessage::error(e)),
                    }
                }
                Task::none()
            }
            Message::AddressChecked(udid, result) => {
                let result =
                    result.and_then(|address| save_address(&udid, Some(address.clone())).map(|()| address));
                if self.device.as_ref().is_some_and(|d| d.udid == udid) {
                    self.checks_address = false;
                    self.address_status = Some(match result {
                        Ok(address) => {
                            self.saved_address = Some(address);
                            StatusMessage::success(t!("remote_saved"))
                        }
                        Err(e) => StatusMessage::error(t!("remote_failed", error = e)),
                    });
                }
                Task::none()
            }
            Message::Developer(udid, message) => match &mut self.developer {
                Some(tools) if self.device.as_ref().is_some_and(|d| d.udid == udid) => tools
                    .update(message)
                    .map(move |m| Message::Developer(udid.clone(), m)),
                _ => Task::none(),
            },
            // Handled by the root.
            Message::Uninstall(..) => Task::none(),
        }
    }

    fn load_developer_status(&mut self) -> Task<Message> {
        let (Some(device), Some(tools)) = (&self.device, &mut self.developer) else {
            return Task::none();
        };
        let udid = device.udid.clone();
        tools
            .load_status()
            .map(move |m| Message::Developer(udid.clone(), m))
    }

    pub fn load_all_apps(&mut self) -> Task<Message> {
        let Some(device) = self.device.clone().filter(|d| !d.is_mac) else {
            return Task::none();
        };
        self.all_apps = None;
        let udid = device.udid.clone();
        run_in_background(
            move || async move { device.list_apps().await.map_err(|e| e.to_string()) },
            move |result| Message::AllAppsLoaded(udid, result),
        )
    }

    pub fn view(&self, to_unlock: Option<&str>) -> Element<'_, Message> {
        // Every tool below needs a device, so show only the centered empty state.
        if self.device.is_none() {
            return components::page_empty(
                t!("nav_device_tools").to_string(),
                None,
                self.view_device_card(to_unlock),
            );
        }

        let mut body = column![].spacing(appearance::SPACE_L);

        // Device card at the top, or a centered empty state when no device is connected.
        body = body.push(self.view_device_card(to_unlock));

        if let Some(device) = self.device.as_ref().filter(|d| !d.is_mac) {
            body = body.push(self.view_all_apps_section(device));
        }

        // Trust section (only when device present and not mac)
        if let Some(ref device) = self.device
            && !device.is_mac {
                body = body.push(self.view_trust_section());
            }

        // Pairing files section
        body = body.push(self.view_pairing_files_section());

        // Remote pairing toggle
        body = body.push(self.view_remote_pairing_section());

        if self.device.as_ref().is_some_and(|d| !d.is_mac) {
            body = body.push(self.view_address_section());
        }

        if let Some(device) = self.device.as_ref().filter(|d| !d.is_mac) {
            if let Some(tools) = &self.developer {
                let udid = &device.udid;
                body = body.push(
                    tools
                        .view()
                        .map(move |m| Message::Developer(udid.clone(), m)),
                );
            }
        }

        // Status message
        if let Some(ref status) = self.status_message {
            let msg: Element<'_, Message> = if status.is_error {
                components::copyable_error(status.text.clone(), appearance::FONT_BODY)
            } else {
                text(&status.text)
                    .size(appearance::FONT_BODY)
                    .style(|theme: &iced::Theme| text::Style {
                        color: Some(theme.seed().success),
                    })
                    .into()
            };
            body = body.push(msg);
        }

        components::page(
            t!("nav_device_tools").to_string(),
            None,
            Vec::new(),
            body.into(),
        )
    }

    fn view_device_card(&self, to_unlock: Option<&str>) -> Element<'_, Message> {
        match &self.device {
            Some(device) => {
                let name = text(&device.name)
                    .font(appearance::bold_font())
                    .size(appearance::FONT_SUBHEAD);

                // Connection type from the usbmuxd device.
                let conn_label = match &device.usbmuxd_device {
                    Some(d) => match &d.connection_type {
                        idevice::usbmuxd::Connection::Usb => {
                            t!("devices_connection_usb").to_string()
                        }
                        idevice::usbmuxd::Connection::Network(_) => {
                            t!("devices_connection_wifi").to_string()
                        }
                        idevice::usbmuxd::Connection::Unknown(_) => {
                            t!("devices_connection_unknown").to_string()
                        }
                    },
                    None if device.remote_address.is_some() => "VPN".to_string(),
                    None => t!("devices_connection_local").to_string(),
                };

                let status_pill = components::status_pill(
                    components::StatusKind::Ok,
                    t!("devices_status_connected").to_string(),
                );

                let copy_btn = button(text(t!("utilities_copy")))
                    .on_press(Message::CopyUdid(device.udid.clone()))
                    .style(appearance::s_button);

                // Hidden until clicked; the Copy button still copies the real UDID.
                let udid_text = sensitive_text(device.udid.clone(), Mask::Full)
                    .font(appearance::mono_font())
                    .size(appearance::FONT_CAPTION);

                let header = row![name, container(text("")).width(Fill), status_pill,]
                    .spacing(appearance::SPACE_S)
                    .align_y(Alignment::Center);

                let conn_row = components::list_row(
                    None,
                    t!("devices_connection").to_string(),
                    Some(conn_label),
                    None,
                );

                let udid_row = row![
                    text(t!("devices_udid")).size(appearance::FONT_BODY),
                    container(text("")).width(Fill),
                    udid_text,
                    copy_btn,
                ]
                .spacing(appearance::SPACE_S)
                .align_y(Alignment::Center);

                let content = column![
                    header,
                    iced::widget::rule::horizontal(1).style(|theme: &iced::Theme| {
                        iced::widget::rule::Style {
                            color: appearance::border_color(theme),
                            radius: 0.0.into(),
                            fill_mode: iced::widget::rule::FillMode::Full,
                            snap: true,
                        }
                    }),
                    conn_row,
                    udid_row,
                ]
                .spacing(appearance::SPACE_M);

                components::card(content.into())
            }
            None => components::empty_state(
                super::scene::phone(false),
                t!("utilities_no_device_connected").to_string(),
                components::no_device_text(to_unlock, t!("devices_empty_body")).into_owned(),
                None,
            ),
        }
    }

    fn view_trust_section(&self) -> Element<'_, Message> {
        let trust_button_text = if self.trust_loading {
            t!("utilities_pairing").to_string()
        } else {
            t!("devices_action_trust").to_string()
        };

        let trust_btn = button(text(trust_button_text))
            .on_press_maybe(if self.trust_loading {
                None
            } else {
                Some(Message::Trust)
            })
            .style(appearance::s_button);

        let row = components::list_row(
            None,
            t!("utilities_trust_device").to_string(),
            Some(t!("utilities_trust_helper").to_string()),
            Some(trust_btn.into()),
        );

        components::section(
            t!("devices_section_trust").to_string(),
            components::card(row),
        )
    }

    fn view_pairing_files_section(&self) -> Element<'_, Message> {
        let explanation = text(t!("utilities_pairing_files_explanation"))
            .size(appearance::FONT_CAPTION)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            });

        // Rescan button row
        let refresh_button_text = if self.loading {
            t!("utilities_loading").to_string()
        } else {
            t!("utilities_refresh_installed_apps").to_string()
        };

        let can_refresh =
            self.device.is_some() && !self.device.as_ref().unwrap().is_mac && !self.loading;

        let refresh_btn = button(text(refresh_button_text))
            .on_press_maybe(if can_refresh {
                Some(Message::RefreshApps(self.rppairing_enabled))
            } else {
                None
            })
            .style(appearance::s_button);

        let refresh_row = components::list_row(
            None,
            t!("devices_installed_apps").to_string(),
            None,
            Some(refresh_btn.into()),
        );

        let mut rows: Vec<Element<'_, Message>> = vec![refresh_row];

        // Apps list
        if let Some(ref device) = self.device
            && !device.is_mac && !self.loading && self.installed_apps.is_empty() {
                rows.push(
                    text(t!("utilities_no_supported_apps"))
                        .size(appearance::FONT_CAPTION)
                        .style(|theme: &iced::Theme| text::Style {
                            color: Some(appearance::muted_text(theme)),
                        })
                        .into(),
                );
            }

        if !self.installed_apps.is_empty() {
            for app in &self.installed_apps {
                let app_key = Self::app_key(app);
                let bundle_id = app.bundle_id.clone().unwrap_or_else(|| "???".to_string());

                let install_btn = button(text(t!("utilities_install_pairing")))
                    .on_press(Message::InstallPairingFile(app.clone()))
                    .style(appearance::s_button);

                let mut subtitle = bundle_id;
                if let Some(status) = self.app_statuses.get(&app_key) {
                    subtitle = format!("{} · {}", subtitle, status.text);
                }

                let app_row = components::list_row(
                    None,
                    app.app.to_string(),
                    Some(subtitle),
                    Some(install_btn.into()),
                );
                rows.push(app_row);
            }
        }

        let card_content =
            column![explanation, components::list(rows)].spacing(appearance::SPACE_S);

        components::section(
            t!("utilities_pairing_files_section").to_string(),
            components::card(card_content.into()),
        )
    }

    fn view_remote_pairing_section(&self) -> Element<'_, Message> {
        let toggle = toggler(self.rppairing_enabled)
            .label("")
            .on_toggle(Message::ToggleRPPairing);

        let row = components::list_row(
            None,
            t!("utilities_use_remote_pairing").to_string(),
            Some(t!("utilities_remote_pairing_helper").to_string()),
            Some(toggle.into()),
        );

        components::section(
            t!("devices_section_remote_pairing").to_string(),
            components::card(row),
        )
    }

    fn view_address_section(&self) -> Element<'_, Message> {
        let save = host(&self.address_input)
            .filter(|address| !self.checks_address && self.saved_address.as_ref() != Some(address))
            .map(|address| Message::SaveAddress(Some(address)));
        let remove = self.saved_address.is_some().then(|| {
            button(text(t!("options_remove")))
                .on_press_maybe((!self.checks_address).then_some(Message::SaveAddress(None)))
                .style(appearance::s_button)
        });
        let form = row![
            text_input("100.64.0.1", &self.address_input)
                .style(appearance::s_text_input)
                .on_input(Message::EditAddress)
                .on_submit_maybe(save.clone())
                .padding(8)
                .width(Fill),
            button(text(if self.checks_address {
                t!("utilities_loading")
            } else {
                t!("settings_anisette_use")
            }))
            .on_press_maybe(save)
            .style(appearance::s_button),
            remove,
        ]
        .spacing(appearance::SPACE_S)
        .align_y(Alignment::Center);

        let status = self.address_status.as_ref().map(|status| -> Element<'_, Message> {
            if status.is_error {
                components::copyable_error(status.text.clone(), appearance::FONT_CAPTION)
            } else {
                text(&status.text)
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &iced::Theme| text::Style {
                        color: Some(theme.seed().success),
                    })
                    .into()
            }
        });
        let helper = text(t!("remote_helper"))
            .size(appearance::FONT_CAPTION)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            });
        components::section(
            t!("remote_title").to_string(),
            components::card(
                column![helper, form, status]
                    .spacing(appearance::SPACE_M)
                    .into(),
            ),
        )
    }

    fn view_all_apps_section<'a>(&'a self, device: &'a Device) -> Element<'a, Message> {
        let note = |content| {
            text(content)
                .size(appearance::FONT_CAPTION)
                .style(|theme: &iced::Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                })
        };
        let content: Element<'a, Message> = match &self.all_apps {
            None => note(t!("utilities_loading")).into(),
            Some(Err(e)) => components::copyable_error(e.clone(), appearance::FONT_CAPTION),
            Some(Ok(apps)) if apps.is_empty() => note(t!("device_apps_none")).into(),
            Some(Ok(apps)) => {
                let can_enable_jit = self.developer.as_ref().is_some_and(|d| d.is_ready());
                let shown = if self.shows_all_apps {
                    apps.len()
                } else {
                    APPS_SHOWN
                };
                let rows = apps.iter().take(shown).map(|app| {
                    let details: Vec<String> = [
                        app.size.map(super::package::format_size),
                        app.version.clone(),
                        Some(app.bundle_id.clone()),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    let jit = app.debuggable.then(|| {
                        let enable = Message::Developer(
                            device.udid.clone(),
                            developer::Message::EnableJit(app.clone()),
                        );
                        button(text(t!("dev_jit")))
                            .on_press_maybe(can_enable_jit.then_some(enable))
                            .style(appearance::s_button)
                    });
                    components::list_row(
                        None,
                        app.name.clone(),
                        Some(details.join(" · ")),
                        Some(
                            row![
                                jit,
                                button(text(t!("device_apps_uninstall")))
                                    .on_press(Message::Uninstall(device.clone(), app.clone()))
                                    .style(appearance::s_button),
                            ]
                            .spacing(appearance::SPACE_S)
                            .into(),
                        ),
                    )
                });
                let show_all = (apps.len() > shown).then(|| {
                    button(text(t!("device_apps_show_all", count = apps.len())))
                        .on_press(Message::ShowAllApps)
                        .style(appearance::s_button)
                });
                column![components::list(rows.collect()), show_all]
                    .spacing(appearance::SPACE_M)
                    .into()
            }
        };
        let mut title = t!("device_apps_title").to_string();
        if let Some(Ok(apps)) = &self.all_apps
            && !apps.is_empty()
        {
            let total = apps.iter().filter_map(|app| app.size).sum();
            title = format!("{title} · {}", super::package::format_size(total));
        }
        components::section(
            title,
            components::card(content),
        )
    }

    fn app_key(app: &SignerAppReal) -> String {
        app.bundle_id.clone().unwrap_or_else(|| app.app.to_string())
    }
}

fn open_store() -> Result<AccountStore, String> {
    AccountStore::load_sync(&Some(get_data_path().join("accounts.json"))).map_err(|e| e.to_string())
}

fn save_address(udid: &str, address: Option<String>) -> Result<(), String> {
    open_store()?
        .set_remote_address_sync(udid, address)
        .map_err(|e| e.to_string())
}

/// An IP address or a host name, without what may surround it when it is pasted.
fn host(input: &str) -> Option<String> {
    let host = input.trim().trim_end_matches('.');
    let is_host = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | ':' | '%'));
    is_host.then(|| host.to_string())
}

#[cfg(test)]
mod tests {
    use super::host;

    #[test]
    fn only_an_address_is_accepted() {
        assert_eq!(host(" 100.101.102.103\n").as_deref(), Some("100.101.102.103"));
        assert_eq!(host("iphone.tail1234.ts.net.").as_deref(), Some("iphone.tail1234.ts.net"));
        assert_eq!(host("fd7a:115c:a1e0::1").as_deref(), Some("fd7a:115c:a1e0::1"));
        assert_eq!(host("https://100.101.102.103"), None);
        assert_eq!(host("  "), None);
    }
}
