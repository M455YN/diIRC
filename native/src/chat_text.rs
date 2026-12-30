//! The text of a chat line: can be selected with the mouse, also across lines, and has clickable links.

use std::cell::{Ref, RefCell};

use iced::advanced::graphics::text::{cosmic_text, Paragraph};
use iced::advanced::text::{Alignment, Paragraph as _, Renderer as _, Shaping};
use iced::advanced::widget::operation::{Operation, Outcome};
use iced::advanced::widget::{operate, tree, Tree};
use iced::advanced::{layout, mouse, renderer, Clipboard, Layout, Renderer as _, Shell, Text, Widget};
use iced::widget::text::{LineHeight, Span, Wrapping};
use iced::{alignment, keyboard, Color, Element, Event, Fill, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Task, Theme, Vector};

/// A press that moves less than this is a click.
const DRAG: f32 = 4.0;

pub struct ChatText<'a, Message> {
    /// The link of a span is the address it opens.
    pub spans: Vec<Span<'a, String, Font>>,
    pub size: f32,
    pub line_height: LineHeight,
    pub color: Color,
    pub selection: Color,
    pub on_link: fn(String) -> Message,
}

#[derive(Default)]
struct State {
    /// A shaped text takes some 200 bytes per letter, so this is None while the text is out of sight.
    paragraph: RefCell<Option<Paragraph>>,
    /// What it is made with, and its size.
    look: Option<(Size, f32, LineHeight, Font)>,
    size: Size,
    spans: Vec<Span<'static, String, Font>>,
    text: String,
    /// Where the mouse button went down, also outside of this text.
    anchor: Option<Point>,
    /// Selected bytes of `text`.
    selected: Option<(usize, usize)>,
    hovered_link: Option<usize>,
    pressed_link: Option<usize>,
}

impl State {
    fn paragraph(&self) -> Ref<'_, Paragraph> {
        if self.paragraph.borrow().is_none() {
            let (bounds, size, line_height, font) = self.look.expect("a layout before anything else");
            let text = Text {
                content: self.spans.as_slice(),
                bounds,
                size: Pixels(size),
                line_height,
                font,
                align_x: Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: Shaping::Advanced,
                // Long links must break instead of leaving the window.
                wrapping: Wrapping::WordOrGlyph,
            };
            *self.paragraph.borrow_mut() = Some(Paragraph::with_spans(text));
        }
        Ref::map(self.paragraph.borrow(), |paragraph| paragraph.as_ref().expect("made above"))
    }

    /// Forgets the shaped text when it is far from what is seen.
    fn rest(&mut self, bounds: Rectangle, viewport: &Rectangle) {
        if !is_near(bounds, viewport) {
            *self.paragraph.get_mut() = None;
        }
    }
}

/// Whether something is seen, or will be after a little scrolling.
pub fn is_near(bounds: Rectangle, viewport: &Rectangle) -> bool {
    bounds.y < viewport.y + 2.0 * viewport.height && bounds.y + bounds.height > viewport.y - viewport.height
}

/// Collects the selected text of all lines; empty when nothing is selected.
pub fn selected() -> Task<String> {
    struct Collect(Vec<String>);

    impl Operation<String> for Collect {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<String>)) {
            operate(self);
        }

        fn custom(&mut self, _: Option<&iced::advanced::widget::Id>, _: Rectangle, state: &mut dyn std::any::Any) {
            if let Some(state) = state.downcast_ref::<State>() {
                self.0.extend(state.selected.and_then(|(start, end)| state.text.get(start..end)).map(String::from));
            }
        }

        fn finish(&self) -> Outcome<String> {
            // Thin and invisible spaces are not part of the message.
            Outcome::Some(self.0.join("\n").replace(['\u{2009}', '\u{200b}'], ""))
        }
    }

    operate(Collect(Vec::new()))
}

/// The selected part of a text of `len` bytes, for a drag between two points. `hit` finds the byte at a point.
fn select(bounds: Rectangle, a: Point, b: Point, len: usize, hit: impl Fn(Point) -> usize) -> Option<(usize, usize)> {
    let (top, bottom) = if a.y <= b.y { (a, b) } else { (b, a) };
    if bottom.y < bounds.y || top.y >= bounds.y + bounds.height {
        return None;
    }
    let start = if top.y < bounds.y { 0 } else { hit(top) };
    let end = if bottom.y >= bounds.y + bounds.height { len } else { hit(bottom) };
    (start != end).then_some((start.min(end), start.max(end)))
}

impl<Message> Widget<Message, Theme, Renderer> for ChatText<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        layout::sized(limits, Fill, Length::Shrink, |limits| {
            // Shaping text is slow, so it is repeated only when something changed.
            let changed = state.spans != self.spans;
            if changed {
                state.spans = self.spans.iter().cloned().map(Span::to_static).collect();
                state.text = self.spans.iter().map(|span| span.text.as_ref()).collect();
                state.selected = None;
                state.hovered_link = None;
                state.pressed_link = None;
            }
            // The height is left out, since it changes between two layouts of the same text.
            let bounds = Size::new(limits.max().width, f32::INFINITY);
            let look = (bounds, self.size, self.line_height, renderer.default_font());
            if changed || state.look != Some(look) {
                state.look = Some(look);
                *state.paragraph.get_mut() = None;
                let size = state.paragraph().min_bounds();
                state.size = size;
                // Shaped again when it is drawn, which most of the list is not.
                *state.paragraph.get_mut() = None;
            }
            state.size
        })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<State>();
        let paragraph = state.paragraph();
        let origin = bounds.position() - Point::ORIGIN;
        for (index, span) in self.spans.iter().enumerate() {
            if let Some(highlight) = span.highlight {
                for area in paragraph.span_bounds(index) {
                    let position = area.position() - Vector::new(span.padding.left, span.padding.top);
                    let size = area.size() + Size::new(span.padding.x(), span.padding.y());
                    let quad =
                        renderer::Quad { bounds: Rectangle::new(position, size) + origin, border: highlight.border, ..Default::default() };
                    renderer.fill_quad(quad, highlight.background);
                }
            }
            let lines = [(state.hovered_link == Some(index) || span.underline, 1.0), (span.strikethrough, 0.6)];
            for (_, at) in lines.into_iter().filter(|line| line.0) {
                for area in paragraph.span_bounds(index) {
                    let y = if at == 1.0 { area.height - 4.0 } else { (area.height * at).round() };
                    let line = Rectangle { y: area.y + y, height: 1.0, ..area };
                    renderer.fill_quad(renderer::Quad { bounds: line + origin, ..Default::default() }, span.color.unwrap_or(self.color));
                }
            }
        }
        if let Some((start, end)) = state.selected {
            for run in paragraph.buffer().layout_runs() {
                let cursor = |index| cosmic_text::Cursor::new(run.line_i, index);
                if let Some((x, width)) = run.highlight(cursor(start), cursor(end)).filter(|(_, width)| *width > 0.0) {
                    let area = Rectangle { x, y: run.line_top, width, height: run.line_height };
                    renderer.fill_quad(renderer::Quad { bounds: area + origin, ..Default::default() }, self.selection);
                }
            }
        }
        renderer.fill_paragraph(&paragraph, bounds.position(), self.color, *viewport);
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, _renderer: &Renderer, operation: &mut dyn Operation) {
        operation.custom(None, layout.bounds(), tree.state.downcast_mut::<State>());
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        state.rest(bounds, viewport);
        let link_at = |state: &State| {
            // First the place, so that only the text under the pointer is shaped.
            let place = cursor.position_in(bounds)?;
            let span = state.paragraph().hit_span(place)?;
            self.spans.get(span)?.link.as_ref().map(|_| span)
        };
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                // The list hides the pointer from its lines when it is outside of the list.
                state.anchor = cursor.position();
                state.pressed_link = link_at(state);
                if state.selected.take().is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let (Some(anchor), Some(position)) = (state.anchor, cursor.position()) {
                    let hit = |point: Point| {
                        let cursor = state.paragraph().buffer().hit(point.x - bounds.x, point.y - bounds.y);
                        cursor.map_or(state.text.len(), |cursor| cursor.index)
                    };
                    let moved = state.selected.is_some() || anchor.distance(position) >= DRAG;
                    let selected = if moved { select(bounds, anchor, position, state.text.len(), hit) } else { None };
                    if selected != state.selected {
                        state.selected = selected;
                        shell.request_redraw();
                    }
                }
                let hovered = link_at(state);
                if hovered != state.hovered_link {
                    state.hovered_link = hovered;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let pressed = state.pressed_link.take();
                if pressed.is_some() && pressed == link_at(state) && state.selected.is_none() {
                    if let Some(link) = pressed.and_then(|index| self.spans[index].link.clone()) {
                        shell.publish((self.on_link)(link));
                    }
                }
                state.anchor = None;
            }
            // Typing moves on to the message field, so a later Ctrl+C must not copy the old selection.
            Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Character(_), .. }) if !is_copy(event) => {
                if state.selected.take().is_some() {
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _: &Rectangle, _: &Renderer) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            mouse::Interaction::None
        } else if tree.state.downcast_ref::<State>().hovered_link.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::Text
        }
    }
}

impl<'a, Message: 'a> From<ChatText<'a, Message>> for Element<'a, Message> {
    fn from(text: ChatText<'a, Message>) -> Self {
        Element::new(text)
    }
}

/// Whether this is Ctrl+C.
pub fn is_copy(event: &Event) -> bool {
    matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, .. })
        if modifiers.command() && key.to_latin(*physical_key) == Some('c'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ctrl_c_copies() {
        let press = |letter: &str, modifiers| {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Character(letter.into()),
                modified_key: keyboard::Key::Character(letter.into()),
                physical_key: keyboard::key::Physical::Unidentified(keyboard::key::NativeCode::Unidentified),
                location: keyboard::Location::Standard,
                modifiers,
                text: None,
                repeat: false,
            })
        };
        assert!(is_copy(&press("c", keyboard::Modifiers::COMMAND)));
        assert!(!is_copy(&press("c", keyboard::Modifiers::empty())));
        assert!(!is_copy(&press("v", keyboard::Modifiers::COMMAND)));
    }

    #[test]
    fn a_drag_selects_across_lines_in_both_directions() {
        // Ten bytes, ten pixels wide each, in one row of 20 pixels at y = 100.
        let bounds = Rectangle { x: 0.0, y: 100.0, width: 100.0, height: 20.0 };
        let drag = |a: (f32, f32), b: (f32, f32)| {
            let selected = select(bounds, a.into(), b.into(), 10, |point| (point.x / 10.0) as usize);
            assert_eq!(selected, select(bounds, b.into(), a.into(), 10, |point| (point.x / 10.0) as usize));
            selected
        };
        assert_eq!(drag((20.0, 110.0), (60.0, 105.0)), Some((2, 6)), "inside the line");
        assert_eq!(drag((20.0, 50.0), (60.0, 110.0)), Some((0, 6)), "from a line above");
        assert_eq!(drag((20.0, 110.0), (60.0, 300.0)), Some((2, 10)), "to a line below");
        assert_eq!(drag((20.0, 50.0), (60.0, 300.0)), Some((0, 10)), "over the whole line");
        assert_eq!(drag((20.0, 10.0), (60.0, 90.0)), None, "above");
        assert_eq!(drag((20.0, 120.0), (60.0, 130.0)), None, "below");
        assert_eq!(drag((21.0, 110.0), (22.0, 110.0)), None, "within one letter");
    }
}
