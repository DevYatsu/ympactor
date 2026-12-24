//! The drawings of the app. The main one is the scene of the first page and of the install
//! page: apps leave Ympactor and fill the home screen of a phone.

use std::f32::consts::PI;
use std::sync::OnceLock;

use iced::widget::{column, container, image, pin, row, space, stack};
use iced::{Center, Color, Element, Point, Theme};

use crate::appearance;

const WIDTH: f32 = 460.0;
const HEIGHT: f32 = 188.0;
const LOGO_SIZE: f32 = 88.0;
const PHONE_WIDTH: f32 = 104.0;
const APP_SIZE: f32 = 22.0;
const COLUMN_GAP: f32 = 9.0;
const ROW_GAP: f32 = 14.0;
const COLUMNS: usize = 3;
/// Our own drawings, exported from `app_icons/icons.svg`, in the order they land on the home screen.
const APP_ICONS: [&[u8]; 12] = [
    include_bytes!("app_icons/store.png"),
    include_bytes!("app_icons/settings.png"),
    include_bytes!("app_icons/music.png"),
    include_bytes!("app_icons/chat.png"),
    include_bytes!("app_icons/photos.png"),
    include_bytes!("app_icons/maps.png"),
    include_bytes!("app_icons/browser.png"),
    include_bytes!("app_icons/notes.png"),
    include_bytes!("app_icons/video.png"),
    include_bytes!("app_icons/mail.png"),
    include_bytes!("app_icons/podcasts.png"),
    include_bytes!("app_icons/weather.png"),
];
const APPS: usize = APP_ICONS.len();

const FLIGHT_SECONDS: f32 = 1.1;
const LANDING_SECONDS: f32 = 0.3;
const LAUNCH_INTERVAL: f32 = 0.28;
/// It plays once: a page that never rests is tiring and keeps the GPU busy.
pub const SECONDS: f32 = LAUNCH_INTERVAL * (APPS - 1) as f32 + FLIGHT_SECONDS + LANDING_SECONDS;

/// The app's own icon.
pub fn logo<'a, M: 'a>(size: f32) -> Element<'a, M> {
    static LOGO: OnceLock<Option<image::Handle>> = OnceLock::new();
    let logo = LOGO.get_or_init(|| {
        super::package::icon_handle_from_bytes(include_bytes!(
            "../../../../package/linux/icons/hicolor/256x256/apps/dev.khcrysalis.PlumeImpactor.png"
        ))
    });
    match logo {
        Some(logo) => image(logo.clone()).width(size).height(size).into(),
        None => space().width(size).height(size).into(),
    }
}

/// `elapsed` goes from an empty phone (0) to a full one ([`SECONDS`]). The path lights up
/// while an app is about to take it.
pub fn view<'a, M: 'a>(elapsed: f32, is_path_lit: bool) -> Element<'a, M> {
    let mut scene = stack![
        space().width(WIDTH).height(HEIGHT),
        pin(phone(elapsed >= SECONDS)).x(WIDTH - PHONE_WIDTH),
    ];
    // The path stays once the apps are there, so the logo and the phone read as one scene.
    for step in 3..17 {
        let size = if is_path_lit { 5.0 } else { 3.0 };
        scene = scene.push(square(path(step as f32 / 20.0), size, move |theme| {
            if is_path_lit {
                theme.palette().primary
            } else {
                appearance::muted_text(theme).scale_alpha(0.35)
            }
        }));
    }
    for app in 0..APPS {
        let time = elapsed - app as f32 * LAUNCH_INTERVAL;
        if time <= 0.0 {
            continue;
        }
        let progress = time / FLIGHT_SECONDS;
        if progress < 1.0 {
            // The comet's tail.
            for ghost in 1..=5 {
                let behind = progress - ghost as f32 * 0.035;
                if behind > 0.0 {
                    let fade = 1.0 - ghost as f32 / 6.0;
                    let size = APP_SIZE * (0.4 + 0.5 * fade);
                    scene = scene.push(centered(
                        position(app, behind),
                        size,
                        app_icon(app, size, 0.4 * fade),
                    ));
                }
            }
        }
        let landing = ((time - FLIGHT_SECONDS) / LANDING_SECONDS).clamp(0.0, 1.0);
        let bounce = 1.0 + 0.25 * (landing * PI).sin();
        let size = APP_SIZE * bounce;
        scene = scene.push(centered(
            position(app, progress.min(1.0)),
            size,
            app_icon(app, size, 1.0),
        ));
    }
    scene
        .push(pin(logo(LOGO_SIZE)).y((HEIGHT - LOGO_SIZE) / 2.0))
        .into()
}

/// A few apps next to each other, for a place that will list some.
pub fn apps<'a, M: 'a>() -> Element<'a, M> {
    row((0..5).map(|app| app_icon(app, 40.0, 1.0)))
        .spacing(appearance::SPACE_M)
        .into()
}

fn app_icon<'a, M: 'a>(app: usize, size: f32, opacity: f32) -> Element<'a, M> {
    static ICONS: OnceLock<Vec<Option<image::Handle>>> = OnceLock::new();
    let icons = ICONS.get_or_init(|| {
        APP_ICONS
            .into_iter()
            .map(super::package::icon_handle_from_bytes)
            .collect()
    });
    match &icons[app] {
        Some(icon) => image(icon.clone())
            .width(size)
            .height(size)
            .opacity(opacity)
            .into(),
        None => space().width(size).height(size).into(),
    }
}

/// Where the centre of an app is, from the logo (0) to its place on the home screen (1).
fn position(app: usize, progress: f32) -> Point {
    let eased = progress * progress * (3.0 - 2.0 * progress);
    curve(place(app), eased)
}

/// The path all apps follow, drawn towards the middle of the home screen.
fn path(progress: f32) -> Point {
    curve(
        Point::new(WIDTH - PHONE_WIDTH / 2.0, HEIGHT / 2.0),
        progress,
    )
}

/// The centre of an app on the home screen.
fn place(app: usize) -> Point {
    let (columns, rows) = (COLUMNS as f32, (APPS / COLUMNS) as f32);
    let (column, row) = ((app % COLUMNS) as f32, (app / COLUMNS) as f32);
    let screen = Point::new(WIDTH - PHONE_WIDTH / 2.0, HEIGHT / 2.0);
    Point::new(
        screen.x + (column - (columns - 1.0) / 2.0) * (APP_SIZE + COLUMN_GAP),
        screen.y + (row - (rows - 1.0) / 2.0) * (APP_SIZE + ROW_GAP),
    )
}

/// A curve from the logo that rises above both ends.
fn curve(end: Point, t: f32) -> Point {
    let start = Point::new(LOGO_SIZE / 2.0, HEIGHT / 2.0);
    let top = Point::new((start.x + end.x) / 2.0, -40.0);
    let along =
        |a: f32, b: f32, c: f32| (1.0 - t) * (1.0 - t) * a + 2.0 * (1.0 - t) * t * b + t * t * c;
    Point::new(along(start.x, top.x, end.x), along(start.y, top.y, end.y))
}

/// A rounded square centred on `center`.
fn square<'a, M: 'a>(
    center: Point,
    size: f32,
    color: impl Fn(&Theme) -> Color + 'a,
) -> Element<'a, M> {
    let square = container(space())
        .width(size)
        .height(size)
        .style(move |theme: &Theme| container::Style {
            background: Some(color(theme).into()),
            border: iced::border::rounded(size * 0.28),
            ..Default::default()
        });
    centered(center, size, square.into())
}

fn centered<'a, M: 'a>(center: Point, size: f32, content: Element<'a, M>) -> Element<'a, M> {
    pin(content)
        .position(center - iced::Vector::new(size / 2.0, size / 2.0))
        .into()
}

/// Lights up once every app is there, like the phone of the install page.
pub fn phone<'a, M: 'a>(is_full: bool) -> Element<'a, M> {
    let bar = |width: f32| {
        container(space())
            .width(width)
            .height(4)
            .style(|theme: &Theme| container::Style {
                background: Some(appearance::muted_text(theme).into()),
                border: iced::border::rounded(2),
                ..Default::default()
            })
    };
    container(column![bar(26.0), space().height(iced::Fill), bar(36.0)].align_x(Center))
        .width(PHONE_WIDTH)
        .height(HEIGHT)
        .padding(9)
        .align_x(Center)
        .style(move |theme: &Theme| {
            let (fill, line) = if is_full {
                let primary = theme.palette().primary;
                (primary.scale_alpha(0.14), primary)
            } else {
                (
                    appearance::surface_card(theme),
                    appearance::muted_text(theme),
                )
            };
            container::Style {
                background: Some(fill.into()),
                border: iced::border::rounded(20).width(2).color(line),
                ..Default::default()
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_lands_at_its_own_place_inside_the_phone() {
        let places: Vec<Point> = (0..APPS).map(|app| position(app, 1.0)).collect();
        for (index, place) in places.iter().enumerate() {
            let half = APP_SIZE / 2.0;
            assert!(place.x - half > WIDTH - PHONE_WIDTH && place.x + half < WIDTH);
            assert!(place.y - half > 0.0 && place.y + half < HEIGHT);
            for other in &places[..index] {
                assert!(place.distance(*other) >= APP_SIZE + COLUMN_GAP - 0.01);
            }
        }
    }
}
