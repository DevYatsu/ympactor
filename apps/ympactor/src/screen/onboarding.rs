use std::time::Instant;

use iced::widget::{button, column, container, progress_bar, row, scrollable, text};
use iced::{Alignment, Element, Fill, Task};
use plume_utils::Device;
use rust_i18n::t;

use crate::appearance;
use crate::screen::components;
use crate::screen::install_error;
use crate::screen::login;
use crate::screen::progress;
use crate::screen::scene;
use crate::screen::settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    SignIn,
    Team,
    Device,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Moves the scene of the first page.
    Frame(Instant),
    GetStarted,
    /// Handled by the root, which owns the reset confirmation dialog.
    ResetAnisette,
    /// Handled by the root.
    Fix(install_error::Fix),
    Login(login::Message),
    SelectTeam(String),
    ContinueTeam(String),
    RetryTeams,
    TrustDevice,
    PairResult(Result<(), String>),
    TeamsLoaded(Result<Vec<settings::Team>, String>),
    AutoAdvance,
    Finish,
}

pub struct OnboardingScreen {
    step: Step,
    scene_start: Option<Instant>,
    scene_seconds: f32,
    login_form: login::LoginForm,
    teams: Vec<settings::Team>,
    teams_loading: bool,
    teams_error: Option<String>,
    selected_team_id: Option<String>,
    pairing_in_progress: bool,
    pair_result: Option<Result<(), String>>,
}

impl OnboardingScreen {
    pub fn new() -> Self {
        Self {
            step: Step::Welcome,
            scene_start: None,
            scene_seconds: 0.0,
            login_form: login::LoginForm::new(),
            teams: Vec::new(),
            teams_loading: false,
            teams_error: None,
            selected_team_id: None,
            pairing_in_progress: false,
            pair_result: None,
        }
    }

    /// Whether the scene of the first page still plays.
    pub fn is_moving(&self) -> bool {
        self.step == Step::Welcome && self.scene_seconds < scene::SECONDS
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Frame(now) => {
                let start = *self.scene_start.get_or_insert(now);
                self.scene_seconds = now.duration_since(start).as_secs_f32();
                Task::none()
            }
            Message::ResetAnisette | Message::Fix(_) => Task::none(),
            Message::GetStarted => {
                self.step = Step::SignIn;
                Task::none()
            }
            Message::Login(msg) => {
                if let login::Message::ResetAnisette = msg {
                    return Task::done(Message::ResetAnisette);
                }
                if let login::Message::LoginSuccess(_) = msg {
                    self.step = Step::Team;
                    self.teams_loading = true;
                    self.teams_error = None;
                    return Task::none();
                }
                if let login::Message::LoginCancel = msg {
                    self.step = Step::Welcome;
                }
                let task = self.login_form.update(msg);
                task.map(Message::Login)
            }
            Message::SelectTeam(team_id) => {
                self.selected_team_id = Some(team_id);
                Task::none()
            }
            Message::ContinueTeam(_) => {
                self.step = Step::Device;
                Task::none()
            }
            Message::RetryTeams => {
                self.teams_loading = true;
                self.teams_error = None;
                Task::none()
            }
            Message::TrustDevice => {
                self.pairing_in_progress = true;
                self.pair_result = None;
                Task::none()
            }
            Message::PairResult(result) => {
                self.pairing_in_progress = false;
                self.pair_result = Some(result);
                Task::none()
            }
            Message::TeamsLoaded(result) => {
                self.teams_loading = false;
                match result {
                    Ok(teams) => {
                        let first_team_id = teams.first().map(|t| t.id.clone());
                        self.teams = teams;
                        self.teams_error = None;
                        if self.teams.len() == 1
                            && let Some(id) = first_team_id {
                                self.selected_team_id = Some(id);
                            }
                    }
                    Err(e) => {
                        self.teams_error = Some(e);
                    }
                }
                Task::none()
            }
            Message::AutoAdvance => {
                self.step = Step::Device;
                Task::none()
            }
            Message::Finish => Task::done(Message::Finish),
        }
    }

    pub fn view(&self, device: Option<&Device>) -> Element<'_, Message> {
        let step_content = match self.step {
            Step::Welcome => return self.view_welcome(),
            Step::SignIn => self.view_signin(),
            Step::Team => self.view_team(),
            Step::Device => self.view_device(device),
        };
        let (n, total) = self.position();

        // The way to the phone, as on the install page: it gets there once one is paired.
        let has_phone = self.step == Step::Device && self.is_paired(device);
        let way = row![
            scene::logo(48.0),
            progress_bar(
                0.0..=(total + 1) as f32,
                if has_phone { total + 1 } else { n } as f32
            )
                .girth(8)
                .style(appearance::s_progress),
            progress::phone(has_phone),
        ]
        .spacing(appearance::SPACE_L)
        .align_y(Alignment::Center);

        let card_content = column![
            container(
                text(t!("onboarding_step_indicator", current = n, total = total))
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &iced::Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
            )
            .width(Fill)
            .align_x(Alignment::Center),
            step_content,
        ]
        .spacing(appearance::SPACE_L);

        let card = components::card(card_content.into());

        // Center the card both horizontally and vertically in the full-window layout.
        // The max_width caps the card at ~440px for readability.
        let max_width = match self.step {
            Step::SignIn => self.login_form.max_width(440.0),
            _ => 440.0,
        };
        let content = column![way, card].spacing(appearance::SPACE_XL);
        // A long error must not push the buttons out of a small window.
        let content = scrollable(
            container(content).padding(iced::Padding::ZERO.horizontal(appearance::SCROLLBAR_GUTTER)),
        )
        .direction(appearance::thin_scrollbar())
        .style(appearance::s_scrollable);
        let max_width = max_width + 2.0 * appearance::SCROLLBAR_GUTTER;
        container(container(content).width(iced::Length::Fit.max(max_width)))
            .width(Fill)
            .height(Fill)
            .center(Fill)
            .into()
    }

    /// The number of this step and how many there are. Most accounts have one team, and are never
    /// asked for it.
    fn position(&self) -> (u8, u8) {
        let asks_team = self.teams.len() > 1;
        let total = if asks_team { 3 } else { 2 };
        let current = match self.step {
            Step::Team if asks_team => 2,
            Step::Device => total,
            _ => 1,
        };
        (current, total)
    }

    fn is_paired(&self, device: Option<&Device>) -> bool {
        device.is_some_and(|d| d.is_on_wifi() || matches!(self.pair_result, Some(Ok(()))))
    }

    fn view_welcome(&self) -> Element<'_, Message> {
        let muted = |theme: &iced::Theme| text::Style {
            color: Some(appearance::muted_text(theme)),
        };

        let heading = column![
            text(t!("onboarding_app_name"))
                .font(appearance::bold_font())
                .size(28),
            text(t!("onboarding_welcome_what"))
                .size(appearance::FONT_SUBHEAD)
                .style(muted),
        ]
        .spacing(appearance::SPACE_S)
        .align_x(Alignment::Center);

        let point = |number, title, body| {
            column![
                row![
                    components::marker(text(number), |theme| theme.seed().primary, false),
                    text(title).font(appearance::bold_font()),
                ]
                .spacing(appearance::SPACE_S)
                .align_y(Alignment::Center),
                text(body).size(appearance::FONT_CAPTION).style(muted),
            ]
            .spacing(appearance::SPACE_S)
            .width(Fill)
        };
        let points = row![
            point(
                "1",
                t!("onboarding_welcome_pick_title"),
                t!("onboarding_welcome_pick"),
            ),
            point(
                "2",
                t!("onboarding_welcome_why_title"),
                t!("onboarding_welcome_why"),
            ),
            point(
                "3",
                t!("onboarding_welcome_expiry_title"),
                t!("onboarding_welcome_expiry"),
            ),
        ]
        .spacing(appearance::SPACE_XL);

        let get_started = button(
            text(t!("onboarding_get_started"))
                .font(appearance::bold_font())
                .size(appearance::FONT_SUBHEAD),
        )
        .on_press(Message::GetStarted)
        .padding(
            iced::Padding::ZERO
                .vertical(appearance::SPACE_M)
                .horizontal(appearance::SPACE_XL * 2.0),
        )
        .style(appearance::p_button);

        container(
            column![
                scene::view(self.scene_seconds, false),
                heading,
                points,
                get_started,
            ]
            .spacing(appearance::SPACE_XL)
            .align_x(Alignment::Center)
            .width(iced::Length::Fit.max(appearance::CONTENT_MAX_WIDTH)),
        )
        .padding(iced::Padding::ZERO.horizontal(appearance::SPACE_M))
        .center(Fill)
        .into()
    }

    fn view_signin(&self) -> Element<'_, Message> {
        // Back lives in the form's button row so it lines up with the main one.
        let back_label =
            (!self.login_form.is_logging_in()).then(|| t!("onboarding_back").to_string());
        self.login_form.view(back_label).map(Message::Login)
    }

    fn view_team(&self) -> Element<'_, Message> {
        if self.teams_loading {
            return container(text(t!("onboarding_loading_teams"))).into();
        }

        if let Some(ref error) = self.teams_error {
            let retry = button(text(t!("onboarding_retry")))
                .on_press(Message::RetryTeams)
                .style(appearance::s_button);
            return column![
                components::copyable_error(error.clone(), appearance::FONT_BODY,),
                row![retry]
                    .push(install_error::fix_button(error, Message::Fix))
                    .spacing(appearance::SPACE_S),
            ]
            .spacing(appearance::SPACE_M)
            .into();
        }

        let mut team_buttons = column![].spacing(appearance::SPACE_S);
        for team in &self.teams {
            let is_selected = self.selected_team_id.as_ref() == Some(&team.id);
            let style = if is_selected {
                appearance::p_button
            } else {
                appearance::s_button
            };
            let label = format!("{} ({})", team.name, team.id);
            let team_button = button(text(label).align_x(Alignment::Start))
                .on_press(Message::SelectTeam(team.id.clone()))
                .style(style)
                .width(Fill);
            team_buttons = team_buttons.push(team_button);
        }

        let heading = text(t!("settings_team"))
            .font(appearance::bold_font())
            .size(appearance::FONT_SUBHEAD);

        let helper = text(t!("onboarding_team_helper"))
            .size(appearance::FONT_CAPTION)
            .style(|theme: &iced::Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            });

        let continue_button = button(text(t!("onboarding_continue")))
            .on_press_maybe(self.selected_team_id.clone().map(Message::ContinueTeam))
            .style(appearance::p_button);

        column![heading, team_buttons, helper, continue_button]
            .spacing(appearance::SPACE_M)
            .align_x(Alignment::Center)
            .into()
    }

    fn view_device(&self, device: Option<&Device>) -> Element<'_, Message> {
        let heading = text(t!("onboarding_connect_device_heading"))
            .font(appearance::bold_font())
            .size(appearance::FONT_SUBHEAD);

        let is_paired = self.is_paired(device);
        let check = |number, is_done: bool, label| {
            row![
                if is_done {
                    let check = appearance::icon(appearance::CHECK);
                    components::marker(check, |theme| theme.seed().success, true)
                } else {
                    components::marker(text(number), |theme| theme.seed().primary, false)
                },
                text(label),
            ]
            .spacing(appearance::SPACE_M)
            .align_y(Alignment::Center)
        };
        // Only pairing tells that the device was unlocked.
        let checklist = column![
            check("1", device.is_some(), t!("onboarding_device_checklist_1")),
            check("2", is_paired, t!("onboarding_device_checklist_2")),
            check("3", is_paired, t!("onboarding_device_checklist_3")),
        ]
        .spacing(appearance::SPACE_M)
        .width(Fill);

        let status_line = match device {
            None => {
                text(t!("onboarding_waiting_device")).style(|theme: &iced::Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                })
            }
            Some(d) => text(t!("onboarding_found_device", name = d.name.clone())),
        };

        let mut trust_button = None;
        if device.is_some() && !is_paired {
            let label = if self.pairing_in_progress {
                t!("onboarding_pairing").to_string()
            } else {
                t!("onboarding_trust_computer").to_string()
            };
            trust_button = Some(
                button(text(label))
                    .on_press_maybe(if self.pairing_in_progress {
                        None
                    } else {
                        Some(Message::TrustDevice)
                    })
                    .style(appearance::p_button),
            );
        }

        let mut status_extra = column![].spacing(appearance::SPACE_S);
        if let Some(ref result) = self.pair_result {
            match result {
                Ok(()) => {
                    status_extra = status_extra.push(text(t!("onboarding_pair_success")).style(
                        |theme: &iced::Theme| text::Style {
                            color: Some(theme.seed().success),
                        },
                    ));
                }
                Err(e) => {
                    status_extra = status_extra.push(components::copyable_error(
                        t!("onboarding_pair_error", error = e.clone()).to_string(),
                        appearance::FONT_BODY,
                    ));
                }
            }
        }

        // Until the device trusts this computer, the way out is a choice and not the main action.
        // One that already does needs no pairing, so it can be left too.
        let (label, style): (_, fn(&iced::Theme, button::Status) -> button::Style) = if is_paired {
            (t!("onboarding_finish"), appearance::p_button)
        } else {
            (t!("onboarding_skip_for_now"), appearance::s_button)
        };
        let buttons = container(
            row![
                button(text(label)).on_press(Message::Finish).style(style),
                trust_button,
            ]
            .spacing(appearance::SPACE_S),
        )
        .width(Fill)
        .align_x(Alignment::End);

        let mut content = column![heading, checklist, status_line].spacing(appearance::SPACE_L);

        if device.is_none() {
            content = content.push(
                text(t!("onboarding_wifi_hint"))
                    .align_x(Alignment::Center)
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &iced::Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
            );
        }

        content = content.push(status_extra);
        content = content.push(buttons);

        content.align_x(Alignment::Center).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_steps_that_are_shown_are_counted() {
        let team = |id: &str| settings::Team {
            name: id.to_string(),
            id: id.to_string(),
        };
        let mut screen = OnboardingScreen::new();
        screen.step = Step::SignIn;
        assert_eq!(screen.position(), (1, 2));
        screen.step = Step::Device;
        assert_eq!(screen.position(), (2, 2));

        let _ = screen.update(Message::TeamsLoaded(Ok(vec![team("a"), team("b")])));
        assert_eq!(screen.position(), (3, 3));
        screen.step = Step::Team;
        assert_eq!(screen.position(), (2, 3));
    }
}
