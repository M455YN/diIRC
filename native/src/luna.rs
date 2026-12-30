//! What Lunas say to each other, after `luna-peers.ts`, `luna-ctcp.ts` and `avatars.ts`. The same messages, so both clients
//! understand each other. Nothing of it is ever a line in a channel, and it goes only to people who said hello first:
//!
//!   TAGMSG  #chan  +lunairc/hello=<version>:<features>   we joined a channel
//!   NOTICE  nick   LUNA HELLO <version> <features>,re    the answer to a hello
//!   PRIVMSG nick   VERSION                               asked once where the server does not pass tags on
//!   NOTICE  nick   LUNAAVATAR HASH <h|->                 our picture changed, or the answer to `?`
//!   PRIVMSG nick   LUNAAVATAR ? | GET <h>                asks for the picture
//!   NOTICE  nick   LUNAAVATAR DATA <h> <i>/<n> <chunk>

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{Local, Utc};
use irc::proto::message::Tag;
use irc::proto::{Command, Message};
use serde::{Deserialize, Serialize};

use crate::reactions::{self, Reaction, Reactions};
use crate::servers;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const HELLO_TAG: &str = "+lunairc/hello";
pub const FILE: &str = "luna.json";
/// Between two messages, so the server never takes them for a flood.
pub const SPACING: Duration = Duration::from_millis(600);
/// What would wait beyond this is dropped; others ask again later.
const MAX_WAITING: usize = 100;
const MAX_LOG: usize = 500;
/// A channel with more people is not asked for versions, and no server for more than this in a minute.
const MAX_PROBED: usize = 30;
const PROBES_PER_MINUTE: usize = 20;
/// How many pictures of others are kept.
const MAX_FACES: usize = 500;
/// The answers to a VERSION are remembered this long (seconds): for a Luna, and for another client.
const LUNA_KNOWN: i64 = 24 * 3600;
const OTHER_KNOWN: i64 = 7 * 24 * 3600;
const MINUTE: Duration = Duration::from_secs(60);
const CHUNK: usize = 300;
const MAX_CHUNKS: usize = 24;
/// The longest picture that can be sent, as a `data:` address.
pub const MAX_FACE: usize = CHUNK * MAX_CHUNKS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Peer {
    pub nick: String,
    pub version: String,
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Verdict {
    at: i64,
    peer: Option<Peer>,
}

/// What is kept between the starts. People are named `server id|lowercase nick`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// Our pictures by the id of the server, as `data:` addresses.
    pub own: HashMap<String, String>,
    others: HashMap<String, String>,
    verdicts: HashMap<String, Verdict>,
}

pub struct Entry {
    time: String,
    pub sent: bool,
    pub server: String,
    text: String,
}

impl Entry {
    /// Long lines are cut, unless they are to be copied.
    pub fn show(&self, whole: bool) -> (String, String) {
        const SHOWN: usize = 220;
        let is_cut = !whole && self.text.chars().count() > SHOWN;
        let text = if is_cut { self.text.chars().take(SHOWN).chain(['…']).collect() } else { self.text.clone() };
        (self.time.clone(), format!("{} {text}", if self.sent { ">>" } else { "<<" }))
    }
}

/// Shared by all servers.
#[derive(Default)]
pub struct Shared {
    pub log: VecDeque<Entry>,
    pub memory: Memory,
    pub reactions: Reactions,
    is_changed: bool,
    has_reacted: bool,
}

impl Shared {
    pub fn load(dir: &Path) -> Self {
        let read = |file| std::fs::read_to_string(dir.join(file)).unwrap_or_default();
        let (memory, reactions) = (serde_json::from_str(&read(FILE)), serde_json::from_str(&read(reactions::FILE)));
        Self { memory: memory.unwrap_or_default(), reactions: reactions.unwrap_or_default(), ..Self::default() }
    }

    pub fn is_changed(&self) -> bool {
        self.is_changed || self.has_reacted
    }

    pub fn react(&mut self, server: &str, chat: &str, nick: &str, reaction: &Reaction) {
        self.has_reacted |= self.reactions.apply(server, chat, nick, reaction);
    }

    pub fn save(&mut self, dir: &Path) {
        if std::mem::take(&mut self.is_changed) {
            // Only what others can send again gets lost when this fails.
            let _ = serde_json::to_vec(&self.memory).map(|json| servers::write(dir, FILE, &json));
        }
        if std::mem::take(&mut self.has_reacted) {
            let _ = serde_json::to_vec(&self.reactions).map(|json| servers::write(dir, reactions::FILE, &json));
        }
    }

    fn note(&mut self, server: &str, sent: bool, text: String) {
        if self.log.len() == MAX_LOG {
            self.log.pop_front();
        }
        self.log.push_back(Entry { time: Local::now().format("%H:%M:%S%.3f").to_string(), sent, server: server.into(), text });
    }

    pub fn own(&self, server: &str) -> Option<&str> {
        self.memory.own.get(server).map(String::as_str)
    }

    pub fn set_own(&mut self, server: &str, face: Option<String>) {
        match face {
            Some(face) => self.memory.own.insert(server.into(), face),
            None => self.memory.own.remove(server),
        };
        self.is_changed = true;
    }

    /// The pictures known on a server, with lowercase nicks.
    pub fn faces<'a>(&'a self, server: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.memory.others.iter().filter_map(move |(key, face)| Some((key.strip_prefix(server)?.strip_prefix('|')?, face.as_str())))
    }

    fn set_face(&mut self, key: String, face: Option<String>) {
        let others = &mut self.memory.others;
        match face {
            Some(face) => {
                if others.len() >= MAX_FACES && !others.contains_key(&key) {
                    // shortcut: any picture goes, not the oldest; keep the times when someone notices.
                    let first = others.keys().next().cloned();
                    first.map(|first| others.remove(&first));
                }
                others.insert(key, face);
            }
            None => drop(others.remove(&key)),
        }
        self.is_changed = true;
    }
}

/// What a server and the settings say at the moment.
#[derive(Clone, Copy)]
pub struct Here<'a> {
    pub server: &'a str,
    pub me: &'a str,
    /// Whether we tell others about us at all.
    pub announces: bool,
    /// Whether the server passes our tags on.
    pub has_tags: bool,
    pub avatars: bool,
}

enum Line {
    Hello(String, String),
    Ctcp { target: String, body: String, notice: bool },
}

struct Incoming {
    since: Instant,
    parts: Vec<Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Did {
    AnswerHello,
    AnswerVersion,
    AnswerPing,
    AnswerHash,
    Greet,
    Check,
    Request,
    Serve,
}

/// The Lunas on one server.
#[derive(Default)]
pub struct Luna {
    /// By lowercase nick.
    pub peers: BTreeMap<String, Peer>,
    /// The urgent ones come first.
    queue: VecDeque<(bool, Line)>,
    last: Option<Instant>,
    /// When something was last done for someone.
    times: HashMap<(Did, String), Instant>,
    probes: VecDeque<Instant>,
    probed: HashSet<String>,
    /// Channels whose list of people is on its way.
    joining: HashSet<String>,
    incoming: HashMap<String, Incoming>,
    /// When to say hello again everywhere.
    again: Option<Instant>,
    /// Whether the server keeps the tag of our hello back.
    pub denied: bool,
}

impl Luna {
    /// Whether something waits for its time.
    pub fn is_busy(&self) -> bool {
        !self.queue.is_empty() || self.again.is_some()
    }

    /// What still waits could only fail after the connection is lost.
    pub fn disconnected(&mut self) {
        self.queue.clear();
        self.joining.clear();
        self.again = None;
    }

    /// Notes that something is done, unless it was done for this person less than `pause` ago.
    fn may(&mut self, did: Did, who: &str, pause: Duration) -> bool {
        if self.times.len() > 2000 {
            self.times.retain(|_, time| time.elapsed() < 15 * MINUTE);
        }
        let key = (did, who.to_lowercase());
        if self.times.get(&key).is_some_and(|time| time.elapsed() < pause) {
            return false;
        }
        self.times.insert(key, Instant::now());
        true
    }

    fn send(&mut self, shared: &mut Shared, here: Here, target: &str, body: String, notice: bool, urgent: bool) {
        // In a channel everybody would see them.
        if target.is_empty() || target.starts_with(['#', '&', '+', '!']) || target.contains([' ', ',']) {
            return;
        }
        if self.queue.len() >= MAX_WAITING {
            return shared.note(here.server, true, format!("CTCP {target} {body} (dropped: send queue full)"));
        }
        self.push(urgent, Line::Ctcp { target: target.into(), body, notice });
    }

    fn push(&mut self, urgent: bool, line: Line) {
        let at = if urgent { self.queue.iter().take_while(|(urgent, _)| *urgent).count() } else { self.queue.len() };
        self.queue.insert(at, (urgent, line));
    }

    /// The next message, when its time has come.
    pub fn next(&mut self, shared: &mut Shared, server: &str) -> Option<Message> {
        if self.last.is_some_and(|last| last.elapsed() < SPACING) {
            return None;
        }
        let (_, line) = self.queue.pop_front()?;
        self.last = Some(Instant::now());
        match line {
            Line::Hello(channel, value) => {
                shared.note(server, true, format!("TAG {channel} {HELLO_TAG}={value}"));
                Message::with_tags(Some(vec![Tag(HELLO_TAG.into(), Some(value))]), None, "TAGMSG", vec![&channel]).ok()
            }
            Line::Ctcp { target, body, notice } => {
                shared.note(server, true, format!("CTCP {target} {body}"));
                let text = format!("\u{1}{body}\u{1}");
                Some(if notice { Command::NOTICE(target, text) } else { Command::PRIVMSG(target, text) }.into())
            }
        }
    }

    /// Says hello everywhere again after a while, so that quick changes of a setting send it once.
    pub fn say_again(&mut self) {
        self.again = Some(Instant::now() + Duration::from_secs(5));
    }

    pub fn is_due(&mut self) -> bool {
        self.again.take_if(|time| *time <= Instant::now()).is_some()
    }

    pub fn joined(&mut self, channel: &str) {
        self.joining.insert(channel.to_lowercase());
    }

    /// Whether the list of people that just ended is the one of a channel we joined.
    pub fn listed(&mut self, channel: &str) -> bool {
        self.joining.remove(&channel.to_lowercase())
    }

    fn features(here: Here) -> &'static str {
        if here.avatars {
            "avatar"
        } else {
            ""
        }
    }

    fn hello(here: Here, reply: bool) -> String {
        let features = [Self::features(here), if reply { "re" } else { "" }].into_iter().filter(|feature| !feature.is_empty());
        format!("LUNA HELLO {VERSION} {}", features.collect::<Vec<_>>().join(",")).trim_end().into()
    }

    /// Tells the people on a channel that we are a Luna, without a line in the channel.
    pub fn announce<'a>(&mut self, shared: &mut Shared, here: Here, channel: &str, members: impl Iterator<Item = &'a str>) {
        if !here.announces {
            return;
        }
        if here.has_tags {
            if self.queue.len() < MAX_WAITING {
                self.push(true, Line::Hello(channel.into(), format!("{VERSION}:{}", Self::features(here))));
            }
            return;
        }
        shared.note(here.server, true, format!("TAG {channel} hello not sent: the server does not relay client tags"));
        let members: Vec<&str> = members.filter(|nick| !nick.eq_ignore_ascii_case(here.me)).collect();
        for nick in &members {
            if self.peers.contains_key(&nick.to_lowercase()) {
                if self.may(Did::Greet, nick, Duration::from_secs(10)) {
                    self.send(shared, here, nick, Self::hello(here, false), true, false);
                }
            } else if members.len() <= MAX_PROBED {
                self.probe(shared, here, nick);
            }
        }
    }

    /// Asks someone once which client they use. Only where the server does not pass tags on.
    pub fn probe(&mut self, shared: &mut Shared, here: Here, nick: &str) {
        let name = nick.to_lowercase();
        if !here.announces
            || here.has_tags
            || name == here.me.to_lowercase()
            || self.peers.contains_key(&name)
            || self.probed.contains(&name)
        {
            return;
        }
        let key = format!("{}|{name}", here.server);
        let now = Utc::now().timestamp();
        let fresh = |verdict: &Verdict| now - verdict.at < if verdict.peer.is_some() { LUNA_KNOWN } else { OTHER_KNOWN };
        if let Some(verdict) = shared.memory.verdicts.get(&key).filter(|verdict| fresh(verdict)) {
            self.probed.insert(name.clone());
            verdict.peer.clone().map(|peer| self.peers.insert(name, peer));
            return;
        }
        self.probes.retain(|time| time.elapsed() < MINUTE);
        // Over the limit nothing is noted, so a later list tries again.
        if self.probes.len() >= PROBES_PER_MINUTE {
            return;
        }
        self.probes.push_back(Instant::now());
        self.probed.insert(name);
        shared.memory.verdicts.retain(|_, verdict| fresh(verdict));
        shared.memory.verdicts.insert(key, Verdict { at: now, peer: None });
        shared.is_changed = true;
        self.send(shared, here, nick, "VERSION".into(), false, false);
    }

    /// Takes a CTCP from someone else, without its marks. Returns whether the picture of the sender changed.
    pub fn ctcp(&mut self, shared: &mut Shared, here: Here, sender: &str, notice: bool, body: &str) -> bool {
        let (name, rest) = body.split_once(' ').unwrap_or((body, ""));
        match name.to_ascii_uppercase().as_str() {
            "VERSION" if notice => {
                if let Some(version) = rest.strip_prefix("Luna IRC ") {
                    self.heard(shared, here, sender, "CTCP", version.split(' ').next().unwrap_or_default(), &[], true);
                }
            }
            "VERSION" => {
                if here.announces && self.may(Did::AnswerVersion, sender, Duration::from_secs(10)) {
                    self.send(shared, here, sender, format!("VERSION Luna IRC {VERSION}"), true, true);
                }
            }
            "PING" if !notice && !rest.is_empty() => {
                if self.may(Did::AnswerPing, sender, Duration::from_secs(2)) {
                    self.send(shared, here, sender, format!("PING {}", rest.chars().take(100).collect::<String>()), true, true);
                }
            }
            "LUNA" => {
                if let Some(hello) = rest.strip_prefix("HELLO ") {
                    self.hello_text(shared, here, sender, "CTCP", hello);
                }
            }
            "LUNAAVATAR" => return self.avatar(shared, here, sender, notice, rest),
            // `App::luna_event` shows them.
            reactions::NAME => shared.note(here.server, false, format!("CTCP {sender} {body}")),
            _ => {}
        }
        false
    }

    /// Takes the tag of a TAGMSG.
    pub fn tag(&mut self, shared: &mut Shared, here: Here, sender: &str, target: &str, tags: &[Tag]) {
        if let Some(value) = tags.iter().find(|tag| tag.0 == HELLO_TAG).and_then(|tag| tag.1.as_ref()) {
            self.hello_text(shared, here, sender, &format!("TAG {target}"), &value.replacen(':', " ", 1));
        }
    }

    fn hello_text(&mut self, shared: &mut Shared, here: Here, sender: &str, way: &str, text: &str) {
        let mut words = text.split_whitespace();
        let version = words.next().unwrap_or_default();
        let features: Vec<&str> = words.next().unwrap_or_default().split(',').filter(|feature| !feature.is_empty()).collect();
        self.heard(shared, here, sender, way, version, &features, false);
    }

    fn heard(&mut self, shared: &mut Shared, here: Here, sender: &str, way: &str, version: &str, features: &[&str], probed: bool) {
        let ignored = if here.announces { "" } else { " (ignored: handshake off)" };
        shared.note(here.server, false, format!("{way} {sender} LUNA HELLO {version} {}{ignored}", features.join(",")));
        let is_version =
            (1..=24).contains(&version.len()) && version.bytes().all(|byte| byte.is_ascii_alphanumeric() || b".+-".contains(&byte));
        let is_feature = |feature: &&str| feature.len() <= 16 && feature.bytes().all(|byte| byte.is_ascii_lowercase());
        let is_me = sender.eq_ignore_ascii_case(here.me);
        if !here.announces || is_me || !is_version || features.len() > 12 || !features.iter().all(is_feature) {
            return;
        }
        let name = sender.to_lowercase();
        let is_reply = features.contains(&"re");
        let peer = Peer {
            nick: sender.into(),
            version: version.into(),
            features: features.iter().filter(|feature| **feature != "re").map(ToString::to_string).collect(),
        };
        // A version alone must not wipe the features that a hello told.
        if !(probed && self.peers.contains_key(&name)) {
            self.peers.insert(name.clone(), peer);
        }
        if let Some(verdict) = shared.memory.verdicts.get_mut(&format!("{}|{name}", here.server)) {
            *verdict = Verdict { at: Utc::now().timestamp(), peer: self.peers.get(&name).cloned() };
            shared.is_changed = true;
        }
        if !is_reply && self.may(Did::AnswerHello, sender, 10 * MINUTE) {
            // After a version our hello is no reply: it asks for the features.
            self.send(shared, here, sender, Self::hello(here, !probed), true, false);
        }
        self.check(shared, here, sender);
    }

    /// Asks a Luna whether its picture is still the same.
    pub fn check(&mut self, shared: &mut Shared, here: Here, nick: &str) {
        let shares = self.peers.get(&nick.to_lowercase()).is_some_and(|peer| peer.features.iter().any(|feature| feature == "avatar"));
        if here.announces && here.avatars && shares && self.may(Did::Check, nick, 15 * MINUTE) {
            self.send(shared, here, nick, "LUNAAVATAR ?".into(), false, false);
        }
    }

    /// Tells the Lunas with pictures that ours changed.
    pub fn show_own(&mut self, shared: &mut Shared, here: Here) {
        if !here.announces || !here.avatars {
            return;
        }
        let hash = shared.own(here.server).map_or("-".into(), hash);
        let peers = self.peers.values().filter(|peer| peer.features.iter().any(|feature| feature == "avatar"));
        for nick in peers.map(|peer| peer.nick.clone()).collect::<Vec<_>>() {
            self.send(shared, here, &nick, format!("LUNAAVATAR HASH {hash}"), true, true);
        }
    }

    /// Tells the Lunas among `nicks` about our reaction.
    pub fn react<'a>(&mut self, shared: &mut Shared, here: Here, nicks: impl Iterator<Item = &'a str>, reaction: &Reaction) {
        let nicks: Vec<&str> =
            nicks.filter(|nick| !nick.eq_ignore_ascii_case(here.me) && self.peers.contains_key(&nick.to_lowercase())).collect();
        for nick in nicks.into_iter().filter(|_| here.announces) {
            self.send(shared, here, nick, reaction.write(), false, true);
        }
    }

    fn avatar(&mut self, shared: &mut Shared, here: Here, sender: &str, notice: bool, body: &str) -> bool {
        shared.note(
            here.server,
            false,
            format!("CTCP {sender} LUNAAVATAR {body}{}", if here.avatars { "" } else { " (ignored: avatars off)" }),
        );
        if !here.avatars || !here.announces {
            return false;
        }
        let words: Vec<&str> = body.split_whitespace().collect();
        let key = format!("{}|{}", here.server, sender.to_lowercase());
        match (words.as_slice(), notice) {
            (["HASH", "-"], _) if shared.memory.others.contains_key(&key) => {
                shared.set_face(key, None);
                return true;
            }
            (["HASH", new], _) if is_hash(new) && shared.memory.others.get(&key).is_none_or(|face| hash(face) != *new) => {
                if self.may(Did::Request, &format!("{sender}|{new}"), MINUTE) {
                    self.send(shared, here, sender, format!("LUNAAVATAR GET {new}"), false, false);
                }
            }
            (["?"], false) => {
                if self.may(Did::AnswerHash, sender, Duration::from_secs(10)) {
                    let hash = shared.own(here.server).map_or("-".into(), hash);
                    self.send(shared, here, sender, format!("LUNAAVATAR HASH {hash}"), true, false);
                }
            }
            (["GET", wanted], false) => {
                let Some(face) = shared.own(here.server).filter(|face| hash(face) == *wanted).map(String::from) else { return false };
                let total = face.len().div_ceil(CHUNK);
                // When there is no room for all of it, they ask again later.
                if self.queue.len() + total <= MAX_WAITING && self.may(Did::Serve, &format!("{sender}|{wanted}"), MINUTE) {
                    for (index, chunk) in face.as_bytes().chunks(CHUNK).enumerate() {
                        let chunk = String::from_utf8_lossy(chunk);
                        self.send(shared, here, sender, format!("LUNAAVATAR DATA {wanted} {}/{total} {chunk}", index + 1), true, false);
                    }
                }
            }
            (["DATA", hash, place, chunk], true) => return self.collect(shared, sender, key, hash, place, chunk),
            _ => {}
        }
        false
    }

    /// Takes a part of a picture we asked for.
    fn collect(&mut self, shared: &mut Shared, sender: &str, key: String, wanted: &str, place: &str, chunk: &str) -> bool {
        let id = format!("{sender}|{wanted}").to_lowercase();
        let place = place.split_once('/').and_then(|(index, total)| Some((index.parse::<usize>().ok()?, total.parse::<usize>().ok()?)));
        let Some((index, total)) = place.filter(|(index, total)| (1..=MAX_CHUNKS).contains(total) && (1..=*total).contains(index)) else {
            return false;
        };
        if !is_hash(wanted) || chunk.len() > CHUNK || !self.times.contains_key(&(Did::Request, id.clone())) {
            return false;
        }
        self.incoming.retain(|_, incoming| incoming.since.elapsed() < 2 * MINUTE);
        let incoming = self.incoming.entry(id.clone()).or_insert_with(|| Incoming { since: Instant::now(), parts: vec![None; total] });
        if incoming.parts.len() != total {
            return false;
        }
        incoming.parts[index - 1] = Some(chunk.into());
        let Some(face) = incoming.parts.iter().cloned().collect::<Option<String>>() else { return false };
        self.incoming.remove(&id);
        // The hash must fit, so nobody gets another picture than the one that was announced.
        let is_good = hash(&face) == wanted && face.starts_with("data:image/") && face.contains(";base64,");
        if is_good {
            shared.set_face(key, Some(face));
        }
        is_good
    }

    pub fn renamed(&mut self, old: &str, new: &str) {
        if let Some(mut peer) = self.peers.remove(&old.to_lowercase()) {
            peer.nick = new.into();
            self.peers.insert(new.to_lowercase(), peer);
        }
    }

    /// Someone else can take the nick now, who must not get our messages.
    pub fn left(&mut self, nick: &str) {
        self.peers.remove(&nick.to_lowercase());
        self.probed.remove(&nick.to_lowercase());
        self.times.remove(&(Did::AnswerHello, nick.to_lowercase()));
    }
}

/// Whether the list from `CLIENTTAGDENY` of a server keeps our hello back.
pub fn is_denied(list: &str) -> bool {
    let has = |entry: &str| list.split(',').any(|other| other.trim().eq_ignore_ascii_case(entry));
    !has("-lunairc/hello") && (has("*") || has("lunairc/hello"))
}

fn is_hash(text: &str) -> bool {
    text.len() == 8 && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// FNV-1a, like `hashDataUrl`.
fn hash(face: &str) -> String {
    format!("{:08x}", face.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here(me: &'static str, has_tags: bool) -> Here<'static> {
        Here { server: "s", me, announces: true, has_tags, avatars: true }
    }

    /// Everything that waits, as (target, text).
    fn sent(luna: &mut Luna, shared: &mut Shared) -> Vec<(String, bool, String)> {
        let mut all = Vec::new();
        loop {
            luna.last = None;
            let Some(message) = luna.next(shared, "s") else { return all };
            match message.command {
                Command::PRIVMSG(target, text) => all.push((target, false, text.trim_matches('\u{1}').into())),
                Command::NOTICE(target, text) => all.push((target, true, text.trim_matches('\u{1}').into())),
                command => all.push((format!("{command:?}"), false, format!("{:?}", message.tags))),
            }
        }
    }

    /// Lets two Lunas talk until both are silent.
    fn talk(a: (&mut Luna, &mut Shared, Here), b: (&mut Luna, &mut Shared, Here)) -> usize {
        let mut count = 0;
        loop {
            let (to_b, to_a) = (sent(a.0, a.1), sent(b.0, b.1));
            if to_a.is_empty() && to_b.is_empty() {
                return count;
            }
            count += to_a.len() + to_b.len();
            assert!(count < 100, "they never stop");
            for (_, notice, text) in to_b {
                b.0.ctcp(b.1, b.2, a.2.me, notice, &text);
            }
            for (_, notice, text) in to_a {
                a.0.ctcp(a.1, a.2, b.2.me, notice, &text);
            }
        }
    }

    #[test]
    fn two_lunas_meet_without_tags_and_swap_pictures() {
        let (mut a, mut b) = (Luna::default(), Luna::default());
        let (mut sa, mut sb) = (Shared::default(), Shared::default());
        let face = format!("data:image/png;base64,{}", "QUJD".repeat(500));
        sb.set_own("s", Some(face.clone()));
        a.announce(&mut sa, here("ala", false), "#x", ["ala", "bob"].into_iter());
        talk((&mut a, &mut sa, here("ala", false)), (&mut b, &mut sb, here("bob", false)));
        assert_eq!((a.peers["bob"].features.join(","), b.peers["ala"].features.join(",")), ("avatar".into(), "avatar".into()));
        assert_eq!(sa.faces("s").collect::<Vec<_>>(), [("bob", face.as_str())]);
        // Removing it reaches the other side as well.
        sb.set_own("s", None);
        b.show_own(&mut sb, here("bob", false));
        talk((&mut a, &mut sa, here("ala", false)), (&mut b, &mut sb, here("bob", false)));
        assert_eq!(sa.faces("s").count(), 0);
    }

    #[test]
    fn only_lunas_hear_of_a_reaction_and_never_the_channel() {
        let (mut luna, mut shared) = (Luna::default(), Shared::default());
        luna.ctcp(&mut shared, here("me", true), "Ala", true, "LUNA HELLO 0.3.5-19 re");
        let reaction = Reaction { add: true, emoji: "👍", author: "bob", hash: 0x1a, channel: Some("#x") };
        luna.react(&mut shared, here("me", true), ["ala", "bob", "me", "#x"].into_iter(), &reaction);
        assert_eq!(sent(&mut luna, &mut shared), [("ala".into(), false, "LUNAREACT +👍 bob 1a #x".into())]);
        luna.react(&mut shared, Here { announces: false, ..here("me", true) }, ["ala"].into_iter(), &reaction);
        assert!(sent(&mut luna, &mut shared).is_empty());
    }

    #[test]
    fn a_hello_by_tag_is_answered_once_and_in_private() {
        let (mut luna, mut shared) = (Luna::default(), Shared::default());
        luna.announce(&mut shared, here("me", true), "#x", ["ala"].into_iter());
        let first = sent(&mut luna, &mut shared);
        assert!(first.len() == 1 && first[0].2.contains(&format!("{VERSION}:avatar")), "{first:?}");
        let tags = [Tag(HELLO_TAG.into(), Some("0.3.5-19:react,avatar".into()))];
        luna.tag(&mut shared, here("me", true), "Ala", "#x", &tags);
        luna.tag(&mut shared, here("me", true), "Ala", "#x", &tags);
        let answers = sent(&mut luna, &mut shared);
        assert_eq!(
            answers,
            [("Ala".into(), true, format!("LUNA HELLO {VERSION} avatar,re")), ("Ala".into(), false, "LUNAAVATAR ?".into())]
        );
    }

    #[test]
    fn silence_means_silence_and_bad_input_is_dropped() {
        let (mut luna, mut shared) = (Luna::default(), Shared::default());
        let off = Here { announces: false, ..here("me", false) };
        luna.announce(&mut shared, off, "#x", ["ala"].into_iter());
        luna.ctcp(&mut shared, off, "ala", false, "VERSION");
        luna.ctcp(&mut shared, off, "ala", true, "LUNA HELLO 1.0 avatar");
        assert!(sent(&mut luna, &mut shared).is_empty() && luna.peers.is_empty());
        let on = here("me", false);
        luna.ctcp(&mut shared, on, "ala", true, "LUNA HELLO <b> avatar");
        luna.ctcp(&mut shared, on, "ala", true, "VERSION mIRC 7");
        assert!(luna.peers.is_empty());
        // A picture nobody asked for, and one that is not what was announced.
        assert!(!luna.ctcp(&mut shared, on, "ala", true, "LUNAAVATAR DATA 0123abcd 1/1 data:image/png;base64,AA=="));
        luna.ctcp(&mut shared, on, "ala", true, "LUNAAVATAR HASH 0123abcd");
        assert!(!luna.ctcp(&mut shared, on, "ala", true, "LUNAAVATAR DATA 0123abcd 1/1 data:image/png;base64,AA=="));
        assert_eq!(shared.faces("s").count(), 0);
        assert!(is_denied("*") && is_denied("a,lunairc/hello") && !is_denied("*,-lunairc/hello") && !is_denied("typing"));
        assert_eq!(hash("a"), "e40c292c");
    }

    #[test]
    fn nobody_is_asked_twice_and_large_channels_not_at_all() {
        let (mut luna, mut shared) = (Luna::default(), Shared::default());
        let many: Vec<String> = (0..31).map(|index| format!("n{index}")).collect();
        luna.announce(&mut shared, here("me", false), "#big", many.iter().map(String::as_str));
        assert!(sent(&mut luna, &mut shared).is_empty());
        luna.announce(&mut shared, here("me", false), "#x", many[..25].iter().map(String::as_str));
        assert_eq!(sent(&mut luna, &mut shared).len(), PROBES_PER_MINUTE);
        // The next start remembers who answered with another client.
        let mut later = Luna::default();
        later.announce(&mut shared, here("me", false), "#x", ["n0"].into_iter());
        assert!(sent(&mut later, &mut shared).is_empty());
    }
}
