//! Chat history on disk, one file per conversation, in the format of the Tauri client:
//! `[2026-12-29 16:00:00] <nick> text`, optionally followed by U+001E and JSON metadata.
//! Both clients write to the same files, so a conversation goes on in either of them.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};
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

/// The files of one server, shared with the Tauri client.
#[derive(Debug, Clone, Default)]
pub struct History {
    shared: PathBuf,
    /// Where older versions of this client kept their own; emptied by `adopt`.
    old: PathBuf,
    /// Between `hold` and `flush`: the lines still to be written, by conversation.
    held: RefCell<Option<Vec<(String, String)>>>,
}

impl History {
    pub fn new(old: PathBuf, shared: PathBuf) -> Self {
        Self { shared, old, held: RefCell::default() }
    }

    /// Collects what is appended until `flush`. Opening a file costs far more than writing a line.
    pub fn hold(&self) {
        self.held.borrow_mut().get_or_insert_default();
    }

    /// Writes what was collected.
    pub fn flush(&self) -> io::Result<()> {
        let held = self.held.take().unwrap_or_default();
        // One file that cannot be written does not keep the others from it.
        held.into_iter().map(|(target, lines)| self.write(&target, &lines)).fold(Ok(()), io::Result::and)
    }

    /// Moves what older versions wrote into the shared files. When that fails, `load` still finds it.
    pub fn adopt(&self) -> io::Result<()> {
        merge(&self.old, &self.shared)
    }

    /// The newest `count` entries of a conversation.
    pub fn load(&self, target: &str, count: usize) -> io::Result<Vec<Entry>> {
        self.flush_held()?;
        let mut entries = tail(&luna_file(&self.shared, target), count)?;
        let old = tail(&self.old.join(old_name(target)), count)?;
        if !old.is_empty() {
            let seen: HashSet<_> = entries.iter().map(key).collect();
            entries.extend(old.into_iter().filter(|entry| !seen.contains(&key(entry))));
            entries.sort_by(|a, b| a.time.cmp(&b.time));
            entries.drain(..entries.len().saturating_sub(count));
        }
        Ok(entries)
    }

    /// Goes through a whole conversation without keeping it in memory.
    pub fn each(&self, target: &str, mut act: impl FnMut(Entry)) -> io::Result<()> {
        self.flush_held()?;
        if self.old.join(old_name(target)).exists() {
            self.load(target, usize::MAX)?.into_iter().for_each(act);
            return Ok(());
        }
        let file = match File::open(luna_file(&self.shared, target)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut file = io::BufReader::with_capacity(64 * 1024, file);
        let mut line = Vec::new();
        while file.read_until(b'\n', &mut line)? > 0 {
            if let Some(entry) = parse(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n'])) {
                act(entry);
            }
            line.clear();
        }
        Ok(())
    }

    /// `own` leaves room for the id that the server gives to our message a moment later.
    pub fn append(&self, target: &str, entry: &Entry, own: bool) -> io::Result<()> {
        let line = write(entry, own)?;
        if let Some(held) = self.held.borrow_mut().as_mut() {
            match held.iter_mut().find(|(other, _)| other.eq_ignore_ascii_case(target)) {
                Some((_, lines)) => lines.push_str(&line),
                None => held.push((target.into(), line)),
            }
            return Ok(());
        }
        self.write(target, &line)
    }

    /// Before the files are read or changed. Goes on collecting.
    fn flush_held(&self) -> io::Result<()> {
        let is_held = self.held.borrow().is_some();
        let result = self.flush();
        if is_held {
            self.hold();
        }
        result
    }

    fn write(&self, target: &str, lines: &str) -> io::Result<()> {
        std::fs::create_dir_all(&self.shared)?;
        // Opened every time, because the Tauri client replaces the file when a message is edited.
        let mut file = File::options().create(true).append(true).open(luna_file(&self.shared, target))?;
        file.write_all(lines.as_bytes())
    }

    /// Adds the id of a message that is already there, without moving any line: the Tauri client knows lines by their place.
    pub fn confirm(&self, target: &str, time: &str, sender: &str, id: &str) -> io::Result<()> {
        const RECENT: u64 = 256 * 1024;
        self.flush_held()?;
        let mut file = File::options().read(true).write(true).open(luna_file(&self.shared, target))?;
        let mut place = file.metadata()?.len().saturating_sub(RECENT);
        file.seek(SeekFrom::Start(place))?;
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        for line in data.split_inclusive(|byte| *byte == b'\n') {
            let start = place;
            place += line.len() as u64;
            let Some(mark) = line.iter().position(|byte| *byte == META as u8) else { continue };
            let Some(entry) = std::str::from_utf8(line).ok().and_then(|line| parse(line.trim_end_matches(['\r', '\n']))) else { continue };
            // The server confirms messages in the order they were sent.
            if entry.id.is_some() || entry.time != time || entry.sender != sender {
                continue;
            }
            let old = line[mark + 1..].trim_ascii_end();
            let room = line[mark + 1..].iter().filter(|byte| !matches!(byte, b'\r' | b'\n')).count();
            // Keeps the fields that only the Tauri client uses.
            let Ok(mut meta) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(old) else { continue };
            meta.insert("m".into(), id.into());
            let mut json = serde_json::to_vec(&meta)?;
            if json.len() <= room {
                json.resize(room, b' ');
                file.seek(SeekFrom::Start(start + mark as u64 + 1))?;
                file.write_all(&json)?;
            }
            // shortcut: an id longer than the room is not kept, as in the Tauri client.
            break;
        }
        Ok(())
    }

    /// Wipes a message that was deleted. Its line stays, filled with spaces: both clients skip it, no other line moves,
    /// and a client that has the file open can go on writing.
    pub fn erase(&self, target: &str, id: &str) -> io::Result<()> {
        self.flush_held()?;
        let path = luna_file(&self.shared, target);
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut lines = Vec::new();
        let mut start = 0;
        for line in data.split_inclusive(|byte| *byte == b'\n') {
            let content = line.strip_suffix(b"\n").unwrap_or(line);
            lines.extend(parse(String::from_utf8_lossy(content).trim_end_matches('\r')).map(|entry| (start, content.len(), entry)));
            start += line.len();
        }
        let Some(at) = lines.iter().rposition(|(.., entry)| entry.id.as_deref() == Some(id)) else { return Ok(()) };
        let found = &lines[at].2;
        // An id written later stands in a line of its own, below the message.
        let is_message = |entry: &Entry| entry.id.is_none() && (&entry.time, &entry.sender) == (&found.time, &found.sender);
        let message = lines[..at].iter().find(|(.., entry)| found.text.is_empty() && is_message(entry));
        let mut file = File::options().write(true).open(path)?;
        for (start, length, _) in message.into_iter().chain([&lines[at]]) {
            file.seek(SeekFrom::Start(*start as u64))?;
            file.write_all(&vec![b' '; *length])?;
        }
        Ok(())
    }
}

fn key(entry: &Entry) -> (String, String, String) {
    (entry.time.clone(), entry.sender.clone(), entry.text.clone())
}

fn write(entry: &Entry, own: bool) -> io::Result<String> {
    /// As `MSGID_PATCH_RESERVE` in src-tauri.
    const ROOM: usize = 96;
    let text = entry.text.replace(['\r', '\n', META], " ");
    let reply = entry.reply.clone().unwrap_or_default();
    let some = |text: String| Some(text).filter(|text| !text.is_empty());
    let meta = Meta { m: entry.id.clone(), r: reply.id, rn: some(reply.nick), rp: some(reply.preview) };
    let room = if own && entry.id.is_none() { ROOM } else { 0 };
    let meta = if room > 0 || entry.id.is_some() || entry.reply.is_some() {
        format!("{META}{}{:room$}", serde_json::to_string(&meta)?, "")
    } else {
        String::new()
    };
    Ok(format!("[{}] <{}> {text}{meta}\n", entry.time, entry.sender))
}

/// Puts the logs of one folder into those of another, each message at its time. The files that were read stay under another name.
pub fn merge(from: &Path, to: &Path) -> io::Result<()> {
    let files = match std::fs::read_dir(from) {
        Ok(files) if from != to => files,
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => return Ok(()),
    };
    for file in files.flatten().map(|file| file.path()) {
        if file.extension().is_some_and(|extension| extension == "log") {
            merge_file(&file, to)?;
            std::fs::rename(&file, file.with_extension("log.merged"))?;
        }
    }
    Ok(())
}

fn merge_file(from: &Path, to: &Path) -> io::Result<()> {
    let target = conversation(&from.file_stem().unwrap_or_default().to_string_lossy());
    let path = luna_file(to, &target);
    let old = match std::fs::read(&path) {
        Ok(old) => old,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    // Another program that has the file open would go on writing to the one that is replaced.
    #[cfg(windows)]
    if !old.is_empty() {
        std::os::windows::fs::OpenOptionsExt::share_mode(File::options().read(true), 0).open(&path)?;
    }
    let lines: Vec<(&[u8], Option<Entry>)> =
        old.split_inclusive(|byte| *byte == b'\n').map(|line| (line, parse(String::from_utf8_lossy(line).trim_end()))).collect();
    // Without the space at the end, which `parse` above lost.
    let trimmed = |entry: &Entry| (entry.time.clone(), entry.sender.clone(), entry.text.trim_end().to_string());
    let seen: HashSet<_> = lines.iter().filter_map(|(_, entry)| entry.as_ref().map(trimmed)).collect();
    let mut new = tail(from, usize::MAX)?.into_iter().filter(|entry| !seen.contains(&trimmed(entry))).peekable();
    if new.peek().is_none() {
        return Ok(());
    }
    let mut merged = Vec::with_capacity(old.len());
    for (line, entry) in &lines {
        while let Some(new) = new.next_if(|new| entry.as_ref().is_some_and(|entry| new.time < entry.time)) {
            merged.extend(write(&new, false)?.bytes());
        }
        merged.extend(*line);
    }
    if merged.last().is_some_and(|byte| *byte != b'\n') {
        merged.push(b'\n');
    }
    for new in new {
        merged.extend(write(&new, false)?.bytes());
    }
    if !old.is_empty() {
        std::fs::write(from.with_extension("log.before"), &old)?;
    }
    crate::servers::write(to, &path.file_name().unwrap_or_default().to_string_lossy(), &merged)
}

/// How older versions named the files: `#Chan` -> `#chan.log`, `Bob|away` -> `@bob%7caway.log`.
fn old_name(target: &str) -> String {
    let mut name = String::from(if crate::model::is_channel(target) { "" } else { "@" });
    for byte in target.to_lowercase().bytes() {
        match byte {
            b'a'..=b'z' | b'0'..=b'9' | b'#' | b'-' | b'_' | b'.' => name.push(byte.into()),
            _ => name.push_str(&format!("%{byte:02x}")),
        }
    }
    name + ".log"
}

/// The other way round. The names of the Tauri client stay as they are.
fn conversation(name: &str) -> String {
    let mut parts = name.strip_prefix('@').unwrap_or(name).split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let code = part.get(..2).and_then(|code| u8::from_str_radix(code, 16).ok());
        bytes.extend(code);
        bytes.extend(part.get(2..).unwrap_or_default().bytes());
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Where the Tauri client keeps a conversation, by the rule of `safe_log_component` in src-tauri. The letter case can differ on Linux.
/// shortcut: `bob|` and `bob^` share a file, as there; both need another rule to change that.
fn luna_file(dir: &Path, target: &str) -> PathBuf {
    let safe: String = target.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.#".contains(c) { c } else { '_' }).collect();
    let safe = Some(safe.trim_matches('.')).filter(|safe| !safe.is_empty()).unwrap_or("unknown");
    let path = dir.join(format!("{safe}.log"));
    if path.exists() {
        return path;
    }
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let is_same = |file: &std::fs::DirEntry| path.file_name().is_some_and(|name| file.file_name().eq_ignore_ascii_case(name));
    files.map(|file| (is_same(&file), file.path())).find(|(same, _)| *same).map_or(path.clone(), |(_, found)| found)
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

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("luna-{name}-{}", crate::servers::new_id()))
    }

    #[test]
    fn logs_of_older_versions_move_into_the_shared_ones() {
        let dir = folder("history");
        let (old, shared) = (dir.join("old"), dir.join("luna"));
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        let first = "[2026-12-29 10:00:00] <al> first\u{1e}{\"m\":\"x\",\"i\":\"1\"}     \n";
        let last = "[2026-12-29 10:00:02] <al> both\nbroken line\n";
        std::fs::write(shared.join("#Chan_x.log"), format!("{first}{last}")).unwrap();
        let own = "[2026-12-29 10:00:01] <bob> between\n[2026-12-29 10:00:01] <bob> \u{1e}{\"m\":\"b\"}\n[2026-12-29 10:00:02] <al> both\n[2026-12-29 10:00:03] <bob> a b\n";
        std::fs::write(old.join("#chan%2fx.log"), own).unwrap();
        std::fs::write(old.join("@ala%7c.log"), "[2026-12-29 10:00:03] <ala|> hej\n").unwrap();

        let history = History::new(old.clone(), shared.clone());
        let expected = ["first", "between", "both", "a b"];
        assert_eq!(texts(&history, "#chan/x", 100), expected, "also before they are moved");
        history.adopt().unwrap();
        history.adopt().unwrap();
        assert_eq!(texts(&history, "#CHAN/x", 100), expected);
        assert_eq!(texts(&history, "#chan/x", 3), ["both", "a b"], "the broken line counts too");
        assert_eq!(texts(&history, "ala|", 100), ["hej"]);
        assert_eq!(texts(&history, "#other", 100), [""; 0]);
        let merged = "[2026-12-29 10:00:01] <bob> between\u{1e}{\"m\":\"b\"}\n";
        assert_eq!(
            std::fs::read_to_string(shared.join("#Chan_x.log")).unwrap(),
            format!("{first}{merged}{last}[2026-12-29 10:00:03] <bob> a b\n")
        );
        assert_eq!(std::fs::read_to_string(old.join("#chan%2fx.log.before")).unwrap(), format!("{first}{last}"));
        assert_eq!(std::fs::read_to_string(old.join("#chan%2fx.log.merged")).unwrap(), own);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn held_lines_are_written_together_and_before_reading() {
        let dir = folder("held");
        let history = History::new(dir.join("old"), dir.clone());
        history.hold();
        for (target, text) in [("#a", "1"), ("#b", "2"), ("#A", "3")] {
            history.append(target, &entry("10:00:01", "al", text), false).unwrap();
        }
        assert!(!dir.join("#a.log").exists(), "still held");
        assert_eq!(texts(&history, "#a", 10), ["1", "3"]);
        history.append("#a", &entry("10:00:02", "me", "4"), true).unwrap();
        history.confirm("#a", "2026-12-29 10:00:02", "me", "id-4").unwrap();
        history.append("#b", &entry("10:00:03", "al", "5"), false).unwrap();
        history.flush().unwrap();
        let other = History::new(dir.join("old"), dir.clone());
        assert_eq!(texts(&other, "#a", 10), ["1", "3", "4"]);
        assert_eq!(other.load("#a", 1).unwrap()[0].id.as_deref(), Some("id-4"));
        assert_eq!(texts(&other, "#b", 10), ["2", "5"]);
        history.append("#b", &entry("10:00:04", "al", "6"), false).unwrap();
        assert_eq!(texts(&other, "#b", 10), ["2", "5", "6"], "no longer held");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ids_come_later_without_moving_a_line() {
        let dir = folder("ids");
        let history = History::new(dir.join("old"), dir.clone());
        for new in [entry("10:00:01", "me", "raz\ndwa"), entry("10:00:01", "me", "trzy")] {
            history.append("Bob|", &new, true).unwrap();
        }
        let path = dir.join("Bob_.log");
        let before = std::fs::read_to_string(&path).unwrap();
        for id in ["id-1", "id-2"] {
            history.confirm("bob|", "2026-12-29 10:00:01", "me", id).unwrap();
        }
        history.confirm("bob|", "2026-12-29 10:00:01", "me", "nobody").unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            (before.len(), before.find("[2026-12-29 10:00:01] <me> trzy")),
            (after.len(), after.find("[2026-12-29 10:00:01] <me> trzy"))
        );
        let loaded: Vec<_> = history.load("bob|", 9).unwrap().into_iter().map(|entry| (entry.text, entry.id.unwrap())).collect();
        assert_eq!(loaded, [("raz dwa".into(), "id-1".into()), ("trzy".into(), "id-2".to_string())]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn long_files_are_read_from_the_end() {
        let dir = std::env::temp_dir().join(format!("luna-tail-{}", crate::servers::new_id()));
        let history = History::new(dir.join("old"), dir.clone());
        for i in 0..5000 {
            history.append("bob", &entry("10:00:00", "bob", &format!("żółw {i} {}", "x".repeat(60))), false).unwrap();
        }
        let loaded = texts(&history, "bob", 1500);
        assert_eq!(loaded.len(), 1500);
        assert!(loaded[0].starts_with("żółw 3500 ") && loaded[1499].starts_with("żółw 4999 "));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_of_files_lead_back_to_the_conversation() {
        for name in ["#chan", "con", "#../x", "bob|", "żółw", "a%b"] {
            assert_eq!(conversation(old_name(name).trim_end_matches(".log")), name);
        }
        let file = |target| luna_file(Path::new("nowhere"), target).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!([file("#Chan"), file("../x"), file("..")], ["#Chan.log", "_x.log", "unknown.log"]);
    }
}
