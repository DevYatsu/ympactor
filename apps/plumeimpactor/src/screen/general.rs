use iced::widget::{button, column, container, image, row, text};
use iced::{Center, Element, Fill, Task, Theme};
use plume_utils::Package;
use rust_i18n::t;

use super::components;
use crate::appearance;
use std::sync::OnceLock;

const INSTALL_IMAGE: &[u8] = include_bytes!("./general.png");
const INSTALL_IMAGE_HEIGHT: f32 = 100.0;
const GITHUB_URL: &str = "https://github.com/DevYatsu/ympactor";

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
            _ => Task::none(),
        }
    }

    pub fn view(
        &self,
        device_name: Option<String>,
        // The sidebar already shows the signed-in email; kept in the signature
        // because mod.rs passes it.
        _account_email: Option<String>,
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
                    radius: appearance::RADIUS_L.into(),
                },
                ..Default::default()
            }
        };

        let headline = if is_hovering {
            t!("home_drop_release")
        } else {
            t!("drag_and_drop")
        };

        // The drop zone fills the content area; its contents are centered on
        // both axes so the call to action sits in the middle of the screen.
        let drop_zone = container(
            column![
                image(image_handle.clone()).height(INSTALL_IMAGE_HEIGHT),
                text(headline)
                    .size(appearance::FONT_TITLE)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text),
                    }),
                text(t!("home_drop_hint"))
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
                button(appearance::icon_text(
                    appearance::DOWNLOAD,
                    t!("import_ipa"),
                    None,
                ))
                .on_press(Message::OpenFileDialog)
                .style(appearance::p_button),
            ]
            .spacing(appearance::SPACE_M)
            .align_x(Center)
            .padding(appearance::SPACE_L),
        )
        .width(Fill)
        .height(Fill)
        .center(Fill)
        .style(drop_zone_style);

        let error_line: Option<Element<'_, Message>> = self
            .error
            .as_ref()
            .map(|err| components::copyable_error(err.clone(), appearance::FONT_CAPTION));

        let readiness_text = match device_name {
            Some(name) => t!("home_ready", device = name).to_string(),
            None => t!("home_no_device").to_string(),
        };
        let readiness_line: Element<'_, Message> = container(
            text(readiness_text)
                .size(appearance::FONT_CAPTION)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                }),
        )
        .width(Fill)
        .align_x(Center)
        .into();

        let footer_links: Element<'_, Message> = container(
            row![
                button(
                    text(t!("star_us"))
                        .size(appearance::FONT_CAPTION)
                        .style(|theme: &Theme| text::Style {
                            color: Some(appearance::muted_text(theme)),
                        }),
                )
                .on_press(Message::OpenGitHub)
                .style(iced::widget::button::text),
            ]
            .spacing(appearance::SPACE_M)
            .align_y(iced::Alignment::Center),
        )
        .width(Fill)
        .align_x(Center)
        .into();

        let mut content = column![drop_zone].spacing(appearance::SPACE_M);

        if let Some(err) = error_line {
            content = content.push(err);
        }

        content = content.push(readiness_line).push(footer_links);

        container(content)
            .width(Fill)
            .height(Fill)
            .padding(appearance::SPACE_XL)
            .into()
    }
}
