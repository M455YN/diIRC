//! Lets something be dragged out of a list. A press without moving still belongs to the content.

use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{layout, mouse, overlay, renderer, Clipboard, Layout, Shell, Widget};
use iced::keyboard::{self, key::Named, Key};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

/// A press that moves less than this is a click.
const START: f32 = 8.0;

/// `on_drag` tells where the pointer is in the window, and `on_drop` that the button was let go there.
pub fn draggable<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    on_drag: impl Fn(Point) -> Message + 'a,
    on_drop: Message,
) -> Element<'a, Message>
where
    Message: Clone,
{
    Element::new(Draggable { content: content.into(), on_drag: Box::new(on_drag), on_drop })
}

struct Draggable<'a, Message> {
    content: Element<'a, Message>,
    on_drag: Box<dyn Fn(Point) -> Message + 'a>,
    on_drop: Message,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// Where the first move after the press was; the content can be scrolled, so the place of the press is not known.
    Pressed(Option<Point>),
    Dragged,
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Draggable<'_, Message> {
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let mut inner = cursor;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if cursor.is_over(layout.bounds()) => {
                *state = State::Pressed(None)
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => match state {
                State::Idle => {}
                State::Pressed(None) => *state = State::Pressed(Some(*position)),
                State::Pressed(Some(start)) if start.distance(*position) < START => {}
                State::Pressed(_) | State::Dragged => {
                    *state = State::Dragged;
                    shell.publish((self.on_drag)(*position));
                }
            },
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let State::Dragged = std::mem::take(state) {
                    shell.publish(self.on_drop.clone());
                    // For the content the pointer has left, so this is no click.
                    inner = mouse::Cursor::Unavailable;
                }
            }
            // The app forgets it too; without this the next move would lift it again.
            Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Escape), .. }) => *state = State::Idle,
            _ => {}
        }
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, inner, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    // Everything else is passed on unchanged.
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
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
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}
