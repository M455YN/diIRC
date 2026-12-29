//! Chat history on disk, one file per conversation, in the format of the Tauri client:
//! `[2026-12-29 16:00:00] <nick> text`, optionally followed by U+001E and JSON metadata.
//! The Tauri client's own logs are only read, never written.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::reply::Reply;

/// Sender of joins, parts and other events, as in the Tauri client.
pub const SYSTEM: &str = "System";
const META: char = '\u{1e}';

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// Local time, `YYYY-MM-DD HH:MM:SS`.
    pub time: String,
    pub sender: String,
    /// Empty in a line that only brings the id of a message above it, by the same sender and with the same time.
    pub text: String,
    /// The id the server gave to the message.
    pub id: Option<String>,
    pub reply: Option<Reply>,
}

/// The metadata at the end of a line, with the names of the Tauri client.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Meta {
    #[serde(skip_serializing_if = "Option::is_none")]
    m: Option<String>,
    /// The answered message: its id, author and text.
    #[serde(skip_serializing_if = "Option::is_none")]
    r: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rn: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rp: Option<String>,
}

#[derive(Debug, Default)]
pub struct History {
    own: PathBuf,
    luna: Option<PathBuf>,
    files: HashMap<String, File>,
}

impl History {
    pub fn new(own: PathBuf, luna: Option<PathBuf>) -> Self {
        Self { own, luna, files: HashMap::new() }
    }

    /// The newest `count` entries of a conversation, from both clients.
    pub fn load(&self, target: &str, count: usize) -> io::Result<Vec<Entry>> {
        let mut entries = match self.luna.as_deref().and_then(|dir| luna_file(dir, target)) {
            Some(path) => tail(&path, count)?,
            None => Vec::new(),
        };
        // Both clients may have been running at the same time.
        let key = |entry: &Entry| (entry.time.clone(), entry.sender.clone(), entry.text.clone());
        let seen: HashSet<_> = entries.iter().map(key).collect();
        // An own message can take two lines, the other one with its id.
        let own = tail(&self.own.join(file_name(target)), count * 2)?;
        entries.extend(own.into_iter().filter(|entry| !seen.contains(&key(entry))));
        entries.sort_by(|a, b| a.time.cmp(&b.time));
        entries.drain(..entries.len().saturating_sub(count));
        Ok(entries)
    }

    pub fn append(&mut self, target: &str, entry: &Entry) -> io::Result<()> {
        let name = file_name(target);
        if !self.files.contains_key(&name) {
            std::fs::create_dir_all(&self.own)?;
            let file = File::options().create(true).append(true).open(self.own.join(&name))?;
            self.files.insert(name.clone(), file);
        }
        let text = entry.text.replace(['\r', '\n', META], " ");
        let reply = entry.reply.clone().unwrap_or_default();
        let some = |text: String| Some(text).filter(|text| !text.is_empty());
        let meta = Meta { m: entry.id.clone(), r: reply.id, rn: some(reply.nick), rp: some(reply.preview) };
        let meta = if entry.id.is_some() || entry.reply.is_some() { format!("{META}{}", serde_json::to_string(&meta)?) } else { String::new() };
        (&self.files[&name]).write_all(format!("[{}] <{}> {text}{meta}\n", entry.time, entry.sender).as_bytes())
    }
}

/// `#Chan` -> `#chan.log`, `Bob|away` -> `@bob%7caway.log`. Unlike in the Tauri client two
/// conversations never share a file, and the `@` avoids names reserved by Windows (`con`, `nul`).
fn file_name(target: &str) -> String {
    let mut name = String::from(if crate::model::is_channel(target) { "" } else { "@" });
    for byte in target.to_lowercase().bytes() {
        match byte {
            b'a'..=b'z' | b'0'..=b'9' | b'#' | b'-' | b'_' | b'.' => name.push(byte.into()),
            _ => name.push_str(&format!("%{byte:02x}")),
        }
    }
    name + ".log"
}

/// Same rule as `safe_log_component` in src-tauri; the letter case can differ on Linux.
fn luna_file(dir: &Path, target: &str) -> Option<PathBuf> {
    let safe: String = target
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "-_.#".contains(c) { c } else { '_' })
        .collect();
    let name = format!("{}.log", safe.trim_matches('.'));
    let mut files = std::fs::read_dir(dir).ok()?.flatten();
    files.find(|file| file.file_name().eq_ignore_ascii_case(&name)).map(|file| file.path())
}

/// Reads the last `count` lines without loading the whole file.
fn tail(path: &Path, count: usize) -> io::Result<Vec<Entry>> {
    const CHUNK: u64 = 64 * 1024;
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut start = file.metadata()?.len();
    let mut data = Vec::new();
    while start > 0 && data.iter().filter(|byte| **byte == b'\n').count() <= count {
        let size = start.min(CHUNK);
        start -= size;
        file.seek(SeekFrom::Start(start))?;
        let mut chunk = vec![0; size as usize];
        file.read_exact(&mut chunk)?;
        chunk.append(&mut data);
        data = chunk;
    }
    let text = String::from_utf8_lossy(&data);
    let lines: Vec<&str> = text.lines().collect();
    let mut entries: Vec<Entry> = Vec::new();
    for entry in lines[lines.len().saturating_sub(count)..].iter().filter_map(|line| parse(line)) {
        if !entry.text.is_empty() || entry.id.is_none() {
            entries.push(entry);
            continue;
        }
        // The server confirms messages in the order they were sent, soon after.
        let recent = entries.len().saturating_sub(100);
        let is_same = |other: &&mut Entry| other.id.is_none() && (&other.time, &other.sender) == (&entry.time, &entry.sender);
        if let Some(message) = entries[recent..].iter_mut().find(is_same) {
            message.id = entry.id;
        }
    }
    Ok(entries)
}

fn parse(line: &str) -> Option<Entry> {
    let (time, rest) = line.strip_prefix('[')?.split_once("] <")?;
    let (sender, text) = rest.split_once("> ")?;
    let (text, meta) = text.split_once(META).unwrap_or((text, ""));
    let Meta { m, r, rn, rp } = serde_json::from_str(meta).unwrap_or_default();
    // A nick alone only means that the text starts with it.
    let reply = (r.is_some() || rp.is_some()).then(|| Reply { id: r, nick: rn.unwrap_or_default(), preview: rp.unwrap_or_default() });
    Some(Entry { time: time.into(), sender: sender.into(), text: text.into(), id: m, reply })
}

/// A server folder in the logs of the Tauri client. The folder names are random ids, so the user
/// recognizes a server by its conversations.
#[derive(Debug, Clone, PartialEq)]
pub struct LunaFolder {
    pub id: String,
    conversations: Vec<String>,
}

impl fmt::Display for LunaFolder {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let shown = self.conversations.len().min(3);
        write!(f, "{}", self.conversations[..shown].join(", "))?;
        match self.conversations.len() - shown {
            0 => Ok(()),
            more => write!(f, " and {more} more"),
        }
    }
}

pub fn luna_folders(logs: &Path) -> Vec<LunaFolder> {
    let folders = std::fs::read_dir(logs).into_iter().flatten().flatten();
    let mut folders: Vec<LunaFolder> = folders
        .filter_map(|folder| {
            let mut conversations: Vec<String> = std::fs::read_dir(folder.path())
                .ok()?
                .flatten()
                .filter_map(|file| file.file_name().to_str()?.strip_suffix(".log").map(str::to_string))
                .collect();
            // `#` sorts before letters, so channels come first.
            conversations.sort();
            let id = folder.file_name().to_str()?.to_string();
            (!conversations.is_empty()).then_some(LunaFolder { id, conversations })
        })
        .collect();
    folders.sort_by_key(ToString::to_string);
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(time: &str, sender: &str, text: &str) -> Entry {
        Entry { time: format!("2026-12-29 {time}"), sender: sender.into(), text: text.into(), ..Entry::default() }
    }

    fn texts(history: &History, target: &str, count: usize) -> Vec<String> {
        history.load(target, count).unwrap().into_iter().map(|entry| entry.text).collect()
    }

    #[test]
    fn merges_logs_of_both_clients_and_never_writes_to_the_old_ones() {
        let dir = std::env::temp_dir().join(format!("luna-history-{}", crate::servers::new_id()));
        let luna = dir.join("luna");
        std::fs::create_dir_all(&luna).unwrap();
        let old = "[2026-12-29 10:00:00] <al> first\u{1e}{\"m\":\"x\"}     \n[2026-12-29 10:00:02] <al> both\nbroken line\n";
        std::fs::write(luna.join("#Chan_x.log"), old).unwrap();

        let mut history = History::new(dir.join("own"), Some(luna.clone()));
        for new in [entry("10:00:01", "bob", "between"), entry("10:00:02", "al", "both"), entry("10:00:03", "bob", "a\nb")] {
            history.append("#chan/x", &new).unwrap();
        }
        assert_eq!(texts(&history, "#chan/x", 100), ["first", "between", "both", "a b"]);
        assert_eq!(texts(&history, "#CHAN/x", 2), ["both", "a b"]);
        assert_eq!(texts(&history, "#other", 100), [""; 0]);
        assert_eq!(std::fs::read_to_string(luna.join("#Chan_x.log")).unwrap(), old);
        assert_eq!(luna_folders(&dir)[0].to_string(), "#Chan_x");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn long_files_are_read_from_the_end() {
        let dir = std::env::temp_dir().join(format!("luna-tail-{}", crate::servers::new_id()));
        let mut history = History::new(dir.clone(), None);
        for i in 0..5000 {
            history.append("bob", &entry("10:00:00", "bob", &format!("żółw {i} {}", "x".repeat(60)))).unwrap();
        }
        let loaded = texts(&history, "bob", 1500);
        assert_eq!(loaded.len(), 1500);
        assert!(loaded[0].starts_with("żółw 3500 ") && loaded[1499].starts_with("żółw 4999 "));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_conversation_has_its_own_safe_file() {
        assert_eq!(file_name("#Chan"), "#chan.log");
        assert_eq!(file_name("con"), "@con.log");
        assert_eq!(file_name("#../x"), "#..%2fx.log");
        assert_ne!(file_name("bob|"), file_name("bob^"));
    }
}
