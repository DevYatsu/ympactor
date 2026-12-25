use iced::widget::pick_list;
use iced::{Background, Border, Color, Theme};

use super::{THEME_CORNER_RADIUS, lighten, muted_text, raised};

/// Secondary pick list style
pub fn s_pick_list(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let palette = theme.seed();

    match status {
        pick_list::Status::Active | pick_list::Status::Disabled => pick_list::Style {
            text_color: palette.text,
            placeholder_color: muted_text(theme),
            handle_color: palette.text,
            background: Background::Color(raised(theme, 0.03)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: THEME_CORNER_RADIUS.into(),
            },
        },
        pick_list::Status::Hovered => pick_list::Style {
            text_color: palette.text,
            placeholder_color: muted_text(theme),
            handle_color: lighten(palette.text, 0.15),
            background: Background::Color(raised(theme, 0.12)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: THEME_CORNER_RADIUS.into(),
            },
        },
        pick_list::Status::Opened { .. } => pick_list::Style {
            text_color: palette.text,
            placeholder_color: muted_text(theme),
            handle_color: palette.text,
            background: Background::Color(raised(theme, 0.10)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: THEME_CORNER_RADIUS.into(),
            },
        },
    }
}
