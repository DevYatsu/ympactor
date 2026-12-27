#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(clippy::all)]

rust_i18n::i18n!("../../locales", fallback = "en");

use crate::refresh::spawn_refresh_daemon;

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use single_instance::SingleInstance;

mod appearance;
mod certificate_reset;
mod defaults;
mod developer_image;
mod http;
mod macos_app;
mod recent;
mod refresh;
mod relaunch;
mod remote;
mod screen;
mod self_update;
mod signing_assets;
mod sources;
mod startup;
mod subscriptions;
mod tray;
mod updates;
mod wifi;

pub const APP_NAME: &str = "Ympactor";
pub const APP_NAME_VERSIONED: &str = concat!("Ympactor", " - Version ", env!("CARGO_PKG_VERSION"));

fn main() -> iced::Result {
    env_logger::init();

    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();

    if let Some(locale) = defaults::system_locale() {
        log::info!("Setting locale to {locale}...");
        rust_i18n::set_locale(&locale);
    }

    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    match SingleInstance::new(&crate::relaunch::single_instance_key()) {
        Ok(instance) => {
            if !instance.is_single() {
                crate::relaunch::leave_version();
                if let Err(err) =
                    crate::relaunch::notify_running_instance(&startup::files_from_args())
                {
                    log::warn!("Failed to signal existing instance: {err}");
                }
                log::info!("Another instance is already running; exiting.");
                return Ok(());
            }
            crate::relaunch::hold(instance);
            crate::relaunch::forget_opened_version();
        }
        Err(err) => {
            log::warn!("Failed to acquire single-instance lock: {err}");
        }
    }

    // Only now: another instance may be using them.
    std::thread::spawn(startup::delete_leftover_packages);
    startup::move_old_auto_start();

    // For tray on linux.
    #[cfg(target_os = "linux")]
    {
        gtk::init().expect("GTK init failed");
    }

    // For notifications on macOS.
    #[cfg(target_os = "macos")]
    {
        notify_rust::set_application("dev.yatsu.Ympactor").ok();
    }

    plume_core::secrets::enable();
    // Before anything else reads or writes the store.
    protect_accounts();
    if let Err(e) = plume_store::end_replaced_sessions() {
        log::warn!("Failed to end the sessions of the old device identity: {e}");
    }

    let (_daemon_handle, connected_devices) = spawn_refresh_daemon();
    screen::set_refresh_daemon_devices(connected_devices);

    // We're going to try and try running the iced_daemon with different
    // environment variables so it can run properly
    // RE: https://github.com/claration/Impactor/issues/103, https://github.com/claration/Impactor/issues/90
    #[cfg(target_os = "linux")]
    check_gpu();

    run_daemon()
}

/// Moves sessions saved by older versions into the keychain.
fn protect_accounts() {
    let path = defaults::get_data_path().join("accounts.json");
    let result = plume_store::AccountStore::load_sync(&Some(path))
        .and_then(|mut store| store.protect_accounts_sync());
    if let Err(e) = result {
        log::warn!("Failed to move sessions into the keychain: {e}");
    }
}

#[cfg(target_os = "linux")]
fn check_gpu() {
    let instance = wgpu::Instance::default();

    let adapter =
        iced::futures::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }));

    match adapter {
        Ok(adapter) => {
            if !adapter.features().contains(wgpu::Features::SHADER_F16) {
                log::warn!("No FP16 support, falling back to tiny-skia");
                unsafe {
                    std::env::set_var("ICED_BACKEND", "tiny-skia");
                }
            }
        }
        Err(e) => {
            log::warn!("No adapter found: {e}, falling back to tiny-skia");
            unsafe {
                std::env::set_var("ICED_BACKEND", "tiny-skia");
            }
        }
    }
}

fn run_daemon() -> iced::Result {
    iced::daemon(
        screen::Ympactor::new,
        screen::Ympactor::update,
        screen::Ympactor::view,
    )
    .subscription(screen::Ympactor::subscription)
    .title(APP_NAME_VERSIONED)
    .theme(|state: &screen::Ympactor, _window| state.theme())
    .settings(defaults::default_settings())
    .run()
}
