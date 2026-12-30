//! Private notes, not tied to a channel or a person. The Tauri client keeps the same ones (`use-notes-store.ts`).

use std::path::Path;
use std::time::Duration;

use iced::widget::operation;
use iced::Task;
use serde::{Deserialize, Serialize};

use crate::composer::{Compose, Composer};
use crate::view::t;
use crate::{markdown, servers, App, Message};

pub const FILE: &str = "notes.json";
pub const TITLE_ID: &str = "note title";
pub const BODY_ID: &str = "note body";
/// How long changes wait, so that not every letter is written to the disk.
const SAVE_AFTER: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    /// In milliseconds since 1970.
    #[serde(rename = "updatedAt")]
    pub updated: i64,
}

#[derive(Default)]
pub struct Notes {
    /// The one changed last comes first.
    pub list: Vec<Note>,
    pub window: Option<Window>,
    pub error: Option<String>,
    unsaved: bool,
    /// Whether a save is already on its way.
    waiting: bool,
}

#[derive(Default)]
pub struct Window {
    /// The id of the open note.
    pub chosen: Option<String>,
    pub body: Composer,
    /// Shows the formatted text instead of the field.
    pub preview: bool,
}

#[derive(Debug, Clone)]
pub enum Do {
    Open,
    New,
    Choose(String),
    Title(String),
    Body(Compose),
    Preview,
    /// Deletes the open note.
    Delete,
    Save,
}

impl Notes {
    pub fn load(dir: &Path) -> (Self, Option<String>) {
        let (list, error) = load(dir);
        (Self { list, ..Self::default() }, error)
    }

    pub fn open_note(&self) -> Option<&Note> {
        let chosen = self.window.as_ref()?.chosen.as_ref()?;
        self.list.iter().find(|note| note.id == *chosen)
    }

    /// Notes with a text open formatted, empty ones ready for writing.
    fn choose(&mut self, id: Option<String>) {
        self.window = Some(Window { chosen: id, ..Window::default() });
        let body = self.open_note().map(|note| note.body.clone()).unwrap_or_default();
        if let Some(window) = &mut self.window {
            window.preview = !body.trim().is_empty();
            window.body.set_text(&body);
            window.body.forget_changes();
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Note)) {
        let Some(id) = self.open_note().map(|note| note.id.clone()) else { return };
        let Some(note) = self.list.iter_mut().find(|note| note.id == id) else { return };
        change(note);
        note.updated = chrono::Utc::now().timestamp_millis();
        sort(&mut self.list);
        self.unsaved = true;
    }

    /// Writes what was changed. After a failure the changes still count as unsaved, so the next save tries again.
    pub fn save(&mut self, dir: &Path) {
        if !self.unsaved {
            return;
        }
        let result = save(dir, &self.list);
        self.unsaved = result.is_err();
        self.error = result.err().map(|error| format!("{}: {error}", t("Notes not saved", "Nie zapisano notatek")));
    }
}

fn sort(list: &mut [Note]) {
    list.sort_by_key(|note| std::cmp::Reverse(note.updated));
}

/// The notes, and a message when the file was unreadable.
pub fn load(dir: &Path) -> (Vec<Note>, Option<String>) {
    let (mut list, error) = servers::load_list(dir, FILE, "The list of notes");
    sort(&mut list);
    (list, error)
}

pub fn save(dir: &Path, list: &[Note]) -> std::io::Result<()> {
    servers::write(dir, FILE, &serde_json::to_vec_pretty(list)?)
}

impl App {
    pub fn change_notes(&mut self, action: Do) -> Task<Message> {
        let notes = &mut self.notes;
        let mut task = Task::none();
        match action {
            Do::Open => notes.choose(notes.list.first().map(|note| note.id.clone())),
            Do::New => {
                let note = Note { id: servers::new_id(), ..Note::default() };
                notes.choose(Some(note.id.clone()));
                notes.list.insert(0, note);
                notes.change(|_| {});
                task = operation::focus(TITLE_ID);
            }
            Do::Choose(id) => notes.choose(Some(id)),
            Do::Title(title) => notes.change(|note| note.title = title),
            Do::Body(action) => {
                let Some(window) = &mut notes.window else { return Task::none() };
                let before = window.body.text();
                match action {
                    Compose::Action(action) => window.body.act(action, usize::MAX, str::to_string),
                    Compose::Format(format) => {
                        window.body.change(markdown::apply(format, &before, window.body.selected()), usize::MAX);
                        task = operation::focus(BODY_ID);
                    }
                    Compose::Undo => window.body.step(true),
                    Compose::Redo => window.body.step(false),
                    _ => {}
                }
                let body = window.body.text();
                if body != before {
                    notes.change(|note| note.body = body);
                }
            }
            Do::Preview => {
                if let Some(window) = &mut notes.window {
                    window.preview = !window.preview;
                }
            }
            Do::Delete => {
                let Some(id) = notes.open_note().map(|note| note.id.clone()) else { return Task::none() };
                notes.list.retain(|note| note.id != id);
                notes.unsaved = true;
                notes.choose(notes.list.first().map(|note| note.id.clone()));
            }
            Do::Save => {
                notes.waiting = false;
                notes.save(&self.dir);
            }
        }
        if !notes.unsaved || std::mem::replace(&mut notes.waiting, notes.unsaved) {
            return task;
        }
        let wait = tokio::time::sleep;
        Task::batch([task, Task::perform(async move { wait(SAVE_AFTER).await }, |()| Message::Notes(Do::Save))])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use iced::widget::text_editor::{Action, Edit};

    use super::*;
    use crate::markdown::Format;

    #[test]
    fn a_note_is_written_formatted_kept_and_deleted() {
        let root = std::env::temp_dir().join(format!("luna-notes-{}", servers::new_id()));
        let dir = root.join("luna-native");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), r#"[{"id":"old","title":"Stara","body":"tekst","updatedAt":5}]"#).unwrap();
        // Without a server the window for adding one is open.
        std::fs::write(dir.join("servers.json"), r#"[{"id":"s","host":"h","port":1,"nick":"me","connect":false}]"#).unwrap();
        let mut app = App::load(root.clone());
        let act = |app: &mut App, action| drop(app.update(Message::Notes(action)));
        act(&mut app, Do::Open);
        assert!(app.notes.open_note().is_some_and(|note| note.id == "old") && app.notes.window.as_ref().unwrap().preview);

        act(&mut app, Do::New);
        assert!(!app.notes.window.as_ref().unwrap().preview);
        act(&mut app, Do::Title("Nowa".into()));
        // The spaces at the start belong to the text.
        act(&mut app, Do::Body(Compose::Action(Action::Edit(Edit::Paste(Arc::new("  a\r\n  b".into()))))));
        act(&mut app, Do::Body(Compose::Action(Action::SelectAll)));
        act(&mut app, Do::Body(Compose::Format(Format::Bullets)));
        let formatted = app.notes.list[0].body.clone();
        assert_ne!(formatted, "  a\n  b");
        act(&mut app, Do::Body(Compose::Undo));
        assert_eq!(app.notes.list[0].body, "  a\n  b");
        act(&mut app, Do::Body(Compose::Redo));
        assert_eq!(app.notes.list[0].body, formatted);

        // Closing the window saves at once.
        let _ = app.update(Message::Cancel);
        assert!(app.notes.window.is_none());
        assert_eq!(load(&dir).0, app.notes.list);
        // Undo does not reach into the time before the note was opened.
        act(&mut app, Do::Open);
        act(&mut app, Do::Body(Compose::Undo));
        assert_eq!(app.notes.list[0].body, formatted);

        act(&mut app, Do::Delete);
        assert_eq!(app.notes.open_note().unwrap().id, "old");
        act(&mut app, Do::Save);
        assert_eq!(load(&dir).0.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
