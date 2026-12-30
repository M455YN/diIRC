//! What only Lunas do, and the window for it, after `luna-modal.tsx`: hellos, pictures and forwarding.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use iced::{clipboard, Task};
use irc::proto::{Command, Response};

use crate::extensions::Chat;
use crate::luna::{self, Here, Shared};
use crate::markdown::NEWLINE;
use crate::model::{is_channel, split_message, Model, SERVER};
use crate::reactions::{self, Reaction};
use crate::servers::{Client, Server};
use crate::view::t;
use crate::{media, App, Message, Session};

/// Longer messages are cut, so that the forwarded one is one line.
const MAX_FORWARD: usize = 300;
/// CTCPs that a bouncer replays are not for us any more.
const MAX_AGE: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Settings,
    Peers,
    Extensions,
    Log,
}

/// A message on its way to another channel of the server that is open.
pub struct Forward {
    pub text: String,
    pub failed: bool,
}

#[derive(Debug, Clone)]
pub enum Do {
    Open(Tab),
    Announce(bool),
    Avatars(bool),
    Forwarding(bool),
    /// On one server, by its id.
    ServerAvatars(String, bool),
    ChooseFace(String),
    Face(String, Option<PathBuf>),
    /// Ready to be shown to others, or nothing when the file is not an image.
    MadeFace(String, Option<String>),
    RemoveFace(String),
    CopyLog,
    ClearLog,
    Tick,
    /// Asks where to send the message with this number.
    Forward(i64),
    ForwardTo(String),
    /// Offers reactions to the message with this number.
    Reactions(i64),
    /// Adds or takes back our reaction.
    React(i64, String),
}

fn here<'a>(client: &Client, server: &'a Server, model: &'a Model, denied: bool) -> Here<'a> {
    Here {
        server: &server.id,
        me: &model.nick,
        announces: client.announce,
        has_tags: model.has_tags && !denied,
        avatars: client.avatars && server.avatars,
    }
}

impl Session {
    /// The picture of someone, when they shared one.
    pub fn face(&self, nick: &str) -> Option<&media::Picture> {
        self.faces.get(&nick.to_lowercase()).or(self.own_face.as_ref().filter(|_| nick.eq_ignore_ascii_case(&self.model.nick)))
    }

    /// Prepares the pictures for this server again.
    pub fn show_faces(&mut self, client: &Client, shared: &Shared) {
        self.faces.clear();
        self.own_face = None;
        if client.avatars && self.server.avatars {
            self.own_face = shared.own(&self.server.id).and_then(media::face);
            self.faces = shared.faces(&self.server.id).filter_map(|(nick, face)| Some((nick.to_string(), media::face(face)?))).collect();
        }
    }
}

impl App {
    pub fn feature(&mut self, message: Do) -> Task<Message> {
        match message {
            Do::Open(tab) => {
                self.features = Some(tab);
                if tab == Tab::Extensions && self.extensions.found.is_none() && !self.extensions.loading {
                    return self.update(Message::Extension(crate::extensions::Do::Browse));
                }
            }
            Do::Announce(announce) => {
                self.set_client(Client { announce, ..self.client.clone() });
                self.sessions.iter_mut().for_each(|session| session.luna.say_again());
            }
            Do::Avatars(avatars) => {
                self.set_client(Client { avatars, ..self.client.clone() });
                for session in &mut self.sessions {
                    session.show_faces(&self.client, &self.shared);
                    session.luna.say_again();
                }
            }
            Do::Forwarding(forward) => self.set_client(Client { forward, ..self.client.clone() }),
            Do::ServerAvatars(id, avatars) => {
                if let Some(session) = self.sessions.iter_mut().find(|session| session.server.id == id) {
                    session.server.avatars = avatars;
                    session.show_faces(&self.client, &self.shared);
                    session.luna.say_again();
                    session.show_own(&self.client, &mut self.shared);
                }
                self.save_servers();
            }
            Do::ChooseFace(id) => {
                let file = crate::choose_file(t("Images", "Obrazy"), &["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"]);
                return Task::perform(file, move |path| Message::Feature(Do::Face(id.clone(), path)));
            }
            Do::Face(_, None) => {}
            Do::Face(id, Some(path)) => {
                // An animated one takes a moment.
                let made = async move { tokio::task::spawn_blocking(move || media::read_face(&path, luna::MAX_FACE)).await.ok().flatten() };
                return Task::perform(made, move |face| Message::Feature(Do::MadeFace(id.clone(), face)));
            }
            Do::MadeFace(id, face) => match face {
                Some(face) => {
                    self.error = None;
                    self.set_face(&id, Some(face));
                }
                None => {
                    self.error = Some(t("This file is not an image Luna can read", "Tego pliku Luna nie umie odczytać jako obrazu").into())
                }
            },
            Do::RemoveFace(id) => self.set_face(&id, None),
            Do::CopyLog => {
                let lines = self.shared.log.iter().map(|entry| {
                    let (time, text) = entry.show(true);
                    format!("{time} {text}")
                });
                return clipboard::write(lines.collect::<Vec<_>>().join("\n"));
            }
            Do::ClearLog => self.shared.log.clear(),
            Do::Tick => self.luna_tick(),
            Do::Forward(number) => {
                let model = &self.sessions[self.active].model;
                let buffer = &model.buffers[&model.active];
                if let Some((nick, line)) = buffer.line(number).and_then(|line| Some((line.nick.as_deref()?, line))) {
                    let place = if is_channel(&buffer.name) { format!(" ({})", buffer.name) } else { String::new() };
                    self.forward = Some(Forward { text: forwarded(&format!("↪ {nick}{place}: {}", line.text)), failed: false });
                }
            }
            Do::Reactions(number) => self.message_menu = Some(crate::MessageMenu { number, at: None, full: false }),
            Do::React(number, emoji) => {
                let Session { server, model, luna, sender: Some(sender), .. } = &mut self.sessions[self.active] else {
                    return Task::none();
                };
                let buffer = &model.buffers[&model.active];
                let Some(line) = buffer.line(number) else { return Task::none() };
                let (Some(author), hash) = (line.nick.as_deref(), line.hash) else { return Task::none() };
                let kinds = self.shared.reactions.chat(&server.id, &buffer.name).map_or(&[][..], |chat| chat.of(author, hash));
                let is_ours = kinds.iter().any(|(kind, nicks)| *kind == emoji && reactions::has(nicks, &model.nick));
                let in_channel = is_channel(&buffer.name);
                let reaction = Reaction { add: !is_ours, emoji: &emoji, author, hash, channel: in_channel.then_some(&buffer.name) };
                self.shared.react(&server.id, &buffer.name, &model.nick, &reaction);
                let here = here(&self.client, server, model, luna.denied);
                let other = (!in_channel).then_some(buffer.name.as_str());
                let nicks = buffer.members.values().map(|(_, nick)| nick.as_str()).filter(|_| in_channel).chain(other);
                luna.react(&mut self.shared, here, nicks, &reaction);
                // For other clients. The Lunas that understand both take only one of them.
                if let (Some(id), true) = (&line.id, model.has_tags) {
                    let message =
                        irc::proto::Message::with_tags(Some(reactions::tags(reaction.add, &emoji, id)), None, "TAGMSG", vec![&buffer.name]);
                    // The connection reports by itself when it is lost.
                    let _ = message.map(|message| sender.send(message));
                }
            }
            Do::ForwardTo(target) => {
                let Some(text) = self.forward.as_ref().map(|forward| forward.text.clone()) else { return Task::none() };
                let server = self.sessions[self.active].server.id.clone();
                if self.say(&Chat { server, target }, &text) {
                    self.forward = None;
                } else if let Some(forward) = &mut self.forward {
                    forward.failed = true;
                }
            }
        }
        Task::none()
    }

    /// Sends a text to a chat as the user and shows it there.
    pub fn say(&mut self, chat: &Chat, text: &str) -> bool {
        let Some(session) = self.sessions.iter_mut().find(|session| session.server.id == chat.server) else { return false };
        let Session { model, sender: Some(sender), .. } = session else { return false };
        split_message(text, model.room(&chat.target)).into_iter().all(|part| {
            let is_sent = sender.send_privmsg(&chat.target, part).is_ok();
            if is_sent {
                model.sent(&chat.target, part);
            }
            is_sent
        })
    }

    /// Where the open conversation is; None on the page of the server.
    pub fn open_chat(&self) -> Option<Chat> {
        let Session { server, model, .. } = self.sessions.get(self.active)?;
        (model.active != SERVER).then(|| Chat { server: server.id.clone(), target: model.buffers[&model.active].name.clone() })
    }

    fn set_face(&mut self, id: &str, face: Option<String>) {
        self.shared.set_own(id, face);
        self.shared.save(&self.dir);
        if let Some(session) = self.sessions.iter_mut().find(|session| session.server.id == id) {
            session.own_face = self.shared.own(id).and_then(media::face);
            session.show_own(&self.client, &mut self.shared);
        }
    }

    pub fn luna_waits(&self) -> bool {
        self.shared.is_changed() || self.sessions.iter().any(|session| session.luna.is_busy())
    }

    fn luna_tick(&mut self) {
        for session in &mut self.sessions {
            let Session { server, model, luna, sender, .. } = session;
            let Some(sender) = sender else {
                luna.disconnected();
                continue;
            };
            if luna.is_due() {
                let here = here(&self.client, server, model, luna.denied);
                for buffer in model.buffers.values().filter(|buffer| is_channel(&buffer.name) && !buffer.members.is_empty()) {
                    luna.announce(&mut self.shared, here, &buffer.name, buffer.members.values().map(|(_, nick)| nick.as_str()));
                }
            }
            if let Some(message) = luna.next(&mut self.shared, &server.id) {
                // The connection reports by itself when it is lost.
                let _ = sender.send(message);
            }
        }
        self.shared.save(&self.dir);
    }

    /// Looks for what Lunas say to each other in a message that the model already took.
    pub fn luna_event(&mut self, index: usize, message: &irc::proto::Message) {
        let Session { server, model, luna, faces, .. } = &mut self.sessions[index];
        if let Command::Response(Response::RPL_ISUPPORT, args) = &message.command {
            if let Some(list) = args.iter().find_map(|arg| arg.strip_prefix("CLIENTTAGDENY=")) {
                luna.denied = luna::is_denied(list);
            }
        }
        let here = here(&self.client, server, model, luna.denied);
        let shared = &mut self.shared;
        if let Command::Response(Response::RPL_ENDOFNAMES, args) = &message.command {
            let channel = args.get(1).map_or("", String::as_str);
            if let (true, Some(buffer)) = (luna.listed(channel), model.buffers.get(&channel.to_lowercase())) {
                luna.announce(shared, here, &buffer.name, buffer.members.values().map(|(_, nick)| nick.as_str()));
            }
            return;
        }
        let Some(sender) = message.source_nickname() else { return };
        let is_me = sender.eq_ignore_ascii_case(&model.nick);
        // Also those that a bouncer replays, and our own from another client.
        if let Command::PRIVMSG(target, text) = &message.command {
            let text = text.strip_prefix('\u{1}').and_then(|text| text.trim_end_matches('\u{1}').strip_prefix(reactions::NAME));
            if let Some(reaction) = text.and_then(Reaction::read).filter(|_| !model.ignores(sender)) {
                let chat = reaction.channel.unwrap_or(if is_me || is_channel(target) { target } else { sender });
                if !is_channel(chat) || model.buffers.contains_key(&chat.to_lowercase()) {
                    shared.react(&server.id, chat, sender, &reaction);
                }
            }
        }
        if let (Command::Raw(name, args), false) = (&message.command, model.ignores(sender)) {
            let reaction = message.tags.as_deref().filter(|_| name == "TAGMSG").and_then(reactions::read_tags);
            if let (Some((add, emoji, id)), Some(target)) = (reaction, args.first()) {
                let chat = if is_me || is_channel(target) { target } else { sender };
                if let Some((author, hash)) = model.message(chat, id) {
                    shared.react(&server.id, chat, sender, &Reaction { add, emoji, author, hash, channel: None });
                }
            }
        }
        if is_me {
            if let Command::JOIN(channel, ..) = &message.command {
                luna.joined(channel);
            }
            return;
        }
        if model.ignores(sender) {
            return;
        }
        let tags = message.tags.as_deref().unwrap_or_default();
        let time = tags.iter().find(|tag| tag.0 == "time").and_then(|tag| DateTime::parse_from_rfc3339(tag.1.as_deref()?).ok());
        if time.is_some_and(|time| Utc::now().timestamp() - time.timestamp() > MAX_AGE) {
            return;
        }
        match &message.command {
            Command::JOIN(..) => luna.probe(shared, here, sender),
            Command::NICK(new) => luna.renamed(sender, new),
            Command::QUIT(_) => luna.left(sender),
            Command::Raw(name, args) if name == "TAGMSG" => luna.tag(shared, here, sender, args.first().map_or("", String::as_str), tags),
            Command::PRIVMSG(_, text) | Command::NOTICE(_, text) => match text.strip_prefix('\u{1}') {
                Some(body) if !body.starts_with("ACTION") => {
                    let notice = matches!(message.command, Command::NOTICE(..));
                    if luna.ctcp(shared, here, sender, notice, body.trim_end_matches('\u{1}')) {
                        let name = sender.to_lowercase();
                        let face = shared.faces(&server.id).find(|(nick, _)| *nick == name).and_then(|(_, face)| media::face(face));
                        match face {
                            Some(face) => faces.insert(name, face),
                            None => faces.remove(&name),
                        };
                    }
                }
                _ => luna.check(shared, here, sender),
            },
            _ => {}
        }
    }
}

impl Session {
    fn show_own(&mut self, client: &Client, shared: &mut Shared) {
        let here = here(client, &self.server, &self.model, self.luna.denied);
        self.luna.show_own(shared, here);
    }
}

pub const TICK: Duration = Duration::from_millis(luna::SPACING.as_millis() as u64 + 10);

fn forwarded(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\n', &NEWLINE.to_string());
    if text.chars().count() > MAX_FORWARD {
        text.chars().take(MAX_FORWARD - 1).chain(['…']).collect()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_messages_are_one_short_line() {
        assert_eq!(forwarded("a\r\nb\nc"), format!("a{NEWLINE}b{NEWLINE}c"));
        let long = forwarded(&"ż".repeat(400));
        assert!(long.chars().count() == MAX_FORWARD && long.ends_with('…'));
    }
}
