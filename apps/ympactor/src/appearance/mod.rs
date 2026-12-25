use iced::{Color, Theme, color};

mod button;
mod fonts;
mod toggles;

pub(crate) use button::{d_button, p_button, q_button, s_button, s_row};
#[allow(unused)]
pub(crate) use fonts::{
    APPS, CHECK, CHEVRON_BACK, CHEVRON_DOWN, CHEVRON_RIGHT, CLOSE, DOWNLOAD, FILE, GEAR, MINUS,
    PLUS, SHARE, WRENCH, chevron, icon, icon_font, icon_text, load_fonts,
};

pub(crate) use toggles::{s_checkbox, s_switch};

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

// Corner radii: controls, then the surfaces that hold them.
pub(crate) const RADIUS_M: f32 = 8.0;
pub(crate) const RADIUS_L: f32 = 12.0;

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
    /// What the user chose, else the theme of the system. Dark unless it asks for light: some
    /// Linux desktops report no preference.
    pub(crate) fn from_choice(is_dark: Option<bool>, system: iced::theme::Mode) -> Self {
        if is_dark.unwrap_or(system != iced::theme::Mode::Light) {
            Self::PlumeDark
        } else {
            Self::PlumeLight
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
                // Primary is the brand and the main action only; states have hues of their own.
                // The dark palette's hues, darkened to stay readable on a light background.
                background: color!(0xfcf9f6),
                text: color!(0x2a2420),
                primary: color!(0xb8420d),
                success: color!(0x1b693a),
                danger: color!(0xa8241d),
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
                success: color!(0x6cc08b),
                // A true red (hue 3°): a rose red read as pink next to the orange primary.
                danger: color!(0xff8075),
                warning: color!(0xf2c14e),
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

/// Linear mix of `a` towards `b` by `amount` (0..=1), keeping `a`'s alpha.
fn mix(a: Color, b: Color, amount: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * amount,
        g: a.g + (b.g - a.g) * amount,
        b: a.b + (b.b - a.b) * amount,
        a: a.a,
    }
}

/// Card surface: background mixed towards the text colour by 5%.
pub(crate) fn surface_card(theme: &Theme) -> Color {
    mix(theme.seed().background, theme.seed().text, 0.05)
}

/// Sidebar surface: background mixed towards the text colour by 8%.
pub(crate) fn surface_sidebar(theme: &Theme) -> Color {
    mix(theme.seed().background, theme.seed().text, 0.08)
}

/// What opens over a card or the sidebar, and must stand out from both.
pub(crate) fn surface_menu(theme: &Theme) -> Color {
    if theme.palette().is_dark {
        mix(theme.seed().background, theme.seed().text, 0.13)
    } else {
        theme.seed().background
    }
}

/// How much of its colour a pill has behind its text.
pub(crate) const PILL_TINT: f32 = 0.12;

/// Hairline border colour: text at 10% alpha.
pub(crate) fn border_color(theme: &Theme) -> Color {
    theme.seed().text.scale_alpha(0.10)
}

/// Muted caption text: text at 72% alpha.
pub(crate) fn muted_text(theme: &Theme) -> Color {
    theme.seed().text.scale_alpha(0.72)
}

/// The bar of work in progress: a comet, faint at the tail and brightest at the head.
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

    let mut style = default(theme, status);
    style.border.radius = RADIUS_M.into();
    style.border.color = match status {
        Status::Focused { .. } => theme.seed().primary,
        Status::Hovered => theme.seed().text.scale_alpha(0.40),
        Status::Active | Status::Disabled => theme.seed().text.scale_alpha(0.20),
    };
    style.placeholder = muted_text(theme);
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

    /// The colour that shows when `color`, which may be transparent, covers `background`.
    fn over(background: Color, color: Color) -> Color {
        Color { a: 1.0, ..mix(background, color, color.a) }
    }

    fn assert_readable(what: &str, text: Color, background: Color) {
        let ratio = contrast(over(background, text), background);
        assert!(ratio >= 4.5, "{what} has a contrast of {ratio}");
    }

    #[test]
    fn the_chosen_theme_wins_over_the_one_of_the_system() {
        use iced::theme::Mode;
        assert_eq!(PlumeTheme::from_choice(Some(true), Mode::Light), PlumeTheme::PlumeDark);
        assert_eq!(PlumeTheme::from_choice(Some(false), Mode::Dark), PlumeTheme::PlumeLight);
        assert_eq!(PlumeTheme::from_choice(None, Mode::Light), PlumeTheme::PlumeLight);
        assert_eq!(PlumeTheme::from_choice(None, Mode::None), PlumeTheme::PlumeDark);
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        use iced::widget::button::Status;

        for theme in [PlumeTheme::PlumeLight, PlumeTheme::PlumeDark] {
            let theme = theme.to_iced_theme();
            let palette = theme.seed();
            for surface in [palette.background, surface_card(&theme), surface_sidebar(&theme)] {
                assert_readable("muted text", muted_text(&theme), surface);
            }
            let card = surface_card(&theme);
            assert_readable("orange text", palette.primary, card);
            for color in [palette.success, palette.danger, palette.warning] {
                assert_readable("a state", color, card);
                assert_readable("a pill", color, over(card, color.scale_alpha(PILL_TINT)));
            }
            for status in [Status::Active, Status::Hovered, Status::Pressed] {
                for button in [p_button, d_button, s_button, q_button] {
                    let style = button(&theme, status);
                    let Some(iced::Background::Color(fill)) = style.background else {
                        panic!("a button without a colour");
                    };
                    assert_readable("a button", style.text_color, over(card, fill));
                }
            }
        }
    }

    #[test]
    fn a_secondary_button_stands_out_from_its_card() {
        for theme in [PlumeTheme::PlumeLight, PlumeTheme::PlumeDark] {
            let theme = theme.to_iced_theme();
            let card = surface_card(&theme);
            let fill = theme.seed().text.scale_alpha(0.10);
            let ratio = contrast(over(card, fill), card);
            assert!(ratio >= 1.2, "a contrast of {ratio}");
        }
    }
}
