// No console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alerts;
mod chat_text;
mod commands;
mod composer;
mod connection;
mod emoji;
mod form;
mod history;
mod link;
mod markdown;
mod media;
mod model;
mod picture;
mod popup;
mod repaint;
mod servers;
mod tone;
mod update;
mod upload;
mod view;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alerts::{Alert, Alerts, Channels, Rules, Scope, Tone};
use connection::{Event, Settings, Update};
use commands::Action;
use composer::{Compose, Composer};
use form::{Draft, Edit, Form};
use history::History;
use iced::keyboard::{self, key::Named, Key};
use iced::widget::{operation, scrollable};
use iced::{clipboard, window, Size, Subscription, Task};
use irc::client::Sender;
use irc::proto::{Command, Response};
use markdown::NEWLINE;
use media::{Content, Media, Picture};
use model::{is_channel, split_message, Model, SERVER};
use servers::{Client, Motd, Names, Server};
use update::Release;
use upload::Source;
use view::t;

const INPUT_ID: &str = "message";
const PROMPT_ID: &str = "prompt";
const LINES_ID: &str = "lines";
/// Longer texts are split: those of `/msg` and of the commands of a server.
const MAX_MESSAGE_BYTES: usize = 400;
/// Seconds before each attempt to reconnect; the last one repeats.
const RETRY_DELAYS: [u64; 6] = [5, 15, 30, 60, 120, 300];
/// A connection that held this long forgives the earlier failures. Without it, a server that accepts
/// and then kicks us would see a new connection every few seconds.
const STABLE: Duration = Duration::from_secs(60);

fn main() -> iced::Result {
    let result = iced::application(App::new, App::update, App::view)
        .title("Luna IRC (native)")
        .theme(view::theme)
        .settings(view::settings())
        .window(window::Settings {
            size: (1280.0, 750.0).into(),
            icon: window::icon::from_rgba(include_bytes!("../assets/icon-64.rgba").to_vec(), 64, 64).ok(),
            ..Default::default()
        })
        .subscription(App::subscription)
        .run();
    // Only now are the connections closed, so the nick is free again.
    if let Some(exe) = update::RESTART.get() {
        let _ = std::process::Command::new(exe).spawn();
    }
    result
}

struct App {
    /// Folder with the server list and the history.
    dir: PathBuf,
    /// Logs of the Tauri client, read only.
    luna_logs: PathBuf,
    sessions: Vec<Session>,
    active: usize,
    client: Client,
    /// Whether the settings of the client are open.
    settings: bool,
    form: Option<Form>,
    /// Asks before the open server is removed.
    removing: bool,
    prompt: Option<Prompt>,
    link: Option<Link>,
    /// Sites whose links open without asking.
    trusted: BTreeSet<String>,
    /// A newer version of the program.
    offer: Option<Offer>,
    /// What is behind the links in the chat.
    media: Media,
    /// The image shown in full size.
    viewer: Option<Viewer>,
    alerts: Alerts,
    /// Whose notification settings are open.
    scope: Option<Scope>,
    /// The width of the window.
    width: f32,
    /// Whether the window is in use.
    focused: bool,
    /// Whether the menu of the open server is shown.
    menu: bool,
    hidden: HashSet<Panel>,
    /// Role groups folded in the list of users.
    folded: HashSet<usize>,
    /// The message field of the open conversation.
    composer: Composer,
    /// The server and conversation it belongs to.
    composing: Option<(String, String)>,
    /// Unfinished messages of the other conversations.
    drafts: HashMap<(String, String), Composer>,
    /// The number of the last attached file.
    last_file: u64,
    /// Spoilers shown by clicking them.
    revealed: HashSet<String>,
    attempts: u32,
    error: Option<String>,
}

/// One server: its saved settings, chats and connection.
struct Session {
    server: Server,
    /// The logo, round and with round corners.
    logo: Option<[Picture; 2]>,
    /// Whether the user wants to be connected. Disconnecting by hand turns it off until the next start.
    wanted: bool,
    /// Whether the message of the day waits to be shown.
    motd_due: bool,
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

/// A changed notification setting; None means as on the level above.
#[derive(Debug, Clone, Copy)]
enum Rule {
    Channels(Option<Channels>),
    Private(Option<bool>),
    Sound(Option<bool>),
    Tone(Option<Tone>),
    PrivateTone(Option<Tone>),
    Cooldown(Option<u64>),
    Popup(Option<bool>),
    Taskbar(Option<bool>),
}

/// Asks before a link from the chat is opened.
struct Link {
    url: String,
    trust: bool,
}

/// A newer version, offered at the start.
struct Offer {
    release: Release,
    installing: bool,
    error: Option<String>,
}

/// An image in full size.
struct Viewer {
    url: String,
    /// None while loading.
    content: Option<Content>,
    /// Where the image was saved, or why not.
    saved: Option<String>,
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

#[derive(Debug, Clone)]
enum Message {
    AddServer,
    EditServer,
    /// A change in the window of a server.
    Form(Edit),
    ChooseLogo,
    ChooseCommands,
    Save,
    /// Closes the window without saving the changes.
    Discard,
    Cancel,
    /// Asks whether to remove the open server.
    Remove,
    ConfirmRemoval,
    /// Opens the settings of the client.
    Settings,
    Client(Client),
    /// When to show the message of the day of the open server. The second value: never on any server.
    Motd(Option<Motd>, bool),
    /// Moves to the next field, or to the one before; in the chat it completes a command.
    Tab(bool),
    /// Puts a hint into the message field.
    Complete(String),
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
    /// The result of looking for a newer version.
    Update(Option<Release>),
    InstallUpdate,
    Installed(Result<(), String>),
    /// The preview of a link came into view.
    Preview(String),
    Previewed(String, Content),
    /// Folds an image in the chat or shows it again.
    FoldImage(String),
    /// Opens an image in full size.
    View(String),
    Viewed(String, Content),
    SaveImage,
    ImageSaved(Result<PathBuf, String>),
    /// Opens the notification settings.
    Alerts(Scope),
    Rule(Rule),
    TestTone(Tone),
    /// Turns the notifications of a channel off, or back to the settings of the server.
    Mute(String),
    /// A notification was clicked (the id of the server and the conversation) or could not be shown.
    Popup(Result<(String, String), String>),
    Focus(bool),
    /// The new width of the window.
    Width(f32),
    /// Copies the text selected in the chat.
    Copy,
    /// Copies this text.
    CopyText(String),
    /// Connects the servers whose time to try again has come.
    Retry,
    Compose(Compose),
    Send,
}

impl App {
    fn new() -> (Self, Task<Message>) {
        (Self::load(servers::data_root()), Task::perform(update::check(), Message::Update))
    }

    fn load(root: PathBuf) -> Self {
        let dir = root.join("luna-native");
        let (servers, error) = servers::load(&dir);
        let mut app = Self {
            // Where src-tauri keeps them: `logs` in the folder named after the app identifier.
            luna_logs: root.join("com.diirc.app").join("logs"),
            client: servers::load_client(&dir),
            dir,
            sessions: Vec::new(),
            active: 0,
            settings: false,
            form: None,
            removing: false,
            prompt: None,
            link: None,
            trusted: servers::load_trusted(&root.join("luna-native")),
            offer: None,
            media: Media::default(),
            viewer: None,
            alerts: Alerts::load(&root.join("luna-native")),
            scope: None,
            // The window reports when it gets the focus, also at the start.
            focused: false,
            width: 1280.0,
            menu: false,
            hidden: HashSet::new(),
            folded: HashSet::new(),
            composer: Composer::default(),
            composing: None,
            drafts: HashMap::new(),
            last_file: 0,
            revealed: HashSet::new(),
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
            app.form = Some(Form::new(history::luna_folders(&app.luna_logs)));
        }
        app.select(0);
        app.keep_drafts();
        app
    }

    fn subscription(&self) -> Subscription<Message> {
        let connections = self.sessions.iter().filter_map(|session| session.connection.clone());
        let connections = connections.map(|settings| Subscription::run_with(settings, connection::connect).map(Message::Connection));
        // Also counts down on the screen, so it runs every second, but only while a server waits.
        let waiting = self.sessions.iter().any(|session| session.retry.is_some());
        let retry = waiting.then(|| iced::time::every(Duration::from_secs(1)).map(|_| Message::Retry));
        let events = iced::event::listen_with(|event, _, _| match event {
            iced::Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
            iced::Event::Window(window::Event::Opened { size, .. } | window::Event::Resized(size)) => Some(Message::Width(size.width)),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
            iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::Compose(Compose::Attach(vec![Source::File(path)]))),
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Tab), modifiers, .. }) => Some(Message::Tab(modifiers.shift())),
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Escape), .. }) => Some(Message::Cancel),
            // The message field handles Ctrl+C too, so handled events count as well.
            event => chat_text::is_copy(&event).then_some(Message::Copy),
        });
        Subscription::batch(connections.chain(retry).chain([events]))
    }

    fn history(&self, server: &Server) -> History {
        let luna = server.luna_logs.as_ref().map(|folder| self.luna_logs.join(folder));
        History::new(self.dir.join("logs").join(&server.id), luna)
    }

    fn session(&self, server: Server) -> Session {
        let mut model = Model::new(&server.nick, server.title(), self.history(&server));
        for channel in &server.channels {
            model.buffer(channel);
        }
        if let Some(channel) = server.channels.first() {
            model.open(channel);
        }
        let mut session = Session {
            server,
            logo: None,
            wanted: false,
            motd_due: false,
            model,
            connection: None,
            sender: None,
            closed: None,
            retry: None,
            failures: 0,
            connected_at: None,
        };
        session.refresh();
        session
    }

    /// Shows a server, on the conversation that was open there.
    fn select(&mut self, index: usize) {
        let previous = std::mem::replace(&mut self.active, index);
        for (i, session) in self.sessions.iter_mut().enumerate() {
            if i == previous && i != index {
                session.model.leave();
            }
            session.model.visible = i == index && self.focused;
        }
        if let Some(session) = self.sessions.get_mut(index) {
            session.model.open(&session.model.active.clone());
            self.alerts.seen(&session.server.id, &session.model.active);
        }
    }

    fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if focused {
            // Reads what came in the meantime.
            self.select(self.active);
        } else if let Some(session) = self.sessions.get_mut(self.active) {
            session.model.visible = false;
            // The divider marks what comes from now on.
            let active = session.model.active.clone();
            session.model.buffer(&active).fresh = 0;
        }
    }

    fn set_rules(&mut self, scope: &Scope, rules: Rules) {
        self.error = self.alerts.set(scope, rules).err().map(|error| format!("{}: {error}", t("Notification settings not saved", "Nie zapisano ustawień powiadomień")));
    }

    /// Notifies about a message, when the settings say so.
    fn notify(&mut self, index: usize, alert: &Alert) -> Task<Message> {
        let id = self.sessions[index].server.id.clone();
        let signal = self.alerts.incoming(&id, alert, Instant::now(), view::popup_text);
        if let Some(tone) = signal.tone {
            tone::play(tone, &self.dir);
        }
        let attention = if signal.taskbar && !self.focused {
            window::latest().and_then(|id| window::request_user_attention(id, Some(window::UserAttention::Informational)))
        } else {
            Task::none()
        };
        let Some((title, text)) = signal.popup else { return attention };
        let (dir, chat) = (self.dir.clone(), alert.chat.clone());
        let (mut sender, receiver) = futures::channel::mpsc::channel(1);
        // Showing one can take a while, so it must not hold up the window.
        std::thread::spawn(move || {
            let tag = format!("{id}/{chat}");
            let mut clicked = sender.clone();
            if let Err(error) = popup::show(&title, &text, &tag, &dir, move || drop(clicked.try_send(Ok((id, chat))))) {
                let _ = sender.try_send(Err(error));
            }
        });
        Task::batch([attention, Task::run(receiver, Message::Popup)])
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
            other_nicks: server.other_nicks.clone(),
            password: server.password.clone(),
            username: server.username.clone(),
            real_name: server.real_name.clone(),
            startup: server.startup.clone(),
            channels: server.channels.clone(),
        });
        session.sender = None;
        session.closed = None;
        session.retry = None;
        session.wanted = true;
        session.model.connecting();
    }

    /// Asks a server for the names of the people on its channels, when it shows more than nicks.
    fn ask_names(&mut self, index: usize, channel: Option<&str>) {
        let session = &mut self.sessions[index];
        let Some(sender) = &session.sender else { return };
        if session.server.names.unwrap_or(self.client.names) == Names::Nick {
            return;
        }
        let channels = channel.map_or_else(|| session.server.channels.clone(), |channel| vec![channel.to_string()]);
        for channel in channels {
            if sender.send(Command::WHO(Some(channel.clone()), None)).is_ok() {
                session.model.asks_about(&channel);
            }
        }
    }

    fn shows_motd(&self, index: usize) -> bool {
        let Session { server, model, .. } = &self.sessions[index];
        if model.motd.is_empty() || self.client.motd == Motd::Never {
            return false;
        }
        match server.motd.unwrap_or(self.client.motd) {
            Motd::Always => true,
            Motd::Never => false,
            Motd::Changed => server.motd_seen != Some(model.motd_fingerprint()),
        }
    }

    fn set_client(&mut self, client: Client) {
        let names_changed = client.names != self.client.names;
        self.client = client;
        self.error = servers::save_client(&self.dir, &self.client).err().map(|error| format!("{}: {error}", t("Settings not saved", "Nie zapisano ustawień")));
        for index in (0..self.sessions.len()).filter(|_| names_changed) {
            self.ask_names(index, None);
        }
    }

    fn save_servers(&mut self) {
        let servers: Vec<Server> = self.sessions.iter().map(|session| session.server.clone()).collect();
        self.error = servers::save(&self.dir, &servers).err().map(|error| format!("{}: {error}", t("Servers not saved", "Nie zapisano serwerów")));
    }

    /// Whether a window covers the chat.
    fn is_covered(&self) -> bool {
        let session = self.sessions.get(self.active);
        self.form.is_some()
            || self.removing
            || self.settings
            || self.prompt.is_some()
            || self.link.is_some()
            || self.scope.is_some()
            || self.viewer.is_some()
            || self.offer.is_some()
            || session.is_some_and(|session| session.motd_due)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.keep_drafts();
        task
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        let automatic = matches!(message, Message::Connection(_) | Message::Retry | Message::Tab(_) | Message::Focus(_) | Message::Width(_) | Message::Preview(_) | Message::Previewed(..) | Message::Update(_) | Message::Compose(Compose::Thumbnail(..) | Compose::Sent(..) | Compose::ForgetError));
        if !automatic && !matches!(message, Message::Menu) {
            self.menu = false;
        }
        match message {
            Message::AddServer => self.form = Some(Form::new(history::luna_folders(&self.luna_logs))),
            Message::EditServer => {
                let server = self.sessions[self.active].server.clone();
                let rules = self.alerts.own(&Scope::Server(server.id.clone()));
                self.form = Some(Form::edit_server(server, rules, history::luna_folders(&self.luna_logs)));
            }
            Message::Form(edit) => {
                if let Some(form) = &mut self.form {
                    form.apply(edit);
                }
            }
            Message::ChooseLogo => {
                let file = choose_file(t("Images", "Obrazy"), &["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"]);
                return Task::perform(file, |path| Message::Form(Edit::Logo(path)));
            }
            Message::ChooseCommands => return Task::perform(choose_file("JSON", &["json"]), |path| Message::Form(Edit::Commands(path))),
            Message::Save => return self.submit_form(),
            Message::Discard => self.form = None,
            Message::Cancel => {
                if !self.is_covered() && self.composer.close() {
                    return Task::none();
                }
                if let Some(form) = &mut self.form {
                    if self.sessions.is_empty() {
                        return Task::none();
                    }
                    if form.is_changed() {
                        form.closing = !form.closing;
                    } else {
                        self.form = None;
                    }
                    return Task::none();
                }
                let above_motd = self.removing || self.settings || self.prompt.is_some() || self.link.is_some() || self.scope.is_some() || self.viewer.is_some();
                if !above_motd && self.close_motd() {
                    return Task::none();
                }
                self.removing = false;
                self.settings = false;
                self.prompt = None;
                self.link = None;
                self.scope = None;
                self.viewer = None;
                self.offer = self.offer.take().filter(|offer| offer.installing);
            }
            Message::Remove => self.removing = !self.sessions.is_empty(),
            Message::ConfirmRemoval => {
                self.removing = false;
                self.sessions.remove(self.active);
                self.select(0);
                self.save_servers();
                if self.sessions.is_empty() {
                    return self.update(Message::AddServer);
                }
            }
            Message::Settings => self.settings = true,
            Message::Client(client) => self.set_client(client),
            Message::Motd(motd, nowhere) => {
                self.sessions[self.active].server.motd = motd;
                if nowhere {
                    self.set_client(Client { motd: Motd::Never, ..self.client.clone() });
                }
                self.save_servers();
            }
            Message::Tab(back) => {
                if self.is_covered() {
                    return if back { operation::focus_previous() } else { operation::focus_next() };
                }
                if let Some(emoji) = self.composer.suggestion() {
                    return self.compose(Compose::Complete(emoji));
                }
                let draft = self.composer.text();
                let hints = self.sessions.get(self.active).map(|session| commands::hints(&draft, &session.server.commands));
                if let Some((hint, _)) = hints.into_iter().flatten().next() {
                    return self.update(Message::Complete(hint));
                }
            }
            Message::Complete(hint) => {
                self.composer.set_text(&hint);
                return operation::focus(INPUT_ID);
            }
            Message::Connect => {
                self.sessions[self.active].failures = 0;
                self.connect(self.active);
            }
            Message::Disconnect => {
                let session = &mut self.sessions[self.active];
                session.wanted = false;
                session.retry = None;
                match session.sender.take() {
                    // The server answers by closing the connection, which arrives as `Closed`.
                    Some(sender) if sender.send_quit("").is_ok() => {}
                    _ => session.connection = None,
                }
            }
            Message::Connection(update) => return self.connection_event(update),
            Message::Open(index, name) => {
                self.select(index);
                self.sessions[index].model.open(&name);
                self.alerts.seen(&self.sessions[index].server.id, &name);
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
            Message::Link(url) if url.starts_with(view::SPOILER) => {
                if !self.revealed.remove(&url) {
                    self.revealed.insert(url);
                }
            }
            Message::Link(url) => {
                self.viewer = None;
                self.link = Some(Link { trust: false, url });
                if self.link.as_ref().is_some_and(|link| self.trusted.contains(&link::host(&link.url))) {
                    self.open_link();
                }
            }
            Message::Update(release) => self.offer = release.map(|release| Offer { release, installing: false, error: None }),
            Message::InstallUpdate => {
                if let Some(offer) = self.offer.as_mut().filter(|offer| !offer.installing) {
                    offer.installing = true;
                    offer.error = None;
                    return Task::perform(update::install(offer.release.clone()), Message::Installed);
                }
            }
            Message::Installed(Ok(())) => return iced::exit(),
            Message::Installed(Err(error)) => {
                if let Some(offer) = &mut self.offer {
                    offer.installing = false;
                    offer.error = Some(error);
                }
            }
            Message::Preview(url) => {
                if self.media.show(&url) {
                    return window::latest().and_then(window::scale_factor).then(move |scale| {
                        let source = url.clone();
                        let load = media::load(url.clone(), media::PREVIEW, scale);
                        Task::perform(load, move |content| Message::Previewed(source.clone(), content))
                    });
                }
            }
            Message::Previewed(url, content) => self.media.loaded(url, content),
            Message::FoldImage(url) => {
                if !self.media.folded.remove(&url) {
                    self.media.folded.insert(url);
                }
            }
            Message::View(url) => {
                self.viewer = Some(Viewer { url: url.clone(), content: None, saved: None });
                let screen = window::latest().and_then(|id| window::size(id).then(move |size| window::scale_factor(id).map(move |scale| (size, scale))));
                return screen.then(move |(size, scale)| {
                    let source = url.clone();
                    let room = Size::new((size.width - 32.0).max(1.0), (size.height - 100.0).max(1.0));
                    Task::perform(media::load(url.clone(), room, scale), move |content| Message::Viewed(source.clone(), content))
                });
            }
            Message::Viewed(url, content) => {
                if let Some(viewer) = self.viewer.as_mut().filter(|viewer| viewer.url == url) {
                    viewer.content = Some(content);
                }
            }
            Message::SaveImage => {
                if let Some(viewer) = &self.viewer {
                    let folder = dirs::download_dir().unwrap_or_else(|| self.dir.clone());
                    return Task::perform(media::save(viewer.url.clone(), folder), Message::ImageSaved);
                }
            }
            Message::ImageSaved(result) => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.saved = Some(match result {
                        Ok(path) => format!("{} {}", t("Saved as", "Zapisano jako"), path.display()),
                        Err(error) => format!("{}: {error}", t("Image not saved", "Nie zapisano obrazu")),
                    });
                }
            }
            Message::Alerts(scope) => self.scope = Some(scope),
            Message::Rule(rule) => {
                if let Some(form) = &mut self.form {
                    rule.apply(&mut form.draft.rules);
                } else if let Some(scope) = self.scope.clone() {
                    let mut rules = self.alerts.own(&scope);
                    rule.apply(&mut rules);
                    self.set_rules(&scope, rules);
                }
            }
            Message::TestTone(tone) => tone::play(tone, &self.dir),
            Message::Mute(name) => {
                let scope = Scope::Chat(self.sessions[self.active].server.id.clone(), name);
                let muted = self.alerts.effective(&scope).channels == Some(Channels::Off);
                // When the server is muted, only an own setting brings the channel back.
                let mut rules = Rules { channels: (!muted).then_some(Channels::Off), ..self.alerts.own(&scope) };
                if muted && scope.above().is_some_and(|above| self.alerts.effective(&above).channels == Some(Channels::Off)) {
                    rules.channels = Some(Channels::Mentions);
                }
                self.set_rules(&scope, rules);
            }
            Message::Popup(Ok((id, chat))) => {
                let found = self.sessions.iter().position(|session| session.server.id == id);
                // The channel may have been left since.
                let Some(index) = found.filter(|index| !is_channel(&chat) || self.sessions[*index].model.buffers.contains_key(&chat.to_lowercase())) else {
                    return Task::none();
                };
                let raise = window::latest().and_then(|id| Task::batch([window::minimize(id, false), window::gain_focus(id)]));
                return Task::batch([raise, self.update(Message::Open(index, chat))]);
            }
            Message::Popup(Err(error)) => {
                self.error = Some(format!("{}: {error}", t("Notification not shown", "Nie pokazano powiadomienia")));
            }
            Message::Focus(focused) => self.focus(focused),
            Message::Width(width) => self.width = width,
            Message::TrustLink(trust) => {
                if let Some(link) = &mut self.link {
                    link.trust = trust;
                }
            }
            Message::OpenLink => self.open_link(),
            Message::CopyLink => {
                let link = self.link.take().map(|link| link.url);
                if let Some(link) = link.or_else(|| self.viewer.as_ref().map(|viewer| viewer.url.clone())) {
                    return clipboard::write(link);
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
            Message::CopyText(text) => return clipboard::write(text),
            // A file can be dropped on an open window.
            Message::Compose(Compose::Attach(_)) if self.is_covered() => {}
            Message::Compose(action) => return self.compose(action),
            Message::Send => {
                self.send();
                return self.forget_error();
            }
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
                self.media.retry();
                if index == self.active && !self.is_covered() {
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
                let listed = match &message.command {
                    Command::Response(Response::RPL_ENDOFNAMES, args) => args.get(1).cloned(),
                    _ => None,
                };
                let has_motd = matches!(message.command, Command::Response(Response::RPL_ENDOFMOTD, _));
                session.model.receive(*message);
                let alert = session.model.alert.take();
                if changed {
                    self.save_servers();
                }
                if listed.is_some() {
                    self.ask_names(index, listed.as_deref());
                }
                if has_motd {
                    self.sessions[index].motd_due = self.shows_motd(index);
                }
                if let Some(alert) = alert {
                    return self.notify(index, &alert);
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
                if session.wanted && session.server.reconnect {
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

    /// The message of the day was read. Returns whether it was open.
    fn close_motd(&mut self) -> bool {
        let Some(session) = self.sessions.get_mut(self.active).filter(|session| session.motd_due) else { return false };
        session.motd_due = false;
        session.server.motd_seen = Some(session.model.motd_fingerprint());
        self.save_servers();
        true
    }

    fn submit_form(&mut self) -> Task<Message> {
        let Some(form) = &mut self.form else { return Task::none() };
        let Some(Draft { server: mut new, rules, no_motd, .. }) = form.finish() else { return Task::none() };
        self.form = None;
        self.set_rules(&Scope::Server(new.id.clone()), rules);
        let mut problem = self.error.take();
        if no_motd {
            self.set_client(Client { motd: Motd::Never, ..self.client.clone() });
            problem = problem.or(self.error.take());
        }

        if let Some(index) = self.sessions.iter().position(|session| session.server.id == new.id) {
            let session = &mut self.sessions[index];
            // These may have changed while the window was open.
            new.channels = session.server.channels.clone();
            new.motd_seen = session.server.motd_seen;
            let old = std::mem::replace(&mut session.server, new);
            session.refresh();
            if session.server.luna_logs != old.luna_logs {
                let history = self.history(&self.sessions[index].server);
                self.sessions[index].model.set_history(history);
            }
            if self.sessions[index].server.names != old.names {
                self.ask_names(index, None);
            }
            // A new address or nick takes effect at once, unless the user disconnected.
            let session = &self.sessions[index];
            if session.wanted && (session.connection.is_none() || !session.server.same_connection(&old)) {
                self.connect(index);
            }
            self.select(index);
        } else {
            self.sessions.push(self.session(new));
            self.select(self.sessions.len() - 1);
            self.connect(self.active);
        }
        self.save_servers();
        self.error = problem.or(self.error.take());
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
    /// Sends the message, and then the addresses of the attached files.
    fn send(&mut self) {
        if self.composer.is_sending() {
            return self.composer.fail(t("Files are still being sent...", "Wysyłanie plików..."));
        }
        let text = self.composer.text().trim().replace('\n', &NEWLINE.to_string());
        if !text.is_empty() {
            if !self.send_text(&text) {
                return;
            }
            self.composer.clear_text();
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
        let Some(Session { server, model, wanted, sender: Some(sender), .. }) = self.sessions.get_mut(self.active) else { return false };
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
            "" if in_chat => split_message(rest, model.room(&active)).into_iter().try_for_each(|part| {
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
                None => { model.note(&active, t("Usage: /msg NICK TEXT", "Użycie: /msg NICK TEKST").into()); return false; }
            },
            // Leaving on purpose, so Luna must not connect again.
            "quit" => {
                *wanted = false;
                sender.send_quit(rest)
            }
            "part" if rest.is_empty() && is_channel(&active) => sender.send_part(&active),
            "" => { model.note(SERVER, t("Open a channel to write, or type /join #channel", "Otwórz kanał, żeby pisać, albo wpisz /join #kanał").into()); return false; }
            // Everything else (/join, /nick, /mode, ...) goes to the server as a raw command.
            command => match format!("{} {rest}\r\n", command.to_uppercase()).parse::<irc::proto::Message>() {
                Ok(message) => sender.send(message),
                Err(error) => { model.note(&active, format!("{}: {error}", t("Invalid command", "Nieprawidłowa komenda"))); return false; }
            },
        };
        match result {
            Ok(()) => true,
            Err(error) => {
                model.note(&active, format!("{}: {error}", t("Not sent", "Nie wysłano")));
                false
            }
        }
    }
}

impl Session {
    /// Takes over what the settings of the server say about how things look.
    fn refresh(&mut self) {
        let Self { server, model, .. } = self;
        model.znc_times = server.znc_times;
        model.buffer(SERVER).name = server.title().to_string();
        self.logo = server.logo.as_ref().and_then(|logo| Some([media::logo(logo, 48.0, 24.0)?, media::logo(logo, 48.0, 16.0)?]));
    }
}

impl Rule {
    fn apply(self, rules: &mut Rules) {
        match self {
            Self::Channels(value) => rules.channels = value,
            Self::Private(value) => rules.private = value,
            Self::Sound(value) => rules.sound = value,
            Self::Tone(value) => rules.tone = value,
            Self::PrivateTone(value) => rules.private_tone = value,
            Self::Cooldown(value) => rules.cooldown = value,
            Self::Popup(value) => rules.popup = value,
            Self::Taskbar(value) => rules.taskbar = value,
        }
    }
}

/// Lets the user choose a file in the window of the system.
async fn choose_file(kind: &'static str, endings: &'static [&'static str]) -> Option<PathBuf> {
    let file = rfd::AsyncFileDialog::new().add_filter(kind, endings).pick_file().await;
    file.map(|file| file.path().to_path_buf())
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
    fn every_conversation_keeps_its_own_unfinished_message() {
        let root = std::env::temp_dir().join(format!("luna-drafts-{}", servers::new_id()));
        let server = r##"[{"id":"s","host":"h","port":1,"tls":false,"nick":"me","connect":false,"channels":["#a","#b"]}]"##;
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        std::fs::write(root.join("luna-native/servers.json"), server).unwrap();
        let mut app = App::load(root.clone());
        let open = |app: &mut App, name: &str| {
            let _ = app.update(Message::Open(0, name.into()));
        };
        open(&mut app, "#a");
        let _ = app.update(Message::Compose(Compose::Format(markdown::Format::Wrap("**"))));
        open(&mut app, "#b");
        assert_eq!(app.composer.text(), "");
        let _ = app.update(Message::Send);
        open(&mut app, "#A");
        assert_eq!((app.composer.text().as_str(), app.composer.selected()), ("**text**", 2..6));
        let _ = app.update(Message::Send);
        assert_eq!(app.composer.text(), "**text**", "not lost while disconnected");

        // Lines of one message travel together and come apart again, also from the history.
        let model = &mut app.sessions[0].model;
        model.sent("#b", "raz\u{85}dwa");
        assert_eq!(model.buffers["#b"].lines[0].text, "raz\ndwa");
        assert_eq!(App::load(root.clone()).sessions[0].model.buffers["#b"].lines[0].text, "raz\ndwa");
        std::fs::remove_dir_all(root).unwrap();
    }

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
        assert!(app.sessions[0].retry.is_none() && !app.sessions[0].wanted);
        assert!(app.sessions[0].server.connect, "the next start connects again");
        let _ = app.update(Message::Connect);
        app.sessions[0].server.reconnect = false;
        assert_eq!(lose(&mut app), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_clicked_notification_opens_its_conversation_and_channels_can_be_muted() {
        let root = std::env::temp_dir().join(format!("luna-app-{}", servers::new_id()));
        let servers = r##"[{"id":"a","host":"h","port":1,"tls":false,"nick":"me","connect":false},{"id":"b","host":"h","port":1,"tls":false,"nick":"me","connect":false}]"##;
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        std::fs::write(root.join("luna-native/servers.json"), servers).unwrap();
        let mut app = App::load(root.clone());
        let on_screen = |app: &App| (app.active, app.sessions[app.active].model.active.clone());
        let click = |app: &mut App, id: &str, chat: &str| drop(app.update(Message::Popup(Ok((id.into(), chat.into())))));

        click(&mut app, "b", "Ala");
        assert_eq!(on_screen(&app), (1, "ala".into()));
        click(&mut app, "b", "#left");
        click(&mut app, "removed", "ala");
        assert_eq!(on_screen(&app), (1, "ala".into()), "what is gone stays closed");

        // The open conversation counts as read only while the window is in use.
        let unread = |app: &mut App| {
            app.sessions[1].model.receive(":ala!u@h PRIVMSG me :hi\r\n".parse().unwrap());
            (app.sessions[1].model.alert.take().is_some(), app.sessions[1].model.buffers["ala"].unread)
        };
        let _ = app.update(Message::Focus(true));
        assert_eq!(unread(&mut app), (false, 0));
        let _ = app.update(Message::Focus(false));
        assert_eq!(unread(&mut app), (true, 1));
        let _ = app.update(Message::Focus(true));
        assert_eq!(app.sessions[1].model.buffers["ala"].unread, 0);

        let chat = Scope::Chat("b".into(), "#x".into());
        let mode = |app: &mut App| {
            let _ = app.update(Message::Mute("#x".into()));
            app.alerts.own(&chat).channels
        };
        assert_eq!(mode(&mut app), Some(Channels::Off));
        assert_eq!(mode(&mut app), None, "back to the settings of the server");
        app.alerts.set(&Scope::Server("b".into()), Rules { channels: Some(Channels::Off), ..Rules::default() }).unwrap();
        assert_eq!(mode(&mut app), Some(Channels::Mentions), "on a muted server");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_window_of_a_server_saves_its_settings() {
        let root = std::env::temp_dir().join(format!("luna-app-{}", servers::new_id()));
        let mut app = App::load(root.clone());
        let enter = |app: &mut App, field, value: &str| drop(app.update(Message::Form(Edit::Text(field, value.into()))));
        assert!(app.form.is_some(), "without a server there is only this window");
        let _ = app.update(Message::Cancel);
        assert!(app.form.is_some());
        enter(&mut app, form::Text::Name, "Dom");
        let _ = app.update(Message::Rule(Rule::Channels(Some(Channels::All))));
        let _ = app.update(Message::Save);
        assert!(app.form.is_none() && app.sessions[0].wanted);
        assert_eq!(app.sessions[0].model.buffers[SERVER].name, "Dom");

        // Changes ask before they are lost, and only what matters to the connection makes a new one.
        let attempt = |app: &App| app.sessions[0].connection.as_ref().unwrap().attempt;
        let first = attempt(&app);
        app.sessions[0].server.channels.push("#a".into());
        let _ = app.update(Message::EditServer);
        assert_eq!(app.form.as_ref().unwrap().draft.rules.channels, Some(Channels::All));
        enter(&mut app, form::Text::Name, "Praca");
        let _ = app.update(Message::Form(Edit::Motd(None, true)));
        let _ = app.update(Message::Cancel);
        assert!(app.form.as_ref().unwrap().closing);
        app.sessions[0].server.channels.push("#b".into());
        let _ = app.update(Message::Save);
        assert_eq!((attempt(&app), app.client.motd), (first, Motd::Never));
        let _ = app.update(Message::EditServer);
        enter(&mut app, form::Text::Nick, "ala");
        let _ = app.update(Message::Save);
        assert_ne!(attempt(&app), first);

        let again = App::load(root.clone());
        let server = &again.sessions[0].server;
        assert_eq!((server.title(), server.nick.as_str(), server.channels.len(), again.client.motd), ("Praca", "ala", 2, Motd::Never));
        assert_eq!(again.alerts.own(&Scope::Server(server.id.clone())).channels, Some(Channels::All));

        let _ = app.update(Message::Remove);
        let _ = app.update(Message::ConfirmRemoval);
        assert!(app.form.is_some() && App::load(root.clone()).sessions.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_message_of_the_day_is_shown_as_the_settings_say() {
        let root = std::env::temp_dir().join(format!("luna-app-{}", servers::new_id()));
        let mut app = App::load(root.clone());
        let _ = app.update(Message::Save);
        let connect = |app: &mut App, text: &str| {
            let attempt = app.sessions[0].connection.as_ref().unwrap().attempt;
            for line in [":s 375 me :-".to_string(), format!(":s 372 me :- {text}"), ":s 376 me :End".into()] {
                let message = Box::new(format!("{line}\r\n").parse().unwrap());
                let _ = app.update(Message::Connection(Update { server_id: app.sessions[0].server.id.clone(), attempt, event: Event::Received(message) }));
            }
            let shown = app.sessions[0].motd_due;
            let _ = app.update(Message::Cancel);
            assert!(!app.sessions[0].motd_due);
            shown
        };
        assert_eq!([connect(&mut app, "a"), connect(&mut app, "a"), connect(&mut app, "b")], [true, false, true]);
        app.sessions[0].server.motd = Some(Motd::Always);
        assert!(connect(&mut app, "b"));
        app.sessions[0].server.motd = Some(Motd::Never);
        assert!(!connect(&mut app, "c"));
        app.sessions[0].server.motd = Some(Motd::Always);
        app.client.motd = Motd::Never;
        assert!(!connect(&mut app, "c"), "never on any server");
        std::fs::remove_dir_all(root).unwrap();
    }
}
