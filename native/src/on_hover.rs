//! Shows more on a row while the pointer is over it, like `hover` of Iced. That one makes the hidden part of every row
//! each time the view is built; here it is made only for the row under the pointer.

use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{layout, mouse, overlay, renderer, Clipboard, Layout, Renderer as _, Shell, Widget};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

pub fn on_hover<'a, Message: 'a>(
    base: impl Into<Element<'a, Message>>,
    make_top: impl Fn() -> Element<'a, Message> + 'a,
) -> Element<'a, Message> {
    Element::new(OnHover { base: base.into(), make_top: Box::new(make_top), top: None })
}

/// The tree has a second child while the top is there, so a new view makes it again.
struct OnHover<'a, Message> {
    base: Element<'a, Message>,
    make_top: Box<dyn Fn() -> Element<'a, Message> + 'a>,
    top: Option<(Element<'a, Message>, layout::Node)>,
}

impl<Message> OnHover<'_, Message> {
    fn open(&mut self, tree: &mut Tree, renderer: &Renderer, size: Size) {
        let mut top = (self.make_top)();
        match tree.children.get_mut(1) {
            Some(tree) => tree.diff(&top),
            None => tree.children.push(Tree::new(&top)),
        }
        let node = top.as_widget_mut().layout(&mut tree.children[1], renderer, &layout::Limits::new(Size::ZERO, size));
        self.top = Some((top, node));
    }
}

/// The top is laid out on its own, at the place of the row.
fn above<'a>(row: Layout<'_>, node: &'a layout::Node) -> Layout<'a> {
    Layout::with_offset(Vector::new(row.position().x, row.position().y), node)
}

impl<Message> Widget<Message, Theme, Renderer> for OnHover<'_, Message> {
    fn tag(&self) -> tree::Tag {
        struct Tag;
        tree::Tag::of::<Tag>()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.base)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.children[0].diff(&self.base);
    }

    fn size(&self) -> Size<Length> {
        self.base.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.base.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let node = self.base.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        if tree.children.len() > 1 {
            self.open(tree, renderer, node.size());
        }
        node
    }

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
        let is_over = cursor.is_over(layout.bounds());
        if is_over != self.top.is_some() {
            if is_over {
                self.open(tree, renderer, layout.bounds().size());
            } else {
                self.top = None;
                tree.children.truncate(1);
            }
            shell.request_redraw();
        }
        if let Some((top, node)) = &mut self.top {
            let place = above(layout, node);
            top.as_widget_mut().update(&mut tree.children[1], event, place, cursor, renderer, clipboard, shell, viewport);
            if shell.is_event_captured() {
                return;
            }
        }
        self.base.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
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
        let Some(bounds) = layout.bounds().intersection(viewport) else { return };
        self.base.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        if let Some((top, node)) = &self.top {
            renderer.with_layer(bounds, |renderer| {
                top.as_widget().draw(&tree.children[1], renderer, theme, style, above(layout, node), cursor, viewport);
            });
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let top = self
            .top
            .as_ref()
            .map(|(top, node)| top.as_widget().mouse_interaction(&tree.children[1], above(layout, node), cursor, viewport, renderer));
        top.filter(|interaction| *interaction != mouse::Interaction::None)
            .unwrap_or_else(|| self.base.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer))
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.base.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let (base, rest) = tree.children.split_first_mut()?;
        let shown = self.base.as_widget_mut().overlay(base, layout, renderer, viewport, translation);
        shown.or_else(|| {
            let (top, node) = self.top.as_mut()?;
            top.as_widget_mut().overlay(rest.first_mut()?, above(layout, node), renderer, viewport, translation)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use iced::advanced::{clipboard, renderer::Headless};
    use iced::widget::space;
    use iced::{Font, Point};

    use super::*;

    #[test]
    fn the_top_is_made_only_for_the_row_under_the_pointer() {
        let renderer = futures::executor::block_on(<Renderer as Headless>::new(Font::DEFAULT, 14.into(), None)).unwrap();
        let limits = layout::Limits::new(Size::ZERO, Size::new(100.0, 20.0));
        let made = Cell::new(0);
        let row = || {
            on_hover::<()>(space().width(100).height(20), || {
                made.set(made.get() + 1);
                space().into()
            })
        };
        let mut first = row();
        let mut tree = Tree::new(&first);
        let node = first.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let point = |row: &mut Element<'_, ()>, tree: &mut Tree, x| {
            let (position, mut messages) = (Point::new(x, 10.0), Vec::new());
            let event = Event::Mouse(mouse::Event::CursorMoved { position });
            let (cursor, mut shell) = (mouse::Cursor::Available(position), Shell::new(&mut messages));
            let view = Rectangle::with_size(limits.max());
            row.as_widget_mut().update(tree, &event, Layout::new(&node), cursor, &renderer, &mut clipboard::Null, &mut shell, &view);
        };
        point(&mut first, &mut tree, 150.0);
        assert_eq!(made.get(), 0);
        point(&mut first, &mut tree, 50.0);
        point(&mut first, &mut tree, 60.0);
        assert_eq!((made.get(), tree.children.len()), (1, 2));
        // A new view, as after every message, has it at once.
        let mut second = row();
        tree.diff(&second);
        second.as_widget_mut().layout(&mut tree, &renderer, &limits);
        assert_eq!((made.get(), tree.children.len()), (2, 2));
        point(&mut second, &mut tree, 150.0);
        assert_eq!((made.get(), tree.children.len()), (2, 1));
    }
}
