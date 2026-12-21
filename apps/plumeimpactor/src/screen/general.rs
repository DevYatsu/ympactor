use iced::widget::{button, column, container, image, row, text};
use iced::{Center, Color, Element, Fill, Task, Theme};
use plume_utils::Package;
use rust_i18n::t;

use crate::appearance;
use std::sync::OnceLock;

const INSTALL_IMAGE: &[u8] = include_bytes!("./general.png");
const INSTALL_IMAGE_HEIGHT: f32 = 100.0;
const GITHUB_URL: &str = "https://github.com/claration/Impactor";
const DONATE_URL: &str = "https://github.com/sponsors/claration";

#[derive(Debug, Clone)]
pub enum Message {
    FilesHovered,
    FilesHoveredLeft,
    FilesDropped(Vec<std::path::PathBuf>),
    OpenFileDialog,
    FileSelected(Option<std::path::PathBuf>),
    NavigateToInstaller(plume_utils::Package),
    #[allow(dead_code)]
    NavigateToUtilities,
    OpenGitHub,
    OpenDonate,
}

#[derive(Debug, Clone, Default)]
pub struct GeneralScreen {
    pub is_hovering: bool,
    pub error: Option<String>,
}

impl GeneralScreen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::FilesHovered => {
                self.is_hovering = true;
                self.error = None;
                Task::none()
            }
            Message::FilesHoveredLeft => {
                self.is_hovering = false;
                Task::none()
            }
            Message::OpenFileDialog => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .add_filter(t!("ipa"), &["ipa", "tipa"])
                            .set_title(t!("select_ipa"))
                            .pick_file()
                            .await
                            .map(|file| file.path().to_path_buf())
                    },
                    Message::FileSelected,
                );
            }
            Message::FileSelected(path) => {
                if let Some(path) = path {
                    match Package::new(path) {
                        Ok(package) => {
                            self.error = None;
                            return Task::done(Message::NavigateToInstaller(package));
                        }
                        Err(e) => {
                            self.error = Some(
                                t!("home_invalid_file", reason = e.to_string()).to_string(),
                            );
                        }
                    }
                }
                Task::none()
            }
            Message::FilesDropped(paths) => {
                self.is_hovering = false;
                for path in paths {
                    let ext = path.extension().and_then(|e| e.to_str());
                    if ext == Some("ipa") || ext == Some("tipa") {
                        match Package::new(path) {
                            Ok(package) => {
                                self.error = None;
                                return Task::done(Message::NavigateToInstaller(package));
                            }
                            Err(e) => {
                                self.error = Some(
                                    t!("home_invalid_file", reason = e.to_string()).to_string(),
                                );
                                return Task::none();
                            }
                        }
                    } else {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("file");
                        self.error = Some(t!("home_unsupported_file", name = name).to_string());
                        return Task::none();
                    }
                }
                Task::none()
            }
            Message::OpenGitHub => {
                let _ = open::that(GITHUB_URL);
                Task::none()
            }
            Message::OpenDonate => {
                let _ = open::that(DONATE_URL);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub fn view(
        &self,
        device_name: Option<String>,
        account_email: Option<String>,
    ) -> Element<'_, Message> {
        static INSTALL_IMAGE_HANDLE: OnceLock<image::Handle> = OnceLock::new();
        let image_handle =
            INSTALL_IMAGE_HANDLE.get_or_init(|| image::Handle::from_bytes(INSTALL_IMAGE));

        let is_hovering = self.is_hovering;
        let drop_zone_style = move |theme: &Theme| {
            let palette = theme.palette();
            container::Style {
                background: if is_hovering {
                    Some(iced::Background::Color(palette.primary.scale_alpha(0.08)))
                } else {
                    None
                },
                border: iced::Border {
                    width: 2.0,
                    color: if is_hovering {
                        palette.primary
                    } else {
                        palette.text.scale_alpha(0.25)
                    },
                    radius: (appearance::THEME_CORNER_RADIUS * 2.0).into(),
                },
                ..Default::default()
            }
        };

        let headline = if is_hovering {
            t!("home_drop_release")
        } else {
            t!("drag_and_drop")
        };

        let drop_zone = container(
            column![
                image(image_handle.clone()).height(INSTALL_IMAGE_HEIGHT),
                text(headline)
                    .size(appearance::THEME_FONT_SIZE + 7.0)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text),
                    }),
                text(t!("home_drop_hint"))
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.7)),
                    }),
                button(appearance::icon_text(
                    appearance::DOWNLOAD,
                    t!("import_ipa"),
                    None,
                ))
                .on_press(Message::OpenFileDialog)
                .style(appearance::p_button),
            ]
            .spacing(10)
            .align_x(Center)
            .padding(20),
        )
        .width(Fill)
        .height(Fill)
        .style(drop_zone_style);

        let error_line: Option<Element<'_, Message>> = self.error.as_ref().map(|err| {
            text(format!("! {}", err))
                .size(appearance::THEME_FONT_SIZE_SMALL)
                .style(|_theme: &Theme| text::Style {
                    color: Some(Color::from_rgb(0xe7 as f32 / 255.0, 0x8a as f32 / 255.0, 0x8a as f32 / 255.0)),
                })
                .into()
        });

        let readiness_text = match device_name {
            Some(name) => t!("home_ready", device = name).to_string(),
            None => t!("home_no_device").to_string(),
        };
        let readiness_line: Element<'_, Message> = text(readiness_text)
            .size(appearance::THEME_FONT_SIZE_SMALL)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.palette().text.scale_alpha(0.7)),
            })
            .into();

        let signed_in = account_email
            .map(|email| t!("home_signed_in", email = email).to_string())
            .unwrap_or_default();

        let footer_links = row![
            text(signed_in)
                .size(appearance::THEME_FONT_SIZE_SMALL)
                .width(Fill)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.palette().text.scale_alpha(0.7)),
                }),
            button(
                text(t!("star_us"))
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.7)),
                    }),
            )
            .on_press(Message::OpenGitHub)
            .style(iced::widget::button::text),
            button(
                text(t!("donate"))
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.7)),
                    }),
            )
            .on_press(Message::OpenDonate)
            .style(iced::widget::button::text),
        ]
        .spacing(appearance::THEME_PADDING)
        .align_y(iced::Alignment::Center);

        let mut content = column![
            drop_zone,
        ]
        .spacing(appearance::THEME_PADDING);

        if let Some(err) = error_line {
            content = content.push(err);
        }

        content = content
            .push(readiness_line)
            .push(container(footer_links).width(Fill));

        content.into()
    }
}
