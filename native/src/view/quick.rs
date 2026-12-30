//! The window opened with Ctrl+K and its button in the list of channels.

use iced::widget::column;

use super::*;
use crate::quick::{is_enough, Do, Entry, Group, Window, FIELD_ID, HEADING, LIST_ID, ROW, VISIBLE};

fn act(action: Do) -> Message {
    Message::Quick(action)
}

pub fn open<'a>() -> Element<'a, Message> {
    let keys = container(text("Ctrl K").size(10).font(Font::MONOSPACE).color(colors().muted)).padding([3, 6]);
    let keys = keys.style(|_| container::background(colors().card).border(border::rounded(4).width(1).color(colors().line)));
    let label = text(t("Search", "Szukaj")).size(14).font(SEMIBOLD).color(colors().muted).width(Fill);
    let content = row![icon(SEARCH, 16.0, colors().muted), label, keys].spacing(8).align_y(Center);
    button(content).width(Fill).padding([6, 8]).style(flat(None, 6.0)).on_press(act(Do::Toggle)).into()
}

pub fn view<'a>(window: &Window, entries: Vec<Entry>) -> Element<'a, Message> {
    let hint = t("Search all channels and members", "Szukaj we wszystkich kanałach i członkach");
    let input = text_input(hint, &window.text)
        .id(FIELD_ID)
        .size(14)
        .padding([14, 0])
        .on_input(|text| act(Do::Input(text)))
        .on_submit(act(Do::Submit));
    let input =
        input.style(|_, _| text_input::Style { background: Color::TRANSPARENT.into(), border: Border::default(), ..input_style(false) });
    let field = row![icon(SEARCH, 20.0, colors().faint), input].spacing(8).align_y(Center).padding([0, 12]);

    let mut list = column![];
    let note = match &window.messages {
        Some(Err(error)) => Some(error.clone()),
        None if is_enough(&window.text) => Some(t("Searching messages...", "Szukanie w wiadomościach...").into()),
        _ if entries.is_empty() => Some(t("No results found", "Brak wyników").into()),
        _ => None,
    };
    let mut last = None;
    for (index, entry) in entries.into_iter().enumerate() {
        if last.replace(entry.group) != Some(entry.group) {
            let heading = match entry.group {
                Group::Channels => t("Text channels", "Kanały tekstowe"),
                Group::People => t("Members", "Członkowie"),
                Group::Servers => t("Servers", "Serwery"),
                Group::Actions => t("Actions", "Akcje"),
                Group::Messages => t("Messages", "Wiadomości"),
            };
            list = list.push(container(text(heading).size(12).font(MEDIUM).color(colors().muted)).padding([0, 8]).center_y(HEADING));
        }
        let image = match entry.group {
            Group::Channels => Some(HASH),
            Group::People => Some(USER),
            _ => None,
        };
        // The icon is the sign of the channel.
        let label = if image == Some(HASH) { entry.label.strip_prefix('#').map(String::from).unwrap_or(entry.label) } else { entry.label };
        let label = container(text(label).size(14).color(colors().title).wrapping(text::Wrapping::None)).width(Fill).clip(true);
        let about = (!entry.about.is_empty())
            .then(|| container(text(entry.about).size(11).color(colors().muted).wrapping(text::Wrapping::None)).width(Fill).clip(true));
        let label = column![].push(about).push(label);
        let content = row![].push(image.map(|image| icon(image, 20.0, colors().muted))).push(label).spacing(8).height(Fill).align_y(Center);
        let is_chosen = index == window.chosen;
        list = list.push(
            button(content)
                .width(Fill)
                .height(ROW)
                .padding([0, 8])
                .style(flat(is_chosen.then(|| colors().line), 4.0))
                .on_press(act(Do::Pick(index))),
        );
    }
    list = list.push(note.map(|note| container(text(note).color(colors().body).wrapping(WRAP)).center_x(Fill).padding([24, 8])));
    let list = container(scroll(container(list).padding([0, 8])).id(LIST_ID)).max_height(VISIBLE);
    column![field, bar(Fill, 1, colors().line, border::radius(0)), container(list).padding([6, 0])].width(512).into()
}
