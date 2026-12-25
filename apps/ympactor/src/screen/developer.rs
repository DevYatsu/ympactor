//! The developer section of the device tools: disk image, screenshots, JIT and logs.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use iced::widget::{button, column, container, row, scrollable, text, text_input};
use iced::{Element, Fill, Task};
use plume_utils::{DeveloperStatus, Device, InstalledApp};
use rust_i18n::t;

use super::components::{self, StatusKind};
use crate::appearance;
use crate::subscriptions::run_in_background;

/// A device logs hundreds of lines per second.
const MAX_LOG_LINES: usize = 5000;
const MAX_SHOWN_LINES: usize = 300;

#[derive(Debug, Clone)]
pub enum Message {
    StatusLoaded(Result<DeveloperStatus, String>),
    Mount,
    Mounted(Result<(), String>),
    Screenshot,
    /// `None` when the user cancelled the file dialog.
    ScreenshotSaved(Result<Option<PathBuf>, String>),
    EnableJit(InstalledApp),
    JitEnabled(String, Result<(), String>),
    StartLogs,
    StopLogs,
    LogLines(Vec<String>),
    LogsFailed(String),
    FilterChanged(String),
    CopyLogs,
}

/// What a result is shown next to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Image,
    Screenshot,
    Jit,
    Logs,
}

#[derive(Debug, Clone)]
pub struct DeveloperTools {
    device: Device,
    /// `None` while loading.
    status: Option<Result<DeveloperStatus, String>>,
    busy: bool,
    notice: Option<(Tool, Result<String, String>)>,
    log_lines: VecDeque<String>,
    log_filter: String,
    /// Stops the log when it is dropped.
    log_task: Option<iced::task::Handle>,
}

impl DeveloperTools {
    pub fn new(device: Device) -> Self {
        Self {
            device,
            status: None,
            busy: false,
            notice: None,
            log_lines: VecDeque::new(),
            log_filter: String::new(),
            log_task: None,
        }
    }

    pub fn load_status(&mut self) -> Task<Message> {
        self.status = None;
        let device = self.device.clone();
        run_in_background(
            move || {
                with_timeout(30, async move {
                    device.developer_status().await.map_err(|e| e.to_string())
                })
            },
            Message::StatusLoaded,
        )
    }

    /// Screenshots and JIT need the developer image.
    pub fn is_ready(&self) -> bool {
        !self.busy && matches!(&self.status, Some(Ok(status)) if status.image_mounted)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::StatusLoaded(status) => self.status = Some(status),
            Message::Mount => {
                if let Some(Ok(status)) = &self.status {
                    let (device, version) = (self.device.clone(), status.version);
                    self.start();
                    return run_in_background(
                        move || with_timeout(600, crate::developer_image::mount(device, version)),
                        Message::Mounted,
                    );
                }
            }
            Message::Mounted(result) => {
                self.finish(Tool::Image, result.map(|()| None));
                return self.load_status();
            }
            Message::Screenshot => {
                let device = self.device.clone();
                self.start();
                return run_in_background(
                    move || async move {
                        let image = with_timeout(60, async {
                            device.screenshot().await.map_err(|e| e.to_string())
                        })
                        .await?;
                        save_screenshot(image).await
                    },
                    Message::ScreenshotSaved,
                );
            }
            Message::ScreenshotSaved(result) => self.finish(
                Tool::Screenshot,
                result.map(|path| {
                    path.map(|path| t!("dev_screenshot_saved", path = path.display()).to_string())
                }),
            ),
            Message::EnableJit(app) => {
                let device = self.device.clone();
                self.start();
                return run_in_background(
                    move || {
                        with_timeout(60, async move {
                            device
                                .enable_jit(&app.bundle_id)
                                .await
                                .map_err(|e| e.to_string())
                        })
                    },
                    move |result| Message::JitEnabled(app.name, result),
                );
            }
            Message::JitEnabled(name, result) => {
                let enabled = t!("dev_jit_enabled", name = name).to_string();
                self.finish(Tool::Jit, result.map(|()| Some(enabled)));
            }
            Message::StartLogs => {
                self.log_lines.clear();
                let (task, handle) = Task::run(stream_logs(self.device.clone()), |m| m).abortable();
                self.log_task = Some(handle.abort_on_drop());
                return task;
            }
            Message::StopLogs => self.log_task = None,
            Message::LogLines(lines) => {
                self.log_lines.extend(lines);
                let excess = self.log_lines.len().saturating_sub(MAX_LOG_LINES);
                self.log_lines.drain(..excess);
            }
            Message::LogsFailed(error) => {
                self.log_task = None;
                self.notice = Some((Tool::Logs, Err(error)));
            }
            Message::FilterChanged(filter) => self.log_filter = filter,
            Message::CopyLogs => {
                let lines: Vec<&str> = self.matching_lines().collect();
                return iced::clipboard::write(lines.join("\n")).discard();
            }
        }
        Task::none()
    }

    fn start(&mut self) {
        self.busy = true;
        self.notice = None;
    }

    fn finish(&mut self, tool: Tool, result: Result<Option<String>, String>) {
        self.busy = false;
        self.notice = result.transpose().map(|result| (tool, result));
    }

    fn matching_lines(&self) -> impl DoubleEndedIterator<Item = &str> {
        let filter = self.log_filter.to_lowercase();
        self.log_lines
            .iter()
            .map(String::as_str)
            .filter(move |line| filter.is_empty() || line.to_lowercase().contains(&filter))
    }

    /// Whether only the developer image is missing.
    pub fn needs_image(&self) -> bool {
        matches!(&self.status, Some(Ok(status)) if !status.image_mounted)
    }

    pub fn view_notice(&self, of: Tool) -> Option<Element<'_, Message>> {
        let (tool, result) = self.notice.as_ref()?;
        (*tool == of).then(|| match result {
            Ok(message) => text(message)
                .size(appearance::FONT_CAPTION)
                .style(|theme: &iced::Theme| text::Style {
                    color: Some(theme.seed().success),
                })
                .into(),
            Err(e) => components::copyable_error(e.clone(), appearance::FONT_CAPTION),
        })
    }

    pub fn view(&self) -> Element<'_, Message> {
        let screenshot = components::list_row(
            None,
            t!("dev_screenshot").to_string(),
            self.needs_image().then(|| t!("dev_needs_image").to_string()),
            Some(
                button(text(t!("dev_screenshot_take")))
                    .on_press_maybe(self.is_ready().then_some(Message::Screenshot))
                    .style(appearance::s_button)
                    .into(),
            ),
        );
        let rows = [
            (self.view_image(), Tool::Image),
            (screenshot, Tool::Screenshot),
            (self.view_logs(), Tool::Logs),
        ];
        let rows = rows.into_iter().map(|(row, tool)| {
            column![row, self.view_notice(tool)]
                .spacing(appearance::SPACE_S)
                .into()
        });
        components::card(components::list(rows.collect()))
    }

    fn view_image(&self) -> Element<'_, Message> {
        let title = t!("dev_image").to_string();
        let status = match &self.status {
            None => return components::list_row(None, title, Some(t!("utilities_loading").to_string()), None),
            Some(Err(e)) => return components::copyable_error(e.clone(), appearance::FONT_CAPTION),
            Some(Ok(status)) => status,
        };
        let is_off = status.developer_mode == Some(false);
        let help = if is_off {
            t!("dev_mode_off")
        } else {
            t!("dev_image_help")
        };
        let action = if status.image_mounted {
            components::status_pill(StatusKind::Ok, t!("dev_mounted").to_string())
        } else {
            let label = if self.busy {
                t!("utilities_loading")
            } else {
                t!("dev_mount")
            };
            button(text(label))
                .on_press_maybe((!self.busy && !is_off).then_some(Message::Mount))
                .style(appearance::s_button)
                .into()
        };
        components::list_row(None, title, Some(help.to_string()), Some(action))
    }

    fn view_logs(&self) -> Element<'_, Message> {
        let (label, message) = if self.log_task.is_some() {
            (t!("dev_logs_stop"), Message::StopLogs)
        } else {
            (t!("dev_logs_start"), Message::StartLogs)
        };
        let header = components::list_row(
            None,
            t!("dev_logs").to_string(),
            None,
            Some(
                button(text(label))
                    .on_press(message)
                    .style(appearance::s_button)
                    .into(),
            ),
        );
        if self.log_task.is_none() && self.log_lines.is_empty() {
            return header;
        }

        let mut lines: Vec<&str> = self.matching_lines().rev().take(MAX_SHOWN_LINES).collect();
        lines.reverse();
        let log = text(lines.join("\n"))
            .font(appearance::mono_font())
            .size(appearance::FONT_CAPTION);
        column![
            header,
            row![
                text_input(t!("dev_logs_filter"), &self.log_filter)
                    .style(appearance::s_text_input)
                    .on_input(Message::FilterChanged)
                    .padding(8),
                button(text(t!("utilities_copy")))
                    .on_press(Message::CopyLogs)
                    .style(appearance::s_button),
            ]
            .spacing(appearance::SPACE_S),
            container(scrollable(log).width(Fill).height(Fill).anchor_bottom()).height(280),
        ]
        .spacing(appearance::SPACE_S)
        .into()
    }
}

/// A device that is locked or unplugged can leave a request without an answer.
async fn with_timeout<T>(
    seconds: u64,
    work: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout(Duration::from_secs(seconds), work)
        .await
        .unwrap_or_else(|_| Err(t!("dev_timeout").to_string()))
}

fn stream_logs(device: Device) -> impl futures::Stream<Item = Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        let result = tokio::runtime::Runtime::new()
            .map_err(|e| e.to_string())
            .and_then(|runtime| {
                runtime
                    .block_on(device.stream_logs(|lines| {
                        // Closed once the user stops the log or leaves the screen.
                        !tx.is_closed()
                            && (lines.is_empty()
                                || tx.unbounded_send(Message::LogLines(lines)).is_ok())
                    }))
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = result {
            let _ = tx.unbounded_send(Message::LogsFailed(e));
        }
    });
    rx
}

async fn save_screenshot(image: Vec<u8>) -> Result<Option<PathBuf>, String> {
    let extension = if image.starts_with(b"\x89PNG") {
        "png"
    } else {
        "tiff"
    };
    let file = rfd::AsyncFileDialog::new()
        .set_title(t!("dev_screenshot_save"))
        .set_file_name(format!("screenshot.{extension}"))
        .save_file()
        .await;
    let Some(file) = file else {
        return Ok(None);
    };
    std::fs::write(file.path(), image).map_err(|e| e.to_string())?;
    Ok(Some(file.path().to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_bounded_and_filtered_without_case() {
        let mut tools = DeveloperTools::new(Device {
            name: String::new(),
            udid: String::new(),
            device_id: 0,
            usbmuxd_device: None,
            wifi_address: None,
            remote_address: None,
            is_mac: false,
        });
        let lines = (0..MAX_LOG_LINES + 10).map(|i| format!("App line {i}"));
        let _ = tools.update(Message::LogLines(lines.collect()));
        assert_eq!(tools.matching_lines().count(), MAX_LOG_LINES);
        assert_eq!(tools.matching_lines().next(), Some("App line 10"));

        let _ = tools.update(Message::FilterChanged("aPP LINE 5009".to_string()));
        assert_eq!(tools.matching_lines().collect::<Vec<_>>(), ["App line 5009"]);
    }
}
