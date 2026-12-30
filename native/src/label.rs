//! A short text of a long list, such as a name or a time. Unlike the text of Iced it keeps its shaped letters, which
//! take kilobytes, only while it is close to what is seen.

use std::borrow::Cow;
use std::cell::RefCell;

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{Alignment, Paragraph as _, Renderer as _, Shaping};
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{layout, mouse, renderer, Clipboard, Layout, Shell, Text, Widget};
use iced::widget::text::{LineHeight, Wrapping};
use iced::{alignment, Color, Element, Event, Font, Length, Rectangle, Renderer, Size, Theme};

use crate::chat_text::is_near;

pub struct Label<'a> {
    pub text: Cow<'a, str>,
    pub size: f32,
    pub font: Font,
    pub color: Color,
    pub line_height: LineHeight,
    pub wrapping: Wrapping,
}

type Look = (f32, Font, LineHeight, Wrapping, Size);

#[derive(Default)]
struct State {
    paragraph: RefCell<Option<Paragraph>>,
    /// What was measured last, and its size.
    text: String,
    look: Option<Look>,
    size: Size,
}

impl Label<'_> {
    fn shape(&self, (size, font, line_height, wrapping, bounds): Look) -> Paragraph {
        Paragraph::with_text(Text {
            content: self.text.as_ref(),
            bounds,
            size: size.into(),
            line_height,
            font,
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::default(),
            wrapping,
        })
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Label<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        layout::sized(limits, Length::Shrink, Length::Shrink, |limits| {
            // The height is left out, since it changes between two layouts of the same text.
            let bounds = Size::new(limits.max().width, f32::INFINITY);
            let look = (self.size, self.font, self.line_height, self.wrapping, bounds);
            if state.look != Some(look) || state.text != self.text {
                state.size = self.shape(look).min_bounds();
                state.text.replace_range(.., &self.text);
                state.look = Some(look);
                *state.paragraph.get_mut() = None;
            }
            state.size
        })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let Some(look) = state.look.filter(|_| layout.bounds().intersects(viewport)) else { return };
        let mut paragraph = state.paragraph.borrow_mut();
        let paragraph = paragraph.get_or_insert_with(|| self.shape(look));
        renderer.fill_paragraph(paragraph, layout.position(), self.color, *viewport);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        _: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        _: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if !is_near(layout.bounds(), viewport) {
            *tree.state.downcast_mut::<State>().paragraph.get_mut() = None;
        }
    }
}

impl<'a, Message: 'a> From<Label<'a>> for Element<'a, Message> {
    fn from(label: Label<'a>) -> Self {
        Element::new(label)
    }
}
