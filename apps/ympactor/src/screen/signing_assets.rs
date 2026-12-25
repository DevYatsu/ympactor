//! The "App IDs and certificates" section of the settings screen.

use iced::widget::{button, column, text};
use iced::{Element, Theme};
use rust_i18n::t;

use super::components;
use super::install_error;
use super::settings::Message;
use crate::appearance;
use crate::signing_assets::{Removal, SigningAssets};

#[derive(Debug, Default)]
pub struct AssetsState {
    pub assets: Option<SigningAssets>,
    pub error: Option<String>,
    pub loading: bool,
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
        let rows = assets.app_ids.iter().map(|app| {
            let mut subtitle = app.identifier.clone();
            if let Some(expires_at) = app.expires_at {
                subtitle.push_str(" · ");
                subtitle.push_str(&expires_on(expires_at));
            }
            removable_row(
                app.name.clone(),
                subtitle,
                t!("assets_delete").to_string(),
                (!state.loading).then(|| {
                    Message::RemoveAsset(Removal::AppId {
                        id: app.id.clone(),
                        identifier: app.identifier.clone(),
                    })
                }),
            )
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
            removable_row(
                cert.name.clone(),
                parts.join(" · "),
                t!("assets_revoke").to_string(),
                (!state.loading).then(|| {
                    Message::RemoveAsset(Removal::Certificate {
                        serial_number: cert.serial_number.clone(),
                        name: cert.name.clone(),
                    })
                }),
            )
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

fn removable_row<'a>(
    title: String,
    subtitle: String,
    action: String,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    components::list_row(
        None,
        title,
        Some(subtitle),
        Some(
            button(text(action))
                .on_press_maybe(on_press)
                .style(appearance::d_button)
                .into(),
        ),
    )
}
