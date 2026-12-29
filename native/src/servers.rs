//! What is saved in the data folder: the servers in `servers.json`, the settings of the client in `client.json`
//! and the sites links open without asking in `trusted-sites.json`.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::commands::Custom;

const TRUSTED: &str = "trusted-sites.json";

const CLIENT: &str = "client.json";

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
    pub channels: Vec<String>,
    /// Folder with the history of the Tauri client, inside its `logs` folder.
    pub luna_logs: Option<String>,
    /// Whether to connect when the app starts.
    pub connect: bool,
    /// Whether to connect again after the connection is lost.
    pub reconnect: bool,
    /// Whether messages of old bouncers start with their time.
    pub znc_times: bool,
    /// Commands run after connecting, one per line.
    pub startup: String,
    /// What is None in these three comes from the settings of the client.
    pub motd: Option<Motd>,
    pub names: Option<Names>,
    pub fold_images: Option<bool>,
    /// Fingerprint of the message of the day that was shown last.
    pub motd_seen: Option<u64>,
    pub commands: Vec<Custom>,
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
            channels: Vec::new(),
            luna_logs: None,
            connect: true,
            reconnect: true,
            znc_times: false,
            startup: String::new(),
            motd: None,
            names: None,
            fold_images: None,
            motd_seen: None,
            commands: Vec::new(),
        }
    }
}

impl Server {
    pub fn title(&self) -> &str {
        if self.name.is_empty() { &self.host } else { &self.name }
    }

    /// Whether a connection made with the other settings is still right.
    pub fn same_connection(&self, other: &Self) -> bool {
        let key = |server: &Self| {
            let Self { host, port, tls, nick, other_nicks, password, username, real_name, .. } = server.clone();
            (host, port, tls, nick, other_nicks, password, username, real_name)
        };
        key(self) == key(other)
    }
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

/// Settings of the client, for all servers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Client {
    /// Whether links show what is behind them, which tells their sites the address of this computer.
    pub previews: bool,
    pub motd: Motd,
    pub names: Names,
    pub fold_images: bool,
    pub uploads: Uploads,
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
        Self { previews: true, motd: Motd::Changed, names: Names::Nick, fold_images: false, uploads: Uploads::default() }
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
    std::env::var_os("LUNA_NATIVE_DATA")
        .map(PathBuf::from)
        .or_else(dirs::data_dir)
        .unwrap_or_default()
}

pub fn new_id() -> String {
    format!("{:x}", chrono::Utc::now().timestamp_micros())
}

/// Returns the servers, and a message when the file was unreadable. Such a file is kept under
/// another name, so the next save does not destroy it.
pub fn load(dir: &Path) -> (Vec<Server>, Option<String>) {
    let path = dir.join("servers.json");
    let error = match std::fs::read_to_string(&path) {
        Ok(json) => match serde_json::from_str(&json) {
            Ok(servers) => return (servers, None),
            Err(error) => error.to_string(),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => return (Vec::new(), None),
        Err(error) => error.to_string(),
    };
    let kept = dir.join(format!("servers-broken-{}.json", new_id()));
    let _ = std::fs::rename(&path, &kept);
    (Vec::new(), Some(format!("The server list could not be read ({error}). It was kept as {}", kept.display())))
}

pub fn save(dir: &Path, servers: &[Server]) -> io::Result<()> {
    write(dir, "servers.json", &serde_json::to_vec_pretty(servers)?)
}

/// An unreadable list only means that Luna asks again.
pub fn load_trusted(dir: &Path) -> BTreeSet<String> {
    let json = std::fs::read_to_string(dir.join(TRUSTED)).unwrap_or_default();
    serde_json::from_str(&json).unwrap_or_default()
}

pub fn save_trusted(dir: &Path, hosts: &BTreeSet<String>) -> io::Result<()> {
    write(dir, TRUSTED, &serde_json::to_vec_pretty(hosts)?)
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
