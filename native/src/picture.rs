//! Shows a picture in its own size, or smaller when there is less room.
//! Iced's own image widget prepares every picture of the list for drawing; this one only those on screen.

use iced::advanced::image::{Image, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{layout, mouse, renderer, Layout, Widget};
use iced::{ContentFit, Element, Length, Rectangle, Renderer, Size, Theme};

use crate::media::Picture;

pub struct Show<'a>(pub &'a Picture);

impl<Message> Widget<Message, Theme, Renderer> for Show<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(ContentFit::ScaleDown.fit(self.0.size, limits.max()))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if let Some(visible) = bounds.intersection(viewport) {
            renderer.draw_image(Image::new(self.0.handle.clone()), bounds, visible);
        }
    }
}

impl<'a, Message: 'a> From<Show<'a>> for Element<'a, Message> {
    fn from(picture: Show<'a>) -> Self {
        Self::new(picture)
    }
}
