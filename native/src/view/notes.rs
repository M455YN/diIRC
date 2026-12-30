//! The window with private notes, like `notes-modal.tsx`.

use iced::keyboard::{key::Named, Key};
use iced::widget::column;
use iced::widget::text_editor::{self, Binding, KeyPress};

use super::composer::{format_key, tool, WRAPS};
use super::form::editor_style;
use super::*;
use crate::composer::Compose;
use crate::markdown::{is_active, Format};
use crate::notes::{Do, Note, Notes, Window, BODY_ID, TITLE_ID};
use crate::or;

const BLOCKS: [(Format, &[u8], Both); 4] = [
    (Format::CodeBlock, CODE_BLOCK, Both("Code block", "Blok kodu")),
    (Format::Quote, QUOTE, Both("Quote", "Cytat")),
    (Format::Bullets, LIST, Both("Bulleted list", "Lista punktowana")),
    (Format::Numbers, LIST_NUMBERS, Both("Numbered list", "Lista numerowana")),
];

fn body(action: Compose) -> Message {
    Message::Notes(Do::Body(action))
}

pub fn view<'a>(notes: &'a Notes, window: &'a Window, client: &'a Client, revealed: &'a HashSet<String>) -> Element<'a, Message> {
    let close = button(icon(X, 16.0, colors().muted)).padding(4).style(flat(None, 4.0)).on_press(Message::Cancel);
    let heading = row![text(t("Notes", "Notatki")).size(18).font(BOLD).color(colors().title).width(Fill), close].align_y(Center);
    let about = t("Private notes, saved only on this device.", "Prywatne notatki, zapisywane tylko na tym urządzeniu.");
    let open = notes.open_note();

    let new = button(row![icon(PLUS, 16.0, colors().strong), text(t("New note", "Nowa notatka"))].spacing(6).align_y(Center));
    let new = new.padding([8, 12]).width(Fill).style(outlined).on_press(Message::Notes(Do::New));
    let list: Element<'_, Message> = if notes.list.is_empty() {
        let none = text(t("No notes yet. Create the first one.", "Brak notatek. Utwórz pierwszą.")).size(12).color(colors().muted);
        container(none.wrapping(WRAP)).center_x(Fill).padding([16, 0]).into()
    } else {
        let entries = notes.list.iter().map(|note| entry(note, open.is_some_and(|open| open.id == note.id)));
        scroll(container(column(entries).spacing(4)).padding(padding::right(10))).height(Fill).into()
    };
    let list = column![new, list].spacing(8).width(224);

    let editor: Element<'_, Message> = match open {
        Some(note) => editor(note, window, client, revealed),
        None => {
            let hint = t("Select a note or create a new one.", "Wybierz notatkę albo utwórz nową.");
            container(text(hint).color(colors().muted)).center(Fill).into()
        }
    };
    let about = column![heading, text(about).color(colors().muted)].spacing(2);
    container(column![about].push(notes.error.as_deref().map(features::problem)).push(row![list, editor].spacing(12)).spacing(16))
        .padding(24)
        .into()
}

fn entry(note: &Note, is_open: bool) -> Element<'_, Message> {
    let line = |content| text(content).wrapping(text::Wrapping::None);
    let name = or(note.title.trim(), t("Untitled", "Bez tytułu"));
    let start = note.body.trim().lines().next().unwrap_or_default();
    let color = if is_open { colors().link } else { colors().strong };
    let content = column![line(name).font(MEDIUM).color(color), line(start).size(11).color(colors().muted)];
    button(container(content).width(Fill).clip(true))
        .padding([6, 8])
        .style(flat(is_open.then(|| INDIGO.scale_alpha(0.15)), 6.0))
        .on_press(Message::Notes(Do::Choose(note.id.clone())))
        .into()
}

fn editor<'a>(note: &'a Note, window: &'a Window, client: &'a Client, revealed: &'a HashSet<String>) -> Element<'a, Message> {
    let title = field(t("Title", "Tytuł"), &note.title).id(TITLE_ID).font(SEMIBOLD).on_input(|title| Message::Notes(Do::Title(title)));
    let (image, label) = if window.preview { (PENCIL, t("Edit", "Edytuj")) } else { (EYE, t("Preview", "Podgląd")) };
    let head = row![title, tool(image, 16.0, label, false, Message::Notes(Do::Preview))].spacing(8).align_y(Center);

    let hint = t("Write your note here...", "Napisz notatkę...");
    let text_part: Element<'_, Message> = if window.preview {
        let content = if note.body.trim().is_empty() {
            text(hint).color(colors().muted).into()
        } else {
            super::markdown::Writer::new(&note.body, "note", None, client, None, revealed).document()
        };
        container(scroll(container(content).padding(12)).height(Fill))
            .style(|_| container::Style::default().border(border::rounded(6).width(1).color(colors().line)))
            .into()
    } else {
        let editor = text_editor::TextEditor::new(&window.body.content).id(BODY_ID).placeholder(hint);
        editor
            .on_action(|action| body(Compose::Action(action)))
            .key_binding(key_binding)
            .padding(12)
            .height(Fill)
            .style(editor_style)
            .into()
    };
    let tools = (!window.preview).then(|| {
        let selected = window.body.selected();
        let wraps = WRAPS[..4].iter().map(|(mark, image, label)| {
            let active = !note.body.is_empty() && is_active(&note.body, &selected, mark);
            tool(image, 14.0, label.get(), active, body(Compose::Format(Format::Wrap(mark))))
        });
        let line = container(bar(1, 16, colors().solid, border::radius(0))).padding([0, 6]);
        let blocks = BLOCKS.iter().map(|(format, image, label)| tool(image, 14.0, label.get(), false, body(Compose::Format(*format))));
        let tools = row(wraps).push(line).extend(blocks).spacing(2).align_y(Center);
        container(tools)
            .padding([2, 4])
            .width(Fill)
            .style(|_| container::Style::default().border(border::rounded(6).width(1).color(colors().line)))
    });

    let time = chrono::DateTime::from_timestamp_millis(note.updated)
        .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string());
    let changed = format!("{} {}", t("Saved", "Zapisano"), show_time(&time.unwrap_or_default(), client));
    let delete =
        button(row![icon(TRASH, 14.0, ROSE), text(t("Delete note", "Usuń notatkę")).size(12).color(ROSE)].spacing(6).align_y(Center));
    let delete = delete.padding([6, 10]).style(flat(None, 6.0)).on_press(Message::Notes(Do::Delete));
    let foot = row![text(changed).size(12).color(colors().muted).width(Fill), delete].align_y(Center);
    column![head].push(tools).push(text_part).push(foot).spacing(8).width(Fill).into()
}

fn key_binding(press: KeyPress) -> Option<Binding<Message>> {
    if !matches!(press.status, text_editor::Status::Focused { .. }) || press.key == Key::Named(Named::Escape) {
        return None;
    }
    // The right Alt, which types Polish letters, also counts as Ctrl.
    if press.modifiers.control() && press.modifiers.alt() {
        return press.text.as_ref()?.chars().find(|c| !c.is_control()).map(Binding::Insert);
    }
    format_key(&press).map(|action| Binding::Custom(body(action))).or_else(|| Binding::from_key_press(press))
}
