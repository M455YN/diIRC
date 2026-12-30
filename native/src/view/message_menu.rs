//! The menu under the right mouse button on a message, and the window with the bookmarks.

use iced::widget::column;

use super::person::{entry, ENTRY};
use super::*;
use crate::bookmarks::Bookmark;
use crate::MessageMenu;

const CELL: f32 = 36.0;
const FRAME: f32 = 5.0;
const MARGIN: f32 = 8.0;
const WIDTH: f32 = CELL * reactions::QUICK.len() as f32 + 2.0 * FRAME;

impl MessageMenu {
    pub fn view<'a>(&self, app: &'a App, session: &'a Session) -> Element<'a, Message> {
        let below = mouse_area(space().width(Fill).height(Fill)).on_press(Message::CloseMenu).on_right_press(Message::CloseMenu);
        // The first event after opening tells where the pointer is.
        let Some(at) = self.at else { return opaque(below.on_move(Message::MenuAt)) };
        let menu = *self;
        stack![opaque(below), responsive(move |window| menu.entries(app, session, at, window))].into()
    }

    fn entries<'a>(self, app: &'a App, session: &'a Session, at: Point, window: Size) -> Element<'a, Message> {
        let number = self.number;
        let model = &session.model;
        let buffer = &model.buffers[&model.active];
        let Some((nick, line)) = buffer.line(number).and_then(|line| Some((line.nick.as_deref()?, line))) else { return space().into() };
        let mut entries: Vec<Element<'a, Message>> = Vec::new();
        let mut height = 2.0 * FRAME;
        if session.sender.is_some() {
            let kinds = app.shared.reactions.chat(&session.server.id, &buffer.name).map_or(&[][..], |chat| chat.of(nick, line.hash));
            let cells = reactions::QUICK.iter().map(|emoji| {
                let is_ours = kinds.iter().any(|(kind, nicks)| kind == emoji && reactions::has(nicks, &model.nick));
                let cell = button(container(text(*emoji).size(20)).center(CELL))
                    .padding(0)
                    .style(flat(is_ours.then(|| INDIGO.scale_alpha(0.2)), 6.0));
                cell.on_press(Message::Feature(crate::features::Do::React(number, emoji.to_string()))).into()
            });
            entries.push(row(cells).into());
            height += CELL;
        }
        if self.full {
            let grey = colors().muted;
            let is_marked = app.bookmarks.iter().any(|mark| mark.is_in(&session.server.id, &buffer.name) && mark.is(line));
            let (image, color, label) = bookmark_look(is_marked);
            let others = entries.len();
            entries.push(entry(REPLY, grey, t("Reply", "Odpowiedz").into(), Some(Message::Compose(Compose::Reply(Some(number))))));
            entries.push(entry(image, color, label.into(), Some(Message::Bookmark(number))));
            if app.client.forward && is_channel(&buffer.name) {
                entries.push(entry(
                    FORWARD,
                    grey,
                    t("Forward to channel", "Przekaż na kanał").into(),
                    Some(Message::Feature(crate::features::Do::Forward(number))),
                ));
            }
            entries.push(entry(COPY, grey, t("Copy text", "Kopiuj tekst").into(), Some(Message::CopyMessage(number))));
            if session.sender.is_some() && model.deletable(number).is_some() {
                entries.push(entry(TRASH, ROSE, t("Delete message", "Usuń wiadomość").into(), Some(Message::Delete(number))));
            }
            height += (entries.len() - others) as f32 * ENTRY;
        }
        let menu = container(column(entries)).padding(FRAME).width(WIDTH);
        let menu = menu.style(|_| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line)));
        // The button is at the right edge of the chat, so its menu opens to the left.
        let (left, top) = if self.full { (at.x, at.y) } else { (at.x - WIDTH, at.y + 12.0) };
        let left = left.min(window.width - WIDTH - MARGIN).max(MARGIN);
        let top = top.min(window.height - height - MARGIN).max(MARGIN);
        container(motion::unfold(opaque(menu), false)).padding(padding::left(left).top(top)).into()
    }
}

/// The icon, its colour and the label of what changes a bookmark.
pub(super) fn bookmark_look(is_marked: bool) -> (&'static [u8], Color, &'static str) {
    if is_marked {
        (BOOKMARK_SOLID, AMBER, t("Remove bookmark", "Usuń zakładkę"))
    } else {
        (BOOKMARK, colors().muted, t("Bookmark", "Zakładka"))
    }
}

impl App {
    pub(super) fn bookmark_list(&self) -> Element<'_, Message> {
        let close = button(icon(X, 16.0, colors().muted)).padding(4).style(flat(None, 4.0)).on_press(Message::Cancel);
        let heading = row![text(t("Bookmarks", "Zakładki")).size(18).font(BOLD).color(colors().title).width(Fill), close].align_y(Center);
        let about = text(t("Saved messages. Only you can see them.", "Zapisane wiadomości. Widzisz je tylko Ty.")).color(colors().muted);
        let list: Element<'_, Message> = if self.bookmarks.is_empty() {
            let hint = t(
                "Click the bookmark icon on any message to keep it here.",
                "Kliknij ikonę zakładki przy dowolnej wiadomości, aby zapisać ją tutaj.",
            );
            container(text(hint).color(colors().muted).wrapping(WRAP)).center_x(Fill).padding([24, 0]).into()
        } else {
            let rows = self.bookmarks.iter().enumerate().map(|(index, mark)| self.bookmark(index, mark));
            container(scroll(container(column(rows).spacing(8)).padding(padding::right(10)))).max_height(420).into()
        };
        column![column![heading, about].spacing(2)]
            .push(self.error.as_deref().map(features::problem))
            .push(list)
            .spacing(16)
            .width(464)
            .into()
    }

    fn bookmark<'a>(&'a self, index: usize, mark: &'a Bookmark) -> Element<'a, Message> {
        let small = |content: String, color| text(content).size(12).color(color).wrapping(text::Wrapping::None);
        let head = row![
            small(mark.nick.clone(), colors().title).font(SEMIBOLD),
            container(small(title(&mark.chat).into(), colors().muted)).width(Fill).clip(true),
            small(show_time(&mark.time, &self.client), colors().muted),
        ];
        // Three lines are enough to recognize it.
        let said = container(text(&mark.text).color(colors().body).line_height(LINE).wrapping(WRAP)).max_height(60).clip(true);
        let is_known = self.sessions.iter().any(|session| session.server.id == mark.server);
        let gone = (!is_known).then(|| small(t("This server was removed", "Ten serwer został usunięty").into(), colors().warning));
        let content = column![head.spacing(8), said].push(gone).spacing(4).width(Fill);
        let content =
            button(content).width(Fill).padding(10).style(flat(None, 6.0)).on_press_maybe(is_known.then_some(Message::GoToBookmark(index)));
        let remove = button(icon(TRASH, 16.0, colors().muted)).padding(6).style(flat(None, 4.0)).on_press(Message::RemoveBookmark(index));
        let remove = tooltip(remove, tip_box(t("Remove bookmark", "Usuń zakładkę")), tooltip::Position::Left);
        let card = container(row![content, container(remove).padding(4)]);
        card.style(|_| container::Style::default().border(border::rounded(6).width(1).color(colors().line))).into()
    }
}
