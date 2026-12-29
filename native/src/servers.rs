//! What is saved in the data folder: the servers in `servers.json` and the sites links open without asking in `trusted-sites.json`.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const TRUSTED: &str = "trusted-sites.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Server {
    /// Also the name of the folder with this server's history.
    pub id: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub nick: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub channels: Vec<String>,
    /// Folder with the history of the Tauri client, inside its `logs` folder.
    #[serde(default)]
    pub luna_logs: Option<String>,
    /// Whether to connect when the app starts.
    pub connect: bool,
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

fn write(dir: &Path, name: &str, content: &[u8]) -> io::Result<()> {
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
            host: "irc.test".into(),
            port: 6697,
            tls: true,
            nick: "me".into(),
            password: "zażółć".into(),
            channels: vec!["#a".into()],
            luna_logs: None,
            connect: true,
        };
        save(&dir, &[server.clone()]).unwrap();
        save(&dir, &[server.clone()]).unwrap();
        assert_eq!(load(&dir), (vec![server], None));

        assert!(load_trusted(&dir).is_empty());
        let trusted = BTreeSet::from(["a.pl".to_string()]);
        save_trusted(&dir, &trusted).unwrap();
        assert_eq!(load_trusted(&dir), trusted);

        std::fs::write(dir.join("servers.json"), "{oops").unwrap();
        assert!(load(&dir).1.is_some());
        let kept = std::fs::read_dir(&dir).unwrap().flatten().find(|f| f.file_name().to_string_lossy().contains("broken"));
        assert_eq!(std::fs::read_to_string(kept.unwrap().path()).unwrap(), "{oops");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
