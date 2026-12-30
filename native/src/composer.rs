//! The message field: its text with undoing, the formatting buttons, emoji and attached files.

use std::mem;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::widget::operation;
use iced::widget::text_editor::{Action, Content, Cursor, Edit, Position};
use iced::{task, Task};

use crate::markdown::{self, Edited, Format, NEWLINE};
use crate::media::Picture;
use crate::model::SERVER;
use crate::reply::Reply;
use crate::servers::Host;
use crate::upload::{self, Source};
use crate::view::t;
use crate::{emoji, App, Message, INPUT_ID};

pub const SEARCH_ID: &str = "emoji";
const MAX_UNDO: usize = 100;
const MAX_SUGGESTIONS: usize = 8;
const MAX_SENT: usize = 50;
const ERROR_TIME: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Composer {
    pub content: Content,
    undo: Vec<Edited>,
    redo: Vec<Edited>,
    pub files: Vec<Attachment>,
    pub popup: Option<Popup>,
    /// Which of the suggested emoji is chosen; None after Escape.
    pub suggested: Option<usize>,
    pub error: Option<(String, Instant)>,
    /// The message being answered and its number.
    pub reply: Option<(i64, Reply)>,
    completing: Option<Completing>,
    /// What was sent here, the newest last.
    sent: Vec<String>,
    /// Which of them the arrows brought back. Changing the text ends that.
    recalled: Option<usize>,
}

/// A nick being completed; the next Tab puts another one in its place.
struct Completing {
    start: usize,
    /// What was typed.
    typed: String,
    index: usize,
    /// The whole text after the last Tab. Any other change ends the completing.
    text: String,
}

/// A file that is being sent to a host, or already is there.
pub struct Attachment {
    id: u64,
    pub name: String,
    pub image: Option<Picture>,
    /// Its address, once it is sent.
    pub url: Option<String>,
    /// Stops the sending when the file is removed.
    _sending: task::Handle,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Popup {
    /// More formatting; true with the levels of headings.
    Formats(bool),
    /// What is searched for and the open group.
    Emoji(String, usize),
}

/// Something done in the message field.
#[derive(Debug, Clone)]
pub enum Compose {
    Action(Action),
    Format(Format),
    Undo,
    Redo,
    /// Opens a list above the field, or closes it.
    Popup(Option<Popup>),
    Emoji(&'static str),
    /// Moves to the next suggested emoji, or to the one before.
    Suggested(bool),
    /// Puts a suggested emoji in the place of its name.
    Complete(&'static str),
    /// Lets the user choose files.
    Choose,
    /// Looks for files in the clipboard.
    Paste,
    Attach(Vec<Source>),
    Thumbnail(u64, Option<Box<Picture>>),
    Sent(u64, Result<String, String>),
    Detach(usize),
    /// Starts to answer the message with this number, or stops.
    Reply(Option<i64>),
    /// Brings back an older sent message, or a newer one.
    Recall(bool),
    ForgetError,
}

impl Composer {
    pub fn text(&self) -> String {
        self.content.lines().map(|line| line.text.into_owned()).collect::<Vec<_>>().join("\n")
    }

    /// The selected bytes of the text.
    pub fn selected(&self) -> Range<usize> {
        let offset = |position: Position| {
            let before: usize = self.content.lines().take(position.line).map(|line| line.text.len() + 1).sum();
            before + position.column
        };
        let Cursor { position, selection } = self.content.cursor();
        let (a, b) = (offset(position), offset(selection.unwrap_or(position)));
        a.min(b)..a.max(b)
    }

    fn set(&mut self, (text, selected): Edited) {
        let position = |offset: usize| {
            let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
            Position { line: text[..offset].matches('\n').count(), column: offset - start }
        };
        self.content = Content::with_text(&text);
        let selection = (!selected.is_empty()).then(|| position(selected.start));
        self.content.move_to(Cursor { position: position(selected.end), selection });
    }

    /// Replaces the whole text, as something new to undo.
    pub fn set_text(&mut self, text: &str) {
        self.remember((self.text(), self.selected()));
        self.set((text.to_string(), text.len()..text.len()));
    }

    /// Empties the field after its text was sent.
    pub fn clear_text(&mut self) {
        self.content = Content::new();
        self.forget_changes();
        self.popup = None;
    }

    /// What is written now becomes the oldest that undoing leads to.
    pub fn forget_changes(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// Keeps the text from before a change.
    fn remember(&mut self, before: Edited) {
        self.redo.clear();
        self.undo.push(before);
        self.undo.drain(..self.undo.len().saturating_sub(MAX_UNDO));
        self.suggested = Some(0);
    }

    pub fn fail(&mut self, error: impl Into<String>) {
        self.error = Some((error.into(), Instant::now()));
    }

    /// Changes the text, unless it gets longer than fits into a message.
    pub fn change(&mut self, (text, selected): Edited, room: usize) {
        if message_len(&text) > room && text.len() > self.text().len() {
            return self.fail(t("The message would be too long", "Przekroczono limit długości wiadomości"));
        }
        self.remember((self.text(), self.selected()));
        self.set((text, selected));
    }

    /// `clean` changes a text before it is pasted.
    pub fn act(&mut self, action: Action, room: usize, clean: fn(&str) -> String) {
        let action = match action {
            Action::Edit(Edit::Paste(text)) => Action::Edit(Edit::Paste(Arc::new(clean(&text.replace("\r\n", "\n").replace('\r', "\n"))))),
            action => action,
        };
        if !action.is_edit() {
            return self.content.perform(action);
        }
        let is_paste = matches!(action, Action::Edit(Edit::Paste(_)));
        let before = (self.text(), self.selected());
        self.content.perform(action);
        let text = self.text();
        if message_len(&text) > room && text.len() > before.0.len() {
            self.set(before);
            if is_paste {
                self.fail(t("The message would be too long", "Przekroczono limit długości wiadomości"));
            }
        } else if text != before.0 {
            self.remember(before);
        }
    }

    /// Goes back to the text before the last change, or forward again.
    pub fn step(&mut self, back: bool) {
        let from = if back { &mut self.undo } else { &mut self.redo };
        if let Some(edited) = from.pop() {
            let now = (self.text(), self.selected());
            if back {
                self.redo.push(now)
            } else {
                self.undo.push(now)
            }
            self.set(edited);
        }
    }

    /// The emoji that fit the `:name` before the cursor, and where it starts.
    pub fn suggestions(&self) -> (usize, Vec<&'static emoji::Emoji>) {
        let selected = self.selected();
        let text = self.text();
        match emoji::unfinished(&text[..selected.start]) {
            Some((start, name)) if selected.is_empty() && self.suggested.is_some() => (start, emoji::search(name, MAX_SUGGESTIONS)),
            _ => (0, Vec::new()),
        }
    }

    /// The chosen one of the suggested emoji.
    pub fn suggestion(&self) -> Option<&'static str> {
        let (_, found) = self.suggestions();
        found.get(self.suggested?).map(|emoji| emoji.text)
    }

    /// Completes the nick before the cursor, or goes on to the next one that fits. `find` looks for nicks by their start.
    pub fn complete_nick(&mut self, back: bool, find: impl Fn(&str) -> Vec<String>, write: impl Fn(&str) -> String, room: usize) {
        let (text, selected) = (self.text(), self.selected());
        let last = self.completing.take().filter(|last| last.text == text && selected.is_empty());
        let (start, typed) = match &last {
            Some(last) => (last.start, last.typed.clone()),
            None => {
                let start = text[..selected.start]
                    .rfind(char::is_whitespace)
                    .map_or(0, |at| at + text[at..].chars().next().map_or(0, char::len_utf8));
                (start, text[start..selected.start].trim_start_matches('@').to_string())
            }
        };
        let nicks = if typed.is_empty() { Vec::new() } else { find(&typed) };
        if nicks.is_empty() {
            return;
        }
        let index = match last {
            Some(last) => (last.index + if back { nicks.len() - 1 } else { 1 }) % nicks.len(),
            None => 0,
        };
        let nick = write(&nicks[index]);
        let end = start + nick.len();
        self.change(([&text[..start], &nick, text[selected.end..].trim_start_matches(' ')].concat(), end..end), room);
        self.completing = Some(Completing { start, typed, index, text: self.text() });
    }

    pub fn is_sending(&self) -> bool {
        self.files.iter().any(|file| file.url.is_none())
    }

    fn is_empty(&self) -> bool {
        self.content.is_empty() && self.files.is_empty() && self.reply.is_none() && self.sent.is_empty()
    }

    /// Remembers a message for the arrow up.
    pub fn keep_sent(&mut self, text: &str) {
        self.recalled = None;
        if self.sent.last().is_none_or(|last| last != text) {
            self.sent.push(text.into());
            self.sent.drain(..self.sent.len().saturating_sub(MAX_SENT));
        }
    }

    /// What an arrow brings in place of the text. None when it moves the cursor as usual.
    fn recall(&self, up: bool) -> Option<Option<usize>> {
        let text = self.text();
        let Some(index) = self.recalled.filter(|index| self.sent.get(*index) == Some(&text)) else {
            return (up && text.is_empty() && !self.sent.is_empty()).then(|| Some(self.sent.len() - 1));
        };
        // Inside of a longer message the cursor moves first.
        let line = self.content.cursor().position.line;
        let is_edge = if up { line == 0 } else { line + 1 >= self.content.line_count() };
        is_edge.then(|| if up { Some(index.saturating_sub(1)) } else { Some(index + 1).filter(|index| *index < self.sent.len()) })
    }

    pub fn can_recall(&self) -> [bool; 2] {
        [true, false].map(|up| self.recall(up).is_some())
    }

    /// Closes what is open above the field; false when nothing was.
    pub fn close(&mut self) -> bool {
        if self.popup.take().is_some() {
            return true;
        }
        if self.suggestion().is_some() {
            self.suggested = None;
            return true;
        }
        self.reply.take().is_some()
    }
}

/// How many bytes the text takes in a message.
pub fn message_len(text: &str) -> usize {
    let breaks = text.matches('\n').count() * (NEWLINE.len_utf8() - 1);
    // "/me " goes out with longer marks.
    let action = if text.starts_with("/me ") { "\u{1}ACTION \u{1}".len() - "/me ".len() } else { 0 };
    text.len() + breaks + action
}

impl App {
    /// How many bytes a message in the open conversation can have.
    pub fn room(&self) -> usize {
        self.sessions.get(self.active).map_or(0, |session| session.model.room(&session.model.active))
    }

    pub fn compose(&mut self, action: Compose) -> Task<Message> {
        let room = self.room();
        let composer = &mut self.composer;
        match action {
            Compose::Action(action) => {
                if matches!(action, Action::Click(_)) {
                    composer.popup = None;
                }
                composer.act(action, room, markdown::dedent);
                return Task::none();
            }
            Compose::Format(format) => {
                composer.popup = None;
                composer.change(markdown::apply(format, &composer.text(), composer.selected()), room);
            }
            Compose::Recall(up) => {
                if let Some(index) = composer.recall(up) {
                    let text = index.map(|index| composer.sent[index].clone()).unwrap_or_default();
                    composer.set_text(&text);
                    composer.recalled = index;
                }
            }
            Compose::Undo => composer.step(true),
            Compose::Redo => composer.step(false),
            Compose::Popup(popup) => {
                let is_emoji = |popup: &Option<Popup>| matches!(popup, Some(Popup::Emoji(..)));
                let search = is_emoji(&popup) && !is_emoji(&composer.popup);
                composer.popup = popup;
                if composer.popup.is_some() {
                    return if search { operation::focus(SEARCH_ID) } else { Task::none() };
                }
            }
            Compose::Emoji(emoji) => {
                let (text, selected) = (composer.text(), composer.selected());
                let gap = if text[..selected.start].ends_with(|c: char| !c.is_whitespace()) { " " } else { "" };
                let end = selected.start + gap.len() + emoji.len();
                composer.change(([&text[..selected.start], gap, emoji, &text[selected.end..]].concat(), end..end), room);
                return Task::none();
            }
            Compose::Suggested(next) => {
                let count = composer.suggestions().1.len().max(1);
                composer.suggested = composer.suggested.map(|index| (index + if next { 1 } else { count - 1 }) % count);
            }
            Compose::Complete(emoji) => {
                let (start, _) = composer.suggestions();
                let (text, end) = (composer.text(), composer.selected().end);
                let after = start + emoji.len() + 1;
                composer.change(([&text[..start], emoji, " ", &text[end..]].concat(), after..after), room);
            }
            Compose::Choose => {
                if self.client.uploads.to == Host::Disabled {
                    return self.attach(Vec::new());
                }
                let files = async { rfd::AsyncFileDialog::new().pick_files().await.unwrap_or_default() };
                return Task::perform(files, |files| {
                    Message::Compose(Compose::Attach(files.iter().map(|file| Source::File(file.path().to_path_buf())).collect()))
                });
            }
            Compose::Paste => return Task::perform(upload::from_clipboard(), |files| Message::Compose(Compose::Attach(files))),
            Compose::Attach(files) if files.is_empty() => {}
            Compose::Attach(files) => return self.attach(files),
            Compose::Thumbnail(id, image) => {
                if let Some(file) = self.composers().flat_map(|composer| &mut composer.files).find(|file| file.id == id) {
                    file.image = image.map(|image| *image);
                }
                return Task::none();
            }
            Compose::Sent(id, result) => {
                let Some(composer) = self.composers().find(|composer| composer.files.iter().any(|file| file.id == id)) else {
                    return Task::none();
                };
                match result {
                    Ok(url) => composer.files.iter_mut().filter(|file| file.id == id).for_each(|file| file.url = Some(url.clone())),
                    Err(error) => {
                        composer.files.retain(|file| file.id != id);
                        composer.fail(format!("{}: {error}", t("File not sent", "Nie udało się wysłać pliku")));
                        return self.forget_error();
                    }
                }
                return Task::none();
            }
            Compose::Detach(index) => {
                composer.files.remove(index);
            }
            Compose::Reply(number) => {
                let session = self.sessions.get(self.active);
                composer.reply = number.and_then(|number| Some((number, session?.model.answer(number)?)));
            }
            Compose::ForgetError => {
                composer.error = composer.error.take().filter(|(_, since)| since.elapsed() < ERROR_TIME);
                return Task::none();
            }
        }
        Task::batch([operation::focus(INPUT_ID), self.forget_error()])
    }

    /// Hides the error after a while.
    pub fn forget_error(&self) -> Task<Message> {
        if self.composer.error.is_none() {
            return Task::none();
        }
        let wait = tokio::time::sleep;
        Task::perform(async move { wait(ERROR_TIME).await }, |()| Message::Compose(Compose::ForgetError))
    }

    fn attach(&mut self, files: Vec<Source>) -> Task<Message> {
        let in_chat = self.sessions.get(self.active).is_some_and(|session| session.model.active != SERVER);
        if self.client.uploads.to == Host::Disabled {
            self.composer.fail(t(
                "Sending files is turned off. Choose a provider in the settings.",
                "Wysyłanie jest wyłączone w ustawieniach. Włącz dostawcę wysyłania w Ustawieniach.",
            ));
            return self.forget_error();
        }
        if !in_chat {
            self.composer.fail(t("Open a channel to send files", "Otwórz kanał, żeby wysyłać pliki"));
            return self.forget_error();
        }
        let mut tasks = vec![operation::focus(INPUT_ID)];
        for source in files {
            self.last_file += 1;
            let id = self.last_file;
            let send = upload::send(source.clone(), self.client.uploads.clone());
            let (send, handle) = Task::perform(send, move |result| Message::Compose(Compose::Sent(id, result))).abortable();
            tasks.push(send);
            let name = source.name();
            tasks
                .push(Task::perform(upload::thumbnail(source), move |image| Message::Compose(Compose::Thumbnail(id, image.map(Box::new)))));
            self.composer.files.push(Attachment { id, name, image: None, url: None, _sending: handle.abort_on_drop() });
        }
        Task::batch(tasks)
    }

    fn composers(&mut self) -> impl Iterator<Item = &mut Composer> {
        std::iter::once(&mut self.composer).chain(self.drafts.values_mut())
    }

    /// Every conversation has its own unfinished message.
    pub fn keep_drafts(&mut self) {
        let open = self.open_place();
        if open == self.composing {
            return;
        }
        let new = open.as_ref().and_then(|open| self.drafts.remove(open)).unwrap_or_default();
        let mut old = mem::replace(&mut self.composer, new);
        old.popup = None;
        if let Some(key) = mem::replace(&mut self.composing, open).filter(|_| !old.is_empty()) {
            self.drafts.insert(key, old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_bring_back_what_was_sent() {
        let mut composer = Composer::default();
        let press = |composer: &mut Composer, up| {
            let Some(index) = composer.recall(up) else { return "-".to_string() };
            composer.set_text(&index.map(|index| composer.sent[index].clone()).unwrap_or_default());
            composer.recalled = index;
            composer.text()
        };
        assert_eq!(press(&mut composer, true), "-");
        ["a", "b\nc", "b\nc", "d"].iter().for_each(|text| composer.keep_sent(text));
        assert_eq!([true, true].map(|up| press(&mut composer, up)), ["d", "b\nc"]);
        assert_eq!(press(&mut composer, true), "-", "the cursor is in the second line");
        composer.content.move_to(Cursor { position: Position { line: 0, column: 0 }, selection: None });
        assert_eq!([true, true].map(|up| press(&mut composer, up)), ["a", "a"], "the oldest one stays");
        assert_eq!(press(&mut composer, false), "b\nc");
        assert_eq!([false, false, false].map(|up| press(&mut composer, up)), ["d", "", "-"]);
        press(&mut composer, true);
        composer.set_text("d!");
        assert_eq!([true, false].map(|up| press(&mut composer, up)), ["-", "-"], "changed by hand");
    }

    fn paste(composer: &mut Composer, text: &str, room: usize) {
        composer.act(Action::Edit(Edit::Paste(Arc::new(text.to_string()))), room, markdown::dedent);
    }

    #[test]
    fn tab_goes_through_the_nicks_that_fit() {
        let mut composer = Composer::default();
        let press = |composer: &mut Composer, back| {
            let find = |start: &str| {
                ["Ala", "Albert", "bob"]
                    .iter()
                    .filter(|nick| nick.to_lowercase().starts_with(&start.to_lowercase()))
                    .map(|nick| nick.to_string())
                    .collect()
            };
            composer.complete_nick(back, find, |nick| format!("{nick}: "), 400);
            composer.text()
        };
        composer.set_text("żółw @al");
        assert_eq!(press(&mut composer, false), "żółw Ala: ");
        assert_eq!(press(&mut composer, false), "żółw Albert: ");
        assert_eq!(press(&mut composer, false), "żółw Ala: ");
        assert_eq!(press(&mut composer, true), "żółw Albert: ");
        composer.set_text("żółw Albert: b");
        assert_eq!(press(&mut composer, false), "żółw Albert: bob: ");
        composer.set_text("x ");
        assert_eq!(press(&mut composer, false), "x ");
        composer.set_text("zed");
        assert_eq!(press(&mut composer, false), "zed");
    }

    #[test]
    fn the_text_and_its_selection_survive_changes() {
        let mut composer = Composer::default();
        for text in ["", "a", "a\n", "żółw\nb\n\nc"] {
            composer.set((text.into(), 0..text.len()));
            assert_eq!((composer.text().as_str(), composer.selected()), (text, 0..text.len()));
        }
        composer.set(("ab\nżó".into(), 5..7));
        composer.change(markdown::apply(Format::Wrap("**"), &composer.text(), composer.selected()), 400);
        assert_eq!((composer.text().as_str(), composer.selected()), ("ab\nż**ó**", 7..9));
        composer.act(Action::Edit(Edit::Insert('x')), 400, markdown::dedent);
        assert_eq!(composer.text(), "ab\nż**x**");
        composer.step(true);
        assert_eq!((composer.text().as_str(), composer.selected()), ("ab\nż**ó**", 7..9));
        composer.step(true);
        assert_eq!(composer.text(), "ab\nżó");
        composer.step(true);
        composer.step(false);
        composer.step(false);
        assert_eq!(composer.text(), "ab\nż**x**");
    }

    #[test]
    fn a_message_never_gets_too_long() {
        assert_eq!((message_len("ż\na"), message_len("/me a")), (5, 10));
        let mut composer = Composer::default();
        paste(&mut composer, "  a\r\n    b", 9);
        assert_eq!(composer.text(), "a\n  b");
        composer.act(Action::Edit(Edit::Enter), 7, markdown::dedent);
        assert!(composer.text() == "a\n  b" && composer.error.is_none(), "typing just stops");
        paste(&mut composer, "abc", 7);
        assert!(composer.text() == "a\n  b" && composer.error.is_some());
        composer.act(Action::Edit(Edit::Backspace), 2, markdown::dedent);
        assert_eq!(composer.text(), "a\n  ", "a text that is too long can get shorter");
    }

    #[test]
    fn emoji_are_suggested_until_dismissed() {
        let mut composer = Composer::default();
        paste(&mut composer, "ala :smil", 400);
        assert_eq!((composer.suggestions().0, composer.suggestions().1[0].id), (4, "smiley"));
        assert!(composer.close() && composer.suggestion().is_none() && !composer.close());
        composer.act(Action::Edit(Edit::Insert('e')), 400, markdown::dedent);
        assert!(composer.suggestion().is_some());
    }
}
