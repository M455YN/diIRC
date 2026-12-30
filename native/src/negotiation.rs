//! What is agreed with a server before it lets us in: IRCv3 capabilities and the login to an account (SASL PLAIN).

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use irc::client::prelude::{Command, Response};
use irc::proto::{BatchSubCommand, CapSubCommand};

use crate::view::t;

/// Asked for when the server offers them.
const WANTED: [&str; 16] = [
    "server-time",
    "message-tags",
    "batch",
    // Tells the ids of our own messages, by which others answer them.
    "echo-message",
    "extended-join",
    "away-notify",
    "multi-prefix",
    "chghost",
    "setname",
    "invite-notify",
    "draft/message-redaction",
    CHATHISTORY,
    READ_MARKER,
    // For the bouncer ZNC: the time in its older versions, and what we wrote in another client.
    "znc.in/server-time-iso",
    "znc.in/self-message",
    "sasl",
];
pub const CHATHISTORY: &str = "draft/chathistory";
pub const READ_MARKER: &str = "draft/read-marker";
/// The longest piece of a login that fits into one line.
const PIECE: usize = 400;

pub struct Account {
    pub name: String,
    pub password: String,
}

/// What to do after a message from the server.
#[derive(Debug, Default, PartialEq)]
pub struct Next {
    pub send: Vec<Command>,
    /// Why the login did not work.
    pub problem: Option<String>,
}

pub struct Negotiation {
    account: Option<Account>,
    offered: Vec<String>,
    /// Requests without an answer.
    waiting: usize,
    can_login: bool,
    is_done: bool,
}

/// Goes first, so the server waits for `CAP END`.
pub fn start() -> Command {
    Command::CAP(None, CapSubCommand::LS, None, Some("302".into()))
}

impl Negotiation {
    pub fn new(account: Option<Account>) -> Self {
        Self { account, offered: Vec::new(), waiting: 0, can_login: false, is_done: false }
    }

    pub fn answer(&mut self, command: &Command) -> Next {
        if self.is_done {
            return Next::default();
        }
        match command {
            Command::CAP(_, CapSubCommand::LS, first, second) => {
                let list = second.as_ref().or(first.as_ref()).map_or("", String::as_str);
                self.offered.extend(list.split_whitespace().map(String::from));
                // With a star in front, more of the list follows.
                if second.is_some() && first.as_deref() == Some("*") {
                    return Next::default();
                }
                let names: Vec<&str> = self.offered.iter().map(|offer| offer.split('=').next().unwrap_or(offer)).collect();
                let is_wanted = |name: &&str| names.contains(name) && (*name != "sasl" || self.account.is_some());
                let wanted: Vec<&str> = WANTED.into_iter().filter(is_wanted).collect();
                if wanted.is_empty() {
                    return self.login();
                }
                self.waiting = 1;
                Next { send: vec![request(&wanted.join(" "))], problem: None }
            }
            Command::CAP(_, sub @ (CapSubCommand::ACK | CapSubCommand::NAK), first, second) => {
                let names: Vec<&str> = second.as_ref().or(first.as_ref()).map_or("", String::as_str).split_whitespace().collect();
                self.waiting = self.waiting.saturating_sub(1);
                if *sub == CapSubCommand::ACK {
                    self.can_login |= names.contains(&"sasl");
                } else if names.len() > 1 {
                    // A server refuses all of a request or nothing, so each one is tried on its own.
                    self.waiting += names.len();
                    return Next { send: names.into_iter().map(request).collect(), problem: None };
                }
                if self.waiting > 0 {
                    Next::default()
                } else {
                    self.login()
                }
            }
            Command::AUTHENTICATE(text) if text == "+" => {
                let Some(Account { name, password }) = &self.account else { return Next::default() };
                let login = BASE64.encode(format!("{name}\0{name}\0{password}"));
                let mut pieces: Vec<&str> =
                    login.as_bytes().chunks(PIECE).map(|piece| std::str::from_utf8(piece).unwrap_or_default()).collect();
                // The server waits for more after a full line.
                if login.len() % PIECE == 0 {
                    pieces.push("+");
                }
                Next { send: pieces.into_iter().map(|piece| Command::AUTHENTICATE(piece.into())).collect(), problem: None }
            }
            Command::Response(Response::RPL_SASLSUCCESS | Response::ERR_SASLALREADY, _) => self.end(None),
            Command::Response(
                Response::ERR_NICKLOCKED | Response::ERR_SASLFAIL | Response::ERR_SASLTOOLONG | Response::ERR_SASLABORT,
                args,
            ) => self.end(args.last().cloned()),
            Command::Response(Response::RPL_WELCOME, _) => {
                // A server without capabilities, or one that did not wait.
                let is_logged_out = self.account.is_some();
                self.is_done = true;
                Next { send: Vec::new(), problem: is_logged_out.then(unsupported) }
            }
            _ => Next::default(),
        }
    }

    fn login(&mut self) -> Next {
        let mechanisms = self.offered.iter().find_map(|offer| offer.strip_prefix("sasl="));
        let knows_plain = mechanisms.is_none_or(|list| list.split(',').any(|name| name.eq_ignore_ascii_case("PLAIN")));
        match self.account {
            None => self.end(None),
            Some(_) if self.can_login && knows_plain => Next { send: vec![Command::AUTHENTICATE("PLAIN".into())], problem: None },
            Some(_) => self.end(Some(unsupported())),
        }
    }

    fn end(&mut self, problem: Option<String>) -> Next {
        self.is_done = true;
        Next { send: vec![Command::CAP(None, CapSubCommand::END, None, None)], problem }
    }
}

fn request(names: &str) -> Command {
    Command::CAP(None, CapSubCommand::REQ, None, Some(names.into()))
}

fn unsupported() -> String {
    t("the server does not support it", "serwer tego nie obsługuje").into()
}

/// The part of a history that a batch brings: its chat.
pub fn history_batch<'a>(kind: Option<&BatchSubCommand>, args: Option<&'a Vec<String>>) -> Option<&'a str> {
    let is_history = matches!(kind, Some(BatchSubCommand::CUSTOM(kind)) if kind.eq_ignore_ascii_case("chathistory"));
    args?.first().filter(|_| is_history).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(account: Option<(&str, &str)>, lines: &[&str]) -> (Vec<String>, Option<String>) {
        let account = account.map(|(name, password)| Account { name: name.into(), password: password.into() });
        let mut negotiation = Negotiation::new(account);
        let (mut sent, mut problem) = (Vec::new(), None);
        for line in lines {
            let message: irc::proto::Message = format!("{line}\r\n").parse().unwrap();
            let next = negotiation.answer(&message.command);
            sent.extend(next.send.iter().map(String::from));
            problem = problem.or(next.problem);
        }
        (sent, problem)
    }

    #[test]
    fn asks_only_for_what_is_offered() {
        let (sent, problem) = talk(None, &[":s CAP * LS * :batch foo sasl=PLAIN", ":s CAP * LS :setname", ":s CAP me ACK :batch setname"]);
        assert_eq!(sent, ["CAP REQ :batch setname", "CAP END"]);
        assert_eq!(problem, None);
        assert_eq!(talk(None, &[":s CAP * LS :foo"]).0, ["CAP END"]);
        let (sent, _) =
            talk(None, &[":s CAP * LS :batch setname", ":s CAP * NAK :batch setname", ":s CAP * ACK :batch", ":s CAP * NAK :setname"]);
        assert_eq!(sent, ["CAP REQ :batch setname", "CAP REQ batch", "CAP REQ setname", "CAP END"]);
    }

    #[test]
    fn logs_in_before_it_is_let_in() {
        let begin = [":s CAP * LS :sasl=EXTERNAL,PLAIN", ":s CAP * ACK :sasl", "AUTHENTICATE +"];
        let with = |last: &'static str| talk(Some(("ala", "kot")), &[&begin[..], &[last]].concat());
        let (sent, problem) = with(":s 903 ala :ok");
        assert_eq!(sent, ["CAP REQ sasl", "AUTHENTICATE PLAIN", "AUTHENTICATE YWxhAGFsYQBrb3Q=", "CAP END"]);
        assert_eq!(problem, None);
        let (sent, problem) = with(":s 904 ala :Bad password");
        assert_eq!((sent.last().unwrap().as_str(), problem.as_deref()), ("CAP END", Some("Bad password")));
        // 300 bytes become exactly 400, which needs an empty line after it.
        let long = "x".repeat(300 - 8);
        let (sent, _) = talk(Some(("ala", &long)), &begin);
        assert_eq!((sent[2].len(), sent[3].as_str()), ("AUTHENTICATE ".len() + 400, "AUTHENTICATE +"));
        for (refused, answer) in
            [(":s CAP * LS :batch", ":s CAP * ACK :batch"), (":s 001 ala :hi", ""), (":s CAP * LS :sasl=EXTERNAL", ":s CAP * ACK :sasl")]
        {
            let lines = [refused, answer];
            let (sent, problem) = talk(Some(("ala", "kot")), if answer.is_empty() { &lines[..1] } else { &lines });
            assert!(problem.is_some() && !sent.iter().any(|line| line.contains("PLAIN")), "{refused}: {sent:?}");
        }
    }
}
