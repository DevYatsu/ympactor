//! Text that stays hidden until clicked, for sensitive values (Apple ID emails,
//! device UDIDs). Clicking toggles between the masked and the real value; the
//! revealed flag lives in the widget tree's state, so no Message plumbing is
//! needed and the value re-hides whenever the screen is rebuilt.
//!
//! Like [`super::selectable_text`], this is a custom iced Widget that wraps a
//! `text` child and keeps its own state in the widget tree.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{self, Tree, Widget, tree};
use iced::advanced::{Renderer as _, Shell, mouse, renderer};
use iced::widget::text::{self, Wrapping};
use iced::{Color, Element, Event, Font, Length, Rectangle, Renderer, Size, Theme};

/// How a value is masked while hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mask {
    /// Hide the local part, keep `@domain`. Fixed bullet count so the local
    /// part's length does not leak. Falls back to [`Mask::Full`] without `@`.
    Email,
    /// Hide everything except the last 4 characters (e.g. a UDID's suffix).
    Full,
    /// Draw a same-length placeholder as blurred text, so nothing of the real
    /// value is drawn while hidden.
    Blur,
}

/// Fixed bullets for the email local part: the length must not leak.
const EMAIL_BULLETS: &str = "••••••";
/// Fixed bullets for a fully masked value.
const FULL_BULLETS: &str = "••••••••";
/// Glyphs cycled to build the [`Mask::Blur`] placeholder.
const BLUR_GLYPHS: &[char] = &['K', '7', 'Q', 'X', '4', 'M', 'Z', '9', 'P', 'W'];
/// Offsets and alphas of the stacked copies that fake a blur: iced has no blur filter.
const BLUR_TAPS: &[(f32, f32, f32)] = &[
    (0.0, 0.0, 0.16),
    (-1.5, 0.0, 0.12),
    (1.5, 0.0, 0.12),
    (0.0, -1.5, 0.12),
    (0.0, 1.5, 0.12),
    (-3.0, 0.0, 0.07),
    (3.0, 0.0, 0.07),
    (0.0, -3.0, 0.07),
    (0.0, 3.0, 0.07),
    (-2.0, -2.0, 0.06),
    (2.0, -2.0, 0.06),
    (-2.0, 2.0, 0.06),
    (2.0, 2.0, 0.06),
];

/// Masks an email address, keeping the domain visible, and the first letter of the name with
/// the last one if it is long enough: two accounts often have the same domain.
/// Values without a valid `@` are masked with [`mask_full`].
pub fn mask_email(value: &str) -> String {
    match value.split_once('@') {
        Some((local, domain)) if !local.is_empty() && !domain.is_empty() => {
            let mut ends = local.chars();
            match (ends.next(), ends.next_back()) {
                (Some(first), Some(last)) if ends.count() >= 2 => {
                    format!("{first}{EMAIL_BULLETS}{last}@{domain}")
                }
                (Some(first), Some(_)) => format!("{first}{EMAIL_BULLETS}@{domain}"),
                _ => format!("{EMAIL_BULLETS}@{domain}"),
            }
        }
        _ => mask_full(value),
    }
}

/// Masks everything but the last 4 characters. Values of 4 characters or fewer
/// (including empty) become bullets only.
pub fn mask_full(value: &str) -> String {
    let char_count = value.chars().count();
    if char_count <= 4 {
        FULL_BULLETS.to_string()
    } else {
        let tail: String = value.chars().skip(char_count - 4).collect();
        format!("{FULL_BULLETS}{tail}")
    }
}

/// Same-length stand-in for a blurred value: the real characters are never drawn.
pub fn blur_placeholder(value: &str) -> String {
    let len = value.chars().count().max(4);
    BLUR_GLYPHS.iter().cycle().take(len).collect()
}

pub struct SensitiveText {
    value: String,
    mask: Mask,
    size: f32,
    font: Font,
    wrapping: Wrapping,
    style: Option<Box<dyn Fn(&Theme) -> text::Style>>,
}

/// Sensitive replacement for `text(value)`: hidden until clicked.
pub fn sensitive_text(value: impl Into<String>, mask: Mask) -> SensitiveText {
    SensitiveText {
        value: value.into(),
        mask,
        size: crate::appearance::THEME_FONT_SIZE,
        font: crate::appearance::p_font(),
        wrapping: Wrapping::Word,
        style: None,
    }
}

impl SensitiveText {
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn font(mut self, font: Font) -> Self {
        self.font = font;
        self
    }

    /// Fixed text color. Use [`SensitiveText::style`] for theme-dependent colors.
    pub fn color(self, color: Color) -> Self {
        self.style(move |_theme| text::Style { color: Some(color) })
    }

    /// Theme-dependent text style, e.g. the muted secondary color.
    pub fn style(mut self, style: impl Fn(&Theme) -> text::Style + 'static) -> Self {
        self.style = Some(Box::new(style));
        self
    }

    /// Disables wrapping; long values are clipped by the parent container.
    pub fn no_wrap(mut self) -> Self {
        self.wrapping = Wrapping::None;
        self
    }

    /// The inner `text` widget showing the masked or revealed value.
    fn text_widget(&self, revealed: bool) -> text::Text<'_, Theme> {
        let content = if revealed {
            self.value.clone()
        } else {
            match self.mask {
                Mask::Email => mask_email(&self.value),
                Mask::Full => mask_full(&self.value),
                Mask::Blur => blur_placeholder(&self.value),
            }
        };
        let mut widget = iced::widget::text(content)
            .size(self.size)
            .font(self.font)
            .wrapping(self.wrapping);
        if let Some(style) = &self.style {
            widget = widget.style(move |theme| style(theme));
        }
        widget
    }
}

struct State {
    value: String,
    revealed: bool,
}

impl State {
    fn new(value: &str) -> Self {
        Self {
            value: value.to_string(),
            revealed: false,
        }
    }
}

impl<M> Widget<M, Theme, Renderer> for SensitiveText {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(&self.value))
    }

    fn diff(&mut self, tree: &mut Tree) {
        let revealed = {
            let state = tree.state.downcast_mut::<State>();
            // A different value starts hidden again: a reveal must not leak
            // into another account's or device's data.
            if state.value != self.value {
                *state = State::new(&self.value);
            }
            state.revealed
        };
        let mut widget = self.text_widget(revealed);
        let widget: &mut dyn Widget<(), Theme, Renderer> = &mut widget;
        tree.diff_children(&mut [widget]);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fit, Length::Fit)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let revealed = tree.state.downcast_ref::<State>().revealed;
        let mut widget = self.text_widget(revealed);
        Widget::<(), Theme, Renderer>::layout(&mut widget, &mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let revealed = tree.state.downcast_ref::<State>().revealed;
        if !revealed && self.mask == Mask::Blur {
            let base = self
                .style
                .as_ref()
                .and_then(|style| style(theme).color)
                .unwrap_or(style.text_color);
            for &(dx, dy, alpha) in BLUR_TAPS {
                let widget = self.text_widget(false).color(base.scale_alpha(alpha * 2.0));
                renderer.with_translation(iced::Vector::new(dx, dy), |renderer| {
                    Widget::<(), Theme, Renderer>::draw(
                        &widget,
                        &tree.children[0],
                        renderer,
                        theme,
                        style,
                        layout,
                        cursor,
                        viewport,
                    );
                });
            }
            return;
        }
        let widget = self.text_widget(revealed);
        Widget::<(), Theme, Renderer>::draw(
            &widget,
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        // The inner text widget handles no events; a click anywhere on the
        // text toggles the reveal.
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && cursor.is_over(layout.bounds()) {
                let state = tree.state.downcast_mut::<State>();
                state.revealed = !state.revealed;
                shell.capture_event();
                // Masked and revealed values differ in width.
                shell.invalidate_layout();
                shell.request_redraw();
            }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::Idle
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        viewport: &Rectangle,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        let revealed = tree.state.downcast_ref::<State>().revealed;
        let mut widget = self.text_widget(revealed);
        Widget::<(), Theme, Renderer>::operate(
            &mut widget,
            &mut tree.children[0],
            layout,
            viewport,
            renderer,
            operation,
        );
    }
}

impl<'a, M: 'a> From<SensitiveText> for Element<'a, M> {
    fn from(widget: SensitiveText) -> Self {
        Element::new(widget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_email_tells_accounts_apart() {
        assert_eq!(mask_email("sam.home@example.com"), "s••••••e@example.com");
        assert_eq!(mask_email("sam.work@example.com"), "s••••••k@example.com");
        assert_eq!(mask_email("sam@example.com"), "s••••••@example.com");
        assert_eq!(mask_email("s@example.com"), "••••••@example.com");
    }

    #[test]
    fn mask_email_without_at_falls_back_to_full() {
        assert_eq!(mask_email("00008110-000A29023A7A401E"), "••••••••401E");
    }

    #[test]
    fn mask_email_empty_local_or_domain_falls_back_to_full() {
        assert_eq!(mask_email("@gmail.com"), "••••••••.com");
        assert_eq!(mask_email("user@"), "••••••••ser@");
    }

    #[test]
    fn mask_email_empty_input() {
        assert_eq!(mask_email(""), "••••••••");
    }

    #[test]
    fn mask_email_non_ascii() {
        assert_eq!(mask_email("üser@exämple.com"), "ü••••••r@exämple.com");
    }

    #[test]
    fn blur_placeholder_hides_value_but_keeps_length() {
        let placeholder = blur_placeholder("46CMPZWLN9");
        assert_eq!(placeholder.chars().count(), 10);
        assert_ne!(placeholder, "46CMPZWLN9");
        assert_eq!(blur_placeholder("").chars().count(), 4);
    }

    #[test]
    fn mask_full_keeps_last_four() {
        assert_eq!(mask_full("00008110-000A29023A7A401E"), "••••••••401E");
        assert_eq!(mask_full("abcde"), "••••••••bcde");
    }

    #[test]
    fn mask_full_short_values_are_bullets_only() {
        assert_eq!(mask_full(""), "••••••••");
        assert_eq!(mask_full("abc"), "••••••••");
        assert_eq!(mask_full("abcd"), "••••••••");
    }

    #[test]
    fn mask_full_non_ascii_counts_chars_not_bytes() {
        // "héllo wörld" is 11 chars; the tail keeps "örld".
        assert_eq!(mask_full("héllo wörld"), "••••••••örld");
        // An emoji is a single char: 6 chars total, tail "bcde".
        assert_eq!(mask_full("📱abcde"), "••••••••bcde");
    }
}
