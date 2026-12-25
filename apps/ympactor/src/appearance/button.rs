use iced::widget::button;
use iced::{Background, Color, Theme};

use super::{RADIUS_M, darken, lighten};

/// The one main action of a page.
pub fn p_button(theme: &Theme, status: button::Status) -> button::Style {
    filled(theme, status, theme.seed().primary)
}

/// Confirms something that can't be undone. The button that asks for it is a [`q_button`].
pub fn d_button(theme: &Theme, status: button::Status) -> button::Style {
    filled(theme, status, theme.seed().danger)
}

fn filled(theme: &Theme, status: button::Status, color: Color) -> button::Style {
    let palette = theme.seed();
    // Away from the label, or it loses its contrast on a light theme.
    let raised = |amount| {
        if theme.palette().is_dark {
            lighten(color, amount)
        } else {
            darken(color, amount)
        }
    };
    let background = match status {
        button::Status::Active => color,
        button::Status::Hovered => raised(0.08),
        button::Status::Pressed => raised(0.03),
        button::Status::Disabled => color.scale_alpha(0.2),
    };
    let text_color = match status {
        button::Status::Disabled => palette.text.scale_alpha(0.6),
        _ => palette.background,
    };
    style(background, text_color)
}

/// Every other action.
pub fn s_button(theme: &Theme, status: button::Status) -> button::Style {
    let text = theme.seed().text;
    tinted(theme, status, text, 0.10, 0.17)
}

/// An action that removes something, in a place where it must not draw the eye.
pub fn q_button(theme: &Theme, status: button::Status) -> button::Style {
    let danger = theme.seed().danger;
    tinted(theme, status, danger, 0.12, 0.16)
}

/// One row of several, like a page in the sidebar. Its look only shows once it is hovered or
/// selected.
pub fn s_row(theme: &Theme, status: button::Status, is_selected: bool) -> button::Style {
    let text = theme.seed().text;
    let text_color = match status {
        button::Status::Disabled => super::muted_text(theme),
        _ => text,
    };
    let background = match status {
        button::Status::Disabled => Color::TRANSPARENT,
        _ if is_selected => text.scale_alpha(0.10),
        button::Status::Hovered | button::Status::Pressed => text.scale_alpha(0.06),
        button::Status::Active => Color::TRANSPARENT,
    };
    style(background, text_color)
}

fn tinted(
    theme: &Theme,
    status: button::Status,
    color: Color,
    tint: f32,
    hovered_tint: f32,
) -> button::Style {
    let text = theme.seed().text;
    match status {
        button::Status::Active | button::Status::Pressed => style(color.scale_alpha(tint), color),
        button::Status::Hovered => style(color.scale_alpha(hovered_tint), color),
        button::Status::Disabled => style(text.scale_alpha(0.05), text.scale_alpha(0.5)),
    }
}

fn style(background: Color, text_color: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: iced::border::rounded(RADIUS_M),
        ..Default::default()
    }
}
