use std::collections::HashMap;
use std::path::{Path, PathBuf};

use iced::widget::{button, checkbox, column, pick_list, row, text, text_input};
use iced::{Element, Task};
use plume_core::{AnisetteServer, DEFAULT_ANISETTE_URL, own_certificate};
use plume_store::AccountStore;
use rust_i18n::t;

use super::signing_assets::{self, AssetsState};
use crate::appearance;
use crate::screen::components;
use crate::screen::install_error;
use crate::screen::sensitive_text::{Mask, sensitive_text};
use crate::signing_assets::{Removal, SigningAssets};
use crate::subscriptions::{own_certificate_dir, own_certificate_error, run_in_background};
use crate::updates::Release;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub name: String,
    pub id: String,
}

impl std::fmt::Display for Team {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The ID is shown blurred beside the picker, never in its plain-text label.
        write!(f, "{}", self.name)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum UpdateStatus {
    #[default]
    Unknown,
    Checking,
    UpToDate,
    Available(Release),
    Downloading(Release),
    /// Downloaded; installed when the user restarts the app.
    Ready(Release),
    Installing(Release),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Account,
    Signing,
    About,
}

#[derive(Debug, Clone)]
pub enum Message {
    SelectTab(Tab),
    ShowLogin,
    SelectAccount(usize),
    RemoveAccount(usize),
    ExportP12,
    ChooseCertificate,
    /// The .p12 file and its provisioning profile.
    CertificateChosen(Vec<PathBuf>),
    EditCertificatePassword(String),
    ImportCertificate,
    CertificateImported(Result<(), String>),
    RemoveCertificate,
    SelectTeam(String, String),
    FetchTeams(String),
    TeamsLoaded(String, Result<Vec<Team>, String>),
    ToggleAutoStart(bool),
    SelectRefreshDays(i64),
    SelectLocale(Option<String>),
    /// `None` for the theme of the system.
    SelectTheme(Option<bool>),
    ResetAnisetteData,
    /// `None` for the default server.
    SelectAnisetteServer(Option<String>),
    EditAnisetteServer(String),
    /// Handled by the root.
    Fix(install_error::Fix),
    OpenLink(std::borrow::Cow<'static, str>),
    CheckForUpdates,
    DownloadUpdate(Release),
    InstallUpdate,
    LoadAssets,
    AssetsLoaded(Result<SigningAssets, String>),
    RemoveAsset(Removal),
    /// Shows or hides the extensions of the app with this identifier.
    ToggleExtensions(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleChoice {
    code: Option<String>,
}

impl LocaleChoice {
    fn system() -> Self {
        Self { code: None }
    }

    fn explicit(code: String) -> Self {
        Self { code: Some(code) }
    }

    fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }
}

impl std::fmt::Display for LocaleChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.code {
            None => write!(f, "{}", rust_i18n::t!("settings_system_language")),
            Some(code) => {
                let name = rust_i18n::t!("_language_name", locale = code);
                write!(f, "{}", name)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ServerChoice {
    name: String,
    /// `None` for the default server.
    address: Option<String>,
}

impl std::fmt::Display for ServerChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name)
    }
}

/// The servers to pick from, starting with the default one, and the one in use.
fn server_choices(
    servers: &[AnisetteServer],
    selected: Option<&str>,
) -> (Vec<ServerChoice>, ServerChoice) {
    let mut choices = vec![ServerChoice {
        name: t!("settings_anisette_default").to_string(),
        address: None,
    }];
    #[cfg(target_os = "macos")]
    choices.push(ServerChoice {
        name: t!("settings_anisette_local").to_string(),
        address: Some(plume_core::LOCAL_ANISETTE.to_string()),
    });
    choices.extend(
        servers
            .iter()
            .filter(|server| server.address != DEFAULT_ANISETTE_URL)
            .map(|server| ServerChoice {
                name: server.name.clone(),
                address: Some(server.address.clone()),
            }),
    );
    let listed = choices
        .iter()
        .find(|choice| choice.address.as_deref() == selected)
        .cloned();
    let current = listed.unwrap_or_else(|| {
        let own = ServerChoice {
            name: selected.unwrap_or_default().to_string(),
            address: selected.map(str::to_string),
        };
        choices.push(own.clone());
        own
    });
    (choices, current)
}

/// The address of a server as it is saved, or `None` when it can't be one. HTTP is allowed: a
/// server of one's own is often on the local network.
fn server_address(input: &str) -> Option<String> {
    let url = reqwest::Url::parse(input.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.query().is_none() && url.fragment().is_none())
        .then(|| url.as_str().trim_end_matches('/').to_string())
}

fn own_certificate_label() -> Option<String> {
    let profile = own_certificate::profile(&own_certificate_dir())?;
    let expires_at = std::time::SystemTime::from(*profile.expiration_date());
    let expires = signing_assets::expires_on(expires_at.into());
    Some(format!("{} · {expires}", profile.name()))
}

/// The .p12 file and the provisioning profile, when both were picked.
fn certificate_files(paths: &[PathBuf]) -> Option<(&Path, &Path)> {
    let find = |extensions: &[&str]| {
        paths.iter().map(PathBuf::as_path).find(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|e| extensions.iter().any(|known| e.eq_ignore_ascii_case(known)))
        })
    };
    Some((find(P12_EXTENSIONS)?, find(PROFILE_EXTENSIONS)?))
}

const P12_EXTENSIONS: &[&str] = &["p12", "pfx"];
const PROFILE_EXTENSIONS: &[&str] = &["mobileprovision"];

#[derive(Debug)]
pub struct SettingsScreen {
    pub tab: Tab,
    teams: HashMap<String, Vec<Team>>,
    teams_errors: HashMap<String, String>,
    loading_teams: Option<String>,
    /// The address being typed.
    server_input: String,
    /// The name and expiry of the user's own certificate, once imported.
    own_certificate: Option<String>,
    /// The files to import, until their password is entered.
    certificate_files: Vec<PathBuf>,
    certificate_password: String,
    certificate_error: Option<String>,
    pub assets: AssetsState,
}

impl SettingsScreen {
    pub fn new() -> Self {
        Self {
            tab: Tab::default(),
            teams: HashMap::new(),
            teams_errors: HashMap::new(),
            loading_teams: None,
            server_input: String::new(),
            own_certificate: own_certificate_label(),
            certificate_files: Vec::new(),
            certificate_password: String::new(),
            certificate_error: None,
            assets: AssetsState::default(),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectTab(tab) => {
                self.tab = tab;
                components::scroll_to_top()
            }
            Message::FetchTeams(ref email) => {
                self.loading_teams = Some(email.clone());
                self.teams_errors.remove(email);
                Task::none()
            }
            Message::TeamsLoaded(email, result) => {
                self.loading_teams = None;
                match result {
                    Ok(teams) => {
                        self.teams.insert(email.clone(), teams);
                        self.teams_errors.remove(&email);
                    }
                    Err(e) => {
                        self.teams_errors.insert(email, e);
                    }
                }
                Task::none()
            }
            Message::ToggleAutoStart(_) => Task::none(),
            Message::SelectTeam(_, _) => Task::none(),
            Message::AssetsLoaded(result) => {
                self.assets.finish(result);
                Task::none()
            }
            Message::ToggleExtensions(identifier) => {
                self.assets.toggle_extensions(identifier);
                Task::none()
            }
            Message::SelectLocale(_) => Task::none(),
            Message::ResetAnisetteData => Task::none(),
            Message::EditAnisetteServer(input) => {
                self.server_input = input;
                Task::none()
            }
            Message::SelectAnisetteServer(_) => {
                self.server_input.clear();
                Task::none()
            }
            Message::ChooseCertificate => {
                self.certificate_error = None;
                Task::perform(
                    async {
                        let extensions = [P12_EXTENSIONS, PROFILE_EXTENSIONS].concat();
                        rfd::AsyncFileDialog::new()
                            .set_title(t!("settings_own_certificate_choose"))
                            .add_filter(".p12, .mobileprovision", &extensions)
                            .pick_files()
                            .await
                    },
                    |files| {
                        let files = files.unwrap_or_default();
                        Message::CertificateChosen(files.iter().map(|f| f.path().into()).collect())
                    },
                )
            }
            Message::CertificateChosen(files) => {
                if certificate_files(&files).is_some() {
                    self.certificate_files = files;
                } else if !files.is_empty() {
                    self.certificate_error = Some(t!("settings_own_certificate_choose").into());
                }
                Task::none()
            }
            Message::EditCertificatePassword(password) => {
                self.certificate_password = password;
                Task::none()
            }
            Message::ImportCertificate => {
                let Some((p12, profile)) = certificate_files(&self.certificate_files) else {
                    return Task::none();
                };
                let (p12, profile) = (p12.to_path_buf(), profile.to_path_buf());
                let password = self.certificate_password.clone();
                // The keychain can show a prompt.
                run_in_background(
                    move || async move {
                        let read = |path| std::fs::read(path).map_err(|e| e.to_string());
                        let (p12, profile) = (read(p12)?, read(profile)?);
                        own_certificate::import(&own_certificate_dir(), &p12, &password, &profile)
                            .map_err(own_certificate_error)
                    },
                    Message::CertificateImported,
                )
            }
            Message::CertificateImported(result) => {
                self.certificate_error = result.err();
                self.certificate_password.clear();
                // Any other error needs other files.
                if self.certificate_error.as_deref() != Some(&*t!("certificate_wrong_password")) {
                    self.certificate_files.clear();
                }
                self.own_certificate = own_certificate_label();
                Task::none()
            }
            Message::RemoveCertificate => {
                let removed = own_certificate::remove(&own_certificate_dir());
                self.certificate_error = removed.err().map(own_certificate_error);
                self.own_certificate = own_certificate_label();
                Task::none()
            }
            Message::OpenLink(url) => {
                let _ = open::that(url.as_ref());
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub fn view<'a>(
        &'a self,
        account_store: &'a Option<AccountStore>,
        selected_locale: &'a Option<String>,
        exporting_p12: bool,
        updates: &'a UpdateStatus,
    ) -> Element<'a, Message> {
        let Some(store) = account_store else {
            return components::page(
                t!("nav_settings").to_string(),
                None,
                Vec::new(),
                column![text(t!("settings_loading_accounts"))]
                    .spacing(appearance::SPACE_M)
                    .into(),
            );
        };

        let mut accounts: Vec<_> = store.accounts().iter().collect();
        accounts.sort_by_key(|(email, _)| *email);

        let selected_index = store
            .selected_account()
            .and_then(|acc| accounts.iter().position(|(e, _)| *e == acc.email()));

        let body = match self.tab {
            Tab::General => column![self.view_app_section(selected_locale, store)],
            Tab::Account => column![
                self.view_account_section(&accounts, selected_index),
                self.view_anisette_section(store.anisette_server()),
            ],
            Tab::Signing => column![
                self.view_certificate_section(exporting_p12),
                signing_assets::view(
                    &self.assets,
                    store.selected_account().is_some(),
                    |serial| {
                        store
                            .refreshes()
                            .values()
                            .flat_map(|device| &device.apps)
                            .filter(|app| app.certificate_serial.as_deref() == Some(serial))
                            .count()
                    },
                ),
            ],
            Tab::About => column![self.view_about_section(updates)],
        };

        let tabs = [
            (t!("settings_general"), Tab::General),
            (t!("settings_section_account"), Tab::Account),
            (t!("options_signing"), Tab::Signing),
            (t!("settings_section_about"), Tab::About),
        ];
        components::page(
            t!("nav_settings").to_string(),
            None,
            vec![components::tabs(tabs.map(|(label, tab)| {
                (label.to_string(), self.tab == tab, Message::SelectTab(tab))
            }))],
            body.spacing(appearance::SPACE_L).into(),
        )
    }

    fn view_account_section<'a>(
        &'a self,
        accounts: &[(&'a String, &'a plume_store::GsaAccount)],
        selected_index: Option<usize>,
    ) -> Element<'a, Message> {
        let mut rows: Vec<Element<'a, Message>> = Vec::new();

        if accounts.is_empty() {
            rows.push(
                text(t!("settings_no_accounts_yet"))
                    .size(appearance::FONT_BODY)
                    .style(|theme: &iced::Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    })
                    .into(),
            );
        } else {
            for (index, (email, account)) in accounts.iter().enumerate() {
                let is_selected = Some(index) == selected_index;

                let select_btn = button(text(if is_selected {
                    t!("settings_selected").to_string()
                } else {
                    t!("settings_select").to_string()
                }))
                .on_press_maybe(if is_selected {
                    None
                } else {
                    Some(Message::SelectAccount(index))
                })
                .style(if is_selected {
                    appearance::p_button
                } else {
                    appearance::s_button
                });

                let mut subtitle = None;
                let mut fix_btn = None;
                if is_selected {
                    let team_id = account.team_id();
                    let is_loading = self.loading_teams.as_ref() == Some(*email);
                    let teams = self.teams.get(*email).cloned().unwrap_or_default();
                    let teams_error = self.teams_errors.get(*email).cloned();

                    if let Some(ref err) = teams_error {
                        subtitle = Some(
                            t!("settings_couldnt_load_teams", error = err.clone()).to_string(),
                        );
                        fix_btn = install_error::fix_button(err, Message::Fix);
                    } else {
                        let current_team = if !team_id.is_empty() {
                            teams.iter().find(|t| t.id == *team_id).cloned()
                        } else {
                            None
                        };

                        let placeholder = if is_loading {
                            t!("settings_loading_teams").to_string()
                        } else {
                            t!("settings_select_teams").to_string()
                        };

                        let email_owned = email.to_string();

                        let team_pick = pick_list(current_team, teams, ToString::to_string)
                            .on_select(move |selected: Team| {
                                Message::SelectTeam(email_owned.clone(), selected.id)
                            })
                        .placeholder(placeholder)
                        .on_open(Message::FetchTeams(email.to_string()))
                        .style(appearance::s_pick_list);

                        let mut team_control = row![]
                            .spacing(appearance::SPACE_M)
                            .align_y(iced::Alignment::Center);
                        if !team_id.is_empty() {
                            team_control = team_control.push(
                                sensitive_text(team_id.to_string(), Mask::Blur)
                                    .font(appearance::mono_font())
                                    .size(appearance::FONT_CAPTION)
                                    .no_wrap(),
                            );
                        }
                        team_control = team_control.push(team_pick);

                        // The team picker goes below the account row, not as a trailing element.
                        rows.push(components::list_row_widget(
                            None,
                            sensitive_text(account.email().clone(), Mask::Email)
                                .size(appearance::FONT_BODY)
                                .into(),
                            Some(t!("settings_team").to_string()),
                            Some(team_control.into()),
                        ));
                        continue;
                    }
                }

                rows.push(components::list_row_widget(
                    None,
                    sensitive_text(account.email().clone(), Mask::Email)
                        .size(appearance::FONT_BODY)
                        .into(),
                    subtitle,
                    Some(
                        row![select_btn]
                            .push(fix_btn)
                            .spacing(appearance::SPACE_S)
                            .into(),
                    ),
                ));
            }
        }

        // Add / remove sit on the right of a footer under the account rows, next to the helper text.
        let mut action_buttons = row![
            button(text(t!("settings_add_account")))
                .on_press(Message::ShowLogin)
                .style(appearance::s_button),
        ]
        .spacing(appearance::SPACE_S)
        .align_y(iced::Alignment::Center);

        if let Some(index) = selected_index {
            action_buttons = action_buttons.push(
                button(text(t!("settings_remove_account")))
                    .on_press(Message::RemoveAccount(index))
                    .style(appearance::q_button),
            );
        }

        let footer = row![
            text(t!("settings_account_helper"))
                .size(appearance::FONT_CAPTION)
                .width(iced::Fill)
                .style(|theme: &iced::Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                }),
            action_buttons,
        ]
        .spacing(appearance::SPACE_M)
        .align_y(iced::Alignment::Center);

        components::card(
            column![components::list(rows), footer]
                .spacing(appearance::SPACE_M)
                .into(),
        )
    }

    fn view_certificate_section(&self, exporting_p12: bool) -> Element<'_, Message> {
        let export_btn = button(text(if exporting_p12 {
            t!("settings_exporting").to_string()
        } else {
            t!("settings_action_export").to_string()
        }))
        .on_press_maybe(if exporting_p12 {
            None
        } else {
            Some(Message::ExportP12)
        })
        .style(appearance::s_button);

        let row = components::list_row(
            None,
            t!("settings_export_p12").to_string(),
            Some(t!("settings_certificate_helper").to_string()),
            Some(export_btn.into()),
        );

        components::section(
            t!("settings_section_certificate").to_string(),
            components::card(components::list(vec![row, self.view_own_certificate()])),
        )
    }

    fn view_own_certificate(&self) -> Element<'_, Message> {
        let action: Element<'_, Message> = if !self.certificate_files.is_empty() {
            row![
                text_input(
                    t!("settings_own_certificate_password"),
                    &self.certificate_password
                )
                .style(appearance::s_text_input)
                .secure(true)
                .on_input(Message::EditCertificatePassword)
                .on_submit(Message::ImportCertificate)
                .padding(8)
                .width(200),
                button(text(t!("settings_own_certificate_import")))
                    .on_press(Message::ImportCertificate)
                    .style(appearance::p_button),
            ]
            .spacing(appearance::SPACE_S)
            .align_y(iced::Alignment::Center)
            .into()
        } else if self.own_certificate.is_some() {
            button(text(t!("settings_remove_account")))
                .on_press(Message::RemoveCertificate)
                .style(appearance::q_button)
                .into()
        } else {
            button(text(t!("settings_own_certificate_import")))
                .on_press(Message::ChooseCertificate)
                .style(appearance::s_button)
                .into()
        };

        let subtitle = match (&self.certificate_error, &self.own_certificate) {
            (Some(error), _) => error.clone(),
            (None, Some(label)) => label.clone(),
            (None, None) => t!("settings_own_certificate_helper").to_string(),
        };
        components::list_row(
            None,
            t!("settings_own_certificate").to_string(),
            Some(subtitle),
            Some(action),
        )
    }

    fn view_app_section<'a>(
        &'a self,
        selected_locale: &'a Option<String>,
        store: &AccountStore,
    ) -> Element<'a, Message> {
        let auto_start_enabled = crate::startup::auto_start_enabled();

        // The row title already names the setting.
        let auto_start_checkbox = checkbox(auto_start_enabled).on_toggle(Message::ToggleAutoStart);

        let auto_start_row = components::list_row(
            None,
            t!("settings_launch_on_startup").to_string(),
            Some(t!("settings_app_helper").to_string()),
            Some(auto_start_checkbox.into()),
        );

        // Apps signed with a free Apple ID last 7 days.
        let refresh_days_row = components::list_row(
            None,
            t!("settings_refresh_days").to_string(),
            Some(t!("settings_refresh_days_helper").to_string()),
            Some(
                pick_list(Some(store.refresh_days()), [1, 2, 3, 4, 5, 6], ToString::to_string)
                    .on_select(Message::SelectRefreshDays)
                    .style(appearance::s_pick_list)
                    .into(),
            ),
        );

        let language_picker = self.view_language_picker(selected_locale);
        let language_row = components::list_row(
            None,
            t!("settings_language").to_string(),
            None,
            Some(language_picker),
        );

        let themes = [
            (t!("settings_system_language"), None),
            (t!("settings_theme_light"), Some(false)),
            (t!("settings_theme_dark"), Some(true)),
        ];
        let theme_row = components::list_row(
            None,
            t!("settings_theme").to_string(),
            None,
            Some(components::tabs(themes.map(|(label, is_dark)| {
                (
                    label.to_string(),
                    store.is_dark() == is_dark,
                    Message::SelectTheme(is_dark),
                )
            }))),
        );

        components::card(components::list(vec![
            auto_start_row,
            refresh_days_row,
            theme_row,
            language_row,
        ]))
    }

    fn view_anisette_section(&self, selected: Option<&str>) -> Element<'_, Message> {
        let (choices, current) = server_choices(&plume_core::anisette_servers(), selected);
        let server_row = components::list_row(
            None,
            t!("settings_anisette_server").to_string(),
            Some(t!("settings_anisette_server_helper").to_string()),
            Some(
                pick_list(Some(current), choices, ToString::to_string)
                    .on_select(|choice: ServerChoice| Message::SelectAnisetteServer(choice.address))
                    .style(appearance::s_pick_list)
                    .into(),
            ),
        );

        let save = server_address(&self.server_input)
            .map(|address| Message::SelectAnisetteServer(Some(address)));
        let custom_row = components::list_row(
            None,
            t!("settings_anisette_custom").to_string(),
            None,
            Some(
                row![
                    text_input("https://", &self.server_input)
                        .style(appearance::s_text_input)
                        .on_input(Message::EditAnisetteServer)
                        .on_submit_maybe(save.clone())
                        .padding(8)
                        .width(260),
                    button(text(t!("settings_anisette_use")))
                        .on_press_maybe(save)
                        .style(appearance::s_button),
                ]
                .spacing(appearance::SPACE_S)
                .align_y(iced::Alignment::Center)
                .into(),
            ),
        );

        // The identity of the Mac itself can't be replaced.
        #[cfg(target_os = "macos")]
        let can_reset = selected != Some(plume_core::LOCAL_ANISETTE);
        #[cfg(not(target_os = "macos"))]
        let can_reset = true;
        let reset_btn = can_reset.then(|| {
            button(text(t!("settings_action_reset")))
                .on_press(Message::ResetAnisetteData)
                .style(appearance::q_button)
                .into()
        });
        let helper = if can_reset {
            t!("settings_troubleshooting_helper")
        } else {
            t!("settings_identity_this_mac")
        };

        let row = components::list_row(
            None,
            t!("settings_reset_adi").to_string(),
            Some(helper.to_string()),
            reset_btn,
        );

        components::section(
            t!("settings_section_troubleshooting").to_string(),
            components::card(components::list(vec![row, server_row, custom_row])),
        )
    }

    fn view_about_section<'a>(&'a self, updates: &'a UpdateStatus) -> Element<'a, Message> {
        let version = env!("CARGO_PKG_VERSION");

        let status = match updates {
            UpdateStatus::Available(release) => {
                Some(t!("update_available", version = release.version))
            }
            UpdateStatus::Downloading(release) => {
                Some(t!("update_downloading", version = release.version))
            }
            UpdateStatus::Ready(release) => Some(t!("update_ready", version = release.version)),
            UpdateStatus::Installing(_) => Some(t!("update_installing")),
            UpdateStatus::UpToDate => Some(t!("update_none")),
            UpdateStatus::Unknown | UpdateStatus::Checking => None,
        };

        let action = match updates {
            UpdateStatus::Available(release) => button(text(t!("update_download")))
                .on_press(if release.download.is_some() {
                    Message::DownloadUpdate(release.clone())
                } else {
                    Message::OpenLink(release.url.clone().into())
                })
                .style(appearance::p_button),
            UpdateStatus::Downloading(_) => {
                button(text(t!("update_download"))).style(appearance::p_button)
            }
            UpdateStatus::Ready(_) => button(text(t!("update_restart")))
                .on_press(Message::InstallUpdate)
                .style(appearance::p_button),
            UpdateStatus::Installing(_) => {
                button(text(t!("update_restart"))).style(appearance::p_button)
            }
            UpdateStatus::Checking => {
                button(text(t!("update_check"))).style(appearance::s_button)
            }
            UpdateStatus::Unknown | UpdateStatus::UpToDate => button(text(t!("update_check")))
                .on_press(Message::CheckForUpdates)
                .style(appearance::s_button),
        };

        let version_row = components::list_row(
            None,
            t!("settings_version").to_string(),
            Some(match status {
                Some(status) => format!("{version} · {status}"),
                None => version.to_string(),
            }),
            Some(action.into()),
        );

        let github_btn = button(text(t!("star_us")))
            .on_press(Message::OpenLink("https://github.com/DevYatsu/ympactor".into()))
            .style(appearance::s_button);

        let github_row = components::list_row(
            None,
            t!("settings_github").to_string(),
            None,
            Some(github_btn.into()),
        );

        components::card(components::list(vec![version_row, github_row]))
    }

    fn view_language_picker<'a>(
        &'a self,
        selected_locale: &'a Option<String>,
    ) -> Element<'a, Message> {
        let mut codes: Vec<String> = rust_i18n::available_locales!()
            .into_iter()
            .map(|s| s.to_string())
            .collect();
        codes.sort();

        let mut choices: Vec<LocaleChoice> = Vec::with_capacity(codes.len() + 1);
        choices.push(LocaleChoice::system());
        choices.extend(codes.into_iter().map(LocaleChoice::explicit));

        let current = match selected_locale {
            None => LocaleChoice::system(),
            Some(code) => LocaleChoice::explicit(code.clone()),
        };

        pick_list(Some(current), choices, ToString::to_string)
            .on_select(|choice: LocaleChoice| {
                Message::SelectLocale(choice.code().map(|s| s.to_string()))
            })
        .style(appearance::s_pick_list)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_in_use_is_shown_even_when_it_is_not_listed() {
        let server = |name: &str, address: &str| AnisetteServer {
            name: name.to_string(),
            address: address.to_string(),
        };
        let servers = [server("a", "https://a.example"), server("b", DEFAULT_ANISETTE_URL)];

        let (choices, current) = server_choices(&servers, None);
        assert_eq!(choices.len(), if cfg!(target_os = "macos") { 3 } else { 2 });
        assert_eq!(current, choices[0]);
        #[cfg(target_os = "macos")]
        assert_eq!(server_choices(&servers, Some(plume_core::LOCAL_ANISETTE)).1, choices[1]);
        assert_eq!(server_choices(&servers, Some("https://a.example")).1.name, "a");
        let own = "http://192.168.1.2:6969";
        assert_eq!(server_choices(&servers, Some(own)).1.name, own);
    }

    #[test]
    fn a_certificate_needs_both_of_its_files() {
        let (p12, profile) = (PathBuf::from("a.P12"), PathBuf::from("b.mobileprovision"));
        let files = [profile.clone(), p12.clone()];
        assert_eq!(certificate_files(&files), Some((p12.as_path(), profile.as_path())));
        assert_eq!(certificate_files(&files[..1]), None);
    }

    #[test]
    fn only_web_addresses_are_accepted_as_a_server() {
        for (input, expected) in [
            (" https://ani.example.com/ ", Some("https://ani.example.com")),
            ("http://192.168.1.2:6969", Some("http://192.168.1.2:6969")),
            ("https://example.com/anisette/", Some("https://example.com/anisette")),
            ("ani.example.com", None),
            ("ftp://example.com", None),
            ("https://", None),
            ("", None),
        ] {
            assert_eq!(server_address(input).as_deref(), expected, "{input}");
        }
    }
}
