//! Read-only text that can be selected and copied (drag, double-click, Cmd/Ctrl+A, Cmd/Ctrl+C),
//! like text in a browser. iced's `text` widget cannot be selected, so this wraps a
//! `text_editor` whose buffer lives in the widget tree: callers pass a plain `String` and need
//! no extra state or messages. Edit actions are dropped, so the text cannot be changed.

use iced::advanced::layout::{self, Layout};
use iced::advanced::text::highlighter::PlainText;
use iced::advanced::widget::{self, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse, renderer};
use iced::widget::text_editor::{self, Action, Content, TextEditor};
use iced::{Background, Border, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme};

pub struct SelectableText {
    value: String,
    size: f32,
    color: Option<Color>,
}

/// Selectable replacement for `text(value)`.
pub fn selectable_text(value: impl Into<String>) -> SelectableText {
    SelectableText {
        value: value.into(),
        size: crate::appearance::THEME_FONT_SIZE,
        color: None,
    }
}

impl SelectableText {
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    fn editor<'a>(&self, content: &'a Content) -> TextEditor<'a, PlainText, Action> {
        let color = self.color;
        TextEditor::new(content)
            .on_action(|action| action)
            .size(self.size)
            .font(crate::appearance::p_font())
            .padding(0)
            .style(move |theme: &Theme, _status| {
                let palette = theme.palette();
                text_editor::Style {
                    background: Background::Color(Color::TRANSPARENT),
                    border: Border::default(),
                    placeholder: palette.text,
                    value: color.unwrap_or(palette.text),
                    selection: palette.primary.scale_alpha(0.35),
                }
            })
    }
}

struct State {
    value: String,
    content: Content,
}

impl State {
    fn new(value: &str) -> Self {
        Self {
            value: value.to_string(),
            content: Content::with_text(value),
        }
    }
}

impl<M> Widget<M, Theme, Renderer> for SelectableText {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(&self.value))
    }

    fn children(&self) -> Vec<Tree> {
        let state = State::new(&self.value);
        vec![Tree::new(
            &self.editor(&state.content) as &dyn Widget<Action, Theme, Renderer>
        )]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.value != self.value {
            *state = State::new(&self.value);
        }
        let editor = self.editor(&state.content);
        tree.children[0].diff(&editor as &dyn Widget<Action, Theme, Renderer>);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_ref::<State>();
        let mut editor = self.editor(&state.content);
        Widget::<Action, Theme, Renderer>::layout(
            &mut editor,
            &mut tree.children[0],
            renderer,
            limits,
        )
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
        let editor = self.editor(&state.content);
        Widget::<Action, Theme, Renderer>::draw(
            &editor,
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
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let mut actions = Vec::new();
        {
            let state = tree.state.downcast_ref::<State>();
            let mut editor = self.editor(&state.content);
            let mut inner = Shell::new(&mut actions);
            Widget::<Action, Theme, Renderer>::update(
                &mut editor,
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                &mut inner,
                viewport,
            );
            // The editor's own messages are actions handled below; forward everything else.
            if inner.is_event_captured() {
                shell.capture_event();
            }
            if inner.is_layout_invalid() {
                shell.invalidate_layout();
            }
            if inner.are_widgets_invalid() {
                shell.invalidate_widgets();
            }
            shell.request_redraw_at(inner.redraw_request());
            shell.request_input_method(inner.input_method());
        }

        if actions.is_empty() {
            return;
        }
        let state = tree.state.downcast_mut::<State>();
        for action in actions {
            // Selection and movement only: the text stays read-only.
            if !action.is_edit() {
                state.content.perform(action);
            }
        }
        shell.request_redraw();
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let editor = self.editor(&state.content);
        Widget::<Action, Theme, Renderer>::mouse_interaction(
            &editor,
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let mut editor = self.editor(&state.content);
        Widget::<Action, Theme, Renderer>::operate(
            &mut editor,
            &mut tree.children[0],
            layout,
            renderer,
            operation,
        );
    }
}

impl<'a, M: 'a> From<SelectableText> for Element<'a, M> {
    fn from(widget: SelectableText) -> Self {
        Element::new(widget)
    }
}
