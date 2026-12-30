//! One connection to a server, running in the background. What happens on it reaches `online.rs` as `Event`s.

use std::time::Duration;

use futures::{channel::mpsc, SinkExt, Stream, StreamExt};
use irc::client::prelude::{Client, Command, Config, Response};

use crate::negotiation::{self, Account, Negotiation};
use crate::raw_log::RawLog;

/// The longest `/wait` before the channels are joined.
const MAX_WAIT: f32 = 30.0;
/// Between two startup commands, so the server does not take them for a flood.
const PAUSE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Hash)]
pub struct Settings {
    pub server_id: String,
    /// Different for every connection: Iced restarts a subscription when its data changes.
    pub attempt: u32,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub nick: String,
    pub other_nicks: Vec<String>,
    pub password: String,
    pub username: String,
    pub real_name: String,
    /// Used to log in when there is a password for it.
    pub account: String,
    pub account_password: String,
    /// Commands run before the channels are joined, one per line.
    pub startup: String,
    pub channels: Vec<String>,
    pub log: RawLog,
}

/// Sends to a server and keeps what was sent in the raw log.
#[derive(Debug, Clone)]
pub struct Sender {
    inner: irc::client::Sender,
    log: RawLog,
}

impl Sender {
    pub fn send(&self, message: impl Into<irc::proto::Message>) -> irc::error::Result<()> {
        let message = message.into();
        let line = message.to_string();
        self.inner.send(message)?;
        self.log.add(true, &line);
        Ok(())
    }

    pub fn send_privmsg(&self, target: &str, text: &str) -> irc::error::Result<()> {
        text.split("\r\n").try_for_each(|line| self.send(Command::PRIVMSG(target.into(), line.into())))
    }

    pub fn send_join(&self, channel: &str) -> irc::error::Result<()> {
        self.send(Command::JOIN(channel.into(), None, None))
    }

    pub fn send_part(&self, channel: &str) -> irc::error::Result<()> {
        self.send(Command::PART(channel.into(), None))
    }

    pub fn send_quit(&self, reason: &str) -> irc::error::Result<()> {
        self.send(Command::QUIT(Some(reason.into())))
    }
}

/// The most events handled before the window is painted again.
const AT_ONCE: usize = 100;

/// An event with the server and the connection attempt it belongs to.
#[derive(Debug, Clone)]
pub struct Update {
    pub server_id: String,
    pub attempt: u32,
    pub event: Event,
}

#[derive(Debug, Clone)]
pub enum Event {
    Ready(Sender),
    Received(Box<irc::proto::Message>),
    /// Connected, but without the account.
    NoLogin(String),
    Closed(String),
}

pub fn connect(settings: &Settings) -> impl Stream<Item = Vec<Update>> + use<> {
    let settings = settings.clone();
    let (server_id, attempt) = (settings.server_id.clone(), settings.attempt);
    iced::stream::channel(100, async move |mut output: mpsc::Sender<Event>| {
        let reason = match run(settings, &mut output).await {
            Ok(()) => "Connection closed".to_string(),
            Err(error) => error.to_string(),
        };
        let _ = output.send(Event::Closed(reason)).await;
    })
    .map(move |event| Update { server_id: server_id.clone(), attempt, event })
    // Takes only what is already there and waits for nothing.
    .ready_chunks(AT_ONCE)
}

async fn run(settings: Settings, output: &mut mpsc::Sender<Event>) -> irc::error::Result<()> {
    let some = |text: String| Some(text).filter(|text| !text.is_empty());
    let password = settings.password.clone();
    let name = if settings.account.is_empty() { settings.nick.clone() } else { settings.account };
    let account = (!settings.account_password.is_empty()).then_some(Account { name, password: settings.account_password });
    let nick = settings.nick.clone();
    let or_nick = |text: &String| if text.is_empty() { nick.clone() } else { text.clone() };
    let user = Command::USER(or_nick(&settings.username), "0".into(), or_nick(&settings.real_name));
    let mut client = Client::from_config(Config {
        alt_nicks: settings.other_nicks.into_iter().chain([format!("{}_", settings.nick)]).collect(),
        nickname: Some(settings.nick),
        password: some(settings.password),
        username: some(settings.username),
        realname: some(settings.real_name),
        server: Some(settings.host),
        port: Some(settings.port),
        use_tls: Some(settings.tls),
        ping_time: Some(15),
        ping_timeout: Some(30),
        ..Config::default()
    })
    .await?;
    let sender = Sender { inner: client.sender(), log: settings.log.clone() };
    // `Client::identify` ends the negotiation at once, which leaves no time to log in.
    sender.send(negotiation::start())?;
    if !password.is_empty() {
        sender.send(Command::PASS(password))?;
    }
    sender.send(Command::NICK(nick))?;
    sender.send(user)?;
    let mut negotiation = Negotiation::new(account);
    let _ = output.send(Event::Ready(sender.clone())).await;

    let mut stream = client.stream()?;
    let mut channels = Some(settings.channels);
    while let Some(message) = stream.next().await {
        let message = message?;
        settings.log.add(false, &message.to_string());
        let next = negotiation.answer(&message.command);
        for command in next.send {
            sender.send(command)?;
        }
        if let Some(problem) = next.problem {
            let _ = output.send(Event::NoLogin(problem)).await;
        }
        if let Some(channels) = channels.take_if(|_| matches!(message.command, Command::Response(Response::RPL_WELCOME, _))) {
            // On its own, so that waiting does not hold up what the server sends.
            tokio::spawn(start(sender.clone(), settings.startup.clone(), channels));
        }
        if output.send(Event::Received(Box::new(message))).await.is_err() {
            break;
        }
    }
    Ok(())
}

/// Runs the startup commands and then joins the channels. When the connection is lost, sending fails and this ends.
async fn start(sender: Sender, startup: String, channels: Vec<String>) {
    for step in startup.lines().filter_map(startup_step) {
        match step {
            Step::Wait(time) => tokio::time::sleep(time).await,
            Step::Send(command) => {
                if sender.send(command).is_err() {
                    return;
                }
                tokio::time::sleep(PAUSE).await;
            }
        }
    }
    for channel in channels {
        let _ = sender.send_join(&channel);
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait(Duration),
    Send(Command),
}

/// The commands sent after connecting.
pub fn startup_commands(startup: &str) -> impl Iterator<Item = Command> + use<'_> {
    startup.lines().filter_map(startup_step).filter_map(|step| if let Step::Send(command) = step { Some(command) } else { None })
}

/// Reads `/msg NickServ IDENTIFY x`, `/wait 2`, `/mode me +x` or a raw line. Empty lines and `;` comments are skipped.
/// The same rules as `parse_startup_line` in `src-tauri/src/lib.rs`.
fn startup_step(line: &str) -> Option<Step> {
    let line = line.trim().trim_start_matches('/').trim();
    if line.is_empty() || line.starts_with(';') {
        return None;
    }
    let (command, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    let service = |name: &str| Some(Step::Send(Command::PRIVMSG(name.into(), rest.into())));
    match command.to_lowercase().as_str() {
        "wait" | "sleep" => rest
            .parse::<f32>()
            .ok()
            .filter(|time| time.is_finite())
            .map(|time| Step::Wait(Duration::from_secs_f32(time.clamp(0.0, MAX_WAIT)))),
        "ns" | "nickserv" => service("NickServ"),
        "cs" | "chanserv" => service("ChanServ"),
        "hs" | "hostserv" => service("HostServ"),
        "bs" | "botserv" => service("BotServ"),
        "ms" | "memoserv" => service("MemoServ"),
        name @ ("msg" | "privmsg" | "notice") => {
            let (target, text) = rest.split_once(char::is_whitespace)?;
            let command = if name == "notice" { Command::NOTICE } else { Command::PRIVMSG };
            Some(Step::Send(command(target.into(), text.trim().into())))
        }
        "raw" | "quote" => raw(rest),
        _ => raw(line),
    }
}

fn raw(line: &str) -> Option<Step> {
    let (head, last) = line.split_once(" :").map_or((line, None), |(head, last)| (head, Some(last)));
    let mut words = head.split_whitespace();
    let command = words.next()?.to_uppercase();
    Some(Step::Send(Command::Raw(command, words.chain(last).map(String::from).collect())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_commands_are_read_like_in_the_tauri_client() {
        let sent = |line: &str| match startup_step(line) {
            Some(Step::Send(command)) => String::from(&command),
            other => format!("{other:?}"),
        };
        assert_eq!(sent("/msg NickServ IDENTIFY  a b"), "PRIVMSG NickServ :IDENTIFY  a b");
        assert_eq!(sent("/ns identify x"), "PRIVMSG NickServ :identify x");
        assert_eq!(sent("notice #a hi"), "NOTICE #a hi");
        assert_eq!(sent("/mode me +x"), "MODE me +x");
        assert_eq!(sent("/quote AWAY :gone fishing"), "AWAY :gone fishing");
        assert_eq!(startup_step("/wait 2.5"), Some(Step::Wait(Duration::from_millis(2500))));
        assert_eq!(startup_step("/wait 999"), Some(Step::Wait(Duration::from_secs(30))));
        for skipped in ["", "  ", "; note", "/wait", "/wait nan", "/msg onlytarget", "/quote"] {
            assert_eq!(startup_step(skipped), None, "{skipped}");
        }
    }
}
