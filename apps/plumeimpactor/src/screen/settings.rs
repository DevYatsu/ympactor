use std::collections::HashMap;

use iced::widget::{button, checkbox, column, container, pick_list, row, scrollable, text};
use iced::{Alignment, Element, Fill, Task};
use plume_store::AccountStore;
use rust_i18n::t;

use crate::appearance;
use crate::screen::components;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub name: String,
    pub id: String,
}

impl std::fmt::Display for Team {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.name, self.id)
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    ShowLogin,
    SelectAccount(usize),
    RemoveAccount(usize),
    ExportP12,
    SelectTeam(String, String),
    FetchTeams(String),
    TeamsLoaded(String, Result<Vec<Team>, String>),
    ToggleAutoStart(bool),
    SelectLocale(Option<String>),
    ResetAnisetteData,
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

#[derive(Debug)]
pub struct SettingsScreen {
    teams: HashMap<String, Vec<Team>>,
    teams_errors: HashMap<String, String>,
    loading_teams: Option<String>,
}

impl SettingsScreen {
    pub fn new() -> Self {
        Self {
            teams: HashMap::new(),
            teams_errors: HashMap::new(),
            loading_teams: None,
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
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
            Message::SelectLocale(_) => Task::none(),
            Message::ResetAnisetteData => Task::none(),
            _ => Task::none(),
        }
    }

    pub fn view<'a>(
        &'a self,
        account_store: &'a Option<AccountStore>,
        selected_locale: &'a Option<String>,
        exporting_p12: bool,
    ) -> Element<'a, Message> {
        let Some(store) = account_store else {
            return column![text(t!("settings_loading_accounts"))]
                .spacing(appearance::THEME_PADDING)
                .padding(appearance::THEME_PADDING)
                .into();
        };

        let mut accounts: Vec<_> = store.accounts().iter().collect();
        accounts.sort_by_key(|(email, _)| *email);

        let selected_index = store
            .selected_account()
            .and_then(|acc| accounts.iter().position(|(e, _)| *e == acc.email()));

        let mut content = column![].spacing(appearance::THEME_PADDING * 2.0);

        // Apple account section
        content = content.push(self.view_account_section(&accounts, selected_index));

        // Certificate section
        content = content.push(self.view_certificate_section(exporting_p12));

        // App section
        content = content.push(self.view_app_section(selected_locale));

        // Troubleshooting section
        content = content.push(self.view_troubleshooting_section());

        container(scrollable(content))
            .padding(appearance::THEME_PADDING)
            .into()
    }

    fn view_account_section<'a>(
        &'a self,
        accounts: &[(&'a String, &'a plume_store::GsaAccount)],
        selected_index: Option<usize>,
    ) -> Element<'a, Message> {
        let mut section = column![].spacing(appearance::THEME_PADDING);
        section = section.push(components::section_title(
            t!("settings_section_account").to_string(),
        ));

        if accounts.is_empty() {
            section = section.push(text(t!("settings_no_accounts_yet")));
        } else {
            let mut account_list = column![].spacing(4);

            for (index, (email, account)) in accounts.iter().enumerate() {
                let is_selected = Some(index) == selected_index;
                let marker = if is_selected { "●" } else { "○" };
                let style = if is_selected {
                    appearance::p_button
                } else {
                    appearance::s_button
                };

                let account_button = button(
                    text(format!("{} {}", marker, account.email()))
                        .size(appearance::THEME_FONT_SIZE)
                        .align_x(Alignment::Start),
                )
                .on_press(Message::SelectAccount(index))
                .style(style)
                .width(Fill);

                let mut account_row = row![account_button].spacing(appearance::THEME_PADDING);

                if is_selected {
                    let team_id = account.team_id();
                    let is_loading = self.loading_teams.as_ref() == Some(email);
                    let teams = self.teams.get(*email).cloned().unwrap_or_default();
                    let teams_error = self.teams_errors.get(*email).cloned();

                    if let Some(ref err) = teams_error {
                        let retry = button(text(t!("settings_retry")))
                            .on_press(Message::FetchTeams((*email).clone()))
                            .style(appearance::s_button);
                        account_row = account_row.push(
                            row![
                                components::copyable_error(
                                    t!("settings_couldnt_load_teams", error = err.clone())
                                        .to_string(),
                                    appearance::THEME_FONT_SIZE_SMALL,
                                ),
                                retry,
                            ]
                            .spacing(4),
                        );
                    } else {
                        let current_team = if !team_id.is_empty() {
                            teams.iter().find(|t| t.id == *team_id).cloned()
                        } else {
                            None
                        };

                        let placeholder = if is_loading {
                            t!("settings_loading_teams").to_string()
                        } else if !team_id.is_empty() {
                            team_id.to_string()
                        } else {
                            t!("settings_select_teams").to_string()
                        };

                        let email_owned = email.to_string();

                        let team_pick = pick_list(teams, current_team, move |selected: Team| {
                            Message::SelectTeam(email_owned.clone(), selected.id)
                        })
                        .placeholder(placeholder)
                        .on_open(Message::FetchTeams(email.to_string()))
                        .style(appearance::s_pick_list)
                        .width(Fill);

                        account_row = account_row.push(team_pick);
                    }
                }

                account_list = account_list.push(account_row);
            }

            section = section.push(account_list);
        }

        let helper = text(t!("settings_account_helper"))
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            });
        section = section.push(helper);

        let mut buttons = row![
            button(text(t!("settings_add_account")))
                .on_press(Message::ShowLogin)
                .style(appearance::s_button)
        ]
        .spacing(appearance::THEME_PADDING);

        if let Some(index) = selected_index {
            buttons = buttons.push(
                button(text(t!("settings_remove_account")))
                    .on_press(Message::RemoveAccount(index))
                    .style(appearance::d_button),
            );
        }

        section = section.push(buttons);
        section.into()
    }

    fn view_certificate_section(&self, exporting_p12: bool) -> Element<'_, Message> {
        let export_btn = button(text(if exporting_p12 {
            t!("settings_exporting").to_string()
        } else {
            t!("settings_export_p12").to_string()
        }))
        .on_press_maybe(if exporting_p12 {
            None
        } else {
            Some(Message::ExportP12)
        })
        .style(appearance::s_button);

        let helper = text(t!("settings_certificate_helper"))
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            });

        column![
            components::section_title(t!("settings_section_certificate").to_string()),
            export_btn,
            helper,
        ]
        .spacing(appearance::THEME_PADDING)
        .into()
    }

    fn view_app_section<'a>(&'a self, selected_locale: &'a Option<String>) -> Element<'a, Message> {
        let auto_start_enabled = crate::startup::auto_start_enabled();

        let auto_start_checkbox = checkbox(auto_start_enabled)
            .label(t!("settings_launch_on_startup"))
            .on_toggle(Message::ToggleAutoStart);

        let auto_start_helper = text(t!("settings_app_helper"))
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            });

        let language_picker = self.view_language_picker(selected_locale);

        column![
            components::section_title(t!("settings_section_app").to_string()),
            auto_start_checkbox,
            auto_start_helper,
            language_picker,
        ]
        .spacing(appearance::THEME_PADDING)
        .into()
    }

    fn view_troubleshooting_section(&self) -> Element<'_, Message> {
        let reset_btn = button(text(t!("settings_reset_adi")))
            .on_press(Message::ResetAnisetteData)
            .style(appearance::d_button);

        let helper = text(t!("settings_troubleshooting_helper"))
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            });

        column![
            components::section_title(t!("settings_section_troubleshooting").to_string()),
            reset_btn,
            helper,
        ]
        .spacing(appearance::THEME_PADDING)
        .into()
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

        let picker = pick_list(choices, Some(current), |choice: LocaleChoice| {
            Message::SelectLocale(choice.code().map(|s| s.to_string()))
        })
        .style(appearance::s_pick_list);

        components::field(
            t!("settings_language").to_string(),
            None,
            picker.into(),
        )
    }
}
