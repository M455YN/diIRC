//! Emoji reactions, after `reactions.ts`. They travel as hidden private messages between Lunas, never through the channel:
//! `LUNAREACT <+|-><emoji> <author> <hash> [#channel]`. A message is known by its author and a hash of its text.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use irc::proto::message::Tag;

use crate::model::is_channel;

pub const NAME: &str = "LUNAREACT";
pub const FILE: &str = "reactions.json";
pub const QUICK: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🎉"];
/// Others decide what they send, so all of it has a limit. The oldest messages in a chat lose their reactions first.
const MAX_MESSAGES: usize = 500;
const MAX_KINDS: usize = 20;
const MAX_EMOJI: usize = 40;
const REACT: &str = "+draft/react";
const UNREACT: &str = "+draft/unreact";

/// An emoji and who reacted with it.
pub type Kind = (String, Vec<String>);

#[derive(Debug, Serialize, Deserialize)]
struct Reacted {
    author: String,
    hash: u32,
    kinds: Vec<Kind>,
}

/// The messages of one chat that have reactions.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Chat(Vec<Reacted>);

impl Chat {
    pub fn of(&self, author: &str, hash: u32) -> &[Kind] {
        self.0.iter().find(|message| message.is(author, hash)).map_or(&[], |message| &message.kinds)
    }
}

impl Reacted {
    fn is(&self, author: &str, hash: u32) -> bool {
        self.hash == hash && self.author.eq_ignore_ascii_case(author)
    }
}

/// By `server id|lowercase name of the chat`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Reactions(BTreeMap<String, Chat>);

impl Reactions {
    pub fn chat(&self, server: &str, name: &str) -> Option<&Chat> {
        self.0.get(&key(server, name))
    }

    /// Chat -> `author|hash` -> emoji -> nick -> true, the shape that both clients exchange (`handover.ts`).
    pub fn to_map(&self) -> Value {
        let nicks = |nicks: &[String]| nicks.iter().map(|nick| (nick.clone(), true.into())).collect::<Map<_, _>>();
        let kinds = |kinds: &[Kind]| kinds.iter().map(|(emoji, who)| (emoji.clone(), nicks(who).into())).collect::<Map<_, _>>();
        let chat = |chat: &Chat| {
            chat.0
                .iter()
                .map(|one| (format!("{}|{:x}", one.author.to_lowercase(), one.hash), kinds(&one.kinds).into()))
                .collect::<Map<_, _>>()
        };
        self.0.iter().map(|(name, one)| (name.clone(), chat(one).into())).collect::<Map<_, _>>().into()
    }

    pub fn from_map(map: &Value) -> Self {
        let object = |value: &Value| value.as_object().cloned().unwrap_or_default();
        let mut all = Self::default();
        for (name, chat) in object(map) {
            let messages = object(&chat).into_iter().filter_map(|(message, kinds)| {
                let (author, hash) = message.rsplit_once('|')?;
                let kinds = object(&kinds)
                    .into_iter()
                    .map(|(emoji, nicks)| (emoji, object(&nicks).into_iter().map(|(nick, _)| nick).collect::<Vec<_>>()));
                let kinds: Vec<Kind> = kinds.filter(|(_, nicks)| !nicks.is_empty()).take(MAX_KINDS).collect();
                (!kinds.is_empty()).then_some(Reacted { author: author.into(), hash: u32::from_str_radix(hash, 16).ok()?, kinds })
            });
            all.0.insert(name, Chat(messages.take(MAX_MESSAGES).collect()));
        }
        all
    }

    /// Returns whether anything changed.
    pub fn apply(&mut self, server: &str, name: &str, nick: &str, reaction: &Reaction) -> bool {
        let Reaction { add, emoji, author, hash, .. } = *reaction;
        let messages = &mut self.0.entry(key(server, name)).or_default().0;
        let at = messages.iter().position(|message| message.is(author, hash));
        let nicks = at.and_then(|at| messages[at].kinds.iter().find(|(kind, _)| kind == emoji));
        if nicks.is_some_and(|(_, nicks)| has(nicks, nick)) == add {
            return false;
        }
        let at = at.unwrap_or_else(|| {
            if messages.len() >= MAX_MESSAGES {
                messages.remove(0);
            }
            messages.push(Reacted { author: author.into(), hash, kinds: Vec::new() });
            messages.len() - 1
        });
        let kinds = &mut messages[at].kinds;
        let has_room = kinds.len() < MAX_KINDS;
        match kinds.iter_mut().find(|(kind, _)| kind == emoji) {
            Some((_, nicks)) if add => nicks.push(nick.into()),
            Some((_, nicks)) => nicks.retain(|other| !other.eq_ignore_ascii_case(nick)),
            None if has_room => kinds.push((emoji.into(), vec![nick.into()])),
            None => return false,
        }
        kinds.retain(|(_, nicks)| !nicks.is_empty());
        if kinds.is_empty() {
            messages.remove(at);
        }
        true
    }
}

fn key(server: &str, name: &str) -> String {
    format!("{server}|{}", name.to_lowercase())
}

pub fn has(nicks: &[String], nick: &str) -> bool {
    nicks.iter().any(|other| other.eq_ignore_ascii_case(nick))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reaction<'a> {
    pub add: bool,
    pub emoji: &'a str,
    pub author: &'a str,
    pub hash: u32,
    /// None in a private conversation.
    pub channel: Option<&'a str>,
}

impl<'a> Reaction<'a> {
    /// Reads what follows the name of the message.
    pub fn read(text: &'a str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let action = words.next()?;
        let (add, emoji) = action.strip_prefix('+').map(|emoji| (true, emoji)).or_else(|| Some((false, action.strip_prefix('-')?)))?;
        let (author, hash, channel) = (words.next()?, u32::from_str_radix(words.next()?, 16).ok()?, words.next());
        (is_emoji(emoji) && author.len() <= 64 && channel.is_none_or(is_channel) && words.next().is_none()).then_some(Self {
            add,
            emoji,
            author,
            hash,
            channel,
        })
    }

    pub fn write(&self) -> String {
        let channel = self.channel.map(|channel| format!(" {channel}")).unwrap_or_default();
        format!("{NAME} {}{} {} {:x}{channel}", if self.add { '+' } else { '-' }, self.emoji, self.author, self.hash)
    }
}

/// The tags of a reaction to the message with this id, for clients that follow IRCv3 (`draft/react`).
pub fn tags(add: bool, emoji: &str, id: &str) -> Vec<Tag> {
    let name = if add { REACT } else { UNREACT };
    vec![Tag(name.into(), Some(emoji.into())), Tag(crate::reply::TAG.into(), Some(id.into()))]
}

/// Whether tags add or remove a reaction, the emoji, and the id of the message.
pub fn read_tags(tags: &[Tag]) -> Option<(bool, &str, &str)> {
    let find = |names: [&str; 2]| tags.iter().find(|tag| names.contains(&tag.0.as_str()));
    let kind = find([REACT, UNREACT])?;
    let id = find([crate::reply::TAG, "+reply"])?.1.as_deref()?;
    let emoji = kind.1.as_deref().filter(|emoji| is_emoji(emoji))?;
    Some((kind.0 == REACT, emoji, id))
}

fn is_emoji(text: &str) -> bool {
    text.len() <= MAX_EMOJI && !text.is_ascii() && !text.contains(char::is_control)
}

/// Tells a message by its text, as it was sent: FNV-1a over UTF-16, like `reactionMessageKey`.
/// shortcut: the same author repeating the same text shares reactions, as in the Tauri client; both need an id to change that.
pub fn hash(text: &str) -> u32 {
    let text = without_marks(text).replace('\u{85}', "\n");
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    text.encode_utf16().fold(0x811c_9dc5, |hash, unit| (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193))
}

/// Without the invisible counts of lines that the Tauri client puts into code blocks (`stripSteganography`).
fn without_marks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\u{feff}') {
        out.push_str(before);
        let end = after.trim_start_matches(['\u{200b}', '\u{200c}']);
        rest = end.strip_prefix('\u{feff}').unwrap_or_else(|| {
            out.push('\u{feff}');
            after
        });
    }
    out.push_str(rest);
    out.replace('\u{200d}', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_of_other_clients_are_read_and_checked() {
        assert_eq!(read_tags(&tags(false, "👍", "a1")), Some((false, "👍", "a1")));
        assert_eq!(read_tags(&tags(true, "lol", "a1")), None);
        assert_eq!(read_tags(&tags(true, "👍", "a1")[..1]), None);
    }

    #[test]
    fn a_message_has_the_same_hash_as_in_the_tauri_client() {
        // Computed with `reactionMessageKey`.
        let known = [
            ("raz 👍 żółw", 0x2af0_30b2),
            ("\u{1}ACTION macha\u{1}", 0x926a_3ec1),
            (" a\u{85}b \u{feff}\u{200b}\u{200c}\u{feff}", 0x28e4_c710),
            ("👨‍👩‍👧", 0xc2d0_5516),
            ("\u{feff}x\u{200b}\u{feff}", 0xe695_2c64),
        ];
        for (text, expected) in known {
            assert_eq!(hash(text), expected, "{text:?}");
        }
    }

    #[test]
    fn reactions_are_read_as_they_are_written() {
        let reaction = Reaction { add: true, emoji: "❤️", author: "Bob", hash: 0xff, channel: Some("#a") };
        assert_eq!(reaction.write(), "LUNAREACT +❤️ Bob ff #a");
        assert_eq!(Reaction::read("+❤️ Bob ff #a"), Some(reaction));
        assert_eq!(Reaction::read("-👍 Bob 1a2b3c4d").map(|reaction| (reaction.add, reaction.channel)), Some((false, None)));
        for wrong in [
            "👍 Bob 1",
            "+ Bob 1",
            "+👍 Bob",
            "+👍 Bob 1 a",
            "+👍 Bob 1 #a b",
            "+👍 Bob x",
            "+text Bob 1",
            &format!("+{} Bob 1", "👍".repeat(11)),
        ] {
            assert_eq!(Reaction::read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn reactions_come_and_go_and_stay_few() {
        let mut all = Reactions::default();
        let mut reaction = Reaction { add: true, emoji: "👍", author: "Bob", hash: 1, channel: None };
        assert!(all.apply("s", "#A", "ala", &reaction) && !all.apply("s", "#a", "Ala", &reaction), "the echo changes nothing");
        assert!(all.apply("s", "#a", "iza", &reaction));
        assert_eq!(all.chat("s", "#a").unwrap().of("bob", 1), [("👍".to_string(), vec!["ala".to_string(), "iza".to_string()])]);
        let again: Reactions = serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap();
        assert_eq!(again.chat("s", "#a").unwrap().of("bob", 1).len(), 1);
        reaction.add = false;
        assert!(
            all.apply("s", "#a", "ala", &reaction) && all.apply("s", "#a", "iza", &reaction) && !all.apply("s", "#a", "iza", &reaction)
        );
        assert!(all.chat("s", "#a").unwrap().0.is_empty());
        for hash in 0..600 {
            all.apply("s", "#a", "ala", &Reaction { add: true, hash, ..reaction });
        }
        let chat = all.chat("s", "#a").unwrap();
        assert!(chat.0.len() == MAX_MESSAGES && chat.of("bob", 0).is_empty() && !chat.of("bob", 599).is_empty());
    }
}
