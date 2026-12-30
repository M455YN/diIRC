//! Commands the user makes for a server (`command-system.ts` and `custom-command-steps.ts` in the React client).
//! Their JSON has the same shape, so a file made for one client works in the other.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::is_channel;
use crate::view::t;

/// Hints shown at once above the message field.
const MAX_HINTS: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Custom {
    /// Without the slash.
    pub trigger: String,
    pub description: String,
    /// Arguments offered as hints, separated by commas.
    pub suggestions: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Step {
    Message { text: String },
    Mention { target: String, text: String },
    OpenUrl { url: String },
}

/// What running a command does.
#[derive(Debug, PartialEq)]
pub enum Action {
    Send(String),
    Open(String),
}

impl Step {
    /// Without the spaces around, or None when something is missing.
    fn tidy(&self) -> Option<Self> {
        let step = match self {
            Self::Message { text } => Self::Message { text: text.trim().into() },
            Self::Mention { target, text } => {
                Self::Mention { target: target.trim().trim_start_matches('@').into(), text: text.trim().into() }
            }
            Self::OpenUrl { url } => Self::OpenUrl { url: url.trim().into() },
        };
        let (Self::Message { text: needed } | Self::Mention { target: needed, .. } | Self::OpenUrl { url: needed }) = &step;
        (!needed.is_empty()).then_some(step)
    }
}

impl Custom {
    /// Ready to be saved, or None when it has no name or does nothing.
    pub fn tidy(&self) -> Option<Self> {
        let trigger = self.trigger.trim().trim_start_matches('/').to_string();
        let steps: Vec<Step> = self.steps.iter().filter_map(Step::tidy).collect();
        let usable = !trigger.is_empty() && !trigger.contains(char::is_whitespace) && !steps.is_empty();
        usable.then(|| Self { trigger, steps, description: self.description.trim().into(), suggestions: self.suggestions.trim().into() })
    }

    fn actions(&self, args: &str) -> Vec<Action> {
        let has_placeholder = self.steps.iter().any(|step| match step {
            Step::Message { text } => uses_arguments(text),
            Step::Mention { target, text } => uses_arguments(target) || uses_arguments(text),
            Step::OpenUrl { url } => uses_arguments(url),
        });
        // Without a placeholder the arguments follow the first text.
        let mut rest = if has_placeholder { "" } else { args };
        let mut words = |text: &str| {
            let text = format!("{} {}", fill(text, args, str::to_string), std::mem::take(&mut rest));
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let actions = self.steps.iter().filter_map(|step| match step {
            Step::Message { text } => Some(words(text)).filter(|text| !text.is_empty()).map(Action::Send),
            Step::Mention { target, text } => {
                let target = fill(target, args, str::to_string);
                let nick = target.trim().trim_start_matches('@').split_whitespace().next()?;
                Some(Action::Send(format!("@{nick} {}", words(text)).trim_end().to_string()))
            }
            Step::OpenUrl { url } => {
                let url = fill(url, args, encode);
                let is_web = ["http://", "https://"]
                    .iter()
                    .any(|start| url.get(..start.len()).is_some_and(|begin| begin.eq_ignore_ascii_case(start)));
                is_web.then_some(Action::Open(url))
            }
        });
        actions.collect()
    }

    fn arguments(&self) -> impl Iterator<Item = &str> {
        self.suggestions.split(',').map(str::trim).filter(|argument| !argument.is_empty())
    }

    /// The description, and what is sent with these arguments.
    fn about(&self, args: &str) -> String {
        let steps = self.actions(args).into_iter().map(|action| match action {
            Action::Send(text) => text,
            Action::Open(url) => format!("↗ {url}"),
        });
        let sends = format!("{}: {}", t("Sends", "Wysyła"), steps.collect::<Vec<_>>().join(" · "));
        if self.description.is_empty() {
            sends
        } else {
            format!("{} · {sends}", self.description)
        }
    }
}

/// Splits `/name some arguments`, with the name in lowercase.
fn split(input: &str) -> Option<(String, Option<&str>)> {
    let line = input.strip_prefix('/')?;
    let (name, args) = line.split_once(char::is_whitespace).map_or((line, None), |(name, args)| (name, Some(args.trim())));
    Some((name.to_lowercase(), args))
}

/// The actions of the command in `input`, or None when it is not one of these commands.
pub fn run(input: &str, commands: &[Custom]) -> Option<Vec<Action>> {
    let (name, args) = split(input)?;
    let command = commands.iter().find(|command| command.trigger.to_lowercase() == name)?;
    Some(command.actions(args.unwrap_or_default()))
}

/// Commands with a meaning of their own that need no hint. Extensions must not take them.
const OTHERS: [&str; 24] = [
    "msg",
    "motd",
    "quit",
    "part",
    "nick",
    "topic",
    "kick",
    "ban",
    "who",
    "whois",
    "whowas",
    "names",
    "notice",
    "privmsg",
    "oper",
    "pass",
    "user",
    "cap",
    "authenticate",
    "ns",
    "nickserv",
    "cs",
    "chanserv",
    "identify",
];

pub fn is_taken(name: &str) -> bool {
    OTHERS.contains(&name) || OWN.iter().any(|(own, ..)| *own == name)
}

/// Commands of Luna itself, offered after those of the server.
const OWN: [(&str, &str, &str); 15] = [
    ("me", "Sends an action message: /me [text]", "Wysyła wiadomość w formie akcji: /me [tekst]"),
    ("join", "Joins a channel: /join #channel [password]", "Dołącza do kanału: /join #kanał [hasło]"),
    ("query", "Opens a private message conversation: /query [nickname] [message]", "Otwiera rozmowę prywatną: /query [nick] [wiadomość]"),
    ("invite", "Invites a user to a channel: /invite <nickname> [#channel]", "Zaprasza użytkownika na kanał: /invite <nick> [#kanał]"),
    (
        "mode",
        "Sets or queries channel modes: /mode [#channel] [flags] [params]",
        "Ustawia lub sprawdza tryby kanału: /mode [#kanał] [flagi] [parametry]",
    ),
    (
        "op",
        "Gives channel operator status to a user: /op [#channel] <nick...>",
        "Nadaje użytkownikowi status operatora: /op [#kanał] <nick...>",
    ),
    (
        "deop",
        "Removes channel operator status from a user: /deop [#channel] <nick...>",
        "Odbiera użytkownikowi status operatora: /deop [#kanał] <nick...>",
    ),
    ("voice", "Gives voice status to a user: /voice [#channel] <nick...>", "Nadaje użytkownikowi głos: /voice [#kanał] <nick...>"),
    (
        "devoice",
        "Removes voice status from a user: /devoice [#channel] <nick...>",
        "Odbiera użytkownikowi głos: /devoice [#kanał] <nick...>",
    ),
    ("away", "Sets away status: /away [reason]", "Ustawia status nieobecności: /away [powód]"),
    ("back", "Returns from away status: /back", "Wraca z nieobecności: /back"),
    (
        "ignore",
        "Hides messages from a user or mask (without an argument: shows the list): /ignore [nick|nick!user@host]",
        "Ukrywa wiadomości użytkownika lub maski (bez argumentu: pokazuje listę): /ignore [nick|nick!user@host]",
    ),
    (
        "unignore",
        "Stops ignoring a user or mask: /unignore <nick|nick!user@host>",
        "Przestaje ignorować użytkownika lub maskę: /unignore <nick|nick!user@host>",
    ),
    ("rawlog", "Shows the raw IRC traffic of this server: /rawlog", "Pokazuje surowy ruch IRC tego serwera: /rawlog"),
    ("list", "Shows the server's channel list: /list", "Pokazuje listę kanałów serwera: /list"),
];

/// Fills in the open channel where a command leaves it out. None when the command still makes no sense.
pub fn channel_command(command: &str, rest: &str, channel: &str) -> Option<Vec<String>> {
    let mut words: Vec<String> = rest.split_whitespace().map(String::from).collect();
    let status = match command {
        "op" => "+o",
        "deop" => "-o",
        "voice" => "+v",
        "devoice" => "-v",
        "mode" => "",
        // The channel comes last here.
        "invite" => {
            if words.len() == 1 && is_channel(channel) {
                words.push(channel.into());
            }
            return (words.len() == 2).then(|| [vec!["INVITE".into()], words].concat());
        }
        _ => return None,
    };
    let has_target = words.first().is_some_and(|word| if status.is_empty() { !word.starts_with(['+', '-']) } else { is_channel(word) });
    if !has_target {
        if !is_channel(channel) {
            return None;
        }
        words.insert(0, channel.into());
    }
    if !status.is_empty() {
        let count = words.len() - 1;
        if count == 0 {
            return None;
        }
        words.insert(1, format!("{}{}", &status[..1], status[1..].repeat(count)));
    }
    Some([vec!["MODE".into()], words].concat())
}

/// What can be completed: the new input and what it does.
pub fn hints<'a>(input: &str, commands: &[Custom], more: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<(String, String)> {
    let Some((name, args)) = split(input) else { return Vec::new() };
    let mut hints = Vec::new();
    for command in commands {
        let trigger = command.trigger.to_lowercase();
        if trigger == name && command.arguments().next().is_some() {
            let typed = args.unwrap_or_default().to_lowercase();
            let fitting = command.arguments().filter(|argument| argument.to_lowercase().contains(&typed));
            // Nothing more to complete once the argument is there.
            let fitting = fitting.filter(|argument| argument.to_lowercase() != typed);
            hints.extend(fitting.map(|argument| (format!("/{trigger} {argument}"), command.about(argument))));
        } else if args.is_none() && trigger.contains(&name) {
            hints.push((format!("/{trigger} "), command.about("")));
        }
    }
    let more = more.filter(|(other, _)| {
        args.is_none() && other.contains(&name) && !commands.iter().any(|custom| custom.trigger.eq_ignore_ascii_case(other))
    });
    hints.extend(more.map(|(name, about)| (format!("/{name} "), about.to_string())));
    // The name can be complete already, but then it still tells what comes next.
    let mut own: Vec<_> = OWN
        .iter()
        .filter(|(own, ..)| {
            args.is_none() && own.contains(&name) && !commands.iter().any(|custom| custom.trigger.eq_ignore_ascii_case(own))
        })
        .collect();
    own.sort_by_key(|(own, ..)| !own.starts_with(&name));
    hints.extend(own.into_iter().map(|(own, en, pl)| (format!("/{own} "), t(en, pl).to_string())));
    hints.truncate(MAX_HINTS);
    hints
}

/// The argument a placeholder at the start of `text` stands for, and the length of the placeholder:
/// `$*` and `$args` are everything after the command, `$1` to `$9` are single words.
fn placeholder<'a>(text: &str, args: &'a str) -> Option<(&'a str, usize)> {
    let name = text.strip_prefix('$')?;
    if name.starts_with('*') {
        return Some((args, 2));
    }
    if name.get(..4).is_some_and(|name| name.eq_ignore_ascii_case("args")) {
        return Some((args, 5));
    }
    let number = name.chars().next()?.to_digit(10).filter(|number| *number > 0)?;
    Some((args.split_whitespace().nth(number as usize - 1).unwrap_or_default(), 2))
}

fn uses_arguments(text: &str) -> bool {
    text.match_indices('$').any(|(at, _)| placeholder(&text[at..], "").is_some())
}

fn fill(text: &str, args: &str, encode: fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out += &rest[..at];
        rest = &rest[at..];
        let (value, length) = placeholder(rest, args).map_or(("$".into(), 1), |(value, length)| (encode(value), length));
        out += &value;
        rest = &rest[length..];
    }
    out + rest
}

/// Makes a text safe inside an address, like `encodeURIComponent`.
fn encode(text: &str) -> String {
    let byte = |byte: u8| {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            char::from(byte).to_string()
        } else {
            format!("%{byte:02X}")
        }
    };
    text.bytes().map(byte).collect()
}

/// Reads a command, a list of them or `{ "customCommands": [...] }`, with the other names the React client accepts.
pub fn parse(json: &str) -> Result<Vec<Custom>, String> {
    let json: Value = serde_json::from_str(json).map_err(|_| t("Invalid JSON file.", "Nieprawidłowy plik JSON."))?;
    let list = json.get("customCommands").unwrap_or(&json);
    let list = list.as_array().map_or(std::slice::from_ref(list), Vec::as_slice);
    let text = |value: &Value, names: &[&str]| names.iter().find_map(|name| value.get(name)?.as_str()).unwrap_or_default().to_string();
    let step = |value: &Value| match text(value, &["type"]).as_str() {
        "mention" => Step::Mention { target: text(value, &["target", "nick"]), text: text(value, &["text"]) },
        "openUrl" | "url" => Step::OpenUrl { url: text(value, &["url"]) },
        _ => Step::Message { text: text(value, &["text", "message"]) },
    };
    let command = |value: &Value| {
        let steps = value.get("steps").and_then(Value::as_array).filter(|steps| !steps.is_empty());
        let steps = steps.map_or_else(
            || vec![Step::Message { text: text(value, &["message", "sends", "text"]) }],
            |steps| steps.iter().map(step).collect(),
        );
        let suggestions = match value.get("suggestions").or(value.get("args")).or(value.get("options")) {
            Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        Custom {
            trigger: text(value, &["trigger", "slash", "name"]),
            description: text(value, &["description", "desc"]),
            suggestions,
            steps,
        }
        .tidy()
    };
    let commands: Vec<Custom> = list.iter().filter_map(command).collect();
    if commands.is_empty() {
        return Err(t("No valid commands found in the JSON file.", "Nie znaleziono prawidłowych komend w pliku JSON.").into());
    }
    Ok(commands)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(trigger: &str, text: &str) -> Custom {
        Custom { trigger: trigger.into(), steps: vec![Step::Message { text: text.into() }], ..Custom::default() }
    }

    #[test]
    fn steps_run_in_order_with_the_typed_arguments() {
        let steps = r#"[{"type":"message","text":"Hi $1, $3!"},{"type":"mention","target":"@$2"},{"type":"openUrl","url":"https://a.pl/?q=$*"},{"type":"openUrl","url":"file:///c"}]"#;
        let commands = parse(&format!(r#"{{"trigger":"/Hey","steps":{steps}}}"#)).unwrap();
        let send = |text: &str| Action::Send(text.into());
        assert_eq!(
            run("/hey ala bób", &commands),
            Some(vec![send("Hi ala, !"), send("@bób"), Action::Open("https://a.pl/?q=ala%20b%C3%B3b".into())])
        );
        assert_eq!(run("/hello ala", &commands), None);
        assert_eq!(run("hey", &commands), None);

        let plain = [message("b", "!ban")];
        assert_eq!(run("/b  ala  $1 ", &plain), Some(vec![send("!ban ala $1")]), "added at the end, and not filled in again");
        assert_eq!(run("/cost", &[message("cost", "5$ and $0")]), Some(vec![send("5$ and $0")]));
    }

    #[test]
    fn hints_complete_the_name_and_then_the_argument() {
        let mut play = message("play", "!play $1");
        play.suggestions = "rock, jazz,, ".into();
        let commands = [play, message("display", "x")];
        let inserted = |input| hints(input, &commands, std::iter::empty()).into_iter().map(|(insert, _)| insert).collect::<Vec<_>>();
        assert_eq!(inserted("/pl"), ["/play ", "/display "]);
        assert_eq!(inserted("/PLAY"), ["/play rock", "/play jazz", "/display "]);
        assert_eq!(inserted("/play ro"), ["/play rock"]);
        assert!(inserted("/play rock").is_empty() && inserted("/join #a").is_empty() && inserted("play").is_empty());
        assert!(hints("/play ro", &commands, std::iter::empty())[0].1.ends_with(": !play rock"));
    }

    #[test]
    fn own_commands_come_after_those_of_the_server_and_know_the_channel() {
        let names = |input| {
            hints(input, &[message("Op", "x")], [("paste", "p")].into_iter()).into_iter().map(|(insert, _)| insert).collect::<Vec<_>>()
        };
        assert_eq!(names("/op"), ["/op ", "/deop "], "the own /op is replaced");
        assert_eq!(names("/voi"), ["/voice ", "/devoice "]);
        assert!(names("/voice al").is_empty());

        let run = |command, rest, channel| channel_command(command, rest, channel).map(|words| words.join(" "));
        assert_eq!(run("op", "a b", "#x").as_deref(), Some("MODE #x +oo a b"));
        assert_eq!(run("devoice", "#y a", "#x").as_deref(), Some("MODE #y -v a"));
        assert_eq!(run("mode", "+i", "#x").as_deref(), Some("MODE #x +i"));
        assert_eq!(run("mode", "", "#x").as_deref(), Some("MODE #x"));
        assert_eq!(run("mode", "me +x", "#x").as_deref(), Some("MODE me +x"));
        assert_eq!(run("invite", "a", "#x").as_deref(), Some("INVITE a #x"));
        assert_eq!([run("op", "", "#x"), run("op", "a", "bob"), run("invite", "a", ""), run("kick", "a", "#x")], [None, None, None, None]);
    }

    #[test]
    fn files_of_the_react_client_load() {
        let old = r##"{"customCommands":[{"trigger":"a","message":"x","suggestions":["1","2"]},{"trigger":"bad name","message":"x"},{"trigger":"empty"}]}"##;
        let commands = parse(old).unwrap();
        assert_eq!((commands.len(), commands[0].suggestions.as_str()), (1, "1, 2"));
        assert!(parse("[]").is_err() && parse("{oops").is_err() && parse("3").is_err());
        let saved = serde_json::to_string(&commands).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Custom>>(&saved).unwrap(), commands);
    }
}
