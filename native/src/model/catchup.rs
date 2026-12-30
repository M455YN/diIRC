//! What the server keeps for us while we are away or on another device: missed messages (`draft/chathistory`), how far
//! a chat was read (`draft/read-marker`), and who is there (`MONITOR`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use irc::client::prelude::{Command, Message, Prefix};
use irc::proto::BatchSubCommand;

use super::{format_time, is_channel, Model, SERVER};
use crate::negotiation::history_batch;

/// Messages asked for at once.
const PAGE: usize = 100;
/// shortcut: at most 5000 missed messages in a chat; load the rest while scrolling up when somebody needs more.
const PAGES: usize = 50;
/// For how long new messages wait for the older ones.
const PATIENCE: Duration = Duration::from_secs(15);
/// The pause between two reports of what was read.
const PAUSE: Duration = Duration::from_secs(5);

/// What this server can do, and what it is busy with.
#[derive(Debug, Default)]
pub struct Support {
    pub history: bool,
    pub marks: bool,
    /// How many people it watches for us; None when it does not.
    pub monitor: Option<usize>,
    pub limit: Option<usize>,
    /// The last message before this connection.
    since: Option<DateTime<Local>>,
    has_begun: bool,
    /// The open batches with older messages.
    batches: HashMap<String, Batch>,
    /// By lowercase chat.
    missed: HashMap<String, Missed>,
    marked: Option<Instant>,
    /// Lowercase nick -> whether they are connected.
    present: HashMap<String, bool>,
}

#[derive(Debug)]
struct Batch {
    chat: String,
    count: usize,
    last: Option<DateTime<Local>>,
}

/// A chat whose older messages are on their way. The new ones wait, to stay in order.
#[derive(Debug)]
struct Missed {
    from: Option<DateTime<Local>>,
    to: DateTime<Local>,
    pages: usize,
    /// The last message of the page before.
    last: Option<DateTime<Local>>,
    since: Instant,
    held: Vec<Message>,
}

impl Model {
    /// Forgets the old connection.
    pub(super) fn begin_again(&mut self) {
        self.release();
        self.requests.clear();
        let chats: Vec<String> = self.buffers.keys().filter(|key| *key != SERVER).cloned().collect();
        let since = chats.iter().filter_map(|chat| self.known_until(chat)).max();
        self.support = Support { since, ..Support::default() };
    }

    /// Shows what was held back, because nothing older will come any more.
    pub fn release(&mut self) {
        self.support.batches.clear();
        let missed = std::mem::take(&mut self.support.missed);
        missed.into_values().flat_map(|missed| missed.held).for_each(|message| self.receive(message));
    }

    /// The time of the last message of others here. Our own have the time of this computer, which may be wrong.
    fn known_until(&self, chat: &str) -> Option<DateTime<Local>> {
        let lines = &self.buffers.get(chat)?.lines;
        let is_other = |nick: &String| !nick.eq_ignore_ascii_case(&self.nick);
        let other = lines.iter().rev().find(|line| line.nick.as_ref().is_some_and(is_other));
        // Without one, what is older than the loaded lines may already be in the history.
        read_time(&other.or(lines.front())?.time)
    }

    /// We entered a channel: what was said there since the last time is asked for once its people are listed.
    pub(super) fn entered(&mut self, channel: &str, time: DateTime<Local>) {
        if self.support.history {
            let key = channel.to_lowercase();
            let from = self.known_until(&key);
            self.miss(key, from, time);
        }
    }

    fn miss(&mut self, key: String, from: Option<DateTime<Local>>, to: DateTime<Local>) {
        let held = self.support.missed.remove(&key).map(|missed| missed.held).unwrap_or_default();
        self.support.missed.insert(key, Missed { from, to, pages: 0, last: None, since: Instant::now(), held });
    }

    pub(super) fn ask_missed(&mut self, chat: &str) {
        let key = chat.to_lowercase();
        let limit = self.page().to_string();
        let Some(missed) = self.support.missed.get_mut(&key) else { return };
        missed.since = Instant::now();
        missed.pages += 1;
        let args = match missed.from {
            Some(from) if from >= missed.to => return self.caught_up(&key),
            Some(from) => vec!["BETWEEN".into(), chat.into(), stamp(from), stamp(missed.to), limit],
            None => vec!["BEFORE".into(), chat.into(), stamp(missed.to), limit],
        };
        self.requests.push(Command::Raw("CHATHISTORY".into(), args));
    }

    fn page(&self) -> usize {
        self.support.limit.filter(|limit| *limit > 0).map_or(PAGE, |limit| limit.min(PAGE))
    }

    fn caught_up(&mut self, key: &str) {
        let held = self.support.missed.remove(key).map(|missed| missed.held).unwrap_or_default();
        held.into_iter().for_each(|message| self.receive(message));
    }

    /// The server is done with greeting us, and has told what it can do.
    pub(super) fn begun(&mut self, time: DateTime<Local>) {
        if std::mem::replace(&mut self.support.has_begun, true) {
            return;
        }
        if let Some(limit) = self.support.monitor {
            let partners = self.buffers.iter().filter(|(key, _)| *key != SERVER && !is_channel(key)).map(|(_, buffer)| buffer.name.clone());
            // Ten nicks always fit into a line.
            let partners: Vec<String> = partners.take(limit).collect();
            self.requests.extend(partners.chunks(10).map(|nicks| Command::MONITOR("+".into(), Some(nicks.join(",")))));
        }
        if self.support.history {
            let since = self.support.since.unwrap_or(time - TimeDelta::days(7));
            let args = vec!["TARGETS".into(), stamp(since), stamp(time), self.page().to_string()];
            self.requests.push(Command::Raw("CHATHISTORY".into(), args));
        }
    }

    /// Somebody wrote to us, or we to them, while this client was not connected.
    pub(super) fn missed_chat(&mut self, nick: &str, time: DateTime<Local>) {
        // Channels are asked about when we enter them. What is said to services can be a password.
        if is_channel(nick) || nick.to_lowercase().ends_with("serv") || nick.contains(char::is_whitespace) {
            return;
        }
        if self.support.marks {
            self.requests.push(Command::Raw("MARKREAD".into(), vec![nick.into()]));
        }
        let key = nick.to_lowercase();
        let since = self.support.since.unwrap_or(time - TimeDelta::days(7));
        self.buffer(nick);
        let from = self.known_until(&key).map_or(since, |known| known.max(since));
        self.miss(key, Some(from), time);
        self.ask_missed(nick);
    }

    /// The server refused to tell about some chat.
    pub(super) fn no_history(&mut self, args: &[String]) {
        let keys: Vec<String> = args.iter().map(|arg| arg.to_lowercase()).filter(|key| self.support.missed.contains_key(key)).collect();
        if keys.is_empty() {
            return self.release();
        }
        keys.iter().for_each(|key| self.caught_up(key));
    }

    pub(super) fn batch(&mut self, name: &str, kind: Option<&BatchSubCommand>, args: Option<&Vec<String>>) {
        if let (Some(id), Some(chat)) = (name.strip_prefix('+'), history_batch(kind, args)) {
            self.support.batches.insert(id.into(), Batch { chat: chat.into(), count: 0, last: None });
            return;
        }
        let Some(Batch { chat, count, last }) = name.strip_prefix('-').and_then(|id| self.support.batches.remove(id)) else { return };
        let (key, page) = (chat.to_lowercase(), self.page());
        let Some(missed) = self.support.missed.get_mut(&key) else { return };
        let is_more = count >= page && missed.pages < PAGES && missed.from.is_some() && last > missed.last;
        if is_more {
            missed.last = last;
            // Others may have the same time as the last one. What comes twice is shown once.
            missed.from = last.map(|last| last - TimeDelta::milliseconds(1));
            self.ask_missed(&chat);
        } else {
            self.caught_up(&key);
        }
    }

    /// Whether this is an older message that we asked for.
    pub(super) fn counts_as_old(&mut self, message: &Message, time: Option<DateTime<Local>>) -> bool {
        let id = message.tags.iter().flatten().find(|tag| tag.0 == "batch").and_then(|tag| tag.1.as_deref());
        let Some(batch) = id.and_then(|id| self.support.batches.get_mut(id)) else { return false };
        batch.count += 1;
        batch.last = batch.last.max(time);
        true
    }

    /// Keeps a new message until the older ones are there. Gives back one that can be shown now.
    pub(super) fn hold(&mut self, message: Message) -> Option<Message> {
        if self.support.missed.is_empty() {
            return Some(message);
        }
        if self.support.missed.values().any(|missed| missed.since.elapsed() > PATIENCE) {
            self.release();
            return Some(message);
        }
        let (Command::PRIVMSG(target, _), Some(Prefix::Nickname(from, ..))) = (&message.command, &message.prefix) else {
            return Some(message);
        };
        let is_old = message.tags.iter().flatten().any(|tag| tag.0 == "batch");
        if is_old || from.eq_ignore_ascii_case(&self.nick) {
            return Some(message);
        }
        let chat = if is_channel(target) { target } else { from };
        match self.support.missed.get_mut(&chat.to_lowercase()) {
            Some(missed) => missed.held.push(message),
            None => return Some(message),
        }
        None
    }

    /// Another client of ours read a chat up to some time.
    pub(super) fn read_elsewhere(&mut self, target: &str, mark: &str) {
        let time = mark.strip_prefix("timestamp=").and_then(|time| DateTime::parse_from_rfc3339(time).ok());
        let (Some(time), Some(buffer)) = (time, self.buffers.get_mut(&target.to_lowercase())) else { return };
        let read = format_time(time.with_timezone(&Local));
        if read <= buffer.read {
            return;
        }
        let is_other = |nick: &String| !nick.eq_ignore_ascii_case(&self.nick);
        let left = buffer.lines.iter().filter(|line| line.time > read && !line.ignored && line.nick.as_ref().is_some_and(is_other)).count();
        buffer.read = read;
        buffer.unread = buffer.unread.min(left);
        if buffer.unread == 0 {
            (buffer.mentioned, buffer.fresh) = (false, 0);
        }
    }

    /// Tells the server how far the chats on screen were read. Without `now` only every few seconds.
    pub fn mark_read(&mut self, now: bool) {
        let is_early = !now && self.support.marked.is_some_and(|last| last.elapsed() < PAUSE);
        if is_early || !self.support.marks {
            return;
        }
        for key in self.tiled.iter().filter(|key| **key != self.active).chain([&self.active]).cloned().collect::<Vec<_>>() {
            if key != SERVER && self.is_on_screen(&key) && !self.support.missed.contains_key(&key) {
                self.mark_chat_read(&key);
            }
        }
    }

    fn mark_chat_read(&mut self, key: &str) {
        let Some(buffer) = self.buffers.get_mut(key) else { return };
        let last = buffer.last_message();
        // The whole second, because lines have no milliseconds.
        let Some(time) = read_time(last).filter(|_| last > buffer.read.as_str()) else { return };
        buffer.read = last.to_string();
        let args = vec![buffer.name.clone(), stamp(time + TimeDelta::milliseconds(999))];
        self.requests.push(Command::Raw("MARKREAD".into(), args));
        self.support.marked = Some(Instant::now());
    }

    /// Starts or stops watching whether the partner of a private conversation is there.
    pub(super) fn watch(&mut self, name: &str, start: bool) {
        if self.support.has_begun && self.support.monitor.is_some() && name != SERVER && !is_channel(name) {
            self.requests.push(Command::MONITOR(if start { "+" } else { "-" }.into(), Some(name.into())));
        }
    }

    pub(super) fn seen(&mut self, list: &str, is_there: bool) {
        for person in list.split(',').filter(|person| !person.is_empty()) {
            let nick = person.split('!').next().unwrap_or(person).to_lowercase();
            if !is_there {
                self.away.remove(&nick);
            }
            self.support.present.insert(nick, is_there);
        }
    }

    /// Whether someone is connected; None when the server does not tell.
    pub fn is_present(&self, nick: &str) -> Option<bool> {
        self.support.present.get(&nick.to_lowercase()).copied()
    }
}

fn stamp(time: DateTime<Local>) -> String {
    format!("timestamp={}", time.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn read_time(time: &str) -> Option<DateTime<Local>> {
    NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").ok()?.and_local_timezone(Local).earliest()
}
