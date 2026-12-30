//! The start of the program, and `App`: everything the window knows. Where to find the rest is in `README.md`.

// No console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// For the long `json!` in `transfer`.
#![recursion_limit = "256"]

mod actions;
mod alerts;
mod bookmarks;
mod changelog;
mod channels;
mod chat_text;
mod commands;
mod composer;
mod connection;
mod dates;
mod drag;
mod emoji;
mod events;
mod extensions;
mod face;
mod features;
mod film;
mod finding;
mod form;
mod handover;
mod history;
mod ignore;
mod label;
mod link;
mod luna;
mod markdown;
mod media;
mod message;
mod model;
mod motion;
mod negotiation;
mod notes;
mod on_hover;
mod online;
mod picture;
mod popup;
mod quick;
mod raw_log;
mod reactions;
mod repaint;
mod reply;
mod search;
mod sending;
mod servers;
mod settings;
mod single;
mod tiles;
mod tone;
mod transfer;
mod update;
mod upload;
mod view;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alerts::{Alert, Alerts, Channels, Rules, Scope, Tone};
use bookmarks::Bookmark;
use commands::Action;
use composer::{Compose, Composer};
use connection::{Event, Sender, Settings, Update};
use extensions::Extensions;
use form::{Draft, Edit, Form};
use history::History;
use iced::keyboard::{self, key::Named, Key};
use iced::widget::pane_grid::Direction;
use iced::widget::{operation, scrollable};
use iced::{clipboard, window, Point, Rectangle, Size, Subscription, Task};
use irc::proto::{Command, Response};
use luna::{Luna, Shared};
use markdown::NEWLINE;
use media::{Content, Media, Picture};
use message::{Act, Message, Over, Panel, Person, Rule};
use model::{is_channel, split_message, Model, SERVER};
use servers::{Client, Colors, Motd, Server, Updates};
use tiles::Tiles;
use update::Release;
use upload::Source;
use view::t;

const INPUT_ID: &str = "message";
const PROMPT_ID: &str = "prompt";
const LINES_ID: &str = "lines";
/// Marks the first new message.
const NEW_ID: &str = "new";
/// Marks the message that was looked for.
const FOUND_ID: &str = "found";
/// Marks the person under the pointer.
const PERSON_ID: &str = "person";
/// How long the pointer rests on someone before their card opens, and how long it stays after that.
const CARD_OPENS: Duration = Duration::from_millis(150);
const CARD_CLOSES: Duration = Duration::from_millis(300);
const FOUND_TIME: Duration = Duration::from_millis(2200);
/// How many pages of older messages are searched for the one that was answered.
const MAX_PAGES: usize = 10;
/// What others see when the user chose nothing else.
const QUIT: &str = "Client disconnected";
const AWAY: &str = "Away";

/// A message that is deleted once the user confirms it.
struct Deleting {
    /// The id of the server.
    server: String,
    chat: String,
    id: String,
    text: String,
}

/// The menu of a message.
#[derive(Clone, Copy)]
struct MessageMenu {
    number: i64,
    /// Where it was opened. None until the pointer tells.
    at: Option<Point>,
    /// Whether there is more than the emoji to react with.
    full: bool,
}

/// The menu of a person.
struct Menu {
    nick: String,
    /// Where it was opened. None until the pointer tells.
    at: Option<Point>,
    /// Whether the list of channels to invite to is open.
    invites: bool,
}

/// What is known about a person, shown while the pointer is over them.
struct Card {
    person: Person,
    nick: String,
    /// The place it belongs to.
    bounds: Rectangle,
}

/// Runs the connections and downloads. Tokio alone starts a thread for every core, which takes memory for nothing.
struct Workers(tokio::runtime::Runtime);

impl iced::Executor for Workers {
    fn new() -> std::io::Result<Self> {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map(Self)
    }

    fn spawn(&self, future: impl std::future::Future<Output = ()> + Send + 'static) {
        self.0.spawn(future);
    }

    fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        let _guard = self.0.enter();
        f()
    }

    fn block_on<T>(&self, future: impl std::future::Future<Output = T>) -> T {
        self.0.block_on(future)
    }
}

const TITLE: &str = "Luna IRC";

fn main() -> iced::Result {
    let Some(only) = single::only_one(&servers::data_root().join("luna-native")) else {
        single::show_other(TITLE);
        return Ok(());
    };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let [what, old, new] = &arguments[..] {
        if what == handover::SAME_SERVER {
            let result = handover::same_server(&servers::data_root(), old, new);
            std::process::exit(result.is_err().into());
        }
    }
    let result = iced::application(App::new, App::update, App::view)
        .title(TITLE)
        .theme(view::theme)
        .settings(view::settings())
        .window(window::Settings {
            size: (1280.0, 750.0).into(),
            // As in the Tauri client.
            min_size: Some((900.0, 600.0).into()),
            icon: window::icon::from_rgba(include_bytes!("../assets/icon-64.rgba").to_vec(), 64, 64).ok(),
            ..Default::default()
        })
        .exit_on_close_request(false)
        .subscription(App::subscription)
        .executor::<Workers>()
        .run();
    // Only now are the connections closed, so the nick is free again.
    drop(only);
    if let Some(exe) = update::RESTART.get() {
        let _ = std::process::Command::new(exe).spawn();
    }
    result
}

struct App {
    /// Folder with the server list and the settings.
    dir: PathBuf,
    /// The history, shared with the Tauri client.
    luna_logs: PathBuf,
    sessions: Vec<Session>,
    active: usize,
    client: Client,
    /// Whether the system uses light colours.
    system_light: bool,
    /// The open settings of the client.
    settings: Option<settings::Window>,
    form: Option<Form>,
    /// Asks before the open server is removed.
    removing: bool,
    /// Asks before this channel is left.
    leaving: Option<String>,
    deleting: Option<Deleting>,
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
    /// The size of the window.
    size: Size,
    minimized: bool,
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
    /// Who was told that the user is writing (the id of the server and the conversation), and when.
    typing: Option<(String, String, Instant)>,
    /// The number of the message shown by clicking a reply to it, and since when.
    found: Option<(i64, Instant)>,
    tiles: Tiles,
    /// What is under the pointer, when that opens or keeps a card.
    over: Option<Over>,
    /// Grows with every move, so that older timers do nothing.
    moves: u64,
    card: Option<Card>,
    person_menu: Option<Menu>,
    message_menu: Option<MessageMenu>,
    /// The newest first.
    bookmarks: Vec<Bookmark>,
    /// Whether the window with the bookmarks is open.
    shows_bookmarks: bool,
    notes: notes::Notes,
    /// Whether the window with the raw log of the open server is open.
    shows_raw_log: bool,
    changelog: Option<changelog::Window>,
    search: Option<search::Window>,
    /// Whether the window with the answer to a WHOIS is open.
    whois: bool,
    /// The open tab of the window with what only Lunas do.
    features: Option<features::Tab>,
    forward: Option<features::Forward>,
    /// The open window about channels.
    channel: Option<channels::Window>,
    channel_menu: Option<channels::ChannelMenu>,
    /// The window opened with Ctrl+K.
    quick: Option<quick::Window>,
    /// What Lunas said to each other, and their pictures.
    shared: Shared,
    extensions: Extensions,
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
    /// Whether the user asked for it.
    motd_asked: bool,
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
    /// Channels the user is joining, in lowercase, with the password.
    joins: HashMap<String, Option<String>>,
    /// Channels that are not joined again after a restart.
    temporary: Vec<String>,
    /// Questions about the list of channels that are not answered yet.
    lists: usize,
    luna: Luna,
    /// The pictures of others by their lowercase nicks, and ours.
    faces: HashMap<String, Picture>,
    own_face: Option<Picture>,
    log: raw_log::RawLog,
}

/// Asks before a link from the chat is opened.
struct Link {
    url: String,
    trust: bool,
}

/// A newer version, offered at the start.
struct Offer {
    release: Box<Release>,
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
    temporary: bool,
}

impl App {
    fn new() -> (Self, Task<Message>) {
        handover::remember_program(&servers::data_root());
        let mut app = Self::load(servers::data_root());
        let extensions = app.extensions.start_all();
        let look = Task::perform(update::check(app.client.clone()), Message::Update);
        (app, Task::batch([look, extensions]))
    }

    fn load(root: PathBuf) -> Self {
        let taken = handover::take(&root);
        let dir = root.join("luna-native");
        let (servers, error) = servers::load(&dir);
        let (bookmarks, bookmarks_error) = bookmarks::load(&dir);
        let (notes, notes_error) = notes::Notes::load(&dir);
        let error = error.or(bookmarks_error).or(notes_error).or(taken.error.clone());
        let client = servers::load_client(&dir);
        let mut app = Self {
            luna_logs: root.join(handover::SHARED).join("logs"),
            system_light: client.colors == Colors::System && view::system_is_light(),
            client,
            dir,
            sessions: Vec::new(),
            active: 0,
            settings: None,
            form: None,
            removing: false,
            leaving: None,
            deleting: None,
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
            size: Size::new(1280.0, 750.0),
            minimized: false,
            menu: false,
            hidden: HashSet::new(),
            folded: HashSet::new(),
            composer: Composer::default(),
            composing: None,
            drafts: HashMap::new(),
            last_file: 0,
            revealed: HashSet::new(),
            typing: None,
            found: None,
            over: None,
            moves: 0,
            card: None,
            person_menu: None,
            channel: None,
            channel_menu: None,
            message_menu: None,
            bookmarks,
            shows_bookmarks: false,
            notes,
            shows_raw_log: false,
            tiles: Tiles::default(),
            search: None,
            changelog: None,
            whois: false,
            features: None,
            forward: None,
            quick: None,
            shared: Shared::load(&root.join("luna-native")),
            extensions: Extensions::load(&root.join("luna-native")),
            attempts: 0,
            error,
        };
        app.use_client();
        for server in servers {
            let connect = server.connect && !taken.quiet.contains(&server.id);
            app.sessions.push(app.session(server));
            if connect {
                app.connect(app.sessions.len() - 1);
            }
        }
        if app.sessions.is_empty() {
            app.form = Some(app.new_form());
        }
        app.select(0);
        app.load_tiles(&root.join("luna-native"));
        app.keep_drafts();
        app.taken(&taken);
        app
    }

    fn subscription(&self) -> Subscription<Message> {
        let connections = self.sessions.iter().filter_map(|session| session.connection.clone());
        let connections = connections.map(|settings| Subscription::run_with(settings, connection::connect).map(Message::Connection));
        // Also counts down on the screen, so it runs every second, but only while a server waits.
        let waiting = self.sessions.iter().any(|session| {
            session.retry.is_some()
                || session
                    .model
                    .tiled
                    .iter()
                    .chain([&session.model.active])
                    .any(|key| session.model.buffers.get(key).is_some_and(|buffer| buffer.has_typing()))
        });
        let retry = waiting.then(|| iced::time::every(Duration::from_secs(1)).map(|_| Message::Retry));
        let luna = self.luna_waits().then(|| iced::time::every(features::TICK).map(|_| Message::Feature(features::Do::Tick)));
        let events = iced::event::listen_with(|event, _, _| match event {
            iced::Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
            iced::Event::Window(window::Event::Opened { size, .. } | window::Event::Resized(size)) => Some(Message::Resized(size)),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
            iced::Event::Window(window::Event::CloseRequested) => Some(Message::Close),
            iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::Compose(Compose::Attach(vec![Source::File(path)]))),
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Tab), modifiers, .. }) => {
                Some(Message::Tab(modifiers.shift()))
            }
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Escape), .. }) => Some(Message::Cancel),
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, .. })
                if modifiers.command() && !modifiers.alt() && !modifiers.shift() && key.to_latin(physical_key) == Some('k') =>
            {
                Some(Message::Quick(quick::Do::Toggle))
            }
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, .. })
                if modifiers.command() && !modifiers.alt() && !modifiers.shift() && key.to_latin(physical_key) == Some('w') =>
            {
                Some(Message::Tile(tiles::Do::Close(None)))
            }
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(key), modifiers, .. })
                if modifiers == keyboard::Modifiers::ALT && toward(key).is_some() =>
            {
                toward(key).map(|direction| Message::Tile(tiles::Do::Toward(direction)))
            }
            // The message field handles Ctrl+C too, so handled events count as well.
            event => chat_text::is_copy(&event).then_some(Message::Copy),
        });
        // The search field leaves the arrows alone.
        let quick = self.quick.is_some().then(|| {
            iced::event::listen_with(|event, _, _| match event {
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowDown), .. }) => {
                    Some(Message::Quick(quick::Do::Move(true)))
                }
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowUp), .. }) => {
                    Some(Message::Quick(quick::Do::Move(false)))
                }
                _ => None,
            })
        });
        let arrows = (self.search.is_some() && self.quick.is_none()).then(|| {
            iced::event::listen_with(|event, _, _| match event {
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowDown), .. }) => {
                    Some(Message::Search(search::Do::Move(true)))
                }
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowUp), .. }) => {
                    Some(Message::Search(search::Do::Move(false)))
                }
                _ => None,
            })
        });
        Subscription::batch(connections.chain(retry).chain(luna).chain([events]).chain(arrows).chain(quick))
    }

    fn history(&self, server: &Server) -> History {
        let folder = server.luna_logs.as_ref().unwrap_or(&server.id);
        History::new(self.dir.join("logs").join(&server.id), self.luna_logs.join(folder))
    }

    fn session(&self, server: Server) -> Session {
        let history = self.history(&server);
        // Tried again at the next start; until then both places are read.
        let _ = history.adopt();
        let mut model = Model::new(&server.nick, server.title(), history);
        for channel in &server.channels {
            model.buffer(channel);
        }
        for nick in &server.private {
            model.buffer(nick);
        }
        if let Some(channel) = server.channels.first() {
            model.open(channel);
        }
        let mut session = Session {
            server,
            logo: None,
            wanted: false,
            motd_due: false,
            motd_asked: false,
            model,
            connection: None,
            sender: None,
            closed: None,
            retry: None,
            failures: 0,
            connected_at: None,
            joins: HashMap::new(),
            temporary: Vec::new(),
            lists: 0,
            luna: Luna::default(),
            faces: HashMap::new(),
            own_face: None,
            log: raw_log::RawLog::default(),
        };
        session.refresh();
        session.show_faces(&self.client, &self.shared);
        session.model.set_lists(self.client.marked_words(), &self.client.ignored);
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
        film::PLAYS.store(focused, std::sync::atomic::Ordering::Relaxed);
        if focused {
            // Reads what came in the meantime.
            self.select(self.active);
            for (_, tile) in self.tiles.grid.iter() {
                self.alerts.seen(&tile.place.0, &tile.place.1);
            }
        } else if let Some(session) = self.sessions.get_mut(self.active) {
            session.model.visible = false;
            // The divider marks what comes from now on.
            let active = session.model.active.clone();
            session.model.buffer(&active).fresh = 0;
        }
        for session in self.sessions.iter_mut().filter(|_| !focused) {
            let model = &mut session.model;
            for (_, buffer) in model.buffers.iter_mut().filter(|(key, _)| model.tiled.contains(*key)) {
                buffer.fresh = 0;
            }
        }
    }

    fn set_rules(&mut self, scope: &Scope, rules: Rules) {
        self.error = self
            .alerts
            .set(scope, rules)
            .err()
            .map(|error| format!("{}: {error}", t("Notification settings not saved", "Nie zapisano ustawień powiadomień")));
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
        if client.colors == Colors::System && self.client.colors != Colors::System {
            self.system_light = view::system_is_light();
        }
        let source = |client: &Client| (client.channel, client.custom_update_url.clone(), client.custom_update_key.clone());
        let is_switched = source(&client) != source(&self.client);
        self.client = client;
        if is_switched {
            self.client.channel_switched = true;
            if let Some(window) = &mut self.settings {
                window.looking = settings::Looking::No;
            }
        }
        self.use_client();
        self.error = servers::save_client(&self.dir, &self.client)
            .err()
            .map(|error| format!("{}: {error}", t("Settings not saved", "Nie zapisano ustawień")));
        for index in (0..self.sessions.len()).filter(|_| names_changed) {
            self.ask_names(index, None);
        }
    }

    /// The number of the message that comes next in the open conversation.
    fn next_number(&self) -> i64 {
        let model = &self.sessions[self.active].model;
        let buffer = &model.buffers[&model.active];
        buffer.first + buffer.lines.len() as i64
    }

    fn save_bookmarks(&mut self) {
        self.error = bookmarks::save(&self.dir, &self.bookmarks)
            .err()
            .map(|error| format!("{}: {error}", t("Bookmarks not saved", "Nie zapisano zakładek")));
    }

    fn save_servers(&mut self) {
        let servers: Vec<Server> = self.sessions.iter().map(|session| session.server.clone()).collect();
        self.error =
            servers::save(&self.dir, &servers).err().map(|error| format!("{}: {error}", t("Servers not saved", "Nie zapisano serwerów")));
    }

    /// Whether a window covers the chat.
    fn is_covered(&self) -> bool {
        self.has_window() || self.sessions.get(self.active).is_some_and(|session| session.motd_due)
    }

    /// Whether a window other than the message of the day is open.
    fn has_window(&self) -> bool {
        self.form.is_some()
            || self.removing
            || self.leaving.is_some()
            || self.deleting.is_some()
            || self.settings.is_some()
            || self.prompt.is_some()
            || self.channel.is_some()
            || self.link.is_some()
            || self.scope.is_some()
            || self.viewer.is_some()
            || self.whois
            || self.shows_bookmarks
            || self.notes.window.is_some()
            || self.shows_raw_log
            || self.changelog.is_some()
            || self.features.is_some()
            || self.forward.is_some()
            || self.quick.is_some()
            || !self.extensions.dialogs.is_empty()
            || self.offer.is_some()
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

/// Lets the user choose a file in the window of the system.
async fn choose_file(kind: &'static str, endings: &'static [&'static str]) -> Option<PathBuf> {
    let file = rfd::AsyncFileDialog::new().add_filter(kind, endings).pick_file().await;
    file.map(|file| file.path().to_path_buf())
}

fn or<'a>(text: &'a str, other: &'a str) -> &'a str {
    if text.is_empty() {
        other
    } else {
        text
    }
}

/// Where an arrow points.
fn toward(key: Named) -> Option<Direction> {
    Some(match key {
        Named::ArrowUp => Direction::Up,
        Named::ArrowDown => Direction::Down,
        Named::ArrowLeft => Direction::Left,
        Named::ArrowRight => Direction::Right,
        _ => return None,
    })
}

/// Scrolls the chat to a marked line, when there is one. `place` is 0 for the top and 0.5 for the middle.
fn show_mark(id: &'static str, place: f32) -> Task<Message> {
    iced::advanced::widget::operate(repaint::Find::new(LINES_ID, id, place))
        .then(|offset| operation::scroll_to(LINES_ID, scrollable::AbsoluteOffset { x: None, y: Some(offset) }))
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
    fn the_quick_window_opens_what_was_chosen() {
        let root = std::env::temp_dir().join(format!("luna-quick-{}", servers::new_id()));
        let servers = r##"[{"id":"s","host":"h","port":1,"nick":"me","connect":false,"channels":["#a","#b"],"private":["Ola"]},{"id":"t","host":"other","port":1,"nick":"me","connect":false}]"##;
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        std::fs::write(root.join("luna-native/servers.json"), servers).unwrap();
        let mut app = App::load(root.clone());
        let list = [":me!u@h JOIN #a", ":s 353 me = #a :me @Tomek ola"];
        list.iter().for_each(|line| app.sessions[0].model.receive(format!("{line}\r\n").parse().unwrap()));
        let quick =
            |app: &mut App, actions: &[quick::Do]| actions.iter().for_each(|action| drop(app.update(Message::Quick(action.clone()))));
        use quick::Do;

        quick(&mut app, &[Do::Toggle]);
        let labels: Vec<_> = app.quick_entries().into_iter().map(|entry| entry.label).collect();
        assert_eq!(labels[..6], ["#a", "#b", "Ola", "Tomek", "h", "other"], "nobody twice, and not the user");
        quick(&mut app, &[Do::Move(false), Do::Move(true), Do::Submit]);
        assert_eq!((app.sessions[0].model.active.as_str(), app.quick.is_some()), ("#b", false));
        quick(&mut app, &[Do::Toggle, Do::Input("tom".into()), Do::Submit]);
        assert_eq!(app.sessions[0].model.active, "tomek");
        quick(&mut app, &[Do::Toggle, Do::Input("nothing".into()), Do::Submit]);
        assert!(app.quick.is_some(), "nothing to open");
        let _ = app.update(Message::Cancel);
        assert!(app.quick.is_none());
        app.sessions[0].model.sent("#a", "Mój kot śpi");
        app.sessions[0].model.sent("Ola", "a mój\nkot nie");
        app.sessions[0].model.sent("#b", "pies");
        let session = &app.sessions[0];
        let chats = ["#a", "#b", "Ola"].map(String::from).to_vec();
        let found =
            quick::find_messages(&app.history(&session.server), "s", chats, &search::Query::new("KOT", Default::default()), &[]).unwrap();
        assert_eq!(found.len(), 2);
        quick(&mut app, &[Do::Toggle, Do::Input("kot".into()), Do::Found("ko".into(), Ok(Vec::new()))]);
        assert!(app.quick.as_ref().unwrap().messages.is_none(), "an answer for an older text");
        quick(&mut app, &[Do::Found("kot".into(), Ok(found.into_iter().filter(|mark| mark.chat == "#a").collect())), Do::Submit]);
        assert_eq!((app.sessions[0].model.active.as_str(), app.found.is_some(), app.quick.is_some()), ("#a", true, false));
        quick(&mut app, &[Do::Toggle, Do::Input("other".into()), Do::Submit]);
        assert_eq!(app.active, 1);
        let _ = app.update(Message::Bookmarks);
        quick(&mut app, &[Do::Toggle]);
        assert!(app.quick.is_none(), "not above another window");
        std::fs::remove_dir_all(root).unwrap();
    }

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
    fn a_new_server_cannot_go_on_with_the_history_of_another_one() {
        let root = std::env::temp_dir().join(format!("luna-histories-{}", servers::new_id()));
        let servers =
            r#"[{"id":"s","host":"h","port":1,"connect":false},{"id":"t","host":"h","port":2,"connect":false,"luna_logs":"old"}]"#;
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        std::fs::write(root.join("luna-native/servers.json"), servers).unwrap();
        for id in ["s", "old", "removed"] {
            let folder = root.join(handover::SHARED).join("logs").join(id);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("#{id}.log")), "").unwrap();
        }
        let mut app = App::load(root.clone());
        let offered = |form: &Form| form.folders.iter().map(|folder| folder.id.clone()).collect::<Vec<_>>();
        assert_eq!(offered(&app.new_form()), ["removed"]);
        for (server, expected) in [(0, &["removed"][..]), (1, &["old", "removed"])] {
            app.active = server;
            let _ = app.update(Message::EditServer);
            assert_eq!(offered(app.form.as_ref().unwrap()), expected);
        }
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
            let _ = app.update(Message::Connection(vec![Update { server_id: "s".into(), attempt, event: Event::Closed("lost".into()) }]));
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
        app.sessions[0].connected_at = Instant::now().checked_sub(online::STABLE);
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
                let _ = app.update(Message::Connection(vec![Update {
                    server_id: app.sessions[0].server.id.clone(),
                    attempt,
                    event: Event::Received(message),
                }]));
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

    #[test]
    fn bookmarks_survive_a_restart_and_reopen_a_closed_conversation() {
        let root = std::env::temp_dir().join(format!("luna-bookmarks-{}", servers::new_id()));
        let list = r##"[{"id":"s","host":"h","port":1,"tls":false,"nick":"me","connect":false,"channels":[]},{"id":"t","host":"h","port":1,"tls":false,"nick":"me","connect":false,"channels":["#a"]}]"##;
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        std::fs::write(root.join("luna-native/servers.json"), list).unwrap();
        let mut app = App::load(root.clone());
        app.sessions[1].model.receive(":ala!a@h PRIVMSG #a :keep this\r\n".parse().unwrap());
        let _ = app.update(Message::Open(1, "#a".into()));
        let _ = app.update(Message::Bookmark(app.sessions[1].model.buffers["#a"].first));
        app.leave("#a");
        drop(app);

        let mut app = App::load(root.clone());
        assert_eq!(app.bookmarks.len(), 1);
        let _ = app.update(Message::Open(0, model::SERVER.into()));
        let _ = app.update(Message::Bookmarks);
        let _ = app.update(Message::GoToBookmark(0));
        assert_eq!((app.active, app.sessions[1].model.active.as_str(), app.shows_bookmarks), (1, "#a", false));
        let (number, _) = app.found.unwrap();
        assert_eq!(app.sessions[1].model.buffers["#a"].line(number).unwrap().text, "keep this");
        // The same button takes it away.
        let _ = app.update(Message::Bookmark(number));
        assert!(app.bookmarks.is_empty() && bookmarks::load(&root.join("luna-native")).0.is_empty());
        let _ = app.update(Message::GoToBookmark(0));
        std::fs::remove_dir_all(root).unwrap();
    }
}
