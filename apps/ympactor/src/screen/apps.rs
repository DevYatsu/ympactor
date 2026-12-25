use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use iced::widget::{button, column, container, image, row, text};
use iced::{Alignment, Element, Length, Task, Theme};
use plume_store::{AccountStore, RefreshApp, RefreshDevice};
use rust_i18n::t;

use crate::appearance;
use crate::refresh::Refreshing;
use crate::screen::{components, install_error, scene};

/// Status of a refresh app, computed from its fields at a given moment. The list shows the
/// apps in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AppStatus {
    Expired,
    RefreshFailed,
    ExpiresSoon,
    Active,
    Paused,
}

/// Compute an app's status. Priority: Paused > Expired > RefreshFailed > ExpiresSoon > Active.
pub fn app_status(app: &RefreshApp, now: DateTime<Utc>) -> AppStatus {
    if !app.enabled {
        return AppStatus::Paused;
    }
    if let Some(expires_at) = app.expires_at
        && expires_at < now {
            return AppStatus::Expired;
        }
    if app.failure_count > 0 {
        return AppStatus::RefreshFailed;
    }
    if let Some(expires_at) = app.expires_at
        && expires_at <= now + chrono::Duration::hours(48) {
            return AppStatus::ExpiresSoon;
        }
    AppStatus::Active
}

/// The segments of an app's life that are left, and how many there are: the 7 days that a free
/// Apple ID gives, or the 12 months of a paid account.
fn life_left(left: chrono::Duration, is_free: bool) -> (i64, i64) {
    let (segment, count) = match is_free {
        true => (chrono::Duration::days(1), 7),
        false => (chrono::Duration::days(365) / 12, 12),
    };
    let started = (left.num_seconds() as f64 / segment.num_seconds() as f64).ceil() as i64;
    (started.clamp(0, count), count)
}

/// One segment per day or month, filled while it is left.
fn life_bar<'a>(
    (left, count): (i64, i64),
    color: fn(&Theme) -> iced::Color,
) -> Element<'a, Message> {
    let segments = (0..count).map(|segment| {
        container(text(""))
            .width(Length::Fill)
            .height(6)
            .style(move |theme: &Theme| container::Style {
                background: Some(if segment < left {
                    color(theme).into()
                } else {
                    theme.seed().text.scale_alpha(0.12).into()
                }),
                border: iced::border::rounded(3),
                ..Default::default()
            })
            .into()
    });
    row(segments).spacing(3).into()
}

/// A device keeps at most this many apps signed with free Apple IDs.
const FREE_APPS: usize = 3;

/// Free signatures last 7 days, those of a paid account a year. A signature that was never
/// refreshed is only known by the time it has left.
fn is_free(app: &RefreshApp, now: DateTime<Utc>) -> bool {
    app.expires_at.is_none_or(|expires_at| {
        expires_at - app.last_refreshed.unwrap_or(now) <= chrono::Duration::days(8)
    })
}

fn is_over_free_limit(device: &RefreshDevice, now: DateTime<Utc>) -> bool {
    let free = device.apps.iter().filter(|app| app.enabled && is_free(app, now));
    free.count() > FREE_APPS
}

/// What needs the user comes first, and what is not on the device last.
fn apps_in_order(device: &RefreshDevice, now: DateTime<Utc>) -> Vec<&RefreshApp> {
    let mut apps: Vec<_> = device.all_apps().collect();
    apps.sort_by_cached_key(|app| {
        let name = app.display_name().to_lowercase();
        (device.is_removed(app), app_status(app, now), name)
    });
    apps
}

/// Format a duration as a compact string like "3d 4h 12m" or "2h 15m".
/// Zero and sub-minute durations return "0m".
pub fn format_duration(d: chrono::Duration) -> String {
    let total_seconds = d.num_seconds();
    let negative = total_seconds < 0;
    let abs = total_seconds.abs();
    let days = abs / 86_400;
    let hours = (abs % 86_400) / 3_600;
    let minutes = (abs % 3_600) / 60;

    let mut parts: Vec<String> = Vec::new();
    if days > 0 {
        parts.push(t!("duration_days", count = days).to_string());
    }
    if hours > 0 {
        parts.push(t!("duration_hours", count = hours).to_string());
    }
    if minutes > 0 {
        parts.push(t!("duration_minutes", count = minutes).to_string());
    }
    if parts.is_empty() {
        parts.push(t!("duration_minutes", count = 0).to_string());
    }

    // No-break spaces, so that a line never ends between a number and its unit.
    let s = parts.join(" ").replace(' ', "\u{a0}");
    if negative { format!("-{}", s) } else { s }
}

/// Count of the apps that show a problem in the list. Used for the sidebar nav badge.
pub fn attention_count(store: &AccountStore, now: DateTime<Utc>) -> u32 {
    store
        .refreshes()
        .values()
        .flat_map(|d| d.apps.iter())
        .filter(|app| !matches!(app_status(app, now), AppStatus::Paused | AppStatus::Active))
        .count() as u32
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Periodic tick: the root reloads the store from disk.
    Tick,
    /// Toggle the "show error" expansion for an app (local state only).
    ToggleError(String),
    /// Show or hide the details and the rarer actions of an app (local state only).
    ToggleMore(String),
    /// Ask the root to refresh this app now.
    RefreshNow { udid: String, app_path: String },
    /// Ask the root to refresh every app on the connected devices.
    RefreshAll,
    ToggleHistory,
    /// Ask the root to install a newer package over this app.
    Update { udid: String, app_path: String },
    /// Ask the root to forget this app (triggers confirmation).
    Forget { udid: String, app_path: String },
    /// Ask the root to toggle the enabled state (needs store access).
    ToggleEnabled {
        udid: String,
        app_path: String,
        enabled: bool,
    },
    /// Ask the root to enable launch at login.
    EnableAutoStart,
    /// Ask the root to fix what made a refresh fail.
    Fix(install_error::Fix),
    /// Navigate to the Install screen.
    NavigateToInstall,
}

#[derive(Debug, Clone, Default)]
pub struct AppsScreen {
    /// Keys ("udid|path") of apps whose last error is expanded.
    expanded_errors: HashSet<String>,
    /// Keys ("udid|path") of apps whose rarer actions are shown.
    open_apps: HashSet<String>,
    /// Decoded, rounded icon handles per app bundle path; `None` means the
    /// icon is missing or undecodable, so the row shows a placeholder.
    icon_handles: HashMap<PathBuf, Option<image::Handle>>,
    show_history: bool,
}

impl AppsScreen {
    pub fn new(store: Option<&AccountStore>) -> Self {
        let mut screen = Self::default();
        screen.refresh_icons(store);
        screen
    }

    /// Decodes icons for app bundle paths not yet cached and prunes entries of
    /// apps that no longer exist. Called when the screen is created and when
    /// the root reloads the store; decoding a few PNGs synchronously is fine.
    pub fn refresh_icons(&mut self, store: Option<&AccountStore>) {
        let Some(store) = store else { return };
        let paths: HashSet<PathBuf> = store
            .refreshes()
            .values()
            .flat_map(|d| d.all_apps().map(|a| a.path.clone()))
            .collect();
        self.icon_handles.retain(|path, _| paths.contains(path));
        for path in paths {
            self.icon_handles.entry(path.clone()).or_insert_with(|| {
                
                plume_utils::bundle_icon_png(&path)
                    .and_then(|bytes| super::package::icon_handle_from_bytes(&bytes))
            });
        }
    }
    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ToggleError(key) => {
                if !self.expanded_errors.remove(&key) {
                    self.expanded_errors.insert(key);
                }
                Task::none()
            }
            Message::ToggleMore(key) => {
                if !self.open_apps.remove(&key) {
                    self.open_apps.insert(key);
                }
                Task::none()
            }
            Message::ToggleHistory => {
                self.show_history = !self.show_history;
                Task::none()
            }
            // All other messages are intercepted by the root handler in mod.rs.
            _ => Task::none(),
        }
    }

    pub fn view(
        &self,
        store: Option<&AccountStore>,
        connected_udids: &[String],
        refreshing: &[Refreshing],
    ) -> Element<'_, Message> {
        let now = Utc::now();

        let total_apps: usize = store
            .map(|s| s.refreshes().values().map(|d| d.all_apps().count()).sum())
            .unwrap_or(0);

        if total_apps == 0 {
            return components::page_empty(t!("apps_title").to_string(), None, self.empty_view());
        }

        let subtitle = Some(match store.map_or(0, |store| attention_count(store, now)) {
            0 => t!("apps_all_good").to_string(),
            count => t!("apps_need_attention", count = count).to_string(),
        });

        let mut body: Vec<Element<'_, Message>> = Vec::new();

        // Launch-at-login nudge: shown when at least one app is enabled and auto-start is off.
        let has_enabled = store
            .map(|s| {
                s.refreshes()
                    .values()
                    .any(|d| d.apps.iter().any(|a| a.enabled))
            })
            .unwrap_or(false);
        if has_enabled && !crate::startup::auto_start_enabled() {
            body.push(self.auto_start_card());
        }

        if store.is_some_and(|s| s.refreshes().values().any(|d| is_over_free_limit(d, now))) {
            body.push(self.free_limit_warning());
        }

        // One section per device, connected first then by name.
        if let Some(store) = store {
            let mut devices: Vec<&RefreshDevice> = store.refreshes().values().collect();
            devices.sort_by(|a, b| {
                let a_conn = connected_udids.contains(&a.udid);
                let b_conn = connected_udids.contains(&b.udid);
                b_conn.cmp(&a_conn).then(a.name.cmp(&b.name))
            });
            for device in devices {
                if device.is_empty() {
                    continue;
                }
                body.push(self.device_section(device, connected_udids, refreshing, now));
            }
            if !store.refresh_history().is_empty() {
                body.push(self.history_section(store.refresh_history(), now));
            }
        }

        components::page(
            t!("apps_title").to_string(),
            subtitle,
            vec![
                button(text(t!("refresh_all")))
                    .on_press(Message::RefreshAll)
                    .style(appearance::s_button)
                    .into(),
            ],
            column(body).spacing(appearance::SPACE_L).into(),
        )
    }

    fn history_section(
        &self,
        history: &[plume_store::RefreshRecord],
        now: DateTime<Utc>,
    ) -> Element<'_, Message> {
        let records = self.show_history.then(|| {
            let rows = history.iter().map(|record| {
                let time = t!("apps_history_ago", time = format_duration(now - record.at));
                let mut subtitle = format!("{} · {time}", record.device);
                if let Some(error) = &record.error {
                    subtitle = format!("{subtitle} · {error}");
                }
                let (kind, label) = match &record.error {
                    None => (components::StatusKind::Ok, t!("apps_history_ok")),
                    Some(_) => (
                        components::StatusKind::Danger,
                        t!("apps_status_refresh_failed"),
                    ),
                };
                components::list_row(
                    None,
                    record.app.clone(),
                    Some(subtitle),
                    Some(components::status_pill(kind, label.to_string())),
                )
            });
            components::card(components::list(rows.collect()))
        });
        components::fold(
            t!("apps_history").to_string(),
            None,
            Message::ToggleHistory,
            records,
        )
    }

    fn empty_view(&self) -> Element<'_, Message> {
        let install_btn = button(text(t!("apps_install_an_app")))
            .on_press(Message::NavigateToInstall)
            .style(appearance::p_button);

        components::empty_state(
            scene::view(0.0, false),
            t!("apps_empty_title").to_string(),
            t!("apps_empty_body").to_string(),
            Some(install_btn.into()),
        )
    }

    fn auto_start_card(&self) -> Element<'_, Message> {
        let enable_btn = button(text(t!("apps_enable_launch_at_login")))
            .on_press(Message::EnableAutoStart)
            .style(appearance::p_button);

        components::card(
            row![
                // Fill lets the button keep its natural width; the prompt wraps instead.
                text(t!("apps_launch_at_login_prompt")).width(Length::Fill),
                enable_btn,
            ]
            .spacing(appearance::SPACE_M)
            .align_y(Alignment::Center)
            .into(),
        )
    }

    fn free_limit_warning(&self) -> Element<'_, Message> {
        components::card(
            text(t!("apps_free_limit_warning"))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.seed().warning),
                })
                .into(),
        )
    }

    fn device_section(
        &self,
        device: &RefreshDevice,
        connected_udids: &[String],
        refreshing: &[Refreshing],
        now: DateTime<Utc>,
    ) -> Element<'_, Message> {
        let connected = connected_udids.contains(&device.udid);

        let pill = components::status_pill(
            if connected {
                components::StatusKind::Ok
            } else {
                components::StatusKind::Neutral
            },
            if connected {
                t!("apps_connected").to_string()
            } else {
                t!("apps_not_connected").to_string()
            },
        );

        let header = row![
            text(device.name.clone())
                .font(appearance::bold_font())
                .size(appearance::FONT_SUBHEAD),
            pill,
        ]
        .push((!connected).then(|| {
            text(t!("apps_connect_to_refresh"))
                .size(appearance::FONT_CAPTION)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                })
        }))
        .spacing(appearance::SPACE_S)
        .align_y(Alignment::Center)
        .wrap();

        let rows: Vec<Element<'_, Message>> = apps_in_order(device, now)
            .into_iter()
            .map(|app| {
                let refresh = refreshing
                    .iter()
                    .find(|r| r.udid == device.udid && r.path == app.path);
                self.app_row(device, app, connected, refresh, now)
            })
            .collect();

        column![header, components::card(components::list(rows)),]
            .spacing(appearance::SPACE_S)
            .into()
    }

    fn app_row(
        &self,
        device: &RefreshDevice,
        app: &RefreshApp,
        connected: bool,
        refresh: Option<&Refreshing>,
        now: DateTime<Utc>,
    ) -> Element<'_, Message> {
        let udid = device.udid.as_str();
        let is_removed = device.is_removed(app);
        let app_key = format!("{}|{}", udid, app.path.display());
        let status = app_status(app, now);
        let is_expanded = self.expanded_errors.contains(&app_key);

        let title = app
            .name
            .clone()
            .or_else(|| app.bundle_id.clone())
            .unwrap_or_else(|| t!("apps_app_fallback").to_string());

        let icon = components::app_icon(
            self.icon_handles.get(&app.path).and_then(Option::as_ref),
            &title,
            40.0,
        );

        // The dates of an app that was removed mean nothing until it is installed again.
        let expires_at = app.expires_at.filter(|_| !is_removed);
        let mut info_parts: Vec<String> = Vec::new();
        if let Some(expires_at) = expires_at {
            let diff = expires_at - now;
            if diff.num_seconds() >= 0 {
                info_parts.push(t!("apps_expires_in", time = format_duration(diff)).to_string());
            } else {
                info_parts.push(t!("apps_expired_ago", time = format_duration(-diff)).to_string());
            }
        }
        if is_removed {
            info_parts.push(t!("apps_removed_hint").to_string());
        } else if !app.enabled {
            info_parts.push(t!("apps_refreshing_paused").to_string());
        } else {
            let diff = app.next_refresh() - now;
            if diff.num_seconds() > 0 {
                info_parts
                    .push(t!("apps_next_refresh_in", time = format_duration(diff)).to_string());
            } else if connected {
                info_parts.push(t!("apps_refresh_due").to_string());
            }
        }
        // An app that is fine says so with its bar alone.
        let pill = match status {
            _ if refresh.is_some_and(|r| r.step.is_none()) => {
                Some((components::StatusKind::Info, t!("queue_waiting").to_string()))
            }
            _ if refresh.is_some() => Some((
                components::StatusKind::Info,
                format!("{}%", refresh.map_or(0, |r| r.percent)),
            )),
            _ if is_removed => Some((
                components::StatusKind::Neutral,
                t!("apps_status_removed").to_string(),
            )),
            AppStatus::Paused => Some((
                components::StatusKind::Neutral,
                t!("apps_status_paused").to_string(),
            )),
            AppStatus::Expired => Some((
                components::StatusKind::Danger,
                t!("apps_status_expired").to_string(),
            )),
            AppStatus::RefreshFailed => Some((
                components::StatusKind::Danger,
                t!("apps_status_refresh_failed").to_string(),
            )),
            AppStatus::ExpiresSoon => Some((
                components::StatusKind::Warning,
                t!("apps_status_expires_soon").to_string(),
            )),
            AppStatus::Active => None,
        };

        let app_path = app.path.display().to_string();
        let fix = app
            .last_error
            .as_ref()
            .and_then(|error| install_error::fix_button(error, Message::Fix));
        let is_needed = !is_removed
            && fix.is_none()
            && !matches!(status, AppStatus::Active | AppStatus::Paused);
        // The device says itself that it has to be connected first, and the pill of the app
        // that its refresh runs.
        let refresh_btn = (connected && refresh.is_none()).then(|| {
            button(text(if is_removed {
                t!("apps_reinstall")
            } else {
                t!("apps_refresh_now")
            }))
            .on_press(Message::RefreshNow {
                udid: udid.to_string(),
                app_path: app_path.clone(),
            })
            .style(if is_needed { appearance::p_button } else { appearance::s_button })
        });

        let is_open = self.open_apps.contains(&app_key);
        let more_btn = button(components::disclosure(t!("apps_more").to_string(), is_open))
            .on_press(Message::ToggleMore(app_key.clone()))
            .style(iced::widget::button::text);

        let muted = |theme: &Theme| text::Style {
            color: Some(appearance::muted_text(theme)),
        };

        let mut title_row = row![text(title).font(appearance::bold_font())]
            .spacing(appearance::SPACE_S)
            .align_y(Alignment::Center);
        if let Some((kind, label)) = pill {
            title_row = title_row.push(components::status_pill(kind, label));
        }
        let mut details = column![title_row.wrap()].spacing(appearance::SPACE_S);
        if let Some(expires_at) = expires_at {
            let color = match status {
                AppStatus::Paused => appearance::muted_text,
                AppStatus::Expired | AppStatus::RefreshFailed => |t: &Theme| t.seed().danger,
                AppStatus::ExpiresSoon => |t: &Theme| t.seed().warning,
                AppStatus::Active => |t: &Theme| t.seed().success,
            };
            let left = life_left(expires_at - now, is_free(app, now));
            details = details.push(life_bar(left, color));
        }
        details = details.push(
            text(info_parts.join(" · "))
                .size(appearance::FONT_CAPTION)
                .style(muted),
        );

        if let Some(error) = &app.last_error {
            let toggle_label = if is_expanded {
                t!("apps_hide_error").to_string()
            } else {
                t!("apps_show_error").to_string()
            };
            details = details.push(
                button(text(toggle_label).size(appearance::FONT_CAPTION))
                    .padding(0)
                    .on_press(Message::ToggleError(app_key.clone()))
                    .style(iced::widget::button::text),
            );
            if is_expanded {
                details = details.push(components::copyable_error(
                    error.clone(),
                    appearance::FONT_CAPTION,
                ));
            }
            details = details.push(fix);
        }

        let mut col = column![
            row![icon, details.width(Length::Fill), refresh_btn, more_btn]
                .spacing(appearance::SPACE_M)
                .align_y(Alignment::Center)
        ]
        .spacing(appearance::SPACE_M);

        if is_open {
            let toggle_btn = button(text(if app.enabled {
                t!("apps_pause").to_string()
            } else {
                t!("apps_resume").to_string()
            }))
            .on_press(Message::ToggleEnabled {
                udid: udid.to_string(),
                app_path: app_path.clone(),
                enabled: !app.enabled,
            })
            .style(appearance::s_button);

            let update_btn = connected.then(|| {
                button(text(t!("apps_update")))
                    .on_press(Message::Update {
                        udid: udid.to_string(),
                        app_path: app_path.clone(),
                    })
                    .style(appearance::s_button)
            });

            let remove_btn = button(text(if is_removed {
                t!("apps_remove")
            } else {
                t!("apps_stop_refreshing")
            }))
                .on_press(Message::Forget {
                    udid: udid.to_string(),
                    app_path,
                })
                .style(appearance::q_button);

            col = col.push(
                column![
                    text(app.bundle_id.clone().unwrap_or_default())
                        .font(appearance::mono_font())
                        .size(appearance::FONT_CAPTION)
                        .style(muted),
                    row![update_btn]
                        .push((!is_removed).then_some(toggle_btn))
                        .push(remove_btn)
                        .spacing(appearance::SPACE_S)
                        .wrap(),
                ]
                .spacing(appearance::SPACE_S)
                // Under the name of the app.
                .padding(iced::Padding::ZERO.left(40.0 + appearance::SPACE_M)),
            );
        }

        col.padding(iced::Padding::ZERO.vertical(appearance::SPACE_XS))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_app(
        enabled: bool,
        expires_at: Option<DateTime<Utc>>,
        failure_count: u32,
    ) -> RefreshApp {
        RefreshApp {
            path: PathBuf::from("/tmp/test.app"),
            name: Some("Test App".to_string()),
            bundle_id: Some("com.test.app".to_string()),
            scheduled_refresh: Utc::now(),
            expires_at,
            last_refreshed: None,
            last_error: None,
            failure_count,
            next_attempt: None,
            enabled,
            account: None,
            single_profile: false,
            certificate_serial: None,
            options: None,
        }
    }

    fn format_duration(d: chrono::Duration) -> String {
        super::format_duration(d).replace('\u{a0}', " ")
    }

    #[test]
    fn format_duration_days_hours() {
        assert_eq!(
            format_duration(chrono::Duration::days(3) + chrono::Duration::hours(4)),
            "3d 4h"
        );
        assert_eq!(
            format_duration(chrono::Duration::hours(2) + chrono::Duration::minutes(15)),
            "2h 15m"
        );
        // A fresh signature: without the minutes, it looks like an hour is already gone.
        assert_eq!(
            format_duration(chrono::Duration::days(7) - chrono::Duration::seconds(30)),
            "6d 23h 59m"
        );
        assert_eq!(format_duration(chrono::Duration::minutes(45)), "45m");
        assert_eq!(format_duration(chrono::Duration::seconds(30)), "0m");
        assert_eq!(format_duration(chrono::Duration::zero()), "0m");
    }

    #[test]
    fn life_left_counts_days_or_months() {
        let left = |hours, is_free| life_left(chrono::Duration::hours(hours), is_free);
        assert_eq!(left(24 * 7, true), (7, 7));
        assert_eq!(left(30, true), (2, 7));
        assert_eq!(left(1, true), (1, 7));
        assert_eq!(left(-5, true), (0, 7));
        assert_eq!(left(24 * 365, false), (12, 12));
        assert_eq!(left(24 * 20, false), (1, 12));
    }

    #[test]
    fn what_needs_the_user_is_listed_first() {
        let now = Utc::now();
        let app = |name: &str, hours, failures, enabled| {
            let mut app = make_app(enabled, Some(now + chrono::Duration::hours(hours)), failures);
            app.name = Some(name.to_string());
            app.path = PathBuf::from(format!("/tmp/{name}.app"));
            app
        };
        let device: RefreshDevice = serde_json::from_value(serde_json::json!({
            "udid": "", "name": "", "account": "", "is_mac": false,
            "removed": [app("removed", -1, 0, true)],
            "apps": [app("paused", 90, 0, false), app("fine b", 90, 0, true),
                app("Fine a", 90, 0, true), app("soon", 20, 0, true),
                app("failed", 90, 1, true), app("expired", -1, 0, true)],
        }))
        .unwrap();
        let names = apps_in_order(&device, now).into_iter().map(RefreshApp::display_name);
        assert_eq!(
            names.collect::<Vec<_>>(),
            ["expired", "failed", "soon", "Fine a", "fine b", "paused", "removed"]
        );
    }

    #[test]
    fn format_duration_negative() {
        assert_eq!(format_duration(-chrono::Duration::hours(2)), "-2h");
        assert_eq!(
            format_duration(-(chrono::Duration::days(1) + chrono::Duration::hours(5))),
            "-1d 5h"
        );
    }

    #[test]
    fn only_free_apps_count_towards_the_limit() {
        let now = Utc::now();
        let device = |days: i64, count: usize| {
            let app = make_app(true, Some(now + chrono::Duration::days(days)), 0);
            RefreshDevice {
                apps: vec![app; count],
                ..serde_json::from_value(serde_json::json!({
                    "udid": "", "name": "", "account": "", "is_mac": false, "apps": [],
                }))
                .unwrap()
            }
        };
        assert!(!is_over_free_limit(&device(5, 3), now));
        assert!(is_over_free_limit(&device(5, 4), now));
        assert!(!is_over_free_limit(&device(300, 4), now));

        // Refreshed for a year, and now in its last week.
        let mut paid = device(5, 4);
        for app in &mut paid.apps {
            app.last_refreshed = Some(now - chrono::Duration::days(360));
        }
        assert!(!is_over_free_limit(&paid, now));
    }

    #[test]
    fn the_badge_counts_what_the_list_warns_about() {
        let now = Utc::now();
        let app = |hours, failures, enabled| {
            let mut app = make_app(enabled, Some(now + chrono::Duration::hours(hours)), failures);
            app.path = PathBuf::from(format!("/tmp/{hours}-{failures}-{enabled}.app"));
            app
        };
        let store: AccountStore = serde_json::from_value(serde_json::json!({
            "selected_account": null, "accounts": {},
            "refreshes": {"a": {
                "udid": "a", "name": "", "account": "", "is_mac": false,
                "apps": [app(40, 0, true), app(-1, 0, true), app(90, 1, true),
                    app(90, 0, true), app(-1, 0, false)],
            }},
        }))
        .unwrap();
        assert_eq!(attention_count(&store, now), 3);
    }

    #[test]
    fn status_paused_when_disabled() {
        let now = Utc::now();
        let app = make_app(false, Some(now + chrono::Duration::days(3)), 0);
        assert_eq!(app_status(&app, now), AppStatus::Paused);
    }

    #[test]
    fn status_expired() {
        let now = Utc::now();
        let app = make_app(true, Some(now - chrono::Duration::hours(2)), 0);
        assert_eq!(app_status(&app, now), AppStatus::Expired);
    }

    #[test]
    fn status_refresh_failed() {
        let now = Utc::now();
        let app = make_app(true, Some(now + chrono::Duration::days(3)), 2);
        assert_eq!(app_status(&app, now), AppStatus::RefreshFailed);
    }

    #[test]
    fn status_expires_soon() {
        let now = Utc::now();
        let app = make_app(true, Some(now + chrono::Duration::hours(24)), 0);
        assert_eq!(app_status(&app, now), AppStatus::ExpiresSoon);
    }

    #[test]
    fn status_active() {
        let now = Utc::now();
        let app = make_app(true, Some(now + chrono::Duration::days(5)), 0);
        assert_eq!(app_status(&app, now), AppStatus::Active);
    }

    #[test]
    fn status_priority_paused_over_expired() {
        let now = Utc::now();
        let app = make_app(false, Some(now - chrono::Duration::hours(2)), 3);
        assert_eq!(app_status(&app, now), AppStatus::Paused);
    }

    #[test]
    fn status_priority_expired_over_failed() {
        let now = Utc::now();
        let app = make_app(true, Some(now - chrono::Duration::hours(2)), 3);
        assert_eq!(app_status(&app, now), AppStatus::Expired);
    }

    #[test]
    fn status_no_expiry_is_active() {
        let now = Utc::now();
        let app = make_app(true, None, 0);
        assert_eq!(app_status(&app, now), AppStatus::Active);
    }
}
