//! Replies to messages: as an IRCv3 tag, as a quote inside the text that every client can show, or both.
//! The quote is the one of the Tauri client: `nick: <what was said> << answer`.

use serde::{Deserialize, Serialize};

use crate::model::strip_irc_codes;

/// The tag with the id of the message that is answered.
pub const TAG: &str = "+draft/reply";
const MAX_PREVIEW: usize = 120;
const MARK: &str = ": <";
const END: &str = "> << ";
/// Italic and grey, for other clients.
const STYLE: (&str, &str) = ("\u{1d}\u{3}14", "\u{f}");

/// How replies are sent.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    /// The tag, or the quote where the tag is not possible.
    Auto,
    Tag,
    Quote,
    Both,
}

/// The message that is answered.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    /// Its id, when the server gives them.
    pub id: Option<String>,
    /// Both are empty while only the id is known.
    pub nick: String,
    pub preview: String,
}

impl Reply {
    pub fn new(id: Option<String>, nick: &str, text: &str) -> Self {
        Self { id, nick: nick.into(), preview: preview(text) }
    }

    /// Whether this is the message that is answered, as far as its quote tells.
    pub fn quotes(&self, nick: &str, text: &str) -> bool {
        let start = clean(self.preview.trim_end_matches('…'));
        !start.is_empty() && self.nick.eq_ignore_ascii_case(nick) && clean(text).starts_with(&start)
    }

    /// What to send: the id for the tag and the text. None when it cannot be sent as a reply.
    pub fn write(&self, mode: Mode, has_tags: bool, text: &str, room: usize) -> Option<(Option<&str>, String)> {
        let id = self.id.as_deref().filter(|_| has_tags && mode != Mode::Quote);
        let quoted = match mode {
            Mode::Tag => None,
            Mode::Auto if id.is_some() => None,
            _ => self.quote(text, room),
        };
        (id.is_some() || quoted.is_some()).then(|| (id, quoted.unwrap_or_else(|| text.into())))
    }

    /// The text with the quote, which gets shorter until everything fits.
    fn quote(&self, text: &str, room: usize) -> Option<String> {
        let nick = &self.nick;
        if !is_nick(nick) || text.starts_with('\u{1}') {
            return None;
        }
        let name = format!("{nick}: ");
        if text.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(&name)) {
            return Some(text.into());
        }
        let mut preview = clean(&self.preview);
        while !preview.is_empty() {
            let line = format!("{nick}{MARK}{}{preview}{}{END}{text}", STYLE.0, STYLE.1);
            if line.len() <= room {
                return Some(line);
            }
            preview.pop();
        }
        Some(name + text).filter(|line| line.len() <= room)
    }
}

/// Splits a text into the answer and what it quotes.
pub fn unquote(text: &str) -> (&str, Option<Reply>) {
    let parts = text.split_once(MARK).and_then(|(nick, rest)| Some((nick.trim(), rest.split_once(END)?)));
    match parts {
        Some((nick, (quoted, answer))) if is_nick(nick) => {
            let preview = strip_irc_codes(quoted);
            if preview.contains('<') {
                (text, None)
            } else {
                (answer, Some(Reply { id: None, nick: nick.into(), preview }))
            }
        }
        _ => (text, None),
    }
}

/// Leaves out the name of the one who is answered, which the quote already shows.
pub fn without_name<'a>(text: &'a str, nick: &str) -> &'a str {
    let name = text.trim_start();
    let (at, name) = name.strip_prefix('@').map_or((false, name), |name| (true, name));
    if nick.is_empty() || !name.get(..nick.len()).is_some_and(|start| start.eq_ignore_ascii_case(nick)) {
        return text;
    }
    let rest = &name[nick.len()..];
    let ends = rest.starts_with([':', ',']) || (at && rest.starts_with(' '));
    let rest = rest.get(1..).unwrap_or_default().trim_start();
    if ends && !rest.is_empty() {
        rest
    } else {
        text
    }
}

fn preview(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_PREVIEW {
        return flat;
    }
    flat.chars().take(MAX_PREVIEW - 1).chain(['…']).collect()
}

/// Without the marks around the quote.
fn clean(text: &str) -> String {
    strip_irc_codes(text).replace(['<', '>'], "").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_nick(nick: &str) -> bool {
    (1..=64).contains(&nick.len()) && nick.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"[]\\`_^{}|-".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_comes_back_from_the_text_and_never_makes_it_too_long() {
        let reply = Reply::new(None, "ala", "raz <dwa>\n trzy ");
        assert_eq!(reply.preview, "raz <dwa> trzy");
        let sent = reply.quote("tak: <3", 400).unwrap();
        assert_eq!(sent, "ala: <\u{1d}\u{3}14raz dwa trzy\u{f}> << tak: <3");
        assert_eq!(unquote(&sent), ("tak: <3", Some(Reply { id: None, nick: "ala".into(), preview: "raz dwa trzy".into() })));
        for room in 0..40 {
            assert!(reply.quote("żółw", room).is_none_or(|line| line.len() <= room && line.ends_with("żółw")));
        }
        assert_eq!(reply.quote("żółw", 12).as_deref(), Some("ala: żółw"));
        assert_eq!(reply.quote("Ala: ok", 400).as_deref(), Some("Ala: ok"));
        for plain in ["ala: tak", "a b: <c> << d", "ala: <c> d", "", "ala: <a <b> << c"] {
            assert_eq!(unquote(plain), (plain, None));
        }
    }

    #[test]
    fn every_mode_sends_what_the_server_can_pass_on() {
        let mut reply = Reply::new(Some("id1".into()), "ala", "raz");
        let mut sent = |mode, id: Option<&str>, tags| {
            reply.id = id.map(String::from);
            reply.write(mode, tags, "tak", 400).map(|(id, text)| (id.is_some(), text != "tak"))
        };
        assert_eq!(sent(Mode::Both, Some("id1"), true), Some((true, true)));
        assert_eq!(sent(Mode::Both, None, true), Some((false, true)));
        assert_eq!(sent(Mode::Auto, Some("id1"), true), Some((true, false)));
        assert_eq!(sent(Mode::Auto, Some("id1"), false), Some((false, true)));
        assert_eq!(sent(Mode::Quote, Some("id1"), true), Some((false, true)));
        assert_eq!(sent(Mode::Tag, Some("id1"), true), Some((true, false)));
        assert_eq!(sent(Mode::Tag, None, true), None);
    }

    #[test]
    fn the_quoted_message_and_the_name_in_front_are_recognized() {
        let long = "słowo ".repeat(40);
        let reply = Reply::new(None, "Ala", &long);
        assert_eq!(reply.preview.chars().count(), MAX_PREVIEW);
        assert!(reply.quotes("ala", &long) && !reply.quotes("ola", &long) && !reply.quotes("ala", "słowo"));
        assert!(!Reply::default().quotes("", "x"));
        for (text, rest) in [
            ("ala: tak", "tak"),
            ("@Ala tak", "tak"),
            ("ala, tak", "tak"),
            ("ala tak", "ala tak"),
            ("alan: x", "alan: x"),
            ("ala:", "ala:"),
            ("żó", "żó"),
        ] {
            assert_eq!(without_name(text, "ala"), rest);
        }
    }
}
