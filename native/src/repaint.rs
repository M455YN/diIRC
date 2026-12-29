//! Makes a long list cheap to scroll and to add to.
//!
//! Iced's software renderer repaints the old and new place of every moved text. In a full-screen chat
//! that is some 60 small areas per step, and each one clears a mask as big as the window and draws the
//! texts in it again. When the bounds of a layer change, Iced repaints the whole layer once instead.
//!
//! Iced also matches rows by their position. When the oldest line goes and a new one comes, every row
//! would get the state of its neighbour, which loses the selection and prepares all texts again.

use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{layout, mouse, overlay, renderer, Clipboard, Layout, Renderer as _, Shell, Widget};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

/// Wraps the content of a `scrollable`.
pub fn as_one_area<'a, Message: 'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    as_log(content, 0)
}

/// The same for a column with one heading and rows below it, where `first` is the number of the first
/// row. The rows below keep their state when it grows.
pub fn as_log<'a, Message: 'a>(content: impl Into<Element<'a, Message>>, first: i64) -> Element<'a, Message> {
    Element::new(OneArea { content: content.into(), first })
}

/// The visible part, with a right edge that differs after each scroll by too little to change a pixel.
fn layer_bounds(visible: &Rectangle) -> Rectangle {
    Rectangle { width: visible.width - visible.y.rem_euclid(61.0) / 61.0 * 0.25, ..*visible }
}

struct OneArea<'a, Message> {
    content: Element<'a, Message>,
    first: i64,
}

/// The number of the first row when the list was last shown.
struct First(i64);

impl<Message> Widget<Message, Theme, Renderer> for OneArea<'_, Message> {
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
        renderer.with_layer(layer_bounds(viewport), |renderer| {
            self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        });
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<First>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(First(self.first))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let first = std::mem::replace(&mut tree.state.downcast_mut::<First>().0, self.first);
        let rows = &mut tree.children[0].children;
        let gone = usize::try_from(self.first - first).unwrap_or(0).min(rows.len().saturating_sub(1));
        if gone > 0 {
            rows.drain(1..=gone);
        }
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
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scroll_step_changes_the_layer_by_less_than_half_a_pixel() {
        let at = |y| layer_bounds(&Rectangle { x: 320.0, y, width: 1360.0, height: 900.0 });
        for start in [0.0, 17.0, 30_000.0] {
            for step in [1.0, 20.0, 60.0, 120.0, 180.0] {
                assert_ne!(at(start).width, at(start + step).width, "{start} + {step}");
            }
            assert!((1359.5..=1360.0).contains(&at(start).width));
        }
    }
}
