//! What is being entered in the window that adds or edits a server. Its look is in `view/form.rs`.

use std::collections::HashSet;
use std::path::PathBuf;

use iced::widget::text_editor;

use crate::alerts::Rules;
use crate::commands::{Custom, Step};
use crate::history::LunaFolder;
use crate::media::{self, Picture};
use crate::reply;
use crate::servers::{self, Motd, Names, Server};
use crate::view::t;

/// The size of the logo in the window, and of its round corners.
const LOGO: (f32, f32) = (64.0, 16.0);

pub struct Form {
    pub is_new: bool,
    pub tab: Tab,
    /// The text in the search field.
    pub query: String,
    pub draft: Draft,
    /// What the draft was at the start.
    original: Draft,
    /// The editor of the startup commands; the draft follows it.
    pub startup: text_editor::Content,
    /// The logo of the draft, ready to be shown.
    pub logo: Option<Picture>,
    /// History of the Tauri client that can be read along.
    pub folders: Vec<LunaFolder>,
    /// Commands whose description and hints are unfolded.
    pub unfolded: HashSet<usize>,
    pub error: Option<String>,
    /// Asks what to do with the changes before the window closes.
    pub closing: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub server: Server,
    pub port: String,
    pub rules: Rules,
    /// Never show a message of the day again, on any server.
    pub no_motd: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Connection,
    Behavior,
    Chat,
    Notifications,
    Commands,
}

/// A text field. Commands and their steps are numbered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Text {
    Name,
    Host,
    Port,
    Password,
    Account,
    AccountPassword,
    Username,
    RealName,
    Nick,
    OtherNick(usize),
    Trigger(usize),
    /// The text or the address of a step.
    Step(usize, usize),
    Target(usize, usize),
    Description(usize),
    Suggestions(usize),
}

#[derive(Debug, Clone)]
pub enum Edit {
    Tab(Tab),
    Query(String),
    Text(Text, String),
    AddNick,
    RemoveNick(usize),
    Tls(bool),
    Connect(bool),
    Reconnect(bool),
    ZncTimes(bool),
    Startup(text_editor::Action),
    /// The second value: never on any server.
    Motd(Option<Motd>, bool),
    Names(Option<Names>),
    Replies(Option<reply::Mode>),
    FoldImages(Option<bool>),
    Folder(Option<String>),
    /// An image file was chosen, or none.
    Logo(Option<PathBuf>),
    RemoveLogo,
    AddCommand,
    RemoveCommand(usize),
    /// Folds or unfolds the description and the hints of a command.
    Details(usize),
    AddStep(usize, Step),
    RemoveStep(usize, usize),
    /// A file with commands was chosen, or none.
    Commands(Option<PathBuf>),
}

impl Form {
    /// `nick` is empty when the user chose none for new servers.
    pub fn new(folders: Vec<LunaFolder>, nick: &str) -> Self {
        let mut server = Server { id: servers::new_id(), ..Server::default() };
        if !nick.is_empty() {
            server.nick = nick.to_string();
        }
        Self { is_new: true, ..Self::edit_server(server, Rules::default(), folders) }
    }

    pub fn edit_server(server: Server, rules: Rules, folders: Vec<LunaFolder>) -> Self {
        let draft = Draft { port: server.port.to_string(), server, rules, no_motd: false };
        let mut form = Self {
            is_new: false,
            tab: Tab::Connection,
            query: String::new(),
            startup: text_editor::Content::with_text(&draft.server.startup),
            original: draft.clone(),
            draft,
            logo: None,
            folders,
            unfolded: HashSet::new(),
            error: None,
            closing: false,
        };
        form.show_logo();
        form
    }

    pub fn is_changed(&self) -> bool {
        self.draft != self.original
    }

    fn show_logo(&mut self) {
        self.logo = self.draft.server.logo.as_ref().and_then(|logo| media::logo(logo, LOGO.0, LOGO.1));
    }

    pub fn apply(&mut self, edit: Edit) {
        self.error = None;
        let server = &mut self.draft.server;
        match edit {
            Edit::Tab(tab) => {
                self.tab = tab;
                self.query.clear();
            }
            Edit::Query(query) => self.query = query,
            Edit::Text(field, value) => {
                let value = match field {
                    Text::Trigger(_) => value.trim_start_matches('/').split_whitespace().collect(),
                    _ => value,
                };
                if let Some(text) = self.text(field) {
                    *text = value;
                }
            }
            Edit::AddNick => server.other_nicks.push(String::new()),
            Edit::RemoveNick(index) => drop(server.other_nicks.remove(index)),
            Edit::Tls(tls) => {
                server.tls = tls;
                // The usual port follows, any other stays.
                let (from, to) = if tls { ("6667", "6697") } else { ("6697", "6667") };
                if self.draft.port.trim() == from {
                    self.draft.port = to.into();
                }
            }
            Edit::Connect(value) => server.connect = value,
            Edit::Reconnect(value) => server.reconnect = value,
            Edit::ZncTimes(value) => server.znc_times = value,
            Edit::Startup(action) => {
                let is_edit = action.is_edit();
                self.startup.perform(action);
                if is_edit {
                    server.startup = self.startup.text().trim_end().to_string();
                }
            }
            Edit::Motd(motd, nowhere) => {
                server.motd = motd;
                self.draft.no_motd = nowhere;
            }
            Edit::Names(names) => server.names = names,
            Edit::Replies(replies) => server.replies = replies,
            Edit::FoldImages(fold) => server.fold_images = fold,
            Edit::Folder(folder) => server.luna_logs = folder,
            Edit::Logo(Some(path)) => match media::read_logo(&path) {
                Some(logo) => {
                    server.logo = Some(logo);
                    self.show_logo();
                }
                None => self.error = Some(t("Could not read this image.", "Nie udało się odczytać tego obrazu.").into()),
            },
            Edit::RemoveLogo => {
                server.logo = None;
                self.logo = None;
            }
            Edit::AddCommand => server.commands.push(Custom { steps: vec![Step::Message { text: String::new() }], ..Custom::default() }),
            Edit::RemoveCommand(index) => {
                server.commands.remove(index);
                // The numbers changed.
                self.unfolded.clear();
            }
            Edit::Details(index) => {
                if !self.unfolded.remove(&index) {
                    self.unfolded.insert(index);
                }
            }
            Edit::AddStep(command, step) => server.commands[command].steps.push(step),
            Edit::RemoveStep(command, step) => drop(server.commands[command].steps.remove(step)),
            Edit::Commands(Some(path)) => {
                match std::fs::read_to_string(path).map_err(|error| error.to_string()).and_then(|json| crate::commands::parse(&json)) {
                    Ok(commands) => {
                        server.commands = commands;
                        self.unfolded.clear();
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Edit::Logo(None) | Edit::Commands(None) => {}
        }
    }

    fn text(&mut self, field: Text) -> Option<&mut String> {
        let Draft { server, port, .. } = &mut self.draft;
        let text = match field {
            Text::Name => &mut server.name,
            Text::Host => &mut server.host,
            Text::Port => port,
            Text::Password => &mut server.password,
            Text::Account => &mut server.account,
            Text::AccountPassword => &mut server.account_password,
            Text::Username => &mut server.username,
            Text::RealName => &mut server.real_name,
            Text::Nick => &mut server.nick,
            Text::OtherNick(index) => server.other_nicks.get_mut(index)?,
            Text::Trigger(index) => &mut server.commands.get_mut(index)?.trigger,
            Text::Description(index) => &mut server.commands.get_mut(index)?.description,
            Text::Suggestions(index) => &mut server.commands.get_mut(index)?.suggestions,
            Text::Step(command, step) => match server.commands.get_mut(command)?.steps.get_mut(step)? {
                Step::Message { text } | Step::Mention { text, .. } => text,
                Step::OpenUrl { url } => url,
            },
            Text::Target(command, step) => match server.commands.get_mut(command)?.steps.get_mut(step)? {
                Step::Mention { target, .. } => target,
                _ => return None,
            },
        };
        Some(text)
    }

    /// The finished draft, or None when something is wrong; then the window shows what.
    pub fn finish(&mut self) -> Option<Draft> {
        let mut draft = self.draft.clone();
        let server = &mut draft.server;
        for text in [&mut server.name, &mut server.host, &mut server.nick, &mut server.username, &mut server.real_name] {
            *text = text.trim().to_string();
        }
        // An address pasted together with its port.
        if let Some((host, port)) = server.host.split_once(':').filter(|(_, port)| !port.contains(':')) {
            draft.port = port.to_string();
            server.host = host.to_string();
        }
        server.other_nicks = server.other_nicks.iter().map(|nick| nick.trim().to_string()).filter(|nick| !nick.is_empty()).collect();
        let empty = Step::Message { text: String::new() };
        server.commands.retain(|command| !command.trigger.is_empty() || command.steps.iter().any(|step| *step != empty));
        let count = server.commands.len();
        server.commands = server.commands.iter().filter_map(Custom::tidy).collect();
        let is_unfinished = server.commands.len() < count;

        let port = draft.port.trim().parse().ok().filter(|port| *port > 0);
        let nicks = || std::iter::once(&server.nick).chain(&server.other_nicks);
        let problem = if server.host.is_empty() {
            Some((Tab::Connection, t("Server address is required.", "Adres serwera jest wymagany.")))
        } else if server.host.contains(char::is_whitespace) {
            Some((Tab::Connection, t("The address cannot contain spaces.", "Adres nie może zawierać spacji.")))
        } else if port.is_none() {
            Some((Tab::Connection, t("The port must be a number from 1 to 65535.", "Port musi być liczbą od 1 do 65535.")))
        } else if server.nick.is_empty() {
            Some((Tab::Connection, t("Nickname is required.", "Nick jest wymagany.")))
        } else if nicks().any(|nick| nick.contains(char::is_whitespace)) {
            Some((Tab::Connection, t("Nickname cannot contain spaces.", "Nick nie może zawierać spacji.")))
        } else if server.username.contains(char::is_whitespace) {
            Some((Tab::Connection, t("Username cannot contain spaces.", "Nazwa użytkownika nie może zawierać spacji.")))
        } else if is_unfinished {
            Some((
                Tab::Commands,
                t(
                    "Every command needs a name and at least one filled step.",
                    "Każda komenda potrzebuje nazwy i choć jednego wypełnionego kroku.",
                ),
            ))
        } else {
            None
        };
        if let Some((tab, problem)) = problem {
            self.apply(Edit::Tab(tab));
            self.closing = false;
            self.error = Some(problem.into());
            return None;
        }
        server.port = port?;
        Some(draft)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(form: &mut Form, field: Text, value: &str) {
        form.apply(Edit::Text(field, value.into()));
    }

    #[test]
    fn a_server_is_checked_and_tidied_before_it_is_saved() {
        let mut form = Form::new(Vec::new(), "");
        assert!(!form.is_changed());
        form.apply(Edit::Tls(true));
        assert_eq!(form.draft.port, "6697");
        enter(&mut form, Text::Host, " irc.test:7000 ");
        enter(&mut form, Text::Nick, "a b");
        form.apply(Edit::Tab(Tab::Chat));
        assert!(form.is_changed() && form.finish().is_none());
        assert!(form.tab == Tab::Connection && form.error.is_some(), "shows where the problem is");

        enter(&mut form, Text::Nick, "ala");
        form.apply(Edit::AddNick);
        form.apply(Edit::AddNick);
        enter(&mut form, Text::OtherNick(1), "ala2 ");
        form.apply(Edit::Startup(text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new("/wait 1\n/ns x\n".into())))));
        let server = form.finish().unwrap().server;
        assert_eq!((server.host.as_str(), server.port, server.title()), ("irc.test", 7000, "irc.test"));
        assert_eq!((server.other_nicks, server.startup.as_str()), (vec!["ala2".to_string()], "/wait 1\n/ns x"));

        enter(&mut form, Text::Host, "::1");
        assert_eq!(form.finish().unwrap().server.host, "::1");
        for port in ["", "0", "65536", "x"] {
            enter(&mut form, Text::Port, port);
            assert!(form.finish().is_none(), "{port}");
        }
    }

    #[test]
    fn commands_are_edited_and_unfinished_ones_are_not_lost_silently() {
        let mut form = Form::new(Vec::new(), "");
        form.apply(Edit::AddCommand);
        assert!(form.finish().unwrap().server.commands.is_empty(), "an untouched one does not count");
        enter(&mut form, Text::Trigger(0), "/my cmd");
        assert!(form.finish().is_none() && form.tab == Tab::Commands);
        form.apply(Edit::AddStep(0, Step::Mention { target: String::new(), text: String::new() }));
        enter(&mut form, Text::Target(0, 1), "@$1");
        let commands = form.finish().unwrap().server.commands;
        assert_eq!(commands[0].trigger, "mycmd");
        assert_eq!(commands[0].steps, [Step::Mention { target: "$1".into(), text: String::new() }]);
    }
}
