//! What is known about people: their names, addresses, whether they are away, and the answers to `/whois`.

use crate::servers::Names;
use std::collections::BTreeMap;
use std::time::Instant;

use super::*;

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
    pub since: Instant,
}

impl Whois {
    pub fn is_late(&self) -> bool {
        self.since.elapsed() >= ANSWER
    }

    /// Takes a part of the answer. False when it is about something else.
    pub fn take(&mut self, code: u16, args: &[String]) -> bool {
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

impl Model {
    /// What to call someone in the chat; the nick when nothing else is known.
    pub fn display_name<'a>(&'a self, nick: &'a str, names: Names) -> &'a str {
        let Some((username, real_name)) = self.people.get(&nick.to_lowercase()) else { return nick };
        let name = match names {
            Names::Nick => nick,
            Names::RealName => real_name,
            Names::Username => username,
        };
        if name.is_empty() {
            nick
        } else {
            name
        }
    }

    /// The nicks and real names of everyone in the open channels and private conversations, sorted.
    pub fn known_people(&self) -> Vec<(String, String)> {
        let partners = self.buffers.iter().filter(|(key, _)| *key != SERVER && !is_channel(key)).map(|(_, buffer)| &buffer.name);
        let nicks =
            self.buffers.values().flat_map(|buffer| buffer.members.values().map(|(_, nick)| nick)).chain(partners).chain([&self.nick]);
        let people: BTreeMap<String, &String> = nicks.map(|nick| (nick.to_lowercase(), nick)).collect();
        people
            .into_iter()
            .map(|(key, nick)| (nick.clone(), self.people.get(&key).map(|(_, real)| real.clone()).unwrap_or_default()))
            .collect()
    }

    /// Nicks that start with what was typed: those of the open channel, or the other one in a private conversation.
    pub fn nicks_like(&self, start: &str) -> Vec<String> {
        let Some(buffer) = self.buffers.get(&self.active).filter(|_| self.active != SERVER) else { return Vec::new() };
        let partner = (!is_channel(&self.active)).then_some(&buffer.name);
        let start = start.to_lowercase();
        let nicks = buffer.members.values().map(|(_, nick)| nick).chain(partner);
        nicks
            .filter(|nick| nick.to_lowercase().starts_with(&start) && !nick.eq_ignore_ascii_case(&self.nick) && !self.ignores(nick))
            .cloned()
            .collect()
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

    pub fn set_away(&mut self, nick: &str, reason: Option<String>) {
        match reason {
            Some(reason) => self.away.insert(nick.to_lowercase(), strip_irc_codes(&reason)),
            None => self.away.remove(&nick.to_lowercase()),
        };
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
        let ours = self
            .buffers
            .iter()
            .filter(move |(key, buffer)| buffer.invite_only == invite_only && self.has_status(key, &self.nick, &['~', '&', '@', '%']));
        ours.map(|(_, buffer)| buffer.name.as_str())
    }

    /// Prepares for the answer about someone. False when there is one from just now.
    pub fn asks_whois(&mut self, nick: &str) -> bool {
        let is_fresh =
            self.whois.as_ref().is_some_and(|whois| whois.done && whois.since.elapsed() < REPEAT && whois.nick.eq_ignore_ascii_case(nick));
        if !is_fresh {
            self.whois = Some(Whois { nick: nick.into(), facts: Vec::new(), done: false, since: Instant::now() });
        }
        !is_fresh
    }
}
