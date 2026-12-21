use iced::Length::Fill;
use iced::widget::{button, container, opaque, row, scrollable, text, tooltip};
use iced::{Alignment, Element, Theme};
use rust_i18n::t;

use crate::appearance;

/// Full-size container with a semi-transparent black backdrop centering a card.
pub fn modal<'a, M: 'a>(content: Element<'a, M>) -> Element<'a, M> {
    // iced's scrollbar floats over the content; keep a gutter so it never covers buttons.
    let content = container(content).padding(iced::Padding {
        right: appearance::SCROLLBAR_GUTTER,
        ..iced::Padding::ZERO
    });
    let card = container(scrollable(content).height(iced::Length::Shrink))
        .padding(appearance::THEME_PADDING * 2.0)
        .max_width(460.0)
        .style(|theme: &Theme| container::Style {
            background: Some(iced::Background::Color(theme.palette().background)),
            border: iced::Border {
                width: 1.0,
                color: theme.palette().primary.scale_alpha(0.5),
                radius: appearance::THEME_CORNER_RADIUS.into(),
            },
            ..Default::default()
        });

    // `opaque` makes the backdrop swallow clicks so the UI behind the dialog stays inert.
    opaque(container(card)
        .width(Fill)
        .height(Fill)
        .center(Fill)
        .style(|_theme: &Theme| container::Style {
            background: Some(iced::Background::Color(iced::Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.45,
            })),
            ..Default::default()
        }))
}

/// A confirmation dialog built on [`modal`].
pub fn confirm_dialog<'a, M: Clone + 'a>(
    title: String,
    body: String,
    confirm_label: String,
    on_cancel: M,
    on_confirm: M,
    destructive: bool,
) -> Element<'a, M> {
    let title_text = text(title)
        .font(appearance::bold_font())
        .size(appearance::THEME_FONT_SIZE_HEADING);

    let body_text = text(body);

    let confirm_button = if destructive {
        button(text(confirm_label)).on_press(on_confirm).style(appearance::d_button)
    } else {
        button(text(confirm_label)).on_press(on_confirm).style(appearance::p_button)
    };

    let actions = row![
        container(text("")).width(Fill),
        button(text(t!("cancel")))
            .on_press(on_cancel)
            .style(appearance::s_button),
        confirm_button,
    ]
    .spacing(appearance::THEME_PADDING)
    .align_y(Alignment::Center);

    let content = iced::widget::Column::new()
        .push(title_text)
        .push(body_text)
        .push(actions)
        .spacing(appearance::THEME_PADDING);

    modal(content.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum BannerKind {
    Success,
    Info,
    Error,
}

#[derive(Debug, Clone)]
pub struct Banner {
    pub kind: BannerKind,
    pub text: String,
}

#[allow(dead_code)]
impl Banner {
    pub fn success(text: impl Into<String>) -> Self {
        Self {
            kind: BannerKind::Success,
            text: text.into(),
        }
    }

    pub fn info(text: impl Into<String>) -> Self {
        Self {
            kind: BannerKind::Info,
            text: text.into(),
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            kind: BannerKind::Error,
            text: text.into(),
        }
    }
}

/// A full-width inline banner with a colored left border, prefix glyph, and dismiss button.
pub fn banner_view<'a, M: Clone + 'a>(banner: &'a Banner, on_dismiss: M) -> Element<'a, M> {
    let (glyph, color) = match banner.kind {
        BannerKind::Success => ("✓", iced::Color::from_rgb(0x8f as f32 / 255.0, 0xd1 as f32 / 255.0, 0x9e as f32 / 255.0)),
        BannerKind::Info => ("i", iced::Color::TRANSPARENT), // placeholder, set from theme below
        BannerKind::Error => ("!", iced::Color::from_rgb(0xe7 as f32 / 255.0, 0x8a as f32 / 255.0, 0x8a as f32 / 255.0)),
    };

    let border_color = match banner.kind {
        BannerKind::Success => iced::Color::from_rgb(0x8f as f32 / 255.0, 0xd1 as f32 / 255.0, 0x9e as f32 / 255.0),
        BannerKind::Info => iced::Color::TRANSPARENT, // set from theme below
        BannerKind::Error => iced::Color::from_rgb(0xe7 as f32 / 255.0, 0x8a as f32 / 255.0, 0x8a as f32 / 255.0),
    };

    let is_info = matches!(banner.kind, BannerKind::Info);

    let container_style = move |theme: &Theme| {
        let color = if is_info {
            theme.palette().primary
        } else {
            border_color
        };
        container::Style {
            background: Some(iced::Background::Color(theme.palette().background)),
            border: iced::Border {
                width: 1.0,
                color,
                radius: appearance::THEME_CORNER_RADIUS.into(),
            },
            ..Default::default()
        }
    };

    let glyph_color = if is_info {
        None // use theme primary via text color
    } else {
        Some(color)
    };

    let mut glyph_text = text(glyph).size(appearance::THEME_FONT_SIZE);
    if let Some(c) = glyph_color {
        glyph_text = glyph_text.color(c);
    } else {
        glyph_text = glyph_text.style(|theme: &Theme| text::Style {
            color: Some(theme.palette().primary),
        });
    }

    let dismiss = button(text("×"))
        .on_press(on_dismiss)
        .style(appearance::s_button)
        .padding(2);

    let content = row![
        glyph_text,
        super::selectable_text::selectable_text(banner.text.clone()),
        dismiss,
    ]
    .spacing(appearance::THEME_PADDING)
    .align_y(Alignment::Center);

    container(content)
        .width(Fill)
        .padding(appearance::THEME_PADDING)
        .style(container_style)
        .into()
}

/// Red error text the user can select and copy, like text in a browser.
pub fn copyable_error<'a, M: 'a>(message: String, size: f32) -> Element<'a, M> {
    super::selectable_text::selectable_text(message)
        .size(size)
        .color(iced::Color::from_rgb(1.0, 0.3, 0.3))
        .into()
}

/// A small "?" icon with a tooltip explaining `text`.
#[allow(dead_code)]
pub fn help<'a, M: 'a>(text_content: String) -> Element<'a, M> {
    let question = text("?")
        .size(appearance::THEME_FONT_SIZE_SMALL)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.palette().text.scale_alpha(0.5)),
        });

    let tooltip_content = container(text(text_content))
        .padding(8)
        .max_width(280.0)
        .style(|theme: &Theme| container::Style {
            background: Some(iced::Background::Color(theme.palette().background)),
            border: iced::Border {
                width: 1.0,
                color: theme.palette().primary.scale_alpha(0.5),
                radius: appearance::THEME_CORNER_RADIUS.into(),
            },
            ..Default::default()
        });

    tooltip(question, tooltip_content, tooltip::Position::Top).into()
}

/// A labeled field: label on top, control in the middle, optional helper text below.
pub fn field<'a, M: 'a>(label: String, helper: Option<String>, control: Element<'a, M>) -> Element<'a, M> {
    let mut col = iced::widget::Column::new()
        .push(text(label).size(appearance::THEME_FONT_SIZE_SMALL))
        .push(control)
        .spacing(4);

    if let Some(helper_text) = helper {
        col = col.push(
            text(helper_text)
                .size(appearance::THEME_FONT_SIZE_SMALL)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.palette().text.scale_alpha(0.7)),
                }),
        );
    }

    col.into()
}

/// A bold section title.
#[allow(dead_code)]
pub fn section_title<'a, M: 'a>(title: String) -> Element<'a, M> {
    text(title)
        .font(appearance::bold_font())
        .size(appearance::THEME_FONT_SIZE_HEADING - 2.0)
        .into()
}
