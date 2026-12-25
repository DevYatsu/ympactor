use std::sync::{Arc, Mutex, mpsc};

use iced::widget::{button, column, container, image, progress_bar, row, scrollable, text};
use iced::{Center, Element, Length::Fill, Task, Theme};
use rust_i18n::t;

use super::components;
use crate::appearance;
use crate::screen::install_error;
use crate::subscriptions::{InstallEvent, InstallOutcome, InstallStep};

pub type ProgressReceiver = Arc<Mutex<mpsc::Receiver<InstallEvent>>>;

/// Wide enough for the bar to show progress, narrow enough to read as one group.
const FLIGHT_MAX_WIDTH: f32 = 520.0;

#[derive(Debug, Clone)]
pub struct ProgressContext {
    pub app_name: String,
    pub device_name: Option<String>,
    pub is_developer_mode_off: bool,
    pub icon: Option<image::Handle>,
    pub export: bool,
    pub apple_id_signing: bool,
    /// False only for "keep original signature" mode.
    pub re_signs: bool,
    pub auto_refresh: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Event(InstallEvent),
    /// The bar glides to its value instead of jumping.
    Frame,
    Back,
    Retry,
    Fix(install_error::Fix),
    InstallAnother,
    Done,
    ViewApps,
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
    /// In bytes per second, while the app is sent.
    speed: Option<u64>,
    /// Where the bar is drawn on its way to `percent`.
    drawn_percent: f32,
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
            speed: None,
            drawn_percent: 0.0,
            result: None,
            is_installing: false,
            progress_rx: None,
        }
    }

    pub fn app_name(&self) -> &str {
        &self.ctx.app_name
    }

    pub fn percent(&self) -> i32 {
        self.percent
    }

    pub fn is_moving(&self) -> bool {
        self.is_installing && self.drawn_percent < self.percent as f32
    }

    fn title(&self) -> String {
        let app = self.ctx.app_name.as_str();
        if self.ctx.export {
            return t!("progress_title_export", app = app).to_string();
        }
        let device = self.ctx.device_name.as_deref().unwrap_or_default();
        t!("progress_title_install", app = app, device = device).to_string()
    }

    /// What to show about this install on the other screens.
    pub fn activity(&self) -> components::Activity {
        components::Activity {
            title: self.title(),
            step: self.current_step.map(|step| step_status(step, self.speed)),
            percent: self.percent,
        }
    }

    pub fn start_installation(&mut self, rx: ProgressReceiver) {
        self.is_installing = true;
        self.percent = 0;
        self.drawn_percent = 0.0;
        self.current_step = None;
        self.completed.clear();
        self.result = None;
        self.progress_rx = Some(rx);
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Event(event) => match event {
                InstallEvent::Step(step, percent, speed) => {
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
                    self.speed = speed;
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
            Message::Frame => {
                let left = self.percent as f32 - self.drawn_percent;
                self.drawn_percent += if left < 0.1 { left } else { left * 0.12 };
                Task::none()
            }
            Message::CopyError => {
                if let Some(Err(err)) = &self.result {
                    return iced::clipboard::write(err.clone()).discard();
                }
                Task::none()
            }
            Message::ShowInFolder => {
                if let Some(Ok(InstallOutcome::Exported(path))) = &self.result
                    && let Some(parent) = path.parent() {
                        let parent = parent.to_path_buf();
                        std::thread::spawn(move || {
                            let _ = open::that(parent);
                        });
                    }
                Task::none()
            }
            // Navigation messages are handled by the root.
            Message::Back
            | Message::Retry
            | Message::Fix(_)
            | Message::InstallAnother
            | Message::ViewApps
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
        let step = self.current_step.map(|step| step_status(step, self.speed));
        let status = row![
            text(step.unwrap_or_default()).size(appearance::FONT_BODY).width(Fill),
            text(format!("{}%", self.percent))
                .font(appearance::bold_font())
                .size(appearance::FONT_BODY)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.seed().primary),
                }),
        ];

        let mut content = column![
            center_x(
                text(self.title())
                    .font(appearance::bold_font())
                    .size(appearance::FONT_TITLE)
                    .align_x(Center)
            ),
            column![self.view_flight(self.drawn_percent), status].spacing(appearance::SPACE_M),
            components::card(self.view_step_list()),
        ]
        .spacing(appearance::SPACE_XL)
        .width(iced::Length::Fit.max(FLIGHT_MAX_WIDTH));

        if !self.ctx.export {
            content = content.push(center_x(hint_text(t!("progress_keep_connected"))));
        }

        // Scrolls on short windows, and is centered on the others.
        container(
            scrollable(
                container(content)
                    .center_x(Fill)
                    .padding(appearance::SPACE_XL),
            )
            .direction(appearance::thin_scrollbar())
            .style(appearance::s_scrollable)
            .width(Fill),
        )
        .center(Fill)
        .into()
    }

    /// The app on its way to the device, drawn the same while it runs and once it ended.
    fn view_flight(&self, percent: f32) -> Element<'_, Message> {
        let has_failed = matches!(self.result, Some(Err(_)));
        let app: Element<'_, Message> = match &self.ctx.icon {
            Some(icon) => image(icon.clone()).width(56).height(56).into(),
            None => glyph_tile(appearance::FILE),
        };
        let target: Element<'_, Message> = if self.ctx.export {
            glyph_tile(appearance::SHARE)
        } else {
            phone(percent >= 100.0)
        };
        row![
            app,
            progress_bar(0.0..=100.0, percent)
                .girth(8)
                .style(if has_failed {
                    appearance::s_progress_failed
                } else {
                    appearance::s_progress
                }),
            target,
        ]
        .spacing(appearance::SPACE_L)
        .align_y(Center)
        .into()
    }

    fn view_failure<'a>(&'a self, err: &'a str) -> Element<'a, Message> {
        let kind = install_error::classify(err);
        let (title, hint) = install_error::title_and_hint(kind);

        // The raw error is selectable and copyable; it wraps inside the card.
        let error_card = components::card(
            column![
                text(title)
                    .font(appearance::bold_font())
                    .size(appearance::FONT_SUBHEAD),
                text(hint)
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
                components::copyable_error(err.to_string(), appearance::FONT_CAPTION),
            ]
            .spacing(appearance::SPACE_S)
            .width(Fill)
            .into(),
        );

        let buttons = row![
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
        .spacing(appearance::SPACE_M)
        .align_y(iced::Alignment::Center)
        .push(install_error::fix_button(err, Message::Fix));

        // The failure content grows with the error text, so it scrolls; the
        // card and its buttons stay centered horizontally.
        scrollable(
            container(
                container(
                    column![
                        self.view_flight(self.percent as f32),
                        error_card,
                        components::card(self.view_step_list()),
                        center_x(buttons),
                    ]
                    .spacing(appearance::SPACE_L),
                )
                .width(Fill.max(appearance::CONTENT_MAX_WIDTH))
                .padding(appearance::SPACE_XL),
            )
            .center_x(Fill),
        )
        .direction(appearance::thin_scrollbar())
        .style(appearance::s_scrollable)
        .width(Fill)
        .height(Fill)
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

                let mut card_content = column![center_x(title)].spacing(appearance::SPACE_S);

                if self.ctx.is_developer_mode_off
                    && let Some(device) = &self.ctx.device_name
                {
                    card_content =
                        card_content.push(center_x(components::developer_mode_hint(device)));
                }

                if self.ctx.apple_id_signing {
                    card_content = card_content
                        .push(center_x(hint_text(t!("progress_done_trust_hint"))))
                        .push(center_x(hint_text(t!("progress_done_expiry"))))
                        .push(center_x(if self.ctx.auto_refresh {
                            hint_text(t!("progress_done_refresh_on"))
                        } else {
                            hint_text(t!("progress_done_refresh_off"))
                        }));
                }

                let mut buttons = row![
                    button(text(t!("progress_install_another")))
                        .on_press(Message::InstallAnother)
                        .style(appearance::p_button),
                ]
                .spacing(appearance::SPACE_M)
                .align_y(iced::Alignment::Center);
                // Only apps saved for auto-refresh are listed in My Apps.
                if self.ctx.apple_id_signing && self.ctx.auto_refresh {
                    buttons = buttons.push(
                        button(text(t!("progress_view_in_my_apps")))
                            .on_press(Message::ViewApps)
                            .style(appearance::s_button),
                    );
                }
                let buttons = buttons.push(
                    button(text(t!("progress_done")))
                        .on_press(Message::Done)
                        .style(appearance::s_button),
                );

                container(
                    column![
                        self.view_flight(100.0),
                        components::card(card_content.into()),
                        center_x(buttons),
                    ]
                    .spacing(appearance::SPACE_XL)
                    .width(iced::Length::Fit.max(FLIGHT_MAX_WIDTH)),
                )
                .width(Fill)
                .height(Fill)
                .padding(appearance::SPACE_XL)
                .center(Fill)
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
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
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
                .spacing(appearance::SPACE_M)
                .align_y(iced::Alignment::Center);

                container(
                    column![
                        self.view_flight(100.0),
                        components::card(
                            column![center_x(title), center_x(path_text)]
                                .spacing(appearance::SPACE_S)
                                .into()
                        ),
                        center_x(buttons),
                    ]
                    .spacing(appearance::SPACE_XL)
                    .width(iced::Length::Fit.max(FLIGHT_MAX_WIDTH)),
                )
                .width(Fill)
                .height(Fill)
                .padding(appearance::SPACE_XL)
                .center(Fill)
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

        let mut rows: Vec<Element<'_, Message>> = Vec::new();
        for step in steps {
            let completed = self.completed.contains(&step);
            let current = self.current_step == Some(step);

            let marker = match (completed, current, has_error) {
                (true, ..) => components::marker("✓", |theme| theme.seed().primary, true),
                (_, true, true) => components::marker("✕", |theme| theme.seed().danger, true),
                (_, true, false) => components::marker("•", |theme| theme.seed().primary, false),
                _ => components::marker("", appearance::border_color, false),
            };

            // Completed steps keep the normal text color, the current step is
            // highlighted, pending steps are muted.
            let label_color: Option<fn(&Theme) -> iced::Color> = if current && !has_error {
                Some(|theme| theme.seed().primary)
            } else if completed || current {
                None
            } else {
                Some(appearance::muted_text)
            };

            let mut label = text(step_label(step)).size(appearance::FONT_BODY);
            if let Some(f) = label_color {
                label = label.style(move |theme: &Theme| text::Style {
                    color: Some(f(theme)),
                });
            }

            rows.push(
                row![marker, label]
                    .spacing(appearance::SPACE_M)
                    .align_y(iced::Alignment::Center)
                    .into(),
            );
        }

        column(rows).spacing(appearance::SPACE_S).into()
    }
}

/// Centers `content` horizontally within a full-width container.
fn center_x<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content.into()).width(Fill).align_x(Center).into()
}

/// Stands in for an app without an icon, and for the exported file.
fn glyph_tile<'a, M: 'a>(glyph: &'static str) -> Element<'a, M> {
    container(text(glyph).font(appearance::icon_font()).size(22))
        .center(56)
        .style(|theme: &Theme| container::Style {
            background: Some(appearance::surface_sidebar(theme).into()),
            border: iced::border::rounded(appearance::RADIUS_L)
                .width(1)
                .color(appearance::border_color(theme)),
            ..Default::default()
        })
        .into()
}

/// A phone that lights up when the app lands on it.
pub fn phone<'a, M: 'a>(has_landed: bool) -> Element<'a, M> {
    let speaker = container(text(""))
        .width(12)
        .height(3)
        .style(|theme: &Theme| container::Style {
            background: Some(appearance::muted_text(theme).into()),
            border: iced::border::rounded(2),
            ..Default::default()
        });
    let check = text(if has_landed { "✓" } else { "" })
        .size(appearance::FONT_SUBHEAD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.seed().primary),
        });
    container(column![speaker, container(check).center(Fill)].align_x(Center))
        .width(36)
        .height(64)
        .padding(5)
        .style(move |theme: &Theme| {
            let (fill, line) = if has_landed {
                let primary = theme.seed().primary;
                (primary.scale_alpha(0.14), primary)
            } else {
                (iced::Color::TRANSPARENT, appearance::muted_text(theme))
            };
            container::Style {
                background: Some(fill.into()),
                border: iced::border::rounded(appearance::RADIUS_L)
                    .width(2)
                    .color(line),
                ..Default::default()
            }
        })
        .into()
}

/// Small muted hint line used inside the result cards.
fn hint_text<'a, M: 'a>(content: impl Into<String>) -> Element<'a, M> {
    text(content.into())
        .size(appearance::FONT_CAPTION)
        .style(|theme: &Theme| text::Style {
            color: Some(appearance::muted_text(theme)),
        })
        .into()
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
        steps.push(InstallStep::Send);
        steps.push(InstallStep::Install);
        if ctx.auto_refresh && ctx.apple_id_signing {
            steps.push(InstallStep::SaveForRefresh);
        }
    }
    steps
}

/// A step in progress, with the bytes per second if there is a transfer.
pub fn step_status(step: InstallStep, speed: Option<u64>) -> String {
    let label = step_label(step);
    match speed {
        Some(speed) => format!("{label} {}/s", super::package::format_size(speed)),
        None => label,
    }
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
