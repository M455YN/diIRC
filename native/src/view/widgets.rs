//! The parts that every window is built of: icons, avatars, buttons, fields.

use super::*;

pub fn icon<'a>(image: &'static [u8], size: f32, color: Color) -> Element<'a, Message> {
    svg(Handle::from_memory(image)).width(size).height(size).style(move |_, _| svg::Style { color: Some(color) }).into()
}

/// The picture someone shared, or a coloured one.
pub fn avatar<'a>(name: &str, size: f32, face: Option<&'a Picture>) -> Element<'a, Message> {
    if let Some(face) = face {
        return container(Show(face)).width(size).height(size).into();
    }
    let color = avatar_color(name);
    container(icon(USER, size / 2.0, Color::WHITE))
        .center(size)
        .style(move |_| container::background(color).border(border::rounded(size / 2.0)))
        .into()
}

/// `hsl(hue, 60%, 46%)`.
pub fn avatar_color(name: &str) -> Color {
    hsl(avatar_hue(name) as f32, 0.46)
}

/// The colour of a name in the compact layout, darker on a white background so it can be read.
pub fn nick_color(nick: &str) -> Color {
    let hash = nick.to_lowercase().encode_utf16().fold(0i32, |hash, unit| hash.wrapping_mul(31).wrapping_add(i32::from(unit)));
    let is_light = colors().chat.relative_luminance() > 0.5;
    hsl((hash.unsigned_abs() % 360) as f32, if is_light { 0.3 } else { 0.55 })
}

/// A colour with a saturation of 60%.
fn hsl(hue: f32, light: f32) -> Color {
    let range = 0.6 * light.min(1.0 - light);
    let channel = |n: f32| {
        let k = (n + hue / 30.0) % 12.0;
        light - range * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color::from_rgb(channel(0.0), channel(8.0), channel(4.0))
}

/// The same hue as `getAvatarBgStyle` in `user-avatar.tsx`, where only the shift wraps to 32 bits.
pub fn avatar_hue(name: &str) -> i64 {
    let hash = name.encode_utf16().fold(0i64, |hash, unit| i64::from(unit) + (i64::from((hash as i32) << 5) - hash));
    hash.abs() % 360
}

pub fn badge<'a>(count: usize, mentioned: bool) -> Element<'a, Message> {
    let label = if count > 99 { "99+".to_string() } else { count.to_string() };
    container(text(label).size(10).font(BOLD).color(Color::WHITE))
        .padding([2, 6])
        .style(move |_| container::background(if mentioned { ROSE } else { INDIGO }).border(border::rounded(10)))
        .into()
}

pub fn caption<'a>(label: String) -> Element<'a, Message> {
    text(label.to_uppercase()).size(12).font(SEMIBOLD).color(colors().muted).wrapping(text::Wrapping::None).into()
}

/// The heading of a list with a button that adds to it.
pub fn section<'a>(label: String, action_label: &'static str, action: Option<Message>) -> Element<'a, Message> {
    let add = tip(button(icon(PLUS, 16.0, colors().muted)).padding(2).style(flat(None, 4.0)).on_press_maybe(action), action_label);
    container(row![container(caption(label)).width(Fill).clip(true), add].align_y(Center)).padding([6, 0]).into()
}

/// A plain filled rectangle: a line, a dot or a marker.
pub fn bar<'a>(width: impl Into<Length>, height: impl Into<Length>, color: Color, radius: border::Radius) -> Element<'a, Message> {
    container(space()).width(width).height(height).style(move |_| container::background(color).border(border::rounded(radius))).into()
}

/// Adds a label shown when the pointer rests on an icon.
pub fn tip<'a>(content: impl Into<Element<'a, Message>>, label: &'a str) -> Element<'a, Message> {
    tooltip(content, tip_box(label), tooltip::Position::Right).into()
}

pub fn tip_box<'a>(label: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    container(text(label).size(12).font(SEMIBOLD).color(colors().title))
        .padding([6, 12])
        .style(|_| container::background(colors().menu).border(border::rounded(6).width(1).color(colors().line)))
        .into()
}

pub fn round_button<'a>(content: impl Into<Element<'a, Message>>, selected: bool, ring: bool) -> motion::Button<'a, Message> {
    button(container(content).center(Fill)).width(48).height(48).padding(0).style(move |_, status| {
        let active = selected || matches!(status, motion::Status::Hovered | motion::Status::Pressed);
        motion::Style {
            background: Some(if active { colors().solid } else { colors().round }.into()),
            border: border::rounded(if active { 16 } else { 24 }).width(if ring { 2 } else { 0 }).color(INDIGO),
            ..motion::Style::default()
        }
    })
}

/// A button without a frame that lights up under the pointer.
pub fn flat(background: Option<Color>, radius: f32) -> impl Fn(&Theme, motion::Status) -> motion::Style {
    move |_, status| {
        let hovered = matches!(status, motion::Status::Hovered | motion::Status::Pressed);
        motion::Style {
            background: background.or(hovered.then(|| colors().solid.scale_alpha(0.35))).map(Background::from),
            border: border::rounded(radius),
            ..motion::Style::default()
        }
    }
}

pub fn filled(color: Color, label: Color) -> impl Fn(&Theme, motion::Status) -> motion::Style {
    move |_, status| {
        let faded = !matches!(status, motion::Status::Active);
        motion::Style {
            background: Some(if faded { color.scale_alpha(0.8) } else { color }.into()),
            text_color: label,
            border: border::rounded(4),
            ..motion::Style::default()
        }
    }
}

pub fn primary(label: &str) -> motion::Button<'_, Message> {
    button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(INDIGO, Color::WHITE))
}

pub fn secondary(label: &str) -> motion::Button<'_, Message> {
    button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(colors().line, colors().title))
}

/// A dark button with a frame.
pub fn outlined(_: &Theme, status: motion::Status) -> motion::Style {
    let hovered = matches!(status, motion::Status::Hovered | motion::Status::Pressed);
    motion::Style {
        background: Some(colors().input.into()),
        text_color: colors().strong,
        border: border::rounded(4).width(1).color(if hovered { colors().accent } else { colors().line }),
        ..motion::Style::default()
    }
}

pub fn cancel<'a>() -> motion::Button<'a, Message> {
    secondary(t("Cancel", "Anuluj")).on_press(Message::Cancel)
}

pub fn field<'a>(hint: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).padding(10).style(|_, status| input_style(matches!(status, text_input::Status::Focused { .. })))
}

/// Fields in use have a line of the accent colour at the bottom, as in Windows 11.
fn field_background(focused: bool) -> Background {
    if !focused {
        return colors().input.into();
    }
    // Measured in parts of the height, which is about 38 pixels.
    let line = 0.945;
    let gradient = iced::gradient::Linear::new(std::f32::consts::PI).add_stop(0.0, colors().input).add_stop(line, colors().input);
    gradient.add_stop(line + 0.001, colors().accent).add_stop(1.0, colors().accent).into()
}

pub fn input_style(focused: bool) -> text_input::Style {
    text_input::Style {
        background: field_background(focused),
        border: border::rounded(4).width(1).color(colors().line),
        icon: colors().muted,
        placeholder: colors().muted,
        value: colors().title,
        selection: INDIGO.scale_alpha(0.6),
    }
}

pub fn scroll<'a>(content: impl Into<Element<'a, Message>>) -> scrollable::Scrollable<'a, Message> {
    scrollable(as_one_area(content))
        .auto_scroll(true)
        .direction(Direction::Vertical(Scrollbar::new().width(8).scroller_width(6)))
        .style(|_, status| scroll_style(status, None))
        .width(Fill)
}

pub fn scroll_style(status: scrollable::Status, rail: Option<Color>) -> scrollable::Style {
    let held = matches!(
        status,
        scrollable::Status::Hovered { is_vertical_scrollbar_hovered: true, .. }
            | scrollable::Status::Dragged { is_vertical_scrollbar_dragged: true, .. }
    );
    let rail = Rail {
        background: rail.map(Background::from),
        border: border::rounded(6),
        scroller: Scroller {
            background: if held { colors().scroller } else { colors().scroller.scale_alpha(0.6) }.into(),
            border: border::rounded(6),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: colors().menu.into(),
            border: border::rounded(20).width(1).color(colors().line),
            shadow: Shadow::default(),
            icon: colors().title,
        },
    }
}

/// For texts that a list has hundreds of.
pub fn label<'a>(text: impl Into<Cow<'a, str>>, size: f32, font: Font, color: Color) -> Label<'a> {
    Label { text: text.into(), size, font, color, line_height: LINE, wrapping: text::Wrapping::default() }
}
