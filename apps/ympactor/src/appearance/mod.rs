use iced::{Color, Theme, color};

mod button;
mod fonts;
mod picklist;

pub(crate) use button::{d_button, p_button, s_button};
#[allow(unused)]
pub(crate) use fonts::{
    CHEVRON_BACK, DOWNLOAD, FILE, GEAR, MINUS, PLUS, SHARE, STAR, WRENCH, icon, icon_font,
    icon_text, load_fonts,
};
pub(crate) use picklist::s_pick_list;

pub(crate) const THEME_CORNER_RADIUS: f32 = 4.0;
pub(crate) const THEME_FONT_SIZE: f32 = 14.0;
pub(crate) const THEME_FONT_SIZE_SMALL: f32 = 12.0;
pub(crate) const THEME_FONT_SIZE_HEADING: f32 = 18.0;
pub(crate) const THEME_PADDING: f32 = 9.0;
/// Right-hand space kept free inside scrollables so the floating scrollbar never covers content.
pub(crate) const SCROLLBAR_GUTTER: f32 = 12.0;
/// Width of the scroller thumb, inset by `SCROLLBAR_MARGIN` on each side.
const SCROLLBAR_WIDTH: f32 = 6.0;
const SCROLLBAR_MARGIN: f32 = 2.0;
pub(crate) const THEME_ICON_SIZE: f32 = 14.0;

// Spacing scale (redesign plan section 1).
pub(crate) const SPACE_XS: f32 = 4.0;
pub(crate) const SPACE_S: f32 = 8.0;
pub(crate) const SPACE_M: f32 = 12.0;
pub(crate) const SPACE_L: f32 = 16.0;
pub(crate) const SPACE_XL: f32 = 24.0;

// Corner radii.
#[allow(dead_code)]
pub(crate) const RADIUS_S: f32 = 4.0;
pub(crate) const RADIUS_M: f32 = 6.0;
pub(crate) const RADIUS_L: f32 = 10.0;

// Type scale.
pub(crate) const FONT_CAPTION: f32 = 12.0;
pub(crate) const FONT_BODY: f32 = 14.0;
pub(crate) const FONT_SUBHEAD: f32 = 16.0;
pub(crate) const FONT_TITLE: f32 = 22.0;

pub(crate) const SIDEBAR_WIDTH: f32 = 208.0;
pub(crate) const CONTENT_MAX_WIDTH: f32 = 760.0;

pub(crate) fn p_font() -> iced::Font {
    iced::Font {
        family: iced::font::Family::Name("Inter"),
        weight: iced::font::Weight::Normal,
        stretch: iced::font::Stretch::Normal,
        style: iced::font::Style::Normal,
    }
}

pub(crate) fn mono_font() -> iced::Font {
    iced::Font {
        family: iced::font::Family::Name("Hack"),
        weight: iced::font::Weight::Normal,
        stretch: iced::font::Stretch::Normal,
        style: iced::font::Style::Normal,
    }
}

pub(crate) fn bold_font() -> iced::Font {
    iced::Font {
        family: iced::font::Family::Name("Inter"),
        weight: iced::font::Weight::Semibold,
        stretch: iced::font::Stretch::Normal,
        style: iced::font::Style::Normal,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub(crate) enum PlumeTheme {
    #[default]
    PlumeDark,
    PlumeLight,
}

impl PlumeTheme {
    /// Dark unless the system asks for light: some Linux desktops report no preference.
    pub(crate) fn from_mode(mode: iced::theme::Mode) -> Self {
        match mode {
            iced::theme::Mode::Light => Self::PlumeLight,
            _ => Self::PlumeDark,
        }
    }

    pub(crate) fn to_iced_theme(self) -> Theme {
        match self {
            Self::PlumeDark => Self::plume_dark(),
            Self::PlumeLight => Self::plume_light(),
        }
    }

    fn plume_light() -> Theme {
        Theme::custom(
            "Plume Light".to_string(),
            iced::theme::palette::Seed {
                // The dark palette's hues, darkened to stay readable on a light background.
                background: color!(0xfcf9f6),
                text: color!(0x2a2420),
                primary: color!(0xc2470f),
                success: color!(0x9a4a14),
                danger: color!(0xc0342c),
                warning: color!(0x7f5a00),
            },
        )
    }

    fn plume_dark() -> Theme {
        Theme::custom(
            "Plume Dark".to_string(),
            iced::theme::palette::Seed {
                // Warm neutral dark with a Swift/Rust-style orange accent.
                background: color!(0x221e1b),
                text: color!(0xf3e8e0),
                primary: color!(0xf26a2e),
                success: color!(0xf4a36c),
                // A true red (hue 3°): a rose red read as pink next to the orange primary.
                danger: color!(0xe5534b),
                warning: color!(0xf7c58a),
            },
        )
    }
}


pub(crate) fn lighten(color: Color, amount: f32) -> Color {
    Color {
        r: (color.r + amount).min(1.0),
        g: (color.g + amount).min(1.0),
        b: (color.b + amount).min(1.0),
        a: color.a,
    }
}

pub(crate) fn darken(color: Color, amount: f32) -> Color {
    Color {
        r: (color.r - amount).max(0.0),
        g: (color.g - amount).max(0.0),
        b: (color.b - amount).max(0.0),
        a: color.a,
    }
}

/// Background of a secondary control: a step away from the page, towards white on a dark
/// theme and towards black on a light one.
pub(crate) fn raised(theme: &Theme, amount: f32) -> Color {
    let background = theme.seed().background;
    if theme.palette().is_dark {
        lighten(background, amount)
    } else {
        darken(background, amount)
    }
}

/// Linear mix of `a` towards `b` by `amount` (0..=1), keeping `a`'s alpha.
fn mix(a: Color, b: Color, amount: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * amount,
        g: a.g + (b.g - a.g) * amount,
        b: a.b + (b.b - a.b) * amount,
        a: a.a,
    }
}

/// Card surface: background mixed towards the text colour by 3%.
pub(crate) fn surface_card(theme: &Theme) -> Color {
    mix(theme.seed().background, theme.seed().text, 0.03)
}

/// Sidebar surface: background mixed towards the text colour by 6%.
pub(crate) fn surface_sidebar(theme: &Theme) -> Color {
    mix(theme.seed().background, theme.seed().text, 0.06)
}

/// Hairline border colour: text at 10% alpha.
pub(crate) fn border_color(theme: &Theme) -> Color {
    theme.seed().text.scale_alpha(0.10)
}

/// Muted caption text: text at 65% alpha.
pub(crate) fn muted_text(theme: &Theme) -> Color {
    theme.seed().text.scale_alpha(0.65)
}

/// Every progress bar: a comet, faint at the tail and brightest at the head.
pub(crate) fn s_progress(theme: &Theme) -> iced::widget::progress_bar::Style {
    comet(theme, theme.seed().primary)
}

/// The comet of an install that failed on its way.
pub(crate) fn s_progress_failed(theme: &Theme) -> iced::widget::progress_bar::Style {
    comet(theme, theme.seed().danger)
}

pub(crate) fn comet(theme: &Theme, color: Color) -> iced::widget::progress_bar::Style {
    let gradient = iced::gradient::Linear::new(iced::Degrees(90.0))
        .add_stop(0.0, color.scale_alpha(0.25))
        .add_stop(0.75, color)
        .add_stop(1.0, lighten(color, 0.2));
    iced::widget::progress_bar::Style {
        background: border_color(theme).into(),
        bar: gradient.into(),
        border: iced::border::rounded(RADIUS_L),
    }
}

/// Thin vertical scrollbar shared by every scrollable.
pub(crate) fn thin_scrollbar() -> iced::widget::scrollable::Direction {
    iced::widget::scrollable::Direction::Vertical(
        iced::widget::scrollable::Scrollbar::new()
            .width(SCROLLBAR_WIDTH)
            .scroller_width(SCROLLBAR_WIDTH)
            .margin(SCROLLBAR_MARGIN),
    )
}

/// iced fills its fields with a darker color, which looks disabled on our cards.
pub(crate) fn s_text_input(
    theme: &Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    use iced::widget::text_input::{Status, Style, default};

    let style = default(theme, status);
    if status == Status::Disabled {
        return style;
    }
    Style {
        background: theme.seed().background.into(),
        ..style
    }
}

/// Faint scroller on no rail; it only gets stronger while hovered or dragged.
pub(crate) fn s_scrollable(
    theme: &Theme,
    status: iced::widget::scrollable::Status,
) -> iced::widget::scrollable::Style {
    use iced::widget::scrollable::{Rail, Scroller, Status};

    let alpha = match status {
        Status::Dragged {
            is_vertical_scrollbar_dragged: true,
            ..
        } => 0.40,
        Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        } => 0.28,
        _ => 0.14,
    };
    let rail = Rail {
        background: None,
        border: iced::Border::default(),
        scroller: Scroller {
            background: theme.seed().text.scale_alpha(alpha).into(),
            border: iced::border::rounded(SCROLLBAR_WIDTH / 2.0),
        },
    };

    iced::widget::scrollable::Style {
        vertical_rail: rail,
        horizontal_rail: rail,
        ..iced::widget::scrollable::default(theme, status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color, b: Color) -> f32 {
        let (a, b) = (a.relative_luminance(), b.relative_luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn light_theme_colours_are_readable_on_cards() {
        let theme = PlumeTheme::PlumeLight.to_iced_theme();
        let palette = theme.seed();
        for color in [
            palette.text,
            palette.primary,
            palette.success,
            palette.danger,
            palette.warning,
        ] {
            let ratio = contrast(color, surface_card(&theme));
            assert!(ratio >= 4.5, "{color:?} has a contrast of {ratio}");
        }
    }
}
