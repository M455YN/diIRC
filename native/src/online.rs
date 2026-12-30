//! Connecting to servers, trying again, and what is done with what they send.

use super::*;

/// Seconds before each attempt to reconnect; the last one repeats.
const RETRY_DELAYS: [u64; 6] = [5, 15, 30, 60, 120, 300];
/// A connection that held this long forgives the earlier failures. Without it, a server that accepts
/// and then kicks us would see a new connection every few seconds.
pub const STABLE: Duration = Duration::from_secs(60);

impl App {
    pub fn connect(&mut self, index: usize) {
        self.attempts += 1;
        let session = &mut self.sessions[index];
        let server = &session.server;
        session.connection = Some(Settings {
            server_id: server.id.clone(),
            attempt: self.attempts,
            host: server.host.clone(),
            port: server.port,
            tls: server.tls,
            nick: server.nick.clone(),
            other_nicks: server.other_nicks.clone(),
            password: server.password.clone(),
            username: server.username.clone(),
            real_name: server.real_name.clone(),
            account: server.account.clone(),
            account_password: server.account_password.clone(),
            startup: server.startup.clone(),
            channels: session.joined().cloned().collect(),
            log: session.log.clone(),
        });
        session.sender = None;
        session.closed = None;
        session.retry = None;
        session.wanted = true;
        session.model.connecting();
        session.luna.denied = false;
    }

    pub fn disconnect(&mut self) {
        let session = &mut self.sessions[self.active];
        session.wanted = false;
        session.retry = None;
        match session.sender.take() {
            // The server answers by closing the connection, which arrives as `Closed`.
            Some(sender) if sender.send_quit(or(&self.client.quit, QUIT)).is_ok() => {}
            _ => session.connection = None,
        }
    }

    pub fn retry_connections(&mut self) {
        for index in 0..self.sessions.len() {
            let model = &mut self.sessions[index].model;
            model.forget_typing();
            if self.sessions[index].retry.is_some_and(|time| time <= Instant::now()) {
                self.connect(index);
            }
        }
    }

    /// Asks a server about the people on its channels: their names and who is away.
    pub fn ask_names(&mut self, index: usize, channel: Option<&str>) {
        let session = &mut self.sessions[index];
        let Some(sender) = &session.sender else { return };
        let channels = channel.map_or_else(|| session.joined().cloned().collect(), |channel| vec![channel.to_string()]);
        for channel in channels {
            if sender.send(Command::WHO(Some(channel.clone()), None)).is_ok() {
                session.model.asks_about(&channel);
            }
        }
    }

    pub fn refresh_users(&mut self) -> Task<Message> {
        let Session { model, sender: Some(sender), .. } = &mut self.sessions[self.active] else { return Task::none() };
        // The end of the answer also asks who is away.
        if model.asks_names() {
            let _ = sender.send(Command::Raw("NAMES".into(), vec![model.buffers[&model.active].name.clone()]));
        }
        Task::none()
    }

    pub fn connection_events(&mut self, updates: Vec<Update>) -> Task<Message> {
        let id = updates.first().map(|update| update.server_id.clone());
        let index = self.sessions.iter().position(|session| Some(&session.server.id) == id.as_ref());
        let Some(index) = index else { return Task::none() };
        self.sessions[index].model.hold_history();
        let tasks: Vec<_> = updates.into_iter().map(|update| self.connection_event(update)).collect();
        self.sessions[index].model.write_history();
        Task::batch(tasks)
    }

    fn connection_event(&mut self, Update { server_id, attempt, event }: Update) -> Task<Message> {
        // Events of a connection that was replaced in the meantime are dropped.
        let Some(index) = self
            .sessions
            .iter()
            .position(|session| session.server.id == server_id && session.connection.as_ref().is_some_and(|c| c.attempt == attempt))
        else {
            return Task::none();
        };
        if matches!(&event, Event::Received(message) if self.list_event(index, &message.command)) {
            return Task::none();
        }
        let session = &mut self.sessions[index];
        match event {
            Event::Ready(sender) => {
                session.sender = Some(sender);
                connection::startup_commands(&session.server.startup).for_each(|command| session.model.sent_quietly(&command));
                session.connected_at = Some(Instant::now());
                self.media.retry();
                if index == self.active && !self.is_covered() {
                    return operation::focus(INPUT_ID);
                }
            }
            Event::Received(message) => {
                let own = message.source_nickname().is_some_and(|nick| nick.eq_ignore_ascii_case(&session.model.nick));
                let before = session.server.channels.len();
                match &message.command {
                    Command::JOIN(name, ..) if own && !session.joined().any(|c| c.eq_ignore_ascii_case(name)) => {
                        session.server.channels.push(name.clone());
                    }
                    Command::PART(name, _) if own => session.forget(name),
                    _ => {}
                }
                let changed = session.server.channels.len() != before;
                let listed = match &message.command {
                    Command::Response(Response::RPL_ENDOFNAMES, args) => args.get(1).cloned(),
                    _ => None,
                };
                let has_motd = matches!(message.command, Command::Response(Response::RPL_ENDOFMOTD, _));
                let copy = message.clone();
                session.model.receive(*message);
                let alert = session.model.alert.take();
                self.luna_event(index, &copy);
                if changed {
                    self.save_servers();
                }
                if listed.is_some() {
                    self.ask_names(index, listed.as_deref());
                }
                if has_motd {
                    let is_asked = std::mem::take(&mut self.sessions[index].motd_asked);
                    self.sessions[index].motd_due = is_asked || self.shows_motd(index);
                }
                let followed = self.channel_event(index, &copy);
                if let Some(alert) = alert {
                    return Task::batch([followed, self.notify(index, &alert)]);
                }
                return followed;
            }
            Event::NoLogin(reason) => {
                let problem = format!("{}: {reason}", t("Not logged in to the account", "Nie zalogowano na konto"));
                session.model.note(SERVER, problem.clone());
                self.error = Some(format!("{} – {problem}", session.server.title()));
            }
            Event::Closed(reason) => {
                session.model.release();
                session.connection = None;
                session.sender = None;
                self.channel_closed(index);
                let session = &mut self.sessions[index];
                session.luna.disconnected();
                session.model.note(SERVER, format!("{}: {reason}", t("Disconnected", "Rozłączono")));
                session.closed = Some(reason);
                if session.connected_at.take().is_some_and(|time| time.elapsed() >= STABLE) {
                    session.failures = 0;
                }
                if session.wanted && session.server.reconnect {
                    session.retry = Some(Instant::now() + retry_delay(session.failures));
                    session.failures += 1;
                }
            }
        }
        Task::none()
    }
}

fn retry_delay(failures: usize) -> Duration {
    Duration::from_secs(RETRY_DELAYS[failures.min(RETRY_DELAYS.len() - 1)])
}
