//! Chat state, independent of the UI: IRC messages go in, buffers come out.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveTime, TimeDelta};
use irc::proto::{CapSubCommand, ChannelMode, Command, Message, Mode, Prefix, Response};

mod catchup;

use crate::alerts::Alert;
use crate::bookmarks::Bookmark;
use crate::ignore::is_ignored;
use crate::markdown::NEWLINE;
use crate::history::{Entry, History, SYSTEM};
use crate::negotiation::{CHATHISTORY, READ_MARKER};
use crate::reactions;
use crate::reply::{self, Reply};
use crate::servers::Names;
use crate::view::t;
use catchup::Support;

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

/// What a server can tell about someone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Known {
    User,
    RealName,
    Server,
    Operator,
    Away,
    Idle,
    SignOn,
    Channels,
    Account,
    Bot,
    Host,
    Modes,
    Secure,
}

/// A question about someone, asked from the menu.
#[derive(Debug)]
pub struct Whois {
    pub nick: String,
    pub facts: Vec<(Known, String)>,
    pub done: bool,
    since: Instant,
}

impl Whois {
    pub fn is_late(&self) -> bool {
        self.since.elapsed() >= ANSWER
    }

    /// Takes a part of the answer. False when it is about something else.
    fn take(&mut self, code: u16, args: &[String]) -> bool {
        if self.done || self.is_late() || !args.get(1).is_some_and(|nick| nick.eq_ignore_ascii_case(&self.nick)) {
            return false;
        }
        let arg = |index: usize| args.get(index).map(|arg| strip_irc_codes(arg)).unwrap_or_default();
        let last = arg(args.len() - 1);
        let known = match code {
            311 => {
                self.facts.push((Known::User, format!("{}@{}", arg(2), arg(3))));
                Known::RealName
            }
            312 => return self.add(Known::Server, format!("{} ({last})", arg(2))),
            317 => {
                self.facts.push((Known::Idle, arg(2)));
                return args.len() <= 4 || self.add(Known::SignOn, arg(3));
            }
            330 => return self.add(Known::Account, arg(2)),
            301 => Known::Away,
            313 => Known::Operator,
            319 => Known::Channels,
            335 => Known::Bot,
            378 => Known::Host,
            379 => Known::Modes,
            671 => Known::Secure,
            318 => {
                self.done = true;
                return true;
            }
            // There is no one with this nick. The end still comes.
            401 => return true,
            _ => return false,
        };
        self.add(known, last)
    }

    fn add(&mut self, known: Known, value: String) -> bool {
        self.facts.push((known, value));
        true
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

    /// What to call someone in the chat; the nick when nothing else is known.
    pub fn display_name<'a>(&'a self, nick: &'a str, names: Names) -> &'a str {
        let Some((username, real_name)) = self.people.get(&nick.to_lowercase()) else { return nick };
        let name = match names {
            Names::Nick => nick,
            Names::RealName => real_name,
            Names::Username => username,
        };
        if name.is_empty() { nick } else { name }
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

    /// The nicks and real names of everyone in the open channels and private conversations, sorted.
    pub fn known_people(&self) -> Vec<(String, String)> {
        let partners = self.buffers.iter().filter(|(key, _)| *key != SERVER && !is_channel(key)).map(|(_, buffer)| &buffer.name);
        let nicks = self.buffers.values().flat_map(|buffer| buffer.members.values().map(|(_, nick)| nick)).chain(partners).chain([&self.nick]);
        let people: BTreeMap<String, &String> = nicks.map(|nick| (nick.to_lowercase(), nick)).collect();
        people.into_iter().map(|(key, nick)| (nick.clone(), self.people.get(&key).map(|(_, real)| real.clone()).unwrap_or_default())).collect()
    }

    /// Nicks that start with what was typed: those of the open channel, or the other one in a private conversation.
    pub fn nicks_like(&self, start: &str) -> Vec<String> {
        let Some(buffer) = self.buffers.get(&self.active).filter(|_| self.active != SERVER) else { return Vec::new() };
        let partner = (!is_channel(&self.active)).then_some(&buffer.name);
        let start = start.to_lowercase();
        let nicks = buffer.members.values().map(|(_, nick)| nick).chain(partner);
        nicks.filter(|nick| nick.to_lowercase().starts_with(&start) && !nick.eq_ignore_ascii_case(&self.nick) && !self.ignores(nick)).cloned().collect()
    }

    /// Notes that a WHO for this channel or nick is being sent by the app itself.
    pub fn asks_about(&mut self, channel: &str) {
        self.asked.insert(channel.to_lowercase());
    }

    /// Prepares the open channel for a new list of its people. False when it was asked for a moment ago.
    pub fn asks_names(&mut self) -> bool {
        let Some(buffer) = self.buffers.get_mut(&self.active).filter(|buffer| is_channel(&buffer.name)) else { return false };
        if buffer.refreshed.is_some_and(|last| last.elapsed() < REFRESH) {
            return false;
        }
        (buffer.listing, buffer.refreshed) = (Some(BTreeMap::new()), Some(Instant::now()));
        true
    }

    /// Whether what is known about someone may be out of date. True at most once a minute.
    pub fn needs_check(&mut self, nick: &str) -> bool {
        let last = self.checked.insert(nick.to_lowercase(), Instant::now());
        let is_due = last.is_none_or(|last| last.elapsed() >= CHECK);
        if let (false, Some(last)) = (is_due, last) {
            self.checked.insert(nick.to_lowercase(), last);
        }
        is_due
    }

    /// The `user@host` of someone.
    pub fn address(&self, nick: &str) -> Option<&str> {
        self.addresses.get(&nick.to_lowercase()).map(String::as_str)
    }

    /// The reason why someone is away, which can be empty. None for those who are there.
    pub fn away(&self, nick: &str) -> Option<&str> {
        // The usual text of clients says nothing.
        self.away.get(&nick.to_lowercase()).map(|reason| if reason.trim().eq_ignore_ascii_case("away") { "" } else { reason })
    }

    /// Whether someone has one of these prefixes on a channel.
    pub fn has_status(&self, channel: &str, nick: &str, prefixes: &[char]) -> bool {
        let member = self.buffers.get(&channel.to_lowercase()).and_then(|buffer| buffer.members.get(&nick.to_lowercase()));
        member.is_some_and(|(own, _)| own.contains(prefixes))
    }

    /// The channels where we can invite someone, and where that is needed.
    pub fn invite_channels(&self) -> impl Iterator<Item = &str> {
        self.led_channels(Some(true))
    }

    /// Our channels whose modes have to be asked for first. The answers are not shown.
    pub fn ask_modes(&mut self) -> Vec<String> {
        let channels: Vec<_> = self.led_channels(None).map(String::from).collect();
        let new = |channel: &String| self.asked.insert(modes_of(channel));
        channels.into_iter().filter(new).collect()
    }

    /// Notes that the modes of a channel are asked for by the app itself.
    pub fn asks_modes(&mut self, channel: &str) {
        self.asked.insert(modes_of(channel));
    }

    fn led_channels(&self, invite_only: Option<bool>) -> impl Iterator<Item = &str> {
        let ours = self.buffers.iter().filter(move |(key, buffer)| buffer.invite_only == invite_only && self.has_status(key, &self.nick, &['~', '&', '@', '%']));
        ours.map(|(_, buffer)| buffer.name.as_str())
    }

    /// Prepares for the answer about someone. False when there is one from just now.
    pub fn asks_whois(&mut self, nick: &str) -> bool {
        let is_fresh = self.whois.as_ref().is_some_and(|whois| whois.done && whois.since.elapsed() < REPEAT && whois.nick.eq_ignore_ascii_case(nick));
        if !is_fresh {
            self.whois = Some(Whois { nick: nick.into(), facts: Vec::new(), done: false, since: Instant::now() });
        }
        !is_fresh
    }

    fn set_away(&mut self, nick: &str, reason: Option<String>) {
        match reason {
            Some(reason) => self.away.insert(nick.to_lowercase(), strip_irc_codes(&reason)),
            None => self.away.remove(&nick.to_lowercase()),
        };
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
    fn read_history(&mut self, target: &str, count: usize) -> VecDeque<Line> {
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
        let Some(index) = self.pending.iter().position(|sent| sent.target.eq_ignore_ascii_case(target) && sent.text == text) else { return false };
        let sent = self.pending.remove(index);
        if let (Some(number), Some(id), Some(buffer)) = (sent.line, id, self.buffers.get_mut(&target.to_lowercase())) {
            let line = usize::try_from(number - buffer.first).ok().and_then(|index| buffer.lines.get_mut(index));
            if let Some(Line { time, nick: Some(nick), id: known @ None, .. }) = line {
                *known = Some(id.clone());
                let saved = self.history.confirm(target, time, nick, id);
                self.history_error = saved.err().map(|error| format!("{}: {error}", t("History not saved", "Nie zapisano historii"))).or(self.history_error.take());
            }
        }
        true
    }

    /// Someone deleted a message: a note takes its place, and the history forgets it.
    fn redact(&mut self, target: &str, id: &str) {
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
        self.record(target, time, Entry { time: format_time(time), sender: nick.unwrap_or_else(|| SYSTEM.into()), text, ..Entry::default() });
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

    fn save(&mut self, target: &str, entry: &Entry) {
        // Only our own messages get their ids later.
        if let Err(error) = self.history.append(target, entry, entry.sender == self.nick) {
            self.history_error = Some(format!("{}: {error}", t("History not saved", "Nie zapisano historii")));
        }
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

    /// Feeds in one message from the server. The system lines are worded as in the logs of the Tauri client.
    pub fn receive(&mut self, message: Message) {
        let Some(mut message) = self.hold(message) else { return };
        let time = message
            .tags
            .iter()
            .flatten()
            .find(|tag| tag.0 == "time")
            .and_then(|tag| DateTime::parse_from_rfc3339(tag.1.as_deref()?).ok())
            .map(|time| time.with_timezone(&Local));
        self.is_old = self.counts_as_old(&message, time);
        let time = match (time, &mut message.command) {
            (None, Command::PRIVMSG(_, text) | Command::NOTICE(_, text)) if self.znc_times => take_time(text),
            (time, _) => time,
        };
        let time = time.unwrap_or_else(Local::now);
        let source = message.source_nickname().map(str::to_string);
        let username = match &message.prefix {
            Some(Prefix::Nickname(_, username, _)) => username.trim_start_matches('~').to_string(),
            _ => String::new(),
        };
        let from = source.clone().unwrap_or_default();
        let is_me = from.eq_ignore_ascii_case(&self.nick);
        if let (true, Some(Prefix::Nickname(_, username, host))) = (is_me, &message.prefix) {
            if !host.is_empty() {
                self.mask = username.len() + 1 + host.len();
            }
        }
        if let Some(Prefix::Nickname(nick, username, host)) = &message.prefix {
            if !host.is_empty() {
                self.addresses.insert(nick.to_lowercase(), format!("{username}@{host}"));
            }
        }

        match message.command {
            Command::PRIVMSG(ref target, ref text) | Command::NOTICE(ref target, ref text) => {
                let is_notice = matches!(message.command, Command::NOTICE(..));
                let buffer = if is_channel(target) {
                    target.as_str()
                } else if source.is_none() || (is_notice && !is_me) {
                    SERVER
                } else if is_me {
                    target // Our own message sent from another client of the same bouncer.
                } else {
                    &from
                };
                if is_notice && !is_me && self.ignores(&from) {
                    return;
                }
                if let Some(buffer) = self.buffers.get_mut(&buffer.to_lowercase()) {
                    buffer.set_typing(&from, false);
                }
                let tag = |names: [&str; 2]| {
                    let tag = message.tags.iter().flatten().find(|tag| names.contains(&tag.0.trim_start_matches('+')));
                    tag.and_then(|tag| tag.1.clone()).filter(|id| !id.is_empty())
                };
                let id = tag(["msgid", "draft/msgid"]);
                if is_me && !self.is_old && self.take_echo(target, text, &id) {
                    return;
                }
                // Other CTCP requests are not messages; `luna` takes them.
                if !text.starts_with('\u{1}') || text.starts_with("\u{1}ACTION ") {
                    let Some(source) = source else { return self.push(buffer, time, None, text.clone()) };
                    let (text, quoted) = reply::unquote(text);
                    let reply = self.find_reply(buffer, tag(["draft/reply", "reply"]), quoted);
                    let text = reply.as_ref().map_or(text, |reply| reply::without_name(text, &reply.nick)).to_string();
                    self.record(buffer, time, Entry { time: format_time(time), sender: source, text, id, reply });
                }
            }
            Command::JOIN(channel, _, real_name) => {
                let known = self.people.entry(from.to_lowercase()).or_default();
                // Someone else may use a nick that was seen before.
                if real_name.is_some() || known.0 != username {
                    *known = (username, real_name.map(|name| strip_irc_codes(name.trim())).unwrap_or_default());
                }
                if is_me {
                    // After a reconnect the channel is already there: keep the one being read open.
                    if !self.buffers.contains_key(&channel.to_lowercase()) {
                        self.open(&channel);
                    }
                    let buffer = self.buffer(&channel);
                    buffer.members.clear();
                    buffer.listing = None;
                    let buffer = self.buffer(&channel);
                    buffer.invite_only = None;
                    buffer.modes.clear();
                    self.entered(&channel, time);
                }
                self.buffer(&channel).members.insert(from.to_lowercase(), (String::new(), from.clone()));
                self.push(&channel, time, None, format!("{from} has joined"));
            }
            Command::PART(channel, _) if is_me => self.close(&channel),
            Command::PART(channel, reason) => {
                self.buffer(&channel).members.remove(&from.to_lowercase());
                self.push(&channel, time, None, with_reason(format!("{from} has left"), reason));
            }
            Command::KICK(channel, user, reason) => {
                let me = user.eq_ignore_ascii_case(&self.nick);
                let members = &mut self.buffer(&channel).members;
                if me {
                    members.clear();
                } else {
                    members.remove(&user.to_lowercase());
                }
                self.push(&channel, time, None, with_reason(format!("{user} was kicked from {channel} by {from}"), reason));
            }
            Command::QUIT(reason) => {
                self.people.remove(&from.to_lowercase());
                self.away.remove(&from.to_lowercase());
                self.checked.remove(&from.to_lowercase());
                self.addresses.remove(&from.to_lowercase());
                let text = with_reason(format!("{from} has quit"), reason);
                for channel in self.channels_with(&from) {
                    self.buffer(&channel).members.remove(&from.to_lowercase());
                    self.push(&channel, time, None, text.clone());
                }
            }
            Command::NICK(new) => {
                if is_me {
                    self.nick = new.clone();
                }
                if let Some(known) = self.people.remove(&from.to_lowercase()) {
                    self.people.insert(new.to_lowercase(), known);
                }
                if let Some(reason) = self.away.remove(&from.to_lowercase()) {
                    self.away.insert(new.to_lowercase(), reason);
                }
                if let Some(address) = self.addresses.remove(&from.to_lowercase()) {
                    self.addresses.insert(new.to_lowercase(), address);
                }
                for channel in self.channels_with(&from) {
                    let members = &mut self.buffer(&channel).members;
                    if let Some((prefixes, _)) = members.remove(&from.to_lowercase()) {
                        members.insert(new.to_lowercase(), (prefixes, new.clone()));
                    }
                    self.push(&channel, time, None, format!("{from} is now known as {new}"));
                }
            }
            Command::TOPIC(channel, topic) => {
                let topic = strip_irc_codes(&topic.unwrap_or_default());
                let text = match topic.as_str() {
                    "" => format!("{from} cleared the topic"),
                    topic => format!("{from} changed the topic to: {topic}"),
                };
                self.buffer(&channel).topic = topic;
                self.push(&channel, time, None, text);
            }
            Command::ChannelMODE(channel, modes) => {
                for mode in &modes {
                    match mode {
                        Mode::Plus(ChannelMode::InviteOnly, _) => self.buffer(&channel).invite_only = Some(true),
                        Mode::Minus(ChannelMode::InviteOnly, _) => self.buffer(&channel).invite_only = Some(false),
                        _ => {}
                    }
                    self.apply_mode(&channel, mode);
                    let modes = &mut self.buffer(&channel).modes;
                    match mode {
                        // With a nick or a mask it is not a mode of the channel itself.
                        Mode::Plus(kind, value) if value.is_none() || matches!(kind, ChannelMode::Key | ChannelMode::Limit) => modes.extend(letter(mode)),
                        Mode::Minus(..) => modes.retain(|flag| Some(*flag) != letter(mode)),
                        _ => {}
                    }
                }
                let modes: Vec<String> = modes.iter().map(ToString::to_string).collect();
                self.push(&channel, time, None, format!("{from} set mode: {channel} {}", modes.join(" ")));
            }
            Command::Response(Response::RPL_WELCOME, args) => {
                if let Some(nick) = args.first() {
                    self.nick = nick.clone();
                }
                self.push(SERVER, time, None, args.last().cloned().unwrap_or_default());
            }
            Command::Response(Response::RPL_NAMREPLY, args) => {
                // `@` stands for a secret channel and `*` for a private one.
                if let [_, sign, channel, _] = args.as_slice() {
                    let flag = match sign.as_str() {
                        "@" => Some('s'),
                        "*" => Some('p'),
                        _ => None,
                    };
                    self.buffer(channel).modes.extend(flag);
                }
                self.names(&args);
            }
            Command::Response(Response::RPL_TOPIC, args) => {
                if let [_, channel, topic] = args.as_slice() {
                    self.buffer(channel).topic = strip_irc_codes(topic);
                }
            }
            Command::Response(Response::RPL_ENDOFNAMES, args) => {
                if let Some(buffer) = args.get(1).and_then(|name| self.buffers.get_mut(&name.to_lowercase())) {
                    if let Some(listing) = buffer.listing.take().filter(|listing| !listing.is_empty()) {
                        buffer.members = listing;
                    }
                }
                if let Some(channel) = args.get(1) {
                    self.ask_missed(channel);
                }
            }
            Command::Response(Response::RPL_TOPICWHOTIME, _) => {}
            Command::Response(Response::RPL_WHOREPLY, args) if args.len() > 7 => {
                let real_name = args[7].split_once(' ').map_or("", |(_, name)| name.trim());
                self.people.insert(args[5].to_lowercase(), (args[2].trim_start_matches('~').to_string(), strip_irc_codes(real_name)));
                self.addresses.insert(args[5].to_lowercase(), format!("{}@{}", args[2], args[3]));
                // `G` stands for gone. The reason is not in this answer, but may be known.
                let reason = args[6].contains('G').then(|| self.away.get(&args[5].to_lowercase()).cloned().unwrap_or_default());
                self.set_away(&args[5], reason);
                if ![&args[1], &args[5]].iter().any(|name| self.asked.contains(&name.to_lowercase())) {
                    self.push(SERVER, time, None, args[1..].join(" "));
                }
            }
            Command::Response(Response::RPL_ENDOFWHO, args) if args.get(1).is_some_and(|name| self.asked.remove(&name.to_lowercase())) => {}
            Command::Response(Response::RPL_CHANNELMODEIS, args) if args.len() > 2 => {
                if let Some(buffer) = self.buffers.get_mut(&args[1].to_lowercase()) {
                    buffer.invite_only = Some(args[2].contains('i'));
                    buffer.modes = args[2].chars().filter(|letter| letter.is_alphanumeric()).collect();
                }
                if !self.asked.remove(&modes_of(&args[1])) {
                    self.push(SERVER, time, None, args[1..].join(" "));
                }
            }
            Command::Response(reply, args) => {
                if self.whois.as_mut().is_some_and(|whois| whois.take(reply as u16, &args)) {
                    if reply == Response::RPL_AWAY {
                        self.set_away(&args[1], args.last().cloned());
                    }
                    return;
                }
                match reply {
                    Response::RPL_MONONLINE | Response::RPL_MONOFFLINE => {
                        return self.seen(args.last().map_or("", String::as_str), reply == Response::RPL_MONONLINE);
                    }
                    Response::RPL_ENDOFMOTD | Response::ERR_NOMOTD => self.begun(time),
                    Response::RPL_ISUPPORT => {
                        for arg in &args {
                            match arg.split_once('=').unwrap_or((arg, "")) {
                                ("MONITOR", limit) => self.support.monitor = Some(limit.parse().unwrap_or(ALL)),
                                ("CHATHISTORY", limit) => self.support.limit = limit.parse().ok(),
                                _ => {}
                            }
                        }
                    }
                    Response::RPL_MOTDSTART => self.motd.clear(),
                    Response::RPL_MOTD => {
                        let line = strip_irc_codes(args.last().map_or("", String::as_str));
                        self.motd.push(line.strip_prefix("- ").or(line.strip_prefix('-')).unwrap_or(&line).to_string());
                    }
                    Response::RPL_AWAY if args.len() > 2 => self.set_away(&args[1], args.last().cloned()),
                    Response::RPL_NOWAWAY => self.set_away(&self.nick.clone(), Some(String::new())),
                    Response::RPL_UNAWAY => self.set_away(&self.nick.clone(), None),
                    _ => {}
                }
                self.push(SERVER, time, None, args.get(1..).unwrap_or_default().join(" "));
            }
            Command::BATCH(name, kind, args) => self.batch(&name, kind.as_ref(), args.as_ref()),
            Command::CHGHOST(username, host) => {
                if is_me {
                    self.mask = username.len() + 1 + host.len();
                }
                self.addresses.insert(from.to_lowercase(), format!("{username}@{host}"));
                self.people.entry(from.to_lowercase()).or_default().0 = username.trim_start_matches('~').to_string();
            }
            Command::Raw(name, args) if name == "SETNAME" => {
                let name = strip_irc_codes(args.last().map_or("", |name| name.trim()));
                self.people.entry(from.to_lowercase()).or_default().1 = name;
            }
            Command::Raw(name, args) if name == "MARKREAD" && args.len() > 1 => self.read_elsewhere(&args[0], &args[1]),
            Command::Raw(name, args) if name == "CHATHISTORY" && args.len() > 1 && args[0] == "TARGETS" => self.missed_chat(&args[1], time),
            Command::INVITE(nick, channel) if nick.eq_ignore_ascii_case(&self.nick) => {
                if !self.ignores(&from) {
                    let what = t("invites you to", "zaprasza Cię na");
                    let how = t("To enter, write", "Żeby wejść, napisz");
                    self.note(&self.active.clone(), format!("{from} {what} {channel}. {how}: /join {channel}"));
                }
            }
            Command::INVITE(nick, channel) if self.buffers.contains_key(&channel.to_lowercase()) => {
                self.push(&channel, time, None, format!("{from} invited {nick} to join {channel}"));
            }
            Command::AWAY(reason) => self.set_away(&from, reason.filter(|reason| !reason.is_empty())),
            // Answers that the irc crate has no name for.
            Command::Raw(code, args) if code.parse::<u16>().is_ok() => {
                if let (Some(whois), Ok(code)) = (&mut self.whois, code.parse()) {
                    whois.take(code, &args);
                }
            }
            Command::Raw(name, args) if name == "REDACT" && args.len() > 1 => {
                // Sent back to the one who deletes, too. An operator may delete the messages of others.
                let place = if is_channel(&args[0]) || is_me { &args[0] } else { &from };
                self.redact(place, &args[1]);
            }
            Command::Raw(name, args) if name == "FAIL" && args.first().is_some_and(|name| name == "REDACT") => {
                let place = args.iter().skip(2).find(|place| self.buffers.contains_key(&place.to_lowercase()));
                let place = place.cloned().unwrap_or_else(|| self.active.clone());
                self.note(&place, format!("{}: {}", t("Message not deleted", "Nie usunięto wiadomości"), args.last().map_or("", String::as_str)));
            }
            // The standard replies of IRCv3.
            Command::Raw(name, args) if matches!(name.as_str(), "FAIL" | "WARN" | "NOTE") && args.len() > 1 => {
                let text = args.last().cloned().unwrap_or_default();
                let place = match args[0].as_str() {
                    "CHATHISTORY" => {
                        self.no_history(&args[1..]);
                        SERVER.to_string()
                    }
                    // Nothing that the user did.
                    "MARKREAD" | "MONITOR" => SERVER.to_string(),
                    _ if name == "NOTE" => SERVER.to_string(),
                    _ => self.active.clone(),
                };
                self.note(&place, if args[0] == "*" { text } else { format!("{}: {text}", args[0]) });
            }
            Command::Raw(name, args) if name == "TAGMSG" => {
                let typing = message.tags.iter().flatten().find(|tag| tag.0 == "+typing");
                let place = args.first().map(|target| if is_channel(target) { target } else { &from });
                if let (Some(typing), Some(place), false) = (typing, place, is_me || self.ignores(&from)) {
                    if let Some(buffer) = self.buffers.get_mut(&place.to_lowercase()) {
                        buffer.set_typing(&from, typing.1.as_deref() == Some("active"));
                    }
                }
            }
            Command::CAP(_, CapSubCommand::ACK, first, second) => {
                for names in [first, second].iter().flatten() {
                    self.can_redact |= names.split(' ').any(|name| name == "draft/message-redaction");
                    self.has_tags |= names.split(' ').any(|name| name == "message-tags");
                    self.support.history |= names.split(' ').any(|name| name == CHATHISTORY);
                    self.support.marks |= names.split(' ').any(|name| name == READ_MARKER);
                    self.has_echo |= names.split(' ').any(|name| name == "echo-message");
                }
            }
            Command::ERROR(text) => self.push(SERVER, time, None, text),
            _ => {}
        }
    }

    /// What a message answers, from its tag and its quote.
    fn find_reply(&self, target: &str, id: Option<String>, quoted: Option<Reply>) -> Option<Reply> {
        let Some(id) = id else { return quoted };
        let mut lines = self.buffers.get(&target.to_lowercase()).into_iter().flat_map(|buffer| buffer.lines.iter().rev());
        let line = lines.find(|line| line.id.as_ref() == Some(&id));
        Some(match line {
            Some(Line { nick: Some(nick), text, .. }) => Reply::new(Some(id), nick, text),
            _ => Reply { id: Some(id), ..quoted.unwrap_or_default() },
        })
    }

    fn channels_with(&self, nick: &str) -> Vec<String> {
        let nick = nick.to_lowercase();
        self.buffers
            .iter()
            .filter(|(_, buffer)| buffer.members.contains_key(&nick))
            .map(|(key, _)| key.clone())
            .collect()
    }

    fn names(&mut self, args: &[String]) {
        let Some(at) = args.iter().position(|arg| is_channel(arg)) else { return };
        let buffer = self.buffer(&args[at]);
        let members = buffer.listing.as_mut().unwrap_or(&mut buffer.members);
        for token in args[at + 1..].iter().flat_map(|arg| arg.split_whitespace()) {
            let nick = token.trim_start_matches(PREFIXES);
            let prefixes = token[..token.len() - nick.len()].to_string();
            let nick = nick.split('!').next().unwrap_or(nick);
            members.insert(nick.to_lowercase(), (prefixes, nick.to_string()));
        }
    }

    fn apply_mode(&mut self, channel: &str, mode: &Mode<ChannelMode>) {
        let (add, kind, nick) = match mode {
            Mode::Plus(kind, Some(nick)) => (true, kind, nick),
            Mode::Minus(kind, Some(nick)) => (false, kind, nick),
            _ => return,
        };
        let prefix = match kind {
            ChannelMode::Founder => '~',
            ChannelMode::Admin => '&',
            ChannelMode::Oper => '@',
            ChannelMode::Halfop => '%',
            ChannelMode::Voice => '+',
            _ => return,
        };
        if let Some((prefixes, _)) = self.buffer(channel).members.get_mut(&nick.to_lowercase()) {
            // Rebuilt in rank order, so the first character is always the highest status.
            *prefixes = PREFIXES
                .into_iter()
                .filter(|p| if *p == prefix { add } else { prefixes.contains(*p) })
                .collect();
        }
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

/// A text as it can be compared: some channels remove colours.
fn plain(text: &str) -> String {
    strip_irc_codes(text).trim().to_string()
}

/// Finds what is answered by messages that only have its id.
fn fill_replies(entries: &mut [Entry]) {
    let is_open = |reply: &Reply| reply.id.is_some() && reply.preview.is_empty();
    let wanted: HashSet<String> = entries.iter().filter_map(|entry| entry.reply.as_ref().filter(|reply| is_open(reply))?.id.clone()).collect();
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

pub fn is_channel(target: &str) -> bool {
    target.starts_with(['#', '&'])
}

/// Splits text that would not fit into one 512-byte IRC line, preferring spaces.
pub fn split_message(text: &str, max: usize) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while rest.len() > max {
        let limit = (0..=max).rev().find(|i| rest.is_char_boundary(*i)).unwrap_or(0);
        let at = rest[..limit].rfind(' ').filter(|i| *i > 0).unwrap_or(limit);
        parts.push(&rest[..at]);
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts
}

/// Takes `[12:34:56] ` from the start of a message, which old bouncers add in their own time.
fn take_time(text: &mut String) -> Option<DateTime<Local>> {
    let (time, rest) = text.strip_prefix('[')?.split_once(']')?;
    let format = match time.len() {
        5 => "%H:%M",
        8 => "%H:%M:%S",
        _ => return None,
    };
    let time = Local::now().date_naive().and_time(NaiveTime::parse_from_str(time, format).ok()?).and_local_timezone(Local).earliest()?;
    *text = rest.trim_start().to_string();
    // What seems to come from later today is from yesterday.
    Some(if time > Local::now() { time - TimeDelta::days(1) } else { time })
}

fn format_time(time: DateTime<Local>) -> String {
    time.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn with_reason(text: String, reason: Option<String>) -> String {
    match reason.filter(|r| !r.is_empty()) {
        Some(reason) => format!("{text} ({reason})"),
        None => text,
    }
}

fn mentions(text: &str, nick: &str, words: &[String]) -> bool {
    split_mentions(text, nick, words).iter().any(|(mention, _)| *mention)
}

/// Cuts text into parts, marking the ones that are `nick` (with the comma or colon that follows it) or one of the `words`.
pub fn split_mentions<'a>(text: &'a str, nick: &str, words: &[String]) -> Vec<(bool, &'a str)> {
    let in_nick = |c: char| c.is_alphanumeric() || "-[]\\`_^{}|".contains(c);
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let find = |at: usize, name: &str, belongs: &dyn Fn(char) -> bool| {
        let end = at + length_of(&text[at..], name)?;
        let is_whole = !text[..at].ends_with(belongs) && !text[end..].starts_with(belongs);
        (is_whole && end > at).then_some(end)
    };
    let mut parts = Vec::new();
    let (mut plain, mut at) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let own = find(at, nick, &in_nick).map(|end| end + usize::from(text[end..].starts_with([',', ':'])));
        match own.into_iter().chain(words.iter().filter_map(|word| find(at, word, &in_word))).max() {
            Some(end) => {
                if plain < at {
                    parts.push((false, &text[plain..at]));
                }
                parts.push((true, &text[at..end]));
                (plain, at) = (end, end);
            }
            None => at += c.len_utf8(),
        }
    }
    if plain < text.len() {
        parts.push((false, &text[plain..]));
    }
    parts
}

/// The length of `name` at the start of `text`, in any case of letters.
fn length_of(text: &str, name: &str) -> Option<usize> {
    let mut chars = text.chars();
    let fits = name.chars().all(|c| chars.next().is_some_and(|other| c == other || c.to_lowercase().eq(other.to_lowercase())));
    fits.then(|| text.len() - chars.as_str().len())
}

/// Removes mIRC formatting (bold, colours, ...).
pub fn strip_irc_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{3}' => {
                let digits = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    (0..2).filter(|_| chars.next_if(char::is_ascii_digit).is_some()).count()
                };
                if digits(&mut chars) > 0 {
                    let mut ahead = chars.clone();
                    if ahead.next() == Some(',') && ahead.next().is_some_and(|c| c.is_ascii_digit()) {
                        chars.next();
                        digits(&mut chars);
                    }
                }
            }
            '\u{2}' | '\u{f}' | '\u{11}' | '\u{16}' | '\u{1d}' | '\u{1e}' | '\u{1f}' => {}
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// History in a fresh temporary folder, removed at the end of the test.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!("luna-model-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            Self(std::env::temp_dir().join(name))
        }

        fn history(&self) -> History {
            History::new(self.0.join("old"), self.0.clone())
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn model(dir: &Dir, lines: &[&str]) -> Model {
        let mut model = Model::new("me", "test", dir.history());
        for line in lines {
            model.receive(format!("{line}\r\n").parse().unwrap());
        }
        model
    }

    const JOINED: [&str; 2] = [":me!u@h JOIN #Chan", ":srv.test 353 me = #chan :me @+alice!a@h bob"];

    #[test]
    fn joining_opens_the_channel_with_its_members() {
        let dir = Dir::new();
        let model = model(&dir, &JOINED);
        assert_eq!(model.active, "#chan");
        assert_eq!(model.buffers["#chan"].name, "#Chan");
        assert_eq!(model.buffers["#chan"].members["alice"], ("@+".into(), "alice".into()));
        assert_eq!(model.buffers["#chan"].members.len(), 3);
    }

    #[test]
    fn messages_land_in_the_right_buffer_and_count_as_unread() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        model.open(SERVER);
        for line in [
            ":alice!a@h PRIVMSG #chan :hi ME: \u{2}bold\u{3}4,1red",
            ":alice!a@h PRIVMSG me :psst",
            ":srv.test NOTICE * :looking up",
        ] {
            model.receive(format!("{line}\r\n").parse().unwrap());
        }
        let chan = &model.buffers["#chan"];
        assert_eq!((chan.unread, chan.mentioned), (1, true));
        assert_eq!(chan.lines.back().unwrap().text, "hi ME: boldred");
        assert_eq!(model.buffers["alice"].lines[0].text, "psst");
        assert_eq!(model.buffers[SERVER].lines[0].text, "looking up");
    }

    #[test]
    fn the_open_channel_of_a_hidden_server_collects_unread_messages() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        model.visible = false;
        model.receive(":alice!a@h PRIVMSG #chan :hi\r\n".parse().unwrap());
        assert_eq!(model.buffers["#chan"].unread, 1);
    }

    #[test]
    fn members_follow_nick_mode_quit_and_part() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        for line in [":alice!a@h NICK al", ":srv.test MODE #chan -o+v al bob", ":bob!b@h QUIT :bye"] {
            model.receive(format!("{line}\r\n").parse().unwrap());
        }
        let members = &model.buffers["#chan"].members;
        assert_eq!(members["al"].0, "+");
        assert!(!members.contains_key("alice") && !members.contains_key("bob"));
        assert_eq!(model.buffers["#chan"].lines.back().unwrap().text, "bob has quit (bye)");
        model.receive(":me!u@h PART #chan\r\n".parse().unwrap());
        assert!(!model.buffers.contains_key("#chan"));
        assert_eq!(model.active, SERVER);
    }

    #[test]
    fn rejoining_keeps_the_open_channel_and_refreshes_members() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        model.open("bob");
        model.receive(":me!u@h JOIN #chan\r\n".parse().unwrap());
        assert_eq!(model.active, "bob");
        assert_eq!(model.buffers["#chan"].members.len(), 1);
    }

    #[test]
    fn the_divider_marks_lines_that_came_while_away() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        model.open(SERVER);
        for line in [":bob!b@h JOIN #chan", ":bob!b@h PRIVMSG #chan :one", ":bob!b@h PART #chan"] {
            model.receive(format!("{line}\r\n").parse().unwrap());
        }
        model.open("#chan");
        assert_eq!((model.buffers["#chan"].unread, model.buffers["#chan"].fresh), (0, 2));
        model.open(SERVER);
        assert_eq!(model.buffers["#chan"].fresh, 0);
    }

    #[test]
    fn only_messages_of_others_that_are_not_being_read_notify() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        let alert = |model: &mut Model, line: &str| {
            model.receive(line.parse().unwrap());
            model.alert.take().map(|alert| (alert.chat, alert.sender, alert.mention))
        };
        assert_eq!(alert(&mut model, ":bob!u@h PRIVMSG #chan :hi me\r\n"), None, "on screen");
        assert_eq!(alert(&mut model, ":bob!u@h PRIVMSG me :psst\r\n"), Some(("bob".into(), "bob".into(), false)));
        model.visible = false;
        assert_eq!(alert(&mut model, ":bob!u@h PRIVMSG #chan :hi me\r\n"), Some(("#Chan".into(), "bob".into(), true)));
        assert_eq!(alert(&mut model, ":me!u@h PRIVMSG #chan :from my phone\r\n"), None);
        assert_eq!(alert(&mut model, ":eve!u@h JOIN #chan\r\n"), None);
        assert_eq!(alert(&mut model, ":srv NOTICE me :hello\r\n"), None);
    }

    #[test]
    fn people_have_other_names_once_the_server_tells() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        model.asks_about("#Chan");
        let lines = model.buffers[SERVER].lines.len();
        receive(&mut model, ":srv.test 352 me #chan ~ally host srv alice H@ :0 Alice Kowalska");
        receive(&mut model, ":srv.test 315 me #chan :End of /WHO list");
        assert_eq!(model.buffers[SERVER].lines.len(), lines, "asked by the app");
        let names = |model: &Model, nick| [Names::Nick, Names::RealName, Names::Username].map(|names| model.display_name(nick, names).to_string());
        assert_eq!(names(&model, "Alice"), ["Alice", "Alice Kowalska", "ally"]);
        assert_eq!(names(&model, "bob"), ["bob"; 3]);
        receive(&mut model, ":alice!~ally@h NICK :al");
        assert_eq!(names(&model, "al")[1], "Alice Kowalska");
        receive(&mut model, ":al!~ally@h QUIT :bye");
        receive(&mut model, ":al!eve@h JOIN #chan * :Eve");
        assert_eq!(names(&model, "al"), ["al", "Eve", "eve"], "someone else with that nick");
        receive(&mut model, ":srv.test 352 me #other u h srv x H :0 X");
        assert_eq!(model.buffers[SERVER].lines.len(), lines + 1, "asked by the user");
    }

    #[test]
    fn the_message_of_the_day_is_kept_and_old_bouncers_tell_the_time() {
        let dir = Dir::new();
        let mut model = model(&dir, &[":s 375 me :- s -", ":s 372 me :- \u{2}Hello", ":s 372 me :-   art", ":s 376 me :End"]);
        assert_eq!(model.motd, ["Hello", "  art"]);

        let last = |model: &mut Model, text: &str| {
            model.receive(format!(":al!u@h PRIVMSG #c :{text}\r\n").parse().unwrap());
            let line = model.buffers["#c"].lines.back().unwrap();
            (line.time[11..].to_string(), line.text.clone())
        };
        assert_eq!(last(&mut model, "[00:00:01] hi").1, "[00:00:01] hi");
        model.znc_times = true;
        assert_eq!(last(&mut model, "[00:00:01] hi"), ("00:00:01".into(), "hi".into()));
        assert_eq!(last(&mut model, "[25:00] no").1, "[25:00] no");
        assert_eq!(last(&mut model, "[ok] no").1, "[ok] no");
    }

    #[test]
    fn mentions_are_whole_words() {
        assert_eq!(split_mentions("hej Me, to me.", "me", &[]), [(false, "hej "), (true, "Me,"), (false, " to "), (true, "me"), (false, ".")]);
        assert_eq!(split_mentions("some mean żmeż", "me", &[]), [(false, "some mean żmeż")]);
        assert!(split_mentions("", "me", &["".into()]).is_empty());
    }

    #[test]
    fn chosen_words_are_marked_too() {
        let split = |text| split_mentions(text, "me", &["Wdrożenie".into(), "build failed".into()]).into_iter().filter(|part| part.0).map(|part| part.1).collect::<Vec<_>>();
        assert_eq!(split("WDROŻENIE: a build Failed, me: ok"), ["WDROŻENIE", "build Failed", "me:"]);
        assert!(split("wdrożenie_2 rebuild failed build failedx").is_empty());
    }

    #[test]
    fn lists_change_what_is_already_shown_and_ignored_people_stay_quiet() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        model.open(SERVER);
        let say = |model: &mut Model, text: &str| {
            model.receive(format!(":alice!a@bad.net PRIVMSG #chan :{text}\r\n").parse().unwrap());
            (model.alert.take().is_some(), model.buffers["#chan"].unread)
        };
        assert_eq!(say(&mut model, "deploy"), (true, 1));
        model.set_lists(&["deploy".into()], &["@bad.net".into()]);
        let line = model.buffers["#chan"].lines.back().unwrap();
        assert!(line.mention && line.ignored);
        assert_eq!(say(&mut model, "hi me"), (false, 1));
        let lines = model.buffers[SERVER].lines.len();
        model.receive(":alice!a@bad.net NOTICE me :psst\r\n".parse().unwrap());
        assert_eq!(model.buffers[SERVER].lines.len(), lines);
        assert_eq!(model.nicks_like("a"), Vec::<String>::new(), "only in a conversation");
        model.open("#chan");
        assert!(model.nicks_like("a").is_empty() && model.nicks_like("B") == ["bob"]);
        model.set_lists(&[], &[]);
        assert_eq!(model.nicks_like("a"), ["alice"]);
        assert!(!model.buffers["#chan"].lines.back().unwrap().ignored);
    }

    #[test]
    fn private_conversations_follow_the_chosen_order() {
        let dir = Dir::new();
        let mut model = model(&dir, &[]);
        for name in ["cyd", "ala", "bob"] {
            model.open(name);
        }
        model.open(SERVER);
        for (time, nick) in [("10", "bob"), ("11", "cyd")] {
            model.receive(format!("@time=2026-01-02T{time}:00:00.000Z :{nick}!u@h PRIVMSG me :hi\r\n").parse().unwrap());
        }
        model.open("cyd");
        let order = |alphabetical, recent, unread| model.private(alphabetical, recent, unread).iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>();
        assert_eq!(order(false, false, false), ["cyd", "ala", "bob"]);
        assert_eq!(order(true, false, false), ["ala", "bob", "cyd"]);
        assert_eq!(order(true, true, false), ["cyd", "bob", "ala"]);
        assert_eq!(order(true, true, true), ["bob", "cyd", "ala"]);
    }

    #[test]
    fn deleted_messages_leave_a_note_and_no_trace_in_the_history() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        let hear = |model: &mut Model, line: &str| model.receive(format!("{line}\r\n").parse().unwrap());
        hear(&mut model, ":srv CAP * ACK :message-tags echo-message");
        model.open("#chan");
        model.sent("#chan", "zażółć sekret");
        hear(&mut model, "@msgid=a1 :me!u@h PRIVMSG #chan :zażółć sekret");
        hear(&mut model, "@msgid=b2 :alice!a@h PRIVMSG #chan :zostaje");
        hear(&mut model, "@msgid=c3 :alice!a@h PRIVMSG me :prywatnie");
        let number = |model: &Model, id: &str| model.buffers["#chan"].first + model.buffers["#chan"].lines.iter().position(|line| line.id.as_deref() == Some(id)).unwrap() as i64;
        assert_eq!(model.deletable(number(&model, "a1")), None, "the server cannot do it");
        hear(&mut model, ":srv CAP * ACK :draft/message-redaction");
        assert_eq!((model.deletable(number(&model, "a1")), model.deletable(number(&model, "b2"))), (Some("a1"), None));
        hear(&mut model, ":srv FAIL REDACT REDACT_FORBIDDEN #chan a1 :Too old");
        assert!(model.buffers["#chan"].lines.back().unwrap().text.ends_with(": Too old"));

        let before = model.history.load("#chan", 100).unwrap().len();
        hear(&mut model, ":me!u@h REDACT #chan a1");
        hear(&mut model, ":alice!a@h REDACT me c3 :pomyłka");
        hear(&mut model, ":alice!a@h REDACT #chan unknown");
        let line = model.buffers["#chan"].line(number(&model, "a1")).unwrap();
        assert!(line.deleted && !line.text.contains("sekret"));
        assert_eq!(model.deletable(number(&model, "a1")), None);
        assert!(model.buffers["alice"].lines.back().unwrap().deleted);
        let kept = model.history.load("#chan", 100).unwrap();
        assert_eq!(kept.len(), before - 1);
        assert!(kept.iter().any(|entry| entry.text == "zostaje") && !kept.iter().any(|entry| entry.text.contains("sekret")));
        assert!(model.history.load("alice", 100).unwrap().is_empty());
        // The file goes on as before, and a bouncer does not bring the message back.
        hear(&mut model, "@msgid=d4 :alice!a@h PRIVMSG #chan :dalej");
        hear(&mut model, "@msgid=a1;time=2026-01-02T10:00:00.000Z :me!u@h PRIVMSG #chan :zażółć sekret");
        let kept = model.history.load("#chan", 100).unwrap();
        assert_eq!((kept.len(), kept.last().unwrap().text.as_str()), (before, "dalej"));
        assert!(model.history_error.is_none());
    }

    #[test]
    fn signs_of_writing_come_and_go() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        let typing = |model: &mut Model, line: &str| {
            model.receive(format!("{line}\r\n").parse().unwrap());
            model.buffers["#chan"].typing().map(String::from).collect::<Vec<_>>()
        };
        assert!(!model.has_tags);
        typing(&mut model, ":srv CAP * ACK :message-tags");
        assert!(model.has_tags);
        assert_eq!(typing(&mut model, "@+typing=active :alice!a@h TAGMSG #chan"), ["alice"]);
        assert_eq!(typing(&mut model, "@+typing=active :bob!a@h TAGMSG #Chan"), ["alice", "bob"]);
        assert_eq!(typing(&mut model, "@+typing=done :alice!a@h TAGMSG #chan"), ["bob"]);
        assert_eq!(typing(&mut model, ":bob!a@h PRIVMSG #chan :hi"), Vec::<String>::new());
        assert_eq!(typing(&mut model, "@+typing=active :me!a@h TAGMSG #chan"), Vec::<String>::new());
        typing(&mut model, "@+typing=active :eve!a@h TAGMSG me");
        assert!(!model.buffers.contains_key("eve"));
    }

    #[test]
    fn replies_find_their_message_also_after_a_restart() {
        let dir = Dir::new();
        let lines = [
            ":me!u@h JOIN #chan",
            ":srv CAP * ACK :message-tags echo-message",
            "@msgid=a1 :ala!u@h PRIVMSG #chan :**raz**  dwa",
            "@msgid=b1;+draft/reply=a1 :bob!u@h PRIVMSG #chan :ala: trzy",
            ":bob!u@h PRIVMSG #chan :ala: <\u{1d}\u{3}14**raz** d\u{f}> << cztery",
            "@msgid=b2;+reply=gone :bob!u@h PRIVMSG #chan :ala: pięć",
        ];
        let mut model = model(&dir, &lines);
        model.open("#chan");
        // Ours goes out with a quote and comes back with an id, here from a channel without colours.
        let answer = model.answer(1).unwrap();
        assert_eq!(answer, Reply { id: Some("a1".into()), nick: "ala".into(), preview: "**raz** dwa".into() });
        model.replied("#chan", "ala: <\u{1d}\u{3}14raz\u{f}> << sześć", "sześć", Some(answer));
        model.receive("@msgid=m1 :me!u@h PRIVMSG #chan :ala: <raz> << sześć\r\n".parse().unwrap());
        // From another client of the same bouncer.
        model.receive("@msgid=m2 :me!u@h PRIVMSG #chan :siedem\r\n".parse().unwrap());
        model.alert = None;
        model.visible = false;
        model.receive("@+draft/reply=m1 :bob!u@h PRIVMSG #chan :osiem\r\n".parse().unwrap());
        assert!(model.alert.take().is_some_and(|alert| alert.mention), "an answer to us is a mention");

        let check = |model: &Model| {
            let buffer = &model.buffers["#chan"];
            let found = |text: &str| {
                let index = buffer.lines.iter().position(|line| line.text == text).expect(text);
                let answered = model.answered(buffer.first + index as i64);
                answered.map(|number| buffer.lines[(number - buffer.first) as usize].text.as_str())
            };
            assert_eq!(found("trzy"), Some("**raz**  dwa"));
            assert_eq!(found("cztery"), Some("**raz**  dwa"));
            assert_eq!(found("ala: pięć"), None);
            assert_eq!(found("sześć"), Some("**raz**  dwa"));
            assert_eq!(found("osiem"), Some("sześć"));
            let texts = buffer.lines.iter().filter(|line| line.nick.is_some()).count();
            assert_eq!(texts, 7, "nothing is shown twice: {:?}", buffer.lines);
        };
        check(&model);
        let mut again = self::model(&dir, &[]);
        again.open("#chan");
        check(&again);
    }

    fn receive(model: &mut Model, line: &str) {
        model.receive(format!("{line}\r\n").parse().unwrap());
    }

    #[test]
    fn a_refreshed_list_replaces_the_old_one_once_it_is_complete() {
        let dir = Dir::new();
        let mut model = model(&dir, &[":me!u@h JOIN #chan", ":srv 353 me = #chan :me @ala bob", ":srv 366 me #chan :End"]);
        assert!(model.asks_names() && !model.asks_names(), "not twice in a row");
        receive(&mut model, ":srv 353 me = #chan :me ala");
        assert_eq!(model.buffers["#chan"].members.len(), 3, "the old list stays until the end");
        receive(&mut model, ":srv 353 me = #chan :+ola");
        receive(&mut model, ":srv 366 me #chan :End");
        let members: Vec<_> = model.buffers["#chan"].members.values().map(|(prefix, nick)| format!("{prefix}{nick}")).collect();
        assert_eq!((members.join(" "), model.buffers["#chan"].listing.is_none()), ("ala me +ola".into(), true));
        model.open(SERVER);
        assert!(!model.asks_names(), "only channels have a list");
    }

    #[test]
    fn the_card_of_a_person_knows_where_they_are_and_whether_they_are_away() {
        let dir = Dir::new();
        let mut model = model(&dir, &[":me!u@h JOIN #chan", ":srv 353 me = #chan :me @ala"]);
        assert_eq!((model.address("ala"), model.away("ala")), (None, None));
        assert!(model.needs_check("Ala") && !model.needs_check("ala"), "asked once");
        model.asks_about("Ala");
        let lines = model.buffers[SERVER].lines.len();
        for line in [":srv 352 me #chan ~al host.pl srv Ala G@ :0 Ala K", ":srv 315 me Ala :End of WHO"] {
            receive(&mut model, line);
        }
        assert_eq!(model.buffers[SERVER].lines.len(), lines, "the user did not ask");
        assert_eq!((model.address("ala"), model.away("ala")), (Some("~al@host.pl"), Some("")));
        receive(&mut model, ":ala!~al@host.pl AWAY :obiad");
        receive(&mut model, ":ala!~al@host.pl NICK :ola");
        assert_eq!((model.away("ala"), model.away("Ola")), (None, Some("obiad")));
        receive(&mut model, ":ola!~al@host.pl AWAY");
        assert_eq!(model.away("ola"), None);
        receive(&mut model, ":srv 306 me :You are away");
        assert_eq!(model.away("me"), Some(""));
    }

    #[test]
    fn a_whois_is_collected_and_only_the_one_that_was_asked_for() {
        let dir = Dir::new();
        let mut model = model(&dir, &[]);
        assert!(model.asks_whois("ala"));
        let lines = model.buffer(SERVER).lines.len();
        for line in ["311 me Ala al host.pl * :Ala K", "312 me Ala srv :Opis", "330 me Ala alicja :is logged in as", "671 me Ala :TLS", "301 me Ala :obiad", "317 me Ala 65 1700000000 :idle"] {
            receive(&mut model, &format!(":srv {line}"));
        }
        assert!(!model.whois.as_ref().unwrap().done);
        receive(&mut model, ":srv 318 me Ala :End");
        let whois = model.whois.as_ref().unwrap();
        let facts: Vec<_> = whois.facts.iter().map(|(_, value)| value.as_str()).collect();
        assert_eq!(facts, ["al@host.pl", "Ala K", "srv (Opis)", "alicja", "TLS", "obiad", "65", "1700000000"]);
        assert!(whois.done && !model.asks_whois("ALA"), "the last answer is still good");
        assert_eq!((model.buffer(SERVER).lines.len(), model.away("ala")), (lines, Some("obiad")));
        receive(&mut model, ":srv 311 me bob b h * :Bob");
        assert_eq!(model.buffer(SERVER).lines.len(), lines + 1, "typed by the user");
        assert!(model.asks_whois("nikt"));
        receive(&mut model, ":srv 401 me nikt :No such nick");
        receive(&mut model, ":srv 318 me nikt :End");
        assert!(model.whois.as_ref().is_some_and(|whois| whois.done && whois.facts.is_empty()));
        assert_eq!(model.buffer(SERVER).lines.len(), lines + 1);
    }

    #[test]
    fn people_are_invited_only_where_we_can_and_have_to() {
        let dir = Dir::new();
        let mut lines = Vec::new();
        for (channel, prefix) in [("#a", "@"), ("#b", ""), ("#c", "%"), ("#d", "@")] {
            lines.push(format!(":me!u@h JOIN {channel}"));
            lines.push(format!(":srv 353 me = {channel} :{prefix}me ala"));
        }
        let mut model = model(&dir, &lines.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(model.ask_modes(), ["#a", "#c", "#d"]);
        assert!(model.ask_modes().is_empty(), "asked once");
        let count = model.buffer(SERVER).lines.len();
        receive(&mut model, ":srv 324 me #a +nit");
        receive(&mut model, ":srv 324 me #c +nt");
        assert_eq!(model.buffer(SERVER).lines.len(), count);
        receive(&mut model, ":ala!a@h MODE #d +i");
        assert_eq!(model.invite_channels().collect::<Vec<_>>(), ["#a", "#d"]);
        receive(&mut model, ":ala!a@h MODE #d -i");
        assert_eq!(model.invite_channels().collect::<Vec<_>>(), ["#a"]);
    }

    #[test]
    fn what_we_write_to_ourselves_is_shown_once() {
        for caps in ["server-time", "echo-message"] {
            let dir = Dir::new();
            let mut model = model(&dir, &[&format!(":srv CAP * ACK :{caps}")]);
            model.open("me");
            model.sent("me", "notatka");
            receive(&mut model, "@msgid=a :me!u@h PRIVMSG me :notatka");
            if caps == "echo-message" {
                receive(&mut model, "@msgid=a :me!u@h PRIVMSG me :notatka");
            }
            assert_eq!(model.buffers["me"].lines.len(), 1);
            assert!(model.pending.is_empty());
        }
    }

    #[test]
    fn passwords_for_services_do_not_come_back_into_the_history() {
        let dir = Dir::new();
        let mut model = model(&dir, &[":srv CAP * ACK :echo-message"]);
        model.sent_quietly(&Command::PRIVMSG("NickServ".into(), "IDENTIFY tajne".into()));
        model.sent_quietly(&Command::Raw("NOTICE".into(), vec!["x".into(), "tajne".into()]));
        for line in [":me!u@h PRIVMSG NickServ :IDENTIFY tajne", ":me!u@h NOTICE x :tajne"] {
            model.receive(format!("{line}\r\n").parse().unwrap());
        }
        assert_eq!(model.buffers.len(), 1);
        assert!(model.pending.is_empty());
    }

    #[test]
    fn long_messages_split_without_breaking_characters() {
        assert_eq!(split_message("aaa bbb ccc", 7), ["aaa", "bbb ccc"]);
        assert_eq!(split_message("żółć", 3), ["ż", "ó", "ł", "ć"]);
        assert_eq!(split_message("short", 400), ["short"]);
    }

    #[test]
    fn a_bookmark_finds_its_message_however_old_it_is() {
        let dir = Dir::new();
        let old = |n: i32| Entry { time: format!("2025-{:02}-{:02} {:02}:{:02}:00", n / 40320 + 1, n / 1440 % 28 + 1, n / 60 % 24, n % 60), sender: "bob".into(), text: format!("old {n}"), ..Entry::default() };
        let history = dir.history();
        for n in 0..3000 {
            history.append("#chan", &old(n), false).unwrap();
        }
        let mark = |n| Bookmark::new("s", "#chan", &Line::new(old(n))).unwrap();
        let mut model = model(&dir, &JOINED);
        let text = |model: &Model, number: i64| model.buffers["#chan"].line(number).unwrap().text.clone();
        let gaps = |model: &Model| model.buffers["#chan"].lines.iter().filter(|line| line.is_gap()).count();
        // Already loaded, then far away, near the beginning and close enough to load everything between.
        for (n, gap) in [(2990, 0), (1000, 1), (10, 1), (1000, 1), (2200, 0), (0, 1)] {
            let number = model.reveal(&mark(n)).unwrap();
            assert_eq!((text(&model, number), gaps(&model)), (format!("old {n}"), gap), "{n}");
            let lines = &model.buffers["#chan"].lines;
            assert!(lines.iter().any(|line| line.text == "old 2999") && lines.len() < 1100, "{n}: {}", lines.len());
            assert!(lines.iter().filter(|line| !line.is_gap()).is_sorted_by_key(|line| &line.time));
        }
        let lost = Bookmark { text: "gone".into(), ..mark(5) };
        assert_eq!(model.reveal(&lost), None);

        // Older messages load above the found one, which keeps its number.
        let number = model.reveal(&mark(1000)).unwrap();
        model.show_older();
        assert_eq!((text(&model, number), gaps(&model)), ("old 1000".into(), 1));
        assert_eq!(model.buffers["#chan"].lines[0].text, "old 650");

        // New messages push out the part above the gap, and the gap itself does no harm then.
        for n in 0..500 {
            model.receive(format!(":bob!b@h PRIVMSG #chan :new {n}\r\n").parse().unwrap());
            if model.buffers["#chan"].lines[0].is_gap() {
                break;
            }
        }
        assert!(model.buffers["#chan"].lines[0].is_gap());
        model.show_older();
        assert_eq!(gaps(&model), 0);
    }

    #[test]
    fn history_survives_a_restart_and_older_lines_load_on_demand() {
        let dir = Dir::new();
        let mut first = model(&dir, &JOINED);
        for i in 0..PAGE + 50 {
            first.sent("#chan", &i.to_string());
        }
        assert_eq!(first.buffers["#chan"].lines.len(), PAGE);
        first.sent("#chan", "\u{1}ACTION waves\u{1}");
        first.note("#chan", "not saved".into());

        let mut second = Model::new("me", "test", dir.history());
        second.open("#Chan");
        let chan = &second.buffers["#chan"];
        assert_eq!(chan.lines.len(), PAGE);
        let last = chan.lines.back().unwrap();
        assert_eq!((last.text.as_str(), last.action, chan.unread), ("waves", true, 0));
        second.show_older();
        assert_eq!(second.buffers["#chan"].lines[1].text, "0");
        second.open(SERVER);
        assert_eq!(second.buffers["#chan"].lines.len(), PAGE);
    }

    /// Connects a model to a server that keeps the history, as if it had been away since `lines`.
    fn returned(dir: &Dir) -> Model {
        let mut model = model(dir, &JOINED);
        receive(&mut model, "@time=2026-01-02T10:00:00.000Z;msgid=a1 :alice!a@h PRIVMSG #chan :before");
        model.connecting();
        for line in [
            ":s CAP * ACK :draft/chathistory draft/read-marker message-tags",
            ":s 005 me MONITOR=100 CHATHISTORY=2 :are supported",
            "@time=2026-01-02T11:00:00.000Z :s 422 me :no motd",
            "@time=2026-01-02T11:00:01.000Z :me!m@h JOIN #chan",
        ] {
            receive(&mut model, line);
        }
        model
    }

    fn asked(model: &mut Model) -> Vec<String> {
        model.requests.drain(..).map(|command| String::from(&command)).collect()
    }

    fn texts(model: &Model, chat: &str) -> Vec<String> {
        model.buffers[chat].lines.iter().filter(|line| line.nick.is_some()).map(|line| line.text.clone()).collect()
    }

    #[test]
    fn missed_messages_come_in_order_and_in_pages() {
        let dir = Dir::new();
        let mut model = returned(&dir);
        model.visible = false;
        assert_eq!(asked(&mut model), ["CHATHISTORY TARGETS timestamp=2026-01-02T10:00:00.000Z timestamp=2026-01-02T11:00:00.000Z 2"]);
        receive(&mut model, ":s 366 me #chan :end");
        assert_eq!(asked(&mut model), ["CHATHISTORY BETWEEN #chan timestamp=2026-01-02T10:00:00.000Z timestamp=2026-01-02T11:00:01.000Z 2"]);
        receive(&mut model, "@time=2026-01-02T11:00:02.000Z :alice!a@h PRIVMSG #chan :live");
        assert_eq!(texts(&model, "#chan"), ["before"], "it waits for the older ones");
        for line in [
            ":s BATCH +1 chathistory #chan",
            "@batch=1;time=2026-01-02T10:00:00.000Z;msgid=a1 :alice!a@h PRIVMSG #chan :before",
            "@batch=1;time=2026-01-02T10:10:00.500Z;msgid=a2 :alice!a@h PRIVMSG #chan :one",
            ":s BATCH -1",
        ] {
            receive(&mut model, line);
        }
        assert_eq!(asked(&mut model), ["CHATHISTORY BETWEEN #chan timestamp=2026-01-02T10:10:00.499Z timestamp=2026-01-02T11:00:01.000Z 2"]);
        for line in [":s BATCH +2 chathistory #chan", "@batch=2;time=2026-01-02T10:20:00.000Z :me!m@h PRIVMSG #chan :two", ":s BATCH -2"] {
            receive(&mut model, line);
        }
        assert_eq!(texts(&model, "#chan"), ["before", "one", "two", "live"]);
        assert!(asked(&mut model).is_empty());
        assert_eq!(model.buffers["#chan"].unread, 2, "ours does not count");
    }

    #[test]
    fn nothing_waits_for_a_history_that_does_not_come() {
        let dir = Dir::new();
        for end in [":s FAIL CHATHISTORY INVALID_TARGET BETWEEN #chan :no", ""] {
            let mut model = returned(&dir);
            receive(&mut model, ":s 366 me #chan :end");
            receive(&mut model, "@time=2026-01-02T11:00:02.000Z :alice!a@h PRIVMSG #chan :live");
            if end.is_empty() { model.release() } else { receive(&mut model, end) }
            assert_eq!(texts(&model, "#chan").last().unwrap(), "live");
        }
    }

    #[test]
    fn private_messages_from_the_time_away_open_their_chat_but_services_do_not() {
        let dir = Dir::new();
        let mut model = returned(&dir);
        asked(&mut model);
        receive(&mut model, ":s CHATHISTORY TARGETS Bob 2026-01-02T10:30:00.000Z");
        receive(&mut model, ":s CHATHISTORY TARGETS NickServ 2026-01-02T10:30:00.000Z");
        receive(&mut model, ":s CHATHISTORY TARGETS #chan 2026-01-02T10:30:00.000Z");
        let sent = asked(&mut model);
        assert_eq!(sent[..2], ["MARKREAD Bob", "MONITOR + Bob"]);
        assert!(sent.len() == 3 && sent[2].starts_with("CHATHISTORY BETWEEN Bob timestamp=2026-01-02T10:00:00.000Z "), "{sent:?}");
        receive(&mut model, ":s 731 me :bob");
        assert_eq!(model.is_present("Bob"), Some(false));
        receive(&mut model, ":s 730 me :Bob!b@h");
        assert_eq!((model.is_present("bob"), model.is_present("ala")), (Some(true), None));
    }

    #[test]
    fn what_was_read_elsewhere_is_not_new_and_reading_is_told() {
        let dir = Dir::new();
        let mut model = returned(&dir);
        model.release();
        model.visible = false;
        receive(&mut model, "@time=2026-01-02T12:00:00.200Z :alice!a@h PRIVMSG #chan :me: one");
        receive(&mut model, "@time=2026-01-02T12:00:05.000Z :alice!a@h PRIVMSG #chan :two");
        let unread = model.buffers["#chan"].unread;
        receive(&mut model, ":s MARKREAD #chan timestamp=2026-01-02T12:00:00.200Z");
        assert_eq!((unread > 1, model.buffers["#chan"].unread), (true, 1));
        receive(&mut model, ":s MARKREAD #chan *");
        receive(&mut model, ":s MARKREAD #chan timestamp=2026-01-02T12:00:05.000Z");
        assert_eq!((model.buffers["#chan"].unread, model.buffers["#chan"].mentioned), (0, false));
        asked(&mut model);
        model.visible = true;
        model.mark_read(true);
        assert!(asked(&mut model).is_empty(), "known already");
        receive(&mut model, "@time=2026-01-02T12:00:09.000Z :alice!a@h PRIVMSG #chan :three");
        model.mark_read(true);
        model.mark_read(true);
        assert_eq!(asked(&mut model), ["MARKREAD #Chan timestamp=2026-01-02T12:00:09.999Z"]);
    }

    #[test]
    fn new_hosts_names_invitations_and_errors_are_told() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        receive(&mut model, ":alice!a@h CHGHOST ~al new.host");
        receive(&mut model, ":alice!al@new.host SETNAME :Alicja K");
        assert_eq!((model.address("alice"), model.display_name("alice", Names::RealName)), (Some("al@new.host"), "Alicja K"));
        for (line, part) in [(":alice!a@h INVITE me #secret", "/join #secret"), (":s FAIL JOIN X #a :Not today", "JOIN: Not today")] {
            receive(&mut model, line);
            assert!(model.buffers[&model.active].lines.back().unwrap().text.contains(part), "{part}");
        }
    }

    #[test]
    fn replayed_messages_are_not_repeated() {
        let dir = Dir::new();
        let mut model = model(&dir, &JOINED);
        for text in ["old", "old", "newer"] {
            let line = format!("@time=2026-01-02T10:00:00.000Z :alice!a@h PRIVMSG #chan :{text}\r\n");
            model.receive(line.parse().unwrap());
        }
        let texts: Vec<_> = model.buffers["#chan"].lines.iter().filter(|l| l.nick.is_some()).map(|l| &l.text).collect();
        assert_eq!(texts, ["old", "newer"]);
    }
}
