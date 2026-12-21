use std::sync::{Arc, Mutex, mpsc};

use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Element, Length::Fill, Task, Theme};
use rust_i18n::t;

use crate::appearance;
use crate::screen::install_error;
use crate::subscriptions::{InstallEvent, InstallOutcome, InstallStep};

pub type ProgressReceiver = Arc<Mutex<mpsc::Receiver<InstallEvent>>>;

#[derive(Debug, Clone)]
pub struct ProgressContext {
    pub app_name: String,
    pub device_name: Option<String>,
    pub export: bool,
    pub apple_id_signing: bool,
    /// False only for "keep original signature" mode.
    pub re_signs: bool,
    pub auto_refresh: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Event(InstallEvent),
    Back,
    Retry,
    SignInAgain,
    InstallAnother,
    Done,
    CopyError,
    ShowInFolder,
    InstallationFinished,
    ExportCancelled,
}

pub struct ProgressScreen {
    ctx: ProgressContext,
    current_step: Option<InstallStep>,
    completed: Vec<InstallStep>,
    percent: i32,
    result: Option<Result<InstallOutcome, String>>,
    pub is_installing: bool,
    pub progress_rx: Option<ProgressReceiver>,
}

impl ProgressScreen {
    pub fn new(ctx: ProgressContext) -> Self {
        Self {
            ctx,
            current_step: None,
            completed: Vec::new(),
            percent: 0,
            result: None,
            is_installing: false,
            progress_rx: None,
        }
    }

    pub fn start_installation(&mut self, rx: ProgressReceiver) {
        self.is_installing = true;
        self.percent = 0;
        self.current_step = None;
        self.completed.clear();
        self.result = None;
        self.progress_rx = Some(rx);
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Event(event) => match event {
                InstallEvent::Step(step, percent) => {
                    match self.current_step {
                        Some(current) if current == step => {}
                        Some(current) => {
                            self.completed.push(current);
                            self.current_step = Some(step);
                        }
                        None => {
                            self.current_step = Some(step);
                        }
                    }
                    self.percent = percent;
                    Task::none()
                }
                InstallEvent::Done(outcome) => {
                    if let Some(step) = self.current_step.take() {
                        self.completed.push(step);
                    }
                    self.percent = 100;
                    self.is_installing = false;
                    self.progress_rx = None;
                    let cancelled = matches!(outcome, InstallOutcome::ExportCancelled);
                    self.result = Some(Ok(outcome));
                    if cancelled {
                        Task::done(Message::ExportCancelled)
                    } else {
                        Task::done(Message::InstallationFinished)
                    }
                }
                InstallEvent::Failed(err) => {
                    self.result = Some(Err(err));
                    self.is_installing = false;
                    self.progress_rx = None;
                    Task::none()
                }
            },
            Message::CopyError => {
                if let Some(Err(err)) = &self.result {
                    return iced::clipboard::write(err.clone());
                }
                Task::none()
            }
            Message::ShowInFolder => {
                if let Some(Ok(InstallOutcome::Exported(path))) = &self.result {
                    if let Some(parent) = path.parent() {
                        let parent = parent.to_path_buf();
                        std::thread::spawn(move || {
                            let _ = open::that(parent);
                        });
                    }
                }
                Task::none()
            }
            // Navigation messages are handled by the root.
            Message::Back
            | Message::Retry
            | Message::SignInAgain
            | Message::InstallAnother
            | Message::Done
            | Message::InstallationFinished
            | Message::ExportCancelled => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        match &self.result {
            Some(Ok(outcome)) => self.view_success(outcome),
            Some(Err(err)) => self.view_failure(err),
            None => self.view_running(),
        }
    }

    fn view_running(&self) -> Element<'_, Message> {
        let title = if self.ctx.export {
            text(t!("progress_title_export", app = self.ctx.app_name.clone()))
                .font(appearance::bold_font())
                .size(appearance::THEME_FONT_SIZE_HEADING)
        } else {
            let device = self.ctx.device_name.clone().unwrap_or_default();
            text(t!("progress_title_install", app = self.ctx.app_name.clone(), device = device))
                .font(appearance::bold_font())
                .size(appearance::THEME_FONT_SIZE_HEADING)
        };

        let progress_bar = iced::widget::progress_bar(0.0..=100.0, self.percent as f32);

        let mut content = column![title, progress_bar, self.view_step_list()].spacing(
            appearance::THEME_PADDING,
        );

        if !self.ctx.export {
            content = content.push(
                text(t!("progress_keep_connected"))
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.6)),
                    }),
            );
        }

        column![
            container(content).width(Fill).height(Fill),
            self.view_back_button(),
        ]
        .into()
    }

    fn view_failure<'a>(&'a self, err: &'a str) -> Element<'a, Message> {
        let kind = install_error::classify(err);
        let (title, hint) = install_error::title_and_hint(kind);

        let error_card = container(
            column![
                text(title).font(appearance::bold_font()),
                text(hint)
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.8)),
                    }),
            ]
            .spacing(4),
        )
        .padding(appearance::THEME_PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(iced::Background::Color(theme.palette().background)),
            border: iced::Border {
                width: 1.0,
                color: theme.palette().danger,
                radius: appearance::THEME_CORNER_RADIUS.into(),
            },
            ..Default::default()
        });

        let raw_error = container(
            scrollable(
                text(err)
                    .font(appearance::mono_font())
                    .size(appearance::THEME_FONT_SIZE_SMALL),
            )
            .height(120),
        )
        .padding(4)
        .style(|theme: &Theme| container::Style {
            border: iced::Border {
                width: 1.0,
                color: theme.palette().text.scale_alpha(0.3),
                radius: appearance::THEME_CORNER_RADIUS.into(),
            },
            ..Default::default()
        });

        let mut buttons = row![
            button(text(t!("progress_copy_error")))
                .on_press(Message::CopyError)
                .style(appearance::s_button),
            button(text(t!("progress_back_to_options")))
                .on_press(Message::Back)
                .style(appearance::s_button),
            button(text(t!("progress_retry")))
                .on_press(Message::Retry)
                .style(appearance::p_button),
        ]
        .spacing(appearance::THEME_PADDING);

        if kind == install_error::InstallErrorKind::SessionExpired {
            buttons = buttons.push(
                button(text(t!("progress_sign_in_again")))
                    .on_press(Message::SignInAgain)
                    .style(appearance::p_button),
            );
        }

        column![
            self.view_step_list(),
            error_card,
            raw_error,
            buttons,
        ]
        .spacing(appearance::THEME_PADDING)
        .into()
    }

    fn view_success<'a>(&'a self, outcome: &'a InstallOutcome) -> Element<'a, Message> {
        match outcome {
            InstallOutcome::Installed => {
                let device = self.ctx.device_name.clone().unwrap_or_default();
                let title = text(t!(
                    "progress_done_install",
                    app = self.ctx.app_name.clone(),
                    device = device
                ))
                .font(appearance::bold_font())
                .size(appearance::THEME_FONT_SIZE_HEADING);

                let mut content = column![title].spacing(appearance::THEME_PADDING);

                if self.ctx.apple_id_signing {
                    content = content
                        .push(
                            text(t!("progress_done_trust_hint"))
                                .size(appearance::THEME_FONT_SIZE_SMALL)
                                .style(|theme: &Theme| text::Style {
                                    color: Some(theme.palette().text.scale_alpha(0.8)),
                                }),
                        )
                        .push(
                            text(t!("progress_done_expiry"))
                                .size(appearance::THEME_FONT_SIZE_SMALL)
                                .style(|theme: &Theme| text::Style {
                                    color: Some(theme.palette().text.scale_alpha(0.8)),
                                }),
                        )
                        .push(if self.ctx.auto_refresh {
                            text(t!("progress_done_refresh_on"))
                                .size(appearance::THEME_FONT_SIZE_SMALL)
                                .style(|theme: &Theme| text::Style {
                                    color: Some(theme.palette().text.scale_alpha(0.8)),
                                })
                        } else {
                            text(t!("progress_done_refresh_off"))
                                .size(appearance::THEME_FONT_SIZE_SMALL)
                                .style(|theme: &Theme| text::Style {
                                    color: Some(theme.palette().text.scale_alpha(0.8)),
                                })
                        });
                }

                let buttons = row![
                    button(text(t!("progress_install_another")))
                        .on_press(Message::InstallAnother)
                        .style(appearance::p_button),
                    button(text(t!("progress_done")))
                        .on_press(Message::Done)
                        .style(appearance::s_button),
                ]
                .spacing(appearance::THEME_PADDING);

                column![
                    container(content).width(Fill).height(Fill),
                    buttons,
                ]
                .into()
            }
            InstallOutcome::Exported(path) => {
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("package.ipa");
                let title = text(t!("progress_saved_file", file = file_name))
                    .font(appearance::bold_font())
                    .size(appearance::THEME_FONT_SIZE_HEADING);

                let path_text = text(path.to_string_lossy().to_string())
                    .font(appearance::mono_font())
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.7)),
                    });

                let buttons = row![
                    button(text(t!("progress_show_in_folder")))
                        .on_press(Message::ShowInFolder)
                        .style(appearance::s_button),
                    button(text(t!("progress_install_another")))
                        .on_press(Message::InstallAnother)
                        .style(appearance::p_button),
                    button(text(t!("progress_done")))
                        .on_press(Message::Done)
                        .style(appearance::s_button),
                ]
                .spacing(appearance::THEME_PADDING);

                column![
                    container(column![title, path_text].spacing(appearance::THEME_PADDING))
                        .width(Fill)
                        .height(Fill),
                    buttons,
                ]
                .into()
            }
            InstallOutcome::ExportCancelled => {
                // Handled by the root: restores installer + info banner.
                column![text("")].into()
            }
        }
    }

    fn view_step_list(&self) -> Element<'_, Message> {
        let steps = step_list(&self.ctx);
        let has_error = matches!(&self.result, Some(Err(_)));

        let mut rows = Vec::new();
        for step in steps {
            let (marker, color_fn): (&str, Option<fn(&Theme) -> iced::Color>) =
                if self.completed.contains(&step) {
                    ("✓", None)
                } else if self.current_step == Some(step) {
                    if has_error {
                        ("✕", Some(|theme| theme.palette().danger))
                    } else {
                        ("•", Some(|theme| theme.palette().primary))
                    }
                } else {
                    ("○", Some(|theme| theme.palette().text.scale_alpha(0.4)))
                };

            let mut marker_text = text(marker).size(appearance::THEME_FONT_SIZE);
            if let Some(f) = color_fn {
                marker_text = marker_text.style(move |theme: &Theme| text::Style {
                    color: Some(f(theme)),
                });
            }

            rows.push(
                row![marker_text, text(step_label(step))]
                    .spacing(6)
                    .align_y(iced::Alignment::Center)
                    .into(),
            );
        }

        column(rows).spacing(4).into()
    }

    fn view_back_button(&self) -> Element<'_, Message> {
        container(
            button(
                appearance::icon_text(appearance::CHEVRON_BACK, t!("back"), None),
            )
            .on_press_maybe((!self.is_installing).then_some(Message::Back))
            .width(Fill)
            .style(appearance::s_button),
        )
        .width(Fill)
        .into()
    }
}

fn step_list(ctx: &ProgressContext) -> Vec<InstallStep> {
    let mut steps = vec![InstallStep::Prepare];
    if ctx.apple_id_signing {
        steps.push(InstallStep::VerifyAccount);
        steps.push(InstallStep::RegisterDevice);
    }
    steps.push(InstallStep::Extract);
    if ctx.re_signs {
        steps.push(InstallStep::Sign);
    }
    if ctx.export {
        steps.push(InstallStep::Export);
    } else {
        steps.push(InstallStep::Install);
    }
    steps
}

fn step_label(step: InstallStep) -> String {
    match step {
        InstallStep::Prepare => t!("progress_step_preparing").to_string(),
        InstallStep::VerifyAccount => t!("progress_step_account").to_string(),
        InstallStep::RegisterDevice => t!("progress_step_device").to_string(),
        InstallStep::Extract => t!("progress_step_extracting").to_string(),
        InstallStep::Sign => t!("progress_step_signing").to_string(),
        InstallStep::Send => t!("progress_step_sending").to_string(),
        InstallStep::Install => t!("progress_step_installing").to_string(),
        InstallStep::Export => t!("progress_step_exporting").to_string(),
        InstallStep::SaveForRefresh => t!("progress_step_saving").to_string(),
    }
}
