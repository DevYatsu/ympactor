use iced::widget::{
    button, checkbox, column, container, image, pick_list, row, scrollable, text, text_input,
};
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
    Back,
    RequestInstallation,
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
}

impl PackageScreen {
    pub fn new(package: Option<Package>, options: SignerOptions) -> Self {
        let package_icon_handle = package
            .as_ref()
            .and_then(|p| p.app_icon_data.as_ref())
            .and_then(|data| icon_handle_from_bytes(data));

        let custom_icon_path = options.custom_icon.clone();
        let custom_icon_handle = custom_icon_path.as_ref().and_then(icon_handle_from_path);

        Self {
            selected_package: package,
            options,
            package_icon_handle,
            custom_icon_path,
            custom_icon_handle,
            show_advanced: false,
        }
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
                            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                                if ["framework", "bundle", "appex"].contains(&ext) {
                                    match &mut self.options.tweaks {
                                        Some(tweaks) => tweaks.push(path),
                                        None => self.options.tweaks = Some(vec![path]),
                                    }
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
                if let Some(tweaks) = &mut self.options.tweaks {
                    if index < tweaks.len() {
                        tweaks.remove(index);
                    }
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
            _ => Task::none(),
        }
    }

    pub fn view(&self, has_device: bool, device_name: Option<String>) -> Element<'_, Message> {
        let Some(pkg) = &self.selected_package else {
            return self.view_no_package();
        };

        let content = scrollable(
            column![
                self.view_app_section(pkg),
                self.view_features_section(),
                self.view_advanced_section(),
            ]
            .spacing(appearance::THEME_PADDING)
            .width(Fill),
        );

        column![
            container(content).width(Fill).height(Fill),
            self.view_buttons(has_device, device_name)
        ]
        .spacing(appearance::THEME_PADDING)
        .into()
    }

    fn view_no_package(&self) -> Element<'_, Message> {
        column![
            text(t!("options_no_package")).size(32),
            text(t!("options_go_back_and_get_package")).size(16),
        ]
        .spacing(appearance::THEME_PADDING)
        .align_x(Center)
        .into()
    }

    fn view_app_section(&self, pkg: &Package) -> Element<'_, Message> {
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
            Err(err) => column![
                bundle_id_field,
                error_text(bundle_id_error_message(err)),
            ]
            .spacing(4)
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

        column![
            components::section_title(t!("options_section_app").to_string()),
            row![
                self.view_custom_icon(),
                container(name_field).width(Fill),
            ]
            .spacing(appearance::THEME_PADDING)
            .align_y(Alignment::Start),
            row![
                container(bundle_id_field).width(Fill),
                container(version_field).width(Fill),
            ]
            .spacing(appearance::THEME_PADDING),
        ]
        .spacing(appearance::THEME_PADDING)
        .width(Fill)
        .into()
    }

    fn view_features_section(&self) -> Element<'_, Message> {
        column![
            components::section_title(t!("options_section_features").to_string()),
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
                self.options.refresh,
                t!("options_auto_refresh"),
                t!("options_helper_auto_refresh"),
                Message::ToggleRefresh,
            ),
        ]
        .spacing(appearance::THEME_PADDING)
        .width(Fill)
        .into()
    }

    fn view_advanced_section(&self) -> Element<'_, Message> {
        let arrow = if self.show_advanced { "▾" } else { "▸" };
        let header = button(text(format!(
            "{arrow} {}",
            t!("options_section_advanced")
        )))
        .on_press(Message::ToggleAdvanced)
        .style(appearance::s_button)
        .width(Fill);

        let mut section = column![header]
            .spacing(appearance::THEME_PADDING)
            .width(Fill);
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
            self.view_entitlements(),
            components::field(t!("options_tweaks").to_string(), None, self.view_tweaks()),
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
            .spacing(8),
        ]
        .spacing(appearance::THEME_PADDING)
        .width(Fill)
        .into()
    }

    fn view_buttons(&self, has_device: bool, device_name: Option<String>) -> Element<'_, Message> {
        let pkg_id = self
            .selected_package
            .as_ref()
            .and_then(|p| p.get_bundle_identifier())
            .unwrap_or_default();
        let effective_id = self.options.custom_identifier.as_deref().unwrap_or(&pkg_id);
        let bundle_id_valid = validate_bundle_id(effective_id).is_ok();

        let (button_enabled, button_label) = match self.options.install_mode {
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
        } else if matches!(self.options.install_mode, SignerInstallMode::Install) && !has_device {
            Some(t!("options_reason_no_device"))
        } else if !bundle_id_valid {
            Some(t!("options_reason_bundle_id"))
        } else {
            None
        };

        let mut content = column![].spacing(4).width(Fill);
        if let Some(reason) = reason {
            content = content.push(muted_text(reason));
        }
        content = content.push(
            row![
                button(appearance::icon_text(
                    appearance::CHEVRON_BACK,
                    t!("back"),
                    None
                ))
                .on_press(Message::Back)
                .style(appearance::s_button)
                .width(Fill),
                button(appearance::icon_text(
                    appearance::DOWNLOAD,
                    button_label,
                    None
                ))
                .on_press_maybe(button_enabled.then_some(Message::RequestInstallation))
                .style(appearance::p_button)
                .width(Fill),
            ]
            .spacing(appearance::THEME_PADDING),
        );

        container(content).width(Fill).into()
    }

    fn view_entitlements(&self) -> Element<'_, Message> {
        if !self.options.embedding.single_profile {
            return muted_text(t!("options_entitlements_requires_main_only"));
        }

        let ent_name = self
            .options
            .custom_entitlements
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_string);

        let name_element: Element<'_, Message> = match &ent_name {
            Some(name) => text(name.clone())
                .font(appearance::mono_font())
                .size(appearance::THEME_FONT_SIZE_SMALL)
                .width(Fill)
                .into(),
            None => muted_text(t!("options_no_entitlements")),
        };

        let mut controls = row![
            name_element,
            button(text(t!("options_choose")))
                .on_press(Message::SetCustomEntitlements)
                .style(appearance::s_button),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if ent_name.is_some() {
            controls = controls.push(
                button(text(t!("options_remove")))
                    .on_press(Message::ClearCustomEntitlements)
                    .style(appearance::s_button),
            );
        }

        controls.width(Fill).into()
    }

    fn view_custom_icon(&self) -> Element<'_, Message> {
        const ICON_SIZE: f32 = 64.0;

        let handle = self
            .custom_icon_handle
            .as_ref()
            .or(self.package_icon_handle.as_ref());

        let preview: Element<'_, Message> = if let Some(handle) = handle {
            container(image(handle.clone()).width(ICON_SIZE).height(ICON_SIZE))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .align_x(Center)
                .align_y(Center)
                .into()
        } else {
            container(
                text(t!("options_no_icon"))
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.palette().text.scale_alpha(0.7)),
                    }),
            )
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .align_x(Center)
            .align_y(Center)
            .into()
        };

        let tile = button(preview)
            .on_press(Message::SetCustomIcon)
            .style(appearance::s_button)
            .padding(0);

        let mut captions = row![button(
            text(t!("options_change_icon")).size(appearance::THEME_FONT_SIZE_SMALL)
        )
        .on_press(Message::SetCustomIcon)
        .style(button::text)]
        .spacing(8);

        if self.custom_icon_path.is_some() {
            captions = captions.push(
                button(text(t!("options_reset_icon")).size(appearance::THEME_FONT_SIZE_SMALL))
                    .on_press(Message::ClearCustomIcon)
                    .style(button::text),
            );
        }

        column![tile, captions].spacing(4).into()
    }

    fn view_tweaks(&self) -> Element<'_, Message> {
        let empty_state = || {
            text(t!("options_no_tweaks"))
                .size(appearance::THEME_FONT_SIZE_SMALL)
                .into()
        };

        let Some(tweaks) = self.options.tweaks.as_ref() else {
            return empty_state();
        };

        if tweaks.is_empty() {
            return empty_state();
        }

        let mut tweak_list = column![].spacing(4);

        for (i, tweak) in tweaks.iter().enumerate() {
            let tweak_row = row![
                text(tweak.file_name().and_then(|n| n.to_str()).unwrap_or("???"))
                    .font(appearance::mono_font())
                    .size(appearance::THEME_FONT_SIZE_SMALL)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                button(appearance::icon(appearance::MINUS))
                    .on_press(Message::RemoveTweak(i))
                    .style(appearance::s_button)
                    .padding(6)
            ]
            .spacing(8)
            .align_y(Alignment::Start);

            tweak_list = tweak_list.push(tweak_row);
        }

        // Plain column: the page scrollable already provides scrolling.
        tweak_list.into()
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

/// Error text in the palette danger color (0xe78a8a).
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

fn icon_handle_from_bytes(data: &[u8]) -> Option<image::Handle> {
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

    for (pixel, coverage) in pixels.chunks_exact_mut(4).zip(mask.data()) {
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

    let (x, y) = tr(IOS_ICON_EDGE, 0.0);
    path.line_to(x, y);
    let (x1, y1) = tr(IOS_ICON_CTRL_EDGE, 0.0);
    let (x2, y2) = tr(IOS_ICON_CTRL_SHOULDER, 0.0);
    let (x, y) = tr(IOS_ICON_SHOULDER, IOS_ICON_KNEE);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = tr(IOS_ICON_CTRL_CURVE_OUTER, IOS_ICON_CTRL_CURVE_INNER);
    let (x2, y2) = tr(IOS_ICON_CTRL_CURVE_INNER, IOS_ICON_CTRL_CURVE_OUTER);
    let (x, y) = tr(IOS_ICON_KNEE, IOS_ICON_SHOULDER);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = tr(0.0, IOS_ICON_CTRL_SHOULDER);
    let (x2, y2) = tr(0.0, IOS_ICON_CTRL_EDGE);
    let (x, y) = tr(0.0, IOS_ICON_EDGE);
    path.cubic_to(x1, y1, x2, y2, x, y);

    let (x, y) = br(0.0, IOS_ICON_EDGE);
    path.line_to(x, y);
    let (x1, y1) = br(IOS_ICON_CTRL_EDGE, 0.0);
    let (x2, y2) = br(IOS_ICON_CTRL_SHOULDER, 0.0);
    let (x, y) = br(IOS_ICON_SHOULDER, IOS_ICON_KNEE);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = br(IOS_ICON_CTRL_CURVE_OUTER, IOS_ICON_CTRL_CURVE_INNER);
    let (x2, y2) = br(IOS_ICON_CTRL_CURVE_INNER, IOS_ICON_CTRL_CURVE_OUTER);
    let (x, y) = br(IOS_ICON_KNEE, IOS_ICON_SHOULDER);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = br(IOS_ICON_CTRL_SHOULDER, 0.0);
    let (x2, y2) = br(IOS_ICON_CTRL_EDGE, 0.0);
    let (x, y) = br(IOS_ICON_EDGE, 0.0);
    path.cubic_to(x1, y1, x2, y2, x, y);

    let (x, y) = bl(IOS_ICON_EDGE, 0.0);
    path.line_to(x, y);
    let (x1, y1) = bl(IOS_ICON_CTRL_EDGE, 0.0);
    let (x2, y2) = bl(IOS_ICON_CTRL_SHOULDER, 0.0);
    let (x, y) = bl(IOS_ICON_SHOULDER, IOS_ICON_KNEE);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = bl(IOS_ICON_CTRL_CURVE_OUTER, IOS_ICON_CTRL_CURVE_INNER);
    let (x2, y2) = bl(IOS_ICON_CTRL_CURVE_INNER, IOS_ICON_CTRL_CURVE_OUTER);
    let (x, y) = bl(IOS_ICON_KNEE, IOS_ICON_SHOULDER);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = bl(0.0, IOS_ICON_CTRL_SHOULDER);
    let (x2, y2) = bl(0.0, IOS_ICON_CTRL_EDGE);
    let (x, y) = bl(IOS_ICON_EDGE, 0.0);
    path.cubic_to(x1, y1, x2, y2, x, y);

    let (x, y) = tl(0.0, IOS_ICON_EDGE);
    path.line_to(x, y);
    let (x1, y1) = tl(IOS_ICON_CTRL_EDGE, 0.0);
    let (x2, y2) = tl(IOS_ICON_CTRL_SHOULDER, 0.0);
    let (x, y) = tl(IOS_ICON_SHOULDER, IOS_ICON_KNEE);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = tl(IOS_ICON_CTRL_CURVE_OUTER, IOS_ICON_CTRL_CURVE_INNER);
    let (x2, y2) = tl(IOS_ICON_CTRL_CURVE_INNER, IOS_ICON_CTRL_CURVE_OUTER);
    let (x, y) = tl(IOS_ICON_KNEE, IOS_ICON_SHOULDER);
    path.cubic_to(x1, y1, x2, y2, x, y);
    let (x1, y1) = tl(0.0, IOS_ICON_CTRL_SHOULDER);
    let (x2, y2) = tl(0.0, IOS_ICON_CTRL_EDGE);
    let (x, y) = tl(IOS_ICON_EDGE, 0.0);
    path.cubic_to(x1, y1, x2, y2, x, y);

    path.close();
    path.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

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
