//! Settings and servers in a file, in the format of the Tauri client (`src/lib/settings-transfer.ts`),
//! so a file made by one client works in the other.

use std::collections::BTreeSet;

use base64::prelude::{Engine, BASE64_STANDARD as BASE64};
use serde_json::{json, Map, Value};

use crate::alerts::{Channels, Rules, Tone};
use crate::media;
use crate::reply::Mode;
use crate::servers::{self, Channel, Client, Colors, Completion, Dates, Header, Host, Language, Motd, Names, Server, Status, Updates};
use crate::view::t;

const FORMAT: &str = "luna-irc-export";

/// The names the Tauri client has for our values.
type Table<T> = &'static [(&'static str, T)];

const MOTD: Table<Motd> =
    &[("on_change", Motd::Changed), ("always", Motd::Always), ("never", Motd::Never), ("never_globally", Motd::Never)];
const NAMES: Table<Names> = &[("nickname", Names::Nick), ("realname", Names::RealName), ("username", Names::Username)];
const REPLIES: Table<Mode> = &[("auto", Mode::Auto), ("modern", Mode::Tag), ("legacy", Mode::Quote), ("hybrid", Mode::Both)];
const FOLDS: Table<bool> = &[("collapsed", true), ("expanded", false)];
const COLORS: Table<Colors> = &[("system", Colors::System), ("light", Colors::Light), ("dark", Colors::Dark), ("oled", Colors::Oled)];
const LANGUAGES: Table<Language> = &[("system", Language::System), ("en", Language::English), ("pl", Language::Polish)];
const STATUS: Table<Status> = &[("always", Status::Always), ("on_error", Status::Problems), ("disabled", Status::Never)];
const UPDATES: Table<Updates> = &[("auto", Updates::Install), ("ask", Updates::Ask), ("disabled", Updates::Off)];
const SOURCES: Table<Channel> =
    &[("official", Channel::Official), ("skipahead", Channel::Skipahead), ("custom", Channel::Custom), ("default", Channel::Skipahead)];
const HOSTS: Table<Host> = &[("disabled", Host::Disabled), ("litterbox", Host::Litterbox), ("pomf", Host::Pomf)];
const HOURS: Table<u8> = &[("1h", 1), ("12h", 12), ("24h", 24), ("72h", 72)];
const COMPLETIONS: Table<Completion> = &[
    ("plain", Completion::Plain),
    ("colon", Completion::Colon),
    ("comma", Completion::Comma),
    ("at", Completion::At),
    ("arrow", Completion::Arrow),
    ("hyphen", Completion::Hyphen),
    ("bracket", Completion::Brackets),
    ("custom", Completion::Custom),
];
const CHANNELS: Table<Channels> = &[("mentions", Channels::Mentions), ("all", Channels::All), ("off", Channels::Off)];
const PRIVATE: Table<bool> = &[("all", true), ("off", false)];
const ON_OFF: Table<bool> = &[("enabled", true), ("disabled", false)];
const TONES: Table<Tone> = &[
    ("chime", Tone::Chime),
    ("ping", Tone::Ping),
    ("bell", Tone::Bell),
    ("pop", Tone::Pop),
    ("marimba", Tone::Marimba),
    ("glass", Tone::Glass),
];
const EVENTS: [&str; 5] = ["join", "part", "quit", "nick", "kick"];

fn name<T: PartialEq>(table: Table<T>, value: &T) -> &'static str {
    table.iter().find(|(_, other)| other == value).map_or("default", |(name, _)| name)
}

fn name_or_default<T: PartialEq>(table: Table<T>, value: Option<T>) -> &'static str {
    value.map_or("default", |value| name(table, &value))
}

fn find<T: Copy>(table: Table<T>, value: &Value) -> Option<T> {
    let value = value.as_str()?;
    table.iter().find(|(name, _)| *name == value).map(|(_, value)| *value)
}

/// Settings and servers to save.
pub struct Export<'a> {
    /// With the notification settings for all servers and the trusted sites.
    pub settings: Option<(&'a Client, Rules, &'a BTreeSet<String>)>,
    /// With their notification settings and the chosen channels.
    pub servers: Vec<(&'a Server, Rules, Vec<&'a String>)>,
    pub passwords: bool,
}

impl Export<'_> {
    pub fn write(&self) -> String {
        serde_json::to_string_pretty(&self.to_value()).unwrap_or_default()
    }

    pub fn to_value(&self) -> Value {
        let mut file = Map::new();
        let mut put = |key: &str, value: Value| drop(file.insert(key.into(), value));
        put("format", FORMAT.into());
        put("version", 1.into());
        put("exportedAt", chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true).into());
        put("includesPasswords", self.passwords.into());
        if let Some((client, rules, trusted)) = self.settings {
            put("settings", settings(client, rules, trusted, self.passwords));
            // What the Tauri client keeps there are texts with JSON.
            let state = |state: Value| Value::from(json!({ "state": state, "version": 0 }).to_string());
            put(
                "extraStorage",
                json!({
                    "app-language": state(json!({ "language": name(LANGUAGES, &client.language) })),
                    "diirc-appearance-style": state(json!({ "style": "fluent", "material": "mica", "layout": if client.compact { "irc" } else { "discord" } })),
                    "theme": name(COLORS, &client.colors),
                }),
            );
        }
        if !self.servers.is_empty() {
            put("servers", self.servers.iter().map(|(server, rules, channels)| self.server(server, rules, channels)).collect());
        }
        file.into()
    }

    fn server(&self, server: &Server, rules: &Rules, channels: &[&String]) -> Value {
        let startup = server.startup.lines().filter(|line| self.passwords || !is_secret(line));
        let mut out = json!({
            "id": server.id,
            "name": server.title(),
            "imageUrl": server.logo.as_ref().map(|logo| format!("data:image/png;base64,{logo}")).unwrap_or_default(),
            "host": server.host,
            "port": server.port,
            "nicknames": std::iter::once(&server.nick).chain(&server.other_nicks).collect::<Vec<_>>(),
            "username": server.username,
            "realname": server.real_name,
            "useTls": server.tls,
            "autoConnect": server.connect,
            "autoReconnect": server.reconnect,
            "parseLegacyZncTimestamps": server.znc_times,
            "onConnectCommands": startup.collect::<Vec<_>>(),
            "motdPolicy": name_or_default(MOTD, server.motd),
            "displayNameMode": server.names.map_or("default", |names| name(NAMES, &names)),
            "replyMode": server.replies.map_or("inherit", |mode| name(REPLIES, &mode)),
            "autoCollapseImages": name_or_default(FOLDS, server.fold_images),
            "customCommands": server.commands,
            "avatarsEnabled": server.avatars,
            "notificationSettings": write_rules(rules),
            "channels": channels.iter().map(|channel| json!({ "name": channel, "type": "TEXT" })).collect::<Vec<_>>(),
        });
        if self.passwords && !server.password.is_empty() {
            out["password"] = server.password.clone().into();
        }
        // Only this client knows these two.
        if !server.account.is_empty() {
            out["saslAccount"] = server.account.clone().into();
        }
        if self.passwords && !server.account_password.is_empty() {
            out["saslPassword"] = server.account_password.clone().into();
        }
        out
    }
}

/// The settings of a server or a conversation.
pub fn write_rules(rules: &Rules) -> Value {
    json!({
        "sound": name_or_default(ON_OFF, rules.sound),
        "popup": name_or_default(ON_OFF, rules.popup),
        "taskbar": name_or_default(ON_OFF, rules.taskbar),
        "soundCooldown": rules.cooldown.map_or(Value::from("default"), |seconds| (seconds * 1000).into()),
        "soundPreset": name_or_default(TONES, rules.tone),
        "dmSoundPreset": name_or_default(TONES, rules.private_tone),
        "channelNotifications": name_or_default(CHANNELS, rules.channels),
        "dmNotifications": name_or_default(PRIVATE, rules.private),
    })
}

pub fn read_rules(rules: &Value) -> Rules {
    Rules {
        channels: find(CHANNELS, &rules["channelNotifications"]),
        private: find(PRIVATE, &rules["dmNotifications"]),
        sound: find(ON_OFF, &rules["sound"]),
        tone: find(TONES, &rules["soundPreset"]),
        private_tone: find(TONES, &rules["dmSoundPreset"]),
        cooldown: rules["soundCooldown"].as_u64().map(|time| time / 1000),
        popup: find(ON_OFF, &rules["popup"]),
        taskbar: find(ON_OFF, &rules["taskbar"]),
    }
}

pub fn is_same(one: &Server, other: &Server) -> bool {
    (&one.host, one.port, one.title()) == (&other.host, other.port, other.title())
}

/// Whether an id can be the name of a folder.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Lines like `/msg NickServ IDENTIFY ...`, `/oper` or `/join #channel key`.
fn is_secret(line: &str) -> bool {
    let line = line.to_lowercase();
    let words: Vec<&str> = line.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|word| !word.is_empty()).collect();
    line.contains("identify")
        || line.contains("pass")
        || words.iter().any(|word| word.starts_with("auth") || ["oper", "login", "sasl"].contains(word))
        || (words.first() == Some(&"join") && line.split_whitespace().count() > 2)
}

/// Personal lists (`words` and `ignored`) stay out, as in the Tauri client.
fn settings(client: &Client, rules: Rules, trusted: &BTreeSet<String>, passwords: bool) -> Value {
    let headers = client.headers.iter().enumerate().map(|(index, Header { url, name, value })| {
        json!({ "id": format!("rule-{index}"), "urlPrefix": url, "headerName": name, "headerValue": if passwords { value } else { "" } })
    });
    let events: Map<String, Value> = EVENTS.iter().zip(client.events).map(|(name, shown)| (name.to_string(), shown.into())).collect();
    let rules = rules.or(Rules::DEFAULT);
    json!({
        "jumbojiSize": client.emoji_size,
        "userDisplayNameMode": name(NAMES, &client.names),
        "dateFormatPreset": if client.dates == Dates::Custom { "custom" } else { client.dates.pattern("") },
        "customDateFormat": client.custom_date,
        "groupMembersByRole": client.group_roles,
        "sortDmByRecent": client.recent_first,
        "sortDmByUnread": client.unread_first,
        "dmSortOrder": if client.alphabetical { "alphabetical" } else { "opening" },
        "statusDisplayMode": name(STATUS, &client.status),
        "enableMarkdown": client.markdown,
        "enableFormattingPreview": client.draft_preview,
        "enableCommandSuggestions": client.command_hints,
        "nickCompletionFormat": name(COMPLETIONS, &client.completion),
        "customNickCompletionFormat": client.custom_completion,
        "defaultReplyMode": name(REPLIES, &client.replies),
        "quitMessage": client.quit,
        "defaultAwayReason": client.away,
        "sendTypingNotifications": client.send_typing,
        "confirmLeaveChannel": client.confirm_leave,
        "showEvents": events,
        "groupEvents": client.fold_events,
        "enableHighlights": client.highlight,
        "scrollToUnreadOnFocus": client.scroll_to_new,
        "globalMotdPolicy": name(MOTD, &client.motd),
        "warnExternalLinks": client.ask_links,
        "trustedLinkHosts": trusted,
        "enableLinkPreviews": client.previews,
        "autoCollapseImages": client.fold_images,
        "enableMotdMediaPreviews": client.motd_previews,
        "enableWebPagePreviews": client.pages,
        "lunaHandshake": client.announce,
        "experimentalAvatars": client.avatars,
        "experimentalForward": client.forward,
        "uploadConfig": {
            "provider": name(HOSTS, &client.uploads.to),
            "litterboxTime": name(HOURS, &client.uploads.hours),
            "pomfUrl": if client.uploads.pomf.is_empty() { "https://pomf.cat/upload.php" } else { &client.uploads.pomf },
        },
        "urlAuthRules": headers.collect::<Vec<_>>(),
        "autoUpdateMode": name(UPDATES, &client.updates),
        "updateSourceMode": name(SOURCES, &client.channel),
        "customUpdateUrl": client.custom_update_url,
        "customUpdatePubkey": client.custom_update_key,
        "updateChannelSwitchPending": client.channel_switched,
        "notificationSettings": {
            "soundEnabled": rules.sound,
            "soundPreset": name_or_default(TONES, rules.tone),
            "dmSoundPreset": name_or_default(TONES, rules.private_tone),
            "soundCooldownMs": rules.cooldown.unwrap_or_default() * 1000,
            "popupEnabled": rules.popup,
            "taskbarHighlightEnabled": rules.taskbar,
            "channelNotifications": name_or_default(CHANNELS, rules.channels),
            "dmNotifications": name_or_default(PRIVATE, rules.private),
        },
    })
}

/// A file that was read.
#[derive(Debug, Clone)]
pub struct Import {
    pub file: Value,
}

impl Import {
    pub fn read(text: &str) -> Result<Self, String> {
        // Some editors put a mark at the start.
        let file: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| t("The file is not valid JSON.", "Ten plik nie jest prawidłowym plikiem JSON."))?;
        if file["format"] != FORMAT {
            return Err(t("This is not a Luna IRC export file.", "To nie jest plik eksportu z Luna IRC.").into());
        }
        Ok(Self { file })
    }

    /// Changes the settings that are in the file; the others stay. Returns whether there were any.
    pub fn apply(&self, client: &mut Client, rules: &mut Rules, trusted: &mut BTreeSet<String>) -> bool {
        let file = &self.file["settings"];
        if !file.is_object() {
            return false;
        }
        let bools = [
            ("groupMembersByRole", &mut client.group_roles),
            ("sortDmByRecent", &mut client.recent_first),
            ("sortDmByUnread", &mut client.unread_first),
            ("enableMarkdown", &mut client.markdown),
            ("updateChannelSwitchPending", &mut client.channel_switched),
            ("enableFormattingPreview", &mut client.draft_preview),
            ("enableCommandSuggestions", &mut client.command_hints),
            ("sendTypingNotifications", &mut client.send_typing),
            ("confirmLeaveChannel", &mut client.confirm_leave),
            ("groupEvents", &mut client.fold_events),
            ("enableHighlights", &mut client.highlight),
            ("scrollToUnreadOnFocus", &mut client.scroll_to_new),
            ("warnExternalLinks", &mut client.ask_links),
            ("enableLinkPreviews", &mut client.previews),
            ("autoCollapseImages", &mut client.fold_images),
            ("enableMotdMediaPreviews", &mut client.motd_previews),
            ("enableWebPagePreviews", &mut client.pages),
            ("lunaHandshake", &mut client.announce),
            ("experimentalAvatars", &mut client.avatars),
            ("experimentalForward", &mut client.forward),
        ];
        for (key, value) in bools {
            set(value, file[key].as_bool());
        }
        for (key, value) in EVENTS.iter().zip(&mut client.events) {
            set(value, file["showEvents"][*key].as_bool());
        }
        for (key, value) in [
            ("customDateFormat", &mut client.custom_date),
            ("customNickCompletionFormat", &mut client.custom_completion),
            ("quitMessage", &mut client.quit),
            ("customUpdateUrl", &mut client.custom_update_url),
            ("customUpdatePubkey", &mut client.custom_update_key),
            ("defaultAwayReason", &mut client.away),
        ] {
            set(value, text(&file[key]));
        }
        set(&mut client.names, find(NAMES, &file["userDisplayNameMode"]));
        set(&mut client.status, find(STATUS, &file["statusDisplayMode"]));
        set(&mut client.completion, find(COMPLETIONS, &file["nickCompletionFormat"]));
        set(&mut client.replies, find(REPLIES, &file["defaultReplyMode"]));
        set(&mut client.motd, find(MOTD, &file["globalMotdPolicy"]));
        set(&mut client.updates, find(UPDATES, &file["autoUpdateMode"]));
        set(&mut client.channel, find(SOURCES, &file["updateSourceMode"]));
        set(&mut client.emoji_size, file["jumbojiSize"].as_u64().map(|size| size.min(64) as u8));
        set(&mut client.alphabetical, file["dmSortOrder"].as_str().map(|order| order == "alphabetical"));
        if let Some(pattern) = file["dateFormatPreset"].as_str() {
            client.dates = match Dates::ALL.into_iter().find(|dates| *dates != Dates::Custom && dates.pattern("") == pattern) {
                Some(dates) => dates,
                None if pattern == "custom" => Dates::Custom,
                None => client.dates,
            };
        }
        let uploads = &file["uploadConfig"];
        set(&mut client.uploads.to, find(HOSTS, &uploads["provider"]));
        set(&mut client.uploads.hours, find(HOURS, &uploads["litterboxTime"]));
        set(&mut client.uploads.pomf, text(&uploads["pomfUrl"]));
        if let Some(list) = file["urlAuthRules"].as_array() {
            let part = |rule: &Value, key: &str| text(&rule[key]).unwrap_or_default();
            client.headers = list
                .iter()
                .map(|rule| Header { url: part(rule, "urlPrefix"), name: part(rule, "headerName"), value: part(rule, "headerValue") })
                .collect();
        }
        if let Some(list) = file["trustedLinkHosts"].as_array() {
            trusted.extend(list.iter().filter_map(text));
        }

        let extra =
            |key: &str| serde_json::from_str::<Value>(self.file["extraStorage"][key].as_str().unwrap_or_default()).unwrap_or_default();
        set(&mut client.language, find(LANGUAGES, &extra("app-language")["state"]["language"]));
        set(&mut client.compact, extra("diirc-appearance-style")["state"]["layout"].as_str().map(|layout| layout == "irc"));
        set(&mut client.colors, find(COLORS, &self.file["extraStorage"]["theme"]));

        let file = &file["notificationSettings"];
        *rules = Rules {
            channels: find(CHANNELS, &file["channelNotifications"]),
            private: find(PRIVATE, &file["dmNotifications"]),
            sound: file["soundEnabled"].as_bool(),
            tone: find(TONES, &file["soundPreset"]),
            private_tone: find(TONES, &file["dmSoundPreset"]),
            cooldown: file["soundCooldownMs"].as_u64().map(|time| time / 1000),
            popup: file["popupEnabled"].as_bool(),
            taskbar: file["taskbarHighlightEnabled"].as_bool(),
        }
        .or(*rules);
        true
    }

    /// The servers that are not among `known` yet, with their notification settings, and how many are.
    pub fn servers(&self, known: &[&Server]) -> (Vec<(Server, Rules)>, usize) {
        let mut new: Vec<(Server, Rules)> = Vec::new();
        let mut skipped = 0;
        for file in self.file["servers"].as_array().into_iter().flatten() {
            let Some((mut server, rules)) = self.server(file) else { continue };
            if known.iter().any(|other| is_same(other, &server)) || new.iter().any(|(other, _)| is_same(other, &server)) {
                skipped += 1;
                continue;
            }
            let is_taken = known.iter().copied().chain(new.iter().map(|(other, _)| other)).any(|other| other.id == server.id);
            if !is_id(&server.id) || is_taken {
                server.id = format!("{}-{}", servers::new_id(), new.len());
            }
            new.push((server, rules));
        }
        (new, skipped)
    }

    /// All of them with their ids, for a file from the Tauri client on this computer.
    pub fn all_servers(&self) -> Vec<(Server, Rules)> {
        self.file["servers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| self.server(file))
            .filter(|(server, _)| is_id(&server.id))
            .collect()
    }

    pub fn has_picture(&self, server: &str) -> bool {
        let servers = self.file["servers"].as_array().into_iter().flatten();
        servers.filter(|file| file["id"] == server).any(|file| file["imageUrl"].as_str().is_some_and(|image| !image.is_empty()))
    }

    fn server(&self, file: &Value) -> Option<(Server, Rules)> {
        let default = Server::default();
        let host = text(&file["host"]).filter(|host| !host.is_empty() && !host.contains(char::is_whitespace))?;
        let is_nick = |nick: &String| !nick.is_empty() && !nick.contains(char::is_whitespace);
        let mut nicks = file["nicknames"].as_array().into_iter().flatten().filter_map(text).filter(is_nick);
        let mut startup: Vec<String> = file["onConnectCommands"].as_array().into_iter().flatten().filter_map(text).collect();
        let mut channels = Vec::new();
        for channel in file["channels"].as_array().into_iter().flatten() {
            let Some(name) = text(&channel["name"])
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty() && !name.contains([' ', ',', '\r', '\n']))
            else {
                continue;
            };
            let name = if crate::model::is_channel(&name) { name } else { format!("#{name}") };
            // Luna has no field for the keys of channels, but a command does the same.
            match text(&channel["key"]).filter(|key| !key.is_empty()) {
                Some(key) => startup.push(format!("/join {name} {key}")),
                None => channels.push(name),
            }
        }
        let id = text(&file["id"]).unwrap_or_default();
        let maps = &self.file["serverMaps"];
        let logo = text(&file["imageUrl"])
            .and_then(|image| media::logo_from(&BASE64.decode(image.strip_prefix("data:image/")?.split_once(";base64,")?.1).ok()?));
        let commands = &file["customCommands"];
        let rules = read_rules(&file["notificationSettings"]);
        let name = text(&file["name"]).unwrap_or_default();
        let server = Server {
            name: if name == host { String::new() } else { name },
            logo,
            port: file["port"].as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 0).unwrap_or(default.port),
            tls: file["useTls"].as_bool().unwrap_or_default(),
            nick: nicks.next().unwrap_or(default.nick),
            other_nicks: nicks.collect(),
            password: text(&file["password"]).unwrap_or_default(),
            username: text(&file["username"]).unwrap_or_default(),
            real_name: text(&file["realname"]).unwrap_or_default(),
            account: text(&file["saslAccount"]).unwrap_or_default(),
            account_password: text(&file["saslPassword"]).unwrap_or_default(),
            channels,
            private: Vec::new(),
            luna_logs: None,
            connect: file["autoConnect"].as_bool().unwrap_or(true),
            reconnect: file["autoReconnect"].as_bool().unwrap_or(true),
            znc_times: file["parseLegacyZncTimestamps"].as_bool().unwrap_or_default(),
            startup: startup.join("\n"),
            motd: find(MOTD, &maps["serverMotdPolicies"][&id]).or(find(MOTD, &file["motdPolicy"])),
            names: find(NAMES, &file["displayNameMode"]),
            replies: find(REPLIES, &file["replyMode"]),
            fold_images: find(FOLDS, &maps["serverMediaCollapsePolicies"][&id]).or(find(FOLDS, &file["autoCollapseImages"])),
            motd_seen: None,
            avatars: file["avatarsEnabled"].as_bool().unwrap_or_default(),
            commands: if commands.is_array() { crate::commands::parse(&commands.to_string()).unwrap_or_default() } else { Vec::new() },
            host,
            id,
        };
        Some((server, rules))
    }
}

fn set<T>(value: &mut T, new: Option<T>) {
    if let Some(new) = new {
        *value = new;
    }
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_back_from_a_file_with_passwords() {
        let client = Client {
            language: Language::Polish,
            colors: Colors::Oled,
            compact: true,
            emoji_size: 0,
            names: Names::RealName,
            dates: Dates::Custom,
            alphabetical: true,
            status: Status::Problems,
            markdown: false,
            completion: Completion::Custom,
            custom_completion: "<{nick}> ".into(),
            replies: Mode::Quote,
            quit: "pa".into(),
            events: [true, false, true, false, true],
            motd: Motd::Never,
            headers: vec![Header { url: "https://a/".into(), name: "X".into(), value: "secret".into() }],
            updates: Updates::Off,
            channel: Channel::Custom,
            custom_update_url: "https://c/latest.json".into(),
            custom_update_key: "RW".into(),
            channel_switched: true,
            uploads: servers::Uploads { to: Host::Pomf, hours: 72, pomf: "https://b/up".into() },
            ..Client::default()
        };
        let rules = Rules { sound: Some(false), tone: Some(Tone::Glass), cooldown: Some(10), ..Rules::DEFAULT };
        let server = Server {
            id: "abc-1".into(),
            name: "Dom".into(),
            password: "tajne".into(),
            account: "ala".into(),
            account_password: "tajne2".into(),
            other_nicks: vec!["b".into()],
            channels: vec!["#a".into(), "#b".into()],
            startup: "/msg NickServ IDENTIFY x\n/mode me +x\n/join #c key".into(),
            motd: Some(Motd::Always),
            fold_images: Some(true),
            replies: Some(Mode::Tag),
            commands: crate::commands::parse(r#"{"trigger":"a","steps":[{"type":"mention","target":"b","text":"c"}]}"#).unwrap(),
            ..Server::default()
        };
        let own = Rules { popup: Some(false), channels: Some(Channels::Off), ..Rules::default() };
        let trusted = BTreeSet::from(["a.pl".to_string()]);
        let export = |passwords| {
            let channels = vec![&server.channels[1]];
            Import::read(&Export { settings: Some((&client, rules, &trusted)), servers: vec![(&server, own, channels)], passwords }.write())
                .unwrap()
        };

        let file = export(true);
        let (mut new, mut new_rules, mut sites) =
            (Client { ignored: vec!["x".into()], ..Client::default() }, Rules::default(), BTreeSet::new());
        assert!(file.apply(&mut new, &mut new_rules, &mut sites));
        assert_eq!((&new, new_rules, &sites), (&Client { ignored: vec!["x".into()], ..client.clone() }, rules, &trusted));
        let (servers, skipped) = file.servers(&[]);
        assert_eq!((servers, skipped), (vec![(Server { channels: vec!["#b".into()], ..server.clone() }, own)], 0));
        assert_eq!(file.servers(&[&server]).1, 1);
        let other = Server { name: "Inny".into(), ..server.clone() };
        assert_ne!(file.servers(&[&other]).0[0].0.id, "abc-1", "two servers never share a history");

        let file = export(false);
        let (servers, _) = file.servers(&[]);
        assert_eq!((servers[0].0.password.as_str(), servers[0].0.startup.as_str()), ("", "/mode me +x"));
        assert_eq!((servers[0].0.account.as_str(), servers[0].0.account_password.as_str()), ("ala", ""));
        assert!(!file.file.to_string().contains("secret") && !file.file.to_string().contains("tajne"));
    }

    #[test]
    fn files_of_the_tauri_client_are_read_with_care() {
        assert!(Import::read("{").is_err() && Import::read("[]").is_err() && Import::read(r#"{"format":"x"}"#).is_err());
        let file = r##"{"format":"luna-irc-export","version":1,
            "settings":{"dateFormatPreset":"yyyy-MM-dd HH:mm:ss","jumbojiSize":900,"statusDisplayMode":"odd","enableMarkdown":"yes"},
            "extraStorage":{"app-language":"{\"state\":{\"language\":\"en\"},\"version\":0}","theme":"light"},
            "serverMaps":{"serverMotdPolicies":{"s":"never_globally"}},
            "servers":[
                {"id":"s","name":"h","host":"h","port":6697,"useTls":true,"nicknames":["me"],"channels":[{"name":"a"},{"name":"#k","key":"pw"},{"name":"x y"}],"imageUrl":"https://example.org/a.png"},
                {"id":"../../up","name":"b","host":"b"},{"name":"no host"},{"id":"s","name":"h","host":"h","port":6697}
            ]}"##;
        let file = Import::read(file).unwrap();
        let mut client = Client::default();
        file.apply(&mut client, &mut Rules::default(), &mut BTreeSet::new());
        let expected =
            Client { dates: Dates::Iso, emoji_size: 64, language: Language::English, colors: Colors::Light, ..Client::default() };
        assert_eq!(client, expected);
        let (servers, skipped) = file.servers(&[]);
        assert_eq!((servers.len(), skipped), (2, 1));
        let server = &servers[0].0;
        assert_eq!((server.id.as_str(), server.title(), server.motd, server.connect), ("s", "h", Some(Motd::Never), true));
        assert_eq!((server.channels.clone(), server.startup.as_str()), (vec!["#a".to_string()], "/join #k pw"));
        assert!(!servers[1].0.id.contains('.'));
        assert_eq!(servers[1].0.port, 6667);
    }
}
