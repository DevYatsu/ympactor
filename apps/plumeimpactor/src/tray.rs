use std::collections::HashMap;
use rust_i18n::t;
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu},
};

pub(crate) fn build_tray_icon(menu: &Menu) -> TrayIcon {
    let icon = load_icon();
    TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_tooltip(crate::APP_DISPLAY_NAME)
        .with_icon(icon)
        .with_icon_as_template(true)
        .build()
        .expect("Failed to build tray icon")
}

fn load_icon() -> Icon {
    #[cfg(target_os = "windows")]
    let bytes = include_bytes!("./tray_colored.png");
    #[cfg(all(not(target_os = "windows")))]
    let bytes = include_bytes!("./tray.png");
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("Failed to load icon bytes")
        .to_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).unwrap()
}

#[derive(Debug, Clone)]
pub enum TrayAction {
    Show,
    Quit,
    RefreshApp { udid: String, app_path: String },
    ForgetApp { udid: String, app_path: String },
}

pub(crate) struct ImpactorTray {
    icon: Option<TrayIcon>,
    menu: Menu,
    show_item_id: MenuId,
    quit_item_id: MenuId,
    action_map: HashMap<MenuId, TrayAction>,
}

impl ImpactorTray {
    pub(crate) fn new() -> Self {
        let tray_menu = Menu::new();
        let show_item = MenuItem::new(t!("tray_open").to_string(), true, None);
        let quit_item = MenuItem::new(
            t!("tray_quit", app = crate::APP_DISPLAY_NAME).to_string(),
            true,
            None,
        );

        let show_item_id = show_item.id().clone();
        let quit_item_id = quit_item.id().clone();

        let mut action_map = HashMap::new();
        action_map.insert(show_item_id.clone(), TrayAction::Show);
        action_map.insert(quit_item_id.clone(), TrayAction::Quit);

        let _ = tray_menu.append_items(&[&show_item, &PredefinedMenuItem::separator(), &quit_item]);

        Self {
            icon: Some(build_tray_icon(&tray_menu)),
            menu: tray_menu,
            show_item_id,
            quit_item_id,
            action_map,
        }
    }

    pub(crate) fn update_refresh_apps(&mut self, store: &plume_store::AccountStore) {
        let new_menu = Menu::new();
        let show_item = MenuItem::new(t!("tray_open").to_string(), true, None);

        let mut action_map = HashMap::new();
        action_map.insert(show_item.id().clone(), TrayAction::Show);

        let _ = new_menu.append(&show_item);
        let _ = new_menu.append(&PredefinedMenuItem::separator());

        let has_apps = store.refreshes().values().any(|d| !d.apps.is_empty());

        if has_apps {
            let refresh_submenu = Submenu::new(t!("tray_auto_refresh_apps").to_string(), true);

            for (udid, refresh_device) in store.refreshes() {
                if refresh_device.apps.is_empty() {
                    continue;
                }

                let device_label = MenuItem::with_id(
                    MenuId::new(format!("header-{}", udid)),
                    &refresh_device.name,
                    false,
                    None,
                );
                let _ = refresh_submenu.append(&device_label);

                for app in &refresh_device.apps {
                    let scheduled = app.scheduled_refresh.format("%H:%M %b %d").to_string();

                    let app_submenu = Submenu::new(
                        &t!(
                            "tray_app_next",
                            app = app.name.clone().unwrap_or("???".to_string()),
                            scheduled = scheduled
                        )
                        .to_string(),
                        true,
                    );

                    let refresh_item = MenuItem::new(t!("tray_refresh_now").to_string(), true, None);
                    let forget_item = MenuItem::new(t!("tray_forget_app").to_string(), true, None);

                    action_map.insert(
                        refresh_item.id().clone(),
                        TrayAction::RefreshApp {
                            udid: udid.clone(),
                            app_path: app.path.to_string_lossy().to_string(),
                        },
                    );
                    action_map.insert(
                        forget_item.id().clone(),
                        TrayAction::ForgetApp {
                            udid: udid.clone(),
                            app_path: app.path.to_string_lossy().to_string(),
                        },
                    );

                    let _ = app_submenu.append(&refresh_item);
                    let _ = app_submenu.append(&forget_item);

                    let _ = refresh_submenu.append(&app_submenu);
                }

                let _ = refresh_submenu.append(&PredefinedMenuItem::separator());
            }

            let _ = new_menu.append(&refresh_submenu);
            let _ = new_menu.append(&PredefinedMenuItem::separator());
        }

        let quit_item = MenuItem::new(
            t!("tray_quit", app = crate::APP_DISPLAY_NAME).to_string(),
            true,
            None,
        );
        action_map.insert(quit_item.id().clone(), TrayAction::Quit);
        let _ = new_menu.append(&quit_item);

        self.show_item_id = show_item.id().clone();
        self.quit_item_id = quit_item.id().clone();

        self.menu = new_menu;
        self.action_map = action_map;

        if let Some(tray_icon) = &mut self.icon {
            let _ = tray_icon.set_menu(Some(Box::new(self.menu.clone())));
        }
    }

    pub(crate) fn get_action(&self, id: &MenuId) -> Option<&TrayAction> {
        self.action_map.get(id)
    }
}
