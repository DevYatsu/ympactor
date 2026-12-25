use iced::widget::pick_list;
use iced::{Background, Theme};

use super::{RADIUS_M, muted_text};

/// Looks like a secondary button.
pub fn s_pick_list(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let text = theme.seed().text;
    let alpha = match status {
        pick_list::Status::Active | pick_list::Status::Disabled => 0.10,
        pick_list::Status::Hovered | pick_list::Status::Opened { .. } => 0.17,
    };
    pick_list::Style {
        text_color: text,
        placeholder_color: muted_text(theme),
        handle_color: text,
        background: Background::Color(text.scale_alpha(alpha)),
        border: iced::border::rounded(RADIUS_M),
    }
}
