//! The windows about channels, as in the Tauri client: the list of a server, the topic, the password asked for when
//! joining, and the settings for operators (`src/components/modals/channel-*.tsx`, `edit-topic-modal.tsx`).

use std::collections::BTreeMap;
use std::time::Duration;

use iced::widget::operation;
use iced::{Point, Task};
use irc::proto::mode::{ChannelMode, Mode};
use irc::proto::{Command, Response};

use crate::model::{is_channel, letter, strip_irc_codes};
use crate::view::t;
use crate::{App, Message, Session};

pub const FIELD_ID: &str = "channel";
/// How long a server may take to change a mode.
const ANSWER: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub enum Do {
    /// Opens the list of the channels of the server.
    List,
    Refresh,
    Filter(String),
    MinUsers(String),
    Join(String),
    /// Opens the topic of the open channel.
    Topic,
    /// Opens the settings for operators.
    Settings(String),
    /// Opens the menu of a channel.
    Menu(String),
    /// Joins a temporary channel also after the next start.
    Keep(String),
    /// Writes the topic or the password.
    Text(String),
    Submit,
    RemoveKey,
    Flag(char, bool),
    /// The server had time to change this flag.
    Late(char, bool),
    Invitee(String),
    Invite,
}

/// The menu of a channel.
pub struct ChannelMenu {
    pub channel: String,
    /// Where it was opened. None until the pointer tells.
    pub at: Option<Point>,
}

pub struct Listed {
    pub name: String,
    pub users: u32,
    pub topic: String,
}

#[derive(Default)]
pub struct List {
    pub channels: Vec<Listed>,
    /// What fits the filter, the biggest first. Large networks have tens of thousands, so this is not done for every
    /// one that arrives.
    pub visible: Vec<usize>,
    pub filter: String,
    pub min_users: String,
    pub loading: bool,
}

impl List {
    fn sort(&mut self) {
        let filter = self.filter.trim().to_lowercase();
        let min = self.min_users.parse().unwrap_or(0);
        let fits = |channel: &Listed| {
            channel.users >= min && (channel.name.to_lowercase().contains(&filter) || channel.topic.to_lowercase().contains(&filter))
        };
        let mut visible: Vec<_> = (0..self.channels.len()).filter(|index| fits(&self.channels[*index])).collect();
        visible.sort_by_key(|index| (std::cmp::Reverse(self.channels[*index].users), self.channels[*index].name.to_lowercase()));
        self.visible = visible;
    }
}

pub enum Kind {
    List(List),
    Topic,
    Password,
    Settings {
        /// Flags on their way to the server.
        changing: BTreeMap<char, bool>,
        invitee: String,
        invited: Option<String>,
    },
    /// Why a channel could not be joined.
    Refused,
}

pub struct Window {
    /// The id of the server.
    pub server: String,
    /// Empty for the list.
    pub channel: String,
    pub kind: Kind,
    /// The topic or the password being written.
    pub text: String,
    /// Whether the answer of the server is awaited.
    pub waiting: bool,
    pub error: Option<String>,
}

impl Window {
    fn is_about(&self, session: &Session, channel: &str) -> bool {
        self.server == session.server.id && self.channel.eq_ignore_ascii_case(channel)
    }
}

/// The number and the arguments of an answer. The irc crate has no names for some of them.
fn answer(command: &Command) -> Option<(u16, &[String])> {
    match command {
        Command::Response(response, args) => Some((*response as u16, args)),
        Command::Raw(code, args) => Some((code.parse().ok()?, args)),
        _ => None,
    }
}

/// The channels and passwords of `/join #a,#b key`.
pub fn typed(channels: &str, keys: Option<&str>) -> Vec<(String, Option<String>)> {
    let mut keys = keys.unwrap_or_default().split(',').filter(|key| !key.is_empty()).map(String::from);
    channels.split(',').filter(|channel| is_channel(channel)).map(|channel| (channel.to_lowercase(), keys.next())).collect()
}

impl Session {
    /// The channels to join after connecting again.
    pub fn joined(&self) -> impl Iterator<Item = &String> {
        self.server.channels.iter().chain(&self.temporary)
    }

    pub fn is_temporary(&self, channel: &str) -> bool {
        self.temporary.iter().any(|name| name.eq_ignore_ascii_case(channel))
    }

    /// Joins a channel for the user, which opens it.
    pub fn join(&mut self, channel: &str, key: Option<&str>) -> bool {
        let key = key.or(self.server.key(channel)).map(String::from);
        let sent = self.sender.as_ref().is_some_and(|sender| sender.send(Command::JOIN(channel.into(), key.clone(), None)).is_ok());
        if sent {
            self.joins.insert(channel.to_lowercase(), key);
        }
        sent
    }

    /// Forgets a channel that was left.
    pub fn forget(&mut self, channel: &str) {
        self.server.channels.retain(|name| !name.eq_ignore_ascii_case(channel));
        self.temporary.retain(|name| !name.eq_ignore_ascii_case(channel));
        self.server.set_key(channel, None);
    }

    /// Asks for the list; false when that is not possible.
    fn ask_list(&mut self) -> bool {
        let sent = self.sender.as_ref().is_some_and(|sender| sender.send(Command::Raw("LIST".into(), Vec::new())).is_ok());
        self.lists += usize::from(sent);
        sent
    }

    fn send_mode(&self, channel: &str, words: &[&str]) -> bool {
        let words = std::iter::once(channel).chain(words.iter().copied()).map(String::from).collect();
        self.sender.as_ref().is_some_and(|sender| sender.send(Command::Raw("MODE".into(), words)).is_ok())
    }
}

impl App {
    fn open_channel_window(&mut self, channel: String, kind: Kind, text: String) -> Task<Message> {
        let Some(session) = self.sessions.get_mut(self.active) else { return Task::none() };
        // What may be changed depends on the modes.
        if !channel.is_empty() && session.send_mode(&channel, &[]) {
            session.model.asks_modes(&channel);
        }
        self.channel = Some(Window { server: session.server.id.clone(), channel, kind, text, waiting: false, error: None });
        operation::focus(FIELD_ID)
    }

    pub fn channel(&mut self, action: Do) -> Task<Message> {
        let Some(session) = self.sessions.get_mut(self.active) else { return Task::none() };
        match &action {
            Do::List => {
                let list = List { loading: session.ask_list(), ..List::default() };
                return self.open_channel_window(String::new(), Kind::List(list), String::new());
            }
            Do::Topic => {
                let buffer = &session.model.buffers[&session.model.active];
                let (name, topic) = (buffer.name.clone(), buffer.topic.clone());
                return if is_channel(&name) { self.open_channel_window(name, Kind::Topic, topic) } else { Task::none() };
            }
            Do::Settings(name) => {
                let kind = Kind::Settings { changing: BTreeMap::new(), invitee: String::new(), invited: None };
                let key = session.server.key(name).unwrap_or_default().to_string();
                return self.open_channel_window(name.clone(), kind, key);
            }
            Do::Menu(channel) => {
                self.channel_menu = Some(ChannelMenu { channel: channel.clone(), at: None });
                return Task::none();
            }
            Do::Keep(channel) => {
                if let Some(index) = session.temporary.iter().position(|name| name.eq_ignore_ascii_case(channel)) {
                    let name = session.temporary.remove(index);
                    session.server.channels.push(name);
                    self.save_servers();
                }
                return Task::none();
            }
            _ => {}
        }

        let Some(window) = &mut self.channel else { return Task::none() };
        let Some(session) = self.sessions.iter_mut().find(|session| session.server.id == window.server) else { return Task::none() };
        let channel = window.channel.clone();
        let lost = || Some(t("Not connected to the server.", "Brak połączenia z serwerem.").to_string());
        if !matches!(action, Do::Late(..)) {
            window.error = None;
        }
        match (action, &mut window.kind) {
            (Do::Refresh, Kind::List(list)) => {
                list.loading = session.ask_list();
                list.channels.clear();
                list.visible.clear();
            }
            (Do::Filter(text), Kind::List(list)) => {
                list.filter = text;
                list.sort();
            }
            (Do::MinUsers(text), Kind::List(list)) => {
                list.min_users = text.chars().filter(char::is_ascii_digit).collect();
                list.sort();
            }
            (Do::Join(name), Kind::List(_)) => {
                let is_there = session.model.buffers.get(&name.to_lowercase()).is_some_and(|buffer| !buffer.members.is_empty());
                if is_there || session.join(&name, None) {
                    self.channel = None;
                    if is_there {
                        return self.handle(Message::Open(self.active, name));
                    }
                } else {
                    window.error = lost();
                }
            }
            (Do::Text(text), _) => window.text = text,
            (Do::Submit, Kind::Topic) => {
                let topic = window.text.trim().to_string();
                if session.model.buffers.get(&channel.to_lowercase()).is_some_and(|buffer| buffer.topic == topic) {
                    self.channel = None;
                    return Task::none();
                }
                window.waiting = session.sender.as_ref().is_some_and(|sender| sender.send(Command::TOPIC(channel, Some(topic))).is_ok());
                window.error = if window.waiting { None } else { lost() };
            }
            (Do::Submit, kind @ (Kind::Password | Kind::Settings { .. })) => {
                let key = window.text.trim();
                if key.is_empty() {
                    return Task::none();
                }
                // It would be cut there, and taken for two.
                if key.contains([' ', ',']) || key.starts_with(':') {
                    window.error = Some(
                        t(
                            "A password cannot have spaces or commas, or begin with a colon.",
                            "Hasło nie może mieć spacji ani przecinków ani zaczynać się od dwukropka.",
                        )
                        .into(),
                    );
                    return Task::none();
                }
                window.waiting = if matches!(kind, Kind::Password) {
                    session.join(&channel, Some(key))
                } else {
                    session.send_mode(&channel, &["+k", key])
                };
                window.error = if window.waiting { None } else { lost() };
            }
            (Do::RemoveKey, Kind::Settings { .. }) => {
                let key = session.server.key(&channel).unwrap_or("*").to_string();
                window.waiting = session.send_mode(&channel, &["-k", &key]);
                window.error = if window.waiting { None } else { lost() };
            }
            (Do::Flag(flag, on), Kind::Settings { changing, .. }) => {
                if !session.send_mode(&channel, &[&format!("{}{flag}", if on { '+' } else { '-' })]) {
                    window.error = lost();
                    return Task::none();
                }
                changing.insert(flag, on);
                return Task::perform(async { tokio::time::sleep(ANSWER).await }, move |()| Message::Channel(Do::Late(flag, on)));
            }
            (Do::Late(flag, on), Kind::Settings { changing, .. }) if changing.get(&flag) == Some(&on) => {
                changing.remove(&flag);
                window.error = Some(format!(
                    "{} {}{flag}. {}",
                    t("The server did not change the mode", "Serwer nie zmienił trybu"),
                    if on { '+' } else { '-' },
                    t("It may not support it.", "Może go nie obsługiwać.")
                ));
            }
            (Do::Invitee(text), Kind::Settings { invitee, invited, .. }) => (*invitee, *invited) = (text, None),
            (Do::Invite, Kind::Settings { invitee, .. }) => {
                let nick = invitee.trim();
                if !nick.is_empty() && !nick.contains(char::is_whitespace) {
                    window.waiting =
                        session.sender.as_ref().is_some_and(|sender| sender.send(Command::INVITE(nick.into(), channel)).is_ok());
                    window.error = if window.waiting { None } else { lost() };
                }
            }
            _ => {}
        }
        Task::none()
    }

    /// Takes a line of the list of channels; the answers to our question are not shown in the messages of the server.
    pub fn list_event(&mut self, index: usize, command: &Command) -> bool {
        let session = &mut self.sessions[index];
        let Some((code, args)) = answer(command).filter(|_| session.lists > 0) else { return false };
        // The server may refuse when it was asked a moment ago.
        let is_refused = code == Response::RPL_TRYAGAIN as u16 && args.iter().any(|arg| arg.eq_ignore_ascii_case("LIST"));
        if !is_refused && !(Response::RPL_LISTSTART as u16..=Response::RPL_LISTEND as u16).contains(&code) {
            return false;
        }
        let ends = is_refused || code == Response::RPL_LISTEND as u16;
        // While an older question is still being answered, that is not the list of this window.
        let is_ours = session.lists == 1;
        session.lists -= usize::from(ends);
        let window = self.channel.as_mut().filter(|window| is_ours && window.server == session.server.id);
        if let Some(Window { kind: Kind::List(list), error, .. }) = window {
            if let (322, [_, name, users, rest @ ..]) = (code, args) {
                // Servers tell the people on a hidden channel about it. Some call it `*` for the others.
                let modes = session.model.buffers.get(&name.to_lowercase()).map(|buffer| &buffer.modes);
                let is_hidden = !is_channel(name) || modes.is_some_and(|modes| modes.contains(&'s') || modes.contains(&'p'));
                if !is_hidden {
                    let topic = rest.first().map(|topic| strip_irc_codes(topic)).unwrap_or_default();
                    list.channels.push(Listed { name: name.clone(), users: users.parse().unwrap_or(0), topic });
                }
            }
            if ends {
                list.loading = false;
                list.sort();
                *error = args.last().filter(|_| is_refused).cloned();
            }
        }
        true
    }

    /// Follows what the server says about channels that are being joined or changed.
    pub fn channel_event(&mut self, index: usize, message: &irc::proto::Message) -> Task<Message> {
        let session = &mut self.sessions[index];
        let own = message.source_nickname().is_some_and(|nick| nick.eq_ignore_ascii_case(&session.model.nick));
        match &message.command {
            Command::JOIN(name, ..) if own => {
                let Some(key) = session.joins.remove(&name.to_lowercase()) else { return Task::none() };
                // It is kept as a command, which would also join after a restart.
                let is_new = key.is_some() && !session.is_temporary(name) && session.server.key(name) != key.as_deref();
                if is_new {
                    session.server.set_key(name, key.as_deref());
                }
                session.model.open(name);
                if self
                    .channel
                    .as_ref()
                    .is_some_and(|window| matches!(window.kind, Kind::Password | Kind::Refused) && window.is_about(session, name))
                {
                    self.channel = None;
                }
                if is_new {
                    self.save_servers();
                }
                if index == self.active {
                    return self.show_opened();
                }
            }
            Command::TOPIC(name, _) if own => {
                if self
                    .channel
                    .as_ref()
                    .is_some_and(|window| matches!(window.kind, Kind::Topic) && window.waiting && window.is_about(session, name))
                {
                    self.channel = None;
                }
            }
            Command::ChannelMODE(name, modes) => {
                let window = self.channel.as_mut().filter(|window| window.is_about(session, name));
                let mut changing = None;
                if let Some(Window { kind: Kind::Settings { changing: flags, .. }, text, waiting, .. }) = window {
                    changing = Some((flags, text, waiting));
                }
                let before = session.server.startup.clone();
                for mode in modes {
                    let key = match mode {
                        // Some servers do not tell it to everyone.
                        Mode::Plus(ChannelMode::Key, Some(key)) if key != "*" => Some(key.as_str()),
                        Mode::Minus(ChannelMode::Key, _) => None,
                        _ => {
                            if let (Some((flags, ..)), Some(flag)) = (&mut changing, letter(mode)) {
                                flags.remove(&flag);
                            }
                            continue;
                        }
                    };
                    if !session.is_temporary(name) {
                        session.server.set_key(name, key);
                    }
                    if let Some((_, text, waiting)) = &mut changing {
                        (**text, **waiting) = (key.unwrap_or_default().to_string(), false);
                    }
                }
                if session.server.startup != before {
                    self.save_servers();
                }
            }
            command => {
                if let Some((code, args)) = answer(command) {
                    return self.channel_answer(index, code, args);
                }
            }
        }
        Task::none()
    }

    fn channel_answer(&mut self, index: usize, code: u16, args: &[String]) -> Task<Message> {
        // The message of the day waits below, as it comes just before the channels are joined.
        let is_covered = self.has_window();
        let session = &mut self.sessions[index];
        let reason = || args.last().cloned().unwrap_or_default();
        let window = self.channel.as_mut().filter(|window| window.server == session.server.id);
        if let Some(Window { kind: Kind::Settings { invitee, invited, .. }, waiting, .. }) = window {
            if code == Response::RPL_INVITING as u16 {
                *invited = Some(std::mem::take(invitee));
                *waiting = false;
            }
        }
        if !(400..600).contains(&code) && code != 696 {
            return Task::none();
        }
        let place = args.iter().find(|arg| is_channel(arg));
        const NOT_JOINED: [u16; 9] = [403, 405, 437, 471, 473, 474, 475, 477, 489];
        if let Some(name) = place.filter(|_| NOT_JOINED.contains(&code)) {
            let asked = session.joins.remove(&name.to_lowercase());
            let needs_key = code == Response::ERR_BADCHANNELKEY as u16;
            if needs_key || asked.is_some() {
                let is_wrong = needs_key && (asked.flatten().is_some() || session.server.key(name).is_some());
                let error = if is_wrong {
                    Some(t("Incorrect password.", "Nieprawidłowe hasło.").into())
                } else {
                    Some(reason()).filter(|_| !needs_key)
                };
                // It is not one of our channels yet, so nothing has to be remembered.
                if !session.model.buffers.contains_key(&name.to_lowercase()) {
                    session.temporary.retain(|other| needs_key || !other.eq_ignore_ascii_case(name));
                }
                match &mut self.channel {
                    Some(window) if matches!(window.kind, Kind::Password) && window.is_about(session, name) => {
                        (window.waiting, window.error) = (false, error);
                    }
                    // The messages of the server tell it too.
                    _ if is_covered => return Task::none(),
                    window => {
                        let kind = if needs_key { Kind::Password } else { Kind::Refused };
                        *window = Some(Window {
                            server: session.server.id.clone(),
                            channel: name.clone(),
                            kind,
                            text: String::new(),
                            waiting: false,
                            error,
                        });
                    }
                }
                return operation::focus(FIELD_ID);
            }
        }
        let Some(window) = self.channel.as_mut().filter(|window| window.server == session.server.id) else { return Task::none() };
        let is_waiting = match &mut window.kind {
            Kind::Settings { changing, .. } => !std::mem::take(changing).is_empty() | window.waiting,
            Kind::Topic => window.waiting,
            _ => false,
        };
        if is_waiting {
            window.waiting = false;
            window.error = Some(match code {
                472 => format!(
                    "{}: {}",
                    t("The server does not know this mode", "Serwer nie zna tego trybu"),
                    args.get(1).map_or("", String::as_str)
                ),
                482 => t("You are not an operator of this channel.", "Nie jesteś operatorem tego kanału.").into(),
                _ => reason(),
            });
        }
        Task::none()
    }

    /// Nothing will be answered any more.
    pub fn channel_closed(&mut self, index: usize) {
        let session = &mut self.sessions[index];
        session.lists = 0;
        session.joins.clear();
        if let Some(window) = self.channel.as_mut().filter(|window| window.server == session.server.id) {
            window.waiting = false;
            match &mut window.kind {
                Kind::List(list) => {
                    list.loading = false;
                    list.sort();
                }
                Kind::Settings { changing, .. } => changing.clear(),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{Event, Update};

    /// Our server says something.
    fn hear(app: &mut App, lines: &[&str]) {
        for line in lines {
            let message = Box::new(format!("{line}\r\n").parse().unwrap());
            let _ = app.update(Message::Connection(vec![Update {
                server_id: "s".into(),
                attempt: app.attempts,
                event: Event::Received(message),
            }]));
        }
    }

    fn app(name: &str) -> (std::path::PathBuf, App) {
        let root = std::env::temp_dir().join(format!("luna-{name}-{}", crate::servers::new_id()));
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        let servers = r##"[{"id":"s","host":"127.0.0.1","port":9,"nick":"me","connect":false,"channels":["#a"]}]"##;
        std::fs::write(root.join("luna-native/servers.json"), servers).unwrap();
        let mut app = App::load(root.clone());
        app.connect(0);
        (root, app)
    }

    #[test]
    fn a_long_list_is_sorted_and_filtered_and_stays_out_of_the_messages() {
        let (root, mut app) = app("list");
        let _ = app.channel(Do::List);
        let lines = app.sessions[0].model.buffers[crate::SERVER].lines.len();
        // An older question is still being answered.
        app.sessions[0].lists = 2;
        hear(&mut app, &[":me!u@h JOIN #tajny", ":s 353 me @ #tajny :@me", ":me!u@h JOIN #pryw", ":me!u@h MODE #pryw +p"]);
        hear(
            &mut app,
            &[
                ":s 322 me #old 9 :x",
                ":s 323 me :End",
                ":s 321 me Channel :Users",
                ":s 322 me #b 2 :O \u{2}kotach",
                ":s 322 me #a 7 :",
                ":s 322 me #c 2 :psy",
                ":s 322 me #Tajny 9 :x",
                ":s 322 me #pryw 9 :x",
                ":s 322 me * 4 :",
                ":s 323 me :End",
            ],
        );
        let shown = |app: &App| match &app.channel.as_ref().unwrap().kind {
            Kind::List(list) => list.visible.iter().map(|index| list.channels[*index].name.clone()).collect::<Vec<_>>().join(" "),
            _ => String::new(),
        };
        assert_eq!((shown(&app).as_str(), app.sessions[0].lists), ("#a #b #c", 0));
        let _ = app.update(Message::Channel(Do::Filter("KOT".into())));
        assert_eq!(shown(&app), "#b");
        let _ = app.update(Message::Channel(Do::Filter(String::new())));
        let _ = app.update(Message::Channel(Do::MinUsers("a5".into())));
        assert_eq!(shown(&app), "#a");
        assert_eq!(app.sessions[0].model.buffers[crate::SERVER].lines.len(), lines);
        hear(&mut app, &[":s 322 me #a 7 :asked by hand"]);
        assert_eq!(app.sessions[0].model.buffers[crate::SERVER].lines.len(), lines + 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_password_is_asked_for_and_kept_until_the_channel_is_left() {
        let (root, mut app) = app("key");
        app.sessions[0].joins.insert("#k".into(), None);
        app.sessions[0].motd_due = true;
        hear(&mut app, &[":s 475 me #k :Cannot join channel (+k)"]);
        let window = |app: &App| app.channel.as_ref().map(|window| (matches!(window.kind, Kind::Password), window.error.is_some()));
        assert_eq!(window(&app), Some((true, false)));
        app.sessions[0].joins.insert("#k".into(), Some("zle".into()));
        hear(&mut app, &[":s 475 me #k :Cannot join channel (+k)"]);
        assert_eq!(window(&app), Some((true, true)), "a wrong one");
        app.sessions[0].joins.insert("#k".into(), Some("tajne".into()));
        hear(&mut app, &[":me!u@h JOIN #k"]);
        let server = |app: &App| app.sessions[0].server.clone();
        assert_eq!((window(&app), app.sessions[0].model.active.as_str(), server(&app).key("#K")), (None, "#k", Some("tajne")));
        hear(&mut app, &[":ala!a@h MODE #k +k nowe"]);
        assert_eq!((server(&app).key("#k"), server(&app).startup.as_str()), (Some("nowe"), "/join #k nowe"));
        let saved = std::fs::read_to_string(root.join("luna-native/servers.json")).unwrap();
        assert!(saved.contains("/join #k nowe"));
        app.leave("#k");
        assert_eq!((server(&app).startup.as_str(), server(&app).channels.len()), ("", 1));

        // Refused for another reason: told only to those who asked.
        hear(&mut app, &[":s 473 me #i :Cannot join channel (+i)"]);
        assert!(app.channel.is_none());
        app.sessions[0].joins.insert("#i".into(), None);
        hear(&mut app, &[":s 473 me #i :Cannot join channel (+i)"]);
        assert!(app.channel.as_ref().is_some_and(|window| matches!(window.kind, Kind::Refused)));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn temporary_channels_are_not_saved_until_they_are_kept() {
        let (root, mut app) = app("temporary");
        app.sessions[0].temporary.push("#t".into());
        app.sessions[0].joins.insert("#t".into(), Some("x".into()));
        hear(&mut app, &[":me!u@h JOIN #t"]);
        assert_eq!(
            (app.sessions[0].server.channels.len(), app.sessions[0].server.startup.as_str(), app.sessions[0].joined().count()),
            (1, "", 2)
        );
        let _ = app.update(Message::Channel(Do::Keep("#t".into())));
        assert_eq!((app.sessions[0].server.channels.join(" ").as_str(), app.sessions[0].is_temporary("#t")), ("#a #t", false));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn flags_follow_the_server_and_errors_are_shown() {
        let (root, mut app) = app("flags");
        hear(&mut app, &[":me!u@h JOIN #a", ":s 353 me = #a :@me ala", ":s 324 me #a +ntk x", ":me!u@h MODE #a +v ala"]);
        let modes = |app: &App| app.sessions[0].model.buffers["#a"].modes.iter().collect::<String>();
        assert_eq!(modes(&app), "knt");
        let _ = app.channel(Do::Settings("#a".into()));
        let change = |app: &mut App, flag| {
            if let Some(Window { kind: Kind::Settings { changing, .. }, .. }) = &mut app.channel {
                changing.insert(flag, true);
            }
        };
        change(&mut app, 'i');
        hear(&mut app, &[":me!u@h MODE #a +i-t"]);
        assert_eq!(modes(&app), "ikn");
        let _ = app.update(Message::Channel(Do::Late('i', true)));
        assert!(app.channel.as_ref().unwrap().error.is_none(), "it was changed in time");
        change(&mut app, 'p');
        let _ = app.update(Message::Channel(Do::Late('p', true)));
        assert!(app.channel.as_ref().unwrap().error.as_ref().unwrap().contains("+p"));
        change(&mut app, 'a');
        hear(&mut app, &[":s 472 me a :is unknown mode char to me"]);
        assert!(app.channel.as_ref().unwrap().error.as_ref().unwrap().ends_with(": a"));

        let _ = app.channel(Do::Topic);
        app.channel.as_mut().unwrap().waiting = true;
        hear(&mut app, &[":ala!a@h TOPIC #a :nie nasz"]);
        assert!(app.channel.is_some());
        hear(&mut app, &[":me!u@h TOPIC #a :nasz"]);
        assert!(app.channel.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
