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

#[derive(Debug, Clone)]
pub enum Message {
    SelectTab(Tab),
    RefreshApps,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Apps,
    Pairing,
    Developer,
}

const APPS_SHOWN: usize = 10;

#[derive(Debug, Clone)]
pub struct UtilitiesScreen {
    pub tab: Tab,
    device: Option<Device>,
    installed_apps: Vec<SignerAppReal>,
    installed_apps_error: Option<String>,
    /// `None` while loading.
    all_apps: Option<Result<Vec<InstalledApp>, String>>,
    shows_all_apps: bool,
    /// The result of trusting this computer.
    trust_status: Option<StatusMessage>,
    app_statuses: HashMap<String, StatusMessage>,
    developer: Option<DeveloperTools>,
    loading: bool,
    trust_loading: bool,
    rppairing_enabled: bool,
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
        Self {
            tab: Tab::default(),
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
            installed_apps_error: None,
            all_apps: None,
            shows_all_apps: false,
            trust_status: None,
            app_statuses: HashMap::new(),
            loading: false,
            trust_loading: false,
            rppairing_enabled: false,
        }
    }

    /// Listing the apps fails on a device that doesn't trust this computer.
    fn may_need_trust(&self) -> bool {
        self.trust_loading || matches!(self.all_apps, Some(Err(_)))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectTab(tab) => {
                self.tab = tab;
                components::scroll_to_top()
            }
            Message::RefreshApps => {
                if self.device.as_ref().is_some_and(|d| d.is_mac) {
                    return Task::none();
                }
                self.loading = true;
                // Pairing triggers a reload; its success message must survive it.
                self.trust_status.take_if(|status| status.is_error);
                self.installed_apps_error = None;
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
                    Ok(apps) => self.installed_apps = apps,
                    Err(e) => {
                        self.installed_apps_error = Some(e);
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
                self.trust_status = None;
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
                        self.trust_status =
                            Some(StatusMessage::success(t!("utilities_paired_success")));
                        // Listing apps fails on an untrusted device, so try again now.
                        return Task::done(Message::RefreshApps);
                    }
                    Err(e) => {
                        self.trust_status = Some(StatusMessage::error(e));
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
                Task::none()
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
        let Some(device) = &self.device else {
            return components::page_empty(
                t!("nav_device_tools").to_string(),
                None,
                components::empty_state(
                    super::scene::phone(false),
                    t!("utilities_no_device_connected").to_string(),
                    components::no_device_text(to_unlock, t!("devices_empty_body")).into_owned(),
                    None,
                ),
            );
        };

        let mut body =
            column![self.view_device_card(device)].spacing(appearance::SPACE_L);
        if device.is_mac {
            body = body.push(muted(t!("utilities_mac_devices_not_supported")));
            return components::page(
                t!("nav_device_tools").to_string(),
                None,
                Vec::new(),
                body.into(),
            );
        }
        if self.may_need_trust() {
            body = body.push(self.view_trust());
        }
        body = body.push(self.trust_status.as_ref().map(view_status));

        body = match self.tab {
            Tab::Apps => body.push(self.view_all_apps_section(device)),
            Tab::Pairing => body
                .push(self.view_pairing_files_section())
                .push(self.view_address_section()),
            Tab::Developer => body.push(self.developer.as_ref().map(|tools| {
                let udid = device.udid.clone();
                tools
                    .view()
                    .map(move |m| Message::Developer(udid.clone(), m))
            })),
        };

        let tabs = [
            (t!("devices_tab_apps"), Tab::Apps),
            (t!("devices_tab_pairing"), Tab::Pairing),
            (t!("devices_tab_developer"), Tab::Developer),
        ];
        components::page(
            t!("nav_device_tools").to_string(),
            None,
            vec![components::tabs(tabs.map(|(label, tab)| {
                (label.to_string(), self.tab == tab, Message::SelectTab(tab))
            }))],
            body.into(),
        )
    }

    fn view_device_card<'a>(&'a self, device: &'a Device) -> Element<'a, Message> {
        let connection = match &device.usbmuxd_device {
            Some(d) => match &d.connection_type {
                idevice::usbmuxd::Connection::Usb => t!("devices_connection_usb"),
                idevice::usbmuxd::Connection::Network(_) => t!("devices_connection_wifi"),
                idevice::usbmuxd::Connection::Unknown(_) => t!("devices_connection_unknown"),
            },
            None if device.remote_address.is_some() => "VPN".into(),
            None => t!("devices_connection_local"),
        };
        let rescan = (!device.is_mac).then(|| {
            button(text(if self.loading {
                t!("utilities_loading")
            } else {
                t!("utilities_refresh_installed_apps")
            }))
            .on_press_maybe((!self.loading).then_some(Message::RefreshApps))
            .style(appearance::s_button)
        });

        components::card(
            column![
                row![
                    text(&device.name)
                        .font(appearance::bold_font())
                        .size(appearance::FONT_SUBHEAD)
                        .width(Fill),
                    components::status_pill(
                        components::StatusKind::Ok,
                        t!("devices_status_connected").to_string(),
                    ),
                    rescan,
                ]
                .spacing(appearance::SPACE_M)
                .align_y(Alignment::Center),
                row![
                    muted(format!("{connection} · {}", t!("devices_udid"))),
                    // Hidden until clicked; the Copy button still copies the real UDID.
                    container(
                        sensitive_text(device.udid.clone(), Mask::Full)
                            .font(appearance::mono_font())
                            .size(appearance::FONT_CAPTION)
                    )
                    .width(Fill),
                    button(text(t!("utilities_copy")))
                        .on_press(Message::CopyUdid(device.udid.clone()))
                        .style(appearance::s_button),
                ]
                .spacing(appearance::SPACE_S)
                .align_y(Alignment::Center),
            ]
            .spacing(appearance::SPACE_S)
            .into(),
        )
    }

    fn view_trust(&self) -> Element<'_, Message> {
        let trust_btn = button(text(if self.trust_loading {
            t!("utilities_pairing")
        } else {
            t!("devices_action_trust")
        }))
        .on_press_maybe((!self.trust_loading).then_some(Message::Trust))
        .style(appearance::p_button);

        components::card(components::list_row(
            None,
            t!("utilities_trust_device").to_string(),
            Some(t!("utilities_trust_helper").to_string()),
            Some(trust_btn.into()),
        ))
    }

    fn view_pairing_files_section(&self) -> Element<'_, Message> {
        let mut rows: Vec<Element<'_, Message>> = vec![components::list_row(
            None,
            t!("utilities_use_remote_pairing").to_string(),
            Some(t!("utilities_remote_pairing_helper").to_string()),
            Some(
                toggler(self.rppairing_enabled)
                    .on_toggle(Message::ToggleRPPairing)
                    .into(),
            ),
        )];

        if self.loading {
            rows.push(muted(t!("utilities_loading")));
        } else if let Some(error) = &self.installed_apps_error {
            rows.push(components::copyable_error(
                error.clone(),
                appearance::FONT_CAPTION,
            ));
        } else if self.installed_apps.is_empty() {
            rows.push(muted(t!("utilities_no_supported_apps")));
        }

        for app in &self.installed_apps {
            let install_btn = button(text(t!("utilities_install_pairing")))
                .on_press(Message::InstallPairingFile(app.clone()))
                .style(appearance::s_button);
            let app_row = components::list_row(
                None,
                app.app.to_string(),
                Some(app.bundle_id.clone().unwrap_or_else(|| "???".to_string())),
                Some(install_btn.into()),
            );
            let status = self.app_statuses.get(&Self::app_key(app));
            rows.push(
                column![app_row, status.map(view_status)]
                    .spacing(appearance::SPACE_S)
                    .into(),
            );
        }

        components::section(
            t!("utilities_pairing_files_section").to_string(),
            components::card(
                column![
                    muted(t!("utilities_pairing_files_explanation")),
                    components::list(rows)
                ]
                .spacing(appearance::SPACE_M)
                .into(),
            ),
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

        components::section(
            t!("remote_title").to_string(),
            components::card(
                column![
                    muted(t!("remote_helper")),
                    form,
                    self.address_status.as_ref().map(view_status)
                ]
                    .spacing(appearance::SPACE_M)
                    .into(),
            ),
        )
    }

    fn view_all_apps_section<'a>(&'a self, device: &'a Device) -> Element<'a, Message> {
        let content: Element<'a, Message> = match &self.all_apps {
            None => muted(t!("utilities_loading")),
            Some(Err(e)) => components::copyable_error(e.clone(), appearance::FONT_CAPTION),
            Some(Ok(apps)) if apps.is_empty() => muted(t!("device_apps_none")),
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
                // Says why the JIT buttons are greyed, and leads to what changes it.
                let needs_image = self.developer.as_ref().is_some_and(|d| d.needs_image())
                    && apps.iter().take(shown).any(|app| app.debuggable);
                let jit_hint = needs_image.then(|| {
                    row![
                        container(muted(format!("{}: {}", t!("dev_jit"), t!("dev_needs_image"))))
                            .width(Fill),
                        button(text(t!("devices_tab_developer")))
                            .on_press(Message::SelectTab(Tab::Developer))
                            .style(appearance::s_button),
                    ]
                    .spacing(appearance::SPACE_M)
                    .align_y(Alignment::Center)
                });
                let jit_notice = self
                    .developer
                    .as_ref()
                    .and_then(|tools| tools.view_notice(developer::Tool::Jit))
                    .map(|notice| {
                        notice.map(move |m| Message::Developer(device.udid.clone(), m))
                    });
                column![jit_hint, jit_notice, components::list(rows.collect()), show_all]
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

fn muted<'a>(content: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(content)
        .size(appearance::FONT_CAPTION)
        .style(|theme: &iced::Theme| text::Style {
            color: Some(appearance::muted_text(theme)),
        })
        .into()
}

fn view_status(status: &StatusMessage) -> Element<'_, Message> {
    if status.is_error {
        return components::copyable_error(status.text.clone(), appearance::FONT_CAPTION);
    }
    text(&status.text)
        .size(appearance::FONT_CAPTION)
        .style(|theme: &iced::Theme| text::Style {
            color: Some(theme.seed().success),
        })
        .into()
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
