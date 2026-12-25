//! The app's drop-down list. The one of iced only shows plain text in a square box stuck to its
//! button; here the rows are ordinary widgets, so they look like the rest of the app.
//!
//! Whether it is open lives in the widget tree, so no Message plumbing is needed.

use iced::advanced::layout::{self, Layout};
use iced::advanced::shell::Bus;
use iced::advanced::widget::{self, Tree, Widget, tree};
use iced::advanced::{Renderer as _, Shell, mouse, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::text::{self, Ellipsis, Wrapping};
use iced::widget::{Row, button, column, container, row, scrollable};
use iced::Length::{Fill, Fit, Shrink};
use iced::{
    Alignment, Element, Event, Length, Padding, Point, Rectangle, Renderer, Size, Theme, Vector,
    touch,
};

use super::components::{StatusKind, status_pill};
use crate::appearance;

const HEIGHT: f32 = 28.0;
/// Between the button and its list.
const GAP: f32 = 4.0;
/// Around the rows of the list. Their text is right under the one of the button.
const INSET: f32 = appearance::SPACE_XS;
const PADDING: f32 = 10.0;

pub struct Choice<M> {
    pub label: String,
    pub badge: Option<String>,
    pub is_selected: bool,
    pub message: M,
}

pub struct Select<'a, M> {
    button: Element<'a, M>,
    menu: Element<'a, M>,
    /// The placeholder and the rows, as wide as their text, to know how wide the button must be.
    /// Never drawn.
    sizer: Element<'a, M>,
    is_empty: bool,
    width: Length,
    on_open: Option<M>,
}

/// One of several texts. Without any selected, use [`Select::new`] to say what to do.
pub fn select<'a, T: ToString + PartialEq, M: Clone + 'a>(
    selected: Option<T>,
    options: impl IntoIterator<Item = T>,
    on_select: impl Fn(T) -> M,
) -> Select<'a, M> {
    Select::new(texts(selected, options, on_select), String::new())
}

pub fn texts<T: ToString + PartialEq, M>(
    selected: Option<T>,
    options: impl IntoIterator<Item = T>,
    on_select: impl Fn(T) -> M,
) -> Vec<Choice<M>> {
    let choices = options.into_iter().map(|option| Choice {
        label: option.to_string(),
        badge: None,
        is_selected: selected.as_ref() == Some(&option),
        message: on_select(option),
    });
    choices.collect()
}

impl<'a, M: Clone + 'a> Select<'a, M> {
    /// The placeholder shows while nothing is selected.
    pub fn new(choices: Vec<Choice<M>>, placeholder: String) -> Self {
        let placeholder_row = Choice {
            label: placeholder.clone(),
            badge: None,
            is_selected: false,
            message: (),
        };
        let sizer = column(choices.iter().map(|choice| content(choice, Fit).into()))
            .push(content(&placeholder_row, Fit));
        let selected = choices.iter().find(|choice| choice.is_selected);
        let label = selected.map_or(placeholder, |choice| choice.label.clone());
        let is_placeholder = selected.is_none();
        let label = text::Text::new(label)
            .wrapping(Wrapping::None)
            .ellipsis(Ellipsis::Middle)
            .width(Fill)
            .style(move |theme: &Theme| text::Style {
                color: is_placeholder.then(|| appearance::muted_text(theme)),
            });
        let badge = selected.and_then(|choice| choice.badge.clone());
        let badge = badge.map(|badge| status_pill(StatusKind::Neutral, badge));
        let button = row![label].push(badge).push(Element::from(appearance::chevron(true)));

        Self {
            button: container(line(button))
                .padding(Padding::ZERO.horizontal(PADDING))
                .center_y(Fill)
                .into(),
            is_empty: choices.is_empty(),
            sizer: sizer.into(),
            menu: menu(choices),
            width: Shrink,
            on_open: None,
        }
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn on_open(mut self, message: M) -> Self {
        self.on_open = Some(message);
        self
    }
}

fn line<'a, M: 'a>(row: Row<'a, M>) -> Row<'a, M> {
    row.spacing(appearance::SPACE_S).align_y(Alignment::Center)
}

fn content<'a, M: 'a, T>(choice: &Choice<T>, width: Length) -> Row<'a, M> {
    let label = text::Text::new(choice.label.clone())
        .wrapping(Wrapping::None)
        .ellipsis(Ellipsis::Middle)
        .width(width);
    let end: Element<'a, M> = match &choice.badge {
        Some(badge) => status_pill(StatusKind::Neutral, badge.clone()),
        None => appearance::icon(if choice.is_selected { appearance::CHECK } else { "" })
            .style(|theme: &Theme| text::Style {
                color: Some(theme.seed().primary),
            })
            .into(),
    };
    line(row![label, end])
}

fn menu<'a, M: Clone + 'a>(choices: Vec<Choice<M>>) -> Element<'a, M> {
    let rows = choices.into_iter().map(|choice| {
        button(container(content(&choice, Fill)).center_y(Fill))
            .width(Fill)
            .height(HEIGHT + 2.0)
            // The scrollbar of a long list fits in the space on the right.
            .padding(Padding::ZERO.left(PADDING - INSET).right(PADDING))
            .on_press(choice.message)
            .style(move |theme: &Theme, status| {
                appearance::s_row(theme, status, choice.is_selected)
            })
            .into()
    });
    let list = scrollable(column(rows).spacing(2))
        .direction(appearance::thin_scrollbar())
        .style(appearance::s_scrollable)
        .height(Fit);
    container(list)
        .padding(INSET)
        .style(|theme: &Theme| container::Style {
            background: Some(appearance::surface_menu(theme).into()),
            border: iced::Border {
                width: 1.0,
                color: appearance::border_color(theme),
                radius: appearance::RADIUS_L.into(),
            },
            shadow: iced::Shadow {
                color: iced::Color::BLACK.scale_alpha(0.25),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 16.0,
            },
            ..Default::default()
        })
        .into()
}

#[derive(Default)]
struct State {
    is_open: bool,
    is_hovered: bool,
    menu: layout::Node,
}

impl<M: Clone> Widget<M, Theme, Renderer> for Select<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(&mut [
            self.button.as_widget_mut(),
            self.menu.as_widget_mut(),
            self.sizer.as_widget_mut(),
        ]);
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Fixed(HEIGHT))
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        // As high as it needs: a row without space left has no width either.
        let space = Size::new(limits.max.width, f32::INFINITY);
        let loose = layout::Limits::new(Size::ZERO, space);
        let sizer = self.sizer.as_widget_mut();
        let widest = sizer.layout(&mut tree.children[2], renderer, &loose).size().width;
        let size = limits.width(self.width).height(HEIGHT).resolve(
            self.width,
            HEIGHT,
            Size::new((widest + INSET + PADDING * 2.0).ceil(), HEIGHT),
        );
        let limits = layout::Limits::new(size, size);
        self.button.as_widget_mut().layout(&mut tree.children[0], renderer, &limits)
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
        let state = tree.state.downcast_mut::<State>();
        let is_hovered = cursor.is_over(layout.bounds());
        if state.is_hovered != is_hovered {
            state.is_hovered = is_hovered;
            shell.request_redraw();
        }
        if !is_press(event) || !(state.is_open || is_hovered) {
            return;
        }
        // An open list takes every click, so this one closes a list that is still empty.
        state.is_open = !state.is_open;
        if state.is_open {
            if let Some(message) = &self.on_open {
                shell.publish(message.clone());
            }
            shell.capture_event();
        }
        shell.invalidate_overlay();
        shell.request_redraw();
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let has_list = !self.is_empty || self.on_open.is_some();
        if has_list && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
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
        let state = tree.state.downcast_ref::<State>();
        let status = if state.is_open || state.is_hovered {
            button::Status::Hovered
        } else {
            button::Status::Active
        };
        let button = appearance::s_button(theme, status);
        if let Some(background) = button.background {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    border: button.border,
                    ..Default::default()
                },
                background,
            );
        }
        let content = self.button.as_widget();
        content.draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        viewport: &Rectangle,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        let content = self.button.as_widget_mut();
        content.operate(&mut tree.children[0], layout, viewport, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        _viewport: &Rectangle,
        translation: Vector,
        window: Size,
    ) -> Vec<overlay::Element<'b, M, Theme, Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        if !state.is_open || self.is_empty {
            return Vec::new();
        }
        let button = layout.bounds() + translation;
        let above = button.y - GAP * 2.0;
        let below = window.height - button.y - button.height - GAP * 2.0;
        let tree = &mut tree.children[1];
        let space = Size::new(button.width, above.max(below));
        let limits = layout::Limits::new(Size::ZERO, space);
        state.menu = self.menu.as_widget_mut().layout(tree, renderer, &limits);
        let height = state.menu.size().height;
        let y = if height <= below || below >= above {
            button.y + button.height + GAP
        } else {
            button.y - GAP - height
        };
        vec![overlay::Element::new(Box::new(Menu {
            layout: Layout::new(&state.menu).move_to(Point::new(button.x, y)),
            content: &mut self.menu,
            tree,
            is_open: &mut state.is_open,
            window: Rectangle::with_size(window),
        }))]
    }
}

struct Menu<'a, 'b, M> {
    layout: Layout<'b>,
    content: &'b mut Element<'a, M>,
    tree: &'b mut Tree,
    is_open: &'b mut bool,
    window: Rectangle,
}

impl<M> overlay::Overlay<M, Theme, Renderer> for Menu<'_, '_, M> {
    fn update(
        &mut self,
        event: &Event,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, M>,
    ) {
        let is_escape = matches!(
            event,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            })
        );
        let mut is_done = is_escape || (is_press(event) && !cursor.is_over(self.layout.bounds()));
        if is_done {
            // What is under the list must not react to the click that closes it.
            shell.capture_event();
        } else {
            let mut messages = Bus::new();
            let mut local = shell.local(&mut messages);
            let content = self.content.as_widget_mut();
            let layout = self.layout;
            content.update(self.tree, event, layout, cursor, renderer, &mut local, &self.window);
            is_done = !local.is_empty();
            shell.merge(local, |message| message);
        }
        if is_done {
            *self.is_open = false;
            shell.invalidate_overlay();
            shell.request_redraw();
        }
    }

    fn mouse_interaction(&self, cursor: mouse::Cursor, renderer: &Renderer) -> mouse::Interaction {
        let content = self.content.as_widget();
        let interaction =
            content.mouse_interaction(self.tree, self.layout, cursor, &self.window, renderer);
        // Not the cursor of what is under the list.
        if interaction == mouse::Interaction::None && cursor.is_over(self.layout.bounds()) {
            mouse::Interaction::Idle
        } else {
            interaction
        }
    }

    fn operate(&mut self, renderer: &Renderer, operation: &mut dyn widget::Operation) {
        let content = self.content.as_widget_mut();
        content.operate(self.tree, self.layout, &self.window, renderer, operation);
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        cursor: mouse::Cursor,
    ) {
        renderer.with_layer(self.window, |renderer| {
            let content = self.content.as_widget();
            content.draw(self.tree, renderer, theme, style, self.layout, cursor, &self.window);
        });
    }
}

fn is_press(event: &Event) -> bool {
    matches!(
        event,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. })
    )
}

impl<'a, M: Clone + 'a> From<Select<'a, M>> for Element<'a, M> {
    fn from(select: Select<'a, M>) -> Self {
        Element::new(select)
    }
}
