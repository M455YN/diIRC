//! Chat state, independent of the UI: IRC messages go in, buffers come out.

use std::collections::{BTreeMap, VecDeque};

use chrono::{DateTime, Local, TimeDelta};
use irc::proto::{ChannelMode, Command, Message, Mode, Response};

use crate::history::{Entry, History, SYSTEM};
use crate::view::t;

/// Lines kept in memory per conversation; "Show older" adds as many again.
// shortcut: Iced lays out every line, so a long history gets slower; virtualize the list to lift that.
pub const PAGE: usize = 300;
const PREFIXES: [char; 5] = ['~', '&', '@', '%', '+'];
/// Key of the buffer holding server replies; sorts before every channel.
pub const SERVER: &str = "";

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
}

impl Line {
    fn new(entry: Entry, me: &str) -> Self {
        let action = entry.text.strip_prefix("\u{1}ACTION ").map(|text| text.trim_end_matches('\u{1}'));
        let text = strip_irc_codes(action.unwrap_or(&entry.text));
        let from_other = entry.sender != SYSTEM && !entry.sender.eq_ignore_ascii_case(me);
        Self {
            action: action.is_some(),
            mention: from_other && mentions(&text, me),
            text,
            time: entry.time,
            nick: Some(entry.sender).filter(|sender| sender != SYSTEM),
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
    pub unread: usize,
    pub mentioned: bool,
    /// How many of the last lines arrived since the conversation was left, for the "new messages" divider.
    pub fresh: usize,
}

#[derive(Debug)]
pub struct Model {
    pub nick: String,
    pub active: String,
    /// Whether this server is the one on screen; if not, its active conversation collects unread messages too.
    pub visible: bool,
    /// Keyed by the lowercase channel or nick.
    pub buffers: BTreeMap<String, Buffer>,
    /// The last problem with reading or writing the history.
    pub history_error: Option<String>,
    history: History,
}

impl Model {
    pub fn new(nick: &str, server: &str, history: History) -> Self {
        let mut model = Self {
            nick: nick.to_string(),
            active: SERVER.to_string(),
            visible: true,
            buffers: BTreeMap::new(),
            history_error: None,
            history,
        };
        model.buffer(SERVER).name = server.to_string();
        model
    }

    /// The conversation with this name, created with its history when it is not open yet.
    pub fn buffer(&mut self, name: &str) -> &mut Buffer {
        let key = name.to_lowercase();
        if !self.buffers.contains_key(&key) {
            let lines = self.read_history(name, PAGE);
            self.buffers.insert(
                key.clone(),
                Buffer {
                    name: name.to_string(),
                    topic: String::new(),
                    lines,
                    first: 0,
                    limit: PAGE,
                    members: BTreeMap::new(),
                    unread: 0,
                    mentioned: false,
                    fresh: 0,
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
            Ok(entries) => entries.into_iter().map(|entry| Line::new(entry, &self.nick)).collect(),
            Err(error) => {
                self.history_error = Some(format!("{}: {error}", t("History not loaded", "Nie wczytano historii")));
                VecDeque::new()
            }
        }
    }

    pub fn show_older(&mut self) {
        let key = self.active.clone();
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
        if let Some(left) = self.buffers.get_mut(&self.active) {
            left.limit = PAGE;
            left.lines.drain(..left.lines.len().saturating_sub(PAGE));
            left.fresh = 0;
        }
    }

    pub fn close(&mut self, name: &str) {
        let key = name.to_lowercase();
        self.buffers.remove(&key);
        if self.active == key {
            self.active = SERVER.to_string();
        }
    }

    /// Shows a note from the app itself; it is not part of the history.
    pub fn note(&mut self, target: &str, text: String) {
        self.show(target, Entry { time: format_time(Local::now()), sender: SYSTEM.into(), text });
    }

    /// Records a message we sent (the server does not echo it back).
    pub fn sent(&mut self, target: &str, text: &str) {
        let nick = self.nick.clone();
        self.push(target, Local::now(), Some(nick), text.to_string());
    }

    /// Adds a line to a conversation and to its history.
    fn push(&mut self, target: &str, time: DateTime<Local>, nick: Option<String>, text: String) {
        let entry = Entry { time: format_time(time), sender: nick.unwrap_or_else(|| SYSTEM.into()), text };
        // A bouncer replays old messages after every connection.
        // shortcut: only the loaded lines are compared; use message ids for replays longer than that.
        if Local::now() - time > TimeDelta::seconds(10) {
            let line = Line::new(entry.clone(), &self.nick);
            if self.buffer(target).lines.contains(&line) {
                return;
            }
        }
        if target != SERVER {
            // The conversation must exist first: creating it reads the file this line goes to.
            self.buffer(target);
            if let Err(error) = self.history.append(target, &entry) {
                self.history_error = Some(format!("{}: {error}", t("History not saved", "Nie zapisano historii")));
            }
        }
        self.show(target, entry);
    }

    fn show(&mut self, target: &str, entry: Entry) {
        let line = Line::new(entry, &self.nick);
        let from_other = line.nick.as_ref().is_some_and(|nick| !nick.eq_ignore_ascii_case(&self.nick));
        let is_active = self.visible && self.active == target.to_lowercase();
        let buffer = self.buffer(target);
        if from_other && !is_active {
            buffer.unread += 1;
            buffer.mentioned |= line.mention;
        }
        if buffer.unread > 0 || buffer.fresh > 0 {
            buffer.fresh += 1;
        }
        if buffer.lines.len() >= buffer.limit {
            buffer.lines.pop_front();
            buffer.first += 1;
        }
        buffer.lines.push_back(line);
    }

    /// Feeds in one message from the server. The system lines are worded as in the logs of the Tauri client.
    pub fn receive(&mut self, message: Message) {
        let time = message
            .tags
            .iter()
            .flatten()
            .find(|tag| tag.0 == "time")
            .and_then(|tag| DateTime::parse_from_rfc3339(tag.1.as_deref()?).ok())
            .map_or_else(Local::now, |time| time.with_timezone(&Local));
        let source = message.source_nickname().map(str::to_string);
        let from = source.clone().unwrap_or_default();
        let is_me = from.eq_ignore_ascii_case(&self.nick);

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
                // Other CTCP requests are not messages; the irc crate answers them.
                if !text.starts_with('\u{1}') || text.starts_with("\u{1}ACTION ") {
                    self.push(buffer, time, source, text.clone());
                }
            }
            Command::JOIN(channel, _, _) => {
                if is_me {
                    // After a reconnect the channel is already there: keep the one being read open.
                    if !self.buffers.contains_key(&channel.to_lowercase()) {
                        self.open(&channel);
                    }
                    self.buffer(&channel).members.clear();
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
                    self.apply_mode(&channel, mode);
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
            Command::Response(Response::RPL_NAMREPLY, args) => self.names(&args),
            Command::Response(Response::RPL_TOPIC, args) => {
                if let [_, channel, topic] = args.as_slice() {
                    self.buffer(channel).topic = strip_irc_codes(topic);
                }
            }
            Command::Response(Response::RPL_ENDOFNAMES | Response::RPL_TOPICWHOTIME, _) => {}
            Command::Response(_, args) => {
                self.push(SERVER, time, None, args.get(1..).unwrap_or_default().join(" "));
            }
            Command::ERROR(text) => self.push(SERVER, time, None, text),
            _ => {}
        }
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
        let members = &mut self.buffer(&args[at]).members;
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

fn format_time(time: DateTime<Local>) -> String {
    time.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn with_reason(text: String, reason: Option<String>) -> String {
    match reason.filter(|r| !r.is_empty()) {
        Some(reason) => format!("{text} ({reason})"),
        None => text,
    }
}

fn mentions(text: &str, nick: &str) -> bool {
    split_mentions(text, nick).iter().any(|(mention, _)| *mention)
}

/// Cuts text into parts, marking the ones that are `nick` (with the comma or colon that follows it).
pub fn split_mentions<'a>(text: &'a str, nick: &str) -> Vec<(bool, &'a str)> {
    let separator = |c: char| !(c.is_alphanumeric() || "-[]\\`_^{}|".contains(c));
    let mut parts = Vec::new();
    let (mut plain, mut start) = (0, 0);
    for word in text.split_inclusive(separator) {
        let bare = word.trim_end_matches(separator);
        if bare.eq_ignore_ascii_case(nick) {
            let end = start + if word.ends_with([',', ':']) { word.len() } else { bare.len() };
            if plain < start {
                parts.push((false, &text[plain..start]));
            }
            parts.push((true, &text[start..end]));
            plain = end;
        }
        start += word.len();
    }
    if plain < text.len() {
        parts.push((false, &text[plain..]));
    }
    parts
}

/// Removes mIRC formatting (bold, colours, ...).
fn strip_irc_codes(text: &str) -> String {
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
            History::new(self.0.clone(), None)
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
    fn mentions_are_whole_words() {
        assert_eq!(split_mentions("hej Me, to me.", "me"), [(false, "hej "), (true, "Me,"), (false, " to "), (true, "me"), (false, ".")]);
        assert_eq!(split_mentions("some mean żmeż", "me"), [(false, "some mean żmeż")]);
        assert!(split_mentions("", "me").is_empty());
    }

    #[test]
    fn long_messages_split_without_breaking_characters() {
        assert_eq!(split_message("aaa bbb ccc", 7), ["aaa", "bbb ccc"]);
        assert_eq!(split_message("żółć", 3), ["ż", "ó", "ł", "ć"]);
        assert_eq!(split_message("short", 400), ["short"]);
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
