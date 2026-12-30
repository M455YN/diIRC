//! Everything that can happen in the window. `App::handle` in `actions.rs` says what is done then.

use super::*;

/// A place in the window that shows a person.
#[derive(Debug, Clone, PartialEq)]
pub enum Person {
    /// On the list of users.
    Member(String),
    /// The picture and the name next to the message with this number.
    Avatar(i64),
    Author(i64),
    /// Above a private conversation.
    Partner,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Over {
    Person(Person),
    Card,
}

/// What the menu can do with a person.
#[derive(Debug, Clone)]
pub enum Act {
    Whois,
    Ignore(bool),
    Invite(String),
    /// Whether we are away.
    Away(bool),
    Mode(&'static str),
}

/// A changed notification setting; None means as on the level above.
#[derive(Debug, Clone, Copy)]
pub enum Rule {
    Channels(Option<Channels>),
    Private(Option<bool>),
    Sound(Option<bool>),
    Tone(Option<Tone>),
    PrivateTone(Option<Tone>),
    Cooldown(Option<u64>),
    Popup(Option<bool>),
    Taskbar(Option<bool>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Servers,
    Channels,
    Users,
}

#[derive(Debug, Clone)]
pub enum Message {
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
    Notes(notes::Do),
    RawLog(raw_log::Do),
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

impl Message {
    /// Whether it comes without the user doing something.
    pub fn is_automatic(&self) -> bool {
        matches!(
            self,
            Message::Connection(_)
                | Message::Retry
                | Message::Tab(_)
                | Message::Focus(_)
                | Message::Resized(_)
                | Message::Preview(_)
                | Message::Hidden(_)
                | Message::Previewed(..)
                | Message::Update(_)
                | Message::SystemColors(_)
                | Message::Edit(settings::Edit::Looked(_))
                | Message::Changelog(changelog::Do::Loaded(_) | changelog::Do::Looked(_))
                | Message::Notes(notes::Do::Save)
                | Message::Search(search::Do::Due(_) | search::Do::Found(..) | search::Do::More)
                | Message::Quick(quick::Do::Due(_) | quick::Do::Found(..))
                | Message::Channel(channels::Do::Late(..))
                | Message::ForgetFound
                | Message::Over(..)
                | Message::Rested(_)
                | Message::ShowCard(_)
                | Message::MenuAt(_)
                | Message::MenuInvites
                | Message::WhoisLate
                | Message::Feature(features::Do::Tick | features::Do::MadeFace(..))
                | Message::Extension(extensions::Do::Event(_) | extensions::Do::Responded(..) | extensions::Do::Browsed(..))
                | Message::Compose(Compose::Thumbnail(..) | Compose::Sent(..) | Compose::ForgetError)
        )
    }
}

impl Rule {
    pub fn apply(self, rules: &mut Rules) {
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
