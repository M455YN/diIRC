//! The window with the settings of the client, after `settings-modal.tsx`. Every change is saved at once.

use std::collections::HashSet;
use std::path::PathBuf;

use iced::widget::text_editor::{Action, Content};
use iced::Task;

use crate::alerts::{Rules, Scope};
use crate::servers::{self, Client, Language, Server};
use crate::transfer::{Export, Import};
use crate::update::{self, Release};
use crate::view::{self, polish, t};
use crate::{media, App, Message, Offer};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    Look,
    Writing,
    Reading,
    Notifications,
    Media,
    App,
}

pub struct Window {
    pub tab: Tab,
    pub query: String,
    pub words: Content,
    pub ignored: Content,
    pub transfer: Transfer,
    /// How the last export or import went; false for an error.
    pub outcome: Option<(bool, String)>,
    /// Asks before everything is forgotten.
    pub resetting: bool,
    /// Why the Tauri client did not start.
    pub switch_error: Option<String>,
    pub looking: Looking,
}

/// What goes into a file or is taken from one.
pub struct Transfer {
    pub settings: bool,
    pub servers: bool,
    pub passwords: bool,
    /// Servers (by id) and their channels that stay out.
    pub skipped: HashSet<(String, Option<String>)>,
    /// Servers whose channels are listed.
    pub unfolded: HashSet<String>,
}

/// Looking for a new version when the user asked for it.
#[derive(Debug, Clone, PartialEq)]
pub enum Looking {
    No,
    Now,
    Done(Result<(), String>),
}

#[derive(Debug, Clone)]
pub enum Edit {
    Tab(Tab),
    Query(String),
    Words(Action),
    Ignored(Action),
    ForgetSites,
    WithSettings(bool),
    WithServers(bool),
    WithPasswords(bool),
    /// Takes a server or one of its channels, or leaves it out.
    Skip(String, Option<String>),
    /// Lists the channels of a server, or hides them.
    Unfold(String),
    Export,
    /// Whether the file was written, or false when the user changed their mind.
    Exported(Result<bool, String>),
    Import,
    Opened(Result<Option<Import>, String>),
    /// Asks before everything is forgotten, or stops asking.
    Reset(bool),
    ConfirmReset,
    /// Changes to the Tauri client.
    GoBack,
    LookForUpdate,
    Looked(Result<Option<Box<Release>>, String>),
}

impl Window {
    pub fn new(client: &Client) -> Self {
        Self {
            tab: Tab::Look,
            query: String::new(),
            words: Content::with_text(&client.words.join("\n")),
            ignored: Content::with_text(&client.ignored.join("\n")),
            transfer: Transfer { settings: true, servers: true, passwords: false, skipped: HashSet::new(), unfolded: HashSet::new() },
            outcome: None,
            resetting: false,
            switch_error: None,
            looking: Looking::No,
        }
    }
}

/// The filled lines, each once.
fn lines(content: &Content) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in content.text().lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !lines.iter().any(|other| other == line) {
            lines.push(line.to_string());
        }
    }
    lines
}

impl App {
    /// Puts the settings to use.
    pub fn use_client(&mut self) {
        view::use_language(match self.client.language {
            Language::System => None,
            Language::English => Some(false),
            Language::Polish => Some(true),
        });
        view::use_colors(self.client.colors, self.system_light);
        media::use_headers(&self.client.headers);
        for session in &mut self.sessions {
            session.model.set_lists(self.client.marked_words(), &self.client.ignored);
        }
    }

    pub fn change_settings(&mut self, edit: Edit) -> Task<Message> {
        let Some(window) = &mut self.settings else { return Task::none() };
        match edit {
            Edit::Tab(tab) => {
                window.tab = tab;
                window.query.clear();
            }
            Edit::Query(query) => window.query = query,
            Edit::Words(action) => {
                let is_edit = action.is_edit();
                window.words.perform(action);
                if is_edit {
                    let words = lines(&window.words);
                    self.set_client(Client { words, ..self.client.clone() });
                }
            }
            Edit::Ignored(action) => {
                let is_edit = action.is_edit();
                window.ignored.perform(action);
                if is_edit {
                    let ignored = lines(&window.ignored);
                    self.set_client(Client { ignored, ..self.client.clone() });
                }
            }
            Edit::ForgetSites => {
                self.trusted.clear();
                self.save_trusted();
            }
            Edit::WithSettings(value) => window.transfer.settings = value,
            Edit::WithServers(value) => window.transfer.servers = value,
            Edit::WithPasswords(value) => window.transfer.passwords = value,
            Edit::Skip(server, channel) => {
                let key = (server, channel);
                if !window.transfer.skipped.remove(&key) {
                    window.transfer.skipped.insert(key);
                }
            }
            Edit::Unfold(server) => {
                if !window.transfer.unfolded.remove(&server) {
                    window.transfer.unfolded.insert(server);
                }
            }
            Edit::Export => {
                window.outcome = None;
                let passwords = window.transfer.passwords;
                let content = self.export();
                return Task::perform(save(content, passwords), |result| Message::Edit(Edit::Exported(result)));
            }
            Edit::GoBack => match self.go_back() {
                Ok(program) => {
                    let _ = update::RESTART.set(program);
                    return iced::exit();
                }
                Err(error) => {
                    if let Some(window) = &mut self.settings {
                        window.switch_error = Some(error);
                    }
                }
            },
            Edit::Exported(Ok(false)) | Edit::Opened(Ok(None)) => {}
            Edit::Exported(Ok(true)) => window.outcome = Some((true, t("Export saved.", "Eksport zapisany.").into())),
            Edit::Exported(Err(error)) | Edit::Opened(Err(error)) => window.outcome = Some((false, error)),
            Edit::Import => {
                window.outcome = None;
                return Task::perform(open(), |result| Message::Edit(Edit::Opened(result)));
            }
            Edit::Opened(Ok(Some(file))) => self.import(&file),
            Edit::Reset(asks) => window.resetting = asks,
            Edit::ConfirmReset => return self.reset(),
            Edit::LookForUpdate => {
                window.looking = Looking::Now;
                return Task::perform(update::check_now(self.client.clone()), |result| Message::Edit(Edit::Looked(result)));
            }
            // The channel was changed in the meantime.
            Edit::Looked(_) if !matches!(window.looking, Looking::Now) => {}
            Edit::Looked(Ok(Some(release))) => {
                window.looking = Looking::No;
                self.settings = None;
                self.offer = Some(Offer { release, installing: false, error: None });
            }
            Edit::Looked(result) => window.looking = Looking::Done(result.map(|_| ())),
        }
        Task::none()
    }

    fn export(&self) -> String {
        let Some(Window { transfer, .. }) = &self.settings else { return String::new() };
        let is_taken = |server: &Server, channel: Option<&String>| !transfer.skipped.contains(&(server.id.clone(), channel.cloned()));
        let servers = self.sessions.iter().map(|session| &session.server).filter(|server| transfer.servers && is_taken(server, None));
        let export = Export {
            settings: transfer.settings.then(|| (&self.client, self.alerts.own(&Scope::All), &self.trusted)),
            servers: servers
                .map(|server| {
                    let channels = server.channels.iter().filter(|channel| is_taken(server, Some(channel))).collect();
                    (server, self.alerts.own(&Scope::Server(server.id.clone())), channels)
                })
                .collect(),
            passwords: transfer.passwords,
        };
        export.write()
    }

    fn import(&mut self, file: &Import) {
        let Some(Window { transfer: Transfer { settings, servers, .. }, .. }) = self.settings else { return };
        let mut problems = Vec::new();
        if settings {
            let mut client = self.client.clone();
            let mut rules = self.alerts.own(&Scope::All);
            if file.apply(&mut client, &mut rules, &mut self.trusted) {
                // A file from someone else must not choose where new programs come from.
                let own = self.client.clone();
                let client = Client {
                    channel: own.channel,
                    custom_update_url: own.custom_update_url,
                    custom_update_key: own.custom_update_key,
                    channel_switched: own.channel_switched,
                    ..client
                };
                self.set_client(client);
                problems.extend(self.error.take());
                self.set_rules(&Scope::All, rules);
                problems.extend(self.error.take());
                self.save_trusted();
                problems.extend(self.error.take());
            }
        }
        let (mut added, mut skipped) = (0, 0);
        if servers {
            let known: Vec<&Server> = self.sessions.iter().map(|session| &session.server).collect();
            let (new, known) = file.servers(&known);
            (added, skipped) = (new.len(), known);
            for (server, rules) in new {
                if rules != Rules::default() {
                    self.set_rules(&Scope::Server(server.id.clone()), rules);
                    problems.extend(self.error.take());
                }
                let connect = server.connect;
                self.sessions.push(self.session(server));
                if connect {
                    self.connect(self.sessions.len() - 1);
                }
            }
            self.save_servers();
            problems.extend(self.error.take());
        }
        let done = if polish() {
            format!("Import zakończony: dodano serwerów: {added}, pominięto: {skipped}.")
        } else {
            format!("Import finished: {added} servers added, {skipped} skipped.")
        };
        if let Some(window) = &mut self.settings {
            window.outcome = Some(if problems.is_empty() { (true, done) } else { (false, problems.join("\n")) });
        }
    }

    /// Starts over like after the first start. The history stays on the disk.
    fn reset(&mut self) -> Task<Message> {
        if let Err(error) = servers::reset(&self.dir) {
            if let Some(window) = &mut self.settings {
                window.resetting = false;
                window.outcome = Some((false, error.to_string()));
            }
            return Task::none();
        }
        let root = self.dir.parent().map(PathBuf::from).unwrap_or_default();
        let new = Self::load(root);
        // Connections are told apart by this number.
        // Extensions keep running; they are removed one by one.
        let extensions = std::mem::replace(&mut self.extensions, crate::extensions::Extensions::load(&self.dir));
        *self = Self { extensions, attempts: self.attempts, focused: self.focused, size: self.size, ..new };
        Task::none()
    }

    pub fn save_trusted(&mut self) {
        let saved = servers::save_trusted(&self.dir, &self.trusted);
        self.error = saved.err().map(|error| format!("{}: {error}", t("Trusted sites not saved", "Nie zapisano zaufanych stron")));
    }

    /// `/ignore` and `/unignore`.
    pub fn ignore(&mut self, add: bool, mask: &str) {
        let list = &self.client.ignored;
        let place = list.iter().position(|other| other.eq_ignore_ascii_case(mask));
        let polish = polish();
        let answer = match (mask, add, place) {
            ("", ..) if list.is_empty() => t("The ignore list is empty.", "Lista ignorowanych jest pusta.").to_string(),
            ("", ..) => format!("{}: {}", t("Ignored", "Ignorowani"), list.join(", ")),
            (_, true, Some(_)) => format!("{mask} {}", if polish { "jest już ignorowany." } else { "is already ignored." }),
            (_, false, None) => format!("{mask} {}", if polish { "nie ma na liście ignorowanych." } else { "is not on the ignore list." }),
            (_, true, None) => {
                let ignored = [list.clone(), vec![mask.to_string()]].concat();
                self.set_client(Client { ignored, ..self.client.clone() });
                if polish {
                    format!("Ignorujesz teraz {mask}.")
                } else {
                    format!("Now ignoring {mask}.")
                }
            }
            (_, false, Some(place)) => {
                let mut ignored = list.clone();
                ignored.remove(place);
                self.set_client(Client { ignored, ..self.client.clone() });
                if polish {
                    format!("Przestajesz ignorować {mask}.")
                } else {
                    format!("No longer ignoring {mask}.")
                }
            }
        };
        if let Some(session) = self.sessions.get_mut(self.active) {
            session.model.note(&session.model.active.clone(), answer);
        }
    }
}

/// Lets the user choose where to save the file.
async fn save(content: String, passwords: bool) -> Result<bool, String> {
    let kind = if passwords { "full" } else { "no-passwords" };
    let name = format!("luna-irc-{kind}-{}.json", chrono::Local::now().format("%Y-%m-%d"));
    let Some(file) = rfd::AsyncFileDialog::new().add_filter("JSON", &["json"]).set_file_name(name).save_file().await else {
        return Ok(false);
    };
    let path = file.path();
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Err(path.display().to_string()) };
    servers::write(folder, &name.to_string_lossy(), content.as_bytes()).map_err(|error| error.to_string())?;
    Ok(true)
}

async fn open() -> Result<Option<Import>, String> {
    let Some(file) = rfd::AsyncFileDialog::new().add_filter("JSON", &["json"]).pick_file().await else { return Ok(None) };
    let text = std::fs::read_to_string(file.path()).map_err(|error| error.to_string())?;
    Import::read(&text).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_travel_to_another_computer_and_can_be_forgotten() {
        let root = |name: &str| std::env::temp_dir().join(format!("luna-settings-{name}-{}", servers::new_id()));
        let (here, there) = (root("a"), root("b"));
        let saved = r##"[{"id":"s1","host":"h","port":1,"nick":"me","connect":false,"password":"pw","channels":["#a","#b"]},{"id":"s2","host":"other","port":1,"nick":"me","connect":false}]"##;
        std::fs::create_dir_all(here.join("luna-native")).unwrap();
        std::fs::write(here.join("luna-native/servers.json"), saved).unwrap();
        let mut app = App::load(here.clone());
        let edit = |app: &mut App, edit| drop(app.update(Message::Edit(edit)));
        let _ = app.update(Message::Settings);
        let paste = |text: &str| Action::Edit(iced::widget::text_editor::Edit::Paste(std::sync::Arc::new(text.into())));
        edit(&mut app, Edit::Words(paste("deploy\n\n deploy \nbuild failed")));
        edit(&mut app, Edit::Ignored(paste("spammer")));
        assert_eq!((app.client.words.len(), app.client.ignored.as_slice()), (2, ["spammer".to_string()].as_slice()));
        app.ignore(true, "Eve");
        app.ignore(true, "eve");
        app.ignore(false, "SPAMMER");
        assert_eq!(app.client.ignored, ["Eve"]);
        let _ = app.update(Message::Client(Client { compact: true, ..app.client.clone() }.into()));
        edit(&mut app, Edit::Skip("s2".into(), None));
        edit(&mut app, Edit::Skip("s1".into(), Some("#a".into())));

        std::fs::create_dir_all(there.join("com.diirc.app/logs/s1")).unwrap();
        let mut other = App::load(there.clone());
        let _ = other.update(Message::Settings);
        for _ in 0..2 {
            edit(&mut other, Edit::Opened(Import::read(&app.export()).map(Some)));
        }
        let outcome = other.settings.as_ref().unwrap().outcome.clone().unwrap();
        assert!(outcome.0, "{outcome:?}");
        let again = App::load(there.clone());
        assert!(again.client.compact && again.client.words.is_empty());
        let server = &again.sessions[0].server;
        assert_eq!((again.sessions.len(), server.channels.as_slice(), server.password.as_str()), (1, ["#b".to_string()].as_slice(), ""));
        assert_eq!(server.luna_logs, None, "with the old history from this computer, which has the same id");

        std::fs::create_dir_all(there.join("luna-native/logs/s1")).unwrap();
        edit(&mut other, Edit::ConfirmReset);
        assert!(other.sessions.is_empty() && other.form.is_some() && other.settings.is_none());
        assert_eq!(App::load(there.clone()).client, Client::default());
        assert!(there.join("luna-native/logs/s1").is_dir(), "the history stays");
        for root in [here, there] {
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
