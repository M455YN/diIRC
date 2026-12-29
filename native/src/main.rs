// No console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat_text;
mod connection;
mod history;
mod link;
mod model;
mod repaint;
mod servers;
mod view;

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use connection::{Event, Settings, Update};
use history::{History, LunaFolder};
use iced::widget::{operation, scrollable};
use iced::{clipboard, window, Subscription, Task};
use irc::client::Sender;
use irc::proto::Command;
use model::{is_channel, split_message, Model, SERVER};
use servers::Server;
use view::t;

const INPUT_ID: &str = "message";
const PROMPT_ID: &str = "prompt";
const LINES_ID: &str = "lines";
/// Leaves room for the prefix and target within the 512-byte IRC line.
const MAX_MESSAGE_BYTES: usize = 400;
/// Seconds before each attempt to reconnect; the last one repeats.
const RETRY_DELAYS: [u64; 6] = [5, 15, 30, 60, 120, 300];
/// A connection that held this long forgives the earlier failures. Without it, a server that accepts
/// and then kicks us would see a new connection every few seconds.
const STABLE: Duration = Duration::from_secs(60);

fn main() -> iced::Result {
    iced::application(App::new, App::update, App::view)
        .title("Luna IRC (native)")
        .theme(view::theme)
        .settings(view::settings())
        .window(window::Settings {
            size: (1280.0, 750.0).into(),
            icon: window::icon::from_rgba(include_bytes!("../assets/icon-64.rgba").to_vec(), 64, 64).ok(),
            ..Default::default()
        })
        .subscription(App::subscription)
        .run()
}

struct App {
    /// Folder with the server list and the history.
    dir: PathBuf,
    /// Logs of the Tauri client, read only.
    luna_logs: PathBuf,
    sessions: Vec<Session>,
    active: usize,
    form: Option<Form>,
    prompt: Option<Prompt>,
    link: Option<Link>,
    /// Sites whose links open without asking.
    trusted: BTreeSet<String>,
    /// Whether the menu of the open server is shown.
    menu: bool,
    hidden: HashSet<Panel>,
    /// Role groups folded in the list of users.
    folded: HashSet<usize>,
    draft: String,
    attempts: u32,
    error: Option<String>,
}

/// One server: its saved settings, chats and connection.
struct Session {
    server: Server,
    model: Model,
    /// Set while connected or connecting.
    connection: Option<Settings>,
    /// Set once messages can be sent.
    sender: Option<Sender>,
    /// Why the last connection ended.
    closed: Option<String>,
    /// When to connect again by itself.
    retry: Option<Instant>,
    /// Attempts to reconnect since the last stable connection.
    failures: usize,
    connected_at: Option<Instant>,
}

/// Adding a server (`id` is None) or editing one.
#[derive(Default)]
struct Form {
    id: Option<String>,
    host: String,
    port: String,
    tls: bool,
    nick: String,
    password: String,
    channels: String,
    folders: Vec<LunaFolder>,
    folder: Option<LunaFolder>,
    error: Option<&'static str>,
    confirm_removal: bool,
}

/// Asks before a link from the chat is opened.
struct Link {
    url: String,
    trust: bool,
}

/// Asks for the name of a channel to join or a user to write to.
struct Prompt {
    channel: bool,
    name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Panel {
    Servers,
    Channels,
    Users,
}

#[derive(Debug, Clone, Copy)]
enum Field {
    Host,
    Port,
    Nick,
    Password,
    Channels,
}

#[derive(Debug, Clone)]
enum Message {
    AddServer,
    EditServer,
    Input(Field, String),
    Tls(bool),
    Folder(Option<LunaFolder>),
    Save,
    Cancel,
    Remove,
    Connect,
    Disconnect,
    Connection(Update),
    Open(usize, String),
    /// Shows a server on the conversation that was open there.
    Select(usize),
    /// Leaves a channel or closes a private conversation.
    Leave(String),
    /// Opens the prompt: true for a channel, false for a user.
    Prompt(bool),
    PromptInput(String),
    PromptSubmit,
    Menu,
    Toggle(Panel),
    Fold(usize),
    ShowOlder,
    /// A link in the chat was clicked.
    Link(String),
    TrustLink(bool),
    OpenLink,
    CopyLink,
    /// Copies the text selected in the chat.
    Copy,
    /// Connects the servers whose time to try again has come.
    Retry,
    Draft(String),
    Send,
}

impl App {
    fn new() -> Self {
        Self::load(servers::data_root())
    }

    fn load(root: PathBuf) -> Self {
        let dir = root.join("luna-native");
        let (servers, error) = servers::load(&dir);
        let mut app = Self {
            // Where src-tauri keeps them: `logs` in the folder named after the app identifier.
            luna_logs: root.join("com.diirc.app").join("logs"),
            dir,
            sessions: Vec::new(),
            active: 0,
            form: None,
            prompt: None,
            link: None,
            trusted: servers::load_trusted(&root.join("luna-native")),
            menu: false,
            hidden: HashSet::new(),
            folded: HashSet::new(),
            draft: String::new(),
            attempts: 0,
            error,
        };
        for server in servers {
            let connect = server.connect;
            app.sessions.push(app.session(server));
            if connect {
                app.connect(app.sessions.len() - 1);
            }
        }
        if app.sessions.is_empty() {
            app.form = Some(app.new_form());
        }
        app.select(0);
        app
    }

    fn subscription(&self) -> Subscription<Message> {
        let connections = self.sessions.iter().filter_map(|session| session.connection.clone());
        let connections = connections.map(|settings| Subscription::run_with(settings, connection::connect).map(Message::Connection));
        // Also counts down on the screen, so it runs every second, but only while a server waits.
        let waiting = self.sessions.iter().any(|session| session.retry.is_some());
        let retry = waiting.then(|| iced::time::every(Duration::from_secs(1)).map(|_| Message::Retry));
        // The message field handles Ctrl+C too, so handled events count as well.
        let copy = iced::event::listen_with(|event, _, _| chat_text::is_copy(&event).then_some(Message::Copy));
        Subscription::batch(connections.chain(retry).chain([copy]))
    }

    fn history(&self, server: &Server) -> History {
        let luna = server.luna_logs.as_ref().map(|folder| self.luna_logs.join(folder));
        History::new(self.dir.join("logs").join(&server.id), luna)
    }

    fn session(&self, server: Server) -> Session {
        let mut model = Model::new(&server.nick, &server.host, self.history(&server));
        for channel in &server.channels {
            model.buffer(channel);
        }
        if let Some(channel) = server.channels.first() {
            model.open(channel);
        }
        Session { server, model, connection: None, sender: None, closed: None, retry: None, failures: 0, connected_at: None }
    }

    /// Shows a server, on the conversation that was open there.
    fn select(&mut self, index: usize) {
        self.active = index;
        for (i, session) in self.sessions.iter_mut().enumerate() {
            if session.model.visible && i != index {
                session.model.leave();
            }
            session.model.visible = i == index;
        }
        if let Some(session) = self.sessions.get_mut(index) {
            session.model.open(&session.model.active.clone());
        }
    }

    fn connect(&mut self, index: usize) {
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
            password: server.password.clone(),
            channels: server.channels.clone(),
        });
        session.sender = None;
        session.closed = None;
        session.retry = None;
        session.server.connect = true;
    }

    fn save_servers(&mut self) {
        let servers: Vec<Server> = self.sessions.iter().map(|session| session.server.clone()).collect();
        self.error = servers::save(&self.dir, &servers).err().map(|error| format!("{}: {error}", t("Servers not saved", "Nie zapisano serwerów")));
    }

    fn new_form(&self) -> Form {
        let folders = history::luna_folders(&self.luna_logs);
        Form { port: "6697".into(), tls: true, folders, ..Form::default() }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if !matches!(message, Message::Menu | Message::Connection(_) | Message::Retry) {
            self.menu = false;
        }
        match message {
            Message::AddServer => self.form = Some(self.new_form()),
            Message::EditServer => {
                let server = self.sessions[self.active].server.clone();
                let form = self.new_form();
                self.form = Some(Form {
                    folder: form.folders.iter().find(|folder| Some(&folder.id) == server.luna_logs.as_ref()).cloned(),
                    id: Some(server.id),
                    host: server.host,
                    port: server.port.to_string(),
                    tls: server.tls,
                    nick: server.nick,
                    password: server.password,
                    channels: server.channels.join(", "),
                    ..form
                });
            }
            Message::Input(field, value) => {
                if let Some(form) = &mut self.form {
                    *match field {
                        Field::Host => &mut form.host,
                        Field::Port => &mut form.port,
                        Field::Nick => &mut form.nick,
                        Field::Password => &mut form.password,
                        Field::Channels => &mut form.channels,
                    } = value;
                }
            }
            Message::Tls(value) => {
                if let Some(form) = &mut self.form {
                    form.tls = value;
                }
            }
            Message::Folder(folder) => {
                if let Some(form) = &mut self.form {
                    form.folder = folder;
                }
            }
            Message::Save => return self.submit_form(),
            Message::Cancel => {
                self.form = None;
                self.prompt = None;
                self.link = None;
            }
            Message::Remove => {
                let Some(form) = &mut self.form else { return Task::none() };
                if !form.confirm_removal {
                    form.confirm_removal = true;
                    return Task::none();
                }
                let id = form.id.clone();
                self.sessions.retain(|session| Some(&session.server.id) != id.as_ref());
                self.select(0);
                self.form = self.sessions.is_empty().then(|| self.new_form());
                self.save_servers();
            }
            Message::Connect => {
                self.sessions[self.active].failures = 0;
                self.connect(self.active);
                self.save_servers();
            }
            Message::Disconnect => {
                let session = &mut self.sessions[self.active];
                session.server.connect = false;
                session.retry = None;
                match session.sender.take() {
                    // The server answers by closing the connection, which arrives as `Closed`.
                    Some(sender) if sender.send_quit("").is_ok() => {}
                    _ => session.connection = None,
                }
                self.save_servers();
            }
            Message::Connection(update) => return self.connection_event(update),
            Message::Open(index, name) => {
                self.select(index);
                self.sessions[index].model.open(&name);
                return show_newest();
            }
            Message::Select(index) => {
                self.select(index);
                return show_newest();
            }
            Message::Leave(name) => {
                let session = &mut self.sessions[self.active];
                session.model.close(&name);
                if is_channel(&name) {
                    session.server.channels.retain(|channel| !channel.eq_ignore_ascii_case(&name));
                    if let Some(sender) = &session.sender {
                        let _ = sender.send_part(&name);
                    }
                    self.save_servers();
                }
            }
            Message::Prompt(channel) => {
                self.prompt = Some(Prompt { channel, name: String::new() });
                return operation::focus(PROMPT_ID);
            }
            Message::PromptInput(value) => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.name = value;
                }
            }
            Message::PromptSubmit => return self.submit_prompt(),
            Message::Menu => self.menu = !self.menu,
            Message::Toggle(panel) => {
                if !self.hidden.remove(&panel) {
                    self.hidden.insert(panel);
                }
            }
            Message::Fold(group) => {
                if !self.folded.remove(&group) {
                    self.folded.insert(group);
                }
            }
            Message::ShowOlder => self.sessions[self.active].model.show_older(),
            Message::Link(url) => {
                self.link = Some(Link { trust: false, url });
                if self.link.as_ref().is_some_and(|link| self.trusted.contains(&link::host(&link.url))) {
                    self.open_link();
                }
            }
            Message::TrustLink(trust) => {
                if let Some(link) = &mut self.link {
                    link.trust = trust;
                }
            }
            Message::OpenLink => self.open_link(),
            Message::CopyLink => {
                if let Some(link) = self.link.take() {
                    return clipboard::write(link.url);
                }
            }
            Message::Copy => {
                return chat_text::selected().then(|text| if text.is_empty() { Task::none() } else { clipboard::write(text) });
            }
            Message::Retry => {
                for index in 0..self.sessions.len() {
                    if self.sessions[index].retry.is_some_and(|time| time <= Instant::now()) {
                        self.connect(index);
                    }
                }
            }
            Message::Draft(value) => self.draft = value,
            Message::Send => self.send(),
        }
        Task::none()
    }

    fn connection_event(&mut self, Update { server_id, attempt, event }: Update) -> Task<Message> {
        // Events of a connection that was replaced in the meantime are dropped.
        let Some(index) = self.sessions.iter().position(|session| {
            session.server.id == server_id && session.connection.as_ref().is_some_and(|c| c.attempt == attempt)
        }) else {
            return Task::none();
        };
        let session = &mut self.sessions[index];
        match event {
            Event::Ready(sender) => {
                session.sender = Some(sender);
                session.connected_at = Some(Instant::now());
                if index == self.active && self.form.is_none() && self.prompt.is_none() && self.link.is_none() {
                    return operation::focus(INPUT_ID);
                }
            }
            Event::Received(message) => {
                let own = message.source_nickname().is_some_and(|nick| nick.eq_ignore_ascii_case(&session.model.nick));
                let channels = &mut session.server.channels;
                let before = channels.len();
                match &message.command {
                    Command::JOIN(name, ..) if own && !channels.iter().any(|c| c.eq_ignore_ascii_case(name)) => {
                        channels.push(name.clone());
                    }
                    Command::PART(name, _) if own => channels.retain(|c| !c.eq_ignore_ascii_case(name)),
                    _ => {}
                }
                let changed = channels.len() != before;
                session.model.receive(*message);
                if changed {
                    self.save_servers();
                }
            }
            Event::Closed(reason) => {
                session.connection = None;
                session.sender = None;
                session.model.note(SERVER, format!("{}: {reason}", t("Disconnected", "Rozłączono")));
                session.closed = Some(reason);
                if session.connected_at.take().is_some_and(|time| time.elapsed() >= STABLE) {
                    session.failures = 0;
                }
                if session.server.connect {
                    session.retry = Some(Instant::now() + retry_delay(session.failures));
                    session.failures += 1;
                }
            }
        }
        Task::none()
    }

    /// Opens the link that was clicked, and remembers its site when asked to.
    fn open_link(&mut self) {
        let Some(link) = self.link.take() else { return };
        self.error = None;
        if link.trust && self.trusted.insert(link::host(&link.url)) {
            if let Err(error) = servers::save_trusted(&self.dir, &self.trusted) {
                self.error = Some(format!("{}: {error}", t("Trusted site not saved", "Nie zapisano zaufanej strony")));
            }
        }
        if let Err(error) = link::open(&link.url) {
            self.error = Some(format!("{}: {error}", t("Link not opened", "Nie otwarto linku")));
        }
    }

    fn submit_form(&mut self) -> Task<Message> {
        let Some(form) = &mut self.form else { return Task::none() };
        let (host, nick) = (form.host.trim(), form.nick.trim());
        let port = match form.port.trim().parse() {
            Ok(port) if port > 0 => port,
            _ => {
                form.error = Some(t("The port must be a number from 1 to 65535", "Port musi być liczbą od 1 do 65535"));
                return Task::none();
            }
        };
        if host.is_empty() || host.contains(char::is_whitespace) || nick.is_empty() || nick.contains(char::is_whitespace) {
            form.error = Some(t("Enter a server and a nick, both without spaces", "Podaj serwer i nick, oba bez spacji"));
            return Task::none();
        }
        let mut channels: Vec<String> = Vec::new();
        for name in form.channels.split([',', ' ']).filter(|name| !name.is_empty()) {
            let name = if is_channel(name) { name.to_string() } else { format!("#{name}") };
            if !channels.iter().any(|channel| channel.eq_ignore_ascii_case(&name)) {
                channels.push(name);
            }
        }
        let new = Server {
            id: form.id.clone().unwrap_or_else(servers::new_id),
            host: host.to_string(),
            port,
            tls: form.tls,
            nick: nick.to_string(),
            password: form.password.clone(),
            channels,
            luna_logs: form.folder.as_ref().map(|folder| folder.id.clone()),
            connect: true,
        };
        self.form = None;

        let Some(index) = self.sessions.iter().position(|session| session.server.id == new.id) else {
            self.sessions.push(self.session(new));
            self.select(self.sessions.len() - 1);
            self.connect(self.active);
            self.save_servers();
            return show_newest();
        };
        let old = self.sessions[index].server.clone();
        let same_connection = Server {
            channels: old.channels.clone(),
            luna_logs: old.luna_logs.clone(),
            connect: old.connect,
            ..new.clone()
        } == old;
        if same_connection {
            let history = (new.luna_logs != old.luna_logs).then(|| self.history(&new));
            let session = &mut self.sessions[index];
            if let Some(history) = history {
                session.model.set_history(history);
            }
            let missing = |name: &String, list: &[String]| !list.iter().any(|other| other.eq_ignore_ascii_case(name));
            for name in new.channels.iter().filter(|name| missing(name, &old.channels)) {
                session.model.buffer(name);
                if let Some(sender) = &session.sender {
                    let _ = sender.send_join(name);
                }
            }
            for name in old.channels.iter().filter(|name| missing(name, &new.channels)) {
                session.model.close(name);
                if let Some(sender) = &session.sender {
                    let _ = sender.send_part(name);
                }
            }
            session.server = new;
        } else {
            self.sessions[index] = self.session(new);
        }
        if self.sessions[index].connection.is_none() {
            self.connect(index);
        }
        self.select(index);
        self.save_servers();
        show_newest()
    }

    fn submit_prompt(&mut self) -> Task<Message> {
        let Some(prompt) = &self.prompt else { return Task::none() };
        let name = prompt.name.trim();
        if name.is_empty() || name.contains([' ', ',']) {
            return Task::none();
        }
        let session = &mut self.sessions[self.active];
        if prompt.channel {
            let name = if is_channel(name) { name.to_string() } else { format!("#{name}") };
            // The channel opens once the server confirms.
            match &session.sender {
                Some(sender) if sender.send_join(&name).is_ok() => {}
                _ => return Task::none(),
            }
        } else {
            session.model.open(name);
        }
        self.prompt = None;
        show_newest()
    }

    /// Sends the draft. It stays in the input when it could not be sent.
    fn send(&mut self) {
        let draft = self.draft.trim().to_string();
        let Some(Session { server, model, sender: Some(sender), .. }) = self.sessions.get_mut(self.active) else { return };
        if draft.is_empty() {
            return;
        }
        let active = model.buffers[&model.active].name.clone();
        let in_chat = model.active != SERVER;
        let (command, rest) = match draft.strip_prefix('/') {
            Some(line) => line.split_once(' ').unwrap_or((line, "")),
            None => ("", draft.as_str()),
        };
        let rest = rest.trim();
        let result = match command.to_lowercase().as_str() {
            "" if in_chat => split_message(rest, MAX_MESSAGE_BYTES).into_iter().try_for_each(|part| {
                sender.send_privmsg(&active, part)?;
                model.sent(&active, part);
                Ok(())
            }),
            "me" if in_chat && !rest.is_empty() => sender.send_action(&active, rest).map(|()| {
                model.sent(&active, &format!("\u{1}ACTION {rest}\u{1}"));
            }),
            "query" if !rest.is_empty() && !rest.contains(' ') => {
                model.open(rest);
                Ok(())
            }
            "msg" => match rest.split_once(' ') {
                Some((target, body)) => split_message(body.trim(), MAX_MESSAGE_BYTES).into_iter().try_for_each(|part| {
                    sender.send_privmsg(target, part)?;
                    model.sent(target, part);
                    Ok(())
                }),
                None => return model.note(&active, t("Usage: /msg NICK TEXT", "Użycie: /msg NICK TEKST").into()),
            },
            // Leaving on purpose, so Luna must not connect again.
            "quit" => {
                server.connect = false;
                sender.send_quit(rest)
            }
            "part" if rest.is_empty() && is_channel(&active) => sender.send_part(&active),
            "" => return model.note(SERVER, t("Open a channel to write, or type /join #channel", "Otwórz kanał, żeby pisać, albo wpisz /join #kanał").into()),
            // Everything else (/join, /nick, /mode, ...) goes to the server as a raw command.
            command => match format!("{} {rest}\r\n", command.to_uppercase()).parse::<irc::proto::Message>() {
                Ok(message) => sender.send(message),
                Err(error) => return model.note(&active, format!("{}: {error}", t("Invalid command", "Nieprawidłowa komenda"))),
            },
        };
        match result {
            Ok(()) => self.draft.clear(),
            Err(error) => model.note(&active, format!("{}: {error}", t("Not sent", "Nie wysłano"))),
        }
        if command.eq_ignore_ascii_case("quit") {
            self.save_servers();
        }
    }
}

fn retry_delay(failures: usize) -> Duration {
    Duration::from_secs(RETRY_DELAYS[failures.min(RETRY_DELAYS.len() - 1)])
}

/// Scrolls the chat to its newest line and moves the cursor to the message field.
fn show_newest() -> Task<Message> {
    // The list is anchored to the bottom, so its start is the newest line.
    Task::batch([operation::snap_to(LINES_ID, scrollable::RelativeOffset::START), operation::focus(INPUT_ID)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_connection_is_retried_less_and_less_often_but_not_after_disconnecting() {
        let root = std::env::temp_dir().join(format!("luna-app-{}", servers::new_id()));
        let server = r#"[{"id":"s","host":"h","port":1,"tls":false,"nick":"me","connect":true}]"#;
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        std::fs::write(root.join("luna-native/servers.json"), server).unwrap();
        let mut app = App::load(root.clone());
        let lose = |app: &mut App| {
            let attempt = app.sessions[0].connection.as_ref().expect("connected").attempt;
            let _ = app.update(Message::Connection(Update { server_id: "s".into(), attempt, event: Event::Closed("lost".into()) }));
            app.sessions[0].retry.map(|time| time.saturating_duration_since(Instant::now()).as_secs_f32().round())
        };
        let come = |app: &mut App| {
            app.sessions[0].retry = Some(Instant::now());
            let _ = app.update(Message::Retry);
            assert!(app.sessions[0].retry.is_none());
        };

        for seconds in [5.0, 15.0, 30.0, 60.0, 120.0, 300.0, 300.0] {
            assert_eq!(lose(&mut app), Some(seconds));
            let _ = app.update(Message::Retry);
            assert!(app.sessions[0].connection.is_none(), "too early");
            come(&mut app);
        }
        app.sessions[0].connected_at = Instant::now().checked_sub(STABLE);
        assert_eq!(lose(&mut app), Some(5.0), "a stable connection starts over");

        // Giving up while waiting, and disconnecting while connected.
        let _ = app.update(Message::Disconnect);
        assert!(app.sessions[0].retry.is_none() && !app.sessions[0].server.connect);
        let _ = app.update(Message::Connect);
        app.sessions[0].server.connect = false;
        assert_eq!(lose(&mut app), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
