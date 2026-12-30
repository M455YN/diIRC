//! Changing between the two clients without losing anything. They share the history (see `history.rs`); the rest goes through files:
//!
//!   to-native.json  everything the Tauri client knows, in the format of its exports, with a `personal` part
//!   to-tauri.json   what changed here since then, as a JSON merge patch (RFC 7386), so what only the Tauri client knows stays
//!
//! Both hold passwords, so they are private and the client that reads one deletes it.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::alerts::{Alerts, Scope};
use crate::bookmarks::{self, Bookmark};
use crate::model::{is_channel, SERVER};
use crate::notes::{self, Note};
use crate::reactions::Reactions;
use crate::servers::{self, Server};
use crate::transfer::{self, Export, Import};
use crate::view::t;
use crate::{history, luna, reactions, App};

/// The folder of the Tauri client, named after the app identifier.
pub const SHARED: &str = "com.diirc.app";
const TO_NATIVE: &str = "to-native.json";
const TO_TAURI: &str = "to-tauri.json";
/// Every client writes down where its program is, so the other one can start it.
const PROGRAM: &str = "program.txt";
/// Exists while the user has chosen this client: the Tauri one then starts this one instead of itself.
const USE_NATIVE: &str = "use-native";
pub const FILE: &str = "handover.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// What the Tauri client knows from us. None when the two never met.
    base: Option<Value>,
    /// What it will know once it has read the file.
    sent: Option<Value>,
}

impl State {
    fn load(dir: &Path, shared: &Path) -> Self {
        let mut state: Self =
            std::fs::read_to_string(dir.join(FILE)).ok().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
        if !shared.join(TO_TAURI).exists() {
            state.base = state.sent.take().or(state.base);
        }
        state
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        servers::write(dir, FILE, &serde_json::to_vec(self)?)
    }
}

/// What was taken over, before the rest of the app starts.
#[derive(Default)]
pub struct Taken {
    file: Option<PathBuf>,
    /// Ids of the servers that the user had disconnected.
    pub quiet: BTreeSet<String>,
    pub error: Option<String>,
}

pub fn remember_program(root: &Path) {
    // Programs under development are not for the other client.
    if cfg!(debug_assertions) {
        return;
    }
    if let Ok(program) = std::env::current_exe() {
        // With the version the Tauri client can tell whether the one it brought along is newer.
        let content = format!("{}\n{}\n", program.display(), env!("CARGO_PKG_VERSION"));
        let _ = servers::write(&root.join("luna-native"), PROGRAM, content.as_bytes());
    }
}

fn tauri_program(shared: &Path) -> Option<PathBuf> {
    let path = std::fs::read_to_string(shared.join(PROGRAM)).ok()?;
    Some(PathBuf::from(path.trim())).filter(|path| path.is_absolute() && path.is_file())
}

/// Puts what the Tauri client left into our files, before they are read.
pub fn take(root: &Path) -> Taken {
    let file = root.join(SHARED).join(TO_NATIVE);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Taken::default(),
        Err(error) => return Taken { error: Some(error.to_string()), ..Taken::default() },
    };
    match Import::read(&text).and_then(|import| apply(root, &import).map_err(|error| error.to_string())) {
        Ok(quiet) => Taken { file: Some(file), quiet, error: None },
        Err(error) => {
            let what = t("Not everything came over from the previous version", "Nie wszystko przeszło z poprzedniej wersji");
            Taken { error: Some(format!("{what}: {error}")), ..Taken::default() }
        }
    }
}

fn apply(root: &Path, import: &Import) -> io::Result<BTreeSet<String>> {
    let dir = root.join("luna-native");
    let personal = &import.file["personal"];
    let base = State::load(&dir, &root.join(SHARED)).base.unwrap_or_default();
    let was_known = |id: &str| base["servers"].get(id).is_some();

    let (mut old, _) = servers::load(&dir);
    let mut new = Vec::new();
    let incoming = import.all_servers();
    for (server, _) in &incoming {
        let place = old.iter().position(|other| other.id == server.id);
        let place =
            place.or_else(|| old.iter().position(|other| other.luna_logs.as_ref() == Some(&server.id) || transfer::is_same(other, server)));
        let mut server = server.clone();
        if let Some(old) = place.map(|place| old.remove(place)) {
            if old.id != server.id {
                rename(root, &old.id, &server.id)?;
            }
            server.motd_seen = old.motd_seen;
            // The Tauri client does not know these.
            (server.account, server.account_password) = (old.account, old.account_password);
            // Logos that are only an address do not come over.
            server.logo = server.logo.or(old.logo.filter(|_| import.has_picture(&server.id)));
        }
        let private = personal["private"][&server.id].as_array().into_iter().flatten().filter_map(Value::as_str);
        server.private =
            private.filter(|nick| !nick.is_empty() && !is_channel(nick) && !nick.contains(char::is_whitespace)).map(String::from).collect();
        new.push(server);
    }
    // One that the Tauri client knew and does not have any more was removed there.
    new.extend(old.into_iter().filter(|server| !was_known(&server.id)));

    let mut client = servers::load_client(&dir);
    let mut alerts = Alerts::load(&dir);
    let mut trusted = BTreeSet::new();
    let mut rules = alerts.own(&Scope::All);
    if import.apply(&mut client, &mut rules, &mut trusted) {
        let texts =
            |value: &Value| value.as_array().map(|list| list.iter().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>());
        client.words = texts(&personal["highlightWords"]).unwrap_or(client.words);
        client.ignored = texts(&personal["ignoredUsers"]).unwrap_or(client.ignored);
        servers::save_client(&dir, &client)?;
        servers::save_trusted(&dir, &trusted)?;
        alerts.set(&Scope::All, rules)?;
    }
    for (server, rules) in incoming {
        alerts.forget(&server.id);
        alerts.set(&Scope::Server(server.id.clone()), rules)?;
        for (chat, rules) in personal["chatRules"][&server.id].as_object().into_iter().flatten() {
            alerts.set(&Scope::Chat(server.id.clone(), chat.clone()), transfer::read_rules(rules))?;
        }
    }

    let (kept, _) = bookmarks::load(&dir);
    let mut list: Vec<Bookmark> =
        personal["bookmarks"].as_array().into_iter().flatten().filter_map(|one| serde_json::from_value(one.clone()).ok()).collect();
    let is_new = |one: &Bookmark| base["bookmarks"].get(one.key()).is_none() && !list.iter().any(|other| other.key() == one.key());
    let own: Vec<Bookmark> = kept.into_iter().filter(is_new).collect();
    list.splice(0..0, own);
    bookmarks::save(&dir, &list)?;

    // Missing when it comes from a version that does not hand them over.
    if let Some(theirs) = personal["notes"].as_array() {
        let mut list: Vec<Note> = theirs.iter().filter_map(|one| serde_json::from_value(one.clone()).ok()).collect();
        for own in notes::load(&dir).0 {
            match list.iter_mut().find(|note| note.id == own.id) {
                Some(note) if note.updated < own.updated => *note = own,
                None if base["notes"].get(&own.id).is_none() => list.push(own),
                _ => {}
            }
        }
        notes::save(&dir, &list)?;
    }

    let read = |file: &str| std::fs::read_to_string(dir.join(file)).ok().and_then(|json| serde_json::from_str(&json).ok());
    let mine = read(reactions::FILE).and_then(|file| serde_json::from_value::<Reactions>(file).ok()).unwrap_or_default().to_map();
    let mut all = personal["reactions"].clone();
    if let Some(own) = diff(&base["reactions"], &mine) {
        patch(&mut all, &own);
    }
    servers::write(&dir, reactions::FILE, &serde_json::to_vec(&Reactions::from_map(&all))?)?;

    let mut memory = read(luna::FILE).filter(Value::is_object).unwrap_or(json!({}));
    let pictures = personal["avatars"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, face)| face.as_str().is_some_and(|face| face.starts_with("data:image/") && face.len() <= luna::MAX_FACE));
    memory["own"] = pictures.map(|(id, face)| (id.clone(), face.clone())).collect::<Map<_, _>>().into();
    servers::write(&dir, luna::FILE, &serde_json::to_vec(&memory)?)?;
    // Last, so that a crash before this only means that the file is read again.
    servers::save(&dir, &new)?;

    let quiet = personal["disconnected"].as_array().into_iter().flatten().filter_map(Value::as_str);
    Ok(quiet.map(String::from).collect())
}

/// What the Tauri client asks for, before it connects, when it finds one of its servers here under another id. It
/// starts this program with this argument and the two ids.
pub const SAME_SERVER: &str = "--same-server";

pub fn same_server(root: &Path, old: &str, new: &str) -> io::Result<()> {
    if !transfer::is_id(old) || !transfer::is_id(new) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    rename(root, old, new)
}

/// A server that both clients already had gets the id that the Tauri client gave to it.
fn rename(root: &Path, old: &str, new: &str) -> io::Result<()> {
    let dir = root.join("luna-native");
    let logs = root.join(SHARED).join("logs");
    history::merge(&dir.join("logs").join(old), &logs.join(new))?;
    history::merge(&logs.join(old), &logs.join(new))?;
    for file in [bookmarks::FILE, reactions::FILE, crate::alerts::FILE, luna::FILE, FILE, servers::FILE] {
        let mut json = match std::fs::read_to_string(dir.join(file)) {
            Ok(json) => json,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for end in ['"', '|', '/'] {
            json = json.replace(&format!("\"{old}{end}"), &format!("\"{new}{end}"));
        }
        servers::write(&dir, file, json.as_bytes())?;
    }
    Ok(())
}

/// What has to be added to `old`, changed in it, or removed (null) to get `new`.
fn diff(old: &Value, new: &Value) -> Option<Value> {
    let (Value::Object(a), Value::Object(b)) = (old, new) else { return (old != new).then(|| new.clone()) };
    let changed =
        b.iter().filter_map(|(key, value)| Some((key.clone(), a.get(key).map_or_else(|| Some(value.clone()), |old| diff(old, value))?)));
    let removed = a.keys().filter(|key| !b.contains_key(*key)).map(|key| (key.clone(), Value::Null));
    let changes: Map<_, _> = changed.chain(removed).collect();
    (!changes.is_empty()).then(|| changes.into())
}

fn patch(target: &mut Value, changes: &Value) {
    let Value::Object(changes) = changes else {
        *target = changes.clone();
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    for (key, value) in changes {
        if value.is_null() {
            target.as_object_mut().map(|target| target.remove(key));
        } else {
            patch(&mut target[key], value);
        }
    }
}

impl App {
    fn shared_dir(&self) -> PathBuf {
        self.dir.with_file_name(SHARED)
    }

    /// Everything that the Tauri client keeps too, with names instead of lists where single things come and go.
    fn snapshot(&self) -> Value {
        let servers: Vec<_> = self.sessions.iter().map(|session| &session.server).collect();
        let export = Export {
            settings: Some((&self.client, self.alerts.own(&Scope::All), &self.trusted)),
            servers: servers
                .iter()
                .map(|server| (*server, self.alerts.own(&Scope::Server(server.id.clone())), server.channels.iter().collect()))
                .collect(),
            passwords: true,
        };
        let mut export = export.to_value();
        let names = |list: &[String]| list.iter().map(|name| (name.clone(), true.into())).collect::<Map<_, _>>();
        let mut all = Map::new();
        for (session, mut file) in self.sessions.iter().zip(export["servers"].as_array().cloned().unwrap_or_default()) {
            let Server { id, channels, private, connect, .. } = &session.server;
            file["channels"] = names(channels).into();
            file["private"] = names(private).into();
            file["chatRules"] =
                self.alerts.chats(id).map(|(chat, rules)| (chat.to_string(), transfer::write_rules(&rules))).collect::<Map<_, _>>().into();
            file["avatar"] = self.shared.memory.own.get(id).cloned().into();
            file["disconnected"] = (*connect && !session.wanted).into();
            all.insert(id.clone(), file);
        }
        let mut settings = export["settings"].take();
        settings["highlightWords"] = self.client.words.clone().into();
        settings["ignoredUsers"] = self.client.ignored.clone().into();
        let bookmarks: Map<_, _> = self.bookmarks.iter().filter_map(|one| Some((one.key(), serde_json::to_value(one).ok()?))).collect();
        let notes: Map<_, _> =
            self.notes.list.iter().filter_map(|note| Some((note.id.clone(), serde_json::to_value(note).ok()?))).collect();
        json!({
            "settings": settings,
            "extraStorage": export["extraStorage"],
            "servers": all,
            "bookmarks": bookmarks,
            "notes": notes,
            "reactions": self.shared.reactions.to_map(),
        })
    }

    /// What was taken over is safe in our files and in the memory, so the file with it can go.
    pub fn taken(&mut self, taken: &Taken) {
        let Some(file) = &taken.file else { return };
        let _ = std::fs::remove_file(self.shared_dir().join(TO_TAURI));
        let saved = State { base: Some(self.snapshot()), sent: None }.save(&self.dir);
        if let Err(error) = saved.and_then(|()| std::fs::remove_file(file)) {
            self.error = Some(error.to_string());
        }
    }

    /// Leaves for the Tauri client what changed here. Without `always` only when it was here before.
    pub fn hand_over(&mut self, always: bool) -> io::Result<()> {
        self.shared.save(&self.dir);
        self.notes.save(&self.dir);
        let shared = self.shared_dir();
        let mut state = State::load(&self.dir, &shared);
        let new = self.snapshot();
        let base = match &state.base {
            Some(base) => base.clone(),
            // Our settings are not better than theirs, so only the rest is added.
            None if always => json!({ "settings": new["settings"], "extraStorage": new["extraStorage"] }),
            None => return Ok(()),
        };
        let file = shared.join(TO_TAURI);
        match diff(&base, &new) {
            Some(changes) => {
                let content = json!({ "format": "luna-irc-patch", "version": 1, "changes": changes });
                servers::write(&shared, TO_TAURI, &serde_json::to_vec(&content)?)?;
            }
            None if file.exists() => std::fs::remove_file(file)?,
            None => {}
        }
        state.sent = Some(new);
        state.save(&self.dir)
    }

    /// Returns the program of the Tauri client, which is to be started when this one has closed.
    pub fn go_back(&mut self) -> Result<PathBuf, String> {
        let program = tauri_program(&self.shared_dir()).ok_or(t(
            "The previous version was not found. Start it once yourself (it must be up to date), and this button will know where it is.",
            "Nie znaleziono poprzedniej wersji. Uruchom ją raz samodzielnie (musi być aktualna), a ten przycisk zapamięta, gdzie jest.",
        ))?;
        self.hand_over(true).map_err(|error| error.to_string())?;
        // With this file left behind the Tauri client would send the user straight back here.
        match std::fs::remove_file(self.shared_dir().join(USE_NATIVE)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(program),
        }
    }

    /// Remembers which private conversations are open.
    pub fn keep_private(&mut self) {
        let mut changed = false;
        for session in &mut self.sessions {
            let open =
                || session.model.buffers.iter().filter(|(key, _)| *key != SERVER && !is_channel(key)).map(|(_, buffer)| &buffer.name);
            if !open().eq(&session.server.private) {
                session.server.private = open().cloned().collect();
                changed = true;
            }
        }
        if changed {
            let error = self.error.take();
            self.save_servers();
            self.error = error.or(self.error.take());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::Rules;
    use crate::reactions::Reaction;
    use crate::Message;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn changes(root: &Path) -> Value {
        let file = std::fs::read_to_string(root.join(SHARED).join(TO_TAURI)).unwrap();
        serde_json::from_str::<Value>(&file).unwrap()["changes"].take()
    }

    fn react(app: &mut App, emoji: &str, add: bool) {
        app.shared.react("t1", "#a", "me", &Reaction { add, emoji, author: "bob", hash: 0x1f, channel: Some("#a") });
    }

    #[test]
    fn a_patch_leads_from_one_state_to_another() {
        let old = json!({ "a": 1, "b": { "c": 2, "d": [1] }, "e": {} });
        let new = json!({ "b": { "c": 2, "d": [2], "f": { "g": true } }, "e": {} });
        let changes = diff(&old, &new).unwrap();
        assert_eq!(changes, json!({ "a": null, "b": { "d": [2], "f": { "g": true } } }));
        let mut target = json!({ "a": 1, "b": { "c": 3, "d": [1] }, "theirs": 1 });
        patch(&mut target, &changes);
        assert_eq!(target, json!({ "b": { "c": 3, "d": [2], "f": { "g": true } }, "theirs": 1 }));
        assert_eq!(diff(&new, &new), None);
    }

    #[test]
    fn everything_goes_there_and_back() {
        let root = std::env::temp_dir().join(format!("luna-handover-{}", servers::new_id()));
        let native = root.join("luna-native");
        let shared = root.join(SHARED);
        // The same server in both clients under different ids, and one that only we have.
        let servers = r##"[{"id":"n1","host":"h","port":1,"nick":"me","connect":false,"channels":["#a"]},{"id":"n2","host":"own","port":1,"nick":"me","connect":false}]"##;
        write(native.join("servers.json"), servers);
        write(native.join("logs/n1/@ala.log"), "[2026-12-29 10:00:01] <ala> stare\n");
        write(shared.join("logs/n1/ala.log"), "[2026-12-29 10:00:02] <ala> nowsze\n");
        write(shared.join("logs/t1/ala.log"), "[2026-12-29 10:00:03] <me> z tauri\n");
        write(native.join(bookmarks::FILE), r##"[{"server":"n1","chat":"#a","nick":"bob","time":"2026-12-29 09:00:00","text":"moje"}]"##);
        write(native.join(reactions::FILE), r##"{"n1|#a":[{"author":"bob","hash":31,"kinds":[["❤️",["me"]]]}]}"##);
        write(
            native.join(notes::FILE),
            r#"[{"id":"a","title":"nowsza","body":"","updatedAt":9},{"id":"b","title":"moja","body":"","updatedAt":1}]"#,
        );
        let file = r##"{"format":"luna-irc-export","version":1,"settings":{"quitMessage":"pa","trustedLinkHosts":["a.pl"]},
            "servers":[{"id":"t1","name":"h","host":"h","port":1,"password":"pw","nicknames":["me"],"imageUrl":"https://example.org/a.png","channels":[{"name":"#a"},{"name":"#k","key":"tajne"}]},
                       {"id":"t2","name":"cichy","host":"127.0.0.1","port":9,"nicknames":["me"],"channels":[]}],
            "personal":{"ignoredUsers":["troll"],"highlightWords":["luna"],"private":{"t1":["Ala"]},"disconnected":["t1","t2"],
                "chatRules":{"t1":{"#a":{"sound":"disabled"},"ala":{"popup":"disabled"}}},"avatars":{"t1":"data:image/png;base64,AA=="},
                "notes":[{"id":"a","title":"starsza","body":"","updatedAt":3},{"id":"c","title":"ich","body":"x","updatedAt":2}],
                "bookmarks":[{"server":"t1","chat":"#a","nick":"bob","time":"2026-12-29 08:00:00","text":"ich"}],
                "reactions":{"t1|#a":{"bob|1f":{"👍":{"ala":true}}}}}}"##;
        write(shared.join(TO_NATIVE), file);

        let mut app = App::load(root.clone());
        assert_eq!(app.error, None);
        assert!(!shared.join(TO_NATIVE).exists(), "it holds passwords");
        let ids: Vec<_> = app.sessions.iter().map(|session| session.server.id.clone()).collect();
        assert_eq!(ids, ["t1", "t2", "n2"]);
        assert!(app.sessions.iter().all(|session| !session.wanted), "they were disconnected");
        let server = &app.sessions[0].server;
        assert_eq!(
            (server.password.as_str(), server.startup.as_str(), &server.private),
            ("pw", "/join #k tajne", &vec!["Ala".to_string()])
        );
        let texts: Vec<_> = app.sessions[0].model.buffers["ala"].lines.iter().map(|line| line.text.clone()).collect();
        assert_eq!(texts, ["stare", "nowsze", "z tauri"]);
        assert_eq!(
            (app.client.quit.as_str(), &app.client.ignored, &app.client.words),
            ("pa", &vec!["troll".into()], &vec!["luna".to_string()])
        );
        assert_eq!(app.alerts.own(&Scope::Chat("t1".into(), "#A".into())), Rules { sound: Some(false), ..Rules::default() });
        assert_eq!(
            app.bookmarks.iter().map(|one| (one.server.as_str(), one.text.as_str())).collect::<Vec<_>>(),
            [("t1", "moje"), ("t1", "ich")]
        );
        let titles = |app: &App| app.notes.list.iter().map(|note| note.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&app), ["nowsza", "ich", "moja"]);
        assert_eq!(app.shared.reactions.to_map(), json!({ "t1|#a": { "bob|1f": { "👍": { "ala": true }, "❤️": { "me": true } } } }));

        // Nothing changed here, so the other client is told nothing: also not that it has no picture of the server.
        app.hand_over(false).unwrap();
        assert!(!shared.join(TO_TAURI).exists());

        react(&mut app, "🎉", true);
        react(&mut app, "❤️", false);
        app.bookmarks.retain(|one| one.text != "ich");
        app.save_bookmarks();
        for action in [notes::Do::Choose("b".into()), notes::Do::Delete, notes::Do::Choose("c".into()), notes::Do::Title("inny".into())] {
            let _ = app.update(Message::Notes(action));
        }
        let changed = app.notes.list[0].updated;
        app.sessions[0].model.sent("Bob", "hej");
        app.sessions[0].model.close("ala");
        let _ = app.update(Message::Client(servers::Client { quit: "cześć".into(), ..app.client.clone() }.into()));
        assert_eq!(app.sessions[0].server.private, ["Bob"]);
        app.hand_over(false).unwrap();
        let mut expected = json!({
            "settings": { "quitMessage": "cześć" },
            "servers": { "t1": { "private": { "Ala": null, "Bob": true } } },
            "bookmarks": { "t1|#a|2026-12-29 08:00:00|bob": null },
            "notes": { "b": null, "c": { "title": "inny", "updatedAt": changed } },
            "reactions": { "t1|#a": { "bob|1f": { "🎉": { "me": true }, "❤️": null } } },
        });
        assert_eq!(changes(&root), expected);
        assert!(std::fs::read_to_string(shared.join("logs/t1/Bob.log")).unwrap().contains("<me> hej"), "Tauri finds it in its own logs");

        // Started again before the Tauri client: the changes still wait. After it has read them they are not sent again.
        app = App::load(root.clone());
        app.hand_over(false).unwrap();
        // It connects by itself again, too.
        patch(&mut expected, &json!({ "servers": { "t1": { "disconnected": false }, "t2": { "disconnected": false } } }));
        assert_eq!(changes(&root), expected);
        std::fs::remove_file(shared.join(TO_TAURI)).unwrap();
        app = App::load(root.clone());
        app.hand_over(false).unwrap();
        assert!(!shared.join(TO_TAURI).exists());

        // A server that was removed there goes away; one that only we have stays.
        write(shared.join(TO_NATIVE), r#"{"format":"luna-irc-export","version":1,"servers":[],"personal":{}}"#);
        write(native.join("servers.json"), &std::fs::read_to_string(native.join("servers.json")).unwrap().replace("n2", "n3"));
        app = App::load(root.clone());
        assert_eq!(app.sessions.iter().map(|session| session.server.id.as_str()).collect::<Vec<_>>(), ["n3"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_server_that_both_had_gets_one_history_on_the_way_back_too() {
        let root = std::env::temp_dir().join(format!("luna-same-{}", servers::new_id()));
        let shared = root.join(SHARED);
        write(
            root.join("luna-native/servers.json"),
            r##"[{"id":"n1","host":"h","port":1,"nick":"me","connect":false,"channels":["#a"]}]"##,
        );
        write(shared.join("logs/n1/#a.log"), "[2026-12-29 10:00:01] <ala> z natywnej\n");
        write(shared.join("logs/t1/#a.log"), "[2026-12-29 10:00:02] <me> z tauri\n");
        let mut app = App::load(root.clone());
        app.hand_over(true).unwrap();
        assert!(changes(&root)["servers"]["n1"]["host"].is_string());
        drop(app);

        assert!(same_server(&root, "n1", "../t1").is_err());
        same_server(&root, "n1", "t1").unwrap();
        // The Tauri client has read the file.
        std::fs::remove_file(shared.join(TO_TAURI)).unwrap();
        let log = std::fs::read_to_string(shared.join("logs/t1/#a.log")).unwrap();
        assert!(log.find("z natywnej").unwrap() < log.find("z tauri").unwrap());

        let mut app = App::load(root.clone());
        assert_eq!(app.sessions[0].server.id, "t1");
        let texts: Vec<_> = app.sessions[0].model.buffers["#a"].lines.iter().map(|line| line.text.clone()).collect();
        assert_eq!(texts, ["z natywnej", "z tauri"]);
        app.hand_over(false).unwrap();
        assert!(!shared.join(TO_TAURI).exists(), "the new id is no change");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn without_the_other_client_nothing_is_left_for_it() {
        let root = std::env::temp_dir().join(format!("luna-alone-{}", servers::new_id()));
        write(
            root.join("luna-native/servers.json"),
            r##"[{"id":"n1","host":"h","port":1,"nick":"me","connect":false,"channels":["#a"]}]"##,
        );
        let mut app = App::load(root.clone());
        app.hand_over(false).unwrap();
        assert!(!root.join(SHARED).join(TO_TAURI).exists());
        assert!(app.go_back().is_err(), "nobody knows where it is");
        // On the first way there it gets our servers, but keeps its settings.
        write(root.join(SHARED).join(PROGRAM), &std::env::current_exe().unwrap().to_string_lossy());
        write(root.join(SHARED).join(USE_NATIVE), "");
        assert!(app.go_back().is_ok());
        assert!(!root.join(SHARED).join(USE_NATIVE).exists(), "the shortcut opens the Tauri client again");
        let changes = changes(&root);
        assert_eq!((&changes["settings"], &changes["servers"]["n1"]["channels"]), (&Value::Null, &json!({ "#a": true })));
        std::fs::remove_dir_all(root).unwrap();
    }
}
