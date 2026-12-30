//! Messages the user wants to find again. A bookmark knows its message by what was said, when and by whom, not by a number:
//! those change between starts, which is why bookmarks of the Tauri client lost their messages.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::Line;
use crate::servers;

pub const FILE: &str = "bookmarks.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    /// The id of the server.
    pub server: String,
    pub chat: String,
    pub nick: String,
    /// As in the history: local time, `YYYY-MM-DD HH:MM:SS`.
    pub time: String,
    pub text: String,
}

impl Bookmark {
    pub fn new(server: &str, chat: &str, line: &Line) -> Option<Self> {
        let nick = line.nick.clone()?;
        Some(Self { server: server.into(), chat: chat.into(), nick, time: line.time.clone(), text: line.text.clone() })
    }

    pub fn is_in(&self, server: &str, chat: &str) -> bool {
        self.server == server && self.chat.eq_ignore_ascii_case(chat)
    }

    /// The Tauri client keeps only the start of a long text.
    pub fn is(&self, line: &Line) -> bool {
        self.time == line.time && line.nick.as_ref() == Some(&self.nick) && line.text.starts_with(&self.text)
    }

    /// The same in both clients (`bookmarkKey` in handover.ts).
    /// shortcut: two bookmarks of one person in one second count as one when the client is changed; add the text if that happens.
    pub fn key(&self) -> String {
        format!("{}|{}|{}|{}", self.server, self.chat.to_lowercase(), self.time, self.nick.to_lowercase())
    }
}

/// The newest first, and a message when the file was unreadable.
pub fn load(dir: &Path) -> (Vec<Bookmark>, Option<String>) {
    servers::load_list(dir, FILE, "The list of bookmarks")
}

pub fn save(dir: &Path, bookmarks: &[Bookmark]) -> std::io::Result<()> {
    servers::write(dir, FILE, &serde_json::to_vec_pretty(bookmarks)?)
}
