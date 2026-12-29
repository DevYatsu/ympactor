pub(crate) mod apps;
pub(crate) mod components;
mod developer;
pub(crate) mod general;
pub(crate) mod install_error;
pub(crate) mod login;
pub(crate) mod login_error;
pub(crate) mod onboarding;
mod package;
mod progress;
mod queue;
#[cfg(test)]
mod render;
mod scene;
mod select;
mod selectable_text;
mod sensitive_text;
pub(crate) mod settings;
mod signing_assets;
mod sources;
mod utilties;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use iced::Length::Fill;
use iced::event::{self, Event, Status};
use iced::keyboard::{self, Key, key};
use iced::widget::operation::{focus_next, focus_previous};
use iced::widget::{column, container, mouse_area, row, stack, text};
use iced::window;
use iced::{Element, Subscription, Task, Theme};

use plume_store::AccountStore;
use plume_utils::{Device, PlistInfoTrait, SignerOptions};
use rust_i18n::t;

use self::settings::UpdateStatus;
use crate::subscriptions;
use crate::tray::YmpactorTray;
use crate::{appearance, defaults};

// On macOS the titlebar is transparent and the traffic lights float over the
// top-left corner, so the sidebar starts below them. Onboarding keeps its own
// spacer instead (see view_top_bar's replacement in `view`).
#[cfg(target_os = "macos")]
const SIDEBAR_TOP_INSET: f32 = 28.0;
#[cfg(not(target_os = "macos"))]
const SIDEBAR_TOP_INSET: f32 = appearance::SPACE_L;

// Onboarding keeps the old full-window layout; on macOS its content still
// starts below the traffic lights.
#[cfg(target_os = "macos")]
const WINDOW_TOP_PADDING: f32 = 2.0;
#[cfg(not(target_os = "macos"))]
const WINDOW_TOP_PADDING: f32 = appearance::THEME_PADDING;

static REFRESH_DAEMON_DEVICES: std::sync::OnceLock<crate::refresh::ConnectedDevices> =
    std::sync::OnceLock::new();

pub fn set_refresh_daemon_devices(devices: crate::refresh::ConnectedDevices) {
    let _ = REFRESH_DAEMON_DEVICES.set(devices);
}

/// Whether a device is connected with USB or on the same network.
pub(crate) fn is_nearby(udid: &str) -> bool {
    REFRESH_DAEMON_DEVICES
        .get()
        .and_then(|devices| devices.lock().ok()?.get(udid).cloned())
        .is_some_and(|device| device.remote_address.is_none())
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum Message {
    // Navigation
    NavigateToScreen(YmpactorScreenType),
    NextScreen,
    PreviousScreen,
    TabPressed {
        shift: bool,
    },

    // Device management
    ComboBoxSelected(String),
    DeviceConnected(Device),
    /// A device on Wi-Fi is locked, or not anymore.
    DeviceLocked(Device, bool),
    DeviceDisconnected(u32),
    /// The UDID of a device, and whether its Developer Mode is off.
    DeveloperModeChecked(String, bool),

    // Tray
    TrayMenuClicked(tray_icon::menu::MenuId),
    TrayIconClicked,
    #[cfg(target_os = "linux")]
    GtkTick,
    #[cfg(target_os = "macos")]
    MacOsActivationTick,

    // Refresh operations
    RefreshAppNow {
        udid: String,
        app_path: String,
    },
    ForgetApp {
        udid: String,
        app_path: String,
    },
    /// Install a newer package over an app: pick the file, load it, then show its options.
    UpdateApp {
        udid: String,
        app_path: String,
    },
    UpdateFilePicked {
        udid: String,
        app_path: String,
        file: Option<std::path::PathBuf>,
    },
    UpdatePackageLoaded {
        udid: String,
        app_path: String,
        package: Result<plume_utils::Package, String>,
    },
    RefreshAllNow,
    RefreshesChanged(Vec<crate::refresh::Refreshing>),
    RefreshFinished {
        total: usize,
        failed: usize,
    },
    UpdateTrayMenu,

    // Window management
    /// The user may come back from the system's settings, so what depends on them is redrawn.
    WindowFocused,
    /// Another launch of the app, with the files it was asked to open.
    RelaunchRequested(Vec<std::path::PathBuf>),
    ShowWindow,
    HideWindow,
    Quit,

    SystemThemeChanged(iced::theme::Mode),
    UpdateChecked {
        /// The user asked for the check, so they want to hear about failures too.
        is_manual: bool,
        result: Result<Option<crate::updates::Release>, String>,
    },
    DownloadUpdate {
        release: crate::updates::Release,
        is_manual: bool,
    },
    UpdateDownloaded {
        release: crate::updates::Release,
        is_manual: bool,
        result: Result<(), String>,
    },
    InstallUpdate,
    UpdateInstalled(Result<crate::self_update::Installation, String>),

    // Login sheet
    Login(login::Message),

    // Onboarding
    OnboardingScreen(onboarding::Message),

    ApplyFix(install_error::Fix),

    // Banner
    ShowBanner(components::Banner),
    DismissBanner,
    /// Opens the settings at their last section.
    ShowSettings(settings::Tab),
    AutoDismissBanner(u64),

    // Pending confirmations
    ConfirmPending,
    CancelPending,

    // Export P12
    ExportP12Finished(Result<Option<std::path::PathBuf>, String>),

    // Keyboard
    /// Whether something on the page, like an open list, already reacted to it.
    EscapePressed(bool),
    /// Cmd/Ctrl+O.
    OpenFileShortcut,
    OpenFiles(Vec<std::path::PathBuf>),
    /// Double-click on the macOS title strip, like a native titlebar.
    ToggleMaximize(window::Id),

    // Screen-specific messages
    MainScreen(general::Message),
    AppsScreen(apps::Message),
    SourcesScreen(sources::Message),
    QueueScreen(queue::Message),
    UtilitiesScreen(utilties::Message),
    /// The app's name, and whether it was removed.
    AppUninstalled(String, Result<(), String>),
    SettingsScreen(settings::Message),
    InstallerScreen(package::Message),
    ProgressScreen(progress::Message),
    CertificateResetRequested(crate::certificate_reset::ConfirmationRequest),
    ConfirmCertificateReset,
    CancelCertificateReset,

    // Installation
    StartInstallation,
}

#[derive(Debug, Clone)]
pub enum PendingConfirm {
    RemoveAccount(String), // email
    /// The user's own certificate.
    RemoveCertificate,
    /// What leaves the options of an app, and loses the changes to them.
    DiscardEdits(Box<Message>),
    /// The address of an app source.
    RemoveSource(String),
    /// The user opened another version than the one that is running.
    SwitchVersion(crate::relaunch::OtherVersion),
    ResetAnisette {
        then_sign_in: bool,
    },
    ForgetApp { udid: String, app_path: String },
    UninstallApp {
        device: Device,
        app: plume_utils::InstalledApp,
    },
    RemoveAsset {
        email: String,
        team_id: String,
        removal: crate::signing_assets::Removal,
    },
}

pub struct Ympactor {
    current_screen: YmpactorScreen,
    installer_screen: Option<package::PackageScreen>,
    /// The progress screen of an install that keeps running while another screen is shown.
    background_install: Option<progress::ProgressScreen>,
    queue: Option<queue::QueueScreen>,
    refreshes: Vec<crate::refresh::Refreshing>,
    devices: Vec<Device>,
    selected_device: Option<Device>,
    /// The selected device, once it disconnected. No other one is selected in its place.
    away_device: Option<Device>,
    /// The names of the devices to unlock, by UDID. They come and go on Wi-Fi until then, which
    /// must not show.
    locked_devices: HashMap<String, String>,
    /// UDIDs of the devices whose Developer Mode is off.
    developer_mode_off: HashSet<String>,
    tray: Option<YmpactorTray>,
    main_window: Option<window::Id>,
    account_store: Option<AccountStore>,
    login_sheet: Option<login::LoginForm>,
    banner: Option<components::Banner>,
    banner_generation: u64,
    /// The install or the queue on screen goes on once signed in.
    pending_installation: bool,
    certificate_reset_queue: VecDeque<crate::certificate_reset::ConfirmationRequest>,
    selected_locale: Option<String>,
    pending_confirm: Option<PendingConfirm>,
    exporting_p12: bool,
    theme: appearance::PlumeTheme,
    updates: UpdateStatus,
    last_update_check: std::time::Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub enum YmpactorScreenType {
    Main,
    Apps,
    Utilities,
    Settings,
    Installer,
    Progress,
}

enum YmpactorScreen {
    Main(general::GeneralScreen),
    Apps(apps::AppsScreen),
    Sources(sources::SourcesScreen),
    /// Shows `Ympactor::queue`, which outlives the screen while it installs.
    Queue,
    Utilities(utilties::UtilitiesScreen),
    Settings(settings::SettingsScreen),
    Installer(package::PackageScreen),
    Progress(progress::ProgressScreen),
    Onboarding(onboarding::OnboardingScreen),
}

fn check_developer_mode(device: &Device) -> Task<Message> {
    if device.is_mac {
        return Task::none();
    }
    let (device, udid) = (device.clone(), device.udid.clone());
    crate::subscriptions::run_in_background(
        move || async move {
            device
                .needs_developer_mode()
                .await
                .map_err(|e| e.to_string())
        },
        move |result| {
            if let Err(e) = &result {
                log::debug!("Can't tell whether Developer Mode is on: {e}");
            }
            Message::DeveloperModeChecked(udid, result == Ok(true))
        },
    )
}

impl Ympactor {
    pub fn new() -> (Self, Task<Message>) {
        let mut tray = YmpactorTray::new();
        let store = Self::init_account_store_sync();
        tray.update_refresh_apps(&store);
        let selected_locale = store.locale().map(str::to_string);
        if let Some(code) = &selected_locale {
            rust_i18n::set_locale(code);
        }
        let theme = appearance::PlumeTheme::from_choice(store.is_dark(), iced::theme::Mode::None);
        let start_in_tray = crate::startup::start_in_tray_from_args();
        let needs_onboarding = store.accounts().is_empty();
        let (main_window, open_task) = if start_in_tray && !needs_onboarding {
            (None, Task::none())
        } else {
            let (id, open_task) = window::open(defaults::default_window_settings());
            (Some(id), open_task.discard())
        };
        crate::macos_app::set_main_window_visible(true);
        crate::macos_app::reset_activation_state();

        let login_sheet = store
            .account_to_sign_in_again()
            .map(|account| login::LoginForm::for_account(Some(account)));
        if login_sheet.is_some() && main_window.is_none() {
            // Nobody sees the sheet before the window opens, and the refreshes fail until then.
            std::thread::spawn(|| crate::refresh::notify(&t!("login_session_replaced")));
        }

        let current_screen = if needs_onboarding {
            YmpactorScreen::Onboarding(onboarding::OnboardingScreen::new())
        } else if store.refreshes().values().any(|device| !device.is_empty()) {
            // How the apps are doing matters more than the next install.
            YmpactorScreen::Apps(apps::AppsScreen::new(Some(&store)))
        } else {
            YmpactorScreen::Main(general::GeneralScreen::new())
        };
        // Signed in with a version that did not save the known devices.
        let find_devices = match store.selected_account() {
            Some(account) if crate::wifi::knows_no_device() && !account.team_id().is_empty() => {
                crate::wifi::remember_team_devices(account.clone(), vec![account.team_id().clone()])
            }
            _ => Task::none(),
        };

        (
            Self {
                current_screen,
                installer_screen: None,
                background_install: None,
                queue: None,
                refreshes: Vec::new(),
                devices: Vec::new(),
                selected_device: None,
                away_device: None,
                locked_devices: HashMap::new(),
                developer_mode_off: HashSet::new(),
                tray: Some(tray),
                main_window,
                account_store: Some(store),
                login_sheet,
                banner: None,
                banner_generation: 0,
                pending_installation: false,
                certificate_reset_queue: VecDeque::new(),
                selected_locale,
                pending_confirm: None,
                exporting_p12: false,
                theme,
                updates: UpdateStatus::default(),
                last_update_check: std::time::Instant::now(),
            },
            Task::batch([
                open_task,
                iced::system::theme().map(Message::SystemThemeChanged),
                Self::check_for_updates(false),
                find_devices,
                Task::done(Message::OpenFiles(crate::startup::files_from_args())),
            ]),
        )
    }

    /// Asks before `message` leaves the options of an app that the user changed.
    fn asks_to_discard(&mut self, message: &Message) -> bool {
        let has_edits = matches!(
            &self.current_screen,
            YmpactorScreen::Installer(installer) if !installer.in_queue && installer.has_edits()
        );
        if has_edits {
            self.pending_confirm = Some(PendingConfirm::DiscardEdits(Box::new(message.clone())));
        }
        has_edits
    }

    /// Starts what waited for the sign-in.
    fn pending_start(&self) -> Message {
        match self.current_screen {
            YmpactorScreen::Queue => Message::QueueScreen(queue::Message::Start),
            _ => Message::InstallerScreen(package::Message::RequestInstallation),
        }
    }

    fn sign_in_again(&mut self) {
        // The install that failed goes on once signed in.
        if matches!(self.current_screen, YmpactorScreen::Progress(_))
            && let Some(installer) = self.installer_screen.take()
        {
            self.current_screen = YmpactorScreen::Installer(installer);
            self.pending_installation = true;
        }
        let account = self
            .account_store
            .as_ref()
            .and_then(AccountStore::account_to_sign_in_again);
        self.login_sheet = Some(login::LoginForm::for_account(account));
    }

    fn init_account_store_sync() -> AccountStore {
        let path = defaults::get_data_path().join("accounts.json");
        AccountStore::load_or_recover_sync(&path).unwrap_or_else(|e| {
            log::error!("Failed to load the account store: {e}");
            AccountStore::default()
        })
    }

    /// The devices of the picker, with a unique label for each.
    fn labeled_devices(&self) -> Vec<(String, &Device)> {
        let devices: Vec<&Device> = self
            .devices
            .iter()
            .filter(|d| !d.is_mac && !self.is_locked(d))
            .collect();
        plume_utils::device_labels(&devices)
            .into_iter()
            .zip(devices)
            .collect()
    }

    /// A device can be connected in several ways at the same time. USB is preferred, then Wi-Fi.
    fn best_connection(&self, udid: &str) -> Option<&Device> {
        self.devices
            .iter()
            .filter(|d| d.udid == udid)
            .min_by_key(|d| {
                let is_usb = d.usbmuxd_device.as_ref().is_some_and(|u| {
                    matches!(u.connection_type, idevice::usbmuxd::Connection::Usb)
                });
                (d.remote_address.is_some(), !is_usb)
            })
    }

    /// Leaves out a device that the user has to unlock first.
    fn ready_connection(&self, udid: &str) -> Option<&Device> {
        self.best_connection(udid).filter(|d| !self.is_locked(d))
    }

    fn is_locked(&self, device: &Device) -> bool {
        device.is_on_wifi() && self.locked_devices.contains_key(&device.udid)
    }

    /// The device to unlock before an install, when none is ready for it.
    fn device_to_unlock(&self) -> Option<&str> {
        if self.selected_device.is_some() {
            return None;
        }
        match &self.away_device {
            Some(away) => self.locked_devices.get(&away.udid),
            None => self.locked_devices.values().next(),
        }
        .map(String::as_str)
    }

    /// Tells the refresh daemon how to reach a device. It may refresh a locked one.
    fn sync_daemon_device(&self, udid: &str) {
        let Some(mut daemon_devices) = REFRESH_DAEMON_DEVICES.get().and_then(|d| d.lock().ok())
        else {
            return;
        };
        match self.best_connection(udid) {
            Some(device) => daemon_devices.insert(udid.to_string(), device.clone()),
            None => daemon_devices.remove(udid),
        };
    }

    fn refresh_targets(targets: Vec<crate::refresh::RefreshTarget>) -> Task<Message> {
        let Some(devices) = REFRESH_DAEMON_DEVICES.get().cloned() else {
            return Task::none();
        };
        let store = Self::init_account_store_sync();
        let queue: Vec<_> = targets
            .iter()
            .filter_map(|(udid, path)| {
                let device = store.get_refresh_device(udid)?;
                let app = device.app(path)?;
                crate::refresh::QueuedRefresh::new(device, app)
            })
            .collect();
        let total = queue.len();
        if total == 0 {
            return Task::none();
        }
        subscriptions::run_in_background(
            move || async move { Ok(crate::refresh::refresh_now(devices, queue).await) },
            move |result| Message::RefreshFinished {
                total,
                failed: result.unwrap_or(total),
            },
        )
    }

    fn needs_onboarding(&self) -> bool {
        match &self.account_store {
            None => true,
            Some(store) => store.accounts().is_empty(),
        }
    }

    fn ensure_selected_account(&mut self) {
        self.account_store = Some(Self::init_account_store_sync());
        if let Some(store) = &mut self.account_store
            && !store.accounts().is_empty() && store.selected_account().is_none() {
                let mut emails: Vec<_> = store.accounts().keys().cloned().collect();
                emails.sort();
                if let Some(email) = emails.first() {
                    let _ = store.account_select_sync(email);
                }
            }
    }

    fn save_signed_in_account(&mut self, account: plume_store::GsaAccount) -> String {
        let email = account.email().clone();
        // Always change a freshly loaded store: the refresh daemon and running installs write
        // it too, and saving an older in-memory copy would discard their updates.
        let mut store = Self::init_account_store_sync();
        if let Err(e) = store.accounts_add_sync(account) {
            log::error!("Failed to save account: {:?}", e);
        }
        self.account_store = Some(store);
        email
    }

    fn forward_to_onboarding(&mut self, msg: onboarding::Message) -> Task<Message> {
        match &mut self.current_screen {
            YmpactorScreen::Onboarding(screen) => screen.update(msg).map(Message::OnboardingScreen),
            _ => Task::none(),
        }
    }

    fn start_teams_fetch(account_store: &Option<AccountStore>, email: String) -> Task<Message> {
        if let Some(store) = account_store
            && let Some(account) = store.accounts().get(&email) {
                let account = account.clone();
                return subscriptions::run_in_background(
                    move || async move { subscriptions::fetch_teams(&account).await },
                    |result| Message::OnboardingScreen(onboarding::Message::TeamsLoaded(result)),
                );
            }
        Task::none()
    }

    /// Asks Apple for what the settings show about the selected account.
    /// The tools of the selected device, on the tab that was open for the one before it.
    fn show_device_tools(&mut self) -> Task<Message> {
        let mut screen = utilties::UtilitiesScreen::new(self.selected_device.clone());
        if let YmpactorScreen::Utilities(before) = &self.current_screen {
            screen.tab = before.tab;
        }
        self.current_screen = YmpactorScreen::Utilities(screen);
        Task::done(Message::UtilitiesScreen(utilties::Message::RefreshApps))
    }

    fn load_settings_account(&mut self) -> Task<Message> {
        let YmpactorScreen::Settings(screen) = &mut self.current_screen else {
            return Task::none();
        };
        screen.assets = Default::default();
        let Some(account) = self
            .account_store
            .as_ref()
            .and_then(|s| s.selected_account())
        else {
            return Task::none();
        };
        Task::batch([
            Task::done(Message::SettingsScreen(settings::Message::FetchTeams(
                account.email().clone(),
            ))),
            Task::done(Message::SettingsScreen(settings::Message::LoadAssets)),
        ])
    }

    fn start_teams_fetch_for_settings(
        account_store: &Option<AccountStore>,
        email: String,
    ) -> Task<Message> {
        if let Some(store) = account_store
            && let Some(account) = store.accounts().get(&email) {
                let account = account.clone();
                return subscriptions::run_in_background(
                    move || async move { subscriptions::fetch_teams(&account).await },
                    move |result| {
                        Message::SettingsScreen(settings::Message::TeamsLoaded(email, result))
                    },
                );
            }
        Task::none()
    }

    fn respond_to_next_certificate_reset(&mut self, accepted: bool) {
        if let Some(request) = self.certificate_reset_queue.pop_front() {
            request.respond(accepted);
        }
    }

    fn cancel_pending_certificate_resets(&mut self) {
        while let Some(request) = self.certificate_reset_queue.pop_front() {
            request.respond(false);
        }
    }

    fn check_for_updates(is_manual: bool) -> Task<Message> {
        subscriptions::run_in_background(crate::updates::check, move |result| {
            Message::UpdateChecked { is_manual, result }
        })
    }

    /// Also offers a downloaded update in the tray menu, which works without a window.
    fn set_update_status(&mut self, status: UpdateStatus) -> Task<Message> {
        self.updates = status;
        let version = match &self.updates {
            UpdateStatus::Ready(release) => Some(release.version.clone()),
            _ => None,
        };
        if let Some(tray) = &mut self.tray {
            tray.set_ready_update(version);
        }
        Task::done(Message::UpdateTrayMenu)
    }

    pub fn theme(&self) -> Theme {
        self.theme.to_iced_theme()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        let activity = self.install_activity().or_else(|| self.refresh_activity());
        if let Some(tray) = &mut self.tray
            && tray.set_activity(activity, &self.refreshes)
            && let Some(store) = &self.account_store
        {
            tray.update_refresh_apps(store);
        }
        task
    }

    fn install_activity(&self) -> Option<components::Activity> {
        let install = match &self.current_screen {
            YmpactorScreen::Progress(progress) => Some(progress),
            _ => self.background_install.as_ref(),
        };
        if let Some(install) = install.filter(|install| install.is_installing) {
            return Some(install.activity());
        }
        let queue = self.queue.as_ref().filter(|queue| queue.is_running());
        queue.map(|queue| queue.activity())
    }

    fn refresh_activity(&self) -> Option<components::Activity> {
        let current = self.refreshes.iter().max_by_key(|r| r.percent)?;
        let step = current.step.map(|step| progress::step_status(step, current.speed));
        let step = step.unwrap_or_else(|| t!("queue_waiting").to_string());
        let (title, step) = match self.refreshes.len() {
            1 => (
                t!(
                    "refresh_one_started",
                    app = current.app,
                    device = current.device
                ),
                step,
            ),
            count => (
                t!("refresh_all_started", count = count),
                format!("{} · {step}", current.app),
            ),
        };
        Some(components::Activity {
            title: title.to_string(),
            step: Some(step),
            percent: current.percent,
        })
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        let leaves_options = match &message {
            Message::NavigateToScreen(_) | Message::PreviousScreen => true,
            Message::OpenFiles(files) => !files.is_empty() && !self.install_running(),
            _ => false,
        };
        if leaves_options && self.asks_to_discard(&message) {
            return Task::none();
        }
        match message {
            Message::WindowFocused => Task::none(),
            Message::RefreshesChanged(refreshes) => {
                self.refreshes = refreshes;
                Task::none()
            }
            Message::SystemThemeChanged(mode) => {
                let choice = self.account_store.as_ref().and_then(AccountStore::is_dark);
                self.theme = appearance::PlumeTheme::from_choice(choice, mode);
                Task::none()
            }
            Message::UpdateChecked { is_manual, result } => match result {
                _ if matches!(self.updates, UpdateStatus::Installing(_)) => Task::none(),
                Ok(Some(release)) => {
                    // Already on its way since an earlier check.
                    if let UpdateStatus::Downloading(known) | UpdateStatus::Ready(known) =
                        &self.updates
                        && *known == release
                    {
                        return Task::none();
                    }
                    if release.download.is_some() {
                        return Task::done(Message::DownloadUpdate { release, is_manual });
                    }
                    let status = UpdateStatus::Available(release.clone());
                    let is_news = self.updates != status;
                    let tray_task = self.set_update_status(status);
                    if is_manual || !is_news {
                        return tray_task;
                    }
                    let banner = t!("update_banner", version = release.version).to_string();
                    tray_task.chain(Task::done(Message::ShowBanner(components::Banner::info(
                        banner,
                    ))))
                }
                Ok(None) => self.set_update_status(UpdateStatus::UpToDate),
                Err(e) => {
                    log::warn!("Failed to check for updates: {e}");
                    if !is_manual {
                        return Task::none();
                    }
                    self.updates = UpdateStatus::Unknown;
                    Task::done(Message::ShowBanner(components::Banner::error(
                        t!("update_failed", error = e).to_string(),
                    )))
                }
            },
            Message::DownloadUpdate { release, is_manual } => {
                let tray_task = self.set_update_status(UpdateStatus::Downloading(release.clone()));
                let wanted = release.clone();
                let download = subscriptions::run_in_background(
                    move || crate::updates::download(wanted),
                    move |result| Message::UpdateDownloaded {
                        release,
                        is_manual,
                        result: result.map(drop),
                    },
                );
                Task::batch([tray_task, download])
            }
            Message::UpdateDownloaded {
                release,
                is_manual,
                result,
            } => {
                // A newer release may have replaced it in the meantime.
                if self.updates != UpdateStatus::Downloading(release.clone()) {
                    return Task::none();
                }
                match result {
                    Ok(()) => {
                        let version = release.version.clone();
                        let tray_task = self.set_update_status(UpdateStatus::Ready(release));
                        let message = t!("update_ready_banner", version = version).to_string();
                        if self.main_window.is_none() {
                            // Sending blocks on some platforms.
                            std::thread::spawn(move || {
                                notify_rust::Notification::new()
                                    .summary(crate::APP_NAME)
                                    .body(&message)
                                    .show()
                                    .ok();
                            });
                            return tray_task;
                        }
                        let banner = Message::ShowBanner(components::Banner::info(message));
                        Task::batch([tray_task, Task::done(banner)])
                    }
                    Err(e) => {
                        log::warn!("Failed to download the update: {e}");
                        self.updates = UpdateStatus::Available(release);
                        if !is_manual {
                            return Task::none();
                        }
                        Task::done(Message::ShowBanner(components::Banner::error(
                            t!("update_install_failed", error = e).to_string(),
                        )))
                    }
                }
            }
            Message::InstallUpdate => {
                let UpdateStatus::Ready(release) = &self.updates else {
                    return Task::none();
                };
                if self.install_running() || crate::refresh::is_refreshing() {
                    return Task::batch([
                        Task::done(Message::ShowWindow),
                        Task::done(Message::ShowBanner(components::Banner::info(
                            t!("install_busy").to_string(),
                        ))),
                    ]);
                }
                let release = release.clone();
                self.updates = UpdateStatus::Installing(release.clone());
                subscriptions::run_in_background(
                    move || crate::updates::install(release),
                    Message::UpdateInstalled,
                )
            }
            Message::UpdateInstalled(result) => {
                let result = result.and_then(|installation| {
                    crate::relaunch::release();
                    installation.launch().map_err(|e| e.to_string())
                });
                let Err(e) = result else {
                    return Task::done(Message::Quit);
                };
                log::error!("Failed to install the update: {e}");
                if let UpdateStatus::Installing(release) = &self.updates {
                    self.updates = UpdateStatus::Ready(release.clone());
                }
                Task::batch([
                    Task::done(Message::ShowWindow),
                    Task::done(Message::ShowBanner(components::Banner::error(
                        t!("update_install_failed", error = e).to_string(),
                    ))),
                ])
            }
            Message::ComboBoxSelected(value) => {
                self.away_device = None;
                self.selected_device = self
                    .labeled_devices()
                    .into_iter()
                    .find(|(label, _)| *label == value)
                    .map(|(_, device)| device.clone());

                if let YmpactorScreen::Utilities(_) = self.current_screen {
                    return self.show_device_tools();
                }

                Task::none()
            }
            Message::DeveloperModeChecked(udid, is_off) => {
                if is_off {
                    self.developer_mode_off.insert(udid);
                } else {
                    self.developer_mode_off.remove(&udid);
                }
                Task::none()
            }
            Message::DeviceLocked(device, true) => {
                self.locked_devices.insert(device.udid, device.name);
                Task::none()
            }
            Message::DeviceLocked(device, false) => {
                let was_locked = self.locked_devices.remove(&device.udid).is_some();
                if was_locked && self.devices.iter().any(|d| d.device_id == device.device_id) {
                    return Task::done(Message::DeviceConnected(device));
                }
                Task::none()
            }
            Message::DeviceConnected(device) => {
                let check = check_developer_mode(&device);
                if !self.devices.iter().any(|d| d.device_id == device.device_id) {
                    self.devices.push(device.clone());
                }
                self.sync_daemon_device(&device.udid);
                if self.is_locked(&device) {
                    return check;
                }

                // The first setup has no picker to change device with.
                if matches!(self.current_screen, YmpactorScreen::Onboarding(_)) {
                    self.away_device = None;
                }
                if self.selected_device.is_none()
                    && becomes_selected(&device, self.away_device.as_ref())
                {
                    self.selected_device = Some(device.clone());
                    self.away_device = None;
                }

                if let YmpactorScreen::Utilities(_) = self.current_screen {
                    return Task::batch([check, self.show_device_tools()]);
                }

                check
            }
            Message::DeviceDisconnected(id) => {
                let left = self.devices.iter().find(|d| d.device_id == id).cloned();
                self.devices.retain(|d| d.device_id != id);

                if let Some(selected) = self.selected_device.take_if(|d| d.device_id == id) {
                    // It may still be connected another way.
                    self.selected_device = self.ready_connection(&selected.udid).cloned();
                    if self.selected_device.is_none() {
                        self.away_device = Some(selected);
                    }
                }

                if let Some(left) = left {
                    self.sync_daemon_device(&left.udid);
                    if self.is_locked(&left) {
                        return Task::none();
                    }
                }

                if let YmpactorScreen::Utilities(_) = self.current_screen {
                    return self.show_device_tools();
                }

                Task::none()
            }
            Message::NavigateToScreen(screen_type) => {
                if matches!(self.current_screen, YmpactorScreen::Onboarding(_)) {
                    return Task::none();
                }
                self.navigate_to_screen(screen_type.clone());

                if screen_type == YmpactorScreenType::Utilities {
                    return Task::done(Message::UtilitiesScreen(utilties::Message::RefreshApps));
                }

                self.load_settings_account()
            }

            Message::TabPressed { shift } => {
                if shift {
                    focus_previous()
                } else {
                    focus_next()
                }
            }
            Message::NextScreen => {
                let next_screen = match self.current_screen {
                    YmpactorScreen::Main(_) => YmpactorScreenType::Installer,
                    YmpactorScreen::Apps(_) => return Task::none(),
                    YmpactorScreen::Sources(_) | YmpactorScreen::Queue => return Task::none(),
                    YmpactorScreen::Utilities(_) => return Task::none(),
                    YmpactorScreen::Installer(_) => YmpactorScreenType::Progress,
                    YmpactorScreen::Settings(_) => return Task::none(),
                    YmpactorScreen::Progress(_) => return Task::none(),
                    YmpactorScreen::Onboarding(_) => return Task::none(),
                };

                self.navigate_to_screen(next_screen);
                Task::none()
            }
            Message::PreviousScreen => match &self.current_screen {
                YmpactorScreen::Main(_) | YmpactorScreen::Queue => Task::none(),
                YmpactorScreen::Apps(_) | YmpactorScreen::Sources(_) => {
                    self.navigate_to_screen(YmpactorScreenType::Main);
                    Task::none()
                }
                YmpactorScreen::Utilities(_) => {
                    self.navigate_to_screen(YmpactorScreenType::Main);
                    Task::none()
                }
                YmpactorScreen::Installer(_) => {
                    self.navigate_to_screen(YmpactorScreenType::Main);
                    Task::none()
                }
                YmpactorScreen::Progress(p) if p.is_installing => Task::none(),
                YmpactorScreen::Progress(_) => {
                    if let Some(installer) = self.installer_screen.take() {
                        self.current_screen = YmpactorScreen::Installer(installer);
                    } else {
                        self.navigate_to_screen(YmpactorScreenType::Main);
                    }
                    Task::none()
                }
                YmpactorScreen::Settings(_) => {
                    self.navigate_to_screen(YmpactorScreenType::Main);
                    Task::none()
                }
                YmpactorScreen::Onboarding(_) => Task::none(),
            },
            Message::TrayIconClicked => Task::done(Message::ShowWindow),
            Message::TrayMenuClicked(id) => {
                if let Some(tray) = &self.tray {
                    if let Some(action) = tray.get_action(&id) {
                        match action {
                            crate::tray::TrayAction::Show => Task::done(Message::ShowWindow),
                            crate::tray::TrayAction::Quit => Task::done(Message::Quit),
                            crate::tray::TrayAction::InstallUpdate => {
                                Task::done(Message::InstallUpdate)
                            }
                            crate::tray::TrayAction::RefreshAll => {
                                Task::done(Message::RefreshAllNow)
                            }
                            crate::tray::TrayAction::RefreshApp { udid, app_path } => {
                                Task::done(Message::RefreshAppNow {
                                    udid: udid.clone(),
                                    app_path: app_path.clone(),
                                })
                            }
                            crate::tray::TrayAction::ForgetApp { udid, app_path } => {
                                Task::done(Message::ForgetApp {
                                    udid: udid.clone(),
                                    app_path: app_path.clone(),
                                })
                            }
                        }
                    } else {
                        Task::none()
                    }
                } else {
                    Task::none()
                }
            }
            #[cfg(target_os = "linux")]
            Message::GtkTick => {
                while gtk::glib::MainContext::default().iteration(false) {}
                Task::none()
            }
            #[cfg(target_os = "macos")]
            Message::MacOsActivationTick => {
                if self.main_window.is_none() && crate::macos_app::activation_reopen_requested() {
                    Task::done(Message::RelaunchRequested(Vec::new()))
                } else {
                    Task::none()
                }
            }
            Message::RelaunchRequested(files) => {
                if self.pending_confirm.is_none() {
                    self.pending_confirm =
                        crate::relaunch::take_other_version().map(PendingConfirm::SwitchVersion);
                }
                let show = if self.main_window.is_none() || !files.is_empty() {
                    Task::done(Message::ShowWindow)
                } else {
                    Task::none()
                };
                Task::batch([show, Task::done(Message::OpenFiles(files))])
            }
            Message::CertificateResetRequested(request) => {
                self.certificate_reset_queue.push_back(request);
                if self.main_window.is_none() {
                    Task::done(Message::ShowWindow)
                } else {
                    Task::none()
                }
            }
            Message::ConfirmCertificateReset => {
                self.respond_to_next_certificate_reset(true);
                Task::none()
            }
            Message::CancelCertificateReset => {
                self.respond_to_next_certificate_reset(false);
                Task::none()
            }
            Message::ShowWindow => {
                crate::macos_app::set_main_window_visible(true);
                if let Some(id) = self.main_window {
                    // A minimized window ignores the focus request.
                    window::minimize(id, false).chain(window::gain_focus(id))
                } else {
                    let (id, open_task) = window::open(defaults::default_window_settings());
                    self.main_window = Some(id);
                    // Opening a window does not bring the app in front of the others.
                    open_task.then(window::gain_focus)
                }
            }
            Message::HideWindow => {
                if let Some(id) = self.main_window {
                    self.cancel_pending_certificate_resets();
                    self.main_window = None;
                    crate::macos_app::set_main_window_visible(false);
                    window::close(id)
                } else {
                    Task::none()
                }
            }
            Message::Quit => {
                self.tray.take();
                std::process::exit(0);
            }
            Message::Login(msg) => {
                let Some(form) = self.login_sheet.as_mut() else {
                    return Task::none();
                };
                // A cancelled attempt keeps running in the background; drop its late results
                // so they can't land in a sheet that was reopened since.
                let is_attempt_result = matches!(
                    msg,
                    login::Message::LoginSuccess(_)
                        | login::Message::LoginFailed(_)
                        | login::Message::RequestTwoFactor { .. }
                );
                if is_attempt_result && !form.is_awaiting_result() {
                    return Task::none();
                }
                let task = form.update(msg.clone());

                match msg {
                    login::Message::LoginSuccess(account) => {
                        let email = self.save_signed_in_account(account);
                        self.login_sheet = None;
                        self.ensure_selected_account();

                        if let YmpactorScreen::Settings(screen) = &mut self.current_screen {
                            let tab = screen.tab;
                            *screen = settings::SettingsScreen::new();
                            screen.tab = tab;
                        }

                        let mut tasks = vec![
                            self.load_settings_account(),
                            Task::done(Message::ShowBanner(components::Banner::success(
                                t!("login_success", email = email).to_string(),
                            ))),
                        ];

                        if self.pending_installation {
                            self.pending_installation = false;
                            tasks.push(Task::done(self.pending_start()));
                        }

                        Task::batch(tasks)
                    }
                    login::Message::LoginCancel | login::Message::TwoFactorCancel => {
                        self.login_sheet = None;
                        self.pending_installation = false;
                        Task::none()
                    }
                    login::Message::ResetAnisette => {
                        self.pending_confirm = Some(PendingConfirm::ResetAnisette {
                            then_sign_in: false,
                        });
                        Task::none()
                    }
                    _ => task.map(Message::Login),
                }
            }
            Message::OnboardingScreen(msg) => {
                if !matches!(self.current_screen, YmpactorScreen::Onboarding(_)) {
                    return Task::none();
                }

                match msg {
                    onboarding::Message::ResetAnisette => {
                        self.pending_confirm = Some(PendingConfirm::ResetAnisette {
                            then_sign_in: false,
                        });
                        Task::none()
                    }
                    onboarding::Message::Fix(fix) => Task::done(Message::ApplyFix(fix)),
                    onboarding::Message::Login(login::Message::LoginSuccess(account)) => {
                        let email = self.save_signed_in_account(account.clone());
                        let fetch_task = Self::start_teams_fetch(&self.account_store, email);
                        let task = self.forward_to_onboarding(onboarding::Message::Login(
                            login::Message::LoginSuccess(account),
                        ));
                        Task::batch([task, fetch_task])
                    }
                    onboarding::Message::TeamsLoaded(result) => {
                        // Without a team nothing can be signed, so surface it here instead of
                        // letting every later install fail.
                        let result = match result {
                            Ok(teams) if teams.is_empty() => {
                                Err(t!("onboarding_no_teams").to_string())
                            }
                            other => other,
                        };
                        let find_devices = match (&result, &self.account_store) {
                            (Ok(teams), Some(store)) => {
                                let teams = teams.iter().map(|team| team.id.clone()).collect();
                                let account = store.selected_account().cloned();
                                account.map_or_else(Task::none, |account| {
                                    crate::wifi::remember_team_devices(account, teams)
                                })
                            }
                            _ => Task::none(),
                        };
                        let auto_advance = matches!(&result, Ok(teams) if teams.len() == 1);
                        let next = if auto_advance {
                            self.account_store = Some(Self::init_account_store_sync());
                            if let Ok(teams) = &result
                                && teams.len() == 1
                                    && let Some(store) = &mut self.account_store
                                        && let Some(account) = store.selected_account().cloned() {
                                            let email = account.email().clone();
                                            let team_id = teams[0].id.clone();
                                            if let Err(e) =
                                                store.update_account_team_sync(&email, team_id)
                                            {
                                                log::error!("Failed to update team: {:?}", e);
                                            } else {
                                                self.account_store =
                                                    Some(Self::init_account_store_sync());
                                            }
                                        }
                            self.forward_to_onboarding(onboarding::Message::AutoAdvance)
                        } else {
                            self.forward_to_onboarding(onboarding::Message::TeamsLoaded(result))
                        };
                        Task::batch([next, find_devices])
                    }
                    onboarding::Message::ContinueTeam(team_id) => {
                        self.account_store = Some(Self::init_account_store_sync());
                        if let Some(store) = &mut self.account_store
                            && let Some(account) = store.selected_account().cloned() {
                                let email = account.email().clone();
                                if let Err(e) =
                                    store.update_account_team_sync(&email, team_id.clone())
                                {
                                    log::error!("Failed to update team: {:?}", e);
                                } else {
                                    self.account_store = Some(Self::init_account_store_sync());
                                }
                            }
                        self.forward_to_onboarding(onboarding::Message::ContinueTeam(team_id))
                    }
                    onboarding::Message::RetryTeams => {
                        let email = self
                            .account_store
                            .as_ref()
                            .and_then(|s| s.selected_account().map(|a| a.email().clone()));
                        if let Some(email) = email {
                            let fetch_task = Self::start_teams_fetch(&self.account_store, email);
                            let task = self.forward_to_onboarding(onboarding::Message::RetryTeams);
                            Task::batch([task, fetch_task])
                        } else {
                            Task::none()
                        }
                    }
                    onboarding::Message::TrustDevice => {
                        if let Some(device) = self.selected_device.clone() {
                            let _ = self.forward_to_onboarding(onboarding::Message::TrustDevice);
                            subscriptions::run_in_background(
                                move || async move {
                                    device.pair().await.map_err(|e| e.to_string())
                                },
                                |result| {
                                    Message::OnboardingScreen(onboarding::Message::PairResult(
                                        result,
                                    ))
                                },
                            )
                        } else {
                            Task::none()
                        }
                    }
                    onboarding::Message::Finish => {
                        self.account_store = Some(Self::init_account_store_sync());
                        self.navigate_to_screen(YmpactorScreenType::Main);
                        Task::done(Message::ShowBanner(components::Banner::success(
                            t!("onboarding_done").to_string(),
                        )))
                    }
                    _ => self.forward_to_onboarding(msg),
                }
            }
            Message::ApplyFix(fix) => {
                match fix {
                    install_error::Fix::SignIn => self.sign_in_again(),
                    install_error::Fix::ResetAnisette => {
                        self.pending_confirm =
                            Some(PendingConfirm::ResetAnisette { then_sign_in: true });
                    }
                    install_error::Fix::OpenSettings => {
                        return self.update(Message::ShowSettings(settings::Tab::Account));
                    }
                    install_error::Fix::OpenDeveloperSite => {
                        let _ = open::that("https://developer.apple.com/account");
                    }
                }
                Task::none()
            }
            Message::ShowBanner(banner) => {
                let kind = banner.kind;
                self.banner = Some(banner);
                self.banner_generation += 1;
                let generation = self.banner_generation;

                if matches!(
                    kind,
                    components::BannerKind::Success | components::BannerKind::Info
                ) {
                    Task::perform(
                        async move {
                            let (tx, rx) = futures::channel::oneshot::channel();
                            std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_secs(5));
                                let _ = tx.send(());
                            });
                            let _ = rx.await;
                            generation
                        },
                        Message::AutoDismissBanner,
                    )
                } else {
                    Task::none()
                }
            }
            Message::ShowSettings(tab) => {
                let shown = self.update(Message::NavigateToScreen(YmpactorScreenType::Settings));
                if let YmpactorScreen::Settings(screen) = &mut self.current_screen {
                    screen.tab = tab;
                }
                shown
            }
            Message::DismissBanner => {
                self.banner = None;
                Task::none()
            }
            Message::AutoDismissBanner(generation) => {
                if generation == self.banner_generation {
                    self.banner = None;
                }
                Task::none()
            }
            Message::EscapePressed(is_handled) => {
                if self.certificate_reset_queue.front().is_some() {
                    return Task::done(Message::CancelCertificateReset);
                }
                if self.pending_confirm.is_some() {
                    self.pending_confirm = None;
                    return Task::none();
                }
                if self.login_sheet.is_some() {
                    self.login_sheet = None;
                    self.pending_installation = false;
                    return Task::none();
                }
                if is_handled || matches!(self.current_screen, YmpactorScreen::Onboarding(_)) {
                    return Task::none();
                }
                if matches!(
                    self.current_screen,
                    YmpactorScreen::Settings(_)
                        | YmpactorScreen::Apps(_)
                        | YmpactorScreen::Sources(_)
                        | YmpactorScreen::Utilities(_)
                        | YmpactorScreen::Installer(_)
                ) {
                    return Task::done(Message::PreviousScreen);
                }
                Task::none()
            }
            Message::ToggleMaximize(id) => window::toggle_maximize(id),
            Message::OpenFiles(files) => {
                if files.is_empty() || matches!(self.current_screen, YmpactorScreen::Onboarding(_))
                {
                    return Task::none();
                }
                self.discard_finished_queue();
                if self.install_running() {
                    let is_new = self.queue.is_none();
                    let device = self.selected_device.as_ref();
                    self.queue.get_or_insert_with(|| {
                        queue::QueueScreen::new(Vec::new(), Vec::new(), device)
                    });
                    let add = Task::done(Message::QueueScreen(queue::Message::FilesPicked(files)));
                    if !is_new {
                        return add;
                    }
                    return add.chain(Task::done(Message::ShowBanner(components::Banner::info(
                        t!("queue_waits").to_string(),
                    ))));
                }
                // The result of the last install would show instead of the files.
                self.background_install = None;
                // A new main screen would lose the files that are already loading.
                if !matches!(self.current_screen, YmpactorScreen::Main(_)) {
                    self.navigate_to_screen(YmpactorScreenType::Main);
                }
                if self.queue.is_some() {
                    return Task::done(Message::QueueScreen(queue::Message::FilesPicked(files)));
                }
                Task::done(Message::MainScreen(general::Message::FilesDropped(files)))
            }
            Message::OpenFileShortcut => {
                if matches!(self.current_screen, YmpactorScreen::Onboarding(_)) {
                    return Task::none();
                }
                Task::perform(general::pick_packages(), Message::OpenFiles)
            }
            Message::MainScreen(msg) => {
                if let YmpactorScreen::Main(ref mut screen) = self.current_screen {
                    let task = screen.update(msg.clone()).map(Message::MainScreen);

                    if let general::Message::NavigateToInstaller(package) = msg {
                        self.open_installer(package);
                    } else if let general::Message::NavigateToQueue(packages, errors) = msg {
                        return self.open_queue(packages, errors);
                    } else if let general::Message::OpenSources = msg {
                        let urls = Self::init_account_store_sync().sources().to_vec();
                        let (screen, task) = sources::SourcesScreen::new(&urls);
                        self.current_screen = YmpactorScreen::Sources(screen);
                        return task.map(Message::SourcesScreen);
                    }

                    task
                } else {
                    // The user left while the packages were loading.
                    match msg {
                        general::Message::NavigateToInstaller(package) => {
                            package.remove_package_stage();
                        }
                        general::Message::PackagesLoaded(packages, _)
                        | general::Message::NavigateToQueue(packages, _) => {
                            packages.into_iter().for_each(|p| p.remove_package_stage());
                        }
                        _ => {}
                    }
                    Task::none()
                }
            }
            Message::QueueScreen(msg) => {
                let msg = match msg {
                    queue::Message::PackagesLoaded(packages, errors) if self.queue.is_some() => {
                        let items = packages.into_iter().map(Self::package_screen).collect();
                        return self.add_to_queue(items, errors);
                    }
                    msg => msg,
                };
                let Some(queue) = self.queue.as_mut() else {
                    if let queue::Message::PackagesLoaded(packages, _) = msg {
                        packages.into_iter().for_each(|p| p.remove_package_stage());
                    }
                    return Task::none();
                };
                match msg {
                    queue::Message::Edit(index) => {
                        if let Some(mut item) = queue.take_for_editing(index) {
                            item.in_queue = true;
                            self.current_screen = YmpactorScreen::Installer(item);
                        }
                        Task::none()
                    }
                    queue::Message::Remove(index) => {
                        if let Some(item) = queue.take_for_editing(index) {
                            Self::cleanup_package_stage(&item);
                        }
                        Task::none()
                    }
                    queue::Message::Fix(fix) => Task::done(Message::ApplyFix(fix)),
                    queue::Message::Start => self.start_queue(),
                    queue::Message::Close => {
                        if !queue.is_running() {
                            for item in self.queue.take().into_iter().flat_map(|q| q.into_items()) {
                                Self::cleanup_package_stage(&item);
                            }
                            self.navigate_to_screen(YmpactorScreenType::Main);
                        }
                        Task::none()
                    }
                    queue::Message::Finished => {
                        let task = queue.update(msg);
                        if queue.is_running() {
                            return task.map(Message::QueueScreen);
                        }
                        let (done, total) = queue.summary();
                        let text = t!("queue_finished", done = done, total = total).to_string();
                        let banner = if done == total {
                            components::Banner::success(text)
                        } else {
                            components::Banner::error(text)
                        };
                        Task::batch([
                            Task::done(Message::UpdateTrayMenu),
                            Task::done(Message::ShowBanner(banner)),
                        ])
                    }
                    _ => queue.update(msg).map(Message::QueueScreen),
                }
            }
            Message::SourcesScreen(msg) => {
                let YmpactorScreen::Sources(ref mut screen) = self.current_screen else {
                    if let sources::Message::PackageReady(package)
                    | sources::Message::Downloaded(Ok(package)) = msg
                    {
                        package.remove_package_stage();
                    }
                    return Task::none();
                };
                match msg {
                    sources::Message::Back => Task::done(Message::PreviousScreen),
                    sources::Message::PackageReady(package) => {
                        self.open_installer(package);
                        Task::none()
                    }
                    sources::Message::SaveSource(url) => {
                        let mut store = Self::init_account_store_sync();
                        if let Err(e) = store.add_source_sync(url) {
                            log::error!("Failed to save the source: {e}");
                        }
                        self.account_store = Some(store);
                        Task::none()
                    }
                    sources::Message::RemoveSource(url) => {
                        self.pending_confirm = Some(PendingConfirm::RemoveSource(url));
                        Task::none()
                    }
                    _ => screen.update(msg).map(Message::SourcesScreen),
                }
            }
            Message::AppsScreen(msg) => {
                if !matches!(self.current_screen, YmpactorScreen::Apps(_)) {
                    return Task::none();
                }
                match msg {
                    apps::Message::Tick => {
                        // The daemon may have updated accounts.json on disk; reload.
                        self.account_store = Some(Self::init_account_store_sync());
                        if let YmpactorScreen::Apps(ref mut screen) = self.current_screen {
                            let _ = screen.update(msg);
                            screen.refresh_icons(self.account_store.as_ref());
                        }
                        Task::none()
                    }
                    apps::Message::RefreshNow { udid, app_path } => {
                        Task::done(Message::RefreshAppNow { udid, app_path })
                    }
                    apps::Message::Fix(fix) => Task::done(Message::ApplyFix(fix)),
                    apps::Message::RefreshAll => Task::done(Message::RefreshAllNow),
                    apps::Message::Update { udid, app_path } => {
                        Task::done(Message::UpdateApp { udid, app_path })
                    }
                    apps::Message::Forget { udid, app_path } => {
                        Task::done(Message::ForgetApp { udid, app_path })
                    }
                    apps::Message::ToggleEnabled {
                        udid,
                        app_path,
                        enabled,
                    } => {
                        // Reload first: the refresh daemon writes schedules to disk, and saving
                        // an older in-memory copy would overwrite them.
                        let mut store = Self::init_account_store_sync();
                        let path = std::path::PathBuf::from(&app_path);
                        if let Err(e) = store.update_refresh_app_sync(&udid, &path, |app| {
                            app.enabled = enabled;
                        }) {
                            log::error!("Failed to toggle app enabled: {:?}", e);
                        }
                        self.account_store = Some(store);
                        Task::done(Message::UpdateTrayMenu)
                    }
                    apps::Message::EnableAutoStart => {
                        match crate::startup::set_auto_start_enabled(true) {
                            Ok(()) => Task::done(Message::AppsScreen(apps::Message::Tick)),
                            Err(err) => Task::done(Message::ShowBanner(components::Banner::error(
                                t!("apps_auto_start_error", error = err).to_string(),
                            ))),
                        }
                    }
                    apps::Message::NavigateToInstall => {
                        Task::done(Message::NavigateToScreen(YmpactorScreenType::Main))
                    }
                    other => {
                        if let YmpactorScreen::Apps(ref mut screen) = self.current_screen {
                            screen.update(other).map(Message::AppsScreen)
                        } else {
                            Task::none()
                        }
                    }
                }
            }
            Message::UtilitiesScreen(utilties::Message::Uninstall(device, app)) => {
                self.pending_confirm = Some(PendingConfirm::UninstallApp { device, app });
                Task::none()
            }
            Message::AppUninstalled(name, result) => {
                let banner = match result {
                    Ok(()) => components::Banner::success(
                        t!("device_apps_uninstalled", name = name).to_string(),
                    ),
                    Err(e) => components::Banner::error(
                        t!("device_apps_uninstall_failed", name = name, error = e).to_string(),
                    ),
                };
                let reload = match &mut self.current_screen {
                    YmpactorScreen::Utilities(screen) => {
                        screen.load_all_apps().map(Message::UtilitiesScreen)
                    }
                    _ => Task::none(),
                };
                Task::batch([
                    reload,
                    Task::done(Message::UpdateTrayMenu),
                    Task::done(Message::ShowBanner(banner)),
                ])
            }
            Message::UtilitiesScreen(msg) => {
                if let YmpactorScreen::Utilities(ref mut screen) = self.current_screen {
                    screen.update(msg).map(Message::UtilitiesScreen)
                } else {
                    Task::none()
                }
            }
            Message::SettingsScreen(msg) => {
                if let YmpactorScreen::Settings(ref mut screen) = self.current_screen {
                    match msg {
                        settings::Message::ShowLogin => {
                            self.login_sheet = Some(login::LoginForm::new());
                            if self.main_window.is_none() {
                                return Task::done(Message::ShowWindow);
                            }
                            Task::none()
                        }
                        settings::Message::SelectAccount(index) => {
                            // The index refers to the list on screen, so read it first.
                            let email = self.account_store.as_ref().and_then(|store| {
                                let mut emails: Vec<_> = store.accounts().keys().cloned().collect();
                                emails.sort();
                                emails.get(index).cloned()
                            });
                            self.account_store = Some(Self::init_account_store_sync());
                            if let (Some(store), Some(email)) = (&mut self.account_store, email)
                                && store.account_select_sync(&email).is_ok()
                            {
                                return self.load_settings_account();
                            }
                            Task::none()
                        }
                        settings::Message::RemoveAccount(index) => {
                            if let Some(store) = &self.account_store {
                                let mut emails: Vec<_> = store.accounts().keys().cloned().collect();
                                emails.sort();
                                if let Some(email) = emails.get(index) {
                                    self.pending_confirm =
                                        Some(PendingConfirm::RemoveAccount(email.clone()));
                                }
                            }
                            Task::none()
                        }
                        settings::Message::ExportP12 => {
                            if let Some(account) = self
                                .account_store
                                .as_ref()
                                .and_then(|s| s.selected_account().cloned())
                            {
                                self.exporting_p12 = true;
                                return subscriptions::run_in_background(
                                    move || subscriptions::export_certificate(account),
                                    Message::ExportP12Finished,
                                );
                            }
                            Task::none()
                        }
                        settings::Message::ToggleAutoStart(enabled) => {
                            if let Err(err) = crate::startup::set_auto_start_enabled(enabled) {
                                log::error!("Failed to update auto-start: {err}");
                                return Task::done(Message::ShowBanner(components::Banner::error(
                                    t!("apps_auto_start_error", error = err).to_string(),
                                )));
                            }
                            Task::none()
                        }
                        settings::Message::FetchTeams(ref email) => {
                            // Let the screen mark the email as loading before the fetch starts.
                            let email = email.clone();
                            let _ = screen.update(msg);
                            Self::start_teams_fetch_for_settings(&self.account_store, email)
                        }
                        settings::Message::AssetsLoaded(Ok(ref assets))
                            if self
                                .account_store
                                .as_ref()
                                .and_then(|s| s.selected_account())
                                .is_none_or(|account| !assets.belong_to(account)) =>
                        {
                            // Another account or team was selected since, and is loading.
                            Task::none()
                        }
                        settings::Message::SelectTeam(ref email, ref team_id) => {
                            self.account_store = Some(Self::init_account_store_sync());
                            if let Some(store) = &mut self.account_store {
                                if let Err(e) =
                                    store.update_account_team_sync(email, team_id.clone())
                                {
                                    log::error!("Failed to update team: {:?}", e);
                                } else {
                                    self.account_store = Some(Self::init_account_store_sync());
                                }
                            }
                            self.load_settings_account()
                        }
                        settings::Message::SelectLocale(choice) => {
                            self.selected_locale = choice.clone();
                            let effective = choice
                                .clone()
                                .or_else(defaults::system_locale)
                                .unwrap_or_else(|| "en".to_string());
                            rust_i18n::set_locale(&effective);
                            self.account_store = Some(Self::init_account_store_sync());
                            if let Some(store) = &mut self.account_store
                                && let Err(err) = store.set_locale_sync(choice) {
                                    log::error!("Failed to persist locale: {err}");
                                }
                            Task::none()
                        }
                        settings::Message::SelectTheme(is_dark) => {
                            self.account_store = Some(Self::init_account_store_sync());
                            if let Some(store) = &mut self.account_store
                                && let Err(err) = store.set_is_dark_sync(is_dark)
                            {
                                log::error!("Failed to save the theme: {err}");
                            }
                            iced::system::theme().map(Message::SystemThemeChanged)
                        }
                        settings::Message::SelectAnisetteServer(ref server) => {
                            self.account_store = Some(Self::init_account_store_sync());
                            if let Some(store) = &mut self.account_store
                                && let Err(err) = store.set_anisette_server_sync(server.clone())
                            {
                                log::error!("Failed to save the Anisette server: {err}");
                            }
                            screen.update(msg).map(Message::SettingsScreen)
                        }
                        settings::Message::SelectRefreshDays(days) => {
                            self.account_store = Some(Self::init_account_store_sync());
                            if let Some(store) = &mut self.account_store
                                && let Err(err) = store.set_refresh_days_sync(days)
                            {
                                log::error!("Failed to save when apps are refreshed: {err}");
                            }
                            Task::none()
                        }
                        settings::Message::CheckForUpdates => {
                            self.updates = UpdateStatus::Checking;
                            Self::check_for_updates(true)
                        }
                        settings::Message::DownloadUpdate(release) => {
                            Task::done(Message::DownloadUpdate {
                                release,
                                is_manual: true,
                            })
                        }
                        settings::Message::InstallUpdate => Task::done(Message::InstallUpdate),
                        settings::Message::LoadAssets => {
                            let Some(account) = self
                                .account_store
                                .as_ref()
                                .and_then(|s| s.selected_account().cloned())
                            else {
                                return Task::none();
                            };
                            screen.assets.loading = true;
                            subscriptions::run_in_background(
                                move || crate::signing_assets::load(account),
                                |result| {
                                    Message::SettingsScreen(settings::Message::AssetsLoaded(result))
                                },
                            )
                        }
                        settings::Message::RemoveAsset(removal) => {
                            if let Some(assets) = &screen.assets.assets {
                                self.pending_confirm = Some(PendingConfirm::RemoveAsset {
                                    email: assets.email.clone(),
                                    team_id: assets.team_id.clone(),
                                    removal,
                                });
                            }
                            Task::none()
                        }
                        settings::Message::RemoveCertificate => {
                            self.pending_confirm = Some(PendingConfirm::RemoveCertificate);
                            Task::none()
                        }
                        settings::Message::ResetAnisetteData => {
                            self.pending_confirm = Some(PendingConfirm::ResetAnisette {
                                then_sign_in: false,
                            });
                            Task::none()
                        }
                        settings::Message::Fix(fix) => Task::done(Message::ApplyFix(fix)),
                        _ => screen.update(msg).map(Message::SettingsScreen),
                    }
                } else {
                    Task::none()
                }
            }
            Message::InstallerScreen(msg) => {
                if let YmpactorScreen::Installer(ref mut screen) = self.current_screen {
                    match msg {
                        package::Message::Back | package::Message::RequestInstallation
                            if screen.in_queue =>
                        {
                            self.finish_queue_edit();
                            self.current_screen = YmpactorScreen::Queue;
                            Task::none()
                        }
                        package::Message::InstallOnSeveral => {
                            let screen = std::mem::replace(
                                &mut self.current_screen,
                                YmpactorScreen::Queue,
                            );
                            let YmpactorScreen::Installer(item) = screen else {
                                return Task::none();
                            };
                            self.discard_finished_queue();
                            self.add_to_queue(vec![item], Vec::new())
                        }
                        package::Message::Back => Task::done(Message::PreviousScreen),
                        package::Message::RequestInstallation => {
                            if screen.selected_package.is_none() {
                                return Task::none();
                            }

                            use plume_utils::SignerMode;
                            let account = Self::installer_account(&self.account_store, screen);
                            if matches!(screen.options.mode, SignerMode::Pem)
                                && account.is_none_or(|a| a.is_session_replaced())
                                {
                                    self.pending_installation = true;
                                    self.login_sheet =
                                        Some(login::LoginForm::for_account(account));
                                    if self.main_window.is_none() {
                                        return Task::done(Message::ShowWindow);
                                    }
                                    return Task::none();
                                }

                            self.start_installation_task()
                        }
                        _ => screen.update(msg).map(Message::InstallerScreen),
                    }
                } else {
                    Task::none()
                }
            }
            Message::ProgressScreen(msg) => {
                if let YmpactorScreen::Progress(ref mut screen) = self.current_screen {
                    match msg {
                        progress::Message::Back => Task::done(Message::PreviousScreen),
                        progress::Message::Retry => {
                            if let Some(installer) = self.installer_screen.take() {
                                self.current_screen = YmpactorScreen::Installer(installer);
                            } else {
                                self.navigate_to_screen(YmpactorScreenType::Main);
                                return Task::none();
                            }
                            Task::done(Message::InstallerScreen(
                                package::Message::RequestInstallation,
                            ))
                        }
                        progress::Message::Fix(fix) => Task::done(Message::ApplyFix(fix)),
                        progress::Message::ViewApps => {
                            Task::done(Message::NavigateToScreen(YmpactorScreenType::Apps))
                        }
                        progress::Message::InstallAnother => {
                            self.navigate_to_screen(YmpactorScreenType::Main);
                            Task::none()
                        }
                        progress::Message::Cancelled => {
                            if let Some(installer) = self.installer_screen.take() {
                                self.current_screen = YmpactorScreen::Installer(installer);
                            } else {
                                self.navigate_to_screen(YmpactorScreenType::Main);
                            }
                            Task::done(Message::ShowBanner(components::Banner::info(
                                t!("login_error_cancelled").to_string(),
                            )))
                        }
                        progress::Message::InstallationFinished => {
                            Task::done(Message::UpdateTrayMenu)
                        }
                        _ => screen.update(msg).map(Message::ProgressScreen),
                    }
                } else if let Some(screen) = self.background_install.as_mut() {
                    // The user is on another screen: keep the parked install up to date and
                    // tell them when it ends; its result shows when they return to Install.
                    match msg {
                        progress::Message::Event(subscriptions::InstallEvent::Failed(err)) => {
                            let app = screen.app_name().to_string();
                            let _ = screen.update(progress::Message::Event(
                                subscriptions::InstallEvent::Failed(err),
                            ));
                            Task::done(Message::ShowBanner(components::Banner::error(
                                t!("install_background_failed", app = app).to_string(),
                            )))
                        }
                        progress::Message::Event(_) => {
                            screen.update(msg).map(Message::ProgressScreen)
                        }
                        progress::Message::InstallationFinished => {
                            let app = screen.app_name().to_string();
                            Task::batch([
                                Task::done(Message::UpdateTrayMenu),
                                Task::done(Message::ShowBanner(components::Banner::success(
                                    t!("install_background_done", app = app).to_string(),
                                ))),
                            ])
                        }
                        progress::Message::Cancelled => {
                            self.background_install = None;
                            Task::done(Message::ShowBanner(components::Banner::info(
                                t!("login_error_cancelled").to_string(),
                            )))
                        }
                        _ => Task::none(),
                    }
                } else {
                    Task::none()
                }
            }
            Message::RefreshAppNow { udid, app_path } => {
                Self::refresh_targets(vec![(udid, app_path.into())])
            }
            Message::UpdateApp { udid, app_path } => {
                if self.install_running() {
                    return Task::done(Message::ShowBanner(components::Banner::info(
                        t!("install_busy").to_string(),
                    )));
                }
                Task::perform(general::pick_package(), move |file| {
                    Message::UpdateFilePicked {
                        udid,
                        app_path,
                        file,
                    }
                })
            }
            Message::UpdateFilePicked {
                udid,
                app_path,
                file,
            } => {
                let Some(file) = file else {
                    return Task::none();
                };
                subscriptions::run_in_background(
                    move || async move {
                        plume_utils::Package::new(file).map_err(|e| e.to_string())
                    },
                    move |package| Message::UpdatePackageLoaded {
                        udid,
                        app_path,
                        package,
                    },
                )
            }
            Message::UpdatePackageLoaded {
                udid,
                app_path,
                package,
            } => {
                let package = match package {
                    Ok(package) => package,
                    Err(reason) => {
                        return Task::done(Message::ShowBanner(components::Banner::error(
                            t!("home_invalid_file", reason = reason).to_string(),
                        )));
                    }
                };
                let store = Self::init_account_store_sync();
                let target = store.get_refresh_device(&udid).and_then(|device| {
                    let app = device.app(Path::new(&app_path))?;
                    let target = package::UpdateTarget {
                        udid: udid.clone(),
                        bundle_id: app.bundle_id.clone()?,
                        account: device.account_for(app).to_string(),
                    };
                    Some((target, app.options.clone()))
                });
                // The app may have been forgotten, or an install started, in the meantime.
                let Some((target, saved)) = target.filter(|_| !self.install_running()) else {
                    package.remove_package_stage();
                    return Task::none();
                };
                self.navigate_to_screen(YmpactorScreenType::Main);
                let mut options = SignerOptions::default();
                package.load_into_signer_options(&mut options);
                let mut installer = package::PackageScreen::new(Some(package), options);
                if let Some(saved) = saved {
                    installer.restore_options(&saved);
                }
                installer.set_update_target(target);
                self.current_screen = YmpactorScreen::Installer(installer);
                Task::none()
            }
            Message::RefreshAllNow => {
                self.account_store = Some(Self::init_account_store_sync());
                let connected = self.devices.iter().map(|d| d.udid.clone()).collect();
                let targets = self
                    .account_store
                    .as_ref()
                    .map(|store| crate::refresh::refreshable_apps(store, &connected))
                    .unwrap_or_default();
                if targets.is_empty() {
                    return Task::done(Message::ShowBanner(components::Banner::info(
                        t!("refresh_all_none").to_string(),
                    )));
                }
                Self::refresh_targets(targets)
            }
            Message::RefreshFinished { total, failed } => {
                let mut tasks = vec![Task::done(Message::UpdateTrayMenu)];
                // A single refresh shows its result in its own row.
                if total > 1 {
                    let banner = if failed == 0 {
                        components::Banner::success(
                            t!("refresh_all_done", count = total).to_string(),
                        )
                    } else {
                        components::Banner::error(
                            t!("refresh_all_failed", failed = failed, count = total).to_string(),
                        )
                    };
                    tasks.push(Task::done(Message::ShowBanner(banner)));
                }
                Task::batch(tasks)
            }
            Message::ForgetApp { udid, app_path } => {
                self.pending_confirm = Some(PendingConfirm::ForgetApp { udid, app_path });
                if self.main_window.is_none() {
                    return Task::done(Message::ShowWindow);
                }
                Task::none()
            }
            Message::UpdateTrayMenu => {
                const UPDATE_CHECK_INTERVAL: std::time::Duration =
                    std::time::Duration::from_secs(24 * 60 * 60);

                self.account_store = Some(Self::init_account_store_sync());

                if let Some(store) = &self.account_store {
                    match &mut self.tray {
                        Some(existing_tray) => {
                            existing_tray.update_refresh_apps(store);
                        }
                        None => {
                            let mut new_tray = YmpactorTray::new();
                            new_tray.update_refresh_apps(store);
                            self.tray = Some(new_tray);
                        }
                    }
                }
                // The app can stay in the tray for weeks.
                if self.last_update_check.elapsed() > UPDATE_CHECK_INTERVAL {
                    self.last_update_check = std::time::Instant::now();
                    return Self::check_for_updates(false);
                }
                Task::none()
            }
            Message::ConfirmPending => {
                if let Some(pending) = self.pending_confirm.take() {
                    match pending {
                        PendingConfirm::RemoveAccount(email) => {
                            let mut store = Self::init_account_store_sync();
                            if let Err(e) = crate::refresh::remove_account(&mut store, &email) {
                                log::error!("Failed to remove account: {e}");
                            }
                            self.account_store = Some(store);
                            self.ensure_selected_account();
                            if self.needs_onboarding() {
                                self.current_screen =
                                    YmpactorScreen::Onboarding(onboarding::OnboardingScreen::new());
                            }
                            return Task::batch([
                                self.load_settings_account(),
                                Task::done(Message::UpdateTrayMenu),
                            ]);
                        }
                        PendingConfirm::DiscardEdits(next) => {
                            if let YmpactorScreen::Installer(installer) = &mut self.current_screen
                            {
                                installer.accept_edits();
                            }
                            return Task::done(*next);
                        }
                        PendingConfirm::RemoveSource(url) => {
                            let mut store = Self::init_account_store_sync();
                            if let Err(e) = store.remove_source_sync(&url) {
                                log::error!("Failed to remove the source: {e}");
                            }
                            self.account_store = Some(store);
                            if let YmpactorScreen::Sources(screen) = &mut self.current_screen {
                                return screen
                                    .update(sources::Message::RemoveSource(url))
                                    .map(Message::SourcesScreen);
                            }
                        }
                        PendingConfirm::RemoveCertificate => {
                            if let YmpactorScreen::Settings(screen) = &mut self.current_screen {
                                return screen
                                    .update(settings::Message::RemoveCertificate)
                                    .map(Message::SettingsScreen);
                            }
                        }
                        PendingConfirm::RemoveAsset {
                            email,
                            team_id,
                            removal,
                        } => {
                            let Some(account) = self
                                .account_store
                                .as_ref()
                                .and_then(|s| s.get_account(&email).cloned())
                            else {
                                return Task::none();
                            };
                            if let YmpactorScreen::Settings(screen) = &mut self.current_screen {
                                screen.assets.loading = true;
                            }
                            return subscriptions::run_in_background(
                                move || crate::signing_assets::remove(account, team_id, removal),
                                |result| {
                                    Message::SettingsScreen(settings::Message::AssetsLoaded(result))
                                },
                            );
                        }
                        PendingConfirm::UninstallApp { device, app } => {
                            if self.install_running() {
                                return Task::done(Message::ShowBanner(components::Banner::info(
                                    t!("install_busy").to_string(),
                                )));
                            }
                            return subscriptions::run_in_background(
                                move || async move {
                                    device
                                        .uninstall_app(&app.bundle_id)
                                        .await
                                        .map_err(|e| e.to_string())?;
                                    // Otherwise the next refresh would install it again.
                                    crate::refresh::forget_app(&device.udid, &app.bundle_id)
                                        .map_err(|e| e.to_string())
                                },
                                move |result| Message::AppUninstalled(app.name, result),
                            );
                        }
                        PendingConfirm::SwitchVersion(other) => {
                            if self.install_running() || crate::refresh::is_refreshing() {
                                return Task::done(Message::ShowBanner(components::Banner::info(
                                    t!("install_busy").to_string(),
                                )));
                            }
                            crate::relaunch::release();
                            return match crate::self_update::launch_program(&other.program) {
                                Ok(()) => Task::done(Message::Quit),
                                Err(e) => Task::done(Message::ShowBanner(
                                    components::Banner::error(
                                        t!("update_install_failed", error = e).to_string(),
                                    ),
                                )),
                            };
                        }
                        PendingConfirm::ResetAnisette { then_sign_in } => {
                            let path = crate::defaults::get_data_path().join("state.plist");
                            let _ = std::fs::remove_file(path);
                            // Apple ties a session to the identity it was opened with.
                            if then_sign_in {
                                self.sign_in_again();
                            }
                            return Task::done(Message::ShowBanner(components::Banner::success(
                                t!("settings_reset_adi_done").to_string(),
                            )));
                        }
                        PendingConfirm::ForgetApp { udid, app_path } => {
                            self.account_store = Some(Self::init_account_store_sync());
                            if let Some(store) = &mut self.account_store
                                && let Some(mut refresh_device) =
                                    store.get_refresh_device(&udid).cloned()
                                {
                                    if let Some(app) = refresh_device.app(Path::new(&app_path)) {
                                        let app_path_buf = app.path.clone();
                                        std::thread::spawn(move || {
                                            if app_path_buf.exists() {
                                                if let Err(e) =
                                                    std::fs::remove_dir_all(&app_path_buf)
                                                {
                                                    log::error!(
                                                        "Failed to delete app at {:?}: {}",
                                                        app_path_buf,
                                                        e
                                                    );
                                                } else {
                                                    log::info!("Deleted app at {:?}", app_path_buf);
                                                }
                                            }
                                        });
                                    }

                                    let is_other = |a: &plume_store::RefreshApp| {
                                        a.path != Path::new(&app_path)
                                    };
                                    refresh_device.apps.retain(is_other);
                                    refresh_device.removed.retain(is_other);

                                    if refresh_device.is_empty() {
                                        let _ = store.remove_refresh_device_sync(&udid);
                                    } else {
                                        let _ =
                                            store.add_or_update_refresh_device_sync(refresh_device);
                                    }

                                    self.account_store = Some(Self::init_account_store_sync());
                                }
                            return Task::done(Message::UpdateTrayMenu);
                        }
                    }
                }
                Task::none()
            }
            Message::CancelPending => {
                self.pending_confirm = None;
                Task::none()
            }
            Message::ExportP12Finished(result) => {
                self.exporting_p12 = false;
                match result {
                    Ok(Some(path)) => {
                        return Task::done(Message::ShowBanner(components::Banner::success(
                            t!(
                                "settings_export_p12_done",
                                path = path.display().to_string()
                            )
                            .to_string(),
                        )));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        return Task::done(Message::ShowBanner(components::Banner::error(
                            t!("settings_export_p12_failed", error = e).to_string(),
                        )));
                    }
                }
                Task::none()
            }
            Message::StartInstallation => Task::none(),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let device_subscription = subscriptions::device_listener();

        let tray_subscription = subscriptions::tray_subscription();

        let hover_subscription = match self.current_screen {
            YmpactorScreen::Main(_) => subscriptions::file_hover_subscription(),
            _ => window::events().filter_map(|(_id, event)| match event {
                window::Event::FileDropped(file) => Some(Message::OpenFiles(vec![file])),
                _ => None,
            }),
        };

        let active_progress = match &self.current_screen {
            YmpactorScreen::Progress(progress) => Some(progress),
            _ => self.background_install.as_ref(),
        };
        let progress_subscription = if let Some(progress) = active_progress {
            subscriptions::installation_progress_listener(progress.progress_rx.clone())
                .map(|event| Message::ProgressScreen(progress::Message::Event(event)))
        } else {
            Subscription::none()
        };

        let tab_subscription = event::listen_with(|event, status, _window| match (event, status) {
            (
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(key::Named::Tab),
                    modifiers,
                    ..
                }),
                Status::Ignored,
            ) => Some(Message::TabPressed {
                shift: modifiers.shift(),
            }),
            (
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(key::Named::Escape),
                    ..
                }),
                _,
            ) => Some(Message::EscapePressed(status == Status::Captured)),
            _ => None,
        });

        // Cmd (macOS) / Ctrl (other platforms) shortcuts: 1-4 switch screens,
        // O opens an IPA, comma opens Settings. The guards (onboarding, running
        // install) live in `update`, not here.
        let shortcut_subscription = event::listen_with(|event, _status, _window| {
            let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
                return None;
            };
            if !modifiers.command() {
                return None;
            }
            match key.as_ref() {
                Key::Character("1") => Some(Message::NavigateToScreen(YmpactorScreenType::Main)),
                Key::Character("2") => Some(Message::NavigateToScreen(YmpactorScreenType::Apps)),
                Key::Character("3") => {
                    Some(Message::NavigateToScreen(YmpactorScreenType::Utilities))
                }
                Key::Character("4") => {
                    Some(Message::NavigateToScreen(YmpactorScreenType::Settings))
                }
                Key::Character("o") | Key::Character("O") => Some(Message::OpenFileShortcut),
                Key::Character(",") => {
                    Some(Message::NavigateToScreen(YmpactorScreenType::Settings))
                }
                _ => None,
            }
        });

        let frame_subscription = match &self.current_screen {
            YmpactorScreen::Progress(progress) if progress.is_moving() => {
                window::frames().map(|_| Message::ProgressScreen(progress::Message::Frame))
            }
            YmpactorScreen::Onboarding(onboarding) if onboarding.is_moving() => window::frames()
                .map(|now| Message::OnboardingScreen(onboarding::Message::Frame(now))),
            _ => Subscription::none(),
        };

        let tray_menu_refresh_subscription = subscriptions::tray_menu_refresh_subscription();
        let certificate_reset_subscription = subscriptions::certificate_reset_subscription();
        let relaunch_subscription = subscriptions::relaunch_subscription();

        let window_subscription = iced::event::listen_with(|event, _status, _id| match event {
            Event::Window(window::Event::CloseRequested) => Some(Message::HideWindow),
            Event::Window(window::Event::Focused) => Some(Message::WindowFocused),
            _ => None,
        });

        #[cfg(target_os = "macos")]
        let activation_subscription = if self.main_window.is_none() {
            subscriptions::macos_activation_subscription()
        } else {
            Subscription::none()
        };
        #[cfg(not(target_os = "macos"))]
        let activation_subscription = Subscription::none();

        Subscription::batch(vec![
            activation_subscription,
            device_subscription,
            tray_subscription,
            hover_subscription,
            progress_subscription,
            tray_menu_refresh_subscription,
            certificate_reset_subscription,
            relaunch_subscription,
            window_subscription,
            frame_subscription,
            subscriptions::refreshes_subscription(),
            tab_subscription,
            shortcut_subscription,
            iced::system::theme_changes().map(Message::SystemThemeChanged),
        ])
    }

    pub fn view(&self, window_id: window::Id) -> Element<'_, Message> {
        let base: Element<'_, Message> =
            if matches!(self.current_screen, YmpactorScreen::Onboarding(_)) {
                // Onboarding keeps its full-window layout without the sidebar; the
                // spacer keeps its content below the macOS traffic lights.
                let screen_content = self.view_current_screen();
                container(
                    column!(container(text("")).width(Fill).height(28.0), screen_content,)
                        .spacing(appearance::THEME_PADDING),
                )
                .padding(iced::Padding {
                    top: WINDOW_TOP_PADDING,
                    ..iced::Padding::new(appearance::THEME_PADDING)
                })
                .into()
            } else {
                let sidebar = self.view_sidebar();

                // What runs, then the last message, at the top of the content area and not
                // over the sidebar. The install pages have their own progress bar.
                let shows_install = matches!(
                    self.current_screen,
                    YmpactorScreen::Progress(_) | YmpactorScreen::Queue
                );
                let install = self.install_activity().filter(|_| !shows_install);
                let mut content = column![];
                for activity in install.into_iter().chain(self.refresh_activity()) {
                    content = content.push(components::activity_bar(activity));
                }
                if let Some(banner) = &self.banner {
                    content = content.push(components::banner_view(
                        banner,
                        (about_path(), Message::ShowSettings(settings::Tab::About)),
                        Message::DismissBanner,
                    ));
                }
                content = content.push(self.view_current_screen());

                let content = container(content).width(Fill).height(Fill);

                row![sidebar, content].width(Fill).height(Fill).into()
            };

        // The transparent titlebar keeps native dragging but loses
        // double-click-to-zoom, so a strip over the titlebar area restores it.
        // It takes every click, so it leaves the sides to buttons such as a banner's.
        #[cfg(target_os = "macos")]
        let base: Element<'_, Message> = stack![
            base,
            row![
                container(text("")).width(iced::Length::FillPortion(1)),
                mouse_area(
                    container(text(""))
                        .width(iced::Length::FillPortion(4))
                        .height(SIDEBAR_TOP_INSET),
                )
                .on_double_click(Message::ToggleMaximize(window_id)),
                container(text("")).width(iced::Length::FillPortion(1)),
            ],
        ]
        .width(Fill)
        .height(Fill)
        .into();
        #[cfg(not(target_os = "macos"))]
        let _ = window_id;

        // Overlay priority: certificate reset dialog on top, then pending_confirm, then login sheet.
        let mut overlays: Vec<Element<'_, Message>> = Vec::new();
        if let Some(form) = &self.login_sheet {
            overlays.push(components::modal(
                form.view(Some(t!("cancel").to_string()))
                    .map(Message::Login),
                form.max_width(components::MODAL_WIDTH),
            ));
        }
        if let Some(pending) = &self.pending_confirm {
            overlays.push(self.view_pending_confirm(pending));
        }
        if self.certificate_reset_queue.front().is_some() {
            overlays.push(self.view_certificate_reset_prompt());
        }

        if overlays.is_empty() {
            base
        } else {
            let mut all = vec![base];
            all.extend(overlays);
            stack(all).into()
        }
    }

    fn view_current_screen(&self) -> Element<'_, Message> {
        match &self.current_screen {
            YmpactorScreen::Main(screen) => {
                let device_name = self.selected_device.as_ref().map(|d| d.name.clone());
                let is_developer_mode_off = self
                    .selected_device
                    .as_ref()
                    .is_some_and(|d| self.developer_mode_off.contains(&d.udid));
                let account_email = self
                    .account_store
                    .as_ref()
                    .and_then(|s| s.selected_account())
                    .map(|a| a.email().clone());
                screen
                    .view(
                        device_name,
                        self.device_to_unlock(),
                        is_developer_mode_off,
                        account_email,
                    )
                    .map(Message::MainScreen)
            }
            YmpactorScreen::Utilities(screen) => screen
                .view(self.device_to_unlock())
                .map(Message::UtilitiesScreen),
            YmpactorScreen::Sources(screen) => screen.view().map(Message::SourcesScreen),
            YmpactorScreen::Queue => match &self.queue {
                Some(queue) => {
                    let mut devices = self.connected_devices();
                    devices.retain(|d| !self.is_locked(d));
                    let labels = plume_utils::device_labels(&devices.iter().collect::<Vec<_>>());
                    let udids = devices.into_iter().map(|d| d.udid);
                    queue
                        .view(
                            labels.into_iter().zip(udids).collect(),
                            self.device_to_unlock(),
                        )
                        .map(Message::QueueScreen)
                }
                None => column![].into(),
            },
            YmpactorScreen::Apps(screen) => {
                let connected_udids: Vec<String> = self
                    .devices
                    .iter()
                    .filter(|d| !self.is_locked(d))
                    .map(|d| d.udid.clone())
                    .collect();
                screen
                    .view(
                        self.account_store.as_ref(),
                        &connected_udids,
                        &self.refreshes,
                    )
                    .map(Message::AppsScreen)
            }
            YmpactorScreen::Settings(screen) => screen
                .view(
                    &self.account_store,
                    &self.selected_locale,
                    self.exporting_p12,
                    &self.updates,
                )
                .map(Message::SettingsScreen),
            YmpactorScreen::Installer(screen) => {
                let device = self.installer_device(screen);
                screen
                    .view(
                        device.is_some(),
                        device.map(|d| d.name.clone()),
                        self.device_to_unlock(),
                    )
                    .map(Message::InstallerScreen)
            }
            YmpactorScreen::Progress(screen) => screen.view().map(Message::ProgressScreen),
            YmpactorScreen::Onboarding(screen) => screen
                .view(self.selected_device.as_ref())
                .map(Message::OnboardingScreen),
        }
    }

    fn view_sidebar(&self) -> Element<'_, Message> {
        let nav_msg = |screen: YmpactorScreenType| Some(Message::NavigateToScreen(screen));

        let running_percent = match (&self.background_install, &self.queue) {
            (Some(p), _) if p.is_installing => Some(p.percent()),
            (_, Some(queue)) if queue.is_running() => Some(queue.percent()),
            _ => None,
        };
        let install_label = match &self.background_install {
            _ if running_percent.is_some() => {
                t!("nav_install_running", percent = running_percent.unwrap_or(0)).to_string()
            }
            Some(_) => t!("nav_install_finished").to_string(),
            None => t!("nav_install").to_string(),
        };

        // The install flow (installer and progress screens) counts as "Install".
        let install_selected = matches!(
            self.current_screen,
            YmpactorScreen::Main(_)
                | YmpactorScreen::Sources(_)
                | YmpactorScreen::Queue
                | YmpactorScreen::Installer(_)
                | YmpactorScreen::Progress(_)
        );
        let apps_selected = matches!(self.current_screen, YmpactorScreen::Apps(_));
        let devices_selected = matches!(self.current_screen, YmpactorScreen::Utilities(_));
        let settings_selected = matches!(self.current_screen, YmpactorScreen::Settings(_));

        let nav = column![
            components::nav_item(
                appearance::DOWNLOAD,
                install_label,
                install_selected,
                None,
                nav_msg(YmpactorScreenType::Main),
            ),
            components::nav_item(
                appearance::APPS,
                t!("nav_my_apps").to_string(),
                apps_selected,
                self.account_store.as_ref().and_then(|store| {
                    let count = apps::attention_count(store, chrono::Utc::now());
                    if count > 0 { Some(count) } else { None }
                }),
                nav_msg(YmpactorScreenType::Apps),
            ),
            components::nav_item(
                appearance::WRENCH,
                t!("nav_device_tools").to_string(),
                devices_selected,
                None,
                nav_msg(YmpactorScreenType::Utilities),
            ),
            components::nav_item(
                appearance::GEAR,
                t!("nav_settings").to_string(),
                settings_selected,
                matches!(
                    self.updates,
                    UpdateStatus::Available(_) | UpdateStatus::Ready(_)
                )
                .then_some(1),
                nav_msg(YmpactorScreenType::Settings),
            ),
        ]
        .spacing(appearance::SPACE_XS);

        let selected = self.selected_device.as_ref().map(|device| device.device_id);
        let devices = self.labeled_devices().into_iter().map(|(label, device)| select::Choice {
            // The badge already tells how it is connected.
            label: label.replace(&format!(" ({})", device.connection_name()), ""),
            badge: Some(device.connection_name().to_string()),
            is_selected: selected == Some(device.device_id),
            message: Message::ComboBoxSelected(label),
        });
        let placeholder = if let Some(name) = self.device_to_unlock() {
            t!("topbar_unlock_device", name = name)
        } else if let Some(away) = &self.away_device {
            t!("topbar_device_away", name = away.name)
        } else {
            t!("topbar_no_device")
        };
        let device_picker =
            select::Select::new(devices.collect(), placeholder.into_owned()).width(Fill);

        let account_email = self
            .account_store
            .as_ref()
            .and_then(|s| s.selected_account())
            .map(|a| a.email().clone());
        let account_row: Element<'_, Message> = match account_email {
            Some(email) => container(
                sensitive_text::sensitive_text(email, sensitive_text::Mask::Email)
                    .size(appearance::FONT_CAPTION)
                    // No wrapping: long emails are clipped at the sidebar edge.
                    .no_wrap()
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
            )
            .center_x(Fill)
            .clip(true)
            .into(),
            None => container(text("")).into(),
        };

        let content = column![
            row![
                scene::logo(26.0),
                text("Ympactor")
                    .font(appearance::bold_font())
                    .size(appearance::FONT_SUBHEAD),
            ]
            .spacing(appearance::SPACE_S)
            .padding(iced::Padding::ZERO.left(appearance::SPACE_S))
            .align_y(iced::Center),
            nav,
            // Spacer pushes the device picker and account row to the bottom.
            container(text("")).width(Fill).height(Fill),
            device_picker,
            account_row,
        ]
        .spacing(appearance::SPACE_M)
        .padding(iced::Padding {
            top: SIDEBAR_TOP_INSET,
            ..iced::Padding::new(appearance::SPACE_M)
        });

        container(content)
            .width(appearance::SIDEBAR_WIDTH)
            .height(Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(iced::Background::Color(appearance::surface_sidebar(theme))),
                ..Default::default()
            })
            .into()
    }

    fn view_certificate_reset_prompt(&self) -> Element<'_, Message> {
        let Some(request) = self.certificate_reset_queue.front() else {
            return container(text("")).into();
        };

        components::confirm_dialog(
            t!("certificate_reset_required").to_string(),
            request.message.clone(),
            t!("certificate_reset_continue").to_string(),
            Message::CancelCertificateReset,
            Message::ConfirmCertificateReset,
            true,
        )
    }

    fn view_pending_confirm(&self, pending: &PendingConfirm) -> Element<'_, Message> {
        match pending {
            PendingConfirm::RemoveAccount(email) => {
                let mut body = t!("confirm_remove_account_body", email = email.clone()).to_string();
                let is_last = self
                    .account_store
                    .as_ref()
                    .map(|s| s.accounts().len() <= 1)
                    .unwrap_or(false);
                if is_last {
                    body.push_str(t!("confirm_remove_last_account").as_ref());
                }
                components::confirm_dialog(
                    t!("confirm_remove_account_title").to_string(),
                    body,
                    t!("confirm_remove").to_string(),
                    Message::CancelPending,
                    Message::ConfirmPending,
                    true,
                )
            }
            PendingConfirm::DiscardEdits(_) => {
                let app = match &self.current_screen {
                    YmpactorScreen::Installer(installer) => installer.app_name(),
                    _ => String::new(),
                };
                components::confirm_dialog(
                    t!("confirm_discard_title").to_string(),
                    t!("confirm_discard_body", app = app).to_string(),
                    t!("confirm_discard").to_string(),
                    Message::CancelPending,
                    Message::ConfirmPending,
                    true,
                )
            }
            PendingConfirm::RemoveSource(url) => components::confirm_dialog(
                t!("confirm_remove_source_title").to_string(),
                t!("confirm_remove_source_body", url = url).to_string(),
                t!("confirm_remove").to_string(),
                Message::CancelPending,
                Message::ConfirmPending,
                true,
            ),
            PendingConfirm::RemoveCertificate => components::confirm_dialog(
                t!("confirm_remove_certificate_title").to_string(),
                t!("confirm_remove_certificate_body").to_string(),
                t!("confirm_remove").to_string(),
                Message::CancelPending,
                Message::ConfirmPending,
                true,
            ),
            PendingConfirm::RemoveAsset { removal, .. } => {
                use crate::signing_assets::Removal;
                let (title, body, action) = match removal {
                    Removal::AppId { identifier, .. } => (
                        t!("confirm_delete_app_id_title"),
                        t!("confirm_delete_app_id_body", id = identifier.clone()),
                        t!("assets_delete"),
                    ),
                    Removal::Certificate { name, .. } => (
                        t!("confirm_revoke_title"),
                        t!("confirm_revoke_body", name = name.clone()),
                        t!("assets_revoke"),
                    ),
                };
                components::confirm_dialog(
                    title.to_string(),
                    body.to_string(),
                    action.to_string(),
                    Message::CancelPending,
                    Message::ConfirmPending,
                    true,
                )
            }
            PendingConfirm::UninstallApp { device, app } => components::confirm_dialog(
                t!("confirm_uninstall_title").to_string(),
                t!(
                    "confirm_uninstall_body",
                    name = app.name.clone(),
                    device = device.name.clone()
                )
                .to_string(),
                t!("device_apps_uninstall").to_string(),
                Message::CancelPending,
                Message::ConfirmPending,
                true,
            ),
            PendingConfirm::SwitchVersion(other) => components::confirm_dialog(
                t!("confirm_other_version_title").to_string(),
                t!(
                    "confirm_other_version_body",
                    new = other.version,
                    current = env!("CARGO_PKG_VERSION")
                )
                .to_string(),
                t!("confirm_other_version", new = other.version).to_string(),
                Message::CancelPending,
                Message::ConfirmPending,
                false,
            ),
            PendingConfirm::ResetAnisette { .. } => components::confirm_dialog(
                t!("confirm_reset_anisette_title").to_string(),
                t!("confirm_reset_anisette_body").to_string(),
                t!("confirm_reset").to_string(),
                Message::CancelPending,
                Message::ConfirmPending,
                true,
            ),
            PendingConfirm::ForgetApp { .. } => components::confirm_dialog(
                t!("confirm_forget_app_title").to_string(),
                t!("confirm_forget_app_body").to_string(),
                t!("apps_stop_refreshing").to_string(),
                Message::CancelPending,
                Message::ConfirmPending,
                true,
            ),
        }
    }

    fn navigate_to_screen(&mut self, screen_type: YmpactorScreenType) {
        self.finish_queue_edit();
        if let YmpactorScreen::Main(screen) = &mut self.current_screen {
            screen.loaded.drain(..).for_each(|p| p.remove_package_stage());
        }
        let leaving_flow = matches!(
            screen_type,
            YmpactorScreenType::Apps | YmpactorScreenType::Utilities | YmpactorScreenType::Settings
        );
        if leaving_flow
            && matches!(&self.current_screen, YmpactorScreen::Progress(p) if p.is_installing)
        {
            let placeholder =
                YmpactorScreen::Apps(apps::AppsScreen::new(self.account_store.as_ref()));
            if let YmpactorScreen::Progress(p) =
                std::mem::replace(&mut self.current_screen, placeholder)
            {
                self.background_install = Some(p);
            }
        }

        if screen_type == YmpactorScreenType::Main {
            // Already looking at the running install: nothing to do.
            if matches!(&self.current_screen, YmpactorScreen::Progress(p) if p.is_installing) {
                return;
            }
            if let Some(p) = self.background_install.take() {
                self.current_screen = YmpactorScreen::Progress(p);
                return;
            }
        }

        // Leaving the install flow through the sidebar nav abandons the staged package,
        // unless an install still uses it (or its Retry may).
        if self.background_install.is_none()
            && matches!(
                screen_type,
                YmpactorScreenType::Main
                    | YmpactorScreenType::Apps
                    | YmpactorScreenType::Utilities
                    | YmpactorScreenType::Settings
            )
        {
            if let YmpactorScreen::Installer(installer) = &self.current_screen {
                Self::cleanup_package_stage(installer);
            }
            if let Some(installer) = self.installer_screen.take() {
                Self::cleanup_package_stage(&installer);
            }
        }

        match screen_type {
            YmpactorScreenType::Main if self.queue.is_some() => {
                self.current_screen = YmpactorScreen::Queue;
            }
            YmpactorScreenType::Main => {
                self.current_screen = YmpactorScreen::Main(general::GeneralScreen::new());
            }
            YmpactorScreenType::Apps => {
                // Reload from disk: the daemon may have updated accounts.json.
                self.account_store = Some(Self::init_account_store_sync());
                self.current_screen =
                    YmpactorScreen::Apps(apps::AppsScreen::new(self.account_store.as_ref()));
            }
            YmpactorScreenType::Utilities => {
                self.current_screen = YmpactorScreen::Utilities(utilties::UtilitiesScreen::new(
                    self.selected_device.clone(),
                ));
            }
            YmpactorScreenType::Settings => {
                self.current_screen = YmpactorScreen::Settings(settings::SettingsScreen::new());
            }
            YmpactorScreenType::Progress => {
                // Progress screen is normally created by start_installation_task with a
                // proper context. This path is only reachable via the unused NextScreen
                // message, so use a placeholder context.
                self.current_screen = YmpactorScreen::Progress(progress::ProgressScreen::new(
                    progress::ProgressContext {
                        app_name: String::new(),
                        device_name: None,
                        is_developer_mode_off: false,
                        icon: None,
                        export: false,
                        apple_id_signing: false,
                        re_signs: false,
                        auto_refresh: false,
                    },
                ));
            }
            _ => {}
        }
    }

    /// The device an install goes to: the one with the app when updating it.
    fn installer_device(&self, installer: &package::PackageScreen) -> Option<&Device> {
        match &installer.update_target {
            Some(target) => self.ready_connection(&target.udid),
            None => self.selected_device.as_ref(),
        }
    }

    fn installer_account<'a>(
        store: &'a Option<AccountStore>,
        installer: &package::PackageScreen,
    ) -> Option<&'a plume_store::GsaAccount> {
        let store = store.as_ref()?;
        match &installer.update_target {
            Some(target) => store.get_account(&target.account),
            None => store.selected_account(),
        }
    }

    /// Shows a package's options, starting from those it was last installed with.
    fn open_installer(&mut self, package: plume_utils::Package) {
        self.current_screen = YmpactorScreen::Installer(Self::package_screen(package));
    }

    fn package_screen(package: plume_utils::Package) -> package::PackageScreen {
        let mut options = SignerOptions::default();
        package.load_into_signer_options(&mut options);
        let preset = package
            .get_bundle_identifier()
            .and_then(|id| Self::init_account_store_sync().preset(&id).cloned());
        let mut installer = package::PackageScreen::new(Some(package), options);
        if let Some(preset) = preset {
            installer.restore_options(&preset);
        }
        installer
    }

    fn install_running(&self) -> bool {
        matches!(&self.current_screen, YmpactorScreen::Progress(p) if p.is_installing)
            || self
                .background_install
                .as_ref()
                .is_some_and(|p| p.is_installing)
            || self.queue.as_ref().is_some_and(|q| q.is_running())
    }

    /// One entry per device, however it is connected.
    fn connected_devices(&self) -> Vec<Device> {
        let mut udids: Vec<&str> = Vec::new();
        for device in self.devices.iter().filter(|d| !d.is_mac) {
            if !udids.contains(&device.udid.as_str()) {
                udids.push(&device.udid);
            }
        }
        udids
            .into_iter()
            .filter_map(|udid| self.best_connection(udid).cloned())
            .collect()
    }

    fn open_queue(
        &mut self,
        packages: Vec<plume_utils::Package>,
        errors: Vec<String>,
    ) -> Task<Message> {
        self.current_screen = YmpactorScreen::Queue;
        let items = packages.into_iter().map(Self::package_screen).collect();
        self.add_to_queue(items, errors)
    }

    fn add_to_queue(
        &mut self,
        items: Vec<package::PackageScreen>,
        errors: Vec<String>,
    ) -> Task<Message> {
        let devices = self.connected_devices();
        let account = self
            .account_store
            .as_ref()
            .and_then(|s| s.selected_account());
        let device = self.selected_device.as_ref();
        self.queue
            .get_or_insert_with(|| queue::QueueScreen::new(Vec::new(), Vec::new(), device))
            .add_items(items, errors, &devices, account)
            .map(Message::QueueScreen)
    }

    /// Makes room for a new install; a finished queue would otherwise stay on screen.
    fn discard_finished_queue(&mut self) {
        let finished = self
            .queue
            .take_if(|queue| queue.has_started() && !queue.is_running());
        for item in finished.into_iter().flat_map(|q| q.into_items()) {
            Self::cleanup_package_stage(&item);
        }
    }

    /// Returns the app whose options are on screen to the queue it came from.
    fn finish_queue_edit(&mut self) {
        let is_editing = matches!(&self.current_screen, YmpactorScreen::Installer(i) if i.in_queue);
        if !is_editing {
            return;
        }
        let screen = std::mem::replace(&mut self.current_screen, YmpactorScreen::Queue);
        if let (YmpactorScreen::Installer(mut item), Some(queue)) = (screen, &mut self.queue) {
            item.in_queue = false;
            queue.put_back(item);
        }
    }

    fn start_queue(&mut self) -> Task<Message> {
        if self.install_running() {
            return Task::done(Message::ShowBanner(components::Banner::info(
                t!("install_busy").to_string(),
            )));
        }
        let devices = self.connected_devices();
        let account = self
            .account_store
            .as_ref()
            .and_then(|s| s.selected_account().cloned());
        let Some(queue) = &mut self.queue else {
            return Task::none();
        };
        let needs_account = queue
            .items()
            .iter()
            .any(|item| item.options.mode == plume_utils::SignerMode::Pem);
        if needs_account && account.as_ref().is_none_or(|a| a.is_session_replaced()) {
            self.pending_installation = true;
            self.login_sheet = Some(login::LoginForm::for_account(account.as_ref()));
            return Task::none();
        }

        let mut store = Self::init_account_store_sync();
        for item in queue.items() {
            Self::save_preset(&mut store, item);
        }
        self.account_store = Some(store);
        queue
            .start(&devices, account.as_ref())
            .map(Message::QueueScreen)
    }

    fn save_preset(store: &mut AccountStore, installer: &package::PackageScreen) {
        let package = installer.selected_package.as_ref();
        if let Some(bundle_id) = package.and_then(|p| p.get_bundle_identifier())
            && let Err(e) = store.set_preset_sync(&bundle_id, installer.options_to_save())
        {
            log::error!("Failed to remember the options of {bundle_id}: {e}");
        }
    }

    fn cleanup_package_stage(installer: &package::PackageScreen) {
        if !plume_utils::delete_after_finished() {
            return;
        }
        if let Some(package) = installer.selected_package.clone() {
            package.remove_package_stage();
        }
    }

    fn start_installation_task(&mut self) -> Task<Message> {
        if let YmpactorScreen::Installer(installer) = &self.current_screen {
            let Some(package) = installer.selected_package.clone() else {
                return Task::none();
            };

            let device = self.installer_device(installer).cloned();
            let options = installer.options.clone();
            let account = Self::installer_account(&self.account_store, installer).cloned();

            // An update belongs to one installed app; it says nothing about new installs.
            if installer.update_target.is_none() {
                let mut store = Self::init_account_store_sync();
                Self::save_preset(&mut store, installer);
                self.account_store = Some(store);
            }

            use plume_utils::{SignerInstallMode, SignerMode};
            let ctx = progress::ProgressContext {
                app_name: package.get_name().unwrap_or_else(|| "App".to_string()),
                device_name: device.as_ref().map(|d| d.name.clone()),
                is_developer_mode_off: device
                    .as_ref()
                    .is_some_and(|d| self.developer_mode_off.contains(&d.udid)),
                icon: installer.icon_handle().cloned(),
                export: matches!(options.install_mode, SignerInstallMode::Export),
                apple_id_signing: matches!(options.mode, SignerMode::Pem),
                re_signs: !matches!(options.mode, SignerMode::None),
                auto_refresh: options.refresh,
            };

            let (tx, rx) = std::sync::mpsc::channel();
            let progress_rx = std::sync::Arc::new(std::sync::Mutex::new(rx));

            let mut progress_screen = progress::ProgressScreen::new(ctx);
            let (abort, abort_registration) = futures::future::AbortHandle::new_pair();
            progress_screen.start_installation(progress_rx.clone(), abort);

            let previous = std::mem::replace(
                &mut self.current_screen,
                YmpactorScreen::Progress(progress_screen),
            );
            if let YmpactorScreen::Installer(installer) = previous
                && let Some(stale) = self.installer_screen.replace(installer) {
                    Self::cleanup_package_stage(&stale);
                }

            std::thread::spawn(move || {
                use subscriptions::{InstallEvent, InstallOutcome};
                let rt = tokio::runtime::Runtime::new().unwrap();
                let install = subscriptions::run_installation(
                    &package,
                    device.as_ref(),
                    &options,
                    account.as_ref(),
                    &tx,
                );
                let install = futures::future::Abortable::new(install, abort_registration);
                let result = rt.block_on(install);
                // Waits for its files to be left alone: another install may use them next.
                drop(rt);
                let _ = tx.send(match result {
                    Ok(Ok(outcome)) => InstallEvent::Done(outcome),
                    Ok(Err(e)) => InstallEvent::Failed(e),
                    Err(futures::future::Aborted) => InstallEvent::Done(InstallOutcome::Cancelled),
                });
            });

            Task::none()
        } else {
            Task::none()
        }
    }
}

/// How a message names the section of the settings that has the updates.
fn about_path() -> String {
    format!("{} › {}", t!("nav_settings"), t!("settings_section_about"))
}

/// Whether a device that connects while none is selected gets selected: not when the user's
/// choice is only away, or the next app could go to someone else's phone.
fn becomes_selected(device: &Device, away: Option<&Device>) -> bool {
    device.device_id != u32::MAX
        && !device.is_mac
        && away.is_none_or(|away| away.udid == device.udid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queue_that_needs_an_account_goes_on_after_the_sign_in() {
        let mut app = render::app();
        app.account_store = None;
        let item = package::PackageScreen::new(None, SignerOptions::default());
        app.queue = Some(queue::QueueScreen::new(vec![item], Vec::new(), None));
        app.current_screen = YmpactorScreen::Queue;

        let _ = app.start_queue();
        assert!(app.login_sheet.is_some() && app.pending_installation);
        assert!(matches!(
            app.pending_start(),
            Message::QueueScreen(queue::Message::Start)
        ));
    }

    #[test]
    fn a_queue_whose_session_was_replaced_asks_to_sign_in_before_it_starts() {
        let mut app = render::app();
        let account = serde_json::json!({"email": "sam@example.com", "first_name": "", "adsid": "",
            "xcode_gs_token": "", "is_session_replaced": true});
        let store = serde_json::json!({"selected_account": "sam@example.com",
            "accounts": {"sam@example.com": account}});
        app.account_store = Some(serde_json::from_value(store).unwrap());
        let item = package::PackageScreen::new(None, SignerOptions::default());
        app.queue = Some(queue::QueueScreen::new(vec![item], Vec::new(), None));
        app.current_screen = YmpactorScreen::Queue;

        let _ = app.start_queue();
        assert!(app.login_sheet.is_some() && app.pending_installation);
    }

    #[test]
    fn leaving_changed_options_asks_first() {
        let mut app = render::app();
        let options = package::PackageScreen::new(None, SignerOptions::default());
        app.current_screen = YmpactorScreen::Installer(options);
        let _ = app.update(Message::InstallerScreen(package::Message::ToggleGameMode(true)));

        let _ = app.update(Message::NavigateToScreen(YmpactorScreenType::Main));
        assert!(matches!(app.current_screen, YmpactorScreen::Installer(_)));
        assert!(matches!(
            app.pending_confirm,
            Some(PendingConfirm::DiscardEdits(_))
        ));

        let _ = app.update(Message::ConfirmPending);
        let _ = app.update(Message::NavigateToScreen(YmpactorScreenType::Main));
        assert!(matches!(app.current_screen, YmpactorScreen::Main(_)));
    }

    #[test]
    fn files_open_over_the_result_of_an_install() {
        let mut app = render::app();
        render::progress(&mut app, Vec::new());
        app.navigate_to_screen(YmpactorScreenType::Apps);
        app.background_install.as_mut().unwrap().is_installing = false;
        let _ = app.update(Message::OpenFiles(vec!["/tmp/none.ipa".into()]));
        assert!(matches!(app.current_screen, YmpactorScreen::Main(_)));
    }

    #[test]
    fn removing_the_own_certificate_asks_first() {
        let mut app = render::app();
        app.current_screen = YmpactorScreen::Settings(settings::SettingsScreen::new());
        let _ = app.update(Message::SettingsScreen(settings::Message::RemoveCertificate));
        assert!(matches!(
            app.pending_confirm,
            Some(PendingConfirm::RemoveCertificate)
        ));
    }

    #[test]
    fn the_open_tab_survives_another_device() {
        let mut app = render::app();
        let mut tools = utilties::UtilitiesScreen::new(app.selected_device.clone());
        tools.tab = utilties::Tab::Developer;
        app.current_screen = YmpactorScreen::Utilities(tools);
        let _ = app.update(Message::DeviceDisconnected(1));
        assert!(matches!(
            &app.current_screen,
            YmpactorScreen::Utilities(tools) if tools.tab == utilties::Tab::Developer
        ));
    }

    #[test]
    fn a_link_to_the_settings_opens_its_tab() {
        let mut app = render::app();
        let _ = app.update(Message::ShowSettings(settings::Tab::About));
        assert!(matches!(
            &app.current_screen,
            YmpactorScreen::Settings(screen) if screen.tab == settings::Tab::About
        ));
    }

    #[test]
    fn only_the_device_that_left_takes_its_place_back() {
        let device = |udid: &str, device_id| Device {
            name: udid.to_string(),
            udid: udid.to_string(),
            device_id,
            usbmuxd_device: None,
            wifi_address: None,
            remote_address: None,
            is_mac: false,
        };
        let mine = device("mine", 1);
        assert!(becomes_selected(&mine, None));
        assert!(becomes_selected(&device("mine", 7), Some(&mine)));
        assert!(!becomes_selected(&device("other", 2), Some(&mine)));
    }
    #[test]
    fn the_update_banners_link_to_the_settings_in_every_language() {
        for locale in rust_i18n::available_locales!() {
            let path = format!(
                "{} › {}",
                t!("nav_settings", locale = locale),
                t!("settings_section_about", locale = locale)
            );
            assert!(t!("update_banner", locale = locale).contains(&path), "{locale}");
            assert!(t!("update_ready_banner", locale = locale).contains(&path), "{locale}");
        }
    }
}
