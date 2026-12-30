//! What every message from the server changes. Begins at `Model::receive`.

use crate::history::Entry;
use crate::negotiation::{CHATHISTORY, READ_MARKER};
use crate::reply;
use crate::reply::Reply;
use crate::view::t;
use chrono::{DateTime, Local, NaiveTime, TimeDelta};
use irc::proto::{CapSubCommand, ChannelMode, Command, Message, Mode, Prefix, Response};

use super::*;

impl Model {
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
            Command::JOIN(channel, _, real_name) => self.joined(&from, username, &channel, real_name, time),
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
            Command::QUIT(reason) => self.quit(&from, reason, time),
            Command::NICK(new) => self.renamed(&from, &new, time),
            Command::TOPIC(channel, topic) => {
                let topic = strip_irc_codes(&topic.unwrap_or_default());
                let text = match topic.as_str() {
                    "" => format!("{from} cleared the topic"),
                    topic => format!("{from} changed the topic to: {topic}"),
                };
                self.buffer(&channel).topic = topic;
                self.push(&channel, time, None, text);
            }
            Command::ChannelMODE(channel, modes) => self.modes_changed(&from, &channel, &modes, time),
            Command::Response(reply, args) => self.server_answer(reply, &args, time),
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
                self.note(
                    &place,
                    format!("{}: {}", t("Message not deleted", "Nie usunięto wiadomości"), args.last().map_or("", String::as_str)),
                );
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

    /// An answer of the server that has a number.
    fn server_answer(&mut self, reply: Response, args: &[String], time: DateTime<Local>) {
        match reply {
            Response::RPL_WELCOME => {
                if let Some(nick) = args.first() {
                    self.nick = nick.clone();
                }
                self.push(SERVER, time, None, args.last().cloned().unwrap_or_default());
            }
            Response::RPL_NAMREPLY => {
                // `@` stands for a secret channel and `*` for a private one.
                if let [_, sign, channel, _] = args {
                    let flag = match sign.as_str() {
                        "@" => Some('s'),
                        "*" => Some('p'),
                        _ => None,
                    };
                    self.buffer(channel).modes.extend(flag);
                }
                self.names(args);
            }
            Response::RPL_TOPIC => {
                if let [_, channel, topic] = args {
                    self.buffer(channel).topic = strip_irc_codes(topic);
                }
            }
            Response::RPL_ENDOFNAMES => {
                if let Some(buffer) = args.get(1).and_then(|name| self.buffers.get_mut(&name.to_lowercase())) {
                    if let Some(listing) = buffer.listing.take().filter(|listing| !listing.is_empty()) {
                        buffer.members = listing;
                    }
                }
                if let Some(channel) = args.get(1) {
                    self.ask_missed(channel);
                }
            }
            Response::RPL_TOPICWHOTIME => {}
            Response::RPL_WHOREPLY if args.len() > 7 => {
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
            Response::RPL_ENDOFWHO if args.get(1).is_some_and(|name| self.asked.remove(&name.to_lowercase())) => {}
            Response::RPL_CHANNELMODEIS if args.len() > 2 => {
                if let Some(buffer) = self.buffers.get_mut(&args[1].to_lowercase()) {
                    buffer.invite_only = Some(args[2].contains('i'));
                    buffer.modes = args[2].chars().filter(|letter| letter.is_alphanumeric()).collect();
                }
                if !self.asked.remove(&modes_of(&args[1])) {
                    self.push(SERVER, time, None, args[1..].join(" "));
                }
            }
            _ => return self.other_answer(reply, args, time),
        }
    }

    /// One that is part of what was asked about a person, or is written out among the messages of the server.
    fn other_answer(&mut self, reply: Response, args: &[String], time: DateTime<Local>) {
        if self.whois.as_mut().is_some_and(|whois| whois.take(reply as u16, args)) {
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
                for arg in args {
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

    fn joined(&mut self, from: &str, username: String, channel: &str, real_name: Option<String>, time: DateTime<Local>) {
        let is_me = from.eq_ignore_ascii_case(&self.nick);
        let known = self.people.entry(from.to_lowercase()).or_default();
        // Someone else may use a nick that was seen before.
        if real_name.is_some() || known.0 != username {
            *known = (username, real_name.map(|name| strip_irc_codes(name.trim())).unwrap_or_default());
        }
        if is_me {
            // After a reconnect the channel is already there: keep the one being read open.
            if !self.buffers.contains_key(&channel.to_lowercase()) {
                self.open(channel);
            }
            let buffer = self.buffer(channel);
            buffer.members.clear();
            buffer.listing = None;
            let buffer = self.buffer(channel);
            buffer.invite_only = None;
            buffer.modes.clear();
            self.entered(channel, time);
        }
        self.buffer(channel).members.insert(from.to_lowercase(), (String::new(), from.to_string()));
        self.push(channel, time, None, format!("{from} has joined"));
    }

    fn quit(&mut self, from: &str, reason: Option<String>, time: DateTime<Local>) {
        self.people.remove(&from.to_lowercase());
        self.away.remove(&from.to_lowercase());
        self.checked.remove(&from.to_lowercase());
        self.addresses.remove(&from.to_lowercase());
        let text = with_reason(format!("{from} has quit"), reason);
        for channel in self.channels_with(from) {
            self.buffer(&channel).members.remove(&from.to_lowercase());
            self.push(&channel, time, None, text.clone());
        }
    }

    fn renamed(&mut self, from: &str, new: &str, time: DateTime<Local>) {
        let is_me = from.eq_ignore_ascii_case(&self.nick);
        if is_me {
            self.nick = new.to_string();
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
        for channel in self.channels_with(from) {
            let members = &mut self.buffer(&channel).members;
            if let Some((prefixes, _)) = members.remove(&from.to_lowercase()) {
                members.insert(new.to_lowercase(), (prefixes, new.to_string()));
            }
            self.push(&channel, time, None, format!("{from} is now known as {new}"));
        }
    }

    fn modes_changed(&mut self, from: &str, channel: &str, modes: &[Mode<ChannelMode>], time: DateTime<Local>) {
        for mode in modes {
            match mode {
                Mode::Plus(ChannelMode::InviteOnly, _) => self.buffer(channel).invite_only = Some(true),
                Mode::Minus(ChannelMode::InviteOnly, _) => self.buffer(channel).invite_only = Some(false),
                _ => {}
            }
            self.apply_mode(channel, mode);
            let modes = &mut self.buffer(channel).modes;
            match mode {
                // With a nick or a mask it is not a mode of the channel itself.
                Mode::Plus(kind, value) if value.is_none() || matches!(kind, ChannelMode::Key | ChannelMode::Limit) => {
                    modes.extend(letter(mode))
                }
                Mode::Minus(..) => modes.retain(|flag| Some(*flag) != letter(mode)),
                _ => {}
            }
        }
        let modes: Vec<String> = modes.iter().map(ToString::to_string).collect();
        self.push(channel, time, None, format!("{from} set mode: {channel} {}", modes.join(" ")));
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
            *prefixes = PREFIXES.into_iter().filter(|p| if *p == prefix { add } else { prefixes.contains(*p) }).collect();
        }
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

    fn channels_with(&self, nick: &str) -> Vec<String> {
        let nick = nick.to_lowercase();
        self.buffers.iter().filter(|(_, buffer)| buffer.members.contains_key(&nick)).map(|(key, _)| key.clone()).collect()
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
