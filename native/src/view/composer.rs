//! The message field with its buttons and what opens above it.

use iced::keyboard::{key::Named, Key};
use iced::widget::text_editor::{self, Binding, KeyPress};
// Named, as the standard library has a macro called the same.
use iced::widget::column;

use super::*;
use crate::composer::{message_len, Attachment, Composer, Popup, SEARCH_ID};
use crate::markdown::{is_active, is_formatted, Format};
use crate::media::THUMBNAIL;
use crate::{commands, emoji, INPUT_ID};

/// The mark, icon and description of a button.
pub(super) const WRAPS: [(&str, &[u8], Both); 5] = [
    ("**", BOLD_ICON, Both("Bold (Ctrl+B)", "Pogrubienie (Ctrl+B)")),
    ("*", ITALIC_ICON, Both("Italic (Ctrl+I)", "Kursywa (Ctrl+I)")),
    ("__", UNDERLINE, Both("Underline (Ctrl+U)", "Podkreślenie (Ctrl+U)")),
    ("~~", STRIKE, Both("Strikethrough (Ctrl+Shift+X)", "Przekreślenie (Ctrl+Shift+X)")),
    ("||", EYE_OFF, Both("Spoiler (Ctrl+Shift+H)", "Spoiler (Ctrl+Shift+H)")),
];
const EMOJI_IN_ROW: usize = 9;
/// Emoji shown for a search.
const MAX_FOUND: usize = 90;

/// Below that the buttons for formatting do not fit; the shortcuts still work.
const NARROW: f32 = 440.0;

fn compose(action: Compose) -> Message {
    Message::Compose(action)
}

impl App {
    /// `is_focused` tells whether this is the open conversation, and `width` how much place there is.
    pub(super) fn message_field<'a>(
        &'a self,
        session: &'a Session,
        key: &'a str,
        buffer: &'a Buffer,
        is_focused: bool,
        width: f32,
    ) -> Element<'a, Message> {
        let composer = self.composer_of(session, key, is_focused);
        let draft = composer.text();
        let hint = if session.sender.is_none() {
            t("Disconnected from IRC server", "Rozłączono z serwerem IRC").to_string()
        } else if key == SERVER {
            t("Command, e.g. /join #channel", "Komenda, np. /join #kanał").to_string()
        } else if let Some((_, reply)) = &composer.reply {
            format!("{} {}", t("Reply to", "Odpowiedź do"), reply.nick)
        } else {
            format!("{} {}", t("Message", "Wiadomość do"), buffer.name)
        };
        let suggests = composer.suggestion();
        let recalls = composer.can_recall();
        let editor = iced::widget::text_editor(&composer.content)
            .id(if is_focused { INPUT_ID } else { "other message" })
            .placeholder(hint)
            .on_action(|action| compose(Compose::Action(action)))
            .key_binding(move |press| key_binding(press, suggests, recalls))
            .padding(12)
            .line_height(LINE)
            .max_height(124)
            .wrapping(WRAP)
            .style(|_, _| text_editor::Style {
                background: Color::TRANSPARENT.into(),
                border: Border::default(),
                placeholder: colors().muted,
                value: colors().title,
                selection: INDIGO.scale_alpha(0.6),
            });
        let toolbar = self.toolbar(composer, &draft, session.model.room(key), width >= NARROW);
        // In a narrow window the buttons would leave no place for the text.
        let field = if width < 620.0 {
            Element::from(column![editor, container(toolbar).align_right(Fill)])
        } else {
            row![editor, toolbar].align_y(iced::Bottom).into()
        };
        let field =
            container(field).style(|_| container::background(colors().card).border(border::rounded(4).width(1).color(colors().line)));

        let mut content = column![].spacing(8);
        content = content.extend(
            suggestions(composer)
                .or_else(|| self.client.command_hints.then(|| command_hints(&draft, session, self.extensions.commands())).flatten()),
        );
        if self.client.markdown && self.client.draft_preview && !draft.starts_with('/') && is_formatted(&draft) {
            content = content.push(self.draft_preview(&draft));
        }
        content = content.push(composer.reply.as_ref().map(|(_, reply)| answering(reply)));
        if !composer.files.is_empty() {
            let files = composer.files.iter().enumerate().map(|(index, file)| attachment(index, file));
            content = content.push(row(files).spacing(8).wrap());
        }
        content = content.push(field);
        if let Some((error, _)) = &composer.error {
            content = content.push(text(error).size(12).color(ROSE).wrapping(WRAP));
        }
        // Always there, so the chat does not jump.
        let typing = container(
            text(typing(&buffer.typing().collect::<Vec<_>>(), polish()))
                .size(12)
                .font(ITALIC)
                .color(colors().muted)
                .wrapping(text::Wrapping::None),
        );
        column![container(content).padding(padding::all(16).top(8).bottom(4)), typing.padding(padding::left(20)).height(20).clip(true)]
            .into()
    }

    /// The message field of a conversation on screen.
    pub(super) fn composer_of(&self, session: &Session, key: &str, is_focused: bool) -> &Composer {
        if is_focused {
            return &self.composer;
        }
        self.drafts.get(&(session.server.id.clone(), key.to_string())).unwrap_or(&self.tiles.blank)
    }

    fn toolbar<'a>(&'a self, composer: &'a Composer, draft: &str, room: usize, has_formats: bool) -> Element<'a, Message> {
        let has_formats = has_formats && self.client.markdown;
        let selected = composer.selected();
        let mut tools = row![].align_y(Center);
        for (mark, image, label) in WRAPS.iter().filter(|_| has_formats) {
            let active = !draft.is_empty() && is_active(draft, &selected, mark);
            tools = tools.push(tool(image, 14.0, label.get(), active, compose(Compose::Format(Format::Wrap(mark)))));
        }
        let toggle = |open: bool, popup| compose(Compose::Popup((!open).then_some(popup)));
        let formats = matches!(composer.popup, Some(Popup::Formats(_)));
        let emoji = matches!(composer.popup, Some(Popup::Emoji(..)));
        let used = message_len(draft);
        let counter = text(format!("{used}/{room}")).size(10).font(Font::MONOSPACE).color(if used >= room { ROSE } else { colors().muted });
        let counter = container(counter).padding([2, 6]).style(|_| container::background(colors().card).border(border::rounded(4)));
        if has_formats {
            tools = tools
                .push(tool(MORE, 14.0, t("More formatting", "Więcej formatowania"), formats, toggle(formats, Popup::Formats(false))))
                .push(container(bar(1, 16, colors().solid, border::radius(0))).padding([0, 6]));
        }
        tools = tools
            .push(counter)
            .push(tool(PAPERCLIP, 16.0, t("Attach files", "Dołącz pliki"), false, compose(Compose::Choose)))
            .push(tool(SMILE, 16.0, t("Emoji", "Wybór emoji"), emoji, toggle(emoji, Popup::Emoji(String::new(), 0))));
        container(tools.spacing(4)).padding(padding::vertical(8).right(10)).into()
    }

    /// How the message will look.
    fn draft_preview(&self, draft: &str) -> Element<'_, Message> {
        let message = super::markdown::Writer::new(draft, "draft", None, &self.client, None, &self.revealed).message();
        let title = text(t("PREVIEW", "PODGLĄD")).size(10).font(SEMIBOLD).color(colors().muted);
        // shortcut: grows with the text up to this height; add a handle to drag when that is not enough.
        let message = container(scroll(container(message).padding(padding::right(12)))).max_height(160);
        container(column![title, message].spacing(4))
            .padding([8, 12])
            .width(Fill)
            .style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().line)))
            .into()
    }
}

/// The message being answered, above the field.
fn answering(reply: &Reply) -> Element<'_, Message> {
    let line = |content: String| text(content).size(12).line_height(text::LineHeight::Absolute(16.into())).wrapping(text::Wrapping::None);
    let content = column![
        line(format!("{} {}", t("Replying to", "Odpowiadasz użytkownikowi"), reply.nick)).font(SEMIBOLD).color(colors().link),
        line(reply.preview.clone()).font(ITALIC).color(colors().muted),
    ];
    let stop = button(icon(X, 14.0, colors().muted)).padding(5).style(flat(None, 6.0)).on_press(compose(Compose::Reply(None)));
    let stop = tooltip(stop, tip_box(t("Cancel reply", "Anuluj odpowiedź")), tooltip::Position::Top);
    let content = row![bar(2, 32, INDIGO, border::radius(1)), container(content).width(Fill).clip(true), stop].spacing(12).align_y(Center);
    container(content)
        .padding([8, 12])
        .width(Fill)
        .style(|_| container::background(INDIGO.scale_alpha(0.1)).border(border::rounded(8).width(1).color(INDIGO.scale_alpha(0.3))))
        .into()
}

/// Who is writing. Empty when nobody is.
fn typing(nicks: &[&str], polish: bool) -> String {
    let (one, many) = if polish { ("pisze...", "piszą...") } else { ("is typing...", "are typing...") };
    let and = if polish { "i" } else { "and" };
    match nicks {
        [] => String::new(),
        [a] => format!("{a} {one}"),
        [a, b] => format!("{a} {and} {b} {many}"),
        [a, b, c] => format!("{a}, {b} {and} {c} {many}"),
        [a, b, rest @ ..] => format!("{a}, {b} {and} {} {} {many}", rest.len(), if polish { "innych" } else { "others" }),
    }
}

pub(super) fn tool<'a>(image: &'static [u8], size: f32, label: &'a str, active: bool, message: Message) -> Element<'a, Message> {
    let image = icon(image, size, if active { colors().link } else { colors().muted });
    let background = active.then(|| INDIGO.scale_alpha(0.2));
    let button = button(container(image).center(28)).padding(0).style(flat(background, 6.0)).on_press(message);
    tooltip(button, tip_box(label), tooltip::Position::Top).into()
}

/// What the shortcuts for formatting and undoing do.
pub(super) fn format_key(press: &KeyPress) -> Option<Compose> {
    if !press.modifiers.command() {
        return None;
    }
    let wrap = |mark| Some(Compose::Format(Format::Wrap(mark)));
    match (press.key.to_latin(press.physical_key), press.modifiers.shift()) {
        (Some('b'), false) => wrap("**"),
        (Some('i'), false) => wrap("*"),
        (Some('u'), false) => wrap("__"),
        (Some('x'), true) => wrap("~~"),
        (Some('h'), true) => wrap("||"),
        (Some('e'), true) => wrap("`"),
        (Some('z'), false) => Some(Compose::Undo),
        (Some('z'), true) | (Some('y'), false) => Some(Compose::Redo),
        _ => None,
    }
}

/// The keys of the message field. `suggested` is the emoji Enter would choose; `recalls` tells whether the arrows up and
/// down bring back sent messages.
fn key_binding(press: KeyPress, suggested: Option<&'static str>, recalls: [bool; 2]) -> Option<Binding<Message>> {
    if !matches!(press.status, text_editor::Status::Focused { .. }) {
        return None;
    }
    let custom = |action| Some(Binding::Custom(compose(action)));
    let modifiers = press.modifiers;
    // They move between the tiles.
    if modifiers == iced::keyboard::Modifiers::ALT
        && matches!(press.key, Key::Named(Named::ArrowUp | Named::ArrowDown | Named::ArrowLeft | Named::ArrowRight))
    {
        return None;
    }
    // The right Alt, which types Polish letters, also counts as Ctrl.
    if modifiers.control() && modifiers.alt() {
        return press.text.as_ref()?.chars().find(|c| !c.is_control()).map(Binding::Insert);
    }
    if let Some(action) = format_key(&press) {
        return custom(action);
    }
    if modifiers.command() && press.key.to_latin(press.physical_key) == Some('v') {
        // Text is pasted by the field itself; the other one takes files and images.
        return Some(Binding::Sequence(vec![Binding::Paste, Binding::Custom(compose(Compose::Paste))]));
    }
    match (press.key.as_ref(), suggested) {
        // Reaches the app, which closes what is open.
        (Key::Named(Named::Escape), _) => None,
        (Key::Named(Named::Enter), Some(emoji)) => custom(Compose::Complete(emoji)),
        (Key::Named(Named::Enter), None) if !modifiers.shift() => Some(Binding::Custom(Message::Send)),
        (Key::Named(Named::ArrowDown), Some(_)) => custom(Compose::Suggested(true)),
        (Key::Named(Named::ArrowUp), Some(_)) => custom(Compose::Suggested(false)),
        (Key::Named(Named::ArrowUp), None) if recalls[0] && modifiers.is_empty() => custom(Compose::Recall(true)),
        (Key::Named(Named::ArrowDown), None) if recalls[1] && modifiers.is_empty() => custom(Compose::Recall(false)),
        _ => Binding::from_key_press(press),
    }
}

fn list<'a>(rows: impl IntoIterator<Item = Element<'a, Message>>) -> Element<'a, Message> {
    let style = |_: &Theme| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line));
    container(column(rows)).padding(4).width(Fill).style(style).into()
}

/// The commands of the server that fit what is being typed.
fn command_hints<'a, 'b>(draft: &str, session: &Session, more: impl Iterator<Item = (&'b str, &'b str)>) -> Option<Element<'a, Message>> {
    let hints = commands::hints(draft, &session.server.commands, more);
    let rows = hints.into_iter().map(|(hint, about)| {
        let about = container(text(about).size(12).color(colors().muted).wrapping(text::Wrapping::None)).width(Fill).clip(true);
        let content = row![text(hint.trim_end().to_string()).font(SEMIBOLD).color(colors().title), about].spacing(12).align_y(Center);
        button(content).width(Fill).padding([6, 10]).style(flat(None, 6.0)).on_press(Message::Complete(hint)).into()
    });
    (rows.len() > 0).then(|| list(rows))
}

/// The emoji that fit the `:name` being typed.
fn suggestions<'a>(composer: &Composer) -> Option<Element<'a, Message>> {
    let (_, found) = composer.suggestions();
    let rows = found.iter().enumerate().map(|(index, emoji)| {
        let content = row![text(emoji.text).size(18), text(format!(":{}:", emoji.id)).color(colors().strong)].spacing(10).align_y(Center);
        let background = (composer.suggested == Some(index)).then_some(colors().line);
        button(content).width(Fill).padding([4, 10]).style(flat(background, 6.0)).on_press(compose(Compose::Complete(emoji.text))).into()
    });
    (rows.len() > 0).then(|| list(rows))
}

/// A file above the message field.
fn attachment(index: usize, file: &Attachment) -> Element<'_, Message> {
    let image = match &file.image {
        Some(picture) => Element::from(Show(picture)),
        None => container(icon(FILE, 24.0, colors().muted)).center(THUMBNAIL).into(),
    };
    let mut image = stack![container(image).style(|_| container::background(colors().input).border(border::rounded(8)))];
    let state = if file.url.is_none() {
        let wait = container(icon(CLOCK, 18.0, Color::WHITE)).center(Fill);
        image = image.push(wait.style(|_| container::background(Color::BLACK.scale_alpha(0.5)).border(border::rounded(8))));
        text(t("Sending...", "Wysyłanie...")).color(colors().link)
    } else {
        text(t("Ready", "Gotowe")).color(colors().online)
    };
    let name =
        container(text(&file.name).size(12).font(MEDIUM).color(colors().strong).wrapping(text::Wrapping::None)).max_width(150).clip(true);
    let card = container(row![image, column![name, state.size(11)].spacing(4)].spacing(10).align_y(Center))
        .padding(padding::all(8).right(20))
        .style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().line)));
    let remove = button(icon(X, 12.0, Color::WHITE)).padding(4).style(filled(ROSE, Color::WHITE)).on_press(compose(Compose::Detach(index)));
    let remove = tooltip(remove, tip_box(t("Remove the file", "Usuń załącznik")), tooltip::Position::Top);
    stack![container(card).padding(padding::top(6).right(6)), container(remove).align_right(Fill)].into()
}

impl Composer {
    /// What a button of the message field opened above it.
    pub(super) fn popup<'a>(&'a self, popup: &'a Popup) -> Element<'a, Message> {
        let content = match popup {
            Popup::Formats(headings) => formats(*headings),
            Popup::Emoji(query, group) => emoji_picker(query, *group),
        };
        opaque(content)
    }
}

fn formats<'a>(headings: bool) -> Element<'a, Message> {
    let menu = |rows| {
        container(rows).padding(4).style(|_| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line)))
    };
    let show = |headings| compose(Compose::Popup(Some(Popup::Formats(headings))));
    let entry = |image, label, format| {
        let content = row![icon(image, 16.0, colors().link), text(label).font(MEDIUM).color(colors().title)].spacing(8).align_y(Center);
        let entry = button(content).width(Fill).padding([6, 8]).style(flat(None, 6.0)).on_press(compose(Compose::Format(format)));
        // Moving to another entry closes the headings.
        if headings {
            mouse_area(entry).on_enter(show(false)).into()
        } else {
            Element::from(entry)
        }
    };
    let heading = row![
        icon(HEADING, 16.0, colors().link),
        text(t("Heading", "Nagłówek")).font(MEDIUM).color(colors().title).width(Fill),
        icon(CHEVRON_RIGHT, 16.0, colors().title),
    ];
    let heading =
        button(heading.spacing(8).align_y(Center)).width(Fill).padding([6, 8]).style(flat(headings.then_some(colors().line), 6.0));
    let entries = column![
        entry(CODE, t("Code block", "Blok kodu"), Format::CodeBlock),
        entry(CODE_BLOCK, t("Inline code", "Kod w linii"), Format::Wrap("`")),
        mouse_area(heading.on_press(show(true))).on_enter(show(true)),
        entry(QUOTE, t("Quote", "Cytat"), Format::Quote),
        entry(LIST, t("Bulleted list", "Lista punktowana"), Format::Bullets),
        entry(LIST_NUMBERS, t("Numbered list", "Lista numerowana"), Format::Numbers),
    ];
    let levels = [t("Heading 1", "Nagłówek 1"), t("Heading 2", "Nagłówek 2"), t("Heading 3", "Nagłówek 3")];
    let levels = levels.into_iter().enumerate().map(|(index, label)| {
        let marks = text("#".repeat(index + 1)).size(12).font(Font::MONOSPACE).color(colors().muted).width(28);
        let content = row![marks, text(label).font(MEDIUM).color(colors().title)].spacing(8).align_y(Center);
        button(content)
            .width(Fill)
            .padding([6, 8])
            .style(flat(None, 6.0))
            .on_press(compose(Compose::Format(Format::Heading(index + 1))))
            .into()
    });
    // The space keeps the menu in its place.
    let side = if headings { Element::from(menu(column(levels)).width(150)) } else { space().width(150).height(1).into() };
    row![menu(entries).width(180), container(side).padding(padding::top(66))].into()
}

fn emoji_picker(query: &str, open: usize) -> Element<'_, Message> {
    let show = |query: String, group| compose(Compose::Popup(Some(Popup::Emoji(query, group))));
    let search = field(t("Search", "Szukaj"), query).id(SEARCH_ID).on_input(move |query| show(query, open));
    let tabs = emoji::GROUPS.iter().enumerate().map(|(index, group)| {
        let background = (query.is_empty() && index == open).then(|| INDIGO.scale_alpha(0.2));
        let tab =
            button(text(group.emoji[0].text).size(18)).padding([4, 8]).style(flat(background, 6.0)).on_press(show(String::new(), index));
        tooltip(tab, tip_box(group_name(group.id)), tooltip::Position::Top).into()
    });
    let shown: Vec<_> = if query.trim().is_empty() { emoji::GROUPS[open].emoji.iter().collect() } else { emoji::search(query, MAX_FOUND) };
    let content: Element<'_, Message> = if shown.is_empty() {
        container(text(t("Nothing found", "Nic nie znaleziono")).size(12).color(colors().muted)).padding(16).into()
    } else {
        let rows = shown.chunks(EMOJI_IN_ROW).map(|emoji| {
            let buttons = emoji.iter().map(|emoji| {
                let image = container(text(emoji.text).size(22)).center(36);
                button(image).padding(0).style(flat(None, 6.0)).on_press(compose(Compose::Emoji(emoji.text))).into()
            });
            row(buttons).into()
        });
        column(rows).into()
    };
    let title = if query.trim().is_empty() { group_name(emoji::GROUPS[open].id) } else { t("Search results", "Wyniki wyszukiwania") };
    let content = column![search, row(tabs), caption(title.to_string()), scroll(content).height(260)].spacing(8);
    container(content)
        .padding(10)
        .width(350)
        .style(|_| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line)))
        .into()
}

fn group_name(id: &str) -> &'static str {
    match id {
        "people" => t("Smileys & People", "Emotikony i ludzie"),
        "nature" => t("Animals & Nature", "Zwierzęta i przyroda"),
        "foods" => t("Food & Drink", "Żywność i napoje"),
        "activity" => t("Activity", "Aktywność"),
        "places" => t("Travel & Places", "Podróże i miejsca"),
        "objects" => t("Objects", "Obiekty"),
        "symbols" => t("Symbols", "Symbole"),
        _ => t("Flags", "Flagi"),
    }
}
