//! The window opened with Ctrl+K, which finds channels, people, other servers and actions
//! (`src/components/server/server-search.tsx`), and unlike there also messages.

use std::io;

use crate::bookmarks::Bookmark;
use crate::history::History;
use crate::search::{self, Query};
use crate::Message;

pub const FIELD_ID: &str = "quick";
pub const LIST_ID: &str = "quick-list";
/// Heights in the list, known here so that the chosen entry can be scrolled to.
pub const HEADING: f32 = 28.0;
pub const ROW: f32 = 42.0;
pub const VISIBLE: f32 = 300.0;
/// shortcut: a longer group is cut, as nobody reads it; writing more of the name finds the rest.
const GROUP: usize = 100;
/// The newest messages shown. The search of one conversation, which has filters, shows all.
const MESSAGES: usize = 20;

#[derive(Debug, Clone)]
pub enum Do {
    /// Opens the window or closes it.
    Toggle,
    Input(String),
    /// Moves to the next entry, or to the one before.
    Move(bool),
    Submit,
    Pick(usize),
    /// The user stopped typing this.
    Due(String),
    /// What was found for this text.
    Found(String, Result<Vec<Bookmark>, String>),
}

#[derive(Default)]
pub struct Window {
    pub text: String,
    pub chosen: usize,
    /// The messages with this text; None until they are found.
    pub messages: Option<Result<Vec<Bookmark>, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Group {
    Channels,
    People,
    Servers,
    Actions,
    /// The last one, as it comes later and must not move the others.
    Messages,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub group: Group,
    pub label: String,
    /// A line above it.
    pub about: String,
    pub message: Message,
}

/// What contains the text, group by group; what begins with it comes first.
pub fn find(groups: impl IntoIterator<Item = Vec<Entry>>, text: &str) -> Vec<Entry> {
    let text = text.trim().to_lowercase();
    let mut found = Vec::new();
    for mut group in groups {
        group.retain(|entry| entry.label.to_lowercase().contains(&text));
        group.sort_by_key(|entry| !entry.label.trim_start_matches('#').to_lowercase().starts_with(text.trim_start_matches('#')));
        group.truncate(GROUP);
        found.append(&mut group);
    }
    found
}

/// Whether the text is long enough to look for it in messages.
pub fn is_enough(text: &str) -> bool {
    text.trim().chars().count() > 1
}

/// Reads the whole history of these conversations, so it belongs outside of the UI thread.
pub fn find_messages(history: &History, server: &str, chats: Vec<String>, query: &Query, senders: &[String]) -> io::Result<Vec<Bookmark>> {
    let mut found = Vec::new();
    for chat in chats {
        let hits = search::run(history, &chat, query, senders, true)?.hits.into_iter().take(MESSAGES);
        found.extend(hits.map(|hit| Bookmark {
            server: server.to_string(),
            chat: chat.clone(),
            nick: hit.nick,
            time: hit.time,
            text: hit.text,
        }));
    }
    found.sort_by(|one, other| other.time.cmp(&one.time));
    found.truncate(MESSAGES);
    Ok(found)
}

/// One line of a message, cut at the start when what was found would be out of sight.
pub fn excerpt(text: &str, query: &Query) -> String {
    const BEFORE: usize = 30;
    let text = text.replace('\n', " ");
    let start = query.marks(&text).first().map_or(0, |mark| mark.start);
    match text[..start].char_indices().rev().nth(BEFORE) {
        Some((cut, _)) if cut > 0 => format!("…{}", &text[cut..]),
        _ => text,
    }
}

/// How far the list is scrolled when the chosen entry is in its middle.
pub fn offset(entries: &[Entry], chosen: usize) -> f32 {
    let headings = 1 + entries.windows(2).take(chosen).filter(|pair| pair[0].group != pair[1].group).count();
    (headings as f32 * HEADING + (chosen as f32 + 0.5) * ROW - VISIBLE / 2.0).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_found_by_any_part_of_their_name() {
        let group = |group, labels: &[&str]| {
            labels
                .iter()
                .map(|label| Entry { group, label: label.to_string(), about: String::new(), message: Message::Menu })
                .collect::<Vec<_>>()
        };
        let all = || [group(Group::Channels, &["#rozmowy", "#Żaby", "#moja"]), group(Group::People, &["Tomek", "ola"])];
        let labels = |text: &str| find(all(), text).into_iter().map(|entry| entry.label).collect::<Vec<_>>();
        assert_eq!(labels(""), ["#rozmowy", "#Żaby", "#moja", "Tomek", "ola"]);
        assert_eq!(labels(" MO "), ["#moja", "#rozmowy"]);
        assert_eq!((labels("#mo"), labels("żab"), labels("xyz").len()), (vec!["#moja".to_string()], vec!["#Żaby".to_string()], 0));

        let query = Query::new("kot", Default::default());
        assert_eq!(excerpt("krótki\nkot", &query), "krótki kot");
        let long = excerpt(&format!("{}kot i pies", "żółw ".repeat(20)), &query);
        assert!(long.starts_with('…') && long.ends_with("żółw kot i pies") && long.chars().count() < 45, "{long}");

        let entries = find(all(), "");
        assert_eq!(offset(&entries, 0), 0.0);
        // The second heading counts from the first person on.
        assert_eq!(offset(&entries, 4) - offset(&entries, 3), ROW);
        assert_eq!(offset(&[entries.clone(), entries].concat(), 8), 4.0 * HEADING + 8.5 * ROW - VISIBLE / 2.0);
    }
}
