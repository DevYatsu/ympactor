use iced::widget::{button, column, container, row, text};
use iced::{Center, Element, Fill, Task, Theme};
use plume_utils::{Package, PlistInfoTrait};
use rust_i18n::t;

use super::{components, scene};
use crate::appearance;
use crate::recent::{self, RecentFile};

const GITHUB_URL: &str = "https://github.com/DevYatsu/ympactor";

#[derive(Debug, Clone)]
pub enum Message {
    FilesHovered,
    FilesHoveredLeft,
    FilesDropped(Vec<std::path::PathBuf>),
    OpenFileDialog,
    FilesSelected(Vec<std::path::PathBuf>),
    PackagesLoaded(Vec<Package>, Vec<String>),
    /// Several apps, or files that could not be read next to those that could.
    NavigateToQueue(Vec<Package>, Vec<String>),
    NavigateToInstaller(plume_utils::Package),
    #[allow(dead_code)]
    NavigateToUtilities,
    OpenGitHub,
    /// Handled by the root.
    OpenSources,
}

#[derive(Debug, Clone, Default)]
pub struct GeneralScreen {
    pub is_hovering: bool,
    pub error: Option<String>,
    pub loading: bool,
    /// Files dropped while others are being read.
    pending: Vec<std::path::PathBuf>,
    pub loaded: Vec<Package>,
    errors: Vec<String>,
    recent: Vec<RecentFile>,
}

pub async fn pick_package() -> Option<std::path::PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter(t!("ipa"), &["ipa", "tipa"])
        .set_title(t!("select_ipa"))
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

pub async fn pick_packages() -> Vec<std::path::PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter(t!("ipa"), &["ipa", "tipa"])
        .set_title(t!("select_ipa"))
        .pick_files()
        .await
        .unwrap_or_default()
        .iter()
        .map(|file| file.path().to_path_buf())
        .collect()
}

/// Reads packages on another thread: copying a large IPA would freeze the window.
/// `done` gets the packages and one message per unreadable file.
pub fn load_packages<M: Send + 'static>(
    paths: Vec<std::path::PathBuf>,
    done: fn(Vec<Package>, Vec<String>) -> M,
) -> Task<M> {
    crate::subscriptions::run_in_background(
        move || async move {
            let mut packages = Vec::new();
            let mut errors = Vec::new();
            for path in paths {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                match Package::new(path.clone()) {
                    Ok(package) => {
                        recent::remember(RecentFile {
                            path,
                            name: package.get_name(),
                            version: package.get_version(),
                        });
                        packages.push(package);
                    }
                    Err(e) => errors.push(
                        t!("home_invalid_file", reason = format!("{name}: {e}")).to_string(),
                    ),
                }
            }
            Ok((packages, errors))
        },
        move |result| match result {
            Ok((packages, errors)) => done(packages, errors),
            Err(e) => done(Vec::new(), vec![e]),
        },
    )
}

impl GeneralScreen {
    pub fn new() -> Self {
        Self {
            recent: recent::load(),
            ..Self::default()
        }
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
                Task::perform(pick_packages(), Message::FilesSelected)
            }
            Message::FilesSelected(paths) => self.load(paths),
            Message::FilesDropped(paths) => {
                self.is_hovering = false;
                let (packages, others): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
                    path.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("ipa") || e.eq_ignore_ascii_case("tipa")
                    })
                });
                let task = self.load(packages);
                if let Some(path) = others.first() {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                    self.error = Some(t!("home_unsupported_file", name = name).to_string());
                }
                task
            }
            Message::PackagesLoaded(packages, errors) => {
                self.loading = false;
                self.loaded.extend(packages);
                self.errors.extend(errors);
                if !self.pending.is_empty() {
                    let pending = std::mem::take(&mut self.pending);
                    return self.load(pending);
                }

                let mut packages = std::mem::take(&mut self.loaded);
                let errors = std::mem::take(&mut self.errors);
                match (packages.len(), errors.is_empty()) {
                    (0, _) => {
                        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
                        Task::none()
                    }
                    (1, true) => Task::done(Message::NavigateToInstaller(packages.remove(0))),
                    _ => Task::done(Message::NavigateToQueue(packages, errors)),
                }
            }
            Message::OpenGitHub => {
                let _ = open::that(GITHUB_URL);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn load(&mut self, paths: Vec<std::path::PathBuf>) -> Task<Message> {
        // Each file dropped together arrives in its own message.
        if self.loading {
            self.pending.extend(paths);
            return Task::none();
        }
        if paths.is_empty() {
            return Task::none();
        }
        self.loading = true;
        self.error = None;
        load_packages(paths, Message::PackagesLoaded)
    }

    pub fn view(
        &self,
        device_name: Option<String>,
        to_unlock: Option<&str>,
        is_developer_mode_off: bool,
        // The sidebar already shows the signed-in email; kept in the signature
        // because mod.rs passes it.
        _account_email: Option<String>,
    ) -> Element<'_, Message> {
        let is_hovering = self.is_hovering;
        let drop_zone_style = move |theme: &Theme| {
            let palette = theme.seed();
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

        let headline = if self.loading {
            t!("utilities_loading")
        } else if is_hovering {
            t!("home_drop_release")
        } else {
            t!("drag_and_drop")
        };

        let developer_mode = device_name
            .as_ref()
            .filter(|_| is_developer_mode_off)
            .map(components::developer_mode_hint);

        // The phone only looks alive when there is one to install on.
        let (phone, readiness) = match device_name {
            Some(name) => (
                scene::SECONDS,
                components::status_pill(
                    components::StatusKind::Ok,
                    t!("home_ready", device = name).to_string(),
                ),
            ),
            None => (
                0.0,
                text(components::no_device_text(to_unlock, t!("home_no_device")))
                    .size(appearance::FONT_CAPTION)
                    .align_x(Center)
                    .width(iced::Length::Fit.max(components::EMPTY_MAX_WIDTH))
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    })
                    .into(),
            ),
        };

        // The drop zone fills the content area; its contents are centered on
        // both axes so the call to action sits in the middle of the screen.
        let drop_zone = container(
            column![
                scene::view(phone, is_hovering),
                readiness,
                developer_mode,
                text(headline)
                    .font(appearance::bold_font())
                    .size(appearance::FONT_TITLE)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.seed().text),
                    }),
                text(t!("home_drop_hint"))
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
                row![
                    button(appearance::icon_text(
                        appearance::DOWNLOAD,
                        t!("import_ipa"),
                        None,
                    ))
                    .on_press_maybe((!self.loading).then_some(Message::OpenFileDialog))
                    .style(appearance::p_button),
                    button(text(t!("sources_open")))
                        .on_press_maybe((!self.loading).then_some(Message::OpenSources))
                        .style(appearance::s_button),
                ]
                .spacing(appearance::SPACE_S),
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

        let footer_links: Element<'_, Message> = container(
            row![
                button(text(t!("star_us")).size(appearance::FONT_CAPTION).style(
                    |theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }
                ),)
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

        if !self.recent.is_empty() {
            content = content.push(self.view_recent());
        }

        content = content.push(footer_links);

        container(content)
            .width(Fill)
            .height(Fill)
            .padding(appearance::SPACE_XL)
            .into()
    }

    fn view_recent(&self) -> Element<'_, Message> {
        let files = self.recent.iter().map(|file| {
            let file_name = file.path.file_name().unwrap_or_default().to_string_lossy();
            let mut title = file.name.clone().unwrap_or_else(|| file_name.to_string());
            if let Some(version) = &file.version {
                title = format!("{title} {version}");
            }
            let line = |content: String, size: f32| {
                container(text(content).size(size).wrapping(text::Wrapping::None))
                    .width(Fill)
                    .clip(true)
            };
            button(
                column![
                    line(title, appearance::FONT_BODY),
                    line(file_name.into_owned(), appearance::FONT_CAPTION),
                ]
                .spacing(appearance::SPACE_XS),
            )
            .on_press_maybe(
                (!self.loading).then(|| Message::FilesSelected(vec![file.path.clone()])),
            )
            .width(Fill)
            .style(appearance::s_button)
            .into()
        });
        column![
            text(t!("home_recent_files"))
                .size(appearance::FONT_CAPTION)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                }),
            row(files).spacing(appearance::SPACE_S),
        ]
        .spacing(appearance::SPACE_XS)
        .into()
    }
}
