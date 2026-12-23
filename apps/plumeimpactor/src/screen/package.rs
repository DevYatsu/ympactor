use iced::widget::{button, checkbox, column, container, image, pick_list, row, text, text_input};
use iced::{Alignment, Center, Element, Fill, Task, Theme};
use plume_utils::{Package, PlistInfoTrait, SignerInstallMode, SignerMode, SignerOptions};
use rust_i18n::t;
use std::path::PathBuf;
use tiny_skia::{FillRule, Mask, Path, PathBuilder, Transform};

use super::components;
use crate::appearance;

#[derive(Debug, Clone)]
pub enum Message {
    UpdateCustomName(String),
    UpdateCustomIdentifier(String),
    UpdateCustomVersion(String),
    ToggleMinimumOsVersion(bool),
    ToggleFileSharing(bool),
    ToggleIpadFullscreen(bool),
    ToggleGameMode(bool),
    ToggleProMotion(bool),
    ToggleSingleProfile(bool),
    ToggleLiquidGlass(bool),
    ToggleRemoveUrlSchemes(bool),
    ToggleRemoveExtensions(bool),
    ToggleRefresh(bool),
    ToggleElleKit(bool),
    ToggleAdvanced,
    UpdateSignerMode(SignerMode),
    UpdateInstallMode(SignerInstallMode),
    AddTweak,
    AddBundle,
    SelectedPaths(SelectionKind, Vec<PathBuf>),
    RemoveTweak(usize),
    SetCustomIcon,
    ClearCustomIcon,
    SetCustomEntitlements,
    ClearCustomEntitlements,
    /// Go back to the options a new app starts with.
    ResetOptions,
    /// The root moves this app to the queue, to pick several devices.
    InstallOnSeveral,
    Back,
    RequestInstallation,
}

/// The installed app that the package replaces.
#[derive(Debug, Clone)]
pub struct UpdateTarget {
    pub udid: String,
    pub bundle_id: String,
    /// Email of the account that signed it: another team can't install over it.
    pub account: String,
}

#[derive(Debug, Clone, Copy)]
pub enum SelectionKind {
    Tweak,
    Bundle,
    Image,
    Entitlements,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SigningChoice(SignerMode);

impl std::fmt::Display for SigningChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self.0 {
            SignerMode::Pem => t!("options_signing_pem"),
            SignerMode::Adhoc => t!("options_signing_adhoc"),
            SignerMode::None => t!("options_signing_none"),
        };
        write!(f, "{label}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InstallChoice(SignerInstallMode);

impl std::fmt::Display for InstallChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self.0 {
            SignerInstallMode::Install => t!("options_install_mode_install"),
            SignerInstallMode::Export => t!("options_install_mode_export"),
        };
        write!(f, "{label}")
    }
}

#[derive(Debug, Clone)]
pub struct PackageScreen {
    pub selected_package: Option<Package>,
    pub options: SignerOptions,
    package_icon_handle: Option<image::Handle>,
    custom_icon_path: Option<PathBuf>,
    custom_icon_handle: Option<image::Handle>,
    show_advanced: bool,
    default_options: SignerOptions,
    has_saved_options: bool,
    missing_files: Vec<PathBuf>,
    pub update_target: Option<UpdateTarget>,
    /// Only edits the options of a queued app; the queue installs it.
    pub in_queue: bool,
}

impl PackageScreen {
    /// The icon the app will be installed with.
    pub fn icon_handle(&self) -> Option<&image::Handle> {
        self.custom_icon_handle
            .as_ref()
            .or(self.package_icon_handle.as_ref())
    }

    pub fn new(package: Option<Package>, mut options: SignerOptions) -> Self {
        // GUI default: auto-refresh is on. The CLI shares SignerOptions::default,
        // so the override lives here, after load_into_signer_options replaced
        // the options passed in by the caller.
        options.refresh = true;
        let package_icon_handle = package
            .as_ref()
            .and_then(|p| p.app_icon_data.as_ref())
            .and_then(|data| icon_handle_from_bytes(data));

        let custom_icon_path = options.custom_icon.clone();
        let custom_icon_handle = custom_icon_path.as_ref().and_then(icon_handle_from_path);

        Self {
            selected_package: package,
            default_options: options.clone(),
            options,
            package_icon_handle,
            custom_icon_path,
            custom_icon_handle,
            show_advanced: false,
            has_saved_options: false,
            missing_files: Vec::new(),
            update_target: None,
            in_queue: false,
        }
    }

    /// Starts from the options the app was last installed with.
    pub fn restore_options(&mut self, saved: &SignerOptions) {
        self.missing_files = self.options.restore(saved);
        self.has_saved_options = true;
        self.sync_icon();
    }

    /// Installs over an app that is already on a device.
    pub fn set_update_target(&mut self, target: UpdateTarget) {
        self.options.custom_identifier = Some(target.bundle_id.clone());
        self.options.refresh = true;
        self.update_target = Some(target);
    }

    /// The options worth remembering for the next install, or None for the defaults.
    pub fn options_to_save(&self) -> Option<SignerOptions> {
        let mut defaults = self.default_options.clone();
        defaults.install_mode = self.options.install_mode;
        (self.options != defaults).then(|| self.options.clone())
    }

    fn sync_icon(&mut self) {
        self.custom_icon_path = self.options.custom_icon.clone();
        self.custom_icon_handle = self.custom_icon_path.as_ref().and_then(icon_handle_from_path);
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::UpdateCustomName(name) => {
                let pkg_name = self
                    .selected_package
                    .as_ref()
                    .and_then(|p| p.get_name())
                    .unwrap_or_default();

                if name != pkg_name {
                    self.options.custom_name = Some(name);
                } else {
                    self.options.custom_name = None;
                }
                Task::none()
            }
            Message::UpdateCustomIdentifier(id) => {
                let pkg_id = self
                    .selected_package
                    .as_ref()
                    .and_then(|p| p.get_bundle_identifier())
                    .unwrap_or_default();

                if id != pkg_id {
                    self.options.custom_identifier = Some(id);
                } else {
                    self.options.custom_identifier = None;
                }
                Task::none()
            }
            Message::UpdateCustomVersion(ver) => {
                let pkg_ver = self
                    .selected_package
                    .as_ref()
                    .and_then(|p| p.get_version())
                    .unwrap_or_default();

                if ver != pkg_ver {
                    self.options.custom_version = Some(ver);
                } else {
                    self.options.custom_version = None;
                }
                Task::none()
            }
            Message::ToggleMinimumOsVersion(value) => {
                self.options.features.support_minimum_os_version = value;
                Task::none()
            }
            Message::ToggleFileSharing(value) => {
                self.options.features.support_file_sharing = value;
                Task::none()
            }
            Message::ToggleIpadFullscreen(value) => {
                self.options.features.support_ipad_fullscreen = value;
                Task::none()
            }
            Message::ToggleGameMode(value) => {
                self.options.features.support_game_mode = value;
                Task::none()
            }
            Message::ToggleProMotion(value) => {
                self.options.features.support_pro_motion = value;
                Task::none()
            }
            Message::ToggleSingleProfile(value) => {
                self.options.embedding.single_profile = value;
                Task::none()
            }
            Message::ToggleLiquidGlass(value) => {
                self.options.features.support_liquid_glass = value;
                Task::none()
            }
            Message::ToggleRemoveUrlSchemes(value) => {
                self.options.features.remove_url_schemes = value;
                Task::none()
            }
            Message::ToggleRemoveExtensions(value) => {
                self.options.features.remove_extensions = value;
                Task::none()
            }
            Message::ToggleRefresh(value) => {
                self.options.refresh = value;
                Task::none()
            }
            Message::ToggleElleKit(value) => {
                self.options.features.support_ellekit = value;
                Task::none()
            }
            Message::ToggleAdvanced => {
                self.show_advanced = !self.show_advanced;
                Task::none()
            }
            Message::UpdateSignerMode(mode) => {
                self.options.mode = mode;
                Task::none()
            }
            Message::UpdateInstallMode(mode) => {
                self.options.install_mode = mode;
                Task::none()
            }
            Message::AddTweak => Task::perform(
                async {
                    rfd::FileDialog::new()
                        .add_filter(t!("options_filter_tweak_files"), &["deb", "dylib"])
                        .set_title(t!("options_select_tweak_files"))
                        .pick_files()
                },
                |paths| Message::SelectedPaths(SelectionKind::Tweak, paths.unwrap_or_default()),
            ),
            Message::AddBundle => Task::perform(
                async {
                    rfd::FileDialog::new()
                        .set_title(t!("options_select_bundle_folders"))
                        .pick_folders()
                        .unwrap_or_default()
                },
                |paths| Message::SelectedPaths(SelectionKind::Bundle, paths),
            ),
            Message::SelectedPaths(kind, paths) => {
                match kind {
                    SelectionKind::Tweak => match &mut self.options.tweaks {
                        Some(tweaks) => tweaks.extend(paths),
                        None => self.options.tweaks = Some(paths),
                    },

                    SelectionKind::Bundle => {
                        for path in paths {
                            if let Some(ext) = path.extension().and_then(|e| e.to_str())
                                && ["framework", "bundle", "appex"].contains(&ext) {
                                    match &mut self.options.tweaks {
                                        Some(tweaks) => tweaks.push(path),
                                        None => self.options.tweaks = Some(vec![path]),
                                    }
                                }
                        }
                    }
                    SelectionKind::Image => {
                        let path = paths.into_iter().next();
                        if let Some(path) = path {
                            self.options.custom_icon = Some(path.clone());
                            self.custom_icon_path = Some(path.clone());
                            self.custom_icon_handle = icon_handle_from_path(&path);
                        }
                    }
                    SelectionKind::Entitlements => {
                        let path = paths.into_iter().next();
                        if let Some(path) = path {
                            self.options.custom_entitlements = Some(path);
                        }
                    }
                }

                Task::none()
            }
            Message::RemoveTweak(index) => {
                if let Some(tweaks) = &mut self.options.tweaks
                    && index < tweaks.len() {
                        tweaks.remove(index);
                    }
                Task::none()
            }
            Message::SetCustomIcon => Task::perform(
                async {
                    rfd::FileDialog::new()
                        .add_filter(t!("options_filter_image_files"), &["png", "jpg", "jpeg"])
                        .set_title(t!("options_select_app_icon"))
                        .pick_file()
                },
                |path| Message::SelectedPaths(SelectionKind::Image, path.into_iter().collect()),
            ),
            Message::ClearCustomIcon => {
                self.options.custom_icon = None;
                self.custom_icon_path = None;
                self.custom_icon_handle = None;
                Task::none()
            }
            Message::SetCustomEntitlements => Task::perform(
                async {
                    rfd::FileDialog::new()
                        .add_filter(
                            t!("options_filter_entitlements"),
                            &["plist", "xml", "entitlements"],
                        )
                        .set_title(t!("options_select_entitlements_file"))
                        .pick_file()
                },
                |path| {
                    Message::SelectedPaths(SelectionKind::Entitlements, path.into_iter().collect())
                },
            ),
            Message::ClearCustomEntitlements => {
                self.options.custom_entitlements = None;
                Task::none()
            }
            Message::ResetOptions => {
                self.options = self.default_options.clone();
                self.has_saved_options = false;
                self.missing_files.clear();
                self.sync_icon();
                if let Some(target) = self.update_target.take() {
                    self.set_update_target(target);
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub fn view(
        &self,
        has_device: bool,
        device_name: Option<String>,
        has_several_devices: bool,
    ) -> Element<'_, Message> {
        let Some(pkg) = &self.selected_package else {
            return self.view_no_package();
        };

        let pkg_name = pkg.get_name().unwrap_or_default();
        let pkg_id = pkg.get_bundle_identifier().unwrap_or_default();
        let pkg_ver = pkg.get_version().unwrap_or_default();

        let name = self.options.custom_name.as_ref().unwrap_or(&pkg_name);
        let id = self.options.custom_identifier.as_ref().unwrap_or(&pkg_id);
        let ver = self.options.custom_version.as_ref().unwrap_or(&pkg_ver);

        let subtitle = if ver.is_empty() && id.is_empty() {
            None
        } else {
            Some(format!("{ver} · {id}"))
        };

        let body = column![
            self.view_summary_card(pkg, name, ver, id),
            self.view_saved_options(),
            self.view_general_section(pkg),
            self.view_icon_section(name),
            self.view_features_section(),
            self.view_advanced_section(),
        ]
        .spacing(appearance::SPACE_L)
        .width(Fill)
        .into();

        // The page scrolls; the footer with the back / install buttons stays
        // pinned below it.
        column![
            components::page(name.clone(), subtitle, Vec::new(), body),
            self.view_footer(has_device, device_name, has_several_devices),
        ]
        .spacing(appearance::SPACE_XS)
        .into()
    }

    fn view_no_package(&self) -> Element<'_, Message> {
        container(
            column![
                text(t!("options_no_package")).size(appearance::FONT_TITLE),
                text(t!("options_go_back_and_get_package")).size(appearance::FONT_BODY),
            ]
            .spacing(appearance::SPACE_M)
            .align_x(Center),
        )
        .width(Fill)
        .height(Fill)
        .center(Fill)
        .into()
    }

    /// Read-only summary of the picked app: icon, name, version, bundle ID and
    /// file size. The editable overrides live in the General section below.
    fn view_summary_card(
        &self,
        pkg: &Package,
        name: &str,
        version: &str,
        bundle_id: &str,
    ) -> Element<'_, Message> {
        const ICON_SIZE: f32 = 64.0;

        let handle = self.icon_handle();

        let icon: Element<'_, Message> = match handle {
            Some(handle) => container(image(handle.clone()).width(ICON_SIZE).height(ICON_SIZE))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .into(),
            None => container(
                text(t!("options_no_icon"))
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
            )
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .align_x(Center)
            .align_y(Alignment::Center)
            .style(|theme: &Theme| container::Style {
                border: iced::Border {
                    width: 1.0,
                    color: appearance::border_color(theme),
                    radius: appearance::RADIUS_M.into(),
                },
                ..Default::default()
            })
            .into(),
        };

        let size = std::fs::metadata(pkg.package_file())
            .ok()
            .map(|metadata| format_size(metadata.len()));

        let mut info = column![
            text(name.to_string())
                .font(appearance::bold_font())
                .size(appearance::FONT_SUBHEAD),
            text(version.to_string()).size(appearance::FONT_BODY),
            text(bundle_id.to_string())
                .font(appearance::mono_font())
                .size(appearance::FONT_CAPTION)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                }),
        ]
        .spacing(appearance::SPACE_XS);

        if let Some(size) = size {
            info = info.push(
                text(t!("install_size", size = size).to_string())
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
            );
        }

        components::card(
            row![icon, info]
                .spacing(appearance::SPACE_L)
                .align_y(Alignment::Center)
                .into(),
        )
    }

    /// Says where the options come from, when they are not the defaults.
    fn view_saved_options(&self) -> Option<Element<'_, Message>> {
        if !self.has_saved_options && self.update_target.is_none() {
            return None;
        }
        let title = if self.update_target.is_some() {
            t!("options_updating")
        } else {
            t!("options_restored")
        };
        let subtitle = if self.missing_files.is_empty() {
            None
        } else {
            let names: Vec<_> = self
                .missing_files
                .iter()
                .filter_map(|path| path.file_name()?.to_str())
                .collect();
            Some(t!("options_missing_files", files = names.join(", ")).to_string())
        };
        let reset = self.has_saved_options.then(|| {
            button(text(t!("options_reset_icon")))
                .on_press(Message::ResetOptions)
                .style(appearance::s_button)
                .into()
        });
        Some(components::card(components::list_row(
            None,
            title.to_string(),
            subtitle,
            reset,
        )))
    }

    /// Editable app identity: name, bundle ID and version, with validation.
    fn view_general_section(&self, pkg: &Package) -> Element<'_, Message> {
        let pkg_name = pkg.get_name().unwrap_or_default();
        let pkg_id = pkg.get_bundle_identifier().unwrap_or_default();
        let pkg_ver = pkg.get_version().unwrap_or_default();

        let name_value = self.options.custom_name.as_ref().unwrap_or(&pkg_name);
        let id_value = self.options.custom_identifier.as_ref().unwrap_or(&pkg_id);
        let ver_value = self.options.custom_version.as_ref().unwrap_or(&pkg_ver);

        let name_field = components::field(
            t!("options_name").to_string(),
            None,
            text_input("example", name_value)
                .on_input(Message::UpdateCustomName)
                .padding(8)
                .into(),
        );

        let bundle_id_field = components::field(
            t!("options_identifier").to_string(),
            Some(t!("options_helper_bundle_id").to_string()),
            text_input("com.example.app", id_value)
                .on_input(Message::UpdateCustomIdentifier)
                .font(appearance::mono_font())
                .padding(8)
                .into(),
        );

        let bundle_id_field = match validate_bundle_id(id_value) {
            Ok(()) => bundle_id_field,
            Err(err) => column![bundle_id_field, error_text(bundle_id_error_message(err)),]
                .spacing(appearance::SPACE_XS)
                .into(),
        };

        let version_field = components::field(
            t!("options_version").to_string(),
            None,
            text_input("1.0.0", ver_value)
                .on_input(Message::UpdateCustomVersion)
                .font(appearance::mono_font())
                .padding(8)
                .into(),
        );

        components::section(
            t!("install_general").to_string(),
            components::card(
                column![name_field, bundle_id_field, version_field]
                    .spacing(appearance::SPACE_M)
                    .width(Fill)
                    .into(),
            ),
        )
    }

    /// Custom icon picker as a card row: preview, app name, chosen file and
    /// the change / reset actions.
    fn view_icon_section(&self, name: &str) -> Element<'_, Message> {
        const ICON_SIZE: f32 = 48.0;

        let handle = self.icon_handle();

        let preview: Element<'_, Message> = match handle {
            Some(handle) => container(image(handle.clone()).width(ICON_SIZE).height(ICON_SIZE))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .into(),
            None => container(
                text(t!("options_no_icon"))
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
            )
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .align_x(Center)
            .align_y(Alignment::Center)
            .into(),
        };

        let subtitle = self
            .custom_icon_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_string);

        let mut actions = row![
            button(text(t!("options_change_icon")))
                .on_press(Message::SetCustomIcon)
                .style(appearance::s_button),
        ]
        .spacing(appearance::SPACE_S)
        .align_y(Alignment::Center);

        if self.custom_icon_path.is_some() {
            actions = actions.push(
                button(text(t!("options_reset_icon")))
                    .on_press(Message::ClearCustomIcon)
                    .style(appearance::s_button),
            );
        }

        components::section(
            t!("install_app_icon").to_string(),
            components::card(components::list_row(
                Some(preview),
                name.to_string(),
                subtitle,
                Some(actions.into()),
            )),
        )
    }

    fn view_features_section(&self) -> Element<'_, Message> {
        components::section(
            t!("options_section_features").to_string(),
            components::card(
                column![
                    feature_toggle(
                        self.options.features.support_minimum_os_version,
                        t!("options_support_versions"),
                        t!("options_helper_support_versions"),
                        Message::ToggleMinimumOsVersion,
                    ),
                    feature_toggle(
                        self.options.features.support_file_sharing,
                        t!("options_file_sharing"),
                        t!("options_helper_file_sharing"),
                        Message::ToggleFileSharing,
                    ),
                    feature_toggle(
                        self.options.features.support_ipad_fullscreen,
                        t!("options_ipad_fullscreen"),
                        t!("options_helper_ipad_fullscreen"),
                        Message::ToggleIpadFullscreen,
                    ),
                    feature_toggle(
                        self.options.features.support_game_mode,
                        t!("options_game_mode"),
                        t!("options_helper_game_mode"),
                        Message::ToggleGameMode,
                    ),
                    feature_toggle(
                        self.options.features.support_pro_motion,
                        t!("options_pro_motion"),
                        t!("options_helper_pro_motion"),
                        Message::ToggleProMotion,
                    ),
                    feature_toggle(
                        self.options.features.support_liquid_glass,
                        t!("options_liquid_glass"),
                        t!("options_helper_liquid_glass"),
                        Message::ToggleLiquidGlass,
                    ),
                    feature_toggle(
                        self.options.features.remove_url_schemes,
                        t!("options_remove_url_schemes"),
                        t!("options_helper_remove_url_schemes"),
                        Message::ToggleRemoveUrlSchemes,
                    ),
                    feature_toggle(
                        self.options.features.remove_extensions,
                        t!("options_remove_extensions"),
                        t!("options_helper_remove_extensions"),
                        Message::ToggleRemoveExtensions,
                    ),
                    feature_toggle(
                        self.options.refresh,
                        t!("options_auto_refresh"),
                        t!("options_helper_auto_refresh"),
                        Message::ToggleRefresh,
                    ),
                ]
                .spacing(appearance::SPACE_M)
                .width(Fill)
                .into(),
            ),
        )
    }

    fn view_advanced_section(&self) -> Element<'_, Message> {
        let arrow = if self.show_advanced { "▾" } else { "▸" };
        let header = button(text(format!("{arrow} {}", t!("options_section_advanced"))))
            .on_press(Message::ToggleAdvanced)
            .style(appearance::s_button)
            .width(Fill);

        let mut section = column![header].spacing(appearance::SPACE_M).width(Fill);
        if self.show_advanced {
            section = section.push(self.view_advanced_content());
        }
        section.into()
    }

    fn view_advanced_content(&self) -> Element<'_, Message> {
        let install_helper = match self.options.install_mode {
            SignerInstallMode::Install => t!("options_helper_mode_install"),
            SignerInstallMode::Export => t!("options_helper_mode_export"),
        }
        .to_string();
        let install_field = components::field(
            t!("options_mode").to_string(),
            Some(install_helper),
            container(
                pick_list(
                    &[
                        InstallChoice(SignerInstallMode::Install),
                        InstallChoice(SignerInstallMode::Export),
                    ][..],
                    Some(InstallChoice(self.options.install_mode)),
                    |choice| Message::UpdateInstallMode(choice.0),
                )
                .style(appearance::s_pick_list)
                .placeholder(t!("options_mode_desc")),
            )
            .width(Fill)
            .into(),
        );

        let signing_helper = match self.options.mode {
            SignerMode::Pem => t!("options_helper_signing_pem"),
            SignerMode::Adhoc => t!("options_helper_signing_adhoc"),
            SignerMode::None => t!("options_helper_signing_none"),
        }
        .to_string();
        let signing_field = components::field(
            t!("options_signing").to_string(),
            Some(signing_helper),
            container(
                pick_list(
                    &[
                        SigningChoice(SignerMode::Pem),
                        SigningChoice(SignerMode::Adhoc),
                        SigningChoice(SignerMode::None),
                    ][..],
                    Some(SigningChoice(self.options.mode)),
                    |choice| Message::UpdateSignerMode(choice.0),
                )
                .style(appearance::s_pick_list)
                .placeholder(t!("options_signing_desc")),
            )
            .width(Fill)
            .into(),
        );

        column![
            components::card(
                column![
                    install_field,
                    signing_field,
                    feature_toggle(
                        self.options.embedding.single_profile,
                        t!("options_register_main_bundle"),
                        t!("options_helper_register_main"),
                        Message::ToggleSingleProfile,
                    ),
                    feature_toggle(
                        self.options.features.support_ellekit,
                        t!("options_ellekit"),
                        t!("options_helper_ellekit"),
                        Message::ToggleElleKit,
                    ),
                ]
                .spacing(appearance::SPACE_M)
                .width(Fill)
                .into(),
            ),
            self.view_entitlements_section(),
            self.view_tweaks_section(),
        ]
        .spacing(appearance::SPACE_L)
        .width(Fill)
        .into()
    }

    /// Footer pinned below the scrollable page: optional reason hint and the
    /// back / install buttons, right-aligned and vertically centered.
    fn view_footer(
        &self,
        has_device: bool,
        device_name: Option<String>,
        has_several_devices: bool,
    ) -> Element<'_, Message> {
        let pkg_id = self
            .selected_package
            .as_ref()
            .and_then(|p| p.get_bundle_identifier())
            .unwrap_or_default();
        let effective_id = self.options.custom_identifier.as_deref().unwrap_or(&pkg_id);
        let bundle_id_valid = validate_bundle_id(effective_id).is_ok();

        let (button_enabled, button_label) = match self.options.install_mode {
            _ if self.in_queue => (bundle_id_valid, t!("progress_done")),
            SignerInstallMode::Install => (
                has_device && bundle_id_valid,
                match device_name {
                    Some(name) => t!("options_install_on", device = name),
                    None => t!("install"),
                },
            ),
            SignerInstallMode::Export => (bundle_id_valid, t!("options_save_ipa")),
        };

        let reason = if button_enabled {
            None
        } else if matches!(self.options.install_mode, SignerInstallMode::Install)
            && !has_device
            && !self.in_queue
        {
            Some(t!("options_reason_no_device"))
        } else if !bundle_id_valid {
            Some(t!("options_reason_bundle_id"))
        } else {
            None
        };

        let can_pick_devices = has_several_devices
            && !self.in_queue
            && self.update_target.is_none()
            && self.options.install_mode == SignerInstallMode::Install;
        let several = can_pick_devices.then(|| {
            button(text(t!("queue_several")))
                .on_press_maybe(bundle_id_valid.then_some(Message::InstallOnSeveral))
                .style(appearance::s_button)
        });

        let buttons = row![
            // Spacer pushes the buttons to the right edge.
            container(text("")).width(Fill),
            button(appearance::icon_text(
                appearance::CHEVRON_BACK,
                t!("back"),
                None
            ))
            .on_press(Message::Back)
            .style(appearance::s_button),
            several,
            button(appearance::icon_text(
                appearance::DOWNLOAD,
                button_label,
                None
            ))
            .on_press_maybe(button_enabled.then_some(Message::RequestInstallation))
            .style(appearance::p_button),
        ]
        .spacing(appearance::SPACE_M)
        .align_y(Alignment::Center);

        let mut footer = column![].spacing(appearance::SPACE_XS).width(Fill);
        if let Some(reason) = reason {
            let reason_line: Element<'_, Message> = container(muted_text(reason))
                .width(Fill)
                .align_x(iced::alignment::Horizontal::Right)
                .into();
            footer = footer.push(reason_line);
        }
        footer = footer.push(buttons);

        // Mirrors page()'s centering and padding so the footer lines up with
        // the scrollable content above it.
        container(
            container(footer)
                .width(Fill)
                .max_width(appearance::CONTENT_MAX_WIDTH)
                .padding(iced::Padding {
                    top: appearance::SPACE_S,
                    bottom: appearance::SPACE_L,
                    right: appearance::SCROLLBAR_GUTTER,
                    left: appearance::SPACE_XL,
                }),
        )
        .width(Fill)
        .center_x(Fill)
        .into()
    }

    fn view_entitlements_section(&self) -> Element<'_, Message> {
        let content = if !self.options.embedding.single_profile {
            components::card(
                text(t!("options_entitlements_requires_main_only"))
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    })
                    .width(Fill)
                    .into(),
            )
        } else {
            let ent_name = self
                .options
                .custom_entitlements
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map(str::to_string);

            let title = ent_name
                .clone()
                .unwrap_or_else(|| t!("options_no_entitlements").to_string());

            let mut actions = row![
                button(text(t!("options_choose")))
                    .on_press(Message::SetCustomEntitlements)
                    .style(appearance::s_button),
            ]
            .spacing(appearance::SPACE_S)
            .align_y(Alignment::Center);

            if ent_name.is_some() {
                actions = actions.push(
                    button(text(t!("options_remove")))
                        .on_press(Message::ClearCustomEntitlements)
                        .style(appearance::s_button),
                );
            }

            components::card(components::list_row(
                None,
                title,
                None,
                Some(actions.into()),
            ))
        };

        components::section(t!("options_entitlements").to_string(), content)
    }

    fn view_tweaks_section(&self) -> Element<'_, Message> {
        let mut rows: Vec<Element<'_, Message>> = Vec::new();
        if let Some(tweaks) = self.options.tweaks.as_ref() {
            for (i, tweak) in tweaks.iter().enumerate() {
                rows.push(components::list_row(
                    None,
                    tweak
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("???")
                        .to_string(),
                    None,
                    Some(
                        button(appearance::icon(appearance::MINUS))
                            .on_press(Message::RemoveTweak(i))
                            .style(appearance::s_button)
                            .padding(6)
                            .into(),
                    ),
                ));
            }
        }

        let mut card_content = column![].spacing(appearance::SPACE_M).width(Fill);
        if rows.is_empty() {
            let empty_note: Element<'_, Message> = text(t!("options_no_tweaks"))
                .size(appearance::FONT_CAPTION)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                })
                .width(Fill)
                .into();
            card_content = card_content.push(empty_note);
        } else {
            card_content = card_content.push(components::list(rows));
        }

        card_content = card_content.push(
            row![
                button(appearance::icon_text(
                    appearance::PLUS,
                    t!("options_add_tweak"),
                    None
                ))
                .on_press(Message::AddTweak)
                .style(appearance::s_button),
                button(appearance::icon_text(
                    appearance::PLUS,
                    t!("options_add_bundle"),
                    None
                ))
                .on_press(Message::AddBundle)
                .style(appearance::s_button),
            ]
            .spacing(appearance::SPACE_S),
        );

        components::section(
            t!("options_tweaks").to_string(),
            components::card(card_content.into()),
        )
    }
}

/// Formats a byte count as KB or MB for the app summary card.
pub(crate) fn format_size(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Helper text under a checkbox: small, muted (70% text color).
fn muted_text<'a, M: 'a>(content: impl Into<String>) -> Element<'a, M> {
    text(content.into())
        .size(appearance::THEME_FONT_SIZE_SMALL)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.palette().text.scale_alpha(0.7)),
        })
        .into()
}

/// Error text in the palette danger color.
fn error_text<'a, M: 'a>(content: impl Into<String>) -> Element<'a, M> {
    text(content.into())
        .size(appearance::THEME_FONT_SIZE_SMALL)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.palette().danger),
        })
        .into()
}

/// A feature checkbox with its helper text underneath.
fn feature_toggle<'a>(
    checked: bool,
    label: impl Into<String>,
    helper: impl Into<String>,
    on_toggle: fn(bool) -> Message,
) -> Element<'a, Message> {
    column![
        checkbox(checked).label(label.into()).on_toggle(on_toggle),
        muted_text(helper),
    ]
    .spacing(2)
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BundleIdError {
    Empty,
    InvalidChars,
    NeedsDot,
}

/// Validates a bundle identifier: non-empty, only ASCII alphanumerics, '-' and '.',
/// contains at least one '.', and has no leading/trailing '.' or "..".
pub(crate) fn validate_bundle_id(id: &str) -> Result<(), BundleIdError> {
    if id.is_empty() {
        return Err(BundleIdError::Empty);
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return Err(BundleIdError::InvalidChars);
    }
    if id.starts_with('.') || id.ends_with('.') || id.contains("..") {
        return Err(BundleIdError::InvalidChars);
    }
    if !id.contains('.') {
        return Err(BundleIdError::NeedsDot);
    }
    Ok(())
}

fn bundle_id_error_message(err: BundleIdError) -> String {
    match err {
        BundleIdError::Empty => t!("options_bundle_id_error_empty").to_string(),
        BundleIdError::InvalidChars => t!("options_bundle_id_error_invalid_chars").to_string(),
        BundleIdError::NeedsDot => t!("options_bundle_id_error_needs_dot").to_string(),
    }
}

const IOS_ICON_CORNER_RADIUS_FACTOR: f32 = 0.225;
const IOS_ICON_EDGE: f32 = 1.528_665;
const IOS_ICON_SHOULDER: f32 = 0.631_493_8;
const IOS_ICON_KNEE: f32 = 0.074_911_39;
const IOS_ICON_CTRL_EDGE: f32 = 1.088_493;
const IOS_ICON_CTRL_SHOULDER: f32 = 0.868_406_95;
const IOS_ICON_CTRL_CURVE_OUTER: f32 = 0.372_823_83;
const IOS_ICON_CTRL_CURVE_INNER: f32 = 0.169_059_56;

pub(crate) fn icon_handle_from_bytes(data: &[u8]) -> Option<image::Handle> {
    icon_handle_from_image(::image::load_from_memory(data).ok()?)
}

fn icon_handle_from_path(path: &PathBuf) -> Option<image::Handle> {
    icon_handle_from_image(::image::open(path).ok()?)
}

fn icon_handle_from_image(image: ::image::DynamicImage) -> Option<image::Handle> {
    let mut pixels = image.to_rgba8();
    let (width, height) = pixels.dimensions();
    let mut mask = Mask::new(width, height)?;
    mask.fill_path(
        &ios_icon_mask(width as f32, height as f32)?,
        FillRule::Winding,
        true,
        Transform::identity(),
    );

    for (pixel, coverage) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(mask.data()) {
        pixel[3] = ((u16::from(pixel[3]) * u16::from(*coverage) + 127) / 255) as u8;
    }

    Some(image::Handle::from_rgba(width, height, pixels.into_raw()))
}

fn ios_icon_mask(width: f32, height: f32) -> Option<Path> {
    let radius = width.min(height) * IOS_ICON_CORNER_RADIUS_FACTOR;
    let mut path = PathBuilder::new();
    let tl = |x: f32, y: f32| (x * radius, y * radius);
    let tr = |x: f32, y: f32| (width - x * radius, y * radius);
    let br = |x: f32, y: f32| (width - x * radius, height - y * radius);
    let bl = |x: f32, y: f32| (x * radius, height - y * radius);

    let (x, y) = tl(IOS_ICON_EDGE, 0.0);
    path.move_to(x, y);
    // Clockwise, the top-right and bottom-left corners are entered along a
    // horizontal edge and the other two along a vertical one, so those swap axes.
    ios_icon_corner(&mut path, tr, false);
    ios_icon_corner(&mut path, br, true);
    ios_icon_corner(&mut path, bl, false);
    ios_icon_corner(&mut path, tl, true);

    path.close();
    path.finish()
}

/// Traces one continuous-curvature corner. `at(a, b)` maps a distance from the
/// corner's vertical side (`a`) and horizontal side (`b`), in radius units.
fn ios_icon_corner(path: &mut PathBuilder, at: impl Fn(f32, f32) -> (f32, f32), swap: bool) {
    let p = |a: f32, b: f32| if swap { at(b, a) } else { at(a, b) };

    let (x, y) = p(IOS_ICON_EDGE, 0.0);
    path.line_to(x, y);
    let (x1, y1) = p(IOS_ICON_CTRL_EDGE, 0.0);
    let (x2, y2) = p(IOS_ICON_CTRL_SHOULDER, 0.0);
    let (x, y) = p(IOS_ICON_SHOULDER, IOS_ICON_KNEE);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = p(IOS_ICON_CTRL_CURVE_OUTER, IOS_ICON_CTRL_CURVE_INNER);
    let (x2, y2) = p(IOS_ICON_CTRL_CURVE_INNER, IOS_ICON_CTRL_CURVE_OUTER);
    let (x, y) = p(IOS_ICON_KNEE, IOS_ICON_SHOULDER);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = p(0.0, IOS_ICON_CTRL_SHOULDER);
    let (x2, y2) = p(0.0, IOS_ICON_CTRL_EDGE);
    let (x, y) = p(0.0, IOS_ICON_EDGE);
    path.cubic_to(x1, y1, x2, y2, x, y);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_icon_mask_is_symmetric() {
        let size = 120;
        let mut mask = Mask::new(size, size).unwrap();
        let path = ios_icon_mask(size as f32, size as f32).unwrap();
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        let data = mask.data();
        let at = |x: u32, y: u32| data[(y * size + x) as usize] as i16;
        // Anti-aliased edge pixels differ slightly; a broken corner differs by up to 255.
        for y in 0..size {
            for x in 0..size {
                let mx = size - 1 - x;
                let my = size - 1 - y;
                assert!((at(x, y) - at(mx, y)).abs() <= 48, "x-mirror at {x},{y}");
                assert!((at(x, y) - at(x, my)).abs() <= 48, "y-mirror at {x},{y}");
            }
        }
        assert_eq!(at(size / 2, size / 2), 255);
        assert_eq!(at(0, 0), 0);
    }

    #[test]
    fn validate_bundle_id_accepts_valid_ids() {
        assert!(validate_bundle_id("com.example.app").is_ok());
        assert!(validate_bundle_id("com.yourname.app").is_ok());
        assert!(validate_bundle_id("a.b").is_ok());
        assert!(validate_bundle_id("org.example.my-app").is_ok());
        assert!(validate_bundle_id("com-example.app2").is_ok());
        assert!(validate_bundle_id("1.2").is_ok());
    }

    #[test]
    fn validate_bundle_id_rejects_empty() {
        assert_eq!(validate_bundle_id(""), Err(BundleIdError::Empty));
    }

    #[test]
    fn validate_bundle_id_rejects_invalid_characters() {
        assert_eq!(
            validate_bundle_id("com example.app"),
            Err(BundleIdError::InvalidChars)
        );
        assert_eq!(
            validate_bundle_id("com.example.app!"),
            Err(BundleIdError::InvalidChars)
        );
        assert_eq!(
            validate_bundle_id("com.example.app/"),
            Err(BundleIdError::InvalidChars)
        );
        assert_eq!(
            validate_bundle_id("com.exämple.app"),
            Err(BundleIdError::InvalidChars)
        );
    }

    #[test]
    fn validate_bundle_id_rejects_invalid_dot_placement() {
        assert_eq!(
            validate_bundle_id(".com.example.app"),
            Err(BundleIdError::InvalidChars)
        );
        assert_eq!(
            validate_bundle_id("com.example.app."),
            Err(BundleIdError::InvalidChars)
        );
        assert_eq!(
            validate_bundle_id("com..example.app"),
            Err(BundleIdError::InvalidChars)
        );
        assert_eq!(validate_bundle_id("."), Err(BundleIdError::InvalidChars));
    }

    #[test]
    fn validate_bundle_id_rejects_missing_dot() {
        assert_eq!(validate_bundle_id("example"), Err(BundleIdError::NeedsDot));
        assert_eq!(
            validate_bundle_id("com-example"),
            Err(BundleIdError::NeedsDot)
        );
    }
}
