//! What is saved in the data folder: the servers in `servers.json`, the settings of the client in `client.json`
//! and the sites links open without asking in `trusted-sites.json`.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::commands::Custom;
use crate::reply;

const TRUSTED: &str = "trusted-sites.json";

const CLIENT: &str = "client.json";
pub const FILE: &str = "servers.json";

/// Fields missing in an older file get their default value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    /// Also the name of the folder with this server's history.
    pub id: String,
    /// Shown instead of the host, when there is one.
    pub name: String,
    /// A small square PNG in base64.
    pub logo: Option<String>,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub nick: String,
    /// Tried in this order when the nick is taken.
    pub other_nicks: Vec<String>,
    pub password: String,
    /// The nick is used when these two are empty.
    pub username: String,
    pub real_name: String,
    /// For logging in with SASL; the nick is used when only the password is there.
    pub account: String,
    pub account_password: String,
    pub channels: Vec<String>,
    /// The nicks of open private conversations.
    pub private: Vec<String>,
    /// Folder with the history, when it is not named after the id.
    pub luna_logs: Option<String>,
    /// Whether to connect when the app starts.
    pub connect: bool,
    /// Whether to connect again after the connection is lost.
    pub reconnect: bool,
    /// Whether messages of old bouncers start with their time.
    pub znc_times: bool,
    /// Commands run after connecting, one per line.
    pub startup: String,
    /// What is None in these four comes from the settings of the client.
    pub motd: Option<Motd>,
    pub names: Option<Names>,
    pub fold_images: Option<bool>,
    pub replies: Option<reply::Mode>,
    /// Fingerprint of the message of the day that was shown last.
    pub motd_seen: Option<u64>,
    pub commands: Vec<Custom>,
    /// Whether pictures of people are shown and ours is shared.
    pub avatars: bool,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            logo: None,
            host: "127.0.0.1".into(),
            port: 6667,
            tls: false,
            nick: "User".into(),
            other_nicks: Vec::new(),
            password: String::new(),
            username: String::new(),
            real_name: String::new(),
            account: String::new(),
            account_password: String::new(),
            channels: Vec::new(),
            private: Vec::new(),
            luna_logs: None,
            connect: true,
            reconnect: true,
            znc_times: false,
            startup: String::new(),
            motd: None,
            names: None,
            fold_images: None,
            replies: None,
            motd_seen: None,
            commands: Vec::new(),
            avatars: false,
        }
    }
}

impl Server {
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.host
        } else {
            &self.name
        }
    }

    /// The password of a channel. It is kept as the command that joins with it, which the Tauri client understands too.
    pub fn key(&self, channel: &str) -> Option<&str> {
        self.startup.lines().find_map(|line| join_with_key(line).filter(|(name, _)| name.eq_ignore_ascii_case(channel))).map(|(_, key)| key)
    }

    pub fn set_key(&mut self, channel: &str, key: Option<&str>) {
        if self.key(channel) == key {
            return;
        }
        let other = |line: &&str| join_with_key(line).is_none_or(|(name, _)| !name.eq_ignore_ascii_case(channel));
        let mut lines: Vec<String> = self.startup.lines().filter(other).map(String::from).collect();
        lines.extend(key.map(|key| format!("/join {channel} {key}")));
        self.startup = lines.join("\n");
    }

    /// Whether a connection made with the other settings is still right.
    pub fn same_connection(&self, other: &Self) -> bool {
        let key = |server: &Self| {
            let Self { host, port, tls, nick, other_nicks, password, username, real_name, account, account_password, .. } = server.clone();
            (host, port, tls, nick, other_nicks, password, username, real_name, account, account_password)
        };
        key(self) == key(other)
    }
}

/// Reads `/join #channel key`.
fn join_with_key(line: &str) -> Option<(&str, &str)> {
    let mut words = line.trim().trim_start_matches('/').split_whitespace();
    let is_join = words.next()?.eq_ignore_ascii_case("join");
    let (channel, key) = (words.next()?, words.next()?);
    (is_join && words.next().is_none() && !channel.contains(',')).then_some((channel, key))
}

/// When to show the message of the day.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Motd {
    Changed,
    Always,
    Never,
}

/// What people are called in the chat.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Names {
    Nick,
    RealName,
    Username,
}

/// How the colours are chosen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Colors {
    System,
    Light,
    Dark,
    Oled,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Language {
    System,
    English,
    Polish,
}

/// How times are shown in the chat.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Dates {
    Default,
    Iso,
    Us,
    European,
    Time,
    Custom,
}

impl Dates {
    pub const ALL: [Self; 6] = [Self::Default, Self::Iso, Self::Us, Self::European, Self::Time, Self::Custom];

    pub fn pattern(self, custom: &str) -> &str {
        match self {
            Self::Default => "d MMM yyyy, HH:mm",
            Self::Iso => "yyyy-MM-dd HH:mm:ss",
            Self::Us => "MM/dd/yyyy, h:mm a",
            Self::European => "dd.MM.yyyy HH:mm",
            Self::Time => "HH:mm:ss",
            Self::Custom => custom,
        }
    }
}

/// When the state of the connection is shown.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Status {
    Always,
    Problems,
    Never,
}

/// How a nick completed with Tab is written.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Completion {
    Plain,
    Colon,
    Comma,
    At,
    Arrow,
    Hyphen,
    Brackets,
    Custom,
}

impl Completion {
    pub const ALL: [Self; 8] = [Self::Plain, Self::Colon, Self::Comma, Self::At, Self::Arrow, Self::Hyphen, Self::Brackets, Self::Custom];

    pub fn write(self, nick: &str, custom: &str) -> String {
        let pattern = match self {
            Self::Plain => "{nick} ",
            Self::Colon => "{nick}: ",
            Self::Comma => "{nick}, ",
            Self::At => "@{nick} ",
            Self::Arrow => "{nick} > ",
            Self::Hyphen => "{nick} - ",
            Self::Brackets => "[{nick}] ",
            Self::Custom if custom.contains("{nick}") => custom,
            Self::Custom => "{nick}: ",
        };
        pattern.replace("{nick}", nick)
    }
}

/// What happens with new versions at the start.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Updates {
    Install,
    Ask,
    Off,
}

/// Where new versions come from.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Channel {
    Official,
    /// The one this program is published on.
    Skipahead,
    Custom,
}

/// A header sent only to addresses that start with `url`, for images behind a password.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub url: String,
    pub name: String,
    pub value: String,
}

/// Settings of the client, for all servers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Client {
    pub language: Language,
    pub colors: Colors,
    /// One dense line for every message.
    pub compact: bool,
    /// Every opened conversation gets a tile of its own.
    pub tiles: bool,
    /// The size of messages with nothing but emoji; 0 shows them like other texts.
    pub emoji_size: u8,
    pub names: Names,
    pub dates: Dates,
    pub custom_date: String,
    pub group_roles: bool,
    /// The order of private conversations.
    pub recent_first: bool,
    pub unread_first: bool,
    pub alphabetical: bool,
    pub status: Status,

    pub markdown: bool,
    pub draft_preview: bool,
    pub command_hints: bool,
    pub completion: Completion,
    pub custom_completion: String,
    pub replies: reply::Mode,
    /// For new servers.
    pub nick: String,
    pub quit: String,
    pub away: String,
    pub send_typing: bool,
    pub confirm_leave: bool,

    /// Which `events::Kind` are shown.
    pub events: [bool; 5],
    pub fold_events: bool,
    pub highlight: bool,
    pub words: Vec<String>,
    pub ignored: Vec<String>,
    pub scroll_to_new: bool,
    pub motd: Motd,

    /// Saved under a new name, so that the old default, on, does not stay.
    #[serde(rename = "ask_before_links")]
    pub ask_links: bool,
    /// Whether links show what is behind them, which tells their sites the address of this computer.
    pub previews: bool,
    pub fold_images: bool,
    pub motd_previews: bool,
    pub pages: bool,
    pub uploads: Uploads,
    pub headers: Vec<Header>,

    pub updates: Updates,
    pub channel: Channel,
    pub custom_update_url: String,
    /// The public key of Minisign that signs those versions; empty for that of this program.
    pub custom_update_key: String,
    /// The channel was changed and nothing was installed since, so its newest version is offered even when it is older.
    pub channel_switched: bool,

    /// Whether other Lunas are told about this one, which the features below need.
    pub announce: bool,
    /// Pictures of people, also turned on for each server.
    pub avatars: bool,
    /// Whether messages can be sent on to another channel.
    pub forward: bool,
}

impl Client {
    /// The words to mark, when that is turned on.
    pub fn marked_words(&self) -> &[String] {
        if self.highlight {
            &self.words
        } else {
            &[]
        }
    }
}

/// Where attached files are sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Uploads {
    pub to: Host,
    /// How long Litterbox keeps a file.
    pub hours: u8,
    /// The address of a Pomf server; empty for pomf.cat.
    pub pomf: String,
}

impl Default for Uploads {
    fn default() -> Self {
        Self { to: Host::Litterbox, hours: 24, pomf: String::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Host {
    Disabled,
    Litterbox,
    Pomf,
}

impl Default for Client {
    fn default() -> Self {
        Self {
            language: Language::System,
            colors: Colors::Dark,
            compact: false,
            tiles: false,
            emoji_size: 42,
            names: Names::Nick,
            dates: Dates::Default,
            custom_date: "yyyy/MM/dd HH:mm".into(),
            group_roles: true,
            recent_first: true,
            unread_first: true,
            alphabetical: false,
            status: Status::Always,
            markdown: true,
            draft_preview: true,
            command_hints: true,
            completion: Completion::Plain,
            custom_completion: "{nick}: ".into(),
            replies: reply::Mode::Both,
            nick: String::new(),
            quit: String::new(),
            away: String::new(),
            send_typing: true,
            confirm_leave: true,
            events: [true; 5],
            fold_events: true,
            highlight: true,
            words: Vec::new(),
            ignored: Vec::new(),
            scroll_to_new: false,
            motd: Motd::Changed,
            ask_links: false,
            previews: true,
            fold_images: false,
            motd_previews: false,
            pages: true,
            uploads: Uploads::default(),
            headers: Vec::new(),
            updates: Updates::Ask,
            channel: Channel::Skipahead,
            custom_update_url: String::new(),
            custom_update_key: String::new(),
            channel_switched: false,
            announce: true,
            avatars: false,
            forward: false,
        }
    }
}

/// An unreadable file only brings back the default settings.
pub fn load_client(dir: &Path) -> Client {
    let json = std::fs::read_to_string(dir.join(CLIENT)).unwrap_or_default();
    serde_json::from_str(&json).unwrap_or_default()
}

pub fn save_client(dir: &Path, client: &Client) -> io::Result<()> {
    write(dir, CLIENT, &serde_json::to_vec_pretty(client)?)
}

/// Parent of all data folders. `LUNA_NATIVE_DATA` replaces it in tests, away from the real data.
pub fn data_root() -> PathBuf {
    std::env::var_os("LUNA_NATIVE_DATA").map(PathBuf::from).or_else(dirs::data_dir).unwrap_or_default()
}

pub fn new_id() -> String {
    format!("{:x}", chrono::Utc::now().timestamp_micros())
}

/// Returns the servers, and a message when the file was unreadable. Such a file is kept under
/// another name, so the next save does not destroy it.
pub fn load(dir: &Path) -> (Vec<Server>, Option<String>) {
    load_list(dir, FILE, "The server list")
}

/// `what` names the list in the message.
pub fn load_list<T: serde::de::DeserializeOwned>(dir: &Path, name: &str, what: &str) -> (Vec<T>, Option<String>) {
    let path = dir.join(name);
    let error = match std::fs::read_to_string(&path) {
        Ok(json) => match serde_json::from_str(&json) {
            Ok(list) => return (list, None),
            Err(error) => error.to_string(),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => return (Vec::new(), None),
        Err(error) => error.to_string(),
    };
    let kept = dir.join(format!("{}-broken-{}.json", name.trim_end_matches(".json"), new_id()));
    let _ = std::fs::rename(&path, &kept);
    (Vec::new(), Some(format!("{what} could not be read ({error}). It was kept as {}", kept.display())))
}

pub fn save(dir: &Path, servers: &[Server]) -> io::Result<()> {
    write(dir, FILE, &serde_json::to_vec_pretty(servers)?)
}

/// An unreadable list only means that Luna asks again.
pub fn load_trusted(dir: &Path) -> BTreeSet<String> {
    let json = std::fs::read_to_string(dir.join(TRUSTED)).unwrap_or_default();
    serde_json::from_str(&json).unwrap_or_default()
}

pub fn save_trusted(dir: &Path, hosts: &BTreeSet<String>) -> io::Result<()> {
    write(dir, TRUSTED, &serde_json::to_vec_pretty(hosts)?)
}

/// Forgets all settings and servers. The history stays.
pub fn reset(dir: &Path) -> io::Result<()> {
    for name in [crate::handover::FILE, CLIENT, TRUSTED, crate::alerts::FILE, crate::luna::FILE, crate::reactions::FILE, FILE] {
        match std::fs::remove_file(dir.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

pub fn write(dir: &Path, name: &str, content: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!("{name}.tmp"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // The server list holds passwords. On Windows the user's data folder is already private.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(content)?;
    file.sync_all()?;
    // Renaming replaces the old file in one step, so a crash cannot leave half a file.
    std::fs::rename(temporary, dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_survive_a_restart_and_a_broken_file_is_kept() {
        let dir = std::env::temp_dir().join(format!("luna-servers-{}", new_id()));
        assert_eq!(load(&dir), (vec![], None));
        let server = Server {
            id: "1".into(),
            password: "zażółć".into(),
            channels: vec!["#a".into()],
            motd: Some(Motd::Never),
            commands: crate::commands::parse(r#"{"trigger":"a","message":"b"}"#).unwrap(),
            ..Server::default()
        };
        save(&dir, &[server.clone()]).unwrap();
        save(&dir, &[server.clone()]).unwrap();
        assert_eq!(load(&dir), (vec![server], None));

        assert!(load_trusted(&dir).is_empty());
        let trusted = BTreeSet::from(["a.pl".to_string()]);
        save_trusted(&dir, &trusted).unwrap();
        assert_eq!(load_trusted(&dir), trusted);

        assert_eq!(load_client(&dir), Client::default());
        let client = Client { previews: false, names: Names::RealName, ..Client::default() };
        save_client(&dir, &client).unwrap();
        assert_eq!(load_client(&dir), client);
        // The question before links was on by default; the saved old value does not count.
        std::fs::write(dir.join(CLIENT), r#"{"ask_links":true}"#).unwrap();
        assert!(!load_client(&dir).ask_links);

        // Written by an earlier version.
        let old = r#"[{"id":"1","host":"h","port":1,"tls":true,"nick":"me","password":"","channels":[],"luna_logs":null,"previews":true,"connect":false}]"#;
        std::fs::write(dir.join("servers.json"), old).unwrap();
        let (servers, error) = load(&dir);
        assert_eq!((servers[0].title(), servers[0].tls, servers[0].connect, servers[0].reconnect, error), ("h", true, false, true, None));

        std::fs::write(dir.join("servers.json"), "{oops").unwrap();
        assert!(load(&dir).1.is_some());
        let kept = std::fs::read_dir(&dir).unwrap().flatten().find(|f| f.file_name().to_string_lossy().contains("broken"));
        assert_eq!(std::fs::read_to_string(kept.unwrap().path()).unwrap(), "{oops");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
