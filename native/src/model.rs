//! Chat state, independent of the UI: IRC messages go in, buffers come out.

use crate::alerts::Alert;
use crate::history::{Entry, History, SYSTEM};
use crate::ignore::is_ignored;
use crate::markdown::NEWLINE;
use crate::reply::Reply;
use crate::view::t;
use crate::{reactions, reply};
use chrono::{DateTime, Local, TimeDelta};
use irc::proto::{ChannelMode, Command, Mode};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

mod catchup;
mod past;
mod people;
mod receive;
mod text;

use catchup::Support;
pub use people::{Known, Whois};
pub use text::{is_channel, split_mentions, split_message, strip_irc_codes};
use text::{mentions, plain, with_reason};

/// Lines kept in memory per conversation; "Show older" adds as many again.
// shortcut: Iced lays out every line, so a long history gets slower; virtualize the list to lift that.
pub const PAGE: usize = 300;
const PREFIXES: [char; 5] = ['~', '&', '@', '%', '+'];
/// Key of the buffer holding server replies; sorts before every channel.
pub const SERVER: &str = "";
/// How long someone counts as writing after the last sign of it.
const TYPING: Duration = Duration::from_secs(6);
/// How long the server can take to send a message back.
const ECHO: Duration = Duration::from_secs(30);
/// How long the answer about someone is good for.
const CHECK: Duration = Duration::from_secs(60);
/// How often the list of a channel can be asked for again, as in the Tauri client.
const REFRESH: Duration = Duration::from_secs(3);
/// How long to wait for the answer to a WHOIS, and how long the last one is shown again.
pub const ANSWER: Duration = Duration::from_secs(8);
const REPEAT: Duration = Duration::from_secs(5);

/// How many lines around a bookmark are shown, and how many at the end of the history are shown without a gap.
const AROUND: usize = 50;
const JOINED: usize = 1000;
/// Stands for the messages that were left out.
const GAP: &str = "\u{e000}gap";
/// More lines than any history has.
const ALL: usize = usize::MAX / 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Local time, `YYYY-MM-DD HH:MM:SS`.
    pub time: String,
    /// None for system lines (joins, parts, server replies).
    pub nick: Option<String>,
    pub text: String,
    /// Sent with /me.
    pub action: bool,
    pub mention: bool,
    /// Whether the author is ignored.
    pub ignored: bool,
    /// The id the server gave to the message.
    pub id: Option<String>,
    /// The message this one answers.
    pub reply: Option<Reply>,
    /// By which reactions find it.
    pub hash: u32,
    pub deleted: bool,
}

impl Line {
    /// Whether messages were left out here.
    pub fn is_gap(&self) -> bool {
        self.nick.is_none() && self.text == GAP
    }

    pub fn new(entry: Entry) -> Self {
        // Older logs have the quote in the text.
        let (raw, quoted) = if entry.reply.is_none() { reply::unquote(&entry.text) } else { (entry.text.as_str(), None) };
        let action = raw.strip_prefix("\u{1}ACTION ").map(|text| text.trim_end_matches('\u{1}'));
        let text = strip_irc_codes(action.unwrap_or(raw)).replace(NEWLINE, "\n");
        Self {
            hash: reactions::hash(raw),
            deleted: false,
            action: action.is_some(),
            mention: false,
            ignored: false,
            text,
            time: entry.time,
            nick: Some(entry.sender).filter(|sender| sender != SYSTEM),
            id: entry.id,
            reply: entry.reply.or(quoted),
        }
    }
}

#[derive(Debug)]
pub struct Buffer {
    pub name: String,
    pub topic: String,
    pub lines: VecDeque<Line>,
    /// Number of the first line. A line keeps its number when older ones are removed or added.
    pub first: i64,
    /// How many lines to keep; grows when the user asks for older ones.
    pub limit: usize,
    /// Lowercase nick -> (status prefixes, nick).
    pub members: BTreeMap<String, (String, String)>,
    /// The new list, while it arrives after a refresh. It replaces the old one, so people who are gone disappear.
    pub listing: Option<BTreeMap<String, (String, String)>>,
    pub refreshed: Option<Instant>,
    /// None until the server tells.
    pub invite_only: Option<bool>,
    /// The letters of its modes, as far as the server told.
    pub modes: BTreeSet<char>,
    pub unread: usize,
    pub mentioned: bool,
    /// How many of the last lines arrived since the conversation was left, for the "new messages" divider.
    pub fresh: usize,
    /// Tells which conversation was opened first.
    pub opened: u64,
    /// Up to when it was read, here or in another client, as far as the server knows. In the format of lines.
    read: String,
    /// Who is writing here, and since when that is known.
    typing: Vec<(String, Instant)>,
}

impl Buffer {
    /// The line with this number.
    pub fn line(&self, number: i64) -> Option<&Line> {
        self.lines.get(usize::try_from(number - self.first).ok()?)
    }

    pub fn typing(&self) -> impl Iterator<Item = &str> {
        self.typing.iter().filter(|(_, since)| since.elapsed() < TYPING).map(|(nick, _)| nick.as_str())
    }

    /// Whether the list of who is writing still has to be cleared.
    pub fn has_typing(&self) -> bool {
        !self.typing.is_empty()
    }

    fn set_typing(&mut self, nick: &str, is_typing: bool) {
        self.typing.retain(|(name, since)| !name.eq_ignore_ascii_case(nick) && since.elapsed() < TYPING);
        if is_typing {
            self.typing.push((nick.to_string(), Instant::now()));
        }
    }

    /// The time of the last message.
    fn last_message(&self) -> &str {
        self.lines.iter().rev().find(|line| line.nick.is_some()).map_or("", |line| &line.time)
    }
}

/// A message on its way to the server, which sends it back when it has `echo-message`.
#[derive(Debug)]
struct Pending {
    target: String,
    text: String,
    /// The number of its line; None for what is not shown, such as passwords for NickServ.
    line: Option<i64>,
    since: Instant,
}

#[derive(Debug)]
pub struct Model {
    pub nick: String,
    pub active: String,
    /// Whether this server is on screen and the window is in use; if not, its active conversation collects unread messages too.
    pub visible: bool,
    /// The conversations in tiles, by their lowercase names, when several are on screen, and whether the window is in use.
    pub tiled: HashSet<String>,
    pub in_use: bool,
    /// Keyed by the lowercase channel or nick.
    pub buffers: BTreeMap<String, Buffer>,
    /// The last problem with reading or writing the history.
    pub history_error: Option<String>,
    /// A message to notify about, taken by the app after every line from the server.
    pub alert: Option<Alert>,
    /// Whether messages of old bouncers start with their time.
    pub znc_times: bool,
    /// Whether the server passes on signs that someone is writing.
    pub has_tags: bool,
    /// Whether messages can be deleted (`draft/message-redaction`).
    pub can_redact: bool,
    /// Whether the server sends our own messages back, which tells their ids.
    has_echo: bool,
    pending: Vec<Pending>,
    /// Marked like the own nick.
    words: Vec<String>,
    /// Masks of ignored people.
    ignored: Vec<String>,
    /// Lowercase nick -> `user@host`, as far as they are known.
    addresses: HashMap<String, String>,
    /// How many conversations were opened.
    opened: u64,
    /// The length of our own `user@host`, which the server puts before every message.
    mask: usize,
    /// The message of the day.
    pub motd: Vec<String>,
    /// Lowercase nick -> (username, real name), as far as they are known.
    people: HashMap<String, (String, String)>,
    /// Lowercase channels whose people the app asked about. The answers are not shown.
    asked: HashSet<String>,
    /// Lowercase nicks of those who are away, with the reason when it is known.
    away: HashMap<String, String>,
    /// When the app last asked about someone.
    checked: HashMap<String, Instant>,
    pub whois: Option<Whois>,
    /// What the app has to send to the server.
    pub requests: Vec<Command>,
    support: Support,
    /// Whether the message being received is an older one that we asked for.
    is_old: bool,
    history: History,
}

impl Model {
    pub fn new(nick: &str, server: &str, history: History) -> Self {
        let mut model = Self {
            nick: nick.to_string(),
            active: SERVER.to_string(),
            visible: true,
            tiled: HashSet::new(),
            in_use: false,
            buffers: BTreeMap::new(),
            history_error: None,
            alert: None,
            znc_times: false,
            has_tags: false,
            can_redact: false,
            has_echo: false,
            pending: Vec::new(),
            words: Vec::new(),
            ignored: Vec::new(),
            addresses: HashMap::new(),
            opened: 0,
            // The longest one, until the server shows the real one.
            mask: 10 + 1 + 63,
            motd: Vec::new(),
            people: HashMap::new(),
            asked: HashSet::new(),
            away: HashMap::new(),
            checked: HashMap::new(),
            whois: None,
            requests: Vec::new(),
            support: Support::default(),
            is_old: false,
            history,
        };
        model.buffer(SERVER).name = server.to_string();
        model
    }

    /// How many bytes a message to `target` can have: a line has 512 with everything around it.
    pub fn room(&self, target: &str) -> usize {
        512usize.saturating_sub(":! PRIVMSG  :\r\n".len() + self.nick.len() + self.mask + target.len())
    }

    /// Differs when the message of the day differs.
    pub fn motd_fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.motd.hash(&mut hasher);
        hasher.finish()
    }

    /// Forgets the old connection: the server will answer from the start.
    pub fn connecting(&mut self) {
        self.begin_again();
        self.asked.clear();
        self.away.clear();
        self.checked.clear();
        self.buffers.values_mut().for_each(|buffer| buffer.invite_only = None);
        self.has_tags = false;
        self.can_redact = false;
        self.has_echo = false;
        self.pending.clear();
    }

    /// Takes over the marked words and ignored people, also for what is already shown.
    pub fn set_lists(&mut self, words: &[String], ignored: &[String]) {
        if self.words == words && self.ignored == ignored {
            return;
        }
        self.words = words.to_vec();
        self.ignored = ignored.to_vec();
        let mut buffers = std::mem::take(&mut self.buffers);
        buffers.values_mut().flat_map(|buffer| &mut buffer.lines).for_each(|line| self.judge(line));
        self.buffers = buffers;
    }

    /// Finds out whether a line mentions us and whether its author is ignored.
    fn judge(&self, line: &mut Line) {
        let author = line.nick.as_deref().filter(|nick| !nick.eq_ignore_ascii_case(&self.nick));
        let answers = line.reply.as_ref().is_some_and(|reply| reply.nick.eq_ignore_ascii_case(&self.nick));
        line.mention = author.is_some() && (answers || mentions(&line.text, &self.nick, &self.words));
        line.ignored = author.is_some_and(|nick| self.ignores(nick));
    }

    pub fn ignores(&self, nick: &str) -> bool {
        is_ignored(&self.ignored, nick, self.addresses.get(&nick.to_lowercase()).map_or("", String::as_str))
    }

    fn line(&self, entry: Entry) -> Line {
        let mut line = Line::new(entry);
        self.judge(&mut line);
        line
    }

    /// Removes those who stopped writing without a word.
    pub fn forget_typing(&mut self) {
        for buffer in self.buffers.values_mut() {
            buffer.typing.retain(|(_, since)| since.elapsed() < TYPING);
        }
    }

    /// The private conversations in the order of the settings.
    pub fn private(&self, alphabetical: bool, recent_first: bool, unread_first: bool) -> Vec<(&String, &Buffer)> {
        // The map is sorted by name.
        let mut list: Vec<_> = self.buffers.iter().filter(|(key, _)| *key != SERVER && !is_channel(key)).collect();
        if !alphabetical {
            list.sort_by_key(|(_, buffer)| buffer.opened);
        }
        if recent_first {
            list.sort_by(|(_, a), (_, b)| b.last_message().cmp(a.last_message()));
        }
        if unread_first {
            list.sort_by_key(|(_, buffer)| buffer.unread == 0);
        }
        list
    }

    /// The conversation with this name, created with its history when it is not open yet.
    pub fn buffer(&mut self, name: &str) -> &mut Buffer {
        let key = name.to_lowercase();
        if !self.buffers.contains_key(&key) {
            let lines = self.read_history(name, PAGE);
            self.watch(name, true);
            self.opened += 1;
            self.buffers.insert(
                key.clone(),
                Buffer {
                    name: name.to_string(),
                    topic: String::new(),
                    lines,
                    first: 0,
                    limit: PAGE,
                    members: BTreeMap::new(),
                    listing: None,
                    refreshed: None,
                    invite_only: None,
                    modes: BTreeSet::new(),
                    unread: 0,
                    mentioned: false,
                    fresh: 0,
                    opened: self.opened,
                    read: String::new(),
                    typing: Vec::new(),
                },
            );
        }
        self.buffers.get_mut(&key).expect("inserted above")
    }

    // shortcut: read on the UI thread, which is fine for the end of a file; use a task for thousands of lines.

    pub fn open(&mut self, name: &str) {
        let key = name.to_lowercase();
        if key != self.active {
            self.leave();
        }
        let buffer = self.buffer(name);
        buffer.unread = 0;
        buffer.mentioned = false;
        self.active = key;
    }

    /// The conversation on screen is being left: frees its older lines and forgets which ones were new.
    pub fn leave(&mut self) {
        self.mark_read(true);
        if !self.tiled.contains(&self.active) {
            self.shorten(&self.active.clone());
        }
    }

    fn shorten(&mut self, key: &str) {
        if let Some(left) = self.buffers.get_mut(key) {
            left.limit = PAGE;
            left.lines.drain(..left.lines.len().saturating_sub(PAGE));
            left.fresh = 0;
        }
    }

    pub fn set_tiled(&mut self, tiled: HashSet<String>) {
        let before = std::mem::replace(&mut self.tiled, tiled);
        for key in before.iter().filter(|key| **key != self.active && !self.tiled.contains(*key)).cloned().collect::<Vec<_>>() {
            self.shorten(&key);
        }
        for key in self.tiled.iter().filter(|_| self.in_use) {
            if let Some(buffer) = self.buffers.get_mut(key) {
                (buffer.unread, buffer.mentioned) = (0, false);
            }
        }
    }

    /// Whether the user sees a conversation, given by its lowercase name.
    fn is_on_screen(&self, key: &str) -> bool {
        self.visible && self.active == key || self.in_use && self.tiled.contains(key)
    }

    pub fn close(&mut self, name: &str) {
        let key = name.to_lowercase();
        if self.buffers.remove(&key).is_some() {
            self.watch(name, false);
        }
        if self.active == key {
            self.active = SERVER.to_string();
        }
    }

    /// Shows a note from the app itself; it is not part of the history.
    pub fn note(&mut self, target: &str, text: String) {
        self.show(target, Entry { time: format_time(Local::now()), sender: SYSTEM.into(), text, ..Entry::default() });
    }

    /// Records a message we sent.
    pub fn sent(&mut self, target: &str, text: &str) {
        self.replied(target, text, text, None);
    }

    /// Records a message we sent as `wire`, which can have a quote in front of the text.
    pub fn replied(&mut self, target: &str, wire: &str, text: &str, reply: Option<Reply>) {
        let time = Local::now();
        self.record(target, time, Entry { time: format_time(time), sender: self.nick.clone(), text: text.into(), id: None, reply });
        let buffer = self.buffer(target);
        let line = Some(buffer.first + buffer.lines.len() as i64 - 1);
        // What we write to ourselves comes back in any case.
        let echoes = usize::from(self.has_echo) + usize::from(target.eq_ignore_ascii_case(&self.nick));
        for _ in 0..echoes {
            self.pending.push(Pending { target: target.into(), text: plain(wire), line, since: Instant::now() });
        }
    }

    /// Prepares for the echo of a command that shows nothing in the chat and must not end up in the history.
    pub fn sent_quietly(&mut self, command: &Command) {
        let (target, text) = match command {
            Command::PRIVMSG(target, text) | Command::NOTICE(target, text) => (target, text),
            Command::Raw(name, args) if matches!(name.as_str(), "PRIVMSG" | "NOTICE") && args.len() > 1 => (&args[0], &args[1]),
            _ => return,
        };
        self.pending.push(Pending { target: target.clone(), text: plain(text), line: None, since: Instant::now() });
    }

    /// Takes the echo of a message that is already shown. False for one sent by another client of the same bouncer.
    fn take_echo(&mut self, target: &str, text: &str, id: &Option<String>) -> bool {
        let text = plain(text);
        // One that the server refused never comes back.
        self.pending.retain(|sent| sent.line.is_none() || sent.since.elapsed() < ECHO);
        let Some(index) = self.pending.iter().position(|sent| sent.target.eq_ignore_ascii_case(target) && sent.text == text) else {
            return false;
        };
        let sent = self.pending.remove(index);
        if let (Some(number), Some(id), Some(buffer)) = (sent.line, id, self.buffers.get_mut(&target.to_lowercase())) {
            let line = usize::try_from(number - buffer.first).ok().and_then(|index| buffer.lines.get_mut(index));
            if let Some(Line { time, nick: Some(nick), id: known @ None, .. }) = line {
                *known = Some(id.clone());
                let saved = self.history.confirm(target, time, nick, id);
                self.history_error = saved
                    .err()
                    .map(|error| format!("{}: {error}", t("History not saved", "Nie zapisano historii")))
                    .or(self.history_error.take());
            }
        }
        true
    }

    /// The id of our message with this number in the open conversation, when the server can delete it.
    pub fn deletable(&self, number: i64) -> Option<&str> {
        let line = self.buffers[&self.active].line(number)?;
        let is_ours = line.nick.as_ref().is_some_and(|nick| nick.eq_ignore_ascii_case(&self.nick));
        line.id.as_deref().filter(|_| is_ours && self.can_redact && !line.deleted)
    }

    /// The author of a message that others know by its id, and what reactions know it by.
    pub fn message(&self, chat: &str, id: &str) -> Option<(&str, u32)> {
        let line = self.buffers.get(&chat.to_lowercase())?.lines.iter().rev().find(|line| line.id.as_deref() == Some(id))?;
        Some((line.nick.as_deref()?, line.hash))
    }

    /// The message with this number in the open conversation, to be answered.
    pub fn answer(&self, number: i64) -> Option<Reply> {
        let buffer = &self.buffers[&self.active];
        let line = buffer.lines.get(usize::try_from(number - buffer.first).ok()?)?;
        Some(Reply::new(line.id.clone(), line.nick.as_deref()?, &line.text))
    }

    /// The number of the message that is answered by the one with this number.
    pub fn answered(&self, number: i64) -> Option<i64> {
        let buffer = &self.buffers[&self.active];
        let index = usize::try_from(number - buffer.first).ok()?;
        let reply = buffer.lines.get(index)?.reply.as_ref()?;
        let above = || buffer.lines.iter().take(index).enumerate().rev();
        let by_id = above().find(|(_, line)| reply.id.is_some() && line.id == reply.id);
        let found = by_id.or_else(|| above().find(|(_, line)| line.nick.as_deref().is_some_and(|nick| reply.quotes(nick, &line.text))));
        found.map(|(index, _)| buffer.first + index as i64)
    }

    /// Adds a line to a conversation and to its history.
    fn push(&mut self, target: &str, time: DateTime<Local>, nick: Option<String>, text: String) {
        self.record(
            target,
            time,
            Entry { time: format_time(time), sender: nick.unwrap_or_else(|| SYSTEM.into()), text, ..Entry::default() },
        );
    }

    fn record(&mut self, target: &str, time: DateTime<Local>, entry: Entry) {
        // A bouncer replays old messages after every connection.
        // shortcut: only the loaded lines are compared; use message ids for replays longer than that.
        if self.is_old || Local::now() - time > TimeDelta::seconds(10) {
            let new = Line::new(entry.clone());
            let is_same = |line: &Line| (&line.time, &line.nick, &line.text, line.action) == (&new.time, &new.nick, &new.text, new.action);
            if self.buffer(target).lines.iter().any(|line| is_same(line) || (line.id.is_some() && line.id == new.id)) {
                return;
            }
        }
        if target != SERVER {
            // The conversation must exist first: creating it reads the file this line goes to.
            self.buffer(target);
            self.save(target, &entry);
        }
        self.show(target, entry);
    }

    fn show(&mut self, target: &str, entry: Entry) {
        let line = self.line(entry);
        let from_other = line.nick.as_ref().is_some_and(|nick| !nick.eq_ignore_ascii_case(&self.nick)) && !line.ignored;
        let is_active = self.is_on_screen(&target.to_lowercase());
        let is_old = self.is_old;
        let buffer = self.buffer(target);
        let mut alert = None;
        // Read in another client before it came here.
        let is_read = is_old && line.time <= buffer.read;
        if from_other && !is_active && !is_read {
            buffer.unread += 1;
            buffer.mentioned |= line.mention;
            if let (Some(sender), true) = (&line.nick, target != SERVER && !is_old) {
                alert = Some(Alert { chat: buffer.name.clone(), sender: sender.clone(), text: line.text.clone(), mention: line.mention });
            }
        }
        if buffer.unread > 0 || buffer.fresh > 0 {
            buffer.fresh += 1;
        }
        if buffer.lines.len() >= buffer.limit {
            buffer.lines.pop_front();
            buffer.first += 1;
        }
        buffer.lines.push_back(line);
        self.alert = alert.or(self.alert.take());
    }
}

/// Tells a question about the modes of a channel from one about its people.
/// The `i` of `+i`.
pub fn letter(mode: &Mode<ChannelMode>) -> Option<char> {
    mode.to_string().chars().nth(1)
}

fn modes_of(channel: &str) -> String {
    format!("MODE {}", channel.to_lowercase())
}

fn format_time(time: DateTime<Local>) -> String {
    time.format("%Y-%m-%d %H:%M:%S").to_string()
}

#[cfg(test)]
mod tests;
