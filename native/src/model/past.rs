//! The history on disk: loading older messages, finding one of them, writing new ones and deleting.

use crate::bookmarks::Bookmark;
use crate::history::{Entry, History, SYSTEM};
use crate::reactions;
use crate::reply::Reply;
use crate::view::t;
use std::collections::{HashMap, HashSet, VecDeque};

use super::*;

impl Model {
    pub fn read_history(&mut self, target: &str, count: usize) -> VecDeque<Line> {
        if target == SERVER {
            return VecDeque::new();
        }
        match self.history.load(target, count) {
            Ok(mut entries) => {
                fill_replies(&mut entries);
                entries.into_iter().map(|entry| self.line(entry)).collect()
            }
            Err(error) => {
                self.history_error = Some(format!("{}: {error}", t("History not loaded", "Nie wczytano historii")));
                VecDeque::new()
            }
        }
    }

    /// Finds a bookmarked message in the open conversation, however old it is, and returns its number.
    /// shortcut: the whole file is read on the UI thread; search it in a task when histories reach hundreds of megabytes.
    pub fn reveal(&mut self, mark: &Bookmark) -> Option<i64> {
        let find = |buffer: &Buffer| Some(buffer.first + buffer.lines.iter().position(|line| mark.is(line))? as i64);
        let key = self.active.clone();
        if let Some(number) = find(&self.buffers[&key]) {
            return Some(number);
        }
        let entries = self.whole_history(&key)?;
        let at = entries.iter().position(|entry| entry.time == mark.time && mark.is(&Line::new(entry.clone())))?;
        self.show_part(&key, entries, at.saturating_sub(AROUND), at + AROUND);
        find(&self.buffers[&key])
    }

    fn whole_history(&mut self, key: &str) -> Option<Vec<Entry>> {
        let entries = self.history.load(key, ALL);
        entries.map_err(|error| self.history_error = Some(format!("{}: {error}", t("History not loaded", "Nie wczytano historii")))).ok()
    }

    /// Shows a part of the history above the newest lines, with a gap when it is far away from them.
    fn show_part(&mut self, key: &str, mut entries: Vec<Entry>, from: usize, to: usize) {
        let is_joined = entries.len() - from <= JOINED;
        if !is_joined {
            entries.truncate(to);
        }
        entries.drain(..from);
        fill_replies(&mut entries);
        let mut lines: VecDeque<Line> = entries.into_iter().map(|entry| self.line(entry)).collect();
        let buffer = self.buffer(key);
        // An older part goes, so the lines stay in order.
        if let Some(gap) = buffer.lines.iter().position(Line::is_gap) {
            buffer.lines.drain(..=gap);
            buffer.first += gap as i64 + 1;
        }
        if is_joined {
            buffer.first += buffer.lines.len() as i64 - lines.len() as i64;
        } else {
            lines.push_back(Line::new(Entry { sender: SYSTEM.into(), text: GAP.into(), ..Entry::default() }));
            buffer.first -= lines.len() as i64;
            lines.append(&mut buffer.lines);
        }
        // With room left the beginning of the conversation is shown instead of a button for older messages.
        buffer.limit = lines.len() + usize::from(from == 0);
        buffer.lines = lines;
    }

    pub fn show_older(&mut self) {
        let key = self.active.clone();
        let buffer = self.buffer(&key);
        // New messages can push out everything above the gap.
        if buffer.lines.front().is_some_and(Line::is_gap) {
            buffer.lines.pop_front();
            buffer.first += 1;
        }
        let buffer = &self.buffers[&key];
        if let Some(gap) = buffer.lines.iter().position(Line::is_gap) {
            let (first, last) = (buffer.lines[0].clone(), buffer.lines[gap - 1].clone());
            let Some(entries) = self.whole_history(&key) else { return };
            let find = |line: &Line| entries.iter().position(|entry| entry.time == line.time && Line::new(entry.clone()).text == line.text);
            if let (Some(from), Some(to)) = (find(&first), find(&last)) {
                self.show_part(&key, entries, from.saturating_sub(PAGE), to + 1);
            }
            return;
        }
        let limit = self.buffers[&key].limit + PAGE;
        let lines = self.read_history(&key, limit);
        let buffer = self.buffer(&key);
        // Keeps what is shown when the history could not be read.
        if lines.len() >= buffer.lines.len() {
            buffer.first -= (lines.len() - buffer.lines.len()) as i64;
            buffer.lines = lines;
        }
        buffer.limit = limit;
    }

    /// Switches to other history files and reloads the open conversations.
    pub fn set_history(&mut self, history: History) {
        self.history = history;
        for key in self.buffers.keys().filter(|key| *key != SERVER).cloned().collect::<Vec<_>>() {
            let lines = self.read_history(&key, PAGE);
            let buffer = self.buffer(&key);
            buffer.lines = lines;
            buffer.limit = PAGE;
        }
    }

    /// What comes until `write_history` goes to the disk with one write for every conversation.
    pub fn hold_history(&self) {
        self.history.hold();
    }

    pub fn write_history(&mut self) {
        if let Err(error) = self.history.flush() {
            self.history_error = Some(format!("{}: {error}", t("History not saved", "Nie zapisano historii")));
        }
    }

    pub fn save(&mut self, target: &str, entry: &Entry) {
        // Only our own messages get their ids later.
        if let Err(error) = self.history.append(target, entry, entry.sender == self.nick) {
            self.history_error = Some(format!("{}: {error}", t("History not saved", "Nie zapisano historii")));
        }
    }

    /// Someone deleted a message: a note takes its place, and the history forgets it.
    pub fn redact(&mut self, target: &str, id: &str) {
        if let Err(error) = self.history.erase(target, id) {
            self.history_error = Some(format!("{}: {error}", t("History not saved", "Nie zapisano historii")));
        }
        let lines = self.buffers.get_mut(&target.to_lowercase()).into_iter().flat_map(|buffer| &mut buffer.lines);
        for line in lines.filter(|line| line.id.as_deref() == Some(id)) {
            line.text = t("This message was deleted.", "Ta wiadomość została usunięta.").into();
            (line.deleted, line.action, line.mention, line.reply) = (true, false, false, None);
            line.hash = reactions::hash("");
        }
    }
}

/// Finds what is answered by messages that only have its id.
fn fill_replies(entries: &mut [Entry]) {
    let is_open = |reply: &Reply| reply.id.is_some() && reply.preview.is_empty();
    let wanted: HashSet<String> =
        entries.iter().filter_map(|entry| entry.reply.as_ref().filter(|reply| is_open(reply))?.id.clone()).collect();
    let known: HashMap<String, Reply> = entries
        .iter()
        .filter_map(|entry| {
            let id = entry.id.clone().filter(|id| wanted.contains(id))?;
            let line = Line::new(entry.clone());
            Some((id, Reply::new(line.id, &entry.sender, &line.text)))
        })
        .collect();
    for reply in entries.iter_mut().filter_map(|entry| entry.reply.as_mut()).filter(|reply| is_open(reply)) {
        if let Some(found) = reply.id.as_ref().and_then(|id| known.get(id)) {
            *reply = found.clone();
        }
    }
}
