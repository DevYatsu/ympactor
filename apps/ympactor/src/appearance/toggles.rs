use iced::widget::{checkbox, toggler};
use iced::{Border, Color, Theme};

/// What is on has the colour of the main action. What is off looks like a secondary button.
fn fill(theme: &Theme, is_on: bool, is_hovered: bool, is_disabled: bool) -> Color {
    let palette = theme.seed();
    let color = match (is_on, is_hovered) {
        (true, false) => palette.primary,
        (true, true) => super::lighten(palette.primary, 0.05),
        (false, false) => palette.text.scale_alpha(0.20),
        (false, true) => palette.text.scale_alpha(0.30),
    };
    color.scale_alpha(if is_disabled { 0.4 } else { 1.0 })
}

pub fn s_switch(theme: &Theme, status: toggler::Status) -> toggler::Style {
    use toggler::Status::{Active, Disabled, Hovered};

    let (Active { is_toggled } | Hovered { is_toggled } | Disabled { is_toggled }) = status;
    let is_hovered = matches!(status, Hovered { .. });
    let is_disabled = matches!(status, Disabled { .. });
    toggler::Style {
        background: fill(theme, is_toggled, is_hovered, is_disabled).into(),
        background_border_width: 0.0,
        background_border_color: Color::TRANSPARENT,
        foreground: Color::WHITE.scale_alpha(if is_disabled { 0.5 } else { 1.0 }).into(),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: None,
        border_radius: None,
        padding_ratio: 0.12,
    }
}

pub fn s_checkbox(theme: &Theme, status: checkbox::Status) -> checkbox::Style {
    use checkbox::Status::{Active, Disabled, Hovered};

    let (Active { is_checked } | Hovered { is_checked } | Disabled { is_checked }) = status;
    let is_hovered = matches!(status, Hovered { .. });
    let is_disabled = matches!(status, Disabled { .. });
    checkbox::Style {
        background: fill(theme, is_checked, is_hovered, is_disabled).into(),
        icon_color: theme.seed().background,
        border: Border {
            radius: 5.0.into(),
            ..Default::default()
        },
        text_color: None,
    }
}
