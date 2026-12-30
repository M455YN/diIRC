// No console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// For the long `json!` in `transfer`.
#![recursion_limit = "256"]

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
mod form;
mod handover;
mod single;
mod history;
mod ignore;
mod label;
mod link;
mod luna;
mod markdown;
mod media;
mod model;
mod negotiation;
mod picture;
mod popup;
mod quick;
mod motion;
mod repaint;
mod reactions;
mod reply;
mod search;
mod servers;
mod settings;
mod tiles;
mod tone;
mod transfer;
mod update;
mod upload;
mod view;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use bookmarks::Bookmark;
use alerts::{Alert, Alerts, Channels, Rules, Scope, Tone};
use connection::{Event, Settings, Update};
use commands::Action;
use composer::{Compose, Composer};
use extensions::Extensions;
use form::{Draft, Edit, Form};
use history::History;
use luna::{Luna, Shared};
use iced::keyboard::{self, key::Named, Key};
use iced::widget::{operation, scrollable};
use iced::widget::pane_grid::Direction;
use iced::{clipboard, window, Point, Rectangle, Size, Subscription, Task};
use irc::client::Sender;
use irc::proto::{Command, Response};
use markdown::NEWLINE;
use media::{Content, Media, Picture};
use model::{is_channel, split_message, Model, SERVER};
use tiles::Tiles;
use servers::{Client, Colors, Motd, Server, Updates};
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
/// How often others are told that the user is still writing.
const TYPING_PAUSE: Duration = Duration::from_secs(3);
/// What others see when the user chose nothing else.
const QUIT: &str = "Client disconnected";
const AWAY: &str = "Away";
/// Longer texts are split: those of `/msg` and of the commands of a server.
const MAX_MESSAGE_BYTES: usize = 400;
/// Seconds before each attempt to reconnect; the last one repeats.
const RETRY_DELAYS: [u64; 6] = [5, 15, 30, 60, 120, 300];
/// A connection that held this long forgives the earlier failures. Without it, a server that accepts
/// and then kicks us would see a new connection every few seconds.
const STABLE: Duration = Duration::from_secs(60);

/// A place in the window that shows a person.
#[derive(Debug, Clone, PartialEq)]
enum Person {
    /// On the list of users.
    Member(String),
    /// The picture and the name next to the message with this number.
    Avatar(i64),
    Author(i64),
    /// Above a private conversation.
    Partner,
}

#[derive(Debug, Clone, PartialEq)]
enum Over {
    Person(Person),
    Card,
}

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

/// What the menu can do with a person.
#[derive(Debug, Clone)]
enum Act {
    Whois,
    Ignore(bool),
    Invite(String),
    /// Whether we are away.
    Away(bool),
    Mode(&'static str),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Panel {
    Servers,
    Channels,
    Users,
}

#[derive(Debug, Clone)]
enum Message {
    /// The user closes the window.
    Close,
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
    Client(Box<Client>),
    /// Something else done in the window with the settings.
    Edit(settings::Edit),
    /// Whether the system uses light colours.
    SystemColors(bool),
    /// When to show the message of the day of the open server. The second value: never on any server.
    Motd(Option<Motd>, bool),
    /// Moves to the next field, or to the one before; in the chat it completes a command.
    Tab(bool),
    /// Puts a hint into the message field.
    Complete(String),
    Connect,
    Disconnect,
    /// What came at once from one server.
    Connection(Vec<Update>),
    Open(usize, String),
    /// Shows a server on the conversation that was open there.
    Select(usize),
    /// Leaves a channel or closes a private conversation.
    Leave(String),
    ConfirmLeave,
    /// Opens the prompt: true for a channel, false for a user.
    Prompt(bool),
    PromptInput(String),
    PromptTemporary(bool),
    PromptSubmit,
    Channel(channels::Do),
    Menu,
    Toggle(Panel),
    Fold(usize),
    /// Asks for the people of the open channel again.
    RefreshUsers,
    ShowOlder,
    /// The end of the chat went out of sight, or is back.
    Away(bool),
    /// Something done with the tiles, or inside of one.
    Tile(tiles::Do),
    ShowNewest,
    /// Shows the message that the one with this number answers.
    ShowAnswered(i64),
    ForgetFound,
    /// The pointer came to a person or to a card, or left it.
    Over(Over, bool),
    /// The time after such a move has passed.
    Rested(u64),
    ShowCard(Rectangle),
    PersonMenu(Person),
    MenuAt(Point),
    MenuInvites,
    CloseMenu,
    /// Opens the menu of the message with this number.
    MessageMenu(i64),
    /// Copies what is selected, or the whole message.
    CopyMessage(i64),
    /// Asks whether to delete a message.
    Delete(i64),
    ConfirmDelete,
    /// Adds a bookmark for a message or removes it.
    Bookmark(i64),
    Bookmarks,
    /// By their place in the list.
    GoToBookmark(usize),
    /// Shows a message of an open server.
    GoTo(Box<Bookmark>),
    RemoveBookmark(usize),
    Search(search::Do),
    Quick(quick::Do),
    Act(String, Act),
    /// The server had enough time to answer.
    WhoisLate,
    /// A link in the chat was clicked.
    Link(String),
    TrustLink(bool),
    OpenLink,
    CopyLink,
    /// The window with the notes of all versions.
    Changelog(changelog::Do),
    /// The result of looking for a newer version.
    Update(Option<Box<Release>>),
    InstallUpdate,
    Installed(Result<(), String>),
    /// The preview of a link came into view.
    Preview(String),
    /// It went away again.
    Hidden(String),
    Previewed(String, Box<Content>),
    /// Folds an image in the chat or shows it again.
    FoldImage(String),
    /// Opens an image in full size.
    View(String),
    Viewed(String, Box<Content>),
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
    /// The new size of the window.
    Resized(Size),
    /// Copies the text selected in the chat.
    Copy,
    /// Copies this text.
    CopyText(String),
    /// Connects the servers whose time to try again has come.
    Retry,
    Compose(Compose),
    Send,
    Feature(features::Do),
    Extension(extensions::Do),
}

/// Every place that can be clicked keeps room for a dozen messages, and a chat has a thousand of them. Box what is large.
const _: () = assert!(size_of::<Message>() <= 72);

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
        let error = error.or(bookmarks_error).or(taken.error.clone());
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
        let waiting = self.sessions.iter().any(|session| session.retry.is_some() || session.model.tiled.iter().chain([&session.model.active]).any(|key| session.model.buffers.get(key).is_some_and(|buffer| buffer.has_typing())));
        let retry = waiting.then(|| iced::time::every(Duration::from_secs(1)).map(|_| Message::Retry));
        let luna = self.luna_waits().then(|| iced::time::every(features::TICK).map(|_| Message::Feature(features::Do::Tick)));
        let events = iced::event::listen_with(|event, _, _| match event {
            iced::Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
            iced::Event::Window(window::Event::Opened { size, .. } | window::Event::Resized(size)) => Some(Message::Resized(size)),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
            iced::Event::Window(window::Event::CloseRequested) => Some(Message::Close),
            iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::Compose(Compose::Attach(vec![Source::File(path)]))),
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Tab), modifiers, .. }) => Some(Message::Tab(modifiers.shift())),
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
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowDown), .. }) => Some(Message::Quick(quick::Do::Move(true))),
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowUp), .. }) => Some(Message::Quick(quick::Do::Move(false))),
                _ => None,
            })
        });
        let arrows = (self.search.is_some() && self.quick.is_none()).then(|| {
            iced::event::listen_with(|event, _, _| match event {
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowDown), .. }) => Some(Message::Search(search::Do::Move(true))),
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::ArrowUp), .. }) => Some(Message::Search(search::Do::Move(false))),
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
            account: server.account.clone(),
            account_password: server.account_password.clone(),
            startup: server.startup.clone(),
            channels: session.joined().cloned().collect(),
        });
        session.sender = None;
        session.closed = None;
        session.retry = None;
        session.wanted = true;
        session.model.connecting();
        session.luna.denied = false;
    }

    /// Asks a server about the people on its channels: their names and who is away.
    fn ask_names(&mut self, index: usize, channel: Option<&str>) {
        let session = &mut self.sessions[index];
        let Some(sender) = &session.sender else { return };
        let channels = channel.map_or_else(|| session.joined().cloned().collect(), |channel| vec![channel.to_string()]);
        for channel in channels {
            if sender.send(Command::WHO(Some(channel.clone()), None)).is_ok() {
                session.model.asks_about(&channel);
            }
        }
    }

    fn rest(&self, time: Duration) -> Task<Message> {
        let moves = self.moves;
        let wait = tokio::time::sleep;
        Task::perform(async move { wait(time).await }, move |()| Message::Rested(moves))
    }

    fn nick_of(&self, person: &Person) -> Option<String> {
        let model = &self.sessions.get(self.active)?.model;
        let buffer = &model.buffers[&model.active];
        match person {
            Person::Member(nick) => Some(nick.clone()),
            Person::Avatar(number) | Person::Author(number) => buffer.lines.get(usize::try_from(number - buffer.first).ok()?)?.nick.clone(),
            Person::Partner => Some(buffer.name.clone()),
        }
    }

    /// Does what was chosen in the menu of a person.
    fn act(&mut self, nick: &str, act: Act) -> Task<Message> {
        if let Act::Ignore(add) = act {
            self.ignore(add, nick);
            return Task::none();
        }
        let Some(Session { model, sender: Some(sender), .. }) = self.sessions.get_mut(self.active) else { return Task::none() };
        let active = model.buffers[&model.active].name.clone();
        let command = match act {
            Act::Ignore(_) => return Task::none(),
            Act::Whois => {
                self.whois = true;
                if !model.asks_whois(nick) {
                    return Task::none();
                }
                Command::Raw("WHOIS".into(), vec![nick.into()])
            }
            Act::Invite(channel) => Command::INVITE(nick.into(), channel),
            Act::Away(is_away) => Command::AWAY(is_away.then(|| or(&self.client.away, AWAY).into())),
            Act::Mode(mode) => Command::Raw("MODE".into(), vec![active.clone(), mode.into(), nick.into()]),
        };
        if let Err(error) = sender.send(command) {
            model.note(&active, format!("{}: {error}", t("Not sent", "Nie wysłano")));
        }
        if self.whois {
            let wait = tokio::time::sleep;
            return Task::perform(async move { wait(model::ANSWER).await }, |()| Message::WhoisLate);
        }
        Task::none()
    }

    /// Shows who is under the pointer, next to their place in the window.
    fn show_card(&mut self, bounds: Rectangle) {
        let Some(Over::Person(person)) = &self.over else { return };
        let Some(nick) = self.nick_of(person) else { return };
        let session = &mut self.sessions[self.active];
        if let Some(sender) = &session.sender {
            if session.model.needs_check(&nick) && sender.send(Command::WHO(Some(nick.clone()), None)).is_ok() {
                session.model.asks_about(&nick);
            }
        }
        self.card = Some(Card { person: person.clone(), nick, bounds });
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
        self.error = servers::save_client(&self.dir, &self.client).err().map(|error| format!("{}: {error}", t("Settings not saved", "Nie zapisano ustawień")));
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

    /// Opens the conversation of a message and scrolls to it, however old it is.
    fn go_to(&mut self, index: usize, mark: &Bookmark) -> Task<Message> {
        let opened = self.update(Message::Open(index, mark.chat.clone()));
        let model = &mut self.sessions[index].model;
        let Some(number) = model.reveal(mark) else {
            self.composer.fail(t("This message is not in the history", "Tej wiadomości nie ma w historii"));
            return Task::batch([opened, self.forget_error()]);
        };
        let line = model.buffers[&model.active].line(number);
        // One that is hidden could not be shown.
        self.revealed.extend(line.filter(|line| line.ignored).map(view::hidden_key));
        self.found = Some((number, Instant::now()));
        let wait = tokio::time::sleep;
        let forget = Task::perform(async move { wait(FOUND_TIME).await }, |()| Message::ForgetFound);
        opened.chain(Task::batch([show_mark(FOUND_ID, 0.5), forget]))
    }

    /// Everything that can be opened from the window of Ctrl+K and fits what was written.
    fn quick_entries(&self) -> Vec<quick::Entry> {
        use quick::{Entry, Group};
        let (Some(window), Some(session)) = (&self.quick, self.sessions.get(self.active)) else { return Vec::new() };
        let open = |group, name: &str| Entry { group, label: name.to_string(), about: String::new(), message: Message::Open(self.active, name.to_string()) };
        let (mut channels, mut people) = (Vec::new(), BTreeMap::new());
        for (key, buffer) in session.model.buffers.iter().filter(|(key, _)| *key != SERVER) {
            if is_channel(key) {
                channels.push(open(Group::Channels, &buffer.name));
                people.extend(buffer.members.iter().map(|(key, (_, nick))| (key.clone(), nick)));
            } else {
                people.insert(key.clone(), &buffer.name);
            }
        }
        people.remove(&session.model.nick.to_lowercase());
        let people = people.into_values().map(|nick| open(Group::People, nick)).collect();
        let servers = self.sessions.iter().enumerate().filter(|_| self.sessions.len() > 1);
        let servers = servers.map(|(index, session)| Entry { group: Group::Servers, label: session.server.title().to_string(), about: String::new(), message: Message::Select(index) });
        let action = |label: &str, message| Entry { group: Group::Actions, label: label.to_string(), about: String::new(), message };
        let mut actions = vec![
            action(view::t("Settings", "Ustawienia"), Message::Settings),
            action(view::t("Bookmarks", "Zakładki"), Message::Bookmarks),
            action(view::t("Server settings", "Ustawienia serwera"), Message::EditServer),
        ];
        if session.sender.is_some() {
            actions.push(action(view::t("Join channel", "Dołącz do kanału"), Message::Prompt(true)));
            actions.push(action(view::t("Channel list", "Lista kanałów"), Message::Channel(channels::Do::List)));
        }
        let mut entries = quick::find([channels, people, servers.collect(), actions], &window.text);
        let query = search::Query::new(&window.text, chrono::Local::now().date_naive());
        let messages = window.messages.iter().flatten().flatten().cloned();
        entries.extend(messages.map(|mark| Entry {
            group: Group::Messages,
            label: quick::excerpt(&mark.text, &query),
            about: format!("{} · {} · {}", mark.nick, mark.chat, mark.time.get(..16).unwrap_or(&mark.time)),
            message: Message::GoTo(mark.into()),
        }));
        entries
    }

    fn quick(&mut self, action: quick::Do) -> Task<Message> {
        use quick::Do;
        let entries = self.quick_entries();
        let Some(window) = &mut self.quick else {
            if matches!(action, Do::Toggle) && !self.is_covered() {
                self.quick = Some(quick::Window::default());
                return operation::focus(quick::FIELD_ID);
            }
            return Task::none();
        };
        let picked = match action {
            Do::Toggle => {
                self.quick = None;
                return operation::focus(INPUT_ID);
            }
            Do::Input(text) => {
                let wait = async { tokio::time::sleep(Duration::from_millis(250)).await };
                let due = text.clone();
                let later = if quick::is_enough(&text) { Task::perform(wait, move |()| Message::Quick(Do::Due(due.clone()))) } else { Task::none() };
                *window = quick::Window { text, chosen: 0, messages: None };
                return Task::batch([operation::snap_to(quick::LIST_ID, scrollable::RelativeOffset::START), later]);
            }
            Do::Due(text) if text == window.text => return self.quick_messages(text),
            Do::Found(text, found) if text == window.text => {
                window.messages = Some(found);
                return Task::none();
            }
            Do::Due(_) | Do::Found(..) => return Task::none(),
            Do::Move(down) => {
                let last = entries.len().saturating_sub(1);
                window.chosen = if down { (window.chosen + 1).min(last) } else { window.chosen.saturating_sub(1) };
                let y = Some(quick::offset(&entries, window.chosen));
                return operation::scroll_to(quick::LIST_ID, scrollable::AbsoluteOffset { x: None, y });
            }
            Do::Submit => window.chosen,
            Do::Pick(index) => index,
        };
        let Some(entry) = entries.into_iter().nth(picked) else { return Task::none() };
        self.quick = None;
        self.handle(entry.message)
    }

    /// Looks for the text in all conversations of the open server.
    fn quick_messages(&self, text: String) -> Task<Message> {
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        let (history, server) = (self.history(&session.server), session.server.id.clone());
        let query = search::Query::new(&text, chrono::Local::now().date_naive());
        if query.is_empty() {
            return Task::done(Message::Quick(quick::Do::Found(text, Ok(Vec::new()))));
        }
        let senders = query.sender.as_ref().map(|name| search::senders(name, &session.model.known_people())).unwrap_or_default();
        let chats = session.model.buffers.iter().filter(|(key, _)| *key != SERVER).map(|(_, buffer)| buffer.name.clone()).collect();
        let work = move || quick::find_messages(&history, &server, chats, &query, &senders).map_err(|error| error.to_string());
        let work = async { tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| Err(error.to_string())) };
        Task::perform(work, move |found| Message::Quick(quick::Do::Found(text.clone(), found)))
    }

    fn search(&mut self, action: search::Do) -> Task<Message> {
        use search::Do;
        let focus = || operation::focus(search::FIELD_ID);
        let to_end = move || Task::batch([focus(), operation::move_cursor_to_end(search::FIELD_ID)]);
        let popup = self.search_popup();
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        let place = (session.server.id.clone(), session.model.active.clone());
        let Some(window) = &mut self.search else {
            if matches!(action, Do::Open) && place.1 != SERVER {
                self.search = Some(search::Window::new(place));
                return focus();
            }
            return Task::none();
        };
        match action {
            Do::Open => return focus(),
            Do::Close => {
                self.search = None;
                return operation::focus(INPUT_ID);
            }
            Do::Input(text) => {
                window.write(text);
                return self.search_later();
            }
            Do::Submit => {
                let has_choice = match &popup {
                    Some(search::Popup::Filters(filters)) => !filters.is_empty(),
                    Some(search::Popup::People(_, people)) => !people.is_empty(),
                    _ => false,
                };
                if has_choice {
                    let chosen = window.chosen;
                    return self.search(Do::Pick(chosen));
                }
                window.hidden = true;
                return self.search_now();
            }
            Do::Hide => {
                window.hidden = true;
                return focus();
            }
            Do::Move(down) => {
                let count = match popup {
                    Some(search::Popup::Filters(filters)) => filters.len(),
                    Some(search::Popup::People(_, people)) => people.len(),
                    _ => 0,
                };
                if count > 0 {
                    window.chosen = (window.chosen + if down { 1 } else { count - 1 }) % count;
                }
            }
            Do::Pick(index) => {
                match popup {
                    Some(search::Popup::Filters(filters)) => {
                        let Some(filter) = filters.get(index) else { return Task::none() };
                        window.insert(search::FILTERS[*filter], "");
                    }
                    Some(search::Popup::People(filter, people)) => {
                        let Some((nick, _)) = people.get(index) else { return Task::none() };
                        window.insert(filter, nick);
                    }
                    _ => return Task::none(),
                }
                return Task::batch([to_end(), self.search_later()]);
            }
            Do::Month(month) => window.month = month,
            Do::Day(day) => {
                let Some(search::Popup::Day(filter)) = popup else { return Task::none() };
                window.insert(filter, &day.to_string());
                return Task::batch([to_end(), self.search_later()]);
            }
            Do::Due(run) if run == window.run => return self.search_now(),
            Do::Found(run, found) if run == window.run => {
                window.searching = false;
                window.found = Some(found);
                window.shown = search::PAGE;
                return operation::snap_to(search::RESULTS_ID, scrollable::RelativeOffset::START);
            }
            Do::Due(_) | Do::Found(..) => {}
            Do::Turn => {
                window.newest = !window.newest;
                return self.search_now();
            }
            Do::More => window.shown += search::PAGE,
            Do::Remove(range) => {
                window.remove(range);
                window.hidden = true;
                return self.search_now();
            }
            Do::GoTo(index) => {
                let Some(hit) = window.found.as_ref().and_then(|found| found.as_ref().ok()?.hits.get(index)).cloned() else { return Task::none() };
                window.hidden = true;
                let mark = Bookmark { server: place.0, chat: place.1, nick: hit.nick, time: hit.time, text: hit.text };
                return self.go_to(self.active, &mark);
            }
        }
        Task::none()
    }

    /// What is suggested in the search field now.
    fn search_popup(&self) -> Option<search::Popup> {
        let session = self.sessions.get(self.active)?;
        self.search.as_ref()?.popup(|| session.model.known_people())
    }

    /// Searches when the user stops typing.
    fn search_later(&mut self) -> Task<Message> {
        const PAUSE: Duration = Duration::from_millis(500);
        let Some(window) = &mut self.search else { return Task::none() };
        window.run += 1;
        let run = window.run;
        if window.query.is_empty() {
            return self.search_now();
        }
        let wait = tokio::time::sleep;
        Task::perform(async move { wait(PAUSE).await }, move |()| Message::Search(search::Do::Due(run)))
    }

    fn search_now(&mut self) -> Task<Message> {
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        let history = self.history(&session.server);
        let Some(window) = &mut self.search else { return Task::none() };
        window.run += 1;
        window.searching = !window.query.is_empty();
        if !window.searching {
            window.found = (!window.text.trim().is_empty()).then(|| Ok(search::Found::default()));
            return Task::none();
        }
        let senders = window.query.sender.as_ref().map(|name| search::senders(name, &session.model.known_people())).unwrap_or_default();
        let (run, query, newest, chat) = (window.run, window.query.clone(), window.newest, window.place.1.clone());
        let work = move || search::run(&history, &chat, &query, &senders, newest).map_err(|error| error.to_string());
        let work = async { tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| Err(error.to_string())) };
        Task::perform(work, move |found| Message::Search(search::Do::Found(run, found)))
    }

    /// Searches again after another conversation was opened.
    fn follow_search(&mut self) -> Task<Message> {
        let Some(window) = &mut self.search else { return Task::none() };
        let place = self.sessions.get(self.active).map(|session| (session.server.id.clone(), session.model.active.clone()));
        let Some(place) = place.filter(|(_, chat)| chat != SERVER) else {
            self.search = None;
            return Task::none();
        };
        if window.place == place {
            return Task::none();
        }
        window.place = place;
        window.hidden = true;
        window.found = None;
        self.search_now()
    }

    fn save_bookmarks(&mut self) {
        self.error = bookmarks::save(&self.dir, &self.bookmarks).err().map(|error| format!("{}: {error}", t("Bookmarks not saved", "Nie zapisano zakładek")));
    }

    fn save_servers(&mut self) {
        let servers: Vec<Server> = self.sessions.iter().map(|session| session.server.clone()).collect();
        self.error = servers::save(&self.dir, &servers).err().map(|error| format!("{}: {error}", t("Servers not saved", "Nie zapisano serwerów")));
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
            || self.changelog.is_some()
            || self.features.is_some()
            || self.forward.is_some()
            || self.quick.is_some()
            || !self.extensions.dialogs.is_empty()
            || self.offer.is_some()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let inner = if let Message::Tile(tiles::Do::In(_, inner)) = &message { inner } else { &message };
        let is_edit = matches!(inner, Message::Compose(Compose::Action(action)) if action.is_edit());
        let task = self.handle(message);
        self.arrange();
        self.keep_drafts();
        self.keep_private();
        self.tell_typing(is_edit);
        for Session { model, sender, .. } in &mut self.sessions {
            model.mark_read(false);
            for command in model.requests.drain(..) {
                // The connection reports by itself when it is lost.
                let _ = sender.as_ref().map(|sender| sender.send(command));
            }
        }
        Task::batch([task, self.follow_search()])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        // Those inside of a tile come here again without it.
        let automatic = message.is_automatic() || matches!(message, Message::Tile(_));
        if !automatic {
            self.tiles.lifted = None;
            self.over = None;
            self.moves += 1;
            self.card = None;
            // Escape closes only the menu.
            let was_open = self.person_menu.take().is_some() | self.message_menu.take().is_some() | self.channel_menu.take().is_some();
            if was_open && matches!(message, Message::Cancel) {
                return Task::none();
            }
        }
        if !automatic && !matches!(message, Message::Menu) {
            self.menu = false;
        }
        match message {
            Message::AddServer => {
                self.settings = None;
                self.form = Some(self.new_form());
            }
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
            Message::Cancel if self.dismiss_extension() => {}
            Message::Cancel if self.quick.take().is_some() => return operation::focus(INPUT_ID),
            Message::Quick(action) => return self.quick(action),
            Message::Cancel => {
                if !self.is_covered() && self.search.is_some() {
                    let has_popup = self.search_popup().is_some();
                    return self.search(if has_popup { search::Do::Hide } else { search::Do::Close });
                }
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
                let above_motd = self.removing || self.leaving.is_some() || self.deleting.is_some() || self.settings.is_some() || self.prompt.is_some() || self.channel.is_some() || self.link.is_some() || self.scope.is_some() || self.viewer.is_some() || self.whois || self.features.is_some() || self.forward.is_some() || self.shows_bookmarks || self.changelog.is_some();
                if !above_motd && self.close_motd() {
                    return Task::none();
                }
                self.removing = false;
                self.leaving = None;
                self.deleting = None;
                if let Some(window) = &mut self.settings {
                    // Closes a question above the settings first.
                    if !std::mem::take(&mut window.resetting) && self.link.is_none() {
                        self.settings = None;
                    }
                }
                // A link or an image opened from the notes closes first.
                if self.link.is_none() && self.viewer.is_none() {
                    self.changelog = None;
                }
                self.prompt = None;
                self.channel = None;
                self.link = None;
                self.scope = None;
                self.viewer = None;
                self.whois = false;
                self.features = None;
                self.forward = None;
                self.shows_bookmarks = false;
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
            Message::Settings => self.settings = Some(settings::Window::new(&self.client)),
            Message::Edit(edit) => return self.change_settings(edit),
            Message::SystemColors(light) => {
                self.system_light = light;
                self.use_client();
            }
            Message::Feature(message) => return self.feature(message),
            Message::Extension(message) => return self.extension(message),
            Message::Client(client) => self.set_client(*client),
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
                if let Some(chosen) = self.search_popup().and(self.search.as_ref()).map(|window| window.chosen) {
                    return self.search(search::Do::Pick(chosen));
                }
                if let Some(emoji) = self.composer.suggestion() {
                    return self.compose(Compose::Complete(emoji));
                }
                let Some(session) = self.sessions.get(self.active) else { return Task::none() };
                let draft = self.composer.text();
                let hints = if self.client.command_hints { commands::hints(&draft, &session.server.commands, self.extensions.commands()) } else { Vec::new() };
                if let Some((hint, _)) = hints.into_iter().next() {
                    return self.update(Message::Complete(hint));
                }
                let Client { completion, custom_completion, .. } = &self.client;
                let room = self.room();
                self.composer.complete_nick(back, |start| session.model.nicks_like(start), |nick| completion.write(nick, custom_completion), room);
                return Task::batch([operation::focus(INPUT_ID), self.forget_error()]);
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
                    Some(sender) if sender.send_quit(or(&self.client.quit, QUIT)).is_ok() => {}
                    _ => session.connection = None,
                }
            }
            Message::Connection(updates) => return self.connection_events(updates),
            Message::Open(index, name) => {
                self.select(index);
                self.found = None;
                self.sessions[index].model.open(&name);
                self.alerts.seen(&self.sessions[index].server.id, &name);
                return self.show_opened();
            }
            Message::Select(index) => {
                self.select(index);
                self.found = None;
                return self.show_opened();
            }
            Message::Leave(name) if self.client.confirm_leave && is_channel(&name) => self.leaving = Some(name),
            Message::Leave(name) => self.leave(&name),
            Message::ConfirmLeave => {
                if let Some(name) = self.leaving.take() {
                    self.leave(&name);
                }
            }
            Message::Prompt(channel) => {
                self.prompt = Some(Prompt { channel, name: String::new(), temporary: false });
                return operation::focus(PROMPT_ID);
            }
            Message::PromptInput(value) => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.name = value;
                }
            }
            Message::PromptTemporary(value) => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.temporary = value;
                }
            }
            Message::Channel(action) => return self.channel(action),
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
            Message::RefreshUsers => {
                let Session { model, sender: Some(sender), .. } = &mut self.sessions[self.active] else { return Task::none() };
                // The end of the answer also asks who is away.
                if model.asks_names() {
                    let _ = sender.send(Command::Raw("NAMES".into(), vec![model.buffers[&model.active].name.clone()]));
                }
            }
            Message::ShowAnswered(number) => {
                let model = &mut self.sessions[self.active].model;
                for _ in 0..MAX_PAGES {
                    let count = model.buffers[&model.active].lines.len();
                    if let Some(found) = model.answered(number) {
                        self.found = Some((found, Instant::now()));
                        let wait = tokio::time::sleep;
                        let forget = Task::perform(async move { wait(FOUND_TIME).await }, |()| Message::ForgetFound);
                        return Task::batch([show_mark(FOUND_ID, 0.5), forget]);
                    }
                    model.show_older();
                    if model.buffers[&model.active].lines.len() == count {
                        break;
                    }
                }
                self.composer.fail(t("The answered message was not found", "Nie znaleziono wiadomości, której dotyczy odpowiedź"));
                return self.forget_error();
            }
            Message::Over(over, true) => {
                self.moves += 1;
                let is_shown = over == Over::Card || self.card.as_ref().is_some_and(|card| Over::Person(card.person.clone()) == over);
                self.over = Some(over);
                if !is_shown {
                    return self.rest(CARD_OPENS);
                }
            }
            Message::Over(over, false) => {
                // The pointer may already be over something else.
                if self.over == Some(over) {
                    self.over = None;
                    self.moves += 1;
                    if self.card.is_some() {
                        return self.rest(CARD_CLOSES);
                    }
                }
            }
            Message::Rested(moves) if moves == self.moves => match self.over {
                Some(Over::Person(_)) => return iced::advanced::widget::operate(repaint::Locate::new(PERSON_ID)).map(Message::ShowCard),
                Some(Over::Card) => {}
                None => self.card = None,
            },
            Message::Rested(_) => {}
            Message::ShowCard(bounds) => self.show_card(bounds),
            Message::PersonMenu(person) => {
                let Some(nick) = self.nick_of(&person) else { return Task::none() };
                let session = &mut self.sessions[self.active];
                if let Some(sender) = &session.sender {
                    for channel in session.model.ask_modes() {
                        // Without an answer the channel is just not offered.
                        let _ = sender.send(Command::Raw("MODE".into(), vec![channel]));
                    }
                }
                self.person_menu = Some(Menu { nick, at: None, invites: false });
            }
            Message::MenuAt(at) => {
                if let Some(menu) = &mut self.person_menu {
                    menu.at = Some(at);
                }
                if let Some(menu) = &mut self.message_menu {
                    menu.at = Some(at);
                }
                if let Some(menu) = &mut self.channel_menu {
                    menu.at = Some(at);
                }
            }
            Message::MenuInvites => {
                if let Some(menu) = &mut self.person_menu {
                    menu.invites = true;
                }
            }
            // It is closed already, like by every other message.
            Message::CloseMenu | Message::WhoisLate => {}
            Message::Act(nick, act) => return self.act(&nick, act),
            Message::MessageMenu(number) => self.message_menu = Some(MessageMenu { number, at: None, full: true }),
            Message::Delete(number) => {
                let Session { server, model, .. } = &self.sessions[self.active];
                let buffer = &model.buffers[&model.active];
                self.deleting = model.deletable(number).zip(buffer.line(number)).map(|(id, line)| Deleting {
                    server: server.id.clone(),
                    chat: buffer.name.clone(),
                    id: id.into(),
                    text: line.text.clone(),
                });
            }
            Message::ConfirmDelete => {
                let Some(Deleting { server, chat, id, .. }) = self.deleting.take() else { return Task::none() };
                let Some(session) = self.sessions.iter_mut().find(|session| session.server.id == server) else { return Task::none() };
                // The message changes when the server sends this back, as it may refuse.
                let command = Command::Raw("REDACT".into(), vec![chat.clone(), id]);
                if !session.sender.as_ref().is_some_and(|sender| sender.send(command).is_ok()) {
                    session.model.note(&chat, t("Message not deleted: no connection", "Nie usunięto wiadomości: brak połączenia").into());
                }
            }
            Message::CopyMessage(number) => {
                let model = &self.sessions[self.active].model;
                let Some(line) = model.buffers[&model.active].line(number) else { return Task::none() };
                let whole = line.text.clone();
                return chat_text::selected().then(move |text| clipboard::write(if text.is_empty() { whole.clone() } else { text }));
            }
            Message::Bookmark(number) => {
                let Session { server, model, .. } = &self.sessions[self.active];
                let buffer = &model.buffers[&model.active];
                let Some(mark) = buffer.line(number).and_then(|line| Bookmark::new(&server.id, &buffer.name, line)) else { return Task::none() };
                match self.bookmarks.iter().position(|other| *other == mark) {
                    Some(index) => drop(self.bookmarks.remove(index)),
                    None => self.bookmarks.insert(0, mark),
                }
                self.save_bookmarks();
            }
            Message::Bookmarks => self.shows_bookmarks = true,
            Message::Search(action) => return self.search(action),
            Message::Changelog(action) => return self.change_changelog(action),
            Message::RemoveBookmark(index) => {
                if index < self.bookmarks.len() {
                    self.bookmarks.remove(index);
                    self.save_bookmarks();
                }
            }
            Message::GoToBookmark(index) => {
                let Some(mark) = self.bookmarks.get(index).cloned() else { return Task::none() };
                return self.handle(Message::GoTo(mark.into()));
            }
            Message::GoTo(mark) => {
                let Some(index) = self.sessions.iter().position(|session| session.server.id == mark.server) else { return Task::none() };
                self.shows_bookmarks = false;
                return self.go_to(index, &mark);
            }
            Message::ForgetFound => self.found = self.found.filter(|(_, since)| since.elapsed() < FOUND_TIME),
            Message::ShowOlder => self.sessions[self.active].model.show_older(),
            Message::Away(away) => self.set_away(self.tiles.focused, away),
            Message::Tile(action) => return self.tile(action),
            Message::ShowNewest => {
                self.tiles.current_mut().away = None;
                return show_newest();
            }
            Message::Link(url) if url.starts_with(view::SPOILER) => {
                if !self.revealed.remove(&url) {
                    self.revealed.insert(url);
                }
            }
            Message::Link(url) => {
                self.viewer = None;
                let opens = !self.client.ask_links || self.trusted.contains(&link::host(&url));
                self.link = Some(Link { trust: false, url });
                if opens {
                    self.open_link();
                }
            }
            Message::Update(release) => {
                self.offer = release.map(|release| Offer { release, installing: false, error: None });
                if self.offer.is_some() && self.client.updates == Updates::Install {
                    return self.update(Message::InstallUpdate);
                }
            }
            Message::InstallUpdate => {
                if let Some(offer) = self.offer.as_mut().filter(|offer| !offer.installing) {
                    offer.installing = true;
                    offer.error = None;
                    return Task::perform(update::install(*offer.release.clone()), Message::Installed);
                }
            }
            Message::Installed(Ok(())) => {
                self.set_client(Client { channel_switched: false, ..self.client.clone() });
                return iced::exit();
            }
            Message::Close => {
                // What cannot be written now is tried again when this version closes the next time.
                let _ = self.hand_over(false);
                return iced::exit();
            }
            Message::Installed(Err(error)) => {
                if let Some(offer) = &mut self.offer {
                    offer.installing = false;
                    offer.error = Some(error);
                }
            }
            Message::Preview(url) => {
                match self.media.show(&url) {
                    None => {}
                    Some(media::Source::Kept(packed)) => return Task::perform(media::unpack(packed), move |content| Message::Previewed(url.clone(), content.into())),
                    Some(media::Source::Network) => return window::latest().and_then(window::scale_factor).then(move |scale| {
                        let source = url.clone();
                        let load = media::load(url.clone(), media::PREVIEW, scale);
                        Task::perform(load, move |content| Message::Previewed(source.clone(), content.into()))
                    }),
                }
            }
            Message::Hidden(url) => self.media.hide(&url),
            Message::Previewed(url, content) => self.media.loaded(url, *content),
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
                    Task::perform(media::load(url.clone(), room, scale), move |content| Message::Viewed(source.clone(), content.into()))
                });
            }
            Message::Viewed(url, content) => {
                if let Some(viewer) = self.viewer.as_mut().filter(|viewer| viewer.url == url) {
                    viewer.content = Some(*content);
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
                } else if let Some(scope) = self.scope.clone().or(self.settings.is_some().then_some(Scope::All)) {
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
            Message::Focus(focused) => {
                self.focus(focused);
                if focused {
                    let colors = if self.client.colors == Colors::System { view::look_at_system().map(Message::SystemColors) } else { Task::none() };
                    let new = if self.client.scroll_to_new { show_mark(NEW_ID, 0.0) } else { Task::none() };
                    return Task::batch([colors, new]);
                }
            }
            Message::Resized(size) => self.size = size,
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
                    let model = &mut self.sessions[index].model;
                    model.forget_typing();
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
                if self.channel.is_some() {
                    return operation::focus(channels::FIELD_ID);
                }
                return self.forget_error();
            }
        }
        Task::none()
    }

    fn connection_events(&mut self, updates: Vec<Update>) -> Task<Message> {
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
        let Some(index) = self.sessions.iter().position(|session| {
            session.server.id == server_id && session.connection.as_ref().is_some_and(|c| c.attempt == attempt)
        }) else {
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

    /// Opens the link that was clicked, and remembers its site when asked to.
    fn open_link(&mut self) {
        let Some(link) = self.link.take() else { return };
        self.error = None;
        if link.trust && self.trusted.insert(link::host(&link.url)) {
            self.save_trusted();
        }
        if let Err(error) = link::open(&link.url) {
            self.error = Some(format!("{}: {error}", t("Link not opened", "Nie otwarto linku")));
        }
    }

    fn new_form(&self) -> Form {
        Form::new(history::luna_folders(&self.luna_logs), &self.client.nick)
    }

    /// Leaves a channel or closes a private conversation.
    fn leave(&mut self, name: &str) {
        let session = &mut self.sessions[self.active];
        session.model.close(name);
        if is_channel(name) {
            session.forget(name);
            if let Some(sender) = &session.sender {
                let _ = sender.send_part(name);
            }
            self.save_servers();
        }
    }

    /// Scrolls a conversation that was just opened.
    fn show_opened(&mut self) -> Task<Message> {
        self.arrange();
        // The list tells when it is at the end again.
        let next = self.next_number();
        let tile = self.tiles.current_mut();
        tile.away = tile.away.map(|_| next);
        if self.client.scroll_to_new { Task::batch([show_newest(), show_mark(NEW_ID, 0.0)]) } else { show_newest() }
    }

    /// Tells the others in the conversation that the user started or stopped writing.
    fn tell_typing(&mut self, is_edit: bool) {
        let open = self.sessions.get(self.active);
        let open = open.filter(|session| self.client.send_typing && session.model.has_tags && session.model.active != SERVER);
        let text = if is_edit || self.typing.is_some() { self.composer.text() } else { String::new() };
        // Commands are nobody's business.
        let place = open.filter(|_| !text.trim().is_empty() && !text.starts_with('/')).map(|session| (session.server.id.clone(), session.model.active.clone()));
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
            new.private = session.server.private.clone();
            let old = std::mem::replace(&mut session.server, new);
            session.refresh();
            session.show_faces(&self.client, &self.shared);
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
            if !session.join(&name, None) {
                return Task::none();
            }
            if prompt.temporary && !session.joined().any(|channel| channel.eq_ignore_ascii_case(&name)) {
                session.temporary.push(name);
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
        let own = draft.strip_prefix('/').map(|line| line.split_once(' ').unwrap_or((line, ""))).map(|(name, rest)| (name.to_lowercase(), rest.trim().to_string()));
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
            if !is_custom && name == "list" && args.trim().is_empty() && self.sessions.get(self.active).is_some_and(|session| session.sender.is_some()) {
                let _ = self.channel(channels::Do::List);
                return true;
            }
        }
        let Some(Session { server, model, wanted, motd_asked, joins, sender: Some(sender), .. }) = self.sessions.get_mut(self.active) else { return false };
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
                    let Some((reply, (id, wire))) = reply.and_then(|reply| Some((reply, reply.write(mode, model.has_tags, part, room)?))) else {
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
                None => { model.note(&active, t("Usage: /msg NICK TEXT", "Użycie: /msg NICK TEKST").into()); return false; }
            },
            // Leaving on purpose, so Luna must not connect again.
            "quit" => {
                *wanted = false;
                sender.send_quit(or(rest, or(&self.client.quit, QUIT)))
            }
            "part" if rest.is_empty() && is_channel(&active) => sender.send_part(&active),
            "" => { model.note(SERVER, t("Open a channel to write, or type /join #channel", "Otwórz kanał, żeby pisać, albo wpisz /join #kanał").into()); return false; }
            // Everything else (/join, /nick, /mode, ...) goes to the server as a raw command.
            command => match format!("{} {rest}\r\n", command.to_uppercase()).parse::<irc::proto::Message>() {
                Ok(message) => {
                    model.sent_quietly(&message.command);
                    if let Command::JOIN(channels, keys, _) = &message.command {
                        joins.extend(channels::typed(channels, keys.as_deref()));
                    }
                    sender.send(message)
                }
                Err(error) => { model.note(&active, format!("{}: {error}", t("Invalid command", "Nieprawidłowa komenda"))); return false; }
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

impl Message {
    /// Whether it comes without the user doing something.
    fn is_automatic(&self) -> bool {
        matches!(self, Message::Connection(_) | Message::Retry | Message::Tab(_) | Message::Focus(_) | Message::Resized(_) | Message::Preview(_) | Message::Hidden(_) | Message::Previewed(..) | Message::Update(_) | Message::SystemColors(_) | Message::Edit(settings::Edit::Looked(_)) | Message::Changelog(changelog::Do::Loaded(_) | changelog::Do::Looked(_)) | Message::Search(search::Do::Due(_) | search::Do::Found(..) | search::Do::More) | Message::Quick(quick::Do::Due(_) | quick::Do::Found(..)) | Message::Channel(channels::Do::Late(..)) | Message::ForgetFound | Message::Over(..) | Message::Rested(_) | Message::ShowCard(_) | Message::MenuAt(_) | Message::MenuInvites | Message::WhoisLate | Message::Feature(features::Do::Tick | features::Do::MadeFace(..)) | Message::Extension(extensions::Do::Event(_) | extensions::Do::Responded(..) | extensions::Do::Browsed(..)) | Message::Compose(Compose::Thumbnail(..) | Compose::Sent(..) | Compose::ForgetError))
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

fn or<'a>(text: &'a str, other: &'a str) -> &'a str {
    if text.is_empty() { other } else { text }
}

fn reply_message(chat: &str, id: Option<&str>, text: &str) -> irc::proto::Message {
    let tags = id.map(|id| vec![irc::proto::message::Tag(reply::TAG.into(), Some(id.into()))]);
    irc::proto::Message { tags, prefix: None, command: Command::PRIVMSG(chat.into(), text.into()) }
}

fn typing_message(chat: &str, state: &str) -> Result<irc::proto::Message, irc::proto::error::MessageParseError> {
    let tags = vec![irc::proto::message::Tag("+typing".into(), Some(state.into()))];
    irc::proto::Message::with_tags(Some(tags), None, "TAGMSG", vec![chat])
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
    iced::advanced::widget::operate(repaint::Find::new(LINES_ID, id, place)).then(|offset| {
        operation::scroll_to(LINES_ID, scrollable::AbsoluteOffset { x: None, y: Some(offset) })
    })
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
        let quick = |app: &mut App, actions: &[quick::Do]| actions.iter().for_each(|action| drop(app.update(Message::Quick(action.clone()))));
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
        let found = quick::find_messages(&app.history(&session.server), "s", chats, &search::Query::new("KOT", Default::default()), &[]).unwrap();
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
                let _ = app.update(Message::Connection(vec![Update { server_id: app.sessions[0].server.id.clone(), attempt, event: Event::Received(message) }]));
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
