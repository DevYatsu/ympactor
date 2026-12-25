//! The "App IDs and certificates" section of the settings screen.

use std::collections::HashSet;

use iced::widget::{button, column, container, row, text};
use iced::{Element, Fill, Theme};
use rust_i18n::t;

use super::components;
use super::install_error;
use super::settings::Message;
use crate::appearance;
use crate::signing_assets::{AppIdInfo, Removal, SigningAssets, by_app};

const ARROW_WIDTH: f32 = 12.0;

#[derive(Debug, Default)]
pub struct AssetsState {
    pub assets: Option<SigningAssets>,
    pub error: Option<String>,
    pub loading: bool,
    /// Identifiers of the apps whose extensions are shown.
    expanded: HashSet<String>,
}

impl AssetsState {
    pub fn finish(&mut self, result: Result<SigningAssets, String>) {
        self.loading = false;
        match result {
            Ok(assets) => {
                self.assets = Some(assets);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn toggle_extensions(&mut self, identifier: String) {
        if !self.expanded.remove(&identifier) {
            self.expanded.insert(identifier);
        }
    }
}

/// `apps_signed_with` counts the refreshed apps that use a certificate.
pub fn view<'a>(
    state: &'a AssetsState,
    has_account: bool,
    apps_signed_with: impl Fn(&str) -> usize,
) -> Element<'a, Message> {
    let load_btn = button(text(if state.loading {
        t!("utilities_loading")
    } else if state.assets.is_some() {
        t!("assets_reload")
    } else {
        t!("assets_load")
    }))
    .on_press_maybe((has_account && !state.loading).then_some(Message::LoadAssets))
    .style(appearance::s_button);

    let mut content = column![components::list_row(
        None,
        match &state.assets {
            Some(assets) => assets.team_name.clone(),
            None => t!("assets_title").to_string(),
        },
        Some(t!("assets_helper").to_string()),
        Some(load_btn.into()),
    )]
    .spacing(appearance::SPACE_M);

    if let Some(error) = &state.error {
        content = content
            .push(components::copyable_error(
                error.clone(),
                appearance::FONT_CAPTION,
            ))
            .push(install_error::fix_button(error, Message::Fix));
    }

    if let Some(assets) = &state.assets {
        let app_ids_title = match assets.quota {
            Some((available, max)) => {
                t!("assets_app_ids_quota", available = available, max = max).to_string()
            }
            None => t!("assets_app_ids").to_string(),
        };
        content = content.push(caption(app_ids_title));
        if assets.is_free {
            content = content.push(caption(t!("assets_free_hint").to_string()));
        }
        let rows = by_app(&assets.app_ids).into_iter().map(|(app, extensions)| {
            if extensions.is_empty() {
                return app_id_row(app, state.loading);
            }
            let expanded = state.expanded.contains(&app.identifier);
            let count = t!("assets_extensions", count = extensions.len());
            let toggle = button(components::list_row(
                Some(text(if expanded { "⌄" } else { "›" }).width(ARROW_WIDTH).into()),
                app.name.clone(),
                Some(format!("{} · {count}", app_id_subtitle(app))),
                None,
            ))
            .padding(0)
            .width(Fill)
            .on_press(Message::ToggleExtensions(app.identifier.clone()))
            .style(button::text);

            let mut group = column![
                row![toggle, delete_app_id_btn(app, state.loading)]
                    .spacing(appearance::SPACE_M)
                    .align_y(iced::Alignment::Center)
            ]
            .spacing(appearance::SPACE_S);
            if expanded {
                let rows = extensions.iter().map(|app| app_id_row(app, state.loading));
                group = group.push(
                    container(components::list(rows.collect()))
                        .padding(iced::Padding::ZERO.left(ARROW_WIDTH + 2.0 * appearance::SPACE_M)),
                );
            }
            group.into()
        });
        content = content.push(components::list(rows.collect()));

        content = content.push(caption(t!("assets_certificates").to_string()));
        let rows = assets.certificates.iter().map(|cert| {
            let mut parts = vec![expires_on(cert.expires_at)];
            parts.extend(cert.machine_name.clone());
            let used_by = apps_signed_with(&cert.serial_number);
            if used_by > 0 {
                parts.push(t!("assets_certificate_used", count = used_by).to_string());
            }
            let revoke = remove_btn(
                t!("assets_revoke").to_string(),
                (!state.loading).then(|| {
                    Message::RemoveAsset(Removal::Certificate {
                        serial_number: cert.serial_number.clone(),
                        name: cert.name.clone(),
                    })
                }),
            );
            components::list_row(None, cert.name.clone(), Some(parts.join(" · ")), Some(revoke))
        });
        content = content.push(components::list(rows.collect()));
    }

    components::section(
        t!("assets_title").to_string(),
        components::card(content.into()),
    )
}

pub(super) fn expires_on(date: chrono::DateTime<chrono::Utc>) -> String {
    t!("assets_expires_on", date = date.format("%Y-%m-%d").to_string()).to_string()
}

fn caption<'a>(content: String) -> Element<'a, Message> {
    text(content)
        .size(appearance::FONT_CAPTION)
        .style(|theme: &Theme| text::Style {
            color: Some(appearance::muted_text(theme)),
        })
        .into()
}

fn app_id_subtitle(app: &AppIdInfo) -> String {
    match app.expires_at {
        Some(expires_at) => format!("{} · {}", app.identifier, expires_on(expires_at)),
        None => app.identifier.clone(),
    }
}

fn app_id_row<'a>(app: &AppIdInfo, loading: bool) -> Element<'a, Message> {
    components::list_row(
        None,
        app.name.clone(),
        Some(app_id_subtitle(app)),
        Some(delete_app_id_btn(app, loading)),
    )
}

fn delete_app_id_btn<'a>(app: &AppIdInfo, loading: bool) -> Element<'a, Message> {
    remove_btn(
        t!("assets_delete").to_string(),
        (!loading).then(|| {
            Message::RemoveAsset(Removal::AppId {
                id: app.id.clone(),
                identifier: app.identifier.clone(),
            })
        }),
    )
}

fn remove_btn<'a>(action: String, on_press: Option<Message>) -> Element<'a, Message> {
    button(text(action))
        .on_press_maybe(on_press)
        .style(appearance::d_button)
        .into()
}
