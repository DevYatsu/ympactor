use std::borrow::Cow;

use iced::Length::Fill;
use iced::widget::{
    button, column, container, image, opaque, progress_bar, rich_text, row, rule, scrollable, span,
    text, tooltip,
};
use iced::{Alignment, Element, Length, Theme};
use rust_i18n::t;

use crate::appearance;

/// A screen page: a header row (title left, actions right) with an optional
/// subtitle, then the body. The body scrolls vertically inside a column capped
/// at [`appearance::CONTENT_MAX_WIDTH`] and centered. Never pass a Fill-height
/// child as `body`: a scrollable offers unlimited height, so Fill would collapse.
pub fn page_header<'a, M: 'a>(
    title: String,
    subtitle: Option<String>,
    actions: Vec<Element<'a, M>>,
) -> Element<'a, M> {
    let mut title_col = column![
        text(title)
            .font(appearance::bold_font())
            .size(appearance::FONT_TITLE)
    ]
    .spacing(appearance::SPACE_XS);

    if let Some(subtitle) = subtitle {
        title_col = title_col.push(text(subtitle).size(appearance::FONT_CAPTION).style(
            |theme: &Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            },
        ));
    }

    row![
        // Fill pushes the actions to the right edge, and wraps a long subtitle instead of
        // pushing them out of the page.
        title_col.width(Fill),
        row(actions).spacing(appearance::SPACE_S),
    ]
    .width(Fill)
    .align_y(Alignment::Center)
    .into()
}

pub fn page<'a, M: 'a>(
    title: String,
    subtitle: Option<String>,
    actions: Vec<Element<'a, M>>,
    body: Element<'a, M>,
) -> Element<'a, M> {
    page_with_header(page_header(title, subtitle, actions), body)
}

/// The scrollable of a page.
const PAGE: &str = "page";

/// For a tab, which would open as far down as the one before it.
pub fn scroll_to_top<M>() -> iced::Task<M> {
    let top = iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: 0.0 };
    iced::widget::operation::scroll_to(PAGE, top, iced::widget::operation::Animation::Instant)
}

/// [`page`] with a header of its own.
pub fn page_with_header<'a, M: 'a>(
    header: Element<'a, M>,
    body: Element<'a, M>,
) -> Element<'a, M> {
    // Two nested containers: the outer fills the scrollable viewport and centers
    // its child; the inner is capped at CONTENT_MAX_WIDTH, so wide windows keep
    // the content column centered instead of left-aligned. The right padding
    // keeps the floating scrollbar off the content.
    let content = container(
        container(
            column![header, body]
                .width(Fill)
                .spacing(appearance::SPACE_L),
        )
        .width(Fill.max(appearance::CONTENT_MAX_WIDTH))
        .padding(iced::Padding {
            right: appearance::SCROLLBAR_GUTTER,
            ..iced::Padding::new(appearance::SPACE_XL)
        }),
    )
    .center_x(Fill);

    scrollable(content)
        .id(PAGE)
        .direction(appearance::thin_scrollbar())
        .style(appearance::s_scrollable)
        .width(Fill)
        .height(Fill)
        .into()
}

/// A page whose body is a single empty state, centered on both axes in the space
/// under the header. Not scrollable: a scrollable cannot center vertically.
pub fn page_empty<'a, M: 'a>(
    title: String,
    subtitle: Option<String>,
    empty: Element<'a, M>,
) -> Element<'a, M> {
    column![
        page_header(title, subtitle, Vec::new()),
        container(empty).center(Fill),
    ]
    .spacing(appearance::SPACE_L)
    .padding(appearance::SPACE_XL)
    .into()
}

/// The parts of a page, next to its title. Each has a label, whether it is the one on screen,
/// and what shows it.
pub fn tabs<'a, M: Clone + 'a>(tabs: impl IntoIterator<Item = (String, bool, M)>) -> Element<'a, M> {
    let tabs = tabs.into_iter().map(|(label, is_selected, on_press)| {
        button(text(label).size(appearance::FONT_BODY).wrapping(text::Wrapping::None))
            .on_press_maybe((!is_selected).then_some(on_press))
            .padding(iced::Padding::ZERO
                    .vertical(appearance::SPACE_XS)
                    .horizontal(appearance::SPACE_M))
            .style(move |theme: &Theme, status| {
                let palette = theme.seed();
                let (background, text_color) = match status {
                    _ if is_selected => (palette.background, palette.text),
                    button::Status::Hovered | button::Status::Pressed => {
                        (palette.text.scale_alpha(0.06), palette.text)
                    }
                    _ => (iced::Color::TRANSPARENT, appearance::muted_text(theme)),
                };
                button::Style {
                    background: Some(background.into()),
                    text_color,
                    border: iced::border::rounded(appearance::RADIUS_M),
                    ..Default::default()
                }
            })
            .into()
    });
    container(row(tabs).spacing(2).wrap())
        .padding(3)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.seed().text.scale_alpha(0.10).into()),
            border: iced::border::rounded(appearance::RADIUS_M + 3.0),
            ..Default::default()
        })
        .into()
}

/// A surface card: card background, 1px border, RADIUS_L corners, L padding.
#[allow(dead_code)] // used by screens restyled in later phases
pub fn card<'a, M: 'a>(content: Element<'a, M>) -> Element<'a, M> {
    container(content)
        .width(Fill)
        .padding(appearance::SPACE_L)
        .style(|theme: &Theme| container::Style {
            background: Some(iced::Background::Color(appearance::surface_card(theme))),
            border: iced::Border {
                width: 1.0,
                color: appearance::border_color(theme),
                radius: appearance::RADIUS_L.into(),
            },
            ..Default::default()
        })
        .into()
}

/// A muted caption title above its content (callers wrap the content in [`card`]).
#[allow(dead_code)] // used by screens restyled in later phases
pub fn section<'a, M: 'a>(title: String, content: Element<'a, M>) -> Element<'a, M> {
    column![
        text(title)
            .size(appearance::FONT_CAPTION)
            .style(|theme: &Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            }),
        content,
    ]
    .spacing(appearance::SPACE_S)
    .into()
}

/// A row inside a card: optional leading element, title, optional subtitle and
/// optional trailing element pushed to the right edge. Single-line rows are
/// 48px tall; rows with a subtitle grow to fit (iced 0.14 has no min-height).
#[allow(dead_code)] // used by screens restyled in later phases
pub fn list_row<'a, M: 'a>(
    leading: Option<Element<'a, M>>,
    title: String,
    subtitle: Option<String>,
    trailing: Option<Element<'a, M>>,
) -> Element<'a, M> {
    list_row_widget(
        leading,
        text(title).size(appearance::FONT_BODY).into(),
        subtitle,
        trailing,
    )
}

/// [`list_row`] variant whose title is a custom widget (e.g. `sensitive_text`).
pub fn list_row_widget<'a, M: 'a>(
    leading: Option<Element<'a, M>>,
    title: Element<'a, M>,
    subtitle: Option<String>,
    trailing: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let has_subtitle = subtitle.is_some();

    let mut title_col = column![title].spacing(appearance::SPACE_XS);
    if let Some(subtitle) = subtitle {
        title_col = title_col.push(text(subtitle).size(appearance::FONT_CAPTION).style(
            |theme: &Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            },
        ));
    }

    let mut children: Vec<Element<'a, M>> = Vec::new();
    if let Some(leading) = leading {
        children.push(leading);
    }
    // Fill makes iced size the trailing control first, so long subtitles wrap
    // instead of squeezing the control into one word per line.
    children.push(title_col.width(Fill).into());
    if let Some(trailing) = trailing {
        children.push(trailing);
    }

    let height = if has_subtitle {
        Length::Fit
    } else {
        Length::Fixed(48.0)
    };

    container(
        row(children)
            .spacing(appearance::SPACE_M)
            .align_y(Alignment::Center),
    )
    .width(Fill)
    .height(height)
    .align_y(Alignment::Center)
    .into()
}

/// An app's icon, or its first letter when it has none that can be read.
pub fn app_icon<'a, M: 'a>(icon: Option<&image::Handle>, name: &str, size: f32) -> Element<'a, M> {
    if let Some(icon) = icon {
        return image(icon.clone()).width(size).height(size).into();
    }
    let letter = name.chars().next().unwrap_or('?').to_uppercase();
    container(
        text(letter.to_string())
            .size(appearance::FONT_SUBHEAD)
            .style(|theme: &Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            }),
    )
    .center(size)
    .style(|theme: &Theme| container::Style {
        border: iced::Border {
            width: 1.0,
            color: appearance::border_color(theme),
            radius: appearance::RADIUS_M.into(),
        },
        ..Default::default()
    })
    .into()
}

/// A list of rows with a thin divider between each pair. Wrap in [`card`] for
/// the surfaced variant.
#[allow(dead_code)] // used by screens restyled in later phases
pub fn list<'a, M: 'a>(rows: Vec<Element<'a, M>>) -> Element<'a, M> {
    let mut col = iced::widget::Column::new().spacing(appearance::SPACE_S);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            col = col.push(divider());
        }
        col = col.push(row);
    }
    col.into()
}

#[allow(dead_code)] // only used by `list`
fn divider<'a, M: 'a>() -> Element<'a, M> {
    rule::horizontal(1)
        .style(|theme: &Theme| rule::Style {
            color: appearance::border_color(theme),
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // used by screens restyled in later phases
pub enum StatusKind {
    Ok,
    Warning,
    Danger,
    Neutral,
    Info,
}

#[allow(dead_code)] // only used by `status_pill`
impl StatusKind {
    fn color(self, theme: &Theme) -> iced::Color {
        let palette = theme.seed();
        match self {
            StatusKind::Ok => palette.success,
            StatusKind::Warning => palette.warning,
            StatusKind::Danger => palette.danger,
            StatusKind::Neutral => palette.text,
            StatusKind::Info => palette.primary,
        }
    }

    /// Orange is hard to read on its own tint.
    fn text_color(self, theme: &Theme) -> iced::Color {
        match self {
            StatusKind::Info => theme.seed().text,
            _ => self.color(theme),
        }
    }
}

/// A small rounded pill: coloured caption text on a tint of the same colour.
#[allow(dead_code)] // used by screens restyled in later phases
pub fn status_pill<'a, M: 'a>(kind: StatusKind, label: String) -> Element<'a, M> {
    container(
        text(label)
            .size(appearance::FONT_CAPTION)
            .wrapping(text::Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(kind.text_color(theme)),
            }),
    )
    .padding(
        iced::Padding::ZERO
            .vertical(appearance::SPACE_XS)
            .horizontal(appearance::SPACE_S),
    )
    .style(move |theme: &Theme| container::Style {
        background: Some(iced::Background::Color(kind.color(theme).scale_alpha(appearance::PILL_TINT))),
        border: iced::Border {
            radius: appearance::RADIUS_L.into(),
            ..Default::default()
        },
        ..Default::default()
    })
    .into()
}

/// Keeps the text of an empty state in short, centred lines. The scene fits in it.
pub const EMPTY_MAX_WIDTH: f32 = 460.0;

/// Why nothing can be installed yet: `otherwise`, unless a device only has to be unlocked.
pub fn no_device_text<'a>(to_unlock: Option<&str>, otherwise: Cow<'a, str>) -> Cow<'a, str> {
    match to_unlock {
        Some(name) => t!("unlock_device", name = name),
        None => otherwise,
    }
}

/// A centered empty-state block: a drawing, title, muted body, optional action.
pub fn empty_state<'a, M: 'a>(
    drawing: Element<'a, M>,
    title: String,
    body: String,
    action: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let mut col = column![
        drawing,
        text(title)
            .font(appearance::bold_font())
            .size(appearance::FONT_SUBHEAD),
        text(body)
            .size(appearance::FONT_BODY)
            .align_x(Alignment::Center)
            .style(|theme: &Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            }),
    ]
    .width(iced::Length::Fit.max(EMPTY_MAX_WIDTH))
    .spacing(appearance::SPACE_M)
    .align_x(Alignment::Center);

    if let Some(action) = action {
        col = col.push(action);
    }

    container(col)
        .width(Fill)
        .align_x(iced::alignment::Horizontal::Center)
        .padding(appearance::SPACE_XL)
        .into()
}

/// A sidebar navigation entry, 36px tall with RADIUS_M corners. The icon of the selected one
/// is orange, on a neutral background. `msg` is `None`
/// while navigation is disabled (e.g. during a running install).
pub fn nav_item<'a, M: Clone + 'a>(
    icon: &'static str,
    label: String,
    selected: bool,
    badge: Option<u32>,
    msg: Option<M>,
) -> Element<'a, M> {
    let mut content = row![
        appearance::icon(icon).style(move |theme: &Theme| text::Style {
            color: selected.then(|| theme.seed().primary),
        }),
        // Fill pushes the badge to the right edge, and wraps a long label instead of
        // squeezing the badge.
        text(label).size(appearance::FONT_BODY).width(Fill),
    ]
    .spacing(appearance::SPACE_S)
    .align_y(Alignment::Center)
    .width(Fill)
    // The button has a fixed height; the row must fill it for align_y to center the label.
    .height(Fill);

    if let Some(count) = badge {
        content = content.push(
            container(
                text(count.to_string())
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.seed().background),
                    }),
            )
            .padding(
                iced::Padding::ZERO
                    .vertical(1.0)
                    .horizontal(appearance::SPACE_S),
            )
            .style(|theme: &Theme| container::Style {
                background: Some(iced::Background::Color(theme.seed().primary)),
                border: iced::Border {
                    radius: appearance::RADIUS_L.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
        );
    }

    button(content)
        .width(Fill)
        .height(36.0)
        .padding(iced::Padding::ZERO.horizontal(appearance::SPACE_M))
        .on_press_maybe(msg)
        .style(move |theme: &Theme, status: button::Status| {
            let palette = theme.seed();
            let (background, text_color) = match status {
                button::Status::Disabled => {
                    (iced::Color::TRANSPARENT, appearance::muted_text(theme))
                }
                _ if selected => (palette.text.scale_alpha(0.10), palette.text),
                button::Status::Hovered | button::Status::Pressed => {
                    (palette.text.scale_alpha(0.06), palette.text)
                }
                button::Status::Active => (iced::Color::TRANSPARENT, palette.text),
            };
            button::Style {
                background: Some(iced::Background::Color(background)),
                text_color,
                border: iced::Border {
                    radius: appearance::RADIUS_M.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
        .into()
}

/// How wide a dialog may be, unless its content needs more.
pub const MODAL_WIDTH: f32 = 460.0;

/// Full-size container with a semi-transparent black backdrop centering a card.
pub fn modal<'a, M: 'a>(content: Element<'a, M>, max_width: f32) -> Element<'a, M> {
    // iced's scrollbar floats over the content; keep a gutter so it never covers buttons.
    let content = container(content).padding(iced::Padding {
        right: appearance::SCROLLBAR_GUTTER,
        ..iced::Padding::ZERO
    });
    let card = container(
        scrollable(content)
            .direction(appearance::thin_scrollbar())
            .style(appearance::s_scrollable)
            .height(iced::Length::Fit),
    )
    .padding(appearance::SPACE_L)
    .width(iced::Length::Fit.max(max_width))
    .style(|theme: &Theme| container::Style {
        background: Some(iced::Background::Color(appearance::surface_card(theme))),
        border: iced::Border {
            width: 1.0,
            color: appearance::border_color(theme),
            radius: appearance::RADIUS_L.into(),
        },
        ..Default::default()
    });

    // `opaque` makes the backdrop swallow clicks so the UI behind the dialog stays inert.
    opaque(
        container(card)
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
            }),
    )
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
        .size(appearance::FONT_SUBHEAD);

    let body_text = text(body);

    let confirm_button = if destructive {
        button(text(confirm_label))
            .on_press(on_confirm)
            .style(appearance::d_button)
    } else {
        button(text(confirm_label))
            .on_press(on_confirm)
            .style(appearance::p_button)
    };

    let actions = row![
        container(text("")).width(Fill),
        button(text(t!("cancel")))
            .on_press(on_cancel)
            .style(appearance::s_button),
        confirm_button,
    ]
    .spacing(appearance::SPACE_M)
    .align_y(Alignment::Center);

    let content = iced::widget::Column::new()
        .push(title_text)
        .push(body_text)
        .push(actions)
        .spacing(appearance::SPACE_M);

    modal(content.into(), MODAL_WIDTH)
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

/// An install or a refresh in progress.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub title: String,
    /// What it is doing right now.
    pub step: Option<String>,
    pub percent: i32,
}

/// The strip at the top of the window while something runs in the background.
pub fn activity_bar<'a, M: 'a>(activity: Activity) -> Element<'a, M> {
    let mut line = row![
        text(activity.title)
            .font(appearance::bold_font())
            .size(appearance::FONT_CAPTION)
            .wrapping(text::Wrapping::None)
    ]
    .spacing(appearance::SPACE_S)
    .align_y(Alignment::Center);
    if let Some(step) = activity.step {
        line = line.push(
            text(step)
                .size(appearance::FONT_CAPTION)
                .wrapping(text::Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                }),
        );
    }
    let percent = text(format!("{}%", activity.percent))
        .font(appearance::bold_font())
        .size(appearance::FONT_CAPTION);

    container(column![
        row![container(line).width(Fill).clip(true), percent]
            .spacing(appearance::SPACE_M)
            .padding(iced::Padding::ZERO
                    .vertical(appearance::SPACE_S)
                    .horizontal(appearance::SPACE_L)),
        progress_bar(0.0..=100.0, activity.percent as f32)
            .girth(3)
            .style(appearance::s_progress),
    ])
    .style(|theme: &Theme| container::Style {
        background: Some(appearance::surface_sidebar(theme).into()),
        ..Default::default()
    })
    .into()
}

/// A small round marker for steps and messages: filled for a result, outlined before that.
/// `glyph` is an icon or a character.
pub fn marker<'a, M: 'a>(
    glyph: iced::widget::Text<'a>,
    color: fn(&Theme) -> iced::Color,
    is_filled: bool,
) -> Element<'a, M> {
    let glyph = glyph
        .size(11)
        .style(move |theme: &Theme| text::Style {
            color: Some(if is_filled {
                theme.seed().background
            } else {
                color(theme)
            }),
        });
    container(glyph)
        .center(18)
        .style(move |theme: &Theme| container::Style {
            background: is_filled.then(|| color(theme).into()),
            border: iced::border::rounded(9).width(1.5).color(color(theme)),
            ..Default::default()
        })
        .into()
}

/// A message docked at the top of the content, tinted by its kind. It lines up with
/// [`activity_bar`], which may sit right above it.
/// `link` is a part of the text that sends a message when clicked, if the text has it.
pub fn banner_view<'a, M: Clone + 'static>(
    banner: &'a Banner,
    link: (String, M),
    on_dismiss: M,
) -> Element<'a, M> {
    let (glyph, kind): (_, fn(&Theme) -> iced::Color) = match banner.kind {
        BannerKind::Success => (appearance::icon(appearance::CHECK), |theme| {
            theme.seed().success
        }),
        BannerKind::Info => (text("i"), |theme| theme.seed().primary),
        BannerKind::Error => (text("!"), |theme| theme.seed().danger),
    };

    let dismiss = button(appearance::icon(appearance::CLOSE).size(11))
        .on_press(on_dismiss)
        .padding(iced::Padding::ZERO.horizontal(appearance::SPACE_XS))
        .style(|theme: &Theme, status| button::Style {
            text_color: match status {
                button::Status::Hovered | button::Status::Pressed => theme.seed().text,
                _ => appearance::muted_text(theme),
            },
            ..Default::default()
        });

    let (label, on_link) = link;
    let message: Element<'a, M> = match banner.text.split_once(&label) {
        Some((before, after)) => rich_text([
            span(before),
            span(label).link(on_link).underline(true),
            span(after),
        ])
        .on_link_click(|message| message)
        .size(appearance::FONT_CAPTION)
        .width(Fill)
        .into(),
        None => super::selectable_text::selectable_text(banner.text.clone())
            .size(appearance::FONT_CAPTION)
            .into(),
    };

    let content = row![
        marker(glyph, kind, true),
        message,
        dismiss,
    ]
    .spacing(appearance::SPACE_M)
    .align_y(Alignment::Center);

    container(content)
        .width(Fill)
        .padding(iced::Padding::ZERO
                    .vertical(appearance::SPACE_S)
                    .horizontal(appearance::SPACE_L))
        .style(move |theme: &Theme| container::Style {
            background: Some(kind(theme).scale_alpha(0.14).into()),
            ..Default::default()
        })
        .into()
}

/// Red error text the user can select and copy, like text in a browser.
pub fn copyable_error<'a, M: 'a>(message: String, size: f32) -> Element<'a, M> {
    super::selectable_text::selectable_text(message)
        .size(size)
        .danger()
        .into()
}

/// Shown for a device that would not open the apps installed on it.
pub fn developer_mode_hint<'a, M: 'a>(device: &String) -> Element<'a, M> {
    text(t!("developer_mode_needed", device = device).to_string())
        .size(appearance::FONT_CAPTION)
        .align_x(iced::Center)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.seed().warning),
        })
        .into()
}

/// A small "?" icon with a tooltip explaining `text`.
#[allow(dead_code)]
pub fn help<'a, M: 'a>(text_content: String) -> Element<'a, M> {
    let question = text("?")
        .size(appearance::FONT_CAPTION)
        .style(|theme: &Theme| text::Style {
            color: Some(appearance::muted_text(theme)),
        });

    let tooltip_content = container(text(text_content))
        .padding(appearance::SPACE_S)
        .width(iced::Length::Fit.max(280.0))
        .style(|theme: &Theme| container::Style {
            background: Some(iced::Background::Color(appearance::surface_card(theme))),
            border: iced::Border {
                width: 1.0,
                color: appearance::border_color(theme),
                radius: appearance::RADIUS_M.into(),
            },
            ..Default::default()
        });

    tooltip(question, tooltip_content, tooltip::Position::Top).into()
}

/// The label of a button that shows or hides what is under it.
pub fn disclosure<'a, M: 'a>(label: String, is_open: bool) -> Element<'a, M> {
    row![appearance::chevron(is_open), text(label)]
        .spacing(appearance::SPACE_S)
        .align_y(Alignment::Center)
        .into()
}

/// A part of a page that is folded away: `summary` says what is in it while it is closed, and
/// `content` is there once it is open.
pub fn fold<'a, M: Clone + 'a>(
    label: String,
    summary: Option<String>,
    on_press: M,
    content: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let summary = summary.filter(|_| content.is_none()).map(|summary| {
        text(summary)
            .size(appearance::FONT_CAPTION)
            .wrapping(text::Wrapping::None)
            .ellipsis(text::Ellipsis::End)
            .width(Fill)
            .style(|theme: &Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            })
    });
    let header = row![disclosure(label, content.is_some()), summary]
        .spacing(appearance::SPACE_M)
        .align_y(Alignment::Center);
    column![
        button(header)
            .on_press(on_press)
            .style(appearance::s_button)
            .width(Fill)
    ]
    .push(content)
    .spacing(appearance::SPACE_S)
    .into()
}

/// A labeled field: label on top, control in the middle, optional helper text below.
pub fn field<'a, M: 'a>(
    label: String,
    helper: Option<String>,
    control: Element<'a, M>,
) -> Element<'a, M> {
    let mut col = iced::widget::Column::new()
        .push(text(label).size(appearance::FONT_CAPTION))
        .push(control)
        .spacing(appearance::SPACE_XS);

    if let Some(helper_text) = helper {
        col = col.push(
            text(helper_text)
                .size(appearance::FONT_CAPTION)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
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
        .size(appearance::FONT_SUBHEAD)
        .into()
}
