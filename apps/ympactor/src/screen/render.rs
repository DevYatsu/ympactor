//! Saves a picture of every screen, with made-up data, to look at a change without a device:
//! `SHOTS=<folder> cargo test -p ympactor render -- --ignored`, with `THEME=light`,
//! `LOCALE=<code>` and `SIZE=780x540` for the other cases.
use super::*;
use crate::signing_assets::{AppIdInfo, CertificateInfo, SigningAssets};
use crate::subscriptions::{InstallEvent, InstallOutcome, InstallStep};
use chrono::{Duration, Utc};
use idevice::usbmuxd::{Connection, UsbmuxdDevice};
use plume_utils::{InstalledApp, Package};
use serde_json::json;

fn device(name: &str, id: u32) -> Device {
    Device {
        name: name.into(),
        udid: format!("0000814{id}-001A2B3C4D5E6F70"),
        device_id: id,
        usbmuxd_device: Some(UsbmuxdDevice {
            connection_type: match id {
                1 => Connection::Usb,
                _ => Connection::Network([192, 168, 1, 2].into()),
            },
            udid: format!("0000814{id}-001A2B3C4D5E6F70"),
            device_id: id,
        }),
        wifi_address: None,
        remote_address: None,
        is_mac: false,
    }
}

fn package(name: &str, id: &str) -> Package {
    let path = std::env::temp_dir().join(format!("ympactor_{}.ipa", uuid::Uuid::new_v4()));
    let mut a = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    a.start_file(
        "Payload/A.app/Info.plist",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    let info = plist::Dictionary::from_iter([
        ("CFBundleIdentifier", id),
        ("CFBundleName", name),
        ("CFBundleDisplayName", name),
        ("CFBundleShortVersionString", "19.45.4"),
        ("CFBundleVersion", "1"),
    ]);
    let mut b = Vec::new();
    plist::to_writer_xml(&mut b, &info).unwrap();
    std::io::Write::write_all(&mut a, &b).unwrap();
    a.finish().unwrap();
    Package::new(path).unwrap()
}

pub(super) fn app() -> Ympactor {
    let now = Utc::now();
    let a = |n: &str, id: &str, exp: Duration, fail: u32, enabled: bool, err: Option<&str>| {
        json!({
        "path": format!("/tmp/none/{n}.app"), "name": n, "bundle_id": id,
        "scheduled_refresh": now + exp - Duration::days(3), "expires_at": now + exp,
        "last_error": err, "failure_count": fail, "enabled": enabled })
    };
    let acc = |e: &str| json!({"email": e, "first_name": "Sam", "adsid": "x", "xcode_gs_token": "", "team_id": "ABCDE12345"});
    let store = json!({
        "selected_account": "sam@example.com",
        "accounts": {"sam@example.com": acc("sam@example.com"), "work@example.com": acc("work@example.com")},
        "refreshes": {
          "00008141-001A2B3C4D5E6F70": {"udid": "00008141-001A2B3C4D5E6F70", "name": "Sam's iPhone", "account": "sam@example.com", "is_mac": false,
            "apps": [
              a("YouTube", "com.google.ios.youtube.ABCDE12345", Duration::hours(150), 0, true, None),
              a("Delta", "com.rileytestut.Delta.ABCDE12345", Duration::hours(30), 0, true, None),
              a("Feather", "thewonderofyou.Feather.ABCDE12345", Duration::hours(80), 2, true, Some("Session expired, please sign in again")),
              a("Apollo", "com.christianselig.Apollo.ABCDE12345", Duration::hours(-20), 0, true, None),
              a("UTM", "com.utmapp.UTM.ABCDE12345", Duration::hours(100), 0, false, None)]},
          "00008142-001A2B3C4D5E6F70": {"udid": "00008142-001A2B3C4D5E6F70", "name": "Living room iPad", "account": "sam@example.com", "is_mac": false,
            "apps": [a("Delta", "com.rileytestut.Delta.ABCDE12345", Duration::hours(120), 0, true, None)]}},
        "refresh_history": [{"app": "YouTube", "device": "Sam's iPhone", "at": now - Duration::hours(18), "error": null}]
    });
    let phone = device("Sam's iPhone", 1);
    Ympactor {
        current_screen: YmpactorScreen::Main(general::GeneralScreen::new()),
        installer_screen: None,
        background_install: None,
        queue: None,
        refreshes: vec![],
        devices: vec![phone.clone()],
        selected_device: Some(phone),
        away_device: None,
        locked_devices: HashMap::new(),
        developer_mode_off: HashSet::new(),
        tray: None,
        main_window: None,
        account_store: Some(serde_json::from_value(store).unwrap()),
        login_sheet: None,
        banner: None,
        banner_generation: 0,
        pending_installation: false,
        certificate_reset_queue: VecDeque::new(),
        selected_locale: None,
        pending_confirm: None,
        exporting_p12: false,
        theme: appearance::PlumeTheme::PlumeDark,
        updates: UpdateStatus::UpToDate,
        last_update_check: std::time::Instant::now(),
    }
}

fn shot(app: &Ympactor, name: &str) {
    shot_open(app, name, None);
}

/// With the list open that shows this text.
fn shot_open(app: &Ympactor, name: &str, list: Option<&str>) {
    let folder = std::env::var("SHOTS").expect("SHOTS is the folder for the pictures");
    let size = std::env::var("SIZE").unwrap_or("1120x780".to_string());
    let (width, height) = size.split_once('x').unwrap();
    let size = iced::Size::new(width.parse().unwrap(), height.parse().unwrap());
    let view = app.view(window::Id::unique());
    let mut ui = iced_test::Simulator::with_size(defaults::default_settings(), size, view);
    if let Some(list) = list {
        ui.click(list).unwrap();
    }
    let path = Path::new(&folder).join(name);
    // It would only compare with a picture that is there already.
    let _ = std::fs::remove_file(path.with_file_name(format!("{name}-wgpu.png")));
    ui.snapshot(&app.theme())
        .unwrap()
        .matches_image(path)
        .unwrap();
}

#[test]
fn a_click_on_the_badge_opens_the_list_of_devices() {
    let mut app = app();
    let mut on_wifi = device("Sam's iPhone", 2);
    on_wifi.udid = app.devices[0].udid.clone();
    app.devices.push(on_wifi);
    let view = app.view(window::Id::unique());
    let mut ui = iced_test::simulator(view);
    ui.click("USB").unwrap();
    // The list opens with one row for each connection.
    ui.click("Wi-Fi").unwrap();
    assert!(ui.into_messages().any(|m| matches!(&m, Message::ComboBoxSelected(label) if label == "Sam's iPhone (Wi-Fi)")));
}

#[test]
fn a_click_outside_or_escape_only_closes_a_list() {
    use iced::keyboard::key::Named;

    let mut app = app();
    app.devices.push(device("Living room iPad", 2));
    let mut ui = iced_test::simulator(app.view(window::Id::unique()));
    ui.click("USB").unwrap();
    // The page under the list must not react.
    ui.click(&*t!("nav_settings")).unwrap();
    assert!(ui.find("Living room iPad").is_err());

    ui.click("USB").unwrap();
    assert!(ui.find("Living room iPad").is_ok());
    assert_eq!(ui.tap_key(Named::Escape), Status::Captured);
    assert!(ui.find("Living room iPad").is_err());
    assert_eq!(ui.tap_key(Named::Escape), Status::Ignored);
    assert_eq!(ui.into_messages().count(), 0);
}

pub(super) fn progress(app: &mut Ympactor, events: Vec<InstallEvent>) {
    let mut screen = progress::ProgressScreen::new(progress::ProgressContext {
        app_name: "YouTube".to_string(),
        device_name: Some("Sam's iPhone".to_string()),
        is_developer_mode_off: false,
        icon: None,
        export: false,
        apple_id_signing: true,
        re_signs: true,
        auto_refresh: true,
    });
    let (_, rx) = std::sync::mpsc::channel();
    let (abort, _) = futures::future::AbortHandle::new_pair();
    screen.start_installation(std::sync::Arc::new(std::sync::Mutex::new(rx)), abort);
    for event in events {
        let _ = screen.update(progress::Message::Event(event));
    }
    for _ in 0..200 {
        let _ = screen.update(progress::Message::Frame);
    }
    app.current_screen = YmpactorScreen::Progress(screen);
}

fn login_form(is_two_factor: bool, error: Option<&str>) -> login::LoginForm {
    let mut form = login::LoginForm::new();
    let _ = form.update(login::Message::EmailChanged("sam@example.com".to_string()));
    let _ = form.update(login::Message::PasswordChanged("password".to_string()));
    if is_two_factor {
        let _ = form.update(login::Message::RequestTwoFactor {
            sms: false,
            phones: vec![(1, "42".to_string())],
            code_rejected: false,
        });
    }
    if let Some(error) = error {
        let _ = form.update(login::Message::LoginFailed(error.to_string()));
    }
    form
}

fn assets() -> SigningAssets {
    let expires_at = Utc::now() + Duration::days(5);
    let app_id = |name: &str, identifier: &str| AppIdInfo {
        id: identifier.to_string(),
        name: name.to_string(),
        identifier: identifier.to_string(),
        expires_at: Some(expires_at),
    };
    SigningAssets {
        email: "sam@example.com".to_string(),
        team_id: "ABCDE12345".to_string(),
        team_name: "Sam (Personal Team)".to_string(),
        is_free: true,
        app_ids: vec![
            app_id("YouTube", "com.google.ios.youtube.ABCDE12345"),
            app_id("YouTube widget", "com.google.ios.youtube.ABCDE12345.widget"),
            app_id("Delta", "com.rileytestut.Delta.ABCDE12345"),
        ],
        quota: Some((7, 10)),
        certificates: vec![CertificateInfo {
            serial_number: "1".to_string(),
            name: "Apple Development: sam@example.com".to_string(),
            machine_name: Some("Ympactor".to_string()),
            expires_at,
        }],
    }
}

#[test]
#[ignore = "saves pictures to look at"]
fn screens() {
    rust_i18n::set_locale(&std::env::var("LOCALE").unwrap_or("en".to_string()));
    let mut app = app();
    if std::env::var("THEME").as_deref() == Ok("light") {
        app.theme = appearance::PlumeTheme::PlumeLight;
    }

    shot(&app, "home");
    let phone = app.selected_device.take();
    shot(&app, "home-no-device");
    app.devices = vec![device("Living room iPad", 2)];
    app.selected_device = app.devices.first().cloned();
    shot(&app, "home-wifi");
    let mut on_wifi = device("Sam's iPhone", 2);
    on_wifi.udid = phone.as_ref().unwrap().udid.clone();
    app.devices = Vec::from_iter(phone.clone().into_iter().chain([on_wifi, device("Living room iPad", 3)]));
    app.selected_device = phone.clone();
    shot_open(&app, "home-devices", Some("USB"));
    app.devices = Vec::from_iter(phone.clone());
    app.selected_device = phone.clone();

    app.current_screen = YmpactorScreen::Apps(apps::AppsScreen::new(None));
    for app_path in ["/tmp/none/Feather.app", "/tmp/none/Delta.app"] {
        let key = format!("00008141-001A2B3C4D5E6F70|{app_path}");
        if app_path.contains("Feather") {
            shot(&app, "apps");
            let _ = app.update(Message::AppsScreen(apps::Message::ToggleError(key.clone())));
        }
        let _ = app.update(Message::AppsScreen(apps::Message::ToggleMore(key)));
    }
    shot(&app, "apps-open");
    app.current_screen = YmpactorScreen::Apps(apps::AppsScreen::new(None));
    app.pending_confirm = Some(PendingConfirm::ForgetApp {
        udid: "00008141-001A2B3C4D5E6F70".to_string(),
        app_path: "/tmp/none/Delta.app".to_string(),
    });
    shot(&app, "confirm");
    app.pending_confirm = None;
    app.banner = Some(components::Banner::success("YouTube finished installing."));
    app.current_screen = YmpactorScreen::Apps(apps::AppsScreen::default());
    shot(&app, "banner");
    app.banner = None;

    let (mut sources, _) = sources::SourcesScreen::new(&["https://apps.example.com".to_string()]);
    let source_app = |name: &str| crate::sources::SourceApp {
        name: name.to_string(),
        developer: Some("Example".to_string()),
        version: Some("1.2".to_string()),
        size: Some(48_000_000),
        download: crate::sources::Download {
            url: "https://apps.example.com/a.ipa".to_string(),
            sha256: None,
        },
    };
    let source = crate::sources::Source {
        name: "Example apps".to_string(),
        apps: vec![
            source_app("Delta"),
            source_app("Feather"),
            source_app("UTM"),
        ],
    };
    let _ = sources.update(sources::Message::SourceLoaded(
        "https://apps.example.com".to_string(),
        Ok(source),
    ));
    app.current_screen = YmpactorScreen::Sources(sources);
    shot(&app, "sources");

    let youtube = || Ympactor::package_screen(package("YouTube", "com.google.ios.youtube"));
    app.current_screen = YmpactorScreen::Installer(youtube());
    shot(&app, "options");
    use package::{Message as Options, Section};
    let sections = [Section::App, Section::Features, Section::Signing, Section::Tweaks];
    shot_open(&app, "options-list", Some(&t!("options_install_mode_install")));
    let changes = sections.map(Options::ToggleSection);
    let changes = [Options::ToggleGameMode(true), Options::ToggleFileSharing(true)]
        .into_iter()
        .chain(changes);
    for (index, change) in changes.enumerate() {
        if index == 2 {
            shot(&app, "options-changed");
        }
        let _ = app.update(Message::InstallerScreen(change));
    }
    shot(&app, "options-open");
    let _ = app.update(Message::PreviousScreen);
    shot(&app, "options-discard");
    app.pending_confirm = None;
    let devices = vec![device("Sam's iPhone", 1), device("Living room iPad", 2)];
    app.devices = devices;
    app.queue = Some(queue::QueueScreen::new(
        vec![
            youtube(),
            Ympactor::package_screen(package("Delta", "com.rileytestut.Delta")),
        ],
        Vec::new(),
        phone.as_ref(),
    ));
    app.current_screen = YmpactorScreen::Queue;
    shot(&app, "queue");
    let toggle = queue::Message::ToggleDevice(app.devices[0].udid.clone(), false);
    let _ = app.update(Message::QueueScreen(toggle));
    shot(&app, "queue-no-device");
    app.queue = None;

    let steps = || {
        vec![
            InstallEvent::Step(InstallStep::Prepare, 5, None),
            InstallEvent::Step(InstallStep::VerifyAccount, 10, None),
            InstallEvent::Step(InstallStep::RegisterDevice, 15, None),
            InstallEvent::Step(InstallStep::Extract, 30, None),
            InstallEvent::Step(InstallStep::Sign, 45, None),
            InstallEvent::Step(InstallStep::Send, 62, Some(18_400_000)),
        ]
    };
    progress(&mut app, steps());
    shot(&app, "progress");
    let mut events = steps();
    events.push(InstallEvent::Failed(
        "Device disconnected: Broken pipe (os error 32)".to_string(),
    ));
    progress(&mut app, events);
    shot(&app, "failure");
    let _ = app.update(Message::ProgressScreen(progress::Message::ToggleDetails));
    shot(&app, "failure-details");
    let mut events = steps();
    events.push(InstallEvent::Done(InstallOutcome::Installed));
    progress(&mut app, events);
    shot(&app, "success");

    let mut tools = utilties::UtilitiesScreen::new(phone);
    let installed = |name: &str, size, debuggable| InstalledApp {
        bundle_id: format!("com.example.{}", name.to_lowercase()),
        name: name.to_string(),
        version: Some("1.0".to_string()),
        size: Some(size),
        debuggable,
    };
    let _ = tools.update(utilties::Message::AllAppsLoaded(
        "00008141-001A2B3C4D5E6F70".to_string(),
        Ok(vec![
            installed("UTM", 900_000_000, true),
            installed("Delta", 48_000_000, true),
        ]),
    ));
    let status = plume_utils::DeveloperStatus {
        version: (18, 5),
        developer_mode: Some(true),
        image_mounted: false,
    };
    let _ = tools.update(utilties::Message::Developer(
        "00008141-001A2B3C4D5E6F70".to_string(),
        developer::Message::StatusLoaded(Ok(status)),
    ));
    app.current_screen = YmpactorScreen::Utilities(tools);
    shot(&app, "device");
    for (tab, name) in [
        (utilties::Tab::Pairing, "device-pairing"),
        (utilties::Tab::Developer, "device-developer"),
    ] {
        let _ = app.update(Message::UtilitiesScreen(utilties::Message::SelectTab(tab)));
        shot(&app, name);
    }
    let mut tools = utilties::UtilitiesScreen::new(app.selected_device.clone());
    let _ = tools.update(utilties::Message::AllAppsLoaded(
        "00008141-001A2B3C4D5E6F70".to_string(),
        Err("InvalidHostID".to_string()),
    ));
    app.current_screen = YmpactorScreen::Utilities(tools);
    shot(&app, "device-trust");
    app.current_screen = YmpactorScreen::Utilities(utilties::UtilitiesScreen::new(None));
    shot(&app, "device-none");

    let mut settings = settings::SettingsScreen::new();
    let _ = settings.update(settings::Message::AssetsLoaded(Ok(assets())));
    app.current_screen = YmpactorScreen::Settings(settings);
    shot(&app, "settings");
    app.selected_locale = Some("en".to_string());
    shot_open(&app, "settings-list", Some("English"));
    app.selected_locale = None;
    for (tab, name) in [
        (settings::Tab::Account, "settings-account"),
        (settings::Tab::Signing, "settings-signing"),
        (settings::Tab::About, "settings-about"),
    ] {
        let _ = app.update(Message::SettingsScreen(settings::Message::SelectTab(tab)));
        shot(&app, name);
    }

    app.login_sheet = Some(login_form(false, None));
    shot(&app, "login");
    app.login_sheet = Some(login_form(true, None));
    shot(&app, "login-code");
    app.login_sheet = Some(login_form(false, Some("HTTP 503")));
    shot(&app, "login-error");
    let account = json!({"email": "sam@example.com", "first_name": "Sam", "adsid": "x",
        "xcode_gs_token": "", "is_session_replaced": true});
    let account = serde_json::from_value(account).unwrap();
    app.login_sheet = Some(login::LoginForm::for_account(Some(&account)));
    shot(&app, "login-again");
    app.login_sheet = None;

    let mut onboarding = onboarding::OnboardingScreen::new();
    let start = std::time::Instant::now();
    let _ = onboarding.update(onboarding::Message::Frame(start));
    let _ = onboarding.update(onboarding::Message::Frame(
        start + std::time::Duration::from_secs(9),
    ));
    app.current_screen = YmpactorScreen::Onboarding(onboarding);
    shot(&app, "onboarding");
    let steps = [
        ("onboarding-sign-in", onboarding::Message::GetStarted),
        ("onboarding-device", onboarding::Message::AutoAdvance),
    ];
    for (name, message) in steps {
        if let YmpactorScreen::Onboarding(screen) = &mut app.current_screen {
            let _ = screen.update(message);
        }
        shot(&app, name);
    }
}
