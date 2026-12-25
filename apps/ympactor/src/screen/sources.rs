use std::borrow::Cow;

use iced::widget::{button, column, container, progress_bar, row, text, text_input};
use iced::{Alignment, Element, Fill, Task};
use plume_utils::Package;
use rust_i18n::t;

use super::components;
use super::package::format_size;
use crate::appearance;
use crate::sources::{self, Download, Source};
use crate::subscriptions::run_in_background;

/// Rows shown per source: some list thousands of apps.
const MAX_ROWS: usize = 50;

#[derive(Debug, Clone)]
pub enum Message {
    UrlChanged(String),
    LinkChanged(String),
    SearchChanged(String),
    AddSource,
    Retry(String),
    SourceLoaded(String, Result<Source, String>),
    /// The root saves the source, or asks whether to remove it.
    SaveSource(String),
    RemoveSource(String),
    DownloadLink,
    Install(String, Download),
    Progress(Option<u8>),
    Downloaded(Result<Package, String>),
    CancelDownload,
    /// The root opens the package's options.
    PackageReady(Package),
    Back,
}

struct ActiveDownload {
    name: String,
    percent: Option<u8>,
    // Leaving the screen stops the download.
    _handle: iced::task::Handle,
}

struct Entry {
    url: String,
    state: Option<Result<Source, String>>,
    is_saved: bool,
}

pub struct SourcesScreen {
    /// The address of the source to add.
    url: String,
    /// The .ipa file to download.
    link: String,
    search: String,
    entries: Vec<Entry>,
    source_error: Option<String>,
    download_error: Option<String>,
    download: Option<ActiveDownload>,
}

impl SourcesScreen {
    pub fn new(urls: &[String]) -> (Self, Task<Message>) {
        let screen = Self {
            url: String::new(),
            link: String::new(),
            search: String::new(),
            entries: urls
                .iter()
                .map(|url| Entry {
                    url: url.clone(),
                    state: None,
                    is_saved: true,
                })
                .collect(),
            source_error: None,
            download_error: None,
            download: None,
        };
        let tasks = urls.iter().cloned().map(Self::load);
        (screen, Task::batch(tasks))
    }

    fn load(url: String) -> Task<Message> {
        let key = url.clone();
        run_in_background(
            move || async move { sources::fetch(&url).await },
            move |result| Message::SourceLoaded(key, result),
        )
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::UrlChanged(url) => self.url = url,
            Message::LinkChanged(link) => self.link = link,
            Message::SearchChanged(search) => self.search = search,
            Message::AddSource => match sources::normalize_url(&self.url) {
                Ok(url) if self.entries.iter().any(|entry| entry.url == url) => {
                    self.source_error = None;
                    self.url.clear();
                }
                Ok(url) => {
                    self.source_error = None;
                    self.entries.push(Entry {
                        url: url.clone(),
                        state: None,
                        is_saved: false,
                    });
                    return Self::load(url);
                }
                Err(e) => self.source_error = Some(e),
            },
            Message::Retry(url) => {
                if let Some(entry) = self.entries.iter_mut().find(|entry| entry.url == url) {
                    entry.state = None;
                    return Self::load(url);
                }
            }
            Message::SourceLoaded(url, result) => {
                let Some(index) = self.entries.iter().position(|entry| entry.url == url) else {
                    return Task::none();
                };
                let entry = &mut self.entries[index];
                if !entry.is_saved {
                    // Only keep a new source once it is known to work.
                    if let Err(e) = result {
                        self.entries.remove(index);
                        self.source_error = Some(e);
                        return Task::none();
                    }
                    entry.is_saved = true;
                    entry.state = Some(result);
                    self.url.clear();
                    return Task::done(Message::SaveSource(url));
                }
                entry.state = Some(result);
            }
            Message::RemoveSource(url) => self.entries.retain(|entry| entry.url != url),
            Message::DownloadLink => match sources::normalize_url(&self.link) {
                Ok(url) => {
                    let name = url.clone();
                    return self.start_download(name, Download { url, sha256: None });
                }
                Err(e) => self.download_error = Some(e),
            },
            Message::Install(name, download) => return self.start_download(name, download),
            Message::Progress(percent) => {
                if let Some(download) = &mut self.download {
                    download.percent = percent;
                }
            }
            Message::Downloaded(result) => {
                self.download = None;
                match result {
                    Ok(package) => return Task::done(Message::PackageReady(package)),
                    Err(e) => self.download_error = Some(e),
                }
            }
            Message::CancelDownload => self.download = None,
            // Handled by the root.
            Message::SaveSource(_) | Message::PackageReady(_) | Message::Back => {}
        }
        Task::none()
    }

    fn start_download(&mut self, name: String, download: Download) -> Task<Message> {
        if self.download.is_some() {
            return Task::none();
        }
        self.download_error = None;

        let (tx, rx) = futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            let result = tokio::runtime::Runtime::new()
                .map_err(|e| e.to_string())
                .and_then(|rt| {
                    rt.block_on(sources::download(download, |percent| {
                        tx.unbounded_send(Message::Progress(percent)).is_ok()
                    }))
                });
            // Nobody waits for it anymore: don't leave its files behind.
            if let Err(e) = tx.unbounded_send(Message::Downloaded(result))
                && let Message::Downloaded(Ok(package)) = e.into_inner()
            {
                package.remove_package_stage();
            }
        });
        let (task, handle) = Task::run(rx, |message| message).abortable();
        self.download = Some(ActiveDownload {
            name,
            percent: None,
            _handle: handle.abort_on_drop(),
        });
        task
    }

    pub fn view(&self) -> Element<'_, Message> {
        let mut body = column![self.view_input()].spacing(appearance::SPACE_L);

        if let Some(download) = &self.download {
            body = body.push(self.view_download(download));
        }
        if self.entries.is_empty() {
            body = body.push(components::empty_state(
                super::scene::apps(),
                t!("sources_empty_title").to_string(),
                t!("sources_empty_body").to_string(),
                None,
            ));
        } else {
            body = body.push(
                text_input(t!("sources_search"), &self.search)
                    .style(appearance::s_text_input)
                    .on_input(Message::SearchChanged)
                    .padding(8),
            );
        }
        for entry in &self.entries {
            body = body.push(self.view_source(entry));
        }

        components::page_with_header(
            super::general::install_header(true, Message::Back),
            body.into(),
        )
    }

    fn view_input(&self) -> Element<'_, Message> {
        components::card(
            column![
                address_field(
                    t!("sources_address"),
                    Some(t!("sources_warning")),
                    &self.url,
                    Message::UrlChanged,
                    t!("sources_add"),
                    Some(Message::AddSource),
                    &self.source_error,
                ),
                address_field(
                    t!("sources_link"),
                    None,
                    &self.link,
                    Message::LinkChanged,
                    t!("sources_download_ipa"),
                    self.download.is_none().then_some(Message::DownloadLink),
                    &self.download_error,
                ),
            ]
            .spacing(appearance::SPACE_L)
            .into(),
        )
    }

    fn view_download<'a>(&'a self, download: &'a ActiveDownload) -> Element<'a, Message> {
        let title = match download.percent {
            Some(percent) => format!("{} · {percent}%", download.name),
            None => download.name.clone(),
        };
        components::card(
            column![
                row![
                    text(title).width(Fill),
                    button(text(t!("cancel")))
                        .on_press(Message::CancelDownload)
                        .style(appearance::s_button),
                ]
                .spacing(appearance::SPACE_M)
                .align_y(Alignment::Center),
                progress_bar(0.0..=100.0, f32::from(download.percent.unwrap_or(0)))
                    .girth(8)
                    .style(appearance::s_progress),
            ]
            .spacing(appearance::SPACE_M)
            .into(),
        )
    }

    fn view_source<'a>(&'a self, entry: &'a Entry) -> Element<'a, Message> {
        let name = match &entry.state {
            Some(Ok(source)) => source.name.clone(),
            _ => entry.url.clone(),
        };
        let header = row![
            text(name)
                .font(appearance::bold_font())
                .size(appearance::FONT_SUBHEAD),
            container(text("")).width(Fill),
            matches!(entry.state, Some(Err(_))).then(|| {
                button(text(t!("progress_retry")))
                    .on_press(Message::Retry(entry.url.clone()))
                    .style(appearance::s_button)
            }),
            button(text(t!("options_remove")))
                .on_press(Message::RemoveSource(entry.url.clone()))
                .style(appearance::q_button),
        ]
        .spacing(appearance::SPACE_S)
        .align_y(Alignment::Center);

        let content: Element<'_, Message> = match &entry.state {
            None => text(t!("utilities_loading")).into(),
            Some(Err(e)) => components::copyable_error(e.clone(), appearance::FONT_CAPTION),
            Some(Ok(source)) => {
                let search = self.search.to_lowercase();
                let mut matches = source
                    .apps
                    .iter()
                    .filter(|app| app.name.to_lowercase().contains(&search));
                let mut rows: Vec<Element<'_, Message>> = matches
                    .by_ref()
                    .take(MAX_ROWS)
                    .map(|app| {
                        let details: Vec<String> = [
                            app.version.clone(),
                            app.size.map(format_size),
                            app.developer.clone(),
                        ]
                        .into_iter()
                        .flatten()
                        .collect();
                        let install = button(text(t!("install")))
                            .on_press_maybe(self.download.is_none().then(|| {
                                Message::Install(app.name.clone(), app.download.clone())
                            }))
                            .style(appearance::s_button);
                        components::list_row(
                            None,
                            app.name.clone(),
                            Some(details.join(" · ")),
                            Some(install.into()),
                        )
                    })
                    .collect();
                let hidden = matches.count();
                if hidden > 0 {
                    rows.push(text(t!("sources_more", count = hidden)).into());
                }
                if rows.is_empty() {
                    rows.push(text(t!("sources_no_apps")).into());
                }
                components::list(rows)
            }
        };

        column![header, components::card(content)]
            .spacing(appearance::SPACE_S)
            .into()
    }
}

/// An address to type, with the button that uses it and what went wrong with the last one.
/// `on_submit` is `None` while the button must wait.
fn address_field<'a>(
    label: Cow<'a, str>,
    helper: Option<Cow<'a, str>>,
    value: &'a str,
    on_input: fn(String) -> Message,
    action: Cow<'a, str>,
    on_submit: Option<Message>,
    error: &Option<String>,
) -> Element<'a, Message> {
    let on_submit = on_submit.filter(|_| !value.trim().is_empty());
    let control = row![
        text_input("https://", value)
            .style(appearance::s_text_input)
            .on_input(on_input)
            .on_submit_maybe(on_submit.clone())
            .padding(8),
        button(text(action))
            .on_press_maybe(on_submit)
            .style(appearance::s_button),
    ]
    .spacing(appearance::SPACE_S)
    .align_y(Alignment::Center);
    let error = error
        .clone()
        .map(|error| components::copyable_error(error, appearance::FONT_CAPTION));
    column![components::field(
        label.to_string(),
        helper.map(|helper| helper.to_string()),
        control.into()
    )]
    .push(error)
    .spacing(appearance::SPACE_XS)
    .into()
}
