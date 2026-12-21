use iced::widget::{button, column, container, row, rule, scrollable, text, toggler};
use iced::{Center, Color, Element, Task};
use rust_i18n::t;

use crate::appearance;
use crate::defaults::get_data_path;
use crate::screen::components;
use plume_utils::{Device, SignerAppReal};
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

    fn color(&self) -> Color {
        if self.is_error {
            Color::from_rgb(0.9, 0.2, 0.2)
        } else {
            Color::from_rgb(0.2, 0.8, 0.4)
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
}

#[derive(Debug, Clone)]
pub struct UtilitiesScreen {
    device: Option<Device>,
    installed_apps: Vec<SignerAppReal>,
    status_message: Option<StatusMessage>,
    app_statuses: HashMap<String, StatusMessage>,
    loading: bool,
    trust_loading: bool,
    pub rppairing_enabled: bool,
}

impl UtilitiesScreen {
    pub fn new(device: Option<Device>) -> Self {
        let mut screen = Self {
            device,
            installed_apps: Vec::new(),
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
                self.loading = true;
                self.status_message = None;
                self.app_statuses.clear();
                if let Some(device) = &self.device {
                    if device.is_mac {
                        return Task::none();
                    }

                    let device = device.clone();
                    let (tx, rx) = std::sync::mpsc::sync_channel(1);

                    std::thread::spawn(move || {
                        let rt = tokio::runtime::Runtime::new().unwrap();
                        let result = rt.block_on(async move {
                            device
                                .installed_apps()
                                .await
                                .map_err(|e| {
                                    t!("utilities_error_load_apps", error = e.to_string())
                                        .to_string()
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
                        Message::AppsLoaded,
                    )
                } else {
                    Task::done(Message::AppsLoaded(Err(t!("utilities_no_device").to_string())))
                }
            }
            Message::AppsLoaded(result) => {
                self.loading = false;
                match result {
                    Ok(apps) => {
                        self.installed_apps = apps;
                        self.status_message = None;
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
                                        &pairing_path,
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
                                    .install_pairing_record(&bundle_id, &pairing_path)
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
                self.trust_loading = true;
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
            Message::CopyUdid(udid) => iced::clipboard::write(udid),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let mut content = column![].spacing(appearance::THEME_PADDING * 2.0);

        // Device card section
        content = content.push(self.view_device_card());

        // Trust section (only when device present and not mac)
        if let Some(ref device) = self.device {
            if !device.is_mac {
                content = content.push(self.view_trust_section());
            }
        }

        // Pairing files section
        content = content.push(self.view_pairing_files_section());

        // Remote pairing toggle
        content = content.push(self.view_remote_pairing_toggle());

        // Status message
        if let Some(ref status) = self.status_message {
            content = content.push(if status.is_error {
                components::copyable_error(
                    status.text.clone(),
                    appearance::THEME_FONT_SIZE,
                )
            } else {
                text(&status.text)
                    .size(appearance::THEME_FONT_SIZE)
                    .color(status.color())
                    .into()
            });
        }

        container(scrollable(content))
            .padding(appearance::THEME_PADDING)
            .into()
    }

    fn view_device_card(&self) -> Element<'_, Message> {
        match &self.device {
            Some(device) => {
                let name = text(&device.name)
                    .font(appearance::bold_font())
                    .size(appearance::THEME_FONT_SIZE_HEADING);

                let copy_btn = button(text(t!("utilities_copy")))
                    .on_press(Message::CopyUdid(device.udid.clone()))
                    .style(appearance::s_button)
                    .padding([2, 6]);

                let udid_row = row![
                    text(t!("utilities_device_udid", udid = device.udid.clone()))
                        .font(appearance::mono_font())
                        .size(appearance::THEME_FONT_SIZE_SMALL),
                    copy_btn,
                ]
                .spacing(4)
                .align_y(iced::Alignment::Center);

                // Connection type from Display impl
                let conn_type = match &device.usbmuxd_device {
                    Some(d) => match &d.connection_type {
                        idevice::usbmuxd::Connection::Usb => "USB",
                        idevice::usbmuxd::Connection::Network(_) => "WiFi",
                        idevice::usbmuxd::Connection::Unknown(_) => "Unknown",
                    },
                    None => "LOCAL",
                };
                let conn_text = text(conn_type)
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &iced::Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.6)),
                    });

                let card_content = column![name, udid_row, conn_text].spacing(4);

                container(card_content)
                    .padding(appearance::THEME_PADDING)
                    .style(|theme: &iced::Theme| container::Style {
                        border: iced::Border {
                            width: 1.0,
                            color: theme.palette().background.scale_alpha(0.5),
                            radius: appearance::THEME_CORNER_RADIUS.into(),
                        },
                        ..Default::default()
                    })
                    .into()
            }
            None => {
                let heading = components::section_title(
                    t!("utilities_no_device_connected").to_string(),
                );
                let checklist = column![
                    text(t!("onboarding_device_checklist_1")),
                    text(t!("onboarding_device_checklist_2")),
                    text(t!("onboarding_device_checklist_3")),
                ]
                .spacing(4);

                column![heading, checklist]
                    .spacing(appearance::THEME_PADDING)
                    .into()
            }
        }
    }

    fn view_trust_section(&self) -> Element<'_, Message> {
        let trust_button_text = if self.trust_loading {
            t!("utilities_pairing").to_string()
        } else {
            t!("utilities_trust_device").to_string()
        };

        let trust_btn = button(text(trust_button_text))
            .on_press_maybe(if self.trust_loading {
                None
            } else {
                Some(Message::Trust)
            })
            .style(appearance::s_button);

        let helper = text(t!("utilities_trust_helper"))
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            });

        column![trust_btn, helper]
            .spacing(4)
            .into()
    }

    fn view_pairing_files_section(&self) -> Element<'_, Message> {
        let heading = components::section_title(
            t!("utilities_pairing_files_section").to_string(),
        );

        let explanation = text(t!("utilities_pairing_files_explanation"))
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            });

        let mut section = column![heading, explanation].spacing(appearance::THEME_PADDING);

        // Rescan button
        let refresh_button_text = if self.loading {
            t!("utilities_loading").to_string()
        } else {
            t!("utilities_refresh_installed_apps").to_string()
        };

        let can_refresh = self.device.is_some()
            && !self.device.as_ref().unwrap().is_mac
            && !self.loading;

        let refresh_btn = button(text(refresh_button_text))
            .on_press_maybe(if can_refresh {
                Some(Message::RefreshApps(self.rppairing_enabled))
            } else {
                None
            })
            .style(appearance::s_button);

        section = section.push(refresh_btn);

        // Apps list or empty state
        if let Some(ref device) = self.device {
            if !device.is_mac && !self.loading && self.installed_apps.is_empty() {
                section = section.push(
                    text(t!("utilities_no_supported_apps"))
                        .size(appearance::THEME_FONT_SIZE_SMALL)
                        .style(|theme: &iced::Theme| text::Style {
                            color: Some(theme.palette().text.scale_alpha(0.6)),
                        }),
                );
            }
        }

        if !self.installed_apps.is_empty() {
            section = section.push(container(rule::horizontal(1)).padding([appearance::THEME_PADDING, 0.0]));

            let mut apps_list = column![].spacing(8);

            for app in &self.installed_apps {
                let app_key = Self::app_key(app);
                let bundle_id = app.bundle_id.clone().unwrap_or_else(|| "???".to_string());

                let name_text = text(app.app.to_string()).size(appearance::THEME_FONT_SIZE);
                let bundle_text = text(bundle_id.clone())
                    .font(appearance::mono_font())
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &iced::Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.6)),
                    });

                let install_btn = button(text(t!("utilities_install_pairing")))
                    .on_press(Message::InstallPairingFile(app.clone()))
                    .style(appearance::s_button);

                let mut app_row = column![
                    row![
                        column![name_text, bundle_text].spacing(2).width(iced::Length::Fill),
                        install_btn,
                    ]
                    .spacing(appearance::THEME_PADDING)
                    .align_y(Center),
                ]
                .spacing(4);

                if let Some(status) = self.app_statuses.get(&app_key) {
                    app_row = app_row.push(
                        text(&status.text)
                            .size(appearance::THEME_FONT_SIZE_SMALL)
                            .color(status.color()),
                    );
                }

                apps_list = apps_list.push(app_row);
            }

            section = section.push(apps_list);
        }

        section.into()
    }

    fn view_remote_pairing_toggle(&self) -> Element<'_, Message> {
        let toggle = toggler(self.rppairing_enabled)
            .label(t!("utilities_use_remote_pairing"))
            .on_toggle(Message::ToggleRPPairing);

        let helper = text(t!("utilities_remote_pairing_helper"))
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            });

        column![toggle, helper]
            .spacing(4)
            .into()
    }

    fn app_key(app: &SignerAppReal) -> String {
        app.bundle_id.clone().unwrap_or_else(|| app.app.to_string())
    }
}
