//! What is done with a text that the user sends: a command, a message, or an answer to one.

use super::*;

/// Longer texts are split: those of `/msg` and of the commands of a server.
const MAX_MESSAGE_BYTES: usize = 400;
/// How often others are told that the user is still writing.
const TYPING_PAUSE: Duration = Duration::from_secs(3);

impl App {
    /// Sends the draft. It stays in the input when it could not be sent.
    /// Sends the message, and then the addresses of the attached files.
    pub fn send(&mut self) {
        if self.composer.is_sending() {
            return self.composer.fail(t("Files are still being sent...", "Wysyłanie plików..."));
        }
        let text = self.composer.text().trim().replace('\n', &NEWLINE.to_string());
        if !text.is_empty() {
            if !self.send_text(&text) {
                return;
            }
            let sent = self.composer.text();
            self.composer.keep_sent(sent.trim());
            self.composer.clear_text();
            // The message itself ends the writing.
            self.typing = None;
        }
        // A command can open another conversation, where these files do not belong.
        let composing = self.composing.clone();
        self.keep_drafts();
        if composing != self.composing {
            return;
        }
        while let Some(url) = self.composer.files.first().and_then(|file| file.url.clone()) {
            if !self.send_text(&url) {
                return;
            }
            self.composer.files.remove(0);
        }
    }

    /// Sends a message or runs a command; false when it should stay in the field.
    fn send_text(&mut self, draft: &str) -> bool {
        let own = draft
            .strip_prefix('/')
            .map(|line| line.split_once(' ').unwrap_or((line, "")))
            .map(|(name, rest)| (name.to_lowercase(), rest.trim().to_string()));
        if let Some((name @ ("ignore" | "unignore"), mask)) = own.as_ref().map(|(name, mask)| (name.as_str(), mask)) {
            self.ignore(name == "ignore", mask);
            return true;
        }
        if let Some((name, _)) = &own {
            let is_custom = self.sessions.get(self.active).is_some_and(|session| commands::run(draft, &session.server.commands).is_some());
            let args = draft.split_once(' ').map_or("", |(_, args)| args);
            let chat = self.open_chat();
            if !is_custom && self.extensions.run(name, args, chat) {
                return true;
            }
            if !is_custom && name == "rawlog" {
                self.shows_raw_log = true;
                return true;
            }
            if !is_custom
                && name == "list"
                && args.trim().is_empty()
                && self.sessions.get(self.active).is_some_and(|session| session.sender.is_some())
            {
                let _ = self.channel(channels::Do::List);
                return true;
            }
        }
        let Some(Session { server, model, wanted, motd_asked, joins, sender: Some(sender), .. }) = self.sessions.get_mut(self.active)
        else {
            return false;
        };
        let active = model.buffers[&model.active].name.clone();
        let in_chat = model.active != SERVER;
        let custom = commands::run(draft, &server.commands);
        let (command, rest) = match draft.strip_prefix('/') {
            Some(line) => line.split_once(' ').unwrap_or((line, "")),
            None => ("", draft),
        };
        let rest = rest.trim();
        let result = match command.to_lowercase().as_str() {
            _ if custom.is_some() => {
                let actions = custom.unwrap_or_default();
                if !in_chat && actions.iter().any(|action| matches!(action, Action::Send(_))) {
                    model.note(SERVER, t("Open a channel to use this command", "Otwórz kanał, żeby użyć tej komendy").into());
                    return false;
                }
                actions.into_iter().try_for_each(|action| match action {
                    Action::Send(text) => split_message(&text, MAX_MESSAGE_BYTES).into_iter().try_for_each(|part| {
                        sender.send_privmsg(&active, part)?;
                        model.sent(&active, part);
                        Ok(())
                    }),
                    Action::Open(url) => {
                        if let Err(error) = link::open(&url) {
                            model.note(&active, format!("{}: {error}", t("Link not opened", "Nie otwarto linku")));
                        }
                        Ok(())
                    }
                })
            }
            "" if in_chat => {
                let room = model.room(&active);
                let mode = server.replies.unwrap_or(self.client.replies);
                // Only the first part is the answer.
                let mut reply = self.composer.reply.as_ref().map(|(_, reply)| reply);
                split_message(rest, room).into_iter().try_for_each(|part| {
                    let reply = reply.take();
                    let Some((reply, (id, wire))) = reply.and_then(|reply| Some((reply, reply.write(mode, model.has_tags, part, room)?)))
                    else {
                        sender.send_privmsg(&active, part)?;
                        model.sent(&active, part);
                        return Ok(());
                    };
                    sender.send(reply_message(&active, id, &wire))?;
                    model.replied(&active, &wire, part, Some(reply.clone()));
                    Ok(())
                })
            }
            "me" if in_chat && !rest.is_empty() => {
                let text = format!("\u{1}ACTION {rest}\u{1}");
                sender.send_privmsg(&active, &text).map(|()| model.sent(&active, &text))
            }
            "query" if !rest.is_empty() => {
                let (nick, text) = rest.split_once(' ').unwrap_or((rest, ""));
                model.open(nick);
                split_message(text.trim(), MAX_MESSAGE_BYTES).into_iter().try_for_each(|part| {
                    sender.send_privmsg(nick, part)?;
                    model.sent(nick, part);
                    Ok(())
                })
            }
            "away" => sender.send(Command::AWAY(Some(or(rest, or(&self.client.away, AWAY)).into()))),
            "back" => sender.send(Command::AWAY(None)),
            "motd" => {
                *motd_asked = true;
                sender.send(Command::MOTD(Some(rest.to_string()).filter(|server| !server.is_empty())))
            }
            name @ ("op" | "deop" | "voice" | "devoice" | "mode" | "invite") => {
                let Some(words) = commands::channel_command(name, rest, &active) else {
                    model.note(&active, t("Something is missing in this command", "W tej komendzie czegoś brakuje").into());
                    return false;
                };
                sender.send(Command::Raw(words[0].clone(), words[1..].to_vec()))
            }
            "msg" => match rest.split_once(' ') {
                Some((target, body)) => split_message(body.trim(), MAX_MESSAGE_BYTES).into_iter().try_for_each(|part| {
                    sender.send_privmsg(target, part)?;
                    model.sent(target, part);
                    Ok(())
                }),
                None => {
                    model.note(&active, t("Usage: /msg NICK TEXT", "Użycie: /msg NICK TEKST").into());
                    return false;
                }
            },
            // Leaving on purpose, so Luna must not connect again.
            "quit" => {
                *wanted = false;
                sender.send_quit(or(rest, or(&self.client.quit, QUIT)))
            }
            "part" if rest.is_empty() && is_channel(&active) => sender.send_part(&active),
            "" => {
                model.note(
                    SERVER,
                    t("Open a channel to write, or type /join #channel", "Otwórz kanał, żeby pisać, albo wpisz /join #kanał").into(),
                );
                return false;
            }
            // Everything else (/join, /nick, /mode, ...) goes to the server as a raw command.
            command => match format!("{} {rest}\r\n", command.to_uppercase()).parse::<irc::proto::Message>() {
                Ok(message) => {
                    model.sent_quietly(&message.command);
                    if let Command::JOIN(channels, keys, _) = &message.command {
                        joins.extend(channels::typed(channels, keys.as_deref()));
                    }
                    sender.send(message)
                }
                Err(error) => {
                    model.note(&active, format!("{}: {error}", t("Invalid command", "Nieprawidłowa komenda")));
                    return false;
                }
            },
        };
        match result {
            Ok(()) => {
                self.composer.reply = None;
                true
            }
            Err(error) => {
                model.note(&active, format!("{}: {error}", t("Not sent", "Nie wysłano")));
                false
            }
        }
    }

    /// Tells the others in the conversation that the user started or stopped writing.
    pub fn tell_typing(&mut self, is_edit: bool) {
        let open = self.sessions.get(self.active);
        let open = open.filter(|session| self.client.send_typing && session.model.has_tags && session.model.active != SERVER);
        let text = if is_edit || self.typing.is_some() { self.composer.text() } else { String::new() };
        // Commands are nobody's business.
        let place = open
            .filter(|_| !text.trim().is_empty() && !text.starts_with('/'))
            .map(|session| (session.server.id.clone(), session.model.active.clone()));
        let told = self.typing.as_ref().map(|(server, chat, _)| (server.clone(), chat.clone()));
        if told.is_some() && told != place {
            if let Some((server, chat)) = told {
                self.send_typing(&server, &chat, "done");
            }
            self.typing = None;
        }
        let is_due = self.typing.as_ref().is_none_or(|(.., time)| time.elapsed() >= TYPING_PAUSE);
        if let Some((server, chat)) = place.filter(|_| is_edit && is_due) {
            self.send_typing(&server, &chat, "active");
            self.typing = Some((server, chat, Instant::now()));
        }
    }

    fn send_typing(&self, server: &str, chat: &str, state: &str) {
        let Some(session) = self.sessions.iter().find(|session| session.server.id == server) else { return };
        let Some(chat) = session.model.buffers.get(chat).map(|buffer| buffer.name.as_str()) else { return };
        if let (Some(sender), Ok(message)) = (&session.sender, typing_message(chat, state)) {
            let _ = sender.send(message);
        }
    }
}

fn reply_message(chat: &str, id: Option<&str>, text: &str) -> irc::proto::Message {
    let tags = id.map(|id| vec![irc::proto::message::Tag(reply::TAG.into(), Some(id.into()))]);
    irc::proto::Message { tags, prefix: None, command: Command::PRIVMSG(chat.into(), text.into()) }
}

fn typing_message(chat: &str, state: &str) -> Result<irc::proto::Message, irc::proto::error::MessageParseError> {
    let tags = vec![irc::proto::message::Tag("+typing".into(), Some(state.into()))];
    irc::proto::Message::with_tags(Some(tags), None, "TAGMSG", vec![chat])
}
