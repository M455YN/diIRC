//! Shows a picture in its own size, or smaller when there is less room.
//! Iced's own image widget prepares every picture of the list for drawing; this one only those on screen.

use iced::advanced::image::{Image, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{layout, mouse, renderer, Clipboard, Layout, Shell, Widget};
use iced::{window, ContentFit, Element, Event, Length, Rectangle, Renderer, Size, Theme};

use crate::media::Picture;

pub struct Show<'a>(pub &'a Picture);

impl<Message> Widget<Message, Theme, Renderer> for Show<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(ContentFit::ScaleDown.fit(self.0.size, limits.max()))
    }

    /// An animated one goes on, but only on screen; the interface is not built again for its frames.
    fn update(
        &mut self,
        _tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let (Some(film), Event::Window(window::Event::RedrawRequested(now))) = (&self.0.film, event) {
            if layout.bounds().intersects(viewport) {
                if let Some(next) = film.advance(*now) {
                    shell.request_redraw_at(next);
                }
            }
        }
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
            let frame = self.0.film.as_ref().and_then(|film| film.shown());
            renderer.draw_image(Image::new(frame.unwrap_or_else(|| self.0.handle.clone())), bounds, visible);
        }
    }
}

impl<'a, Message: 'a> From<Show<'a>> for Element<'a, Message> {
    fn from(picture: Show<'a>) -> Self {
        Self::new(picture)
    }
}
