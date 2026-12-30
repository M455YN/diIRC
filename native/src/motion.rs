//! Short movements: buttons that light up, switches, windows and menus that appear, and a turning icon.
//!
//! All of it happens inside of the widgets: the interface is not built again for each step, and nothing is drawn once a
//! movement is over. Without animations in the settings of Windows everything changes at once.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use iced::advanced::svg::Renderer as _;
use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{layout, mouse, overlay, renderer, svg, Clipboard, Layout, Renderer as _, Shell, Widget};
use iced::animation::Easing;
use iced::widget::button::{primary, Button as Raw};
use iced::{
    border, touch, window, Animation, Background, Border, Color, Element, Event, Length, Padding, Rectangle, Renderer, Shadow, Size, Theme,
    Vector,
};

pub use iced::widget::button::{Status, Style};

const LONG: Duration = Duration::from_millis(130);
/// 60 steps a second; the software renderer would draw as many as it can.
const STEP: Duration = Duration::from_millis(16);
/// One turn of a turning icon, as in the Tauri client.
const TURN: Duration = Duration::from_secs(1);
const TURN_STEPS: u32 = 30;
/// How far a window rises while it appears.
const RISE: f32 = 12.0;

/// Whether the user wants animations: "Animation effects" in the settings of Windows.
// shortcut: always on elsewhere, ask the desktop portal when someone on Linux wants them off.
#[cfg(windows)]
fn is_wanted() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, value: *mut std::ffi::c_void, update: u32) -> i32;
    }
    const GET_CLIENT_AREA_ANIMATION: u32 = 0x1042;
    let mut is_on = 1i32;
    // SAFETY: this action writes one BOOL to the given place.
    let is_known = unsafe { SystemParametersInfoW(GET_CLIENT_AREA_ANIMATION, 0, (&raw mut is_on).cast(), 0) };
    is_known == 0 || is_on != 0
}

#[cfg(not(windows))]
fn is_wanted() -> bool {
    true
}

/// Something that goes from off to on or back.
struct Move {
    raw: Animation<bool>,
    now: Instant,
}

impl Move {
    fn new(is_on: bool) -> Self {
        Self { raw: Animation::new(is_on).duration(LONG).easing(Easing::EaseOut), now: Instant::now() }
    }

    /// Goes on with the movement. `at_once` skips it.
    fn update<Message>(&mut self, is_on: bool, at_once: bool, event: &Event, shell: &mut Shell<'_, Message>) {
        let frame = if let Event::Window(window::Event::RedrawRequested(now)) = event { Some(*now) } else { None };
        if self.raw.value() != is_on {
            if at_once || !is_wanted() {
                *self = Self::new(is_on);
            } else {
                self.raw.go_mut(is_on, frame.unwrap_or_else(Instant::now));
            }
            shell.request_redraw();
        }
        if let Some(now) = frame {
            self.now = now;
            if self.raw.is_animating(now) {
                shell.request_redraw_at(now + STEP);
            }
        }
    }

    /// From 0 to 1.
    fn part(&self) -> f32 {
        self.raw.interpolate(0.0, 1.0, self.now)
    }
}

fn between(from: f32, to: f32, part: f32) -> f32 {
    from + (to - from) * part
}

fn color(from: Color, to: Color, part: f32) -> Color {
    Color { r: between(from.r, to.r, part), g: between(from.g, to.g, part), b: between(from.b, to.b, part), a: between(from.a, to.a, part) }
}

/// Nothing is the other colour, fully transparent. Gradients change at once.
fn background(from: Option<Background>, to: Option<Background>, part: f32) -> Option<Background> {
    let clear = |other: Color| Color { a: 0.0, ..other };
    match (from, to) {
        (Some(Background::Color(from)), Some(Background::Color(to))) => Some(color(from, to, part).into()),
        (None, Some(Background::Color(to))) if part > 0.0 => Some(color(clear(to), to, part).into()),
        (Some(Background::Color(from)), None) if part < 1.0 => Some(color(from, clear(from), part).into()),
        _ => {
            if part > 0.0 {
                to
            } else {
                from
            }
        }
    }
}

fn mix(from: Style, to: Style, part: f32) -> Style {
    let radius = |of: fn(border::Radius) -> f32| between(of(from.border.radius), of(to.border.radius), part);
    let radius = border::Radius {
        top_left: radius(|r| r.top_left),
        top_right: radius(|r| r.top_right),
        bottom_right: radius(|r| r.bottom_right),
        bottom_left: radius(|r| r.bottom_left),
    };
    Style {
        background: background(from.background, to.background, part),
        text_color: color(from.text_color, to.text_color, part),
        border: Border {
            color: color(from.border.color, to.border.color, part),
            width: between(from.border.width, to.border.width, part),
            radius,
        },
        ..to
    }
}

type Look<'a> = Box<dyn Fn(&Theme, Status) -> Style + 'a>;

/// A button of Iced whose look changes gradually when the pointer comes and goes.
pub struct Button<'a, Message> {
    raw: Raw<'a, Message>,
    look: Look<'a>,
    can_press: bool,
}

pub fn button<'a, Message: Clone + 'a>(content: impl Into<Element<'a, Message>>) -> Button<'a, Message> {
    Button { raw: Raw::new(content), look: Box::new(primary), can_press: false }
}

impl<'a, Message: Clone + 'a> Button<'a, Message> {
    pub fn padding(self, padding: impl Into<Padding>) -> Self {
        Self { raw: self.raw.padding(padding), ..self }
    }

    pub fn width(self, width: impl Into<Length>) -> Self {
        Self { raw: self.raw.width(width), ..self }
    }

    pub fn height(self, height: impl Into<Length>) -> Self {
        Self { raw: self.raw.height(height), ..self }
    }

    pub fn style(self, look: impl Fn(&Theme, Status) -> Style + 'a) -> Self {
        Self { look: Box::new(look), ..self }
    }

    pub fn on_press(self, message: Message) -> Self {
        self.on_press_maybe(Some(message))
    }

    pub fn on_press_with(self, message: impl Fn() -> Message + 'a) -> Self {
        Self { can_press: true, raw: self.raw.on_press_with(message), ..self }
    }

    pub fn on_press_maybe(self, message: Option<Message>) -> Self {
        Self { can_press: message.is_some(), raw: self.raw.on_press_maybe(message), ..self }
    }
}

impl<'a, Message: Clone + 'a> From<Button<'a, Message>> for Element<'a, Message> {
    fn from(button: Button<'a, Message>) -> Self {
        let style = Rc::new(Cell::new(Style::default()));
        let current = style.clone();
        let content = button.raw.style(move |_, _| current.get()).into();
        Element::new(Moving { content, kind: Kind::Light { look: button.look, can_press: button.can_press, style } })
    }
}

/// How much of a window is already there, from 0 to 1.
#[derive(Clone, Default)]
pub struct Shown(Rc<Cell<f32>>);

impl Shown {
    pub fn part(&self) -> f32 {
        self.0.get()
    }
}

/// Counts for the whole layer of a window how much of it is there.
pub fn appear<'a, Message: 'a>(content: impl Into<Element<'a, Message>>, shown: Shown) -> Element<'a, Message> {
    Element::new(Moving { content: content.into(), kind: Kind::Appear(shown) })
}

/// The card of a window: it rises, and what is on it shows through its `color`.
pub fn rise<'a, Message: 'a>(content: impl Into<Element<'a, Message>>, shown: Shown, color: Color, radius: f32) -> Element<'a, Message> {
    Element::new(Moving { content: content.into(), kind: Kind::Rise { shown, color, radius } })
}

/// A menu that slides out from its top or, with `up`, from its bottom.
pub fn unfold<'a, Message: 'a>(content: impl Into<Element<'a, Message>>, up: bool) -> Element<'a, Message> {
    Element::new(Moving { content: content.into(), kind: Kind::Unfold { up } })
}

enum Kind<'a> {
    Light { look: Look<'a>, can_press: bool, style: Rc<Cell<Style>> },
    Appear(Shown),
    Rise { shown: Shown, color: Color, radius: f32 },
    Unfold { up: bool },
}

struct Moving<'a, Message> {
    content: Element<'a, Message>,
    kind: Kind<'a>,
}

impl<Message> Widget<Message, Theme, Renderer> for Moving<'_, Message> {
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
        let part = tree.state.downcast_ref::<Move>().part();
        let bounds = layout.bounds();
        let draw =
            |renderer: &mut Renderer| self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        match &self.kind {
            Kind::Light { look, can_press, style } => {
                style.set(match (can_press, part) {
                    (false, _) => look(theme, Status::Disabled),
                    (true, part) if part <= 0.0 => look(theme, Status::Active),
                    (true, part) if part >= 1.0 => look(theme, Status::Hovered),
                    (true, part) => mix(look(theme, Status::Active), look(theme, Status::Hovered), part),
                });
                draw(renderer);
            }
            Kind::Appear(shown) => {
                shown.0.set(part);
                draw(renderer);
            }
            Kind::Rise { shown, color, radius } if shown.part() < 1.0 => {
                let left = 1.0 - shown.part();
                // Whole pixels, or every text would be prepared again.
                renderer.with_translation(Vector::new(0.0, (left * RISE).round()), |renderer| {
                    draw(renderer);
                    // A layer of its own, as texts are drawn after everything else.
                    renderer.with_layer(bounds, |renderer| {
                        let quad = renderer::Quad { bounds, border: border::rounded(*radius), shadow: Shadow::default(), snap: true };
                        renderer.fill_quad(quad, color.scale_alpha(left));
                    });
                });
            }
            Kind::Unfold { up } if part < 1.0 => {
                let hidden = ((1.0 - part) * 0.5 * bounds.height).round();
                let (top, moved) = if *up { (bounds.y + hidden, hidden) } else { (bounds.y, -hidden) };
                renderer.with_layer(Rectangle { y: top, height: bounds.height - hidden, ..bounds }, |renderer| {
                    renderer.with_translation(Vector::new(0.0, moved), draw);
                });
            }
            Kind::Rise { .. } | Kind::Unfold { .. } => draw(renderer),
        }
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Move>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Move::new(false))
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
        let is_on = match &self.kind {
            Kind::Light { can_press, .. } => *can_press && cursor.is_over(layout.bounds()),
            Kind::Appear(_) | Kind::Unfold { .. } => true,
            Kind::Rise { .. } => return,
        };
        tree.state.downcast_mut::<Move>().update(is_on, false, event, shell);
    }

    // Everything else is passed on unchanged.
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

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

/// How a switch looks when it is off or on.
#[derive(Clone, Copy)]
pub struct Paint {
    pub back: Color,
    pub frame: Color,
    pub knob: Color,
}

/// A switch whose knob slides over when it is clicked.
pub fn switch<'a, Message: 'a>(value: bool, off: Paint, on: Paint, message: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
    Element::new(Switch { value, off, on, message })
}

struct Switch<F> {
    value: bool,
    off: Paint,
    on: Paint,
    message: F,
}

struct Slide {
    knob: Move,
    /// Another switch can take the place of this one, which must not look like a movement.
    clicked: bool,
}

const SWITCH: Size = Size::new(42.0, 21.0);

impl<Message, F: Fn(bool) -> Message> Widget<Message, Theme, Renderer> for Switch<F> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Slide>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Slide { knob: Move::new(self.value), clicked: false })
    }

    fn size(&self) -> Size<Length> {
        Size::new(SWITCH.width.into(), SWITCH.height.into())
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(SWITCH)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let slide = tree.state.downcast_mut::<Slide>();
        let is_press = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) | Event::Touch(touch::Event::FingerPressed { .. })
        );
        let at_once = !slide.clicked;
        if self.value != slide.knob.raw.value() {
            slide.clicked = false;
        }
        slide.knob.update(self.value, at_once, event, shell);
        if is_press {
            slide.clicked = cursor.is_over(layout.bounds());
            if slide.clicked {
                shell.publish((self.message)(!self.value));
                shell.capture_event();
            }
        }
    }

    fn mouse_interaction(&self, _: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _: &Rectangle, _: &Renderer) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let part = tree.state.downcast_ref::<Slide>().knob.part();
        let bounds = layout.bounds();
        let quad = |bounds: Rectangle, border: Border| renderer::Quad {
            bounds,
            border: border.rounded(bounds.height / 2.0),
            ..renderer::Quad::default()
        };
        let frame = Border::default().width(1).color(color(self.off.frame, self.on.frame, part));
        renderer.fill_quad(quad(bounds, frame), color(self.off.back, self.on.back, part));
        let gap = (0.2 * bounds.height).round();
        let size = bounds.height - 2.0 * gap;
        let left = between(bounds.x + gap, bounds.x + bounds.width - gap - size, part);
        renderer.fill_quad(
            quad(Rectangle { x: left, y: bounds.y + gap, width: size, height: size }, Border::default()),
            color(self.off.knob, self.on.knob, part),
        );
    }
}

/// An icon that makes one turn after `since`.
pub fn turning<'a, Message: 'a>(image: &'static [u8], size: f32, color: Color, since: Option<Instant>) -> Element<'a, Message> {
    Element::new(Turning { image, size, color, since })
}

struct Turning {
    image: &'static [u8],
    size: f32,
    color: Color,
    since: Option<Instant>,
}

/// The icon turned by some of the steps. The software renderer ignores the rotation of images, so it is in the image.
fn turned(image: &'static [u8], step: u32) -> svg::Handle {
    let parts = std::str::from_utf8(image).ok().and_then(|text| {
        let (start, rest) = text.split_at(text.find("<svg")?);
        let (head, rest) = rest.split_at(rest.find('>')? + 1);
        Some((start, head, rest.rsplit_once("</svg>")?.0))
    });
    match parts {
        Some((start, head, inside)) if step > 0 => {
            let angle = step * 360 / TURN_STEPS;
            svg::Handle::from_memory(format!("{start}{head}<g transform=\"rotate({angle} 12 12)\">{inside}</g></svg>").into_bytes())
        }
        _ => svg::Handle::from_memory(image),
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Turning {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<u32>()
    }

    /// How many steps it is turned by.
    fn state(&self) -> tree::State {
        tree::State::new(0u32)
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.size.into(), self.size.into())
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(self.size, self.size))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else { return };
        let length = TURN / TURN_STEPS;
        let step =
            self.since.map_or(TURN_STEPS, |since| (now.saturating_duration_since(since).as_secs_f32() / length.as_secs_f32()) as u32);
        let is_turning = step < TURN_STEPS && is_wanted();
        *tree.state.downcast_mut::<u32>() = if is_turning { step } else { 0 };
        if is_turning {
            shell.request_redraw_at(*now + length);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let image = svg::Svg::new(turned(self.image, *tree.state.downcast_ref::<u32>())).color(self.color);
        renderer.draw_svg(image, layout.bounds(), layout.bounds());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_change_gradually_and_end_exactly() {
        let off = Style { background: None, border: border::rounded(24), text_color: Color::BLACK, ..Style::default() };
        let on = Style {
            background: Some(Color::from_rgba(1.0, 0.0, 0.0, 0.4).into()),
            border: border::rounded(16).width(2),
            text_color: Color::WHITE,
            ..Style::default()
        };
        let half = mix(off, on, 0.5);
        assert_eq!(half.background, Some(Color::from_rgba(1.0, 0.0, 0.0, 0.2).into()), "from the same colour, not from black");
        assert_eq!((half.border.radius, half.border.width, half.text_color), (20.into(), 1.0, Color::from_rgb(0.5, 0.5, 0.5)));
        assert_eq!((mix(off, on, 0.0), mix(off, on, 1.0)), (Style { snap: on.snap, ..off }, on));
    }

    #[test]
    fn an_icon_is_turned_inside_of_its_image() {
        let svg::Data::Bytes(bytes) = turned(b"<!-- a > b --><svg width=\"24\"><path/></svg>\n", 10).data().clone() else { panic!() };
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            "<!-- a > b --><svg width=\"24\"><g transform=\"rotate(120 12 12)\"><path/></g></svg>"
        );
    }

    #[test]
    fn a_movement_ends() {
        let mut messages: Vec<()> = Vec::new();
        let mut moving = Move::new(false);
        let start = Instant::now();
        let mut step = |after: u64, at_once| {
            let mut shell = Shell::new(&mut messages);
            let now = start + Duration::from_millis(after);
            moving.update(true, at_once, &Event::Window(window::Event::RedrawRequested(now)), &mut shell);
            (moving.part(), shell.redraw_request() != window::RedrawRequest::Wait)
        };
        assert!(step(0, false).1);
        if is_wanted() {
            let (part, goes_on) = step(60, false);
            assert!(part > 0.0 && part < 1.0 && goes_on, "{part}");
        }
        assert_eq!(step(400, false), (1.0, false), "nothing more to draw");
    }
}
