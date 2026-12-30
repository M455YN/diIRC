//! The last lines sent to a server and received from it, as they are, for finding out what goes wrong. Kept in the
//! memory only and without passwords (`raw_log.rs` in the Tauri client).

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{Local, NaiveTime};
use iced::{clipboard, Task};

use crate::{App, Message};

const MAX_LINES: usize = 1000;
const HIDDEN: &str = ":*** (hidden)";

pub struct Line {
    pub time: NaiveTime,
    pub is_sent: bool,
    pub text: String,
}

impl Line {
    pub fn time(&self) -> String {
        self.time.format("%H:%M:%S%.3f").to_string()
    }

    pub fn content(&self) -> String {
        format!("{} {}", if self.is_sent { ">>" } else { "<<" }, self.text)
    }
}

#[derive(Default)]
pub struct Lines {
    pub list: VecDeque<Line>,
    /// How many were dropped before the first one.
    pub dropped: i64,
}

/// Shared by a session and its connection. It stays when the connection is replaced.
#[derive(Clone, Default)]
pub struct RawLog(Arc<Mutex<Lines>>);

impl RawLog {
    pub fn lines(&self) -> MutexGuard<'_, Lines> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, is_sent: bool, line: &str) {
        let line = Line { time: Local::now().time(), is_sent, text: without_secrets(line.trim_end()) };
        let mut lines = self.lines();
        if lines.list.len() >= MAX_LINES {
            lines.list.pop_front();
            lines.dropped += 1;
        }
        lines.list.push_back(line);
    }
}

impl std::fmt::Debug for RawLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RawLog")
    }
}

/// What is in it does not make a connection a different one.
impl Hash for RawLog {
    fn hash<H: Hasher>(&self, _: &mut H) {}
}

/// Hides passwords. What is said to a service such as NickServ is hidden as a whole.
fn without_secrets(line: &str) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    let keep = |count: usize| format!("{} {HIDDEN}", words[..count.min(words.len())].join(" "));
    // Tags and the sender can come first.
    let start = words.iter().take(2).take_while(|word| word.starts_with(['@', ':'])).count();
    let command = words.get(start).map_or(String::new(), |word| word.to_ascii_uppercase());
    let target = words.get(start + 1).map_or(String::new(), |word| word.to_ascii_lowercase());
    match command.as_str() {
        "PRIVMSG" | "NOTICE" => {
            let nick = target.split('@').next().unwrap_or_default();
            if nick.ends_with("serv") || nick == "q" {
                return keep(start + 2);
            }
        }
        "PASS" | "AUTHENTICATE" | "OPER" => return keep(start + 1),
        // Ours can hold the password of a channel. One from the server tells the account there.
        "JOIN" if start == 0 && words.len() > 2 => return keep(2),
        // So can the modes: `MODE #a +k password` and `324 me #a +k password`.
        "MODE" if words.len() > start + 3 && words[start + 2].contains('k') => return keep(start + 3),
        "324" if words.len() > start + 4 && words[start + 3].contains('k') => return keep(start + 4),
        _ => {}
    }
    let lower = line.to_ascii_lowercase();
    let is_secret = ["pass ", "authenticate ", "identify ", "oper ", "register ", "login "]
        .iter()
        .any(|word| lower.starts_with(word) || lower.contains(&format!(" {word}")) || lower.contains(&format!(":{word}")));
    if is_secret {
        keep(start + 2)
    } else {
        line.to_string()
    }
}

#[derive(Debug, Clone)]
pub enum Do {
    Open,
    Copy,
    Clear,
}

impl App {
    pub fn change_raw_log(&mut self, action: Do) -> Task<Message> {
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        match action {
            Do::Open => self.shows_raw_log = true,
            Do::Copy => {
                let lines = session.log.lines();
                let lines: Vec<_> = lines.list.iter().map(|line| format!("{} {}", line.time(), line.content())).collect();
                return clipboard::write(lines.join("\n"));
            }
            Do::Clear => {
                let mut lines = session.log.lines();
                lines.dropped += lines.list.len() as i64;
                lines.list.clear();
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_hidden_and_the_rest_is_not() {
        for line in [
            "PASS hunter2",
            "AUTHENTICATE hunter2",
            "OPER me hunter2",
            "PRIVMSG NickServ :IDENTIFY hunter2",
            "PRIVMSG Q@CServe.quakenet.org :AUTH user hunter2",
            "NOTICE ChanServ :SET PASSWORD hunter2",
            "@label=a PRIVMSG NickServ :GHOST nick hunter2",
            "@time=x :me!u@h PRIVMSG NickServ :GHOST nick hunter2",
            "NICKSERV identify hunter2",
            "PRIVMSG bot :login hunter2",
            "JOIN #a hunter2",
            "MODE #a +k hunter2",
            ":al!u@h MODE #a +ntk hunter2",
            ":s 324 me #a +knt hunter2",
        ] {
            let shown = without_secrets(line);
            assert!(!shown.contains("hunter2") && shown.ends_with(HIDDEN), "{line} -> {shown}");
        }
        for line in [
            "",
            "JOIN #a",
            ":al!u@h JOIN #a account :Real Name",
            ":a!b@c PRIVMSG #x :hello world",
            "MODE me +i",
            "MODE #a +o kim",
            "CAP LS 302",
        ] {
            assert_eq!(without_secrets(line), line);
        }
    }

    #[test]
    fn only_the_last_lines_are_kept() {
        let log = RawLog::default();
        for number in 0..MAX_LINES + 5 {
            log.clone().add(number % 2 == 0, &format!("PING {number}\r\n"));
        }
        let lines = log.lines();
        assert_eq!((lines.list.len(), lines.dropped), (MAX_LINES, 5));
        assert_eq!(lines.list[0].content(), "<< PING 5");
    }
}
