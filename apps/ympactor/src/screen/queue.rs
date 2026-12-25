//! Installs several apps, or one app on several devices, one after the other.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::widget::{button, checkbox, column, image, progress_bar, row, text};
use iced::{Element, Task};
use plume_store::GsaAccount;
use plume_utils::{Device, Package, PlistInfoTrait, SignerInstallMode, SignerOptions};
use rust_i18n::t;

use super::components::{self, StatusKind};
use super::install_error;
use super::package::{PackageScreen, format_size};
use crate::appearance;
use crate::subscriptions::{InstallEvent, InstallOutcome, run_installation};

#[derive(Debug, Clone)]
pub enum Message {
    AddFiles,
    FilesPicked(Vec<std::path::PathBuf>),
    PackagesLoaded(Vec<Package>, Vec<String>),
    ToggleDevice(String, bool),
    /// The root shows the options of this item.
    Edit(usize),
    Remove(usize),
    /// The root checks the account and starts the queue.
    Start,
    Event(usize, InstallEvent),
    Skipped(usize),
    Finished,
    Stop,
    RetryFailed,
    /// Handled by the root.
    Fix(install_error::Fix),
    /// The root discards the queue.
    Close,
}

#[derive(Debug, Clone, PartialEq)]
enum JobState {
    Waiting,
    /// The percentage, and the bytes per second while the app is sent.
    Running(i32, Option<u64>),
    Done,
    Skipped,
    Failed(String),
}

#[derive(Clone)]
struct Job {
    package: Package,
    options: SignerOptions,
    icon: Option<image::Handle>,
    device: Option<Device>,
    account: Option<GsaAccount>,
}

pub struct QueueScreen {
    /// The apps to install, with their options.
    items: Vec<PackageScreen>,
    /// Where the item whose options are being edited goes back.
    editing: Option<usize>,
    /// UDIDs.
    selected_devices: BTreeSet<String>,
    /// Files that could not be read.
    errors: Vec<String>,
    /// Empty until the queue starts.
    jobs: Vec<(Job, JobState)>,
    running: bool,
    stop: Arc<AtomicBool>,
}

impl QueueScreen {
    pub fn new(items: Vec<PackageScreen>, errors: Vec<String>, device: Option<&Device>) -> Self {
        Self {
            items,
            editing: None,
            selected_devices: device.map(|d| d.udid.clone()).into_iter().collect(),
            errors,
            jobs: Vec::new(),
            running: false,
            stop: Arc::default(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn has_started(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub fn items(&self) -> &[PackageScreen] {
        &self.items
    }

    pub fn into_items(self) -> Vec<PackageScreen> {
        self.items
    }

    /// Once the queue has started, the new apps are installed after the others.
    pub fn add_items(
        &mut self,
        items: Vec<PackageScreen>,
        errors: Vec<String>,
        devices: &[Device],
        account: Option<&GsaAccount>,
    ) -> Task<Message> {
        self.errors = errors;
        let has_started = self.has_started();
        if has_started {
            let jobs = self.jobs_for(&items, devices, account);
            if jobs.is_empty() && !items.is_empty() {
                self.errors.push(t!("install_error_no_device").to_string());
            }
            self.jobs.extend(jobs);
        }
        self.items.extend(items);
        if has_started && !self.running {
            return self.run_waiting();
        }
        Task::none()
    }

    pub fn take_for_editing(&mut self, index: usize) -> Option<PackageScreen> {
        if index >= self.items.len() || self.has_started() {
            return None;
        }
        self.editing = Some(index);
        Some(self.items.remove(index))
    }

    pub fn put_back(&mut self, item: PackageScreen) {
        let index = self.editing.take().unwrap_or(self.items.len());
        self.items.insert(index.min(self.items.len()), item);
    }

    /// Progress over all the jobs.
    pub fn percent(&self) -> i32 {
        let sum: i32 = self
            .jobs
            .iter()
            .map(|(_, state)| match state {
                JobState::Waiting => 0,
                JobState::Running(percent, _) => *percent,
                JobState::Done | JobState::Skipped | JobState::Failed(_) => 100,
            })
            .sum();
        sum / self.jobs.len().max(1) as i32
    }

    /// What to show about a running queue on the other screens.
    pub fn activity(&self) -> components::Activity {
        let running = self
            .jobs
            .iter()
            .position(|(_, state)| matches!(state, JobState::Running(..)));
        let index = running.unwrap_or(0);
        let title = match self.jobs.get(index) {
            Some((job, _)) => {
                let app = app_name(Some(&job.package), &job.options);
                match (&job.device, job.options.install_mode) {
                    (Some(device), SignerInstallMode::Install) => {
                        t!("progress_title_install", app = app, device = device.name)
                    }
                    _ => t!("progress_title_export", app = app),
                }
                .to_string()
            }
            None => t!("queue_title").to_string(),
        };
        components::Activity {
            title,
            step: Some(format!("{}/{}", index + 1, self.jobs.len())),
            percent: self.percent(),
        }
    }

    /// How many jobs finished well, and how many there are.
    pub fn summary(&self) -> (usize, usize) {
        let done = self.jobs.iter().filter(|(_, s)| *s == JobState::Done);
        (done.count(), self.jobs.len())
    }

    pub fn start(&mut self, devices: &[Device], account: Option<&GsaAccount>) -> Task<Message> {
        self.jobs = self.jobs_for(&self.items, devices, account);
        self.run_waiting()
    }

    /// One job per app and selected device. Exports need no device.
    fn jobs_for(
        &self,
        items: &[PackageScreen],
        devices: &[Device],
        account: Option<&GsaAccount>,
    ) -> Vec<(Job, JobState)> {
        let devices: Vec<&Device> = devices
            .iter()
            .filter(|device| self.selected_devices.contains(&device.udid))
            .collect();
        plan(items, &devices)
            .into_iter()
            .filter_map(|(item, device)| {
                let job = Job {
                    package: item.selected_package.clone()?,
                    options: item.options.clone(),
                    icon: item.icon_handle().cloned(),
                    device: device.cloned(),
                    account: account.cloned(),
                };
                Some((job, JobState::Waiting))
            })
            .collect()
    }

    fn run_waiting(&mut self) -> Task<Message> {
        let jobs: Vec<(usize, Job)> = self
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, (_, state))| *state == JobState::Waiting)
            .map(|(index, (job, _))| (index, job.clone()))
            .collect();
        if jobs.is_empty() {
            return Task::none();
        }
        self.running = true;
        self.stop = Arc::default();

        let stop = self.stop.clone();
        let (tx, rx) = futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            for (index, job) in jobs {
                if stop.load(Ordering::Relaxed) {
                    let _ = tx.unbounded_send(Message::Skipped(index));
                    continue;
                }
                let result = run_job(job, |event| {
                    let _ = tx.unbounded_send(Message::Event(index, event));
                });
                let _ = tx.unbounded_send(Message::Event(
                    index,
                    match result {
                        Ok(outcome) => InstallEvent::Done(outcome),
                        Err(e) => InstallEvent::Failed(e),
                    },
                ));
            }
            let _ = tx.unbounded_send(Message::Finished);
        });
        Task::run(rx, |message| message)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::AddFiles => {
                return Task::perform(super::general::pick_packages(), Message::FilesPicked);
            }
            Message::FilesPicked(files) if !files.is_empty() => {
                return super::general::load_packages(files, Message::PackagesLoaded);
            }
            Message::ToggleDevice(udid, selected) => {
                if selected {
                    self.selected_devices.insert(udid);
                } else {
                    self.selected_devices.remove(&udid);
                }
            }
            Message::Event(index, event) => {
                if let Some((_, state)) = self.jobs.get_mut(index) {
                    *state = match event {
                        InstallEvent::Step(_, percent, speed) => JobState::Running(percent, speed),
                        InstallEvent::Done(InstallOutcome::Cancelled) => JobState::Skipped,
                        InstallEvent::Done(_) => JobState::Done,
                        InstallEvent::Failed(e) => JobState::Failed(e),
                    };
                }
            }
            Message::Skipped(index) => {
                if let Some((_, state)) = self.jobs.get_mut(index) {
                    *state = JobState::Skipped;
                }
            }
            Message::Finished => {
                self.running = false;
                if self.stop.load(Ordering::Relaxed) {
                    for (_, state) in &mut self.jobs {
                        if *state == JobState::Waiting {
                            *state = JobState::Skipped;
                        }
                    }
                }
                // Apps may have been added since the queue started.
                return self.run_waiting();
            }
            Message::Stop => self.stop.store(true, Ordering::Relaxed),
            Message::RetryFailed if !self.running => {
                for (_, state) in &mut self.jobs {
                    if matches!(state, JobState::Failed(_) | JobState::Skipped) {
                        *state = JobState::Waiting;
                    }
                }
                return self.run_waiting();
            }
            // The others are handled by the root.
            _ => {}
        }
        Task::none()
    }

    pub fn view(
        &self,
        devices: Vec<(String, String)>,
        to_unlock: Option<&str>,
    ) -> Element<'_, Message> {
        if self.has_started() {
            self.view_jobs()
        } else {
            self.view_setup(devices, to_unlock)
        }
    }

    /// `devices` holds a label and a UDID for each connected device.
    fn view_setup(
        &self,
        devices: Vec<(String, String)>,
        to_unlock: Option<&str>,
    ) -> Element<'_, Message> {
        let mut body = self.view_errors();

        let rows = self.items.iter().enumerate().map(|(index, item)| {
            let actions = row![
                button(text(t!("queue_options")))
                    .on_press(Message::Edit(index))
                    .style(appearance::s_button),
                button(text(t!("options_remove")))
                    .on_press(Message::Remove(index))
                    .style(appearance::s_button),
            ]
            .spacing(appearance::SPACE_S);
            let package = item.selected_package.as_ref();
            let details: Vec<String> = [
                package.and_then(|p| p.get_version()),
                item.options
                    .custom_identifier
                    .clone()
                    .or_else(|| package.and_then(|p| p.get_bundle_identifier())),
            ]
            .into_iter()
            .flatten()
            .collect();
            let name = app_name(package, &item.options);
            components::list_row(
                Some(components::app_icon(item.icon_handle(), &name, 40.0)),
                name,
                Some(details.join(" · ")),
                Some(actions.into()),
            )
        });
        body = body.push(components::section(
            t!("queue_apps").to_string(),
            components::card(
                column![
                    components::list(rows.collect()),
                    button(text(t!("queue_add")))
                        .on_press(Message::AddFiles)
                        .style(appearance::s_button),
                ]
                .spacing(appearance::SPACE_M)
                .into(),
            ),
        ));

        let connected = devices
            .iter()
            .any(|(_, udid)| self.selected_devices.contains(udid));
        let device_list: Element<'_, Message> = if devices.is_empty() {
            text(components::no_device_text(
                to_unlock,
                t!("utilities_no_device_connected"),
            ))
            .into()
        } else {
            column(devices.into_iter().map(|(label, udid)| {
                checkbox(self.selected_devices.contains(&udid))
                    .label(label)
                    .on_toggle(move |on| Message::ToggleDevice(udid.clone(), on))
                    .into()
            }))
            .spacing(appearance::SPACE_S)
            .into()
        };
        body = body.push(components::section(
            t!("queue_devices").to_string(),
            components::card(device_list),
        ));

        let needs_device = self
            .items
            .iter()
            .any(|item| item.options.install_mode == SignerInstallMode::Install);
        let reason = if self.items.is_empty() {
            Some(t!("queue_reason_no_app"))
        } else if needs_device && !connected {
            Some(t!("queue_reason_no_device"))
        } else {
            None
        };
        let can_start = reason.is_none();
        let subtitle = reason.unwrap_or_else(|| t!("queue_subtitle"));
        components::page(
            t!("queue_title").to_string(),
            Some(subtitle.to_string()),
            vec![
                button(text(t!("cancel")))
                    .on_press(Message::Close)
                    .style(appearance::s_button)
                    .into(),
                button(text(t!("queue_start")))
                    .on_press_maybe(can_start.then_some(Message::Start))
                    .style(appearance::p_button)
                    .into(),
            ],
            body.into(),
        )
    }

    fn view_errors(&self) -> iced::widget::Column<'_, Message> {
        column(self.errors.iter().map(|error| {
            components::copyable_error(error.clone(), appearance::FONT_CAPTION)
        }))
        .spacing(appearance::SPACE_L)
    }

    fn view_jobs(&self) -> Element<'_, Message> {
        let rows = self.jobs.iter().map(|(job, state)| {
            let (kind, label) = match state {
                JobState::Waiting => (StatusKind::Neutral, t!("queue_waiting").to_string()),
                JobState::Running(percent, speed) => {
                    let speed = speed.map(|speed| format!(" · {}/s", format_size(speed)));
                    let label = format!("{percent}%{}", speed.unwrap_or_default());
                    (StatusKind::Info, label)
                }
                JobState::Done => (StatusKind::Ok, t!("progress_done").to_string()),
                JobState::Skipped => (
                    StatusKind::Neutral,
                    t!("queue_skipped").to_string(),
                ),
                JobState::Failed(_) => (StatusKind::Danger, t!("queue_failed").to_string()),
            };
            let device = match (&job.device, job.options.install_mode) {
                (Some(device), SignerInstallMode::Install) => device.name.clone(),
                _ => t!("options_install_mode_export").to_string(),
            };
            let name = app_name(Some(&job.package), &job.options);
            let mut content = column![components::list_row(
                Some(components::app_icon(job.icon.as_ref(), &name, 40.0)),
                name,
                Some(device),
                Some(components::status_pill(kind, label)),
            )];
            if let JobState::Failed(error) = state {
                content = content
                    .push(components::copyable_error(
                        error.clone(),
                        appearance::FONT_CAPTION,
                    ))
                    .push(install_error::fix_button(error, Message::Fix));
            }
            content.into()
        });

        let mut actions: Vec<Element<'_, Message>> = Vec::new();
        if self.running {
            let stopping = self.stop.load(Ordering::Relaxed);
            actions.push(
                button(text(t!("queue_add")))
                    .on_press_maybe((!stopping).then_some(Message::AddFiles))
                    .style(appearance::s_button)
                    .into(),
            );
            actions.push(
                button(text(t!("queue_stop")))
                    .on_press_maybe((!stopping).then_some(Message::Stop))
                    .style(appearance::s_button)
                    .into(),
            );
        } else {
            let (done, total) = self.summary();
            if done < total {
                actions.push(
                    button(text(t!("queue_retry")))
                        .on_press(Message::RetryFailed)
                        .style(appearance::s_button)
                        .into(),
                );
            }
            actions.push(
                button(text(t!("progress_done")))
                    .on_press(Message::Close)
                    .style(appearance::p_button)
                    .into(),
            );
        }
        components::page(
            t!("queue_title").to_string(),
            self.running
                .then(|| t!("progress_keep_connected").to_string()),
            actions,
            self.view_errors()
                .push(
                    progress_bar(0.0..=100.0, self.percent() as f32)
                        .girth(8)
                        .style(appearance::s_progress),
                )
                .push(components::card(components::list(rows.collect())))
                .into(),
        )
    }
}

fn app_name(package: Option<&Package>, options: &SignerOptions) -> String {
    options
        .custom_name
        .clone()
        .or_else(|| package.and_then(|p| p.get_name()))
        .unwrap_or_else(|| t!("apps_app_fallback").to_string())
}

/// Pairs each app with each device; an app that is only exported appears once.
fn plan<'a>(
    items: &'a [PackageScreen],
    devices: &[&'a Device],
) -> Vec<(&'a PackageScreen, Option<&'a Device>)> {
    items
        .iter()
        .flat_map(|item| match item.options.install_mode {
            SignerInstallMode::Install => devices.iter().map(|d| (item, Some(*d))).collect(),
            SignerInstallMode::Export => vec![(item, None)],
        })
        .collect()
}

fn run_job(job: Job, on_event: impl Fn(InstallEvent) + Sync) -> Result<InstallOutcome, String> {
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        // Ends once the install drops its sender.
        scope.spawn(|| rx.into_iter().for_each(&on_event));
        let result = runtime.block_on(run_installation(
            &job.package,
            job.device.as_ref(),
            &job.options,
            job.account.as_ref(),
            &tx,
        ));
        // Work left behind by the install may hold another sender.
        drop(runtime);
        drop(tx);
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(mode: SignerInstallMode) -> PackageScreen {
        let options = SignerOptions {
            install_mode: mode,
            ..Default::default()
        };
        PackageScreen::new(None, options)
    }

    fn device(udid: &str) -> Device {
        Device {
            name: udid.to_string(),
            udid: udid.to_string(),
            device_id: 0,
            usbmuxd_device: None,
            wifi_address: None,
            remote_address: None,
            is_mac: false,
        }
    }

    #[test]
    fn every_app_goes_to_every_device_and_exports_run_once() {
        let items = [
            item(SignerInstallMode::Install),
            item(SignerInstallMode::Export),
        ];
        let (a, b) = (device("a"), device("b"));
        let udids: Vec<_> = plan(&items, &[&a, &b])
            .into_iter()
            .map(|(_, device)| device.map(|d| d.udid.as_str()))
            .collect();
        assert_eq!(udids, [Some("a"), Some("b"), None]);
    }

    #[test]
    fn an_edited_item_returns_to_its_place() {
        let names = |queue: &QueueScreen| -> Vec<_> {
            queue
                .items()
                .iter()
                .map(|item| item.options.custom_name.clone().unwrap())
                .collect()
        };
        let items = ["a", "b", "c"].map(|name| {
            let mut item = item(SignerInstallMode::Install);
            item.options.custom_name = Some(name.to_string());
            item
        });
        let mut queue = QueueScreen::new(items.into(), Vec::new(), None);
        let mut edited = queue.take_for_editing(1).unwrap();
        edited.options.custom_name = Some("B".to_string());
        queue.put_back(edited);
        assert_eq!(names(&queue), ["a", "B", "c"]);
        assert!(queue.take_for_editing(3).is_none());
    }

    fn package() -> Package {
        let path = std::env::temp_dir().join(format!("ympactor_{}.ipa", uuid::Uuid::new_v4()));
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        archive.start_file("Payload/A.app/Info.plist", options).unwrap();
        let info = plist::Dictionary::from_iter([("CFBundleIdentifier", "a")]);
        let mut plist = Vec::new();
        plist::to_writer_xml(&mut plist, &info).unwrap();
        std::io::Write::write_all(&mut archive, &plist).unwrap();
        archive.finish().unwrap();
        let package = Package::new(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        package
    }

    #[test]
    fn apps_can_be_added_while_the_queue_runs() {
        let item = || PackageScreen::new(Some(package()), SignerOptions::default());
        let devices = [device("a"), device("b")];
        let mut queue = QueueScreen::new(vec![item()], Vec::new(), Some(&devices[0]));
        queue.jobs = queue.jobs_for(&queue.items, &devices, None);
        queue.running = true;

        let _ = queue.add_items(vec![item()], Vec::new(), &devices, None);
        assert_eq!(queue.jobs.len(), 2);
        let _ = queue.add_items(vec![item()], Vec::new(), &devices[1..], None);
        assert_eq!((queue.jobs.len(), queue.errors.len()), (2, 1));

        // Stopping also skips the apps that were added.
        let _ = queue.update(Message::Stop);
        let _ = queue.update(Message::Finished);
        assert!(queue.jobs.iter().all(|(_, state)| *state == JobState::Skipped));
        assert!(!queue.is_running());
        for item in queue.into_items() {
            item.selected_package.unwrap().remove_package_stage();
        }
    }
}
