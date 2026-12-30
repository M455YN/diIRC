//! Notifications, following `notification-service.ts` and `notification-sound.ts` of the React client:
//! when a message deserves one, the settings for everything, a server and a conversation, and grouping.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::model::is_channel;
use crate::servers;

pub const FILE: &str = "notifications.json";

/// A message from someone else that came while its conversation was not being read.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    /// The channel or nick.
    pub chat: String,
    pub sender: String,
    pub text: String,
    pub mention: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Channels {
    Mentions,
    All,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tone {
    Chime,
    Ping,
    Bell,
    Pop,
    Marimba,
    Glass,
}

/// Settings of one level. What is None comes from the level above.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub channels: Option<Channels>,
    pub private: Option<bool>,
    pub sound: Option<bool>,
    pub tone: Option<Tone>,
    pub private_tone: Option<Tone>,
    /// Seconds between the notifications of one conversation; mentions do not wait.
    pub cooldown: Option<u64>,
    pub popup: Option<bool>,
    pub taskbar: Option<bool>,
}

impl Rules {
    pub const DEFAULT: Self = Self {
        channels: Some(Channels::Mentions),
        private: Some(true),
        sound: Some(true),
        tone: Some(Tone::Chime),
        private_tone: Some(Tone::Chime),
        cooldown: Some(3),
        popup: Some(true),
        taskbar: Some(true),
    };

    /// These rules, with the gaps filled from the level above.
    pub fn or(self, above: Self) -> Self {
        Self {
            channels: self.channels.or(above.channels),
            private: self.private.or(above.private),
            sound: self.sound.or(above.sound),
            tone: self.tone.or(above.tone),
            private_tone: self.private_tone.or(above.private_tone),
            cooldown: self.cooldown.or(above.cooldown),
            popup: self.popup.or(above.popup),
            taskbar: self.taskbar.or(above.taskbar),
        }
    }
}

/// What a group of settings applies to: everything, a server (its id) or one of its conversations.
#[derive(Debug, Clone, PartialEq)]
pub enum Scope {
    All,
    Server(String),
    Chat(String, String),
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    all: Rules,
    /// Keyed by the id of the server, or by the id and the conversation: `id/#channel`.
    others: BTreeMap<String, Rules>,
}

impl Scope {
    fn key(&self) -> Option<String> {
        match self {
            Self::All => None,
            Self::Server(id) => Some(id.clone()),
            Self::Chat(id, chat) => Some(format!("{id}/{}", chat.to_lowercase())),
        }
    }

    pub fn above(&self) -> Option<Self> {
        match self {
            Self::All => None,
            Self::Server(_) => Some(Self::All),
            Self::Chat(id, _) => Some(Self::Server(id.clone())),
        }
    }
}

/// Messages of a conversation that were notified about since it was last read.
#[derive(Debug, Default)]
struct Group {
    count: usize,
    sound: Option<Instant>,
    popup: Option<Instant>,
}

/// What to do about a message.
#[derive(Debug, Default, PartialEq)]
pub struct Signal {
    pub tone: Option<Tone>,
    /// Title and text.
    pub popup: Option<(String, String)>,
    pub taskbar: bool,
}

pub struct Alerts {
    dir: PathBuf,
    saved: Saved,
    groups: HashMap<String, Group>,
}

impl Alerts {
    /// An unreadable file only brings back the default settings.
    pub fn load(dir: &Path) -> Self {
        let json = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
        Self { dir: dir.to_path_buf(), saved: serde_json::from_str(&json).unwrap_or_default(), groups: HashMap::new() }
    }

    /// Only what was set on this level.
    pub fn own(&self, scope: &Scope) -> Rules {
        match scope.key() {
            None => self.saved.all,
            Some(key) => self.saved.others.get(&key).copied().unwrap_or_default(),
        }
    }

    /// The conversations of a server with settings of their own.
    pub fn chats<'a>(&'a self, server: &'a str) -> impl Iterator<Item = (&'a str, Rules)> {
        self.saved.others.iter().filter_map(move |(key, rules)| Some((key.strip_prefix(server)?.strip_prefix('/')?, *rules)))
    }

    /// Drops the settings of a server and its conversations. They are written with the next `set`.
    pub fn forget(&mut self, server: &str) {
        self.saved.others.retain(|key, _| key.strip_prefix(server).is_none_or(|rest| !rest.is_empty() && !rest.starts_with('/')));
    }

    /// What applies in the end; nothing is None.
    pub fn effective(&self, scope: &Scope) -> Rules {
        self.own(scope).or(scope.above().map_or(Rules::DEFAULT, |above| self.effective(&above)))
    }

    pub fn set(&mut self, scope: &Scope, rules: Rules) -> io::Result<()> {
        match scope.key() {
            None => self.saved.all = rules,
            Some(key) if rules == Rules::default() => {
                self.saved.others.remove(&key);
            }
            Some(key) => {
                self.saved.others.insert(key, rules);
            }
        }
        servers::write(&self.dir, FILE, &serde_json::to_vec_pretty(&self.saved)?)
    }

    /// The conversation is being read, so its next notification starts a new group.
    pub fn seen(&mut self, server: &str, chat: &str) {
        self.groups.remove(&format!("{server}/{}", chat.to_lowercase()));
    }

    pub fn incoming(&mut self, server: &str, alert: &Alert, now: Instant, text: impl Fn(&Alert, usize) -> (String, String)) -> Signal {
        let scope = Scope::Chat(server.to_string(), alert.chat.clone());
        let rules = self.effective(&scope);
        let private = !is_channel(&alert.chat);
        let mention = alert.mention && !private;
        let wanted = match rules.channels {
            _ if private => rules.private == Some(true),
            Some(Channels::All) => true,
            Some(Channels::Off) => false,
            _ => mention,
        };
        if !wanted {
            return Signal::default();
        }
        let group = self.groups.entry(scope.key().unwrap_or_default()).or_default();
        let cooldown = Duration::from_secs(rules.cooldown.unwrap_or_default());
        let due = |last: &mut Option<Instant>| {
            let due = mention || last.is_none_or(|last| now.saturating_duration_since(last) >= cooldown);
            if due {
                *last = Some(now);
            }
            due
        };
        let tone = if private { rules.private_tone } else { rules.tone };
        let mut signal = Signal { taskbar: rules.taskbar == Some(true), ..Signal::default() };
        if rules.sound == Some(true) && due(&mut group.sound) {
            signal.tone = tone;
        }
        if rules.popup == Some(true) {
            group.count += 1;
            if due(&mut group.popup) {
                signal.popup = Some(text(alert, group.count));
            }
        }
        signal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(chat: &str, mention: bool) -> Alert {
        Alert { chat: chat.into(), sender: "ala".into(), text: "hej".into(), mention }
    }

    fn dir() -> PathBuf {
        std::env::temp_dir().join(format!("luna-alerts-{}", servers::new_id()))
    }

    #[test]
    fn by_default_only_mentions_and_private_messages_notify() {
        let mut alerts = Alerts::load(&dir());
        let now = Instant::now();
        let text = |_: &Alert, count| (format!("{count}"), String::new());
        assert_eq!(alerts.incoming("s", &message("#a", false), now, text), Signal::default());
        let signal = |count: &str| Signal { tone: Some(Tone::Chime), popup: Some((count.into(), String::new())), taskbar: true };
        assert_eq!(alerts.incoming("s", &message("#a", true), now, text), signal("1"));
        assert_eq!(alerts.incoming("s", &message("#A", true), now, text), signal("2"), "mentions do not wait");
        assert_eq!(alerts.incoming("s", &message("ala", false), now, text), signal("1"));
        let quiet = Signal { taskbar: true, ..Signal::default() };
        assert_eq!(alerts.incoming("s", &message("ala", true), now, text), quiet, "the second one waits");
        let later = now + Duration::from_secs(3);
        assert_eq!(alerts.incoming("s", &message("ala", false), later, text), signal("3"), "and is counted");
        alerts.seen("s", "Ala");
        assert_eq!(alerts.incoming("s", &message("ala", false), later, text), signal("1"));
    }

    #[test]
    fn a_conversation_overrides_its_server_and_that_the_rest() {
        let dir = dir();
        let mut alerts = Alerts::load(&dir);
        let (server, chat) = (Scope::Server("s".into()), Scope::Chat("s".into(), "#A".into()));
        alerts.set(&Scope::All, Rules { sound: Some(false), cooldown: Some(9), ..Rules::default() }).unwrap();
        alerts.set(&server, Rules { channels: Some(Channels::All), sound: Some(true), ..Rules::default() }).unwrap();
        alerts.set(&chat, Rules { channels: Some(Channels::Off), ..Rules::default() }).unwrap();
        let mut alerts = Alerts::load(&dir);
        let rules = alerts.effective(&chat);
        assert_eq!((rules.channels, rules.sound, rules.cooldown), (Some(Channels::Off), Some(true), Some(9)));
        assert_eq!(alerts.effective(&Scope::Chat("other".into(), "#a".into())).channels, Some(Channels::Mentions));
        let text = |_: &Alert, _| Default::default();
        assert_eq!(alerts.incoming("s", &message("#a", true), Instant::now(), text), Signal::default(), "muted");
        alerts.set(&chat, Rules::default()).unwrap();
        assert!(alerts.incoming("s", &message("#a", false), Instant::now(), text).tone.is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
